//! Value axis for numeric tip bars in tree reports.
//!
//! The axis domain comes from the tips' metric values, clamped by the `min` and
//! `max` axis options. Ticks sit at both ends of the domain plus `gridlines`
//! interior positions spaced evenly in scaled space, so a midpoint gridline is
//! the midpoint of a log or square-root scale, not of the raw values.

use super::axis::{AxisSpec, Scale, ValueType};
use super::display::TickLabelPlacement;
use super::plot_spec::AxisMeta;
use chrono::TimeZone;
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Interior gridlines drawn when the axis options do not set a count.
const DEFAULT_GRIDLINES: usize = 1;

/// Parse a timestamp as milliseconds since the epoch in UTC.
///
/// Accepts RFC 3339, `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM:SS`, and `YYYY-MM-DD HH:MM:SS`.
pub fn parse_date_ms(text: &str) -> Option<f64> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(dt.timestamp_millis() as f64);
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return date.and_hms_opt(0, 0, 0).map(naive_to_ms);
    }
    ["%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"]
        .iter()
        .find_map(|format| chrono::NaiveDateTime::parse_from_str(text, format).ok())
        .map(naive_to_ms)
}

/// Milliseconds since the epoch of a naive datetime interpreted as UTC.
fn naive_to_ms(naive: chrono::NaiveDateTime) -> f64 {
    chrono::DateTime::<chrono::Utc>::from_naive_utc_and_offset(naive, chrono::Utc)
        .timestamp_millis() as f64
}

/// Key under which the report pipeline stores the tree value axis in report data.
pub const REPORT_KEY: &str = "valueAxis";

/// Value axis stored under [`REPORT_KEY`] in report data; `None` when absent or malformed.
pub fn axis_from_report(report_data: &Value) -> Option<AxisMeta> {
    report_data
        .get(REPORT_KEY)
        .and_then(|axis| serde_json::from_value(axis.clone()).ok())
}

/// Build the `valueAxis` for a tree metric from the leaf values of `spec.field`.
///
/// Returns `Ok(None)` when no leaf has a numeric value. Returns an error for
/// unsupported scales, unparseable `min` or `max`, or a `max` below `min`.
pub fn tree_value_axis(
    spec: &AxisSpec,
    tree_nodes: &BTreeMap<String, Map<String, Value>>,
) -> Result<Option<AxisMeta>, String> {
    let scale = scale_name(spec.opts.scale)?;
    let values = leaf_values(tree_nodes, &spec.field);
    let Some((low, high)) = domain_for(spec, scale, &values)? else {
        return Ok(None);
    };
    let gridlines = spec.opts.gridlines.unwrap_or(DEFAULT_GRIDLINES);
    let mut tick_values = vec![low];
    for step in 1..=gridlines {
        let fraction = step as f64 / (gridlines + 1) as f64;
        tick_values.push(from_fraction(scale, low, high, fraction));
    }
    tick_values.push(high);
    let tick_labels = tick_values
        .iter()
        .map(|&value| tick_label(value, spec.value_type))
        .collect();
    Ok(Some(AxisMeta {
        field: spec.field.clone(),
        label: None,
        scale: scale.to_string(),
        domain: [low, high],
        tick_values,
        tick_labels,
        value_type: value_type_name(spec.value_type).to_string(),
        tick_label_placement: TickLabelPlacement::OnTick,
        tick_label_stride: 1,
        tick_label_max_length: None,
    }))
}

/// Name of the scale as used in [`AxisMeta::scale`].
fn scale_name(scale: Scale) -> Result<&'static str, String> {
    match scale {
        Scale::Linear | Scale::Date => Ok("linear"),
        Scale::Log | Scale::Log10 => Ok("log10"),
        Scale::Log2 => Ok("log2"),
        Scale::Sqrt => Ok("sqrt"),
        Scale::Ordinal => Err("ordinal scale is not supported for a tree value axis".to_string()),
    }
}

/// Copy of `axis` whose ticks are `values` in ascending order, labelled as the axis labels its own ticks.
///
/// Values outside the axis domain are dropped, because [`AxisMeta`] scaling clamps them to the
/// nearest end and a tick there would carry a label for a value the axis does not reach.
pub(super) fn with_explicit_ticks(axis: &AxisMeta, values: &[f64]) -> AxisMeta {
    let [low, high] = axis.domain;
    let mut ticks: Vec<f64> = values
        .iter()
        .copied()
        .filter(|value| (low..=high).contains(value))
        .collect();
    ticks.sort_by(f64::total_cmp);
    ticks.dedup();
    let value_type = if axis.value_type == "date" {
        ValueType::Date
    } else {
        ValueType::Numeric
    };
    AxisMeta {
        tick_labels: ticks
            .iter()
            .map(|&value| tick_label(value, value_type))
            .collect(),
        tick_values: ticks,
        ..axis.clone()
    }
}

