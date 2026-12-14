//! Summaries of collapsed tree tips, aggregated from each tip's direct children.
//!
//! A collapsed tip has no drawn descendants, so its category and values come from one ES
//! aggregation keyed on `parent`. Enum-ordered categories take the best value, other
//! categories take the dominant value or a mixed marker, and numeric attributes take a range.

use std::collections::HashMap;

use serde_json::{json, Value};

use crate::es_client;
use crate::AppState;

/// Parent taxa per `parent` terms query; keeps the bucket count under ES `search.max_buckets`.
const PARENT_CHUNK: usize = 100;
/// Distinct categorical values kept per parent and attribute.
pub(super) const CATEGORY_VALUE_LIMIT: usize = 100;
/// Attribute types with a numeric `<type>_value` field.
const NUMERIC_TYPES: [&str; 5] = ["long", "integer", "float", "double", "half_float"];
/// Representative taxa kept per collapsed tip for PhyloPic lookup.
pub(super) const REPRESENTATIVES_PER_TIP: usize = 3;
/// Direct children, in taxon id order, from which representatives are spread.
const REPRESENTATIVE_WINDOW: usize = 30;

/// An attribute whose direct children are summarised for each collapsed tip.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChildField {
    pub(super) field: String,
    /// Declared enum, best first. `None` for categories without one.
    pub(super) enum_order: Option<Vec<String>>,
    pub(super) categorical: bool,
    /// Path of the numeric `<type>_value` field, when the attribute is numeric.
    pub(super) numeric_path: Option<String>,
}

impl ChildField {
    /// A field with no summaries requested yet.
    pub(super) fn new(field: &str) -> Self {
        Self {
            field: field.to_string(),
            enum_order: None,
            categorical: false,
            numeric_path: None,
        }
    }
}

/// The category a collapsed tip takes from its children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CategorySummary {
    /// The best (enum) or most common (free text) child value. For taxon-rank categories this is the taxon ID.
    pub(super) value: String,
    /// Display name of `value` for taxon-rank categories, e.g. the scientific name of the taxon ID.
    pub(super) label: Option<String>,
    /// True when children hold more than one distinct value.
    pub(super) mixed: bool,
}

/// What one collapsed tip takes from its children for one attribute.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ChildSummary {
    pub(super) category: Option<CategorySummary>,
    /// Smallest and largest child `_value`, for numeric attributes.
    pub(super) value_range: Option<(f64, f64)>,
    /// Smallest child `min` and largest child `max`, for numeric attributes.
    pub(super) extent: Option<(f64, f64)>,
}

/// The ES path of the numeric value field for an attribute type, or `None` for other types.
pub(super) fn numeric_value_path(attribute_type: &str) -> Option<String> {
    NUMERIC_TYPES
        .contains(&attribute_type)
        .then(|| format!("attributes.{attribute_type}_value"))
}

/// Build one request that summarises each field over the attributes of each `parent`'s children.
pub(super) fn child_summary_body(parents: &[String], fields: &[ChildField]) -> Value {
    let per_field: serde_json::Map<String, Value> = fields
        .iter()
        .enumerate()
        .map(|(index, field)| (field_agg_name(index), field_aggs(field)))
        .collect();
    json!({
        "size": 0,
        "query": { "terms": { "parent": parents } },
        "aggs": {
            "by_parent": {
                "terms": { "field": "parent", "size": parents.len() },
                "aggs": per_field
            }
        }
    })
}

/// The aggregation name for the field at `index` in the request.
fn field_agg_name(index: usize) -> String {
    format!("f{index}")
}

