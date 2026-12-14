//! Dataset-wide outliers for collapsed scatter reports.
//!
//! The binned counts say where every point lies. An occupied bin that no kite covers holds
//! outliers the kites miss. Those bins form one filter, and four distance sorts pick the points
//! furthest from the rest on each side of each axis, so the edges of the range come first.

use std::collections::BTreeSet;

use genomehubs_query::report::axis::Scale;
use genomehubs_query::report::cat_alias::CatGroup;
use serde_json::{json, Map, Value};

use super::scatter_collapsed::{attribute_value, value_key};

/// Maps a raw point to `(category ID, category label)`; the label is `None` when unavailable.
type PointCategory<'a> = dyn Fn(&Value, &[Value]) -> Option<(String, Option<String>)> + 'a;

/// The outlier budget is `scatter_threshold / BUDGET_DIVISOR`, so 20 gives 5%.
const BUDGET_DIVISOR: usize = 20;
/// The bin label for categories outside the listed groups; see `report_types` `show_other`.
const OTHER_LABEL: &str = "other";
/// The four distance sorts: the lowest and highest point on each axis.
/// Each entry is `(aggregation name, sorts on x, ascending)`.
const EXTREMES: [(&str, bool, bool); 4] = [
    ("x_lowest", true, true),
    ("x_highest", true, false),
    ("y_lowest", false, true),
    ("y_highest", false, false),
];

/// The extent of a bin, kite or region along one axis. Infinite bounds leave that side open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Span {
    pub(crate) lower: f64,
    pub(crate) upper: f64,
}

impl Span {
    fn is_bounded(self) -> bool {
        self.lower.is_finite() || self.upper.is_finite()
    }
}

/// An occupied bin of the scatter grid, with its point count.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cell {
    pub(crate) x: Span,
    pub(crate) y: Span,
    pub(crate) count: u64,
    /// The category key of the bin, or `None` for the overall grid.
    pub(crate) category: Option<String>,
}

/// The rectangle covered by one collapsed group's quantile bands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Kite {
    pub(crate) x: Span,
    pub(crate) y: Span,
    /// The group's category, or `None` when the group is mixed and covers every category.
    pub(crate) category: Option<String>,
}

/// A part of the plot searched for outliers, in axis space.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Region {
    pub(crate) x: Span,
    pub(crate) y: Span,
    pub(crate) category: Option<String>,
}

/// The numeric attribute paths and scales of the two axes.
pub(crate) struct OutlierAxes<'a> {
    pub(crate) x_field: &'a str,
    /// ES path of the numeric value of the x attribute, e.g. `attributes.long_value`.
    pub(crate) x_path: &'a str,
    pub(crate) y_field: &'a str,
    pub(crate) y_path: &'a str,
    /// Scale of the x axis, whose bins are in scaled space while ES stores raw values.
    pub(crate) x_scale: Scale,
    pub(crate) y_scale: Scale,
}

/// A keyword category that regions are restricted to, with the raw values of each label.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CategoryFilter<'a> {
    pub(crate) field: &'a str,
    pub(crate) groups: &'a [CatGroup],
}

/// Largest number of outlier points returned for a scatter whose threshold is `scatter_threshold`.
pub(crate) fn outlier_budget(scatter_threshold: usize) -> usize {
    (scatter_threshold / BUDGET_DIVISOR).max(1)
}

/// The occupied bins of the binned scatter, one set per category key when `per_category`.
///
/// Bin spans come from the bucket keys, which are evenly spaced histogram starts.
pub(crate) fn occupied_cells(report: &Value, per_category: bool) -> Vec<Cell> {
    let x_spans = x_keys(report)
        .map(|keys| bin_spans(&keys))
        .unwrap_or_default();
    let y_spans = y_keys(report)
        .map(|keys| bin_spans(&keys))
        .unwrap_or_default();
    if !per_category {
        let grid = grid_of(report.get("allYValues").unwrap_or(&Value::Null));
        return cells_from_grid(&grid, &x_spans, &y_spans, None);
    }
    let Some(by_label) = report.get("yValuesByCat").and_then(Value::as_object) else {
        return Vec::new();
    };
    by_label
        .iter()
        .flat_map(|(label, grid)| cells_from_grid(&grid_of(grid), &x_spans, &y_spans, Some(label)))
        .collect()
}

