//! Top-down, batched fetching of a taxonomy tree for collapse planning.
//!
//! Children are fetched only for the taxa the planner asks about, so a very large tree is
//! never read in full. Each round also fetches grandchildren of clades that still hold more
//! than one species (two-level batching).
//!
//! Each request phase is one `_msearch` regardless of how many parents or count chunks it
//! covers. A level therefore costs at most four round trips: children, their counts,
//! grandchildren, and their counts. Extra round trips occur only for pages that fill up.
//!
//! Leaves are taxa at the query rank. A node's count is the number of base-query matches at
//! that rank beneath it (lineage includes the node itself), so taxa below the rank have a
//! count of zero and are dropped. Children of leaves are never fetched.
//!
//! For small results, [`fetch_lean_tree`] instead reads every leaf's lineage in one scan. That
//! is cheaper when the whole result fits in a few pages of lineage data.

use std::collections::{BTreeSet, HashMap, HashSet};

use genomehubs_query::report::tree_collapse::{
    plan_collapse, plan_collapse_step, CollapseNode, CollapsePlan, PlanStep,
};
use reqwest::Client;
use serde_json::{json, Value};

use crate::es_client;
use crate::report::report_types::{candidate_count_body, parse_candidate_counts, CountScope};

/// Parents per child-lookup request before any back-off.
const INITIAL_PARENT_BATCH: usize = 200;
/// Candidate taxa per species-count request.
const COUNT_CHUNK: usize = 10_000;
/// Hits per child-lookup page.
const CHILD_PAGE: usize = 10_000;
/// Leaves per page of the lean lineage scan.
const LEAN_PAGE: usize = 10_000;

/// The planned tree: every fetched taxon plus the plan that chooses what to draw.
pub(crate) struct FetchedTree {
    /// Every taxon fetched so far, with its species count and kept children.
    pub(crate) nodes: HashMap<String, CollapseNode>,
    /// The collapse plan over `nodes`.
    pub(crate) plan: CollapsePlan,
    /// Summed ES `took` values for all requests, in ms.
    pub(crate) took_ms: u64,
}

/// What the planned tree covers: the base query, the root, and the rank of the leaves.
pub(crate) struct PlanScope<'a> {
    /// ES query restricting which taxa count (the query's filters, including its rank).
    pub(crate) base_query: &'a Value,
    /// Taxon ID of the lowest common ancestor the tree is drawn from.
    pub(crate) root_id: &'a str,
    /// Rank of the root taxon.
    pub(crate) root_rank: &'a str,
    /// Rank at which the tree's leaves sit.
    pub(crate) leaf_rank: &'a str,
}

/// The rank the tree's leaves sit at: the query's `rank` clause, or species when there is none.
pub(crate) fn leaf_rank_of(base_query: &Value) -> String {
    base_query
        .pointer("/bool/filter")
        .and_then(Value::as_array)
        .and_then(|clauses| {
            clauses
                .iter()
                .find_map(|clause| clause.pointer("/match/taxon_rank").and_then(Value::as_str))
        })
        .unwrap_or("species")
        .to_string()
}

/// Taxonomic ranks ordered from coarsest to finest.
const RANK_ORDER: &[&str] = &[
    "superkingdom",
    "kingdom",
    "subkingdom",
    "phylum",
    "subphylum",
    "superclass",
    "class",
    "subclass",
    "infraclass",
    "superorder",
    "order",
    "suborder",
    "infraorder",
    "superfamily",
    "family",
    "subfamily",
    "tribe",
    "subtribe",
    "genus",
    "subgenus",
    "section",
    "subsection",
    "series",
    "species",
    "subspecies",
];

/// Check that a grouping rank is no finer than the query's rank.
///
/// Groups at `collapse_rank` are drawn from taxa at or above the query rank, so a finer
/// `collapse_rank` would ask for groups that the query does not return.
pub(crate) fn validate_collapse_rank(collapse_rank: &str, query_rank: &str) -> Result<(), String> {
    let depth_of = |rank: &str| RANK_ORDER.iter().position(|known| *known == rank);
    let Some(collapse_depth) = depth_of(collapse_rank) else {
        return Err(format!(
            "collapse_rank \"{collapse_rank}\" is not a known rank"
        ));
    };
    let Some(query_depth) = depth_of(query_rank) else {
        return Ok(());
    };
    if collapse_depth > query_depth {
        return Err(format!(
            "collapse_rank \"{collapse_rank}\" is finer than the query rank \"{query_rank}\""
        ));
    }
    Ok(())
}