/// The nested attribute filter for one field, with its category and range sub-aggregations.
fn field_aggs(field: &ChildField) -> Value {
    let mut scope_aggs = serde_json::Map::new();
    if field.categorical {
        scope_aggs.insert(
            "values".to_string(),
            json!({ "terms": { "field": "attributes.keyword_value", "size": CATEGORY_VALUE_LIMIT } }),
        );
    }
    if let Some(path) = &field.numeric_path {
        scope_aggs.insert("value_min".to_string(), json!({ "min": { "field": path } }));
        scope_aggs.insert("value_max".to_string(), json!({ "max": { "field": path } }));
        scope_aggs.insert(
            "extent_min".to_string(),
            json!({ "min": { "field": "attributes.min" } }),
        );
        scope_aggs.insert(
            "extent_max".to_string(),
            json!({ "max": { "field": "attributes.max" } }),
        );
    }
    json!({
        "nested": { "path": "attributes" },
        "aggs": {
            "scope": {
                "filter": { "term": { "attributes.key": field.field } },
                "aggs": scope_aggs
            }
        }
    })
}

/// Read each parent's child summaries from a response built by [`child_summary_body`].
pub(super) fn parse_child_summaries(
    response: &Value,
    fields: &[ChildField],
) -> HashMap<String, HashMap<String, ChildSummary>> {
    let buckets = response
        .pointer("/aggregations/by_parent/buckets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    buckets
        .iter()
        .filter_map(|bucket| {
            let parent = bucket.get("key")?.as_str()?;
            let summaries: HashMap<String, ChildSummary> = fields
                .iter()
                .enumerate()
                .filter_map(|(index, field)| {
                    let scope = bucket.get(field_agg_name(index))?.get("scope")?;
                    summarise_scope(scope, field).map(|summary| (field.field.clone(), summary))
                })
                .collect();
            (!summaries.is_empty()).then(|| (parent.to_string(), summaries))
        })
        .collect()
}

/// Summarise one field's scope bucket, or `None` when no child carries the attribute.
fn summarise_scope(scope: &Value, field: &ChildField) -> Option<ChildSummary> {
    let category = field
        .categorical
        .then(|| choose_category(&value_counts(scope), field.enum_order.as_deref()))
        .flatten();
    if field.numeric_path.is_none() {
        return category.is_some().then_some(ChildSummary {
            category,
            value_range: None,
            extent: None,
        });
    }
    let value_range = scope_pair(scope, "value_min", "value_max");
    let extent = scope_pair(scope, "extent_min", "extent_max");
    (category.is_some() || value_range.is_some()).then_some(ChildSummary {
        category,
        value_range,
        extent,
    })
}

/// The `(min, max)` values of two named sub-aggregations, or `None` when either is empty.
fn scope_pair(scope: &Value, min_name: &str, max_name: &str) -> Option<(f64, f64)> {
    let min = scope.pointer(&format!("/{min_name}/value"))?.as_f64()?;
    let max = scope.pointer(&format!("/{max_name}/value"))?.as_f64()?;
    Some((min, max))
}

/// The `(value, child count)` pairs of a categorical terms sub-aggregation.
pub(super) fn value_counts(scope: &Value) -> Vec<(String, u64)> {
    scope
        .pointer("/values/buckets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|bucket| {
            let value = bucket.get("key")?.as_str()?;
            let count = bucket.get("doc_count")?.as_u64()?;
            Some((value.to_string(), count))
        })
        .collect()
}

/// Choose a category from `(value, child count)` pairs.
///
/// With an enum, the earliest enum entry present wins; unlisted values rank last. Without
/// one, the most common value wins (ties go to the smaller value). `mixed` is set whenever
/// more than one value is present, so the renderer can flag ambiguous collapsed tips.
pub(super) fn choose_category(
    counts: &[(String, u64)],
    enum_order: Option<&[String]>,
) -> Option<CategorySummary> {
    let present: Vec<&(String, u64)> = counts.iter().filter(|(_, count)| *count > 0).collect();
    let mixed = present.len() > 1;
    let value = match enum_order {
        Some(order) => best_enum_value(&present, order)?,
        None => present
            .iter()
            .min_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)))
            .map(|(value, _)| value.clone())?,
    };
    Some(CategorySummary {
        value,
        label: None,
        mixed,
    })
}