/// The rectangles of the collapsed groups that have both axis bands.
pub(crate) fn kite_rects(collapsed: &Value) -> Vec<Kite> {
    collapsed
        .get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(kite_of)
        .collect()
}

/// The occupied cells outside every kite, each one a region to search for outliers.
///
/// Returns no regions when there are no kites.
pub(crate) fn plan_regions(cells: &[Cell], kites: &[Kite]) -> Vec<Region> {
    if kites.is_empty() {
        return Vec::new();
    }
    cells
        .iter()
        .filter(|cell| cell.count > 0 && !kites.iter().any(|kite| covers(kite, cell)))
        .map(|cell| Region {
            x: cell.x,
            y: cell.y,
            category: cell.category.clone(),
        })
        .collect()
}

/// The ES body that finds the outliers in all regions, with four distance sorts.
///
/// The regions form one `should` filter. Each extreme aggregation returns the points furthest
/// from the rest on one side of one axis, so the edges of the range come first.
pub(crate) fn outlier_body(
    base_query: &Value,
    regions: &[Region],
    axes: &OutlierAxes,
    category: Option<CategoryFilter>,
    budget: usize,
) -> Value {
    let clauses: Vec<Value> = regions
        .iter()
        .map(|region| region_filter(region, axes, category))
        .collect();
    let size = (budget / EXTREMES.len()).max(1);
    let extremes: Map<String, Value> = EXTREMES
        .iter()
        .map(|&(name, on_x, ascending)| {
            let (field, path) = if on_x {
                (axes.x_field, axes.x_path)
            } else {
                (axes.y_field, axes.y_path)
            };
            let top_hits = json!({
                "size": size,
                "sort": [extreme_sort(field, path, ascending)],
                "_source": ["taxon_id", "attributes", "lineage"]
            });
            (name.to_string(), json!({ "top_hits": top_hits }))
        })
        .collect();
    json!({
        "size": 0,
        "query": base_query,
        "aggs": {
            "uncovered": {
                "filter": { "bool": { "should": clauses, "minimum_should_match": 1 } },
                "aggs": extremes
            }
        }
    })
}

/// A sort on one attribute's numeric value, through the nested attribute with the same key.
fn extreme_sort(field: &str, path: &str, ascending: bool) -> Value {
    let order = if ascending { "asc" } else { "desc" };
    json!({ path: {
        "order": order,
        "nested": {
            "path": "attributes",
            "filter": { "term": { "attributes.key": field } }
        }
    } })
}

