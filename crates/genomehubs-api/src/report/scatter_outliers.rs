//! Dataset-wide outliers for collapsed scatter reports.
//!
//! The binned counts say where every point lies. An occupied bin that no kite covers holds
//! outliers the kites miss. Each such bin becomes one filtered sub-aggregation. Every region
//! gets a floor of points, and the rest of the budget follows each region's population, so the
//! sample tracks where the outliers are.

use std::collections::BTreeSet;

use genomehubs_query::report::cat_alias::CatGroup;
use serde_json::{json, Map, Value};

use super::scatter_collapsed::{attribute_value, value_key};

/// Maps a raw point to `(category ID, category label)`; the label is `None` when unavailable.
type PointCategory<'a> = dyn Fn(&Value, &[Value]) -> Option<(String, Option<String>)> + 'a;

/// The outlier budget is `scatter_threshold / BUDGET_DIVISOR`, so 20 gives 5%.
const BUDGET_DIVISOR: usize = 20;
/// The bin label for categories outside the listed groups; see `report_types` `show_other`.
const OTHER_LABEL: &str = "other";
/// Outliers each region is given before the rest of the budget is shared by population.
const REGION_FLOOR: usize = 3;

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

/// A part of the plot searched for outliers, with its share of the outlier budget.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Region {
    pub(crate) x: Span,
    pub(crate) y: Span,
    pub(crate) category: Option<String>,
    pub(crate) population: u64,
    pub(crate) quota: usize,
}

impl Region {
    fn new(x: Span, y: Span, category: Option<String>, population: u64) -> Self {
        Self {
            x,
            y,
            category,
            population,
            quota: 0,
        }
    }
}

/// The numeric attribute paths of the two axes.
pub(crate) struct OutlierAxes<'a> {
    pub(crate) x_field: &'a str,
    /// ES path of the numeric value of the x attribute, e.g. `attributes.float_value`.
    pub(crate) x_path: &'a str,
    pub(crate) y_field: &'a str,
    pub(crate) y_path: &'a str,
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

/// Split the occupied cells outside every kite into regions to search for outliers.
///
/// Each uncovered occupied bin is its own region, so bins far from the kites are searched like
/// any other. When the budget cannot give every region its floor, regions are thinned evenly.
/// Returns no regions when there are no kites.
pub(crate) fn plan_regions(cells: &[Cell], kites: &[Kite], budget: usize) -> Vec<Region> {
    if kites.is_empty() {
        return Vec::new();
    }
    let regions: Vec<Region> = cells
        .iter()
        .filter(|cell| cell.count > 0 && !kites.iter().any(|kite| covers(kite, cell)))
        .map(|cell| Region::new(cell.x, cell.y, cell.category.clone(), cell.count))
        .collect();
    let budget = budget.max(1);
    let floor = REGION_FLOOR.min(budget);
    let mut kept = evenly_spaced(&regions, budget / floor);
    allocate_quotas(&mut kept, budget, floor);
    kept
}

/// The ES body that searches each region for its outlier points in one request.
///
/// Each region is a filter aggregation with a `top_hits` of its quota, sorted by taxon ID.
pub(crate) fn outlier_body(
    base_query: &Value,
    regions: &[Region],
    axes: &OutlierAxes,
    category: Option<CategoryFilter>,
) -> Value {
    let aggs: Map<String, Value> = regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            (
                region_name(index),
                json!({
                    "filter": region_filter(region, axes, category),
                    "aggs": {
                        "points": {
                            "top_hits": {
                                "size": region.quota,
                                "sort": [{ "taxon_id": "asc" }],
                                "_source": ["taxon_id", "attributes", "lineage"]
                            }
                        }
                    }
                }),
            )
        })
        .collect();
    json!({ "size": 0, "query": base_query, "aggs": aggs })
}