/// Name of the value type as used in [`AxisMeta::value_type`].
fn value_type_name(value_type: ValueType) -> &'static str {
    match value_type {
        ValueType::Date => "date",
        _ => "float",
    }
}

/// Numeric `display_value` of every leaf that has the field.
fn leaf_values(tree_nodes: &BTreeMap<String, Map<String, Value>>, field: &str) -> Vec<f64> {
    tree_nodes
        .values()
        .filter(|node| is_leaf(node))
        .filter_map(|node| {
            node.get("fields")?
                .get(field)?
                .get("display_value")?
                .as_f64()
        })
        .collect()
}

/// A taxon with no children in the tree; leaves carry the bars.
fn is_leaf(node: &Map<String, Value>) -> bool {
    node.get("children")
        .and_then(Value::as_object)
        .is_none_or(Map::is_empty)
}

/// Resolve `[low, high]` from the explicit bounds or the data, or `None` when there is no data.
fn domain_for(spec: &AxisSpec, scale: &str, values: &[f64]) -> Result<Option<(f64, f64)>, String> {
    let is_log = scale.starts_with("log");
    let usable: Vec<f64> = values
        .iter()
        .copied()
        .filter(|&value| is_drawable(value, scale))
        .collect();
    let Some(data_low) = usable.iter().copied().reduce(f64::min) else {
        return Ok(None);
    };
    let data_high = usable.iter().copied().fold(data_low, f64::max);
    let all_whole = usable.iter().all(|value| value.fract() == 0.0);
    let low = match spec.opts.min.as_deref() {
        Some(text) => parse_bound(text, spec, "min")?,
        None => default_floor(
            scale,
            DataExtent {
                low: data_low,
                high: data_high,
                whole: all_whole,
            },
            spec.value_type,
        ),
    };
    let high = match spec.opts.max.as_deref() {
        Some(text) => parse_bound(text, spec, "max")?,
        None => data_high,
    };
    if high < low {
        return Err(format!("max is below min for tree axis '{}'", spec.field));
    }
    validate_for_scale(scale, low, &spec.field)?;
    let high = if high > low {
        high
    } else if is_log {
        low * 10.0
    } else {
        low + 1.0
    };
    Ok(Some((low, high)))
}

/// The usable data range on an axis, with whether every value is a whole number.
pub(super) struct DataExtent {
    pub low: f64,
    pub high: f64,
    pub whole: bool,
}

/// Lower end of a numeric axis when `min` is not set.
///
/// Positive linear and square-root data start 1% of the span below the minimum, rounded up to a whole number
/// for whole-number data, and never below zero. Non-positive linear data starts at its minimum or
/// zero, whichever is lower.
/// Log axes start one order of magnitude below the data (divided by 10 for log10, by 2 for log2),
/// so the smallest value keeps a visible length. Date axes start at the data minimum.
pub(super) fn default_floor(scale: &str, extent: DataExtent, value_type: ValueType) -> f64 {
    if matches!(value_type, ValueType::Date) {
        return extent.low;
    }
    match scale {
        "linear" | "sqrt" => linear_floor(extent),
        "log10" => extent.low / 10.0,
        _ => extent.low / 2.0,
    }
}

/// Linear floor: a 1% extension below positive data, otherwise zero or the data minimum if negative.
fn linear_floor(extent: DataExtent) -> f64 {
    if extent.low <= 0.0 {
        return extent.low.min(0.0);
    }
    let span = extent.high - extent.low;
    // A single value has no span, so extend by 1% of the value itself.
    let base = if span > 0.0 { span } else { extent.low };
    let mut extension = 0.01 * base;
    if extent.whole {
        extension = extension.ceil();
    }
    (extent.low - extension).max(0.0)
}

/// Whether `value` can be placed on `scale`; values that cannot are left out of the domain.
fn is_drawable(value: f64, scale: &str) -> bool {
    value.is_finite()
        && match scale {
            "log10" | "log2" => value > 0.0,
            "sqrt" => value >= 0.0,
            _ => true,
        }
}