/// Read the outlier points from a response built by [`outlier_body`].
///
/// The same taxon can be an extreme on both axes, so it is kept once.
pub(crate) fn parse_outliers(
    response: &Value,
    axes: &OutlierAxes,
    point_category: &PointCategory,
) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut points = Vec::new();
    for (name, _, _) in EXTREMES {
        let hits = response
            .pointer(&format!("/aggregations/uncovered/{name}/hits/hits"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for source in hits.filter_map(|hit| hit.get("_source")) {
            let Some((taxon_id, point)) = outlier_point(source, axes, point_category) else {
                continue;
            };
            if seen.insert(taxon_id) {
                points.push(point);
            }
        }
    }
    points
}

fn x_keys(report: &Value) -> Option<Vec<f64>> {
    report
        .get("buckets")?
        .as_array()?
        .iter()
        .map(|bucket| number_of(bucket.get("id")?))
        .collect()
}

fn y_keys(report: &Value) -> Option<Vec<f64>> {
    report
        .get("yBuckets")?
        .as_array()?
        .iter()
        .map(number_of)
        .collect()
}

fn number_of(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

/// The span of each bin, using the spacing of the first two keys.
fn bin_spans(keys: &[f64]) -> Vec<Span> {
    let width = match keys {
        [first, second, ..] => second - first,
        _ => return Vec::new(),
    };
    if width <= 0.0 {
        return Vec::new();
    }
    keys.iter()
        .map(|&key| Span {
            lower: key,
            upper: key + width,
        })
        .collect()
}

/// A `[x][y]` count grid from its JSON array of rows.
fn grid_of(value: &Value) -> Vec<Vec<u64>> {
    value
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|row| {
                    row.as_array()
                        .map(|counts| counts.iter().map(|c| c.as_u64().unwrap_or(0)).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn cells_from_grid(
    grid: &[Vec<u64>],
    x_spans: &[Span],
    y_spans: &[Span],
    category: Option<&str>,
) -> Vec<Cell> {
    let mut cells = Vec::new();
    for (x_index, row) in grid.iter().enumerate() {
        let Some(&x) = x_spans.get(x_index) else {
            continue;
        };
        for (y_index, &count) in row.iter().enumerate() {
            let Some(&y) = y_spans.get(y_index) else {
                continue;
            };
            if count > 0 {
                cells.push(Cell {
                    x,
                    y,
                    count,
                    category: category.map(str::to_string),
                });
            }
        }
    }
    cells
}

fn kite_of(group: &Value) -> Option<Kite> {
    Some(Kite {
        x: band_span(group.get("x")?)?,
        y: band_span(group.get("y")?)?,
        category: group_category(group),
    })
}

fn band_span(band: &Value) -> Option<Span> {
    Some(Span {
        lower: band.get("lower")?.as_f64()?,
        upper: band.get("upper")?.as_f64()?,
    })
}

/// The category a group covers, or `None` when it is mixed or has no category.
fn group_category(group: &Value) -> Option<String> {
    let category = group.get("category").filter(|value| !value.is_null())?;
    if category
        .get("mixed")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    category.get("value")?.as_str().map(str::to_string)
}

/// A zero-width span (a single-point kite) overlaps any span that contains it;
/// otherwise spans overlap only when they share interior, so touching bin edges do not count.
fn overlaps(a: Span, b: Span) -> bool {
    if a.lower == a.upper {
        return b.lower <= a.lower && a.lower <= b.upper;
    }
    if b.lower == b.upper {
        return a.lower <= b.lower && b.lower <= a.upper;
    }
    a.lower < b.upper && b.lower < a.upper
}

/// A kite covers a cell when their categories agree and their rectangles overlap.
///
/// A cell with no category, or a kite with none, is covered by any overlapping kite.
fn covers(kite: &Kite, cell: &Cell) -> bool {
    let same_category = match (&kite.category, &cell.category) {
        (Some(kite_category), Some(cell_category)) => {
            kite_category.eq_ignore_ascii_case(cell_category)
        }
        _ => true,
    };
    same_category && overlaps(kite.x, cell.x) && overlaps(kite.y, cell.y)
}

/// Bins are in scaled space (log10 or log2) while ES stores raw values, so convert the span back.
///
/// Sqrt bins are already keyed by raw value, so they pass through unchanged, as do infinite bounds.
fn raw_span(span: Span, scale: Scale) -> Span {
    let to_raw = |value: f64| -> f64 {
        if !value.is_finite() {
            return value;
        }
        match scale {
            Scale::Log | Scale::Log10 => 10f64.powf(value),
            Scale::Log2 => 2f64.powf(value),
            _ => value,
        }
    };
    Span {
        lower: to_raw(span.lower),
        upper: to_raw(span.upper),
    }
}

fn region_filter(region: &Region, axes: &OutlierAxes, category: Option<CategoryFilter>) -> Value {
    let mut clauses = vec![axis_clause(
        axes.x_field,
        axes.x_path,
        raw_span(region.x, axes.x_scale),
    )];
    if region.y.is_bounded() {
        clauses.push(axis_clause(
            axes.y_field,
            axes.y_path,
            raw_span(region.y, axes.y_scale),
        ));
    }
    if let (Some(filter), Some(label)) = (category, &region.category) {
        clauses.push(category_clause(filter, label));
    }
    json!({ "bool": { "filter": clauses } })
}

/// A range on one numeric attribute, with the key and the range in the same nested match.
fn axis_clause(field: &str, path: &str, span: Span) -> Value {
    let mut range = Map::new();
    if span.lower.is_finite() {
        range.insert("gte".into(), json!(span.lower));
    }
    if span.upper.is_finite() {
        range.insert("lt".into(), json!(span.upper));
    }
    json!({
        "nested": {
            "path": "attributes",
            "query": { "bool": { "filter": [
                { "term": { "attributes.key": field } },
                { "range": { path: Value::Object(range) } }
            ] } }
        }
    })
}

/// A keyword attribute matching any raw value of the category label.
///
/// The `other` bucket holds every raw value outside the listed groups, so it excludes them all.
fn category_clause(filter: CategoryFilter, label: &str) -> Value {
    let value_match = if is_other_bucket(label, filter.groups) {
        json!({ "bool": { "must_not": [
            { "terms": { "attributes.keyword_value": all_members(filter.groups) } }
        ] } })
    } else {
        json!({ "terms": { "attributes.keyword_value": members_of(label, filter.groups) } })
    };
    json!({
        "nested": {
            "path": "attributes",
            "query": { "bool": { "filter": [
                { "term": { "attributes.key": filter.field } },
                value_match
            ] } }
        }
    })
}

/// Whether `label` is the `other` bucket rather than a listed group.
fn is_other_bucket(label: &str, groups: &[CatGroup]) -> bool {
    label == OTHER_LABEL && !groups.iter().any(|group| group.label == OTHER_LABEL)
}

/// Every raw value folded into any group.
fn all_members(groups: &[CatGroup]) -> Vec<String> {
    groups
        .iter()
        .flat_map(|group| group.members.iter().cloned())
        .collect()
}

/// The raw values folded into `label`, or the label itself when it is not a group.
fn members_of(label: &str, groups: &[CatGroup]) -> Vec<String> {
    groups
        .iter()
        .find(|group| group.label == label)
        .map(|group| group.members.clone())
        .unwrap_or_else(|| vec![label.to_string()])
}

/// The taxon ID and output point for one hit, or `None` when a coordinate is missing.
fn outlier_point(
    source: &Value,
    axes: &OutlierAxes,
    point_category: &PointCategory,
) -> Option<(String, Value)> {
    let taxon_id = id_string(source.get("taxon_id")?)?;
    let attributes: &[Value] = source
        .get("attributes")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let x = attribute_value(source, axes.x_field, value_key(axes.x_path))?;
    let y = attribute_value(source, axes.y_field, value_key(axes.y_path))?;
    let (category, category_label) = match point_category(source, attributes) {
        Some((value, label)) => (Some(value), label),
        None => (None, None),
    };
    Some((
        taxon_id.clone(),
        json!({
            "x": x,
            "y": y,
            "category": category,
            "cat_label": category_label,
            "taxon_id": taxon_id
        }),
    ))
}

fn id_string(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(lower: f64, upper: f64) -> Span {
        Span { lower, upper }
    }

    fn cell(x: Span, y: Span, count: u64, category: Option<&str>) -> Cell {
        Cell {
            x,
            y,
            count,
            category: category.map(str::to_string),
        }
    }

    fn kite(x: Span, y: Span, category: Option<&str>) -> Kite {
        Kite {
            x,
            y,
            category: category.map(str::to_string),
        }
    }

    fn axes() -> OutlierAxes<'static> {
        OutlierAxes {
            x_field: "genome_size",
            x_path: "attributes.long_value",
            y_field: "assembly_span",
            y_path: "attributes.long_value",
            x_scale: Scale::Linear,
            y_scale: Scale::Linear,
        }
    }

    #[test]
    fn occupied_cells_use_bin_spans_and_skip_empty_bins() {
        let report = json!({
            "buckets": [{"id": "0.0"}, {"id": "10.0"}],
            "yBuckets": [0, 10],
            "allYValues": [[1, 0], [0, 2]]
        });
        assert_eq!(
            occupied_cells(&report, false),
            vec![
                cell(span(0.0, 10.0), span(0.0, 10.0), 1, None),
                cell(span(10.0, 20.0), span(10.0, 20.0), 2, None),
            ]
        );
    }

    #[test]
    fn kite_covers_touching_only_when_overlapping_and_same_category() {
        let keyed = kite(span(0.0, 10.0), span(0.0, 10.0), Some("A"));
        assert!(covers(
            &keyed,
            &cell(span(5.0, 15.0), span(5.0, 15.0), 1, Some("A"))
        ));
        assert!(!covers(
            &keyed,
            &cell(span(5.0, 15.0), span(5.0, 15.0), 1, Some("B"))
        ));
        assert!(!covers(
            &keyed,
            &cell(span(10.0, 20.0), span(0.0, 10.0), 1, Some("A"))
        ));
        let mixed = kite(span(0.0, 10.0), span(0.0, 10.0), None);
        assert!(covers(
            &mixed,
            &cell(span(5.0, 15.0), span(5.0, 15.0), 1, Some("B"))
        ));
    }

    #[test]
    fn plan_regions_searches_each_uncovered_cell_separately() {
        let kites = vec![
            kite(span(10.0, 20.0), span(10.0, 20.0), None),
            kite(span(30.0, 40.0), span(30.0, 40.0), None),
        ];
        let cells = vec![
            cell(span(0.0, 10.0), span(0.0, 10.0), 4, None),
            cell(span(20.0, 30.0), span(20.0, 30.0), 3, None),
            cell(span(10.0, 20.0), span(10.0, 20.0), 9, None),
        ];
        let regions = plan_regions(&cells, &kites);
        assert_eq!(regions.len(), 2);
        assert!(regions
            .iter()
            .any(|r| r.x == span(20.0, 30.0) && r.y == span(20.0, 30.0)));
        assert!(regions
            .iter()
            .any(|r| r.x == span(0.0, 10.0) && r.y == span(0.0, 10.0)));
    }

    #[test]
    fn far_out_cells_in_one_direction_each_keep_a_region() {
        let kites = vec![kite(span(0.0, 10.0), span(0.0, 10.0), None)];
        let cells = vec![
            cell(span(60.0, 70.0), span(0.0, 10.0), 2, None),
            cell(span(80.0, 90.0), span(20.0, 30.0), 5, None),
        ];
        let regions = plan_regions(&cells, &kites);
        assert_eq!(regions.len(), 2);
        assert!(regions.iter().any(|r| r.x == span(80.0, 90.0)));
    }

    #[test]
    fn kite_covers_bin_label_differing_only_in_case() {
        let kites = vec![kite(span(10.0, 20.0), span(10.0, 20.0), Some("scaffold"))];
        let cells = vec![cell(
            span(10.0, 20.0),
            span(10.0, 20.0),
            2,
            Some("Scaffold"),
        )];
        assert!(plan_regions(&cells, &kites).is_empty());
    }

    #[test]
    fn point_kite_inside_a_cell_covers_it() {
        let kites = vec![kite(span(15.0, 15.0), span(15.0, 15.0), None)];
        let cells = vec![cell(span(10.0, 20.0), span(10.0, 20.0), 2, None)];
        assert!(plan_regions(&cells, &kites).is_empty());
    }

    #[test]
    fn plan_regions_gives_no_regions_without_kites() {
        let cells = vec![cell(span(0.0, 10.0), span(0.0, 10.0), 4, None)];
        assert!(plan_regions(&cells, &[]).is_empty());
    }

    #[test]
    fn raw_span_converts_log10_bins_to_raw_values() {
        let raw = raw_span(span(8.0, 9.0), Scale::Log10);
        assert!((raw.lower - 1e8).abs() < 1.0);
        assert!((raw.upper - 1e9).abs() < 10.0);
        assert_eq!(
            raw_span(span(f64::NEG_INFINITY, 2.0), Scale::Log10).lower,
            f64::NEG_INFINITY
        );
        assert_eq!(raw_span(span(2.0, 4.0), Scale::Linear), span(2.0, 4.0));
    }

    #[test]
    fn other_bucket_excludes_every_listed_group() {
        let groups = [CatGroup {
            key: "a1".into(),
            label: "A".into(),
            members: vec!["a1".into(), "A".into()],
        }];
        let filter = CategoryFilter {
            field: "assembly_level",
            groups: &groups,
        };
        let clause = category_clause(filter, OTHER_LABEL);
        assert_eq!(
            clause.pointer(
                "/nested/query/bool/filter/1/bool/must_not/0/terms/attributes.keyword_value"
            ),
            Some(&json!(["a1", "A"]))
        );
    }

    #[test]
    fn outlier_body_filters_uncovered_regions_and_sorts_each_extreme() {
        let regions = vec![Region {
            x: span(f64::NEG_INFINITY, 10.0),
            y: span(f64::NEG_INFINITY, f64::INFINITY),
            category: Some("A".into()),
        }];
        let groups = [CatGroup {
            key: "a1".into(),
            label: "A".into(),
            members: vec!["a1".into(), "A".into()],
        }];
        let filter = CategoryFilter {
            field: "assembly_level",
            groups: &groups,
        };
        let body = outlier_body(
            &json!({"match_all": {}}),
            &regions,
            &axes(),
            Some(filter),
            40,
        );
        let clauses = body
            .pointer("/aggs/uncovered/filter/bool/should")
            .and_then(Value::as_array)
            .expect("uncovered clauses");
        assert_eq!(clauses.len(), 1);
        assert_eq!(
            clauses[0].pointer(
                "/bool/filter/0/nested/query/bool/filter/1/range/attributes.long_value/lt"
            ),
            Some(&json!(10.0))
        );
        assert_eq!(
            clauses[0].pointer(
                "/bool/filter/1/nested/query/bool/filter/1/terms/attributes.keyword_value"
            ),
            Some(&json!(["a1", "A"]))
        );
        for name in ["x_lowest", "x_highest", "y_lowest", "y_highest"] {
            assert_eq!(
                body.pointer(&format!("/aggs/uncovered/aggs/{name}/top_hits/size")),
                Some(&json!(10))
            );
        }
        assert_eq!(
            body.pointer(
                "/aggs/uncovered/aggs/x_highest/top_hits/sort/0/attributes.long_value/order"
            ),
            Some(&json!("desc"))
        );
    }

    #[test]
    fn parse_outliers_reads_each_extreme_and_keeps_each_taxon_once() {
        let response = json!({"aggregations": {"uncovered": {
            "x_lowest": {"hits": {"hits": [
                {"_source": {"taxon_id": "9", "attributes": [
                    {"key": "genome_size", "long_value": 1e9},
                    {"key": "assembly_span", "long_value": 2e9}
                ]}}
            ]}},
            "x_highest": {"hits": {"hits": [
                {"_source": {"taxon_id": "9", "attributes": [
                    {"key": "genome_size", "long_value": 1e9},
                    {"key": "assembly_span", "long_value": 2e9}
                ]}},
                {"_source": {"taxon_id": 10, "attributes": [
                    {"key": "genome_size", "long_value": 5e8},
                    {"key": "assembly_span", "long_value": 1e8}
                ]}}
            ]}},
            "y_lowest": {"hits": {"hits": []}},
            "y_highest": {"hits": {"hits": []}}
        }}});
        let no_category = |_: &Value, _: &[Value]| -> Option<(String, Option<String>)> { None };
        let points = parse_outliers(&response, &axes(), &no_category);
        assert_eq!(points.len(), 2);
        assert_eq!(points[0]["taxon_id"], json!("9"));
        assert_eq!(points[0]["x"], json!(1e9));
        assert_eq!(points[1]["taxon_id"], json!("10"));
        assert_eq!(points[1]["y"], json!(1e8));
    }
}