/// Fetch only the taxa needed to plan a collapse of `scope.root_id` to `leaf_target` tips.
///
/// Returns an error when the root has no matching taxa, or when an ES request fails at a
/// batch size of one.
pub(crate) async fn fetch_collapse_plan(
    client: &Client,
    es_base: &str,
    index: &str,
    scope: &PlanScope<'_>,
    leaf_target: usize,
) -> Result<FetchedTree, String> {
    let mut fetcher = TreeFetcher {
        client,
        es_base,
        index,
        scope,
        nodes: HashMap::new(),
        ranks: HashMap::new(),
        fetched: HashSet::new(),
        took_ms: 0,
    };
    let root_id = scope.root_id;
    fetcher
        .ranks
        .insert(root_id.to_string(), scope.root_rank.to_string());
    fetcher.register_taxa(&[root_id.to_string()]).await?;
    if !fetcher.nodes.contains_key(root_id) {
        return Err(format!("no matching taxa found under {root_id}"));
    }
    fetcher.mark_leaves(&[root_id.to_string()]);
    loop {
        match plan_collapse_step(&fetcher.nodes, &fetcher.fetched, root_id, &[], leaf_target)? {
            PlanStep::Done(plan) => {
                return Ok(FetchedTree {
                    nodes: fetcher.nodes,
                    plan,
                    took_ms: fetcher.took_ms,
                })
            }
            PlanStep::NeedChildren(parents) => fetcher.fetch_level(parents).await?,
        }
    }
}

/// Read every leaf's lineage in one paged scan, then plan the collapse from the complete tree.
///
/// Returns the same [`FetchedTree`] as [`fetch_collapse_plan`], so the drawn tree does not
/// depend on which source was used. Each leaf is counted once on every node of its lineage.
pub(crate) async fn fetch_lean_tree(
    client: &Client,
    es_base: &str,
    index: &str,
    scope: &PlanScope<'_>,
    leaf_target: usize,
) -> Result<FetchedTree, String> {
    let mut scan = LeanScan::new(scope.root_id);
    let mut search_after: Option<Value> = None;
    loop {
        let mut body = json!({
            "size": LEAN_PAGE,
            "query": scope.base_query,
            "_source": ["taxon_id", "parent", "lineage.taxon_id"],
            "sort": [{ "taxon_id": "asc" }]
        });
        if let Some(cursor) = &search_after {
            body["search_after"] = cursor.clone();
        }
        let resp = es_client::execute_search(client, es_base, index, &body).await?;
        let hits = resp
            .pointer("/hits/hits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        scan.took_ms += resp.get("took").and_then(Value::as_u64).unwrap_or(0);
        for src in hits.iter().filter_map(|hit| hit.get("_source")) {
            scan.absorb(src);
        }
        if hits.len() < LEAN_PAGE {
            break;
        }
        search_after = hits.last().and_then(|hit| hit.get("sort")).cloned();
    }
    let took_ms = scan.took_ms;
    let nodes = scan.into_nodes();
    if !nodes.contains_key(scope.root_id) {
        return Err(format!("no matching taxa found under {}", scope.root_id));
    }
    let plan = plan_collapse(&nodes, scope.root_id, &[], leaf_target)?;
    Ok(FetchedTree {
        nodes,
        plan,
        took_ms,
    })
}

/// Collects each leaf's path to the root during the lean scan.
struct LeanScan {
    root_id: String,
    /// Canonical taxon ID for each lowercase ID, taken from the `taxon_id` and `parent` fields.
    ///
    /// `lineage.taxon_id` is lowercased for `anc_` placeholders, so paths are mapped through
    /// this before counting.
    canonical: HashMap<String, String>,
    /// One path per leaf under the root, from the leaf up to and including the root.
    paths: Vec<Vec<String>>,
    took_ms: u64,
}

impl LeanScan {
    fn new(root_id: &str) -> Self {
        let mut canonical = HashMap::new();
        canonical.insert(root_id.to_lowercase(), root_id.to_string());
        Self {
            root_id: root_id.to_string(),
            canonical,
            paths: Vec::new(),
            took_ms: 0,
        }
    }

    /// Record one leaf's path to the root. Leaves whose lineage does not reach the root are skipped.
    fn absorb(&mut self, src: &Value) {
        let Some(leaf) = src.get("taxon_id").and_then(Value::as_str) else {
            return;
        };
        self.remember_canonical(leaf);
        if let Some(parent) = src.get("parent").and_then(Value::as_str) {
            self.remember_canonical(parent);
        }
        let root_key = self.root_id.to_lowercase();
        let leaf_key = leaf.to_lowercase();
        let mut path = vec![leaf.to_string()];
        if leaf_key == root_key {
            self.paths.push(path);
            return;
        }
        let ancestors = src
            .get("lineage")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.get("taxon_id").and_then(Value::as_str));
        for ancestor in ancestors {
            let key = ancestor.to_lowercase();
            if key == leaf_key {
                continue;
            }
            path.push(ancestor.to_string());
            if key == root_key {
                self.paths.push(path);
                return;
            }
        }
    }

    fn remember_canonical(&mut self, taxon_id: &str) {
        self.canonical
            .entry(taxon_id.to_lowercase())
            .or_insert_with(|| taxon_id.to_string());
    }

    /// Map every path to canonical IDs and count them into collapse nodes.
    fn into_nodes(self) -> HashMap<String, CollapseNode> {
        let canonical = self.canonical;
        let paths: Vec<Vec<String>> = self
            .paths
            .into_iter()
            .map(|path| {
                path.into_iter()
                    .map(|id| canonical.get(&id.to_lowercase()).cloned().unwrap_or(id))
                    .collect()
            })
            .collect();
        lean_nodes_from_paths(&paths)
    }
}