/// Read the outlier points from a response built by [`outlier_body`].
///
/// A taxon found in more than one region is kept once. The result is trimmed to `budget`.
pub(crate) fn parse_outliers(
    response: &Value,
    region_count: usize,
    axes: &OutlierAxes,
    point_category: &PointCategory,
    budget: usize,
) -> Vec<Value> {
    let mut seen = BTreeSet::new();
    let mut points = Vec::new();
    for index in 0..region_count {
        let hits = response
            .pointer(&format!(
                "/aggregations/{}/points/hits/hits",
                region_name(index)
            ))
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
    evenly_spaced(&points, budget)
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

/// Give each region a floor of `floor` points (or its population), then share the rest of the
/// budget by population.
///
/// A region that reaches its population passes its unused share to the others, so the budget
/// is spent whenever enough points exist.
fn allocate_quotas(regions: &mut [Region], budget: usize, floor: usize) {
    for region in regions.iter_mut() {
        region.quota = floor.min(region.population as usize);
    }
    let granted: usize = regions.iter().map(|region| region.quota).sum();
    let mut remaining = budget.saturating_sub(granted);
    while remaining > 0 {
        let open: Vec<usize> = (0..regions.len())
            .filter(|&index| (regions[index].quota as u64) < regions[index].population)
            .collect();
        if open.is_empty() {
            break;
        }
        let open_population: u64 = open.iter().map(|&index| regions[index].population).sum();
        for index in open {
            if remaining == 0 {
                break;
            }
            let region = &mut regions[index];
            let share = (remaining as u64 * region.population / open_population).max(1) as usize;
            let room = region.population as usize - region.quota;
            let grant = share.min(room).min(remaining);
            region.quota += grant;
            remaining -= grant;
        }
    }
}

/// `count` items spread evenly across `items`, or all of them when there are at most `count`.
fn evenly_spaced<T: Clone>(items: &[T], count: usize) -> Vec<T> {
    if items.len() <= count {
        return items.to_vec();
    }
    (0..count)
        .map(|index| items[index * items.len() / count].clone())
        .collect()
}

fn region_name(index: usize) -> String {
    format!("region_{index}")
}

fn region_filter(region: &Region, axes: &OutlierAxes, category: Option<CategoryFilter>) -> Value {
    let mut clauses = vec![axis_clause(axes.x_field, axes.x_path, region.x)];
    if region.y.is_bounded() {
        clauses.push(axis_clause(axes.y_field, axes.y_path, region.y));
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
            "category_label": category_label,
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
            x_path: "attributes.float_value",
            y_field: "assembly_span",
            y_path: "attributes.float_value",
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
        let regions = plan_regions(&cells, &kites, 100);
        assert_eq!(regions.len(), 2);
        assert!(regions
            .iter()
            .any(|r| r.population == 3 && r.x == span(20.0, 30.0) && r.y == span(20.0, 30.0)));
        assert!(regions
            .iter()
            .any(|r| r.population == 4 && r.x == span(0.0, 10.0) && r.y == span(0.0, 10.0)));
    }

    #[test]
    fn far_out_cells_in_one_direction_each_keep_a_region() {
        let kites = vec![kite(span(0.0, 10.0), span(0.0, 10.0), None)];
        let cells = vec![
            cell(span(60.0, 70.0), span(0.0, 10.0), 2, None),
            cell(span(80.0, 90.0), span(20.0, 30.0), 5, None),
        ];
        let regions = plan_regions(&cells, &kites, 100);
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
        assert!(plan_regions(&cells, &kites, 10).is_empty());
    }

    #[test]
    fn point_kite_inside_a_cell_covers_it() {
        let kites = vec![kite(span(15.0, 15.0), span(15.0, 15.0), None)];
        let cells = vec![cell(span(10.0, 20.0), span(10.0, 20.0), 2, None)];
        assert!(plan_regions(&cells, &kites, 10).is_empty());
    }

    #[test]
    fn plan_regions_gives_no_regions_without_kites() {
        let cells = vec![cell(span(0.0, 10.0), span(0.0, 10.0), 4, None)];
        assert!(plan_regions(&cells, &[], 10).is_empty());
    }

    #[test]
    fn quotas_follow_population_and_keep_regions_within_budget() {
        let kites = [kite(span(0.0, 10.0), span(0.0, 10.0), None)];
        let cells = vec![
            cell(span(-30.0, -20.0), span(0.0, 10.0), 30, None),
            cell(span(20.0, 30.0), span(0.0, 10.0), 1, None),
        ];
        let regions = plan_regions(&cells, &kites, 10);
        let quota_of = |population: u64| {
            regions
                .iter()
                .find(|r| r.population == population)
                .map(|r| r.quota)
        };
        assert_eq!(quota_of(30), Some(9));
        assert_eq!(quota_of(1), Some(1));

        let spread = vec![
            cell(span(-30.0, -20.0), span(0.0, 10.0), 1, None),
            cell(span(20.0, 30.0), span(0.0, 10.0), 1, None),
            cell(span(0.0, 10.0), span(20.0, 30.0), 1, None),
        ];
        assert_eq!(plan_regions(&spread, &kites, 9).len(), 3);
        assert_eq!(plan_regions(&spread, &kites, 2).len(), 1);
    }

    #[test]
    fn unused_quota_from_small_regions_goes_to_larger_ones() {
        let kites = [kite(span(0.0, 10.0), span(0.0, 10.0), None)];
        let cells = vec![
            cell(span(-30.0, -20.0), span(0.0, 10.0), 1, None),
            cell(span(20.0, 30.0), span(0.0, 10.0), 100, None),
        ];
        let regions = plan_regions(&cells, &kites, 20);
        let total: usize = regions.iter().map(|r| r.quota).sum();
        assert_eq!(total, 20);
        assert_eq!(
            regions.iter().find(|r| r.population == 1).map(|r| r.quota),
            Some(1)
        );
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
    fn outlier_body_limits_each_region_to_its_axes_and_category() {
        let regions = vec![Region {
            x: span(f64::NEG_INFINITY, 10.0),
            y: span(f64::NEG_INFINITY, f64::INFINITY),
            category: Some("A".into()),
            population: 4,
            quota: 2,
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
        let body = outlier_body(&json!({"match_all": {}}), &regions, &axes(), Some(filter));
        let clauses = body
            .pointer("/aggs/region_0/filter/bool/filter")
            .and_then(Value::as_array)
            .expect("region filter clauses");
        assert_eq!(clauses.len(), 2);
        assert_eq!(
            clauses[0].pointer("/nested/query/bool/filter/1/range/attributes.float_value/lt"),
            Some(&json!(10.0))
        );
        assert_eq!(
            clauses[1].pointer("/nested/query/bool/filter/1/terms/attributes.keyword_value"),
            Some(&json!(["a1", "A"]))
        );
        assert_eq!(
            body.pointer("/aggs/region_0/aggs/points/top_hits/size"),
            Some(&json!(2))
        );
    }

    #[test]
    fn parse_outliers_reads_axes_and_keeps_each_taxon_once() {
        let response = json!({"aggregations": {
            "region_0": {"points": {"hits": {"hits": [
                {"_source": {"taxon_id": "9", "attributes": [
                    {"key": "genome_size", "float_value": 1e9},
                    {"key": "assembly_span", "float_value": 2e9}
                ]}},
                {"_source": {"taxon_id": "9", "attributes": [
                    {"key": "genome_size", "float_value": 1e9},
                    {"key": "assembly_span", "float_value": 2e9}
                ]}}
            ]}}},
            "region_1": {"points": {"hits": {"hits": [
                {"_source": {"taxon_id": 10, "attributes": [
                    {"key": "genome_size", "float_value": 5e8},
                    {"key": "assembly_span", "float_value": 1e8}
                ]}}
            ]}}}
        }});
        let no_category = |_: &Value, _: &[Value]| -> Option<(String, Option<String>)> { None };
        let points = parse_outliers(&response, 2, &axes(), &no_category, 10);
        assert_eq!(points.len(), 2);
        assert_eq!(points[0]["taxon_id"], json!("9"));
        assert_eq!(points[0]["x"], json!(1e9));
        assert_eq!(points[1]["taxon_id"], json!("10"));
        assert_eq!(points[1]["y"], json!(1e8));
    }
}
