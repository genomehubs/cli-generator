//! Plan which clades of a taxon tree to draw expanded within a leaf budget.
//!
//! Expansion starts at the root and repeatedly opens the largest open clade until
//! the budget is spent. Clades on a path to a target are opened first. An ancestor of
//! a target always shows its target-bearing children and keeps room to open them.
//! Other children that do not fit are merged into one group tip.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};

/// A taxon with the fields needed to plan its collapse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollapseNode {
    /// Species under this taxon. A species counts as 1.
    pub species_count: u64,
    /// Direct child taxon IDs.
    pub children: Vec<String>,
}

/// One drawn tip in a collapsed tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollapsedTip {
    /// A taxon drawn as its own tip. `collapsed` is true when it has children that are not drawn.
    Taxon {
        taxon_id: String,
        collapsed: bool,
        direct_descendant_count: usize,
        species_count: u64,
    },
    /// The undrawn direct children of `parent_id`, merged into one tip.
    Group {
        parent_id: String,
        direct_descendant_count: usize,
        species_count: u64,
    },
}

/// The clades to expand and the tips to draw.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollapsePlan {
    /// Taxa whose direct children are drawn.
    pub expanded: BTreeSet<String>,
    /// Drawn tips, sorted by taxon ID (group tips use their parent ID).
    pub tips: Vec<CollapsedTip>,
}

type Priority = (bool, u64, Reverse<String>);

struct Focus {
    on_path: HashSet<String>,
}

/// Plan an expansion of `root_id` that draws at most `leaf_target` tips.
///
/// `target_ids` and their ancestors are never collapsed away, and the budget applies to
/// targets too. Returns an error when the root or a target is not in `nodes`, or a
/// child reference is missing.
pub fn plan_collapse(
    nodes: &HashMap<String, CollapseNode>,
    root_id: &str,
    target_ids: &[String],
    leaf_target: usize,
) -> Result<CollapsePlan, String> {
    let root = lookup(nodes, root_id)?;
    let focus = focus_for(nodes, target_ids)?;
    let budget = leaf_target.max(1);
    let mut plan = CollapsePlan::default();
    let mut open = BinaryHeap::new();
    offer(nodes, root_id, &focus, &mut open, &mut plan)?;
    let mut tip_count = 1usize;
    if root.children.is_empty() {
        return finish(nodes, plan, open);
    }

    while let Some(top) = open.pop() {
        let id = priority_id(&top).to_string();
        let node = lookup(nodes, &id)?;
        let ranked = ranked_children(nodes, node, &focus)?;
        let available = (budget + 1).saturating_sub(tip_count);
        let path_children = ranked
            .iter()
            .filter(|child| focus.on_path.contains(priority_id(child)))
            .count();
        let path_fanout = path_child_fanout(nodes, &ranked, &focus)?;
        let Some(shown) = shown_child_count(
            &focus,
            &id,
            node.children.len(),
            path_children,
            path_fanout,
            available,
        ) else {
            open.push(top);
            break;
        };
        let (drawn, hidden) = ranked.split_at(shown);
        plan.expanded.insert(id.clone());
        for child in drawn {
            offer(nodes, priority_id(child), &focus, &mut open, &mut plan)?;
        }
        if !hidden.is_empty() {
            plan.tips.push(group_tip(&id, hidden));
        }
        tip_count = tip_count - 1 + shown + usize::from(!hidden.is_empty());
    }
    finish(nodes, plan, open)
}

fn lookup<'a>(
    nodes: &'a HashMap<String, CollapseNode>,
    id: &str,
) -> Result<&'a CollapseNode, String> {
    nodes
        .get(id)
        .ok_or_else(|| format!("unknown taxon {id} in tree"))
}

fn parent_index(nodes: &HashMap<String, CollapseNode>) -> HashMap<&str, &str> {
    nodes
        .iter()
        .flat_map(|(parent, node)| {
            node.children
                .iter()
                .map(move |child| (child.as_str(), parent.as_str()))
        })
        .collect()
}