/// The present value earliest in `order`, returned with the enum's own spelling.
fn best_enum_value(present: &[&(String, u64)], order: &[String]) -> Option<String> {
    let rank_of = |value: &str| {
        order
            .iter()
            .position(|entry| entry.eq_ignore_ascii_case(value))
            .unwrap_or(usize::MAX)
    };
    present
        .iter()
        .map(|(value, _)| value.as_str())
        .min_by(|left, right| {
            rank_of(left)
                .cmp(&rank_of(right))
                .then_with(|| left.cmp(right))
        })
        .map(|value| {
            order
                .get(rank_of(value))
                .cloned()
                .unwrap_or_else(|| value.to_string())
        })
}

/// Summarise the direct children of each collapsed tip, in batched requests.
///
/// Returns the summaries keyed by tip id, and the summed ES time in ms.
pub(super) async fn fetch_child_summaries(
    state: &AppState,
    index: &str,
    parents: &[String],
    fields: &[ChildField],
) -> Result<(HashMap<String, HashMap<String, ChildSummary>>, u64), String> {
    let mut summaries = HashMap::new();
    let mut took = 0;
    if fields.is_empty() {
        return Ok((summaries, took));
    }
    for chunk in parents.chunks(PARENT_CHUNK) {
        let body = child_summary_body(chunk, fields);
        let resp = es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
        took += resp.get("took").and_then(Value::as_u64).unwrap_or(0);
        summaries.extend(parse_child_summaries(&resp, fields));
    }
    Ok((summaries, took))
}

/// Build one request that samples the first taxon ids of each `parent`'s direct children.
pub(super) fn representative_body(parents: &[String]) -> Value {
    json!({
        "size": 0,
        "query": { "terms": { "parent": parents } },
        "aggs": {
            "by_parent": {
                "terms": { "field": "parent", "size": parents.len() },
                "aggs": {
                    "sample": {
                        "top_hits": {
                            "size": REPRESENTATIVE_WINDOW,
                            "sort": [{ "taxon_id": "asc" }],
                            "_source": ["taxon_id"]
                        }
                    }
                }
            }
        }
    })
}