/// Parse a `min` or `max` option for the axis field as a date or a number.
fn parse_bound(text: &str, spec: &AxisSpec, which: &str) -> Result<f64, String> {
    let parsed = if matches!(spec.value_type, ValueType::Date) {
        parse_date_ms(text)
    } else {
        text.parse::<f64>().ok()
    };
    parsed.ok_or_else(|| format!("invalid {which} '{text}' for tree axis '{}'", spec.field))
}

/// Reject a lower bound the scale cannot draw: logs need a positive bound, square roots a non-negative one.
fn validate_for_scale(scale: &str, low: f64, field: &str) -> Result<(), String> {
    match scale {
        "log10" | "log2" if low <= 0.0 => Err(format!(
            "log scale needs a positive min for tree axis '{field}'"
        )),
        "sqrt" if low < 0.0 => Err(format!(
            "sqrt scale needs a non-negative min for tree axis '{field}'"
        )),
        _ => Ok(()),
    }
}

/// Value at `fraction` of the way from `low` to `high` in the scaled space.
fn from_fraction(scale: &str, low: f64, high: f64, fraction: f64) -> f64 {
    match scale {
        "log10" => 10f64.powf(lerp(low.log10(), high.log10(), fraction)),
        "log2" => 2f64.powf(lerp(low.log2(), high.log2(), fraction)),
        "sqrt" => lerp(low.sqrt(), high.sqrt(), fraction).powi(2),
        _ => lerp(low, high, fraction),
    }
}

/// Linear interpolation between `start` and `end`.
fn lerp(start: f64, end: f64, fraction: f64) -> f64 {
    start + (end - start) * fraction
}

/// Display string for a tick: a date for date axes, otherwise a compact number.
fn tick_label(value: f64, value_type: ValueType) -> String {
    if matches!(value_type, ValueType::Date) {
        return date_label(value);
    }
    format_number(value)
}

/// `YYYY-MM-DD` for milliseconds since the epoch in UTC.
fn date_label(ms: f64) -> String {
    chrono::Utc
        .timestamp_millis_opt(ms as i64)
        .single()
        .map_or_else(|| ms.to_string(), |dt| dt.format("%Y-%m-%d").to_string())
}

/// Compact number: SI prefixes from `1e3` up (`1.22G`), scientific below `1e-3`, whole numbers unpadded, otherwise two decimals.
pub(super) fn format_number(value: f64) -> String {
    let magnitude = value.abs();
    if magnitude != 0.0 && magnitude < 1e-3 {
        return format!("{value:.2e}");
    }
    if magnitude >= 1e3 {
        return format_si(value);
    }
    if value.fract() == 0.0 {
        return format!("{value:.0}");
    }
    two_decimals(value)
}

/// SI prefixes with their scale, largest first; the last entry is the smallest scaled prefix.
const SI_PREFIXES: [(f64, &str); 8] = [
    (1e24, "Y"),
    (1e21, "Z"),
    (1e18, "E"),
    (1e15, "P"),
    (1e12, "T"),
    (1e9, "G"),
    (1e6, "M"),
    (1e3, "k"),
];

/// Value scaled by its SI prefix, e.g. `1.22e9` as `1.22G`.
fn format_si(value: f64) -> String {
    let magnitude = value.abs();
    let (scale, prefix) = SI_PREFIXES
        .iter()
        .copied()
        .find(|(scale, _)| magnitude >= *scale)
        .unwrap_or((1.0, ""));
    format!("{}{prefix}", two_decimals(value / scale))
}