fn focus_for(
    nodes: &HashMap<String, CollapseNode>,
    target_ids: &[String],
) -> Result<Focus, String> {
    let parents = parent_index(nodes);
    let mut on_path = HashSet::new();
    for target in target_ids {
        lookup(nodes, target)?;
        let mut current = Some(target.as_str());
        while let Some(id) = current {
            if !on_path.insert(id.to_string()) {
                break;
            }
            current = parents.get(id).copied();
        }
    }
    Ok(Focus { on_path })
}

fn priority(id: &str, node: &CollapseNode, focus: &Focus) -> Priority {
    (
        focus.on_path.contains(id),
        node.species_count,
        Reverse(id.to_string()),
    )
}

fn priority_id(priority: &Priority) -> &str {
    &priority.2 .0
}

fn ranked_children(
    nodes: &HashMap<String, CollapseNode>,
    parent: &CollapseNode,
    focus: &Focus,
) -> Result<Vec<Priority>, String> {
    let mut ranked = parent
        .children
        .iter()
        .map(|child_id| Ok(priority(child_id, lookup(nodes, child_id)?, focus)))
        .collect::<Result<Vec<_>, String>>()?;
    ranked.sort_by(|a, b| b.cmp(a));
    Ok(ranked)
}

/// Largest direct-child count among children on a path to a target.
fn path_child_fanout(
    nodes: &HashMap<String, CollapseNode>,
    ranked: &[Priority],
    focus: &Focus,
) -> Result<usize, String> {
    let mut fanout = 0;
    for child in ranked
        .iter()
        .filter(|child| focus.on_path.contains(priority_id(child)))
    {
        fanout = fanout.max(lookup(nodes, priority_id(child))?.children.len());
    }
    Ok(fanout)
}

/// Number of direct children to draw, or `None` when the clade cannot be expanded.
///
/// An ancestor of a target keeps `path_fanout` slots free so the target's own children
/// can still be drawn once it is opened.
fn shown_child_count(
    focus: &Focus,
    id: &str,
    children_count: usize,
    path_children: usize,
    path_fanout: usize,
    available: usize,
) -> Option<usize> {
    if children_count <= available {
        return Some(children_count);
    }
    let room = available.saturating_sub(1);
    if focus.on_path.contains(id) {
        let spare = room.saturating_sub(path_fanout);
        return Some(spare.max(path_children).min(children_count));
    }
    (room >= 1).then_some(room)
}

/// Draw a taxon as a leaf, or queue it for expansion when it has children.
fn offer(
    nodes: &HashMap<String, CollapseNode>,
    id: &str,
    focus: &Focus,
    open: &mut BinaryHeap<Priority>,
    plan: &mut CollapsePlan,
) -> Result<(), String> {
    let node = lookup(nodes, id)?;
    if node.children.is_empty() {
        plan.tips.push(taxon_tip(id, node));
    } else {
        open.push(priority(id, node, focus));
    }
    Ok(())
}

fn taxon_tip(id: &str, node: &CollapseNode) -> CollapsedTip {
    CollapsedTip::Taxon {
        taxon_id: id.to_string(),
        collapsed: !node.children.is_empty(),
        direct_descendant_count: node.children.len(),
        species_count: node.species_count,
    }
}

fn group_tip(parent_id: &str, hidden: &[Priority]) -> CollapsedTip {
    CollapsedTip::Group {
        parent_id: parent_id.to_string(),
        direct_descendant_count: hidden.len(),
        species_count: hidden.iter().map(|child| child.1).sum(),
    }
}

/// Draw the still-open clades as collapsed tips and sort the tips.
fn finish(
    nodes: &HashMap<String, CollapseNode>,
    mut plan: CollapsePlan,
    open: BinaryHeap<Priority>,
) -> Result<CollapsePlan, String> {
    for entry in open {
        let id = priority_id(&entry);
        plan.tips.push(taxon_tip(id, lookup(nodes, id)?));
    }
    plan.tips.sort_by(|a, b| tip_key(a).cmp(tip_key(b)));
    Ok(plan)
}

