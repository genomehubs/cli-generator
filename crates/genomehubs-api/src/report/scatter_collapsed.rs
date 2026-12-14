//! Per-group statistics for collapsed scatter clades, read in one Elasticsearch request.
//!
//! Each group is a filter: a point belongs to a group when its own taxon, or a taxon in its
//! lineage, is one of the group's members. Every group returns its point count, the quantile
//! band and median of each axis, a sample of points for fitting the kite, and its category.
//! The raw extent of each axis over the whole query is returned once for the frame.

use std::collections::BTreeSet;

use genomehubs_query::report::cat_alias::{group_for, CatGroup};
use genomehubs_query::report::display::COLLAPSE_SAMPLE_PER_GROUP;
use genomehubs_query::report::scatter_collapse::{Band, CollapseGroup};
use serde_json::{json, Map, Value};

use super::tree_collapsed::{choose_category, value_counts, CategorySummary, CATEGORY_VALUE_LIMIT};

/// Points per group returned for the kite fit.
pub(crate) const SAMPLE_PER_GROUP: usize = COLLAPSE_SAMPLE_PER_GROUP as usize;

/// The categorical value a collapsed group takes from its points.
pub(crate) enum GroupCategory<'a> {
    /// A keyword attribute, ordered by its declared enum when there is one. Raw values fold
    /// into the display labels of `groups`, as the point categories do.
    Attribute {
        field: &'a str,
        enum_order: Option<Vec<String>>,
        groups: Vec<CatGroup>,
    },
    /// The lineage ancestor at `rank`, named by its scientific name.
    Rank { rank: &'a str },
}

/// The two numeric axes a collapsed group is summarised on.
pub(crate) struct GroupAxes<'a> {
    pub(crate) x_field: &'a str,
    /// ES path of the numeric value of the x attribute, e.g. `attributes.float_value`.
    pub(crate) x_path: &'a str,
    pub(crate) y_field: &'a str,
    /// ES path of the numeric value of the y attribute.
    pub(crate) y_path: &'a str,
    /// Lower outlier quantile in percent. The upper bound is its complement.
    pub(crate) quantile_percent: f64,
}

/// The summary of one collapsed group.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GroupStats {
    pub(crate) key: String,
    pub(crate) count: u64,
    /// Quantile band of the x values, or `None` when no point has an x value.
    pub(crate) x: Option<Band>,
    /// Quantile band of the y values, or `None` when no point has a y value.
    pub(crate) y: Option<Band>,
    /// Up to [`SAMPLE_PER_GROUP`] points with both values present, sorted by taxon ID.
    pub(crate) sample: Vec<[f64; 2]>,
    /// The group's category, or `None` when no point carries one.
    pub(crate) category: Option<CategorySummary>,
}

/// The raw min and max of each axis over every point in the query.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RawExtent {
    pub(crate) x: (f64, f64),
    pub(crate) y: (f64, f64),
}

/// Build one search that summarises every group, plus the raw extent of the query.
///
/// Each group is a named filter under `groups`. The extent is computed over every point
/// matched by `base_query`, not only the grouped points.
pub(crate) fn group_stats_body(
    base_query: &Value,
    groups: &[CollapseGroup],
    axes: &GroupAxes,
    category: Option<&GroupCategory>,
) -> Value {
    let percents = percents(axes.quantile_percent);
    let filters: Map<String, Value> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| (group_name(index), member_query(&group.member_ids)))
        .collect();
    let mut group_aggs = Map::new();
    group_aggs.insert(
        "x_axis".into(),
        axis_aggs(axes.x_field, axes.x_path, &percents),
    );
    group_aggs.insert(
        "y_axis".into(),
        axis_aggs(axes.y_field, axes.y_path, &percents),
    );
    group_aggs.insert(
        "sample".into(),
        json!({
            "top_hits": {
                "size": SAMPLE_PER_GROUP,
                "sort": [{ "taxon_id": "asc" }],
                "_source": ["taxon_id", "attributes"]
            }
        }),
    );
    if let Some(category) = category {
        group_aggs.insert("category".into(), category_aggs(category));
    }
    json!({
        "size": 0,
        "query": base_query,
        "aggs": {
            "groups": {
                "filters": { "filters": filters },
                "aggs": group_aggs
            },
            "extent_x": extent_aggs(axes.x_field, axes.x_path),
            "extent_y": extent_aggs(axes.y_field, axes.y_path)
        }
    })
}