/// Build collapse nodes from leaf paths, each listed from the leaf up to the root.
///
/// A node's `match_count` is the number of paths that pass through it. A node gains its
/// child edge only when first seen, because its parent is the same on every path.
fn lean_nodes_from_paths(paths: &[Vec<String>]) -> HashMap<String, CollapseNode> {
    let mut nodes: HashMap<String, CollapseNode> = HashMap::new();
    let mut linked: HashSet<&str> = HashSet::new();
    for path in paths {
        for (position, taxon_id) in path.iter().enumerate() {
            nodes
                .entry(taxon_id.clone())
                .or_insert_with(|| CollapseNode {
                    match_count: 0,
                    children: Vec::new(),
                })
                .match_count += 1;
            let Some(parent) = path.get(position + 1) else {
                continue;
            };
            if !linked.insert(taxon_id.as_str()) {
                continue;
            }
            nodes
                .entry(parent.clone())
                .or_insert_with(|| CollapseNode {
                    match_count: 0,
                    children: Vec::new(),
                })
                .children
                .push(taxon_id.clone());
        }
    }
    for node in nodes.values_mut() {
        node.children.sort();
    }
    nodes
}

/// Holds the partial tree while the planner asks for more children.
struct TreeFetcher<'a> {
    client: &'a Client,
    es_base: &'a str,
    index: &'a str,
    scope: &'a PlanScope<'a>,
    nodes: HashMap<String, CollapseNode>,
    /// Taxon rank for every taxon seen in a child lookup or as the root.
    ranks: HashMap<String, String>,
    fetched: HashSet<String>,
    took_ms: u64,
}