fn tip_key(tip: &CollapsedTip) -> &str {
    match tip {
        CollapsedTip::Taxon { taxon_id, .. } => taxon_id,
        CollapsedTip::Group { parent_id, .. } => parent_id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(species_count: u64, children: &[&str]) -> CollapseNode {
        CollapseNode {
            species_count,
            children: children.iter().map(|child| child.to_string()).collect(),
        }
    }

    fn tree(entries: &[(&str, CollapseNode)]) -> HashMap<String, CollapseNode> {
        entries
            .iter()
            .map(|(id, node)| (id.to_string(), node.clone()))
            .collect()
    }

    fn species_total(plan: &CollapsePlan) -> u64 {
        plan.tips
            .iter()
            .map(|tip| match tip {
                CollapsedTip::Taxon { species_count, .. }
                | CollapsedTip::Group { species_count, .. } => *species_count,
            })
            .sum()
    }

    fn collapsed_taxon(plan: &CollapsePlan, wanted: &str) -> Option<usize> {
        plan.tips.iter().find_map(|tip| match tip {
            CollapsedTip::Taxon {
                taxon_id,
                collapsed: true,
                direct_descendant_count,
                ..
            } if taxon_id == wanted => Some(*direct_descendant_count),
            _ => None,
        })
    }

    fn two_level_tree() -> HashMap<String, CollapseNode> {
        tree(&[
            ("R", node(100, &["A", "B"])),
            ("A", node(60, &["a1", "a2"])),
            ("a1", node(30, &[])),
            ("a2", node(30, &[])),
            ("B", node(40, &["b1", "b2"])),
            ("b1", node(20, &[])),
            ("b2", node(20, &[])),
        ])
    }

    #[test]
    fn expands_largest_clade_first_within_budget() {
        let plan = plan_collapse(&two_level_tree(), "R", &[], 3).unwrap();
        assert!(plan.expanded.contains("R") && plan.expanded.contains("A"));
        assert_eq!(plan.tips.len(), 3);
        assert_eq!(collapsed_taxon(&plan, "B"), Some(2));
        assert_eq!(species_total(&plan), 100);
    }

    #[test]
    fn leaves_clade_collapsed_when_children_do_not_fit() {
        let plan = plan_collapse(&two_level_tree(), "R", &[], 2).unwrap();
        assert_eq!(plan.expanded.iter().collect::<Vec<_>>(), vec!["R"]);
        assert_eq!(collapsed_taxon(&plan, "A"), Some(2));
        assert_eq!(collapsed_taxon(&plan, "B"), Some(2));
        assert_eq!(species_total(&plan), 100);
    }

    #[test]
    fn single_tip_budget_collapses_root() {
        let plan = plan_collapse(&two_level_tree(), "R", &[], 1).unwrap();
        assert!(plan.expanded.is_empty());
        assert_eq!(collapsed_taxon(&plan, "R"), Some(2));
    }

    #[test]
    fn polytomy_groups_remainder_and_keeps_target_expanded() {
        let mut entries: Vec<(String, CollapseNode)> = (0..5000)
            .map(|index| (format!("l{index:04}"), node(1, &[])))
            .collect();
        let leaf_ids: Vec<String> = entries.iter().map(|(id, _)| id.clone()).collect();
        let children: Vec<&str> = leaf_ids.iter().map(String::as_str).chain(["T"]).collect();
        entries.push(("R".to_string(), node(5030, &children)));
        entries.push(("T".to_string(), node(30, &["t1", "t2", "t3"])));
        for id in ["t1", "t2", "t3"] {
            entries.push((id.to_string(), node(10, &[])));
        }
        let nodes: HashMap<String, CollapseNode> = entries.into_iter().collect();

        let plan = plan_collapse(&nodes, "R", &["T".to_string()], 10).unwrap();

        assert!(plan.expanded.contains("T"));
        assert_eq!(collapsed_taxon(&plan, "T"), None);
        assert!(plan.tips.iter().any(|tip| matches!(
            tip,
            CollapsedTip::Group { parent_id, direct_descendant_count: 4995, species_count: 4995 }
                if parent_id == "R"
        )));
        assert_eq!(species_total(&plan), 5030);
    }
}