/// The terms aggregation of a group's category values, scoped to the matching attribute or lineage entries.
///
/// Taxon-rank values are keyed by taxon ID, with the scientific name as a single-bucket
/// sub-aggregation so the label is available without a second query.
fn category_aggs(category: &GroupCategory) -> Value {
    let (path, scope_filter, value_field) = match category {
        GroupCategory::Attribute { field, .. } => (
            "attributes",
            json!({ "term": { "attributes.key": field } }),
            "attributes.keyword_value",
        ),
        GroupCategory::Rank { rank } => (
            "lineage",
            json!({ "term": { "lineage.taxon_rank": rank } }),
            "lineage.taxon_id",
        ),
    };
    let mut values = json!({ "terms": { "field": value_field, "size": CATEGORY_VALUE_LIMIT } });
    if matches!(category, GroupCategory::Rank { .. }) {
        values["aggs"] = json!({
            "name": { "terms": { "field": "lineage.scientific_name", "size": 1 } }
        });
    }
    json!({
        "nested": { "path": path },
        "aggs": {
            "scope": {
                "filter": scope_filter,
                "aggs": { "values": values }
            }
        }
    })
}

/// Read the summary of each group from a response built by [`group_stats_body`].
pub(crate) fn parse_group_stats(
    response: &Value,
    groups: &[CollapseGroup],
    axes: &GroupAxes,
    category: Option<&GroupCategory>,
) -> Vec<GroupStats> {
    let x_key = value_key(axes.x_path);
    let y_key = value_key(axes.y_path);
    groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let bucket = response
                .pointer("/aggregations/groups/buckets")
                .and_then(|buckets| buckets.get(group_name(index)))
                .unwrap_or(&Value::Null);
            GroupStats {
                key: group.key.clone(),
                count: bucket.get("doc_count").and_then(Value::as_u64).unwrap_or(0),
                x: read_band(bucket, "x_axis", axes.quantile_percent),
                y: read_band(bucket, "y_axis", axes.quantile_percent),
                sample: read_sample(bucket, axes, x_key, y_key),
                category: read_category(bucket, category),
            }
        })
        .collect()
}

/// Read the raw extent of both axes from a response built by [`group_stats_body`].
///
/// Returns `None` when either axis has no values in the query.
pub(crate) fn parse_extent(response: &Value) -> Option<RawExtent> {
    Some(RawExtent {
        x: read_extent(response, "extent_x")?,
        y: read_extent(response, "extent_y")?,
    })
}

impl GroupStats {
    /// The response form of this group: count, both quantile bands, the category and the sample.
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "key": self.key,
            "count": self.count,
            "x": self.x.map(band_json),
            "y": self.y.map(band_json),
            "sample": self.sample,
            "category": self.category.as_ref().map(|category| json!({
                "value": category.value,
                "label": category.label,
                "mixed": category.mixed,
            })),
        })
    }
}

impl RawExtent {
    /// The response form of the extent: `{x: {min, max}, y: {min, max}}`.
    pub(crate) fn to_json(self) -> Value {
        json!({
            "x": { "min": self.x.0, "max": self.x.1 },
            "y": { "min": self.y.0, "max": self.y.1 },
        })
    }
}

fn band_json(band: Band) -> Value {
    json!({ "lower": band.lower, "median": band.median, "upper": band.upper })
}

fn group_name(index: usize) -> String {
    format!("g{index}")
}

/// The percentiles requested for an axis: the lower bound, the median and the upper bound.
fn percents(quantile_percent: f64) -> [f64; 3] {
    [quantile_percent, 50.0, 100.0 - quantile_percent]
}