impl TreeFetcher<'_> {
    /// Mark leaf-rank taxa as fetched, so their children are never requested.
    fn mark_leaves(&mut self, ids: &[String]) {
        for id in ids {
            if self.ranks.get(id).map(String::as_str) == Some(self.scope.leaf_rank) {
                self.fetched.insert(id.clone());
            }
        }
    }

    /// Fetch the requested parents, then their grandchildren where the clade has several species.
    async fn fetch_level(&mut self, parents: Vec<String>) -> Result<(), String> {
        let new_taxa = self.fetch_and_link(parents).await?;
        let second_level: Vec<String> = new_taxa
            .into_iter()
            .filter(|id| {
                self.nodes.get(id).is_some_and(|node| node.match_count > 1)
                    && !self.fetched.contains(id)
            })
            .collect();
        if !second_level.is_empty() {
            self.fetch_and_link(second_level).await?;
        }
        Ok(())
    }

    /// Fetch the children of `parents`, register unseen children, and mark `parents` fetched.
    ///
    /// Returns the newly registered child IDs.
    async fn fetch_and_link(&mut self, parents: Vec<String>) -> Result<Vec<String>, String> {
        let edges = self.fetch_children_batched(&parents).await?;
        let unseen: Vec<String> = edges
            .values()
            .flatten()
            .filter(|id| !self.nodes.contains_key(*id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .cloned()
            .collect();
        self.register_taxa(&unseen).await?;
        self.mark_leaves(&unseen);
        for parent in parents {
            let kept: Vec<String> = edges
                .get(&parent)
                .into_iter()
                .flatten()
                .filter(|id| self.nodes.contains_key(*id))
                .cloned()
                .collect();
            let node = self
                .nodes
                .get_mut(&parent)
                .ok_or_else(|| format!("parent {parent} was not registered"))?;
            node.children = kept;
            self.fetched.insert(parent);
        }
        Ok(unseen)
    }

    /// Run `bodies` as one `_msearch`, returning each response or its error in order.
    ///
    /// Adds the `took` of every successful response to the running total.
    async fn search_many(
        &mut self,
        bodies: &[Value],
    ) -> Result<Vec<Result<Value, String>>, String> {
        let searches: Vec<(String, Value)> = bodies
            .iter()
            .map(|body| (self.index.to_string(), body.clone()))
            .collect();
        let ndjson = es_client::build_msearch_body(&searches);
        let resp = es_client::execute_msearch(self.client, self.es_base, &ndjson).await?;
        let responses = resp
            .get("responses")
            .and_then(Value::as_array)
            .filter(|responses| responses.len() == bodies.len())
            .ok_or_else(|| format!("msearch returned no matching responses: {resp}"))?;
        Ok(responses
            .iter()
            .map(|response| {
                if let Some(error) = response.get("error") {
                    return Err(error.to_string());
                }
                self.took_ms += response.get("took").and_then(Value::as_u64).unwrap_or(0);
                Ok(response.clone())
            })
            .collect())
    }

    /// Look up children for `parents`, halving a batch when its request fails.
    ///
    /// Each round sends every pending batch in one `_msearch`. Batches whose page is full
    /// continue in a later round from their `search_after` cursor.
    async fn fetch_children_batched(
        &mut self,
        parents: &[String],
    ) -> Result<HashMap<String, Vec<String>>, String> {
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        let mut pending: Vec<ChildQuery> = parents
            .chunks(INITIAL_PARENT_BATCH)
            .map(|batch| ChildQuery {
                parents: batch.to_vec(),
                search_after: None,
            })
            .collect();
        while !pending.is_empty() {
            let bodies: Vec<Value> = pending.iter().map(ChildQuery::body).collect();
            let responses = self.search_many(&bodies).await?;
            let mut next = Vec::new();
            for (query, response) in pending.into_iter().zip(responses) {
                match response {
                    Ok(resp) => self.absorb_child_page(query, &resp, &mut edges, &mut next),
                    Err(error) if query.can_halve() => {
                        let (first, second) = query.halve();
                        next.push(first);
                        next.push(second);
                        eprintln!("tree child lookup halved after error: {error}");
                    }
                    Err(error) => return Err(error),
                }
            }
            pending = next;
        }
        Ok(edges)
    }

    /// Record the child pairs in one page, and queue the next page if this one was full.
    fn absorb_child_page(
        &mut self,
        query: ChildQuery,
        resp: &Value,
        edges: &mut HashMap<String, Vec<String>>,
        next: &mut Vec<ChildQuery>,
    ) {
        if query.search_after.is_none() {
            for parent in &query.parents {
                edges.entry(parent.clone()).or_default();
            }
        }
        let hits = resp
            .pointer("/hits/hits")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for hit in &hits {
            let Some(src) = hit.get("_source") else {
                continue;
            };
            let child = src.get("taxon_id").and_then(Value::as_str);
            let parent = src.get("parent").and_then(Value::as_str);
            if let (Some(child), Some(parent)) = (child, parent) {
                edges
                    .entry(parent.to_string())
                    .or_default()
                    .push(child.to_string());
                if let Some(rank) = src.get("taxon_rank").and_then(Value::as_str) {
                    self.ranks.insert(child.to_string(), rank.to_string());
                }
            }
        }
        if hits.len() < CHILD_PAGE {
            return;
        }
        next.push(ChildQuery {
            parents: query.parents,
            search_after: hits.last().and_then(|hit| hit.get("sort")).cloned(),
        });
    }

    /// Record species counts for `ids` and add a node for each taxon with at least one species.
    ///
    /// All count chunks go in one `_msearch`.
    async fn register_taxa(&mut self, ids: &[String]) -> Result<(), String> {
        if ids.is_empty() {
            return Ok(());
        }
        let scope = CountScope {
            rank: self.scope.leaf_rank,
            base_query: Some(self.scope.base_query),
        };
        let chunks: Vec<&[String]> = ids.chunks(COUNT_CHUNK).collect();
        let bodies: Vec<Value> = chunks
            .iter()
            .map(|chunk| candidate_count_body(self.scope.root_id, &scope, chunk, &[]))
            .collect();
        let responses = self.search_many(&bodies).await?;
        for (chunk, response) in chunks.into_iter().zip(responses) {
            let counts = parse_candidate_counts(&response?, chunk, &[]);
            for id in chunk {
                let match_count = counts.counts.get(id).copied().unwrap_or(0);
                if match_count > 0 {
                    self.nodes.insert(
                        id.clone(),
                        CollapseNode {
                            match_count,
                            children: Vec::new(),
                        },
                    );
                }
            }
        }
        Ok(())
    }
}

/// One child-lookup request: a batch of parents, and the cursor for the next page if any.
struct ChildQuery {
    parents: Vec<String>,
    search_after: Option<Value>,
}

impl ChildQuery {
    /// The `_search` body for this page of children.
    fn body(&self) -> Value {
        let mut body = json!({
            "size": CHILD_PAGE,
            "query": { "terms": { "parent": self.parents } },
            "_source": ["taxon_id", "parent", "taxon_rank"],
            "sort": [{ "taxon_id": "asc" }]
        });
        if let Some(cursor) = &self.search_after {
            body["search_after"] = cursor.clone();
        }
        body
    }

    /// Whether a failed first page can be retried as two smaller batches.
    fn can_halve(&self) -> bool {
        self.search_after.is_none() && self.parents.len() > 1
    }

    /// Split a first-page query into two batches of parents.
    fn halve(self) -> (Self, Self) {
        let half = self.parents.len() / 2;
        let (first, second) = self.parents.split_at(half);
        (
            Self {
                parents: first.to_vec(),
                search_after: None,
            },
            Self {
                parents: second.to_vec(),
                search_after: None,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn lean_nodes_count_shared_ancestors_once_per_path() {
        let paths = vec![
            path(&["a", "f", "o"]),
            path(&["b", "f", "o"]),
            path(&["c", "o"]),
        ];
        let nodes = lean_nodes_from_paths(&paths);
        assert_eq!(nodes["o"].match_count, 3);
        assert_eq!(nodes["f"].match_count, 2);
        assert_eq!(nodes["a"].match_count, 1);
    }

    #[test]
    fn lean_nodes_add_each_child_edge_once_and_sort_children() {
        let paths = vec![
            path(&["b", "f", "o"]),
            path(&["a", "f", "o"]),
            path(&["a", "f", "o"]),
        ];
        let nodes = lean_nodes_from_paths(&paths);
        assert_eq!(nodes["f"].children, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(nodes["o"].children, vec!["f".to_string()]);
    }

    #[test]
    fn lean_scan_truncates_at_root_and_maps_lowercase_ancestors() {
        let mut scan = LeanScan::new("Root");
        scan.absorb(&json!({
            "taxon_id": "leaf1",
            "parent": "anc_x",
            "lineage": [
                {"taxon_id": "leaf1"},
                {"taxon_id": "anc_x"},
                {"taxon_id": "Root"},
                {"taxon_id": "above"}
            ]
        }));
        scan.absorb(&json!({
            "taxon_id": "ANC_X",
            "parent": "Root",
            "lineage": [{"taxon_id": "ANC_X"}, {"taxon_id": "Root"}]
        }));
        let nodes = scan.into_nodes();
        assert!(!nodes.contains_key("above"));
        assert_eq!(nodes["Root"].match_count, 2);
        assert_eq!(nodes["anc_x"].match_count, 2);
        assert_eq!(nodes["Root"].children, vec!["anc_x".to_string()]);
    }

    #[test]
    fn lean_scan_skips_leaves_whose_lineage_misses_root() {
        let mut scan = LeanScan::new("Root");
        scan.absorb(&json!({
            "taxon_id": "stray",
            "lineage": [{"taxon_id": "stray"}, {"taxon_id": "elsewhere"}]
        }));
        assert!(scan.into_nodes().is_empty());
    }

    #[test]
    fn collapse_rank_at_or_above_query_rank_is_accepted() {
        assert!(validate_collapse_rank("genus", "species").is_ok());
        assert!(validate_collapse_rank("species", "species").is_ok());
    }

    #[test]
    fn collapse_rank_finer_than_query_rank_is_rejected() {
        let error = validate_collapse_rank("species", "genus").unwrap_err();
        assert!(error.contains("finer than the query rank"));
    }

    #[test]
    fn unknown_collapse_rank_is_rejected() {
        let error = validate_collapse_rank("nonsense", "species").unwrap_err();
        assert!(error.contains("not a known rank"));
    }
}