/// Read each parent's sampled child taxon ids, in the order the request returned them.
pub(super) fn parse_representatives(response: &Value) -> HashMap<String, Vec<String>> {
    let buckets = response
        .pointer("/aggregations/by_parent/buckets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    buckets
        .iter()
        .filter_map(|bucket| {
            let parent = bucket.get("key")?.as_str()?;
            let hits = bucket.pointer("/sample/hits/hits")?.as_array()?;
            let taxa: Vec<String> = hits
                .iter()
                .filter_map(|hit| hit.pointer("/_source/taxon_id")?.as_str())
                .map(str::to_string)
                .collect();
            (!taxa.is_empty()).then(|| (parent.to_string(), taxa))
        })
        .collect()
}

/// Pick up to `count` ids evenly spaced through `sorted_ids`, so they span the children's id range.
pub(super) fn spread_picks(sorted_ids: &[String], count: usize) -> Vec<String> {
    if sorted_ids.len() <= count {
        return sorted_ids.to_vec();
    }
    (0..count)
        .map(|index| sorted_ids[index * sorted_ids.len() / count].clone())
        .collect()
}

/// Choose representative taxa for each collapsed tip from its direct children, in batched requests.
///
/// Returns the representatives keyed by tip id, and the summed ES time in ms.
pub(super) async fn fetch_representatives(
    state: &AppState,
    index: &str,
    parents: &[String],
) -> Result<(HashMap<String, Vec<String>>, u64), String> {
    let mut representatives = HashMap::new();
    let mut took = 0;
    for chunk in parents.chunks(PARENT_CHUNK) {
        let body = representative_body(chunk);
        let resp = es_client::execute_search(&state.client, &state.es_base, index, &body).await?;
        took += resp.get("took").and_then(Value::as_u64).unwrap_or(0);
        for (parent, taxa) in parse_representatives(&resp) {
            representatives.insert(parent, spread_picks(&taxa, REPRESENTATIVES_PER_TIP));
        }
    }
    Ok((representatives, took))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(pairs: &[(&str, u64)]) -> Vec<(String, u64)> {
        pairs.iter().map(|(v, n)| (v.to_string(), *n)).collect()
    }

    fn enum_of(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn enum_category_takes_earliest_present_value_and_flags_mixed() {
        let order = enum_of(&["complete genome", "chromosome", "scaffold", "contig"]);
        let present = counts(&[("contig", 5), ("Chromosome", 2)]);
        assert_eq!(
            choose_category(&present, Some(&order)),
            Some(CategorySummary {
                value: "chromosome".to_string(),
                label: None,
                mixed: true
            })
        );
    }

    #[test]
    fn dominant_category_takes_most_children_and_ties_go_to_smaller_value() {
        let present = counts(&[("kenya", 3), ("chad", 3), ("mali", 1)]);
        assert_eq!(
            choose_category(&present, None),
            Some(CategorySummary {
                value: "chad".to_string(),
                label: None,
                mixed: true
            })
        );
    }

    #[test]
    fn single_value_category_is_not_mixed() {
        let single = counts(&[("kenya", 3)]);
        assert_eq!(
            choose_category(&single, None),
            Some(CategorySummary {
                value: "kenya".to_string(),
                label: None,
                mixed: false
            })
        );
    }

    #[test]
    fn category_is_none_when_no_child_has_a_value() {
        assert_eq!(choose_category(&[], None), None);
    }

    #[test]
    fn parse_reads_category_and_range_for_each_parent() {
        let fields = vec![
            ChildField {
                categorical: true,
                enum_order: Some(enum_of(&["chromosome", "scaffold"])),
                ..ChildField::new("assembly_level")
            },
            ChildField {
                numeric_path: numeric_value_path("float"),
                ..ChildField::new("genome_size")
            },
        ];
        let response = json!({
            "aggregations": { "by_parent": { "buckets": [{
                "key": "42",
                "doc_count": 2,
                "f0": { "doc_count": 2, "scope": {
                    "doc_count": 2,
                    "values": { "buckets": [{"key": "scaffold", "doc_count": 1}, {"key": "chromosome", "doc_count": 1}] }
                }},
                "f1": { "doc_count": 2, "scope": {
                    "doc_count": 2,
                    "value_min": { "value": 1.5 }, "value_max": { "value": 4.0 },
                    "extent_min": { "value": 0.9 }, "extent_max": { "value": 5.2 }
                }}
            }]}}
        });
        let summaries = parse_child_summaries(&response, &fields);
        let parent = &summaries["42"];
        assert_eq!(
            parent["assembly_level"].category,
            Some(CategorySummary {
                value: "chromosome".to_string(),
                label: None,
                mixed: true
            })
        );
        assert_eq!(parent["genome_size"].value_range, Some((1.5, 4.0)));
        assert_eq!(parent["genome_size"].extent, Some((0.9, 5.2)));
    }

    #[test]
    fn numeric_value_path_covers_only_numeric_types() {
        assert_eq!(
            numeric_value_path("float").as_deref(),
            Some("attributes.float_value")
        );
        assert_eq!(numeric_value_path("date"), None);
    }

    #[test]
    fn spread_picks_takes_evenly_spaced_ids_from_the_window() {
        let ids: Vec<String> = (1..=9).map(|n| n.to_string()).collect();
        assert_eq!(spread_picks(&ids, 3), vec!["1", "4", "7"]);
    }

    #[test]
    fn spread_picks_keeps_all_ids_when_few_children() {
        let ids = vec!["5".to_string(), "9".to_string()];
        assert_eq!(spread_picks(&ids, 3), ids);
    }

    #[test]
    fn parse_representatives_reads_sampled_taxon_ids_per_parent() {
        let response = json!({
            "aggregations": { "by_parent": { "buckets": [{
                "key": "42",
                "doc_count": 4,
                "sample": { "hits": { "hits": [
                    {"_source": {"taxon_id": "101"}},
                    {"_source": {"taxon_id": "102"}}
                ]}}
            }, {
                "key": "43",
                "doc_count": 0,
                "sample": { "hits": { "hits": [] } }
            }]}}
        });
        let parsed = parse_representatives(&response);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed["42"], vec!["101", "102"]);
    }
}