/// The last segment of a value path, which names the value inside an attribute, e.g. `float_value`.
pub(super) fn value_key(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// A point belongs to a group through its own taxon ID or any taxon in its lineage.
///
/// Lineage IDs may be lowercased for placeholder taxa, so both spellings are matched.
fn member_query(member_ids: &[String]) -> Value {
    let spellings: BTreeSet<String> = member_ids
        .iter()
        .flat_map(|id| [id.clone(), id.to_lowercase()])
        .collect();
    let spellings: Vec<String> = spellings.into_iter().collect();
    json!({
        "bool": {
            "should": [
                { "terms": { "taxon_id": spellings } },
                { "nested": { "path": "lineage", "query": { "terms": { "lineage.taxon_id": spellings } } } }
            ],
            "minimum_should_match": 1
        }
    })
}

/// The attribute filter and quantile aggregation for one numeric axis.
fn axis_aggs(field: &str, path: &str, percents: &[f64]) -> Value {
    json!({
        "nested": { "path": "attributes" },
        "aggs": {
            "scope": {
                "filter": { "term": { "attributes.key": field } },
                "aggs": {
                    "pct": {
                        "percentiles": { "field": path, "percents": percents, "keyed": false }
                    }
                }
            }
        }
    })
}

/// The min and max aggregation of one numeric axis over the whole query.
fn extent_aggs(field: &str, path: &str) -> Value {
    json!({
        "nested": { "path": "attributes" },
        "aggs": {
            "scope": {
                "filter": { "term": { "attributes.key": field } },
                "aggs": {
                    "min": { "min": { "field": path } },
                    "max": { "max": { "field": path } }
                }
            }
        }
    })
}

/// The `(min, max)` of an extent aggregation, or `None` when the axis has no values.
fn read_extent(response: &Value, name: &str) -> Option<(f64, f64)> {
    let scope = response.pointer(&format!("/aggregations/{name}/scope"))?;
    let min = scope.pointer("/min/value")?.as_f64()?;
    let max = scope.pointer("/max/value")?.as_f64()?;
    Some((min, max))
}

/// The category of a group bucket, or `None` when no point carries one.
///
/// Keyword values are folded into their alias labels before the category is chosen, so
/// aliased spellings count as one category and do not make a group mixed.
fn read_category(bucket: &Value, category: Option<&GroupCategory>) -> Option<CategorySummary> {
    let category = category?;
    let scope = bucket.pointer("/category/scope")?;
    let (enum_order, groups) = match category {
        GroupCategory::Attribute {
            enum_order, groups, ..
        } => (enum_order.as_deref(), groups.as_slice()),
        GroupCategory::Rank { .. } => (None, &[][..]),
    };
    let counts = fold_counts(value_counts(scope), groups);
    let order = enum_order.map(|order| fold_order(order, groups));
    let mut summary = choose_category(&counts, order.as_deref())?;
    if matches!(category, GroupCategory::Rank { .. }) {
        summary.label = rank_name(scope, &summary.value);
    }
    Some(summary)
}

/// The scientific name recorded under a taxon ID bucket of a rank category scope.
fn rank_name(scope: &Value, taxon_id: &str) -> Option<String> {
    scope
        .pointer("/values/buckets")?
        .as_array()?
        .iter()
        .find(|bucket| bucket.get("key").and_then(Value::as_str) == Some(taxon_id))?
        .pointer("/name/buckets/0/key")?
        .as_str()
        .map(String::from)
}

/// The display label of a raw keyword value, or the value itself when no alias group holds it.
fn display_label(raw: &str, groups: &[CatGroup]) -> String {
    group_for(raw, groups).map_or_else(|| raw.to_string(), |group| group.label.clone())
}

/// Sum the counts of raw values that share a display label, keeping first-seen order.
fn fold_counts(counts: Vec<(String, u64)>, groups: &[CatGroup]) -> Vec<(String, u64)> {
    let mut folded: Vec<(String, u64)> = Vec::new();
    for (raw, count) in counts {
        let label = display_label(&raw, groups);
        match folded.iter_mut().find(|(existing, _)| *existing == label) {
            Some(entry) => entry.1 += count,
            None => folded.push((label, count)),
        }
    }
    folded
}

/// The enum order expressed in display labels, with each label listed once.
fn fold_order(order: &[String], groups: &[CatGroup]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for raw in order {
        let label = display_label(raw, groups);
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels
}

/// The quantile band of one axis from a group bucket, or `None` when the axis has no values.
fn read_band(bucket: &Value, axis: &str, quantile_percent: f64) -> Option<Band> {
    let values = bucket.pointer(&format!("/{axis}/scope/pct/values"))?;
    Some(Band {
        lower: percentile_value(values, quantile_percent)?,
        median: percentile_value(values, 50.0)?,
        upper: percentile_value(values, 100.0 - quantile_percent)?,
    })
}

/// The value at `percent` from an unkeyed `percentiles` result (`[{key, value}]`).
fn percentile_value(values: &Value, percent: f64) -> Option<f64> {
    values
        .as_array()?
        .iter()
        .find(|entry| {
            entry
                .get("key")
                .and_then(Value::as_f64)
                .is_some_and(|key| (key - percent).abs() < 1e-9)
        })?
        .get("value")?
        .as_f64()
}

/// The points in a group bucket that carry both axis values.
fn read_sample(bucket: &Value, axes: &GroupAxes, x_key: &str, y_key: &str) -> Vec<[f64; 2]> {
    let hits = bucket
        .pointer("/sample/hits/hits")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    hits.iter()
        .filter_map(|hit| hit.get("_source"))
        .filter_map(|source| {
            let x = attribute_value(source, axes.x_field, x_key)?;
            let y = attribute_value(source, axes.y_field, y_key)?;
            Some([x, y])
        })
        .collect()
}

/// The numeric value stored under `value_key` for the attribute named `field` in a document.
pub(super) fn attribute_value(source: &Value, field: &str, value_key: &str) -> Option<f64> {
    source
        .get("attributes")?
        .as_array()?
        .iter()
        .find(|attribute| attribute.get("key").and_then(Value::as_str) == Some(field))?
        .get(value_key)?
        .as_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axes() -> GroupAxes<'static> {
        GroupAxes {
            x_field: "genome_size",
            x_path: "attributes.float_value",
            y_field: "assembly_span",
            y_path: "attributes.long_value",
            quantile_percent: 2.5,
        }
    }

    fn group(key: &str, members: &[&str]) -> CollapseGroup {
        CollapseGroup {
            key: key.to_string(),
            member_ids: members.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn body_has_one_filter_per_group_and_shared_axis_aggs() {
        let groups = [group("a", &["a"]), group("root", &["b", "c"])];
        let body = group_stats_body(&json!({"match_all": {}}), &groups, &axes(), None);
        let filters = &body["aggs"]["groups"]["filters"]["filters"];
        assert_eq!(filters.as_object().unwrap().len(), 2);
        assert!(filters["g1"]["bool"]["should"][0]["terms"]["taxon_id"]
            .as_array()
            .unwrap()
            .contains(&json!("c")));
        assert_eq!(
            body["aggs"]["groups"]["aggs"]["x_axis"]["aggs"]["scope"]["aggs"]["pct"]["percentiles"]
                ["percents"],
            json!([2.5, 50.0, 97.5])
        );
    }

    #[test]
    fn body_adds_rank_category_and_query_extent() {
        let groups = [group("a", &["a"])];
        let category = GroupCategory::Rank { rank: "order" };
        let body = group_stats_body(&json!({"match_all": {}}), &groups, &axes(), Some(&category));
        let scope = &body["aggs"]["groups"]["aggs"]["category"]["aggs"]["scope"];
        assert_eq!(
            scope["filter"]["term"]["lineage.taxon_rank"],
            json!("order")
        );
        assert_eq!(
            scope["aggs"]["values"]["terms"]["field"],
            json!("lineage.taxon_id")
        );
        assert_eq!(
            scope["aggs"]["values"]["aggs"]["name"]["terms"]["field"],
            json!("lineage.scientific_name")
        );
        assert_eq!(
            body["aggs"]["extent_x"]["aggs"]["scope"]["aggs"]["min"]["min"]["field"],
            json!("attributes.float_value")
        );
    }

    #[test]
    fn category_is_mixed_when_group_holds_several_values() {
        let groups = [group("a", &["a"])];
        let category = GroupCategory::Attribute {
            field: "assembly_level",
            enum_order: None,
            groups: Vec::new(),
        };
        let response = json!({
            "aggregations": { "groups": { "buckets": {
                "g0": { "doc_count": 3, "category": { "scope": { "values": { "buckets": [
                    {"key": "chromosome", "doc_count": 2}, {"key": "contig", "doc_count": 1}
                ]}}}}
            }}}
        });
        let stats = parse_group_stats(&response, &groups, &axes(), Some(&category));
        assert_eq!(
            stats[0].category,
            Some(CategorySummary {
                value: "chromosome".to_string(),
                label: None,
                mixed: true
            })
        );
    }

    #[test]
    fn category_folds_aliased_values_into_one_label() {
        let groups = [group("a", &["a"])];
        let category = GroupCategory::Attribute {
            field: "assembly_level",
            enum_order: None,
            groups: vec![CatGroup {
                key: "chromosome".to_string(),
                label: "complete".to_string(),
                members: vec!["chromosome".to_string(), "complete genome".to_string()],
            }],
        };
        let response = json!({
            "aggregations": { "groups": { "buckets": {
                "g0": { "doc_count": 3, "category": { "scope": { "values": { "buckets": [
                    {"key": "chromosome", "doc_count": 2}, {"key": "complete genome", "doc_count": 1}
                ]}}}}
            }}}
        });
        let stats = parse_group_stats(&response, &groups, &axes(), Some(&category));
        assert_eq!(
            stats[0].category,
            Some(CategorySummary {
                value: "complete".to_string(),
                label: None,
                mixed: false
            })
        );
    }

    #[test]
    fn parse_extent_reads_raw_min_and_max_of_both_axes() {
        let response = json!({
            "aggregations": {
                "extent_x": { "scope": { "min": {"value": 1.0}, "max": {"value": 9.0} } },
                "extent_y": { "scope": { "min": {"value": 2.0}, "max": {"value": 8.0} } }
            }
        });
        assert_eq!(
            parse_extent(&response),
            Some(RawExtent {
                x: (1.0, 9.0),
                y: (2.0, 8.0)
            })
        );
    }

    #[test]
    fn member_query_matches_lowercase_lineage_spellings() {
        let query = member_query(&["anc_X".to_string()]);
        let lineage_terms =
            &query["bool"]["should"][1]["nested"]["query"]["terms"]["lineage.taxon_id"];
        assert!(lineage_terms.as_array().unwrap().contains(&json!("anc_x")));
    }

    #[test]
    fn parse_reads_band_count_and_sample_per_group() {
        let response = json!({
            "aggregations": { "groups": { "buckets": {
                "g0": {
                    "doc_count": 2,
                    "x_axis": { "scope": { "pct": { "values": [
                        {"key": 2.5, "value": 1.0}, {"key": 50.0, "value": 2.0}, {"key": 97.5, "value": 3.0}
                    ]}}},
                    "y_axis": { "scope": { "pct": { "values": [
                        {"key": 2.5, "value": 10.0}, {"key": 50.0, "value": 20.0}, {"key": 97.5, "value": 30.0}
                    ]}}},
                    "sample": { "hits": { "hits": [
                        { "_source": { "attributes": [
                            {"key": "genome_size", "float_value": 2.0},
                            {"key": "assembly_span", "long_value": 20.0}
                        ]}},
                        { "_source": { "attributes": [ {"key": "genome_size", "float_value": 5.0} ]}}
                    ]}}
                },
                "g1": { "doc_count": 0, "x_axis": { "scope": { "pct": { "values": [
                    {"key": 2.5, "value": null}, {"key": 50.0, "value": null}, {"key": 97.5, "value": null}
                ]}}}}
            }}}
        });
        let groups = [group("a", &["a"]), group("b", &["b"])];
        let stats = parse_group_stats(&response, &groups, &axes(), None);
        assert_eq!(stats[0].count, 2);
        assert_eq!(
            stats[0].x,
            Some(Band {
                lower: 1.0,
                median: 2.0,
                upper: 3.0
            })
        );
        assert_eq!(stats[0].sample, vec![[2.0, 20.0]]);
        assert_eq!(stats[1].count, 0);
        assert_eq!(stats[1].x, None);
        assert_eq!(stats[1].y, None);
    }
}