/// Two decimal places with trailing zeros and a trailing point removed.
fn two_decimals(value: f64) -> String {
    format!("{value:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::axis::AxisRole;
    use crate::report::display::TickLabelPlacement;

    fn numeric_spec() -> AxisSpec {
        AxisSpec::new("genome_size", AxisRole::Y, ValueType::Numeric)
    }

    fn leaves(values: &[(&str, f64)]) -> BTreeMap<String, Map<String, Value>> {
        values
            .iter()
            .map(|(id, value)| {
                let node = serde_json::json!({
                    "children": {},
                    "fields": {"genome_size": {"display_value": value}}
                });
                (id.to_string(), node.as_object().unwrap().clone())
            })
            .collect()
    }

    fn axis_over(domain: [f64; 2], value_type: &str) -> AxisMeta {
        AxisMeta {
            field: "genome_size".to_string(),
            label: None,
            scale: "linear".to_string(),
            domain,
            tick_values: vec![],
            tick_labels: vec![],
            value_type: value_type.to_string(),
            tick_label_placement: TickLabelPlacement::OnTick,
            tick_label_stride: 1,
            tick_label_max_length: None,
        }
    }

    #[test]
    fn with_explicit_ticks_sorts_dedups_and_labels_values() {
        let axis =
            with_explicit_ticks(&axis_over([0.0, 100.0], "float"), &[50.0, 0.0, 50.0, 100.0]);
        assert_eq!(axis.tick_values, vec![0.0, 50.0, 100.0]);
        assert_eq!(axis.tick_labels, vec!["0", "50", "100"]);
    }

    #[test]
    fn with_explicit_ticks_drops_values_outside_domain() {
        let axis = with_explicit_ticks(&axis_over([0.0, 100.0], "float"), &[-5.0, 10.0, 150.0]);
        assert_eq!(axis.tick_values, vec![10.0]);
        assert_eq!(axis.tick_labels.len(), 1);
    }

    #[test]
    fn with_explicit_ticks_keeps_domain_and_scale() {
        let base = axis_over([0.0, 100.0], "float");
        let axis = with_explicit_ticks(&base, &[25.0]);
        assert_eq!(axis.domain, base.domain);
        assert_eq!(axis.scale, base.scale);
    }

    #[test]
    fn with_explicit_ticks_labels_date_axes_as_dates() {
        let axis = with_explicit_ticks(&axis_over([0.0, 86_400_000.0], "date"), &[0.0]);
        assert_eq!(axis.tick_labels, vec![tick_label(0.0, ValueType::Date)]);
        assert_ne!(axis.tick_labels, vec![tick_label(0.0, ValueType::Numeric)]);
    }

    #[test]
    fn parse_date_ms_accepts_date_and_rfc3339() {
        assert_eq!(parse_date_ms("1970-01-02"), Some(86_400_000.0));
        assert_eq!(parse_date_ms("1970-01-01T00:00:01Z"), Some(1000.0));
        assert_eq!(parse_date_ms("not a date"), None);
    }

    #[test]
    fn axis_from_report_ignores_absent_and_malformed_axis() {
        assert!(axis_from_report(&serde_json::json!({})).is_none());
        assert!(axis_from_report(&serde_json::json!({REPORT_KEY: "not an axis"})).is_none());
    }

    #[test]
    fn format_number_uses_si_prefixes_and_scientific_at_extremes() {
        assert_eq!(format_number(12.0), "12");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(1_000.0), "1k");
        assert_eq!(format_number(3_000_000.0), "3M");
        assert_eq!(format_number(1.22e9), "1.22G");
        assert_eq!(format_number(2.21e9), "2.21G");
        assert_eq!(format_number(-4.5e12), "-4.5T");
        assert_eq!(format_number(0.0005), "5.00e-4");
        assert_eq!(format_number(0.0), "0");
    }

    #[test]
    fn linear_axis_extends_one_percent_below_whole_number_data() {
        let axis = tree_value_axis(&numeric_spec(), &leaves(&[("a", 10.0), ("b", 30.0)]))
            .unwrap()
            .unwrap();
        // 1% of the span (20) is 0.2, rounded up to a whole number for integer data.
        assert_eq!(axis.domain, [9.0, 30.0]);
        assert_eq!(axis.tick_values.last(), Some(&30.0));
        assert_eq!(axis.scale, "linear");
    }

    #[test]
    fn linear_axis_extends_one_percent_below_fractional_data() {
        let axis = tree_value_axis(&numeric_spec(), &leaves(&[("a", 10.5), ("b", 30.5)]))
            .unwrap()
            .unwrap();
        assert!((axis.domain[0] - 10.3).abs() < 1e-9);
        assert_eq!(axis.domain[1], 30.5);
    }

    #[test]
    fn linear_axis_floors_at_zero_for_non_positive_data() {
        let axis = tree_value_axis(&numeric_spec(), &leaves(&[("a", 0.0), ("b", 8.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.domain, [0.0, 8.0]);
    }

    #[test]
    fn linear_axis_extends_a_single_value_by_one_percent_of_itself() {
        let axis = tree_value_axis(&numeric_spec(), &leaves(&[("a", 500.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.domain, [495.0, 500.0]);
    }

    #[test]
    fn gridlines_option_sets_interior_tick_count() {
        let mut spec = numeric_spec();
        spec.opts.gridlines = Some(3);
        let axis = tree_value_axis(&spec, &leaves(&[("a", 0.0), ("b", 8.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.tick_values, vec![0.0, 2.0, 4.0, 6.0, 8.0]);
    }

    #[test]
    fn zero_gridlines_keeps_only_the_ends() {
        let mut spec = numeric_spec();
        spec.opts.gridlines = Some(0);
        let axis = tree_value_axis(&spec, &leaves(&[("a", 0.0), ("b", 8.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.tick_values, vec![0.0, 8.0]);
    }

    #[test]
    fn explicit_bounds_clamp_the_data_domain() {
        let mut spec = numeric_spec();
        spec.opts.min = Some("0".to_string());
        spec.opts.max = Some("100".to_string());
        let axis = tree_value_axis(&spec, &leaves(&[("a", 10.0), ("b", 30.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.domain, [0.0, 100.0]);
    }

    #[test]
    fn log_midpoint_is_geometric() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Log10;
        let axis = tree_value_axis(&spec, &leaves(&[("a", 1.0), ("b", 100.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.scale, "log10");
        assert!((axis.tick_values[1] - 10f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn log_scale_floor_is_one_decade_below_the_data() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Log10;
        let axis = tree_value_axis(&spec, &leaves(&[("a", 1.0), ("b", 100.0)]))
            .unwrap()
            .unwrap();
        assert!((axis.domain[0] - 0.1).abs() < 1e-12);
        assert_eq!(axis.domain[1], 100.0);
    }

    #[test]
    fn log_scale_ignores_non_positive_values_in_the_domain() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Log10;
        let axis = tree_value_axis(&spec, &leaves(&[("a", 0.0), ("b", 5.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.domain, [0.5, 5.0]);
    }

    #[test]
    fn log_scale_rejects_explicit_non_positive_min() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Log10;
        spec.opts.min = Some("0".to_string());
        assert!(tree_value_axis(&spec, &leaves(&[("a", 5.0)])).is_err());
    }

    #[test]
    fn sqrt_midpoint_is_in_square_root_space() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Sqrt;
        let axis = tree_value_axis(&spec, &leaves(&[("a", 0.0), ("b", 16.0)]))
            .unwrap()
            .unwrap();
        assert!((axis.tick_values[1] - 4.0).abs() < 1e-9);
    }

    #[test]
    fn date_axis_uses_date_labels() {
        let spec = AxisSpec::new("genome_size", AxisRole::Y, ValueType::Date);
        let axis = tree_value_axis(&spec, &leaves(&[("a", 0.0), ("b", 86_400_000.0)]))
            .unwrap()
            .unwrap();
        assert_eq!(axis.value_type, "date");
        assert_eq!(
            axis.tick_labels.first().map(String::as_str),
            Some("1970-01-01")
        );
        assert_eq!(
            axis.tick_labels.last().map(String::as_str),
            Some("1970-01-02")
        );
    }

    #[test]
    fn no_numeric_values_gives_no_axis() {
        let axis = tree_value_axis(&numeric_spec(), &leaves(&[])).unwrap();
        assert!(axis.is_none());
    }

    #[test]
    fn ordinal_scale_is_rejected() {
        let mut spec = numeric_spec();
        spec.opts.scale = Scale::Ordinal;
        assert!(tree_value_axis(&spec, &leaves(&[("a", 1.0)])).is_err());
    }

    #[test]
    fn max_below_min_is_rejected() {
        let mut spec = numeric_spec();
        spec.opts.min = Some("50".to_string());
        spec.opts.max = Some("10".to_string());
        assert!(tree_value_axis(&spec, &leaves(&[("a", 20.0)])).is_err());
    }

    #[test]
    fn unparseable_bound_is_rejected() {
        let mut spec = numeric_spec();
        spec.opts.min = Some("abc".to_string());
        assert!(tree_value_axis(&spec, &leaves(&[("a", 20.0)])).is_err());
    }

    #[test]
    fn interior_nodes_do_not_widen_the_domain() {
        let mut nodes = leaves(&[("a", 10.0)]);
        let internal = serde_json::json!({
            "children": {"a": true},
            "fields": {"genome_size": {"display_value": 1000.0}}
        });
        nodes.insert("r".to_string(), internal.as_object().unwrap().clone());
        let axis = tree_value_axis(&numeric_spec(), &nodes).unwrap().unwrap();
        assert_eq!(axis.domain, [9.0, 10.0]);
    }
}
