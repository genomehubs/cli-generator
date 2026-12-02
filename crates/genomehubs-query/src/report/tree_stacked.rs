//! Stacked track for tree reports: one bar beside each tip, split into one segment per field.
//!
//! A segment's length is its field's `display_value` as a share of the tip's denominator.
//! The denominator is the tip's own sum, a fixed `total`, or the largest tip sum when
//! `max_total` is set. The track band sits beside the tips, as the binary track does, and
//! its legend has one entry per field.
//!
//! With `display` `"bar"` (the default) that is the segment's length along the band. With
//! `"pie"` or `"donut"` each tip is a wedge whose slices split the tip's own sum, and whose
//! radius reflects that sum against the reference (the largest tip sum, or a fixed `total`).
//! With `"dot"` each field is a ring whose radius reflects the cumulative sum up to that field.
//! Pie, donut, and dot radii share one scale (see `tree_dot`).

use serde_json::{json, Map, Value};

use super::display::TickLabelPlacement;
use super::plot_spec::AxisMeta;
use super::tree_bars::{axis_marks, fill_mark, leaf_number, AxisStyle, ValueBand};
use super::tree_category::{append_to, insert_layer};
use super::tree_dot::{
    band_centre, dot_mark, dot_row, max_radius_px, radius_px, share_angle, wedge_path,
    DONUT_HOLE_SHARE,
};
use super::tree_layout::{parse_bar_gap_px, TreeRenderOptions};
use super::tree_track::{entry_field, parse_width_px};
use super::tree_value_axis::format_number;

/// Vega data name prefix of the stacked segments; the track's index is appended.
const DATA_STACKED: &str = "stackedTrack";
/// Vega scale name prefix of the stacked legend; the track's index is appended.
const STACKED_SCALE: &str = "stackedTrackScale";

/// One field of a stacked track, with its legend label and fill colour.
#[derive(Debug, Clone, PartialEq)]
pub struct StackedSegment {
    /// Field whose numeric `display_value` sets the segment length.
    pub(super) field: String,
    /// Legend text for the segment.
    pub(super) label: String,
    /// Fill colour of the segment.
    pub(super) colour: String,
}

/// What a tip's segments are divided by to fill the band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum StackedTotal {
    /// Each tip's own sum fills the band.
    PerTip,
    /// A fixed denominator fills the band; larger sums are clipped at the band end.
    Fixed(f64),
    /// The largest tip sum fills the band, so tips are comparable.
    MaxTip,
}

/// How a stacked track draws each tip's segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum StackedDisplay {
    /// Segments end to end along the band, each spanning its share of the denominator.
    #[default]
    Bar,
    /// A pie per tip. Slices split the tip's own sum; the radius reflects that sum against the reference.
    Pie,
    /// A pie with a hole in the middle, sized and split as `Pie`.
    Donut,
    /// Concentric rings per tip, one per field in stacking order, sized by the cumulative sum.
    Dot,
}

/// A track that stacks one segment per field beside each tip.
#[derive(Debug, Clone, PartialEq)]
pub struct StackedTrack {
    /// Segments in stacking order, from the band start outward.
    pub(super) segments: Vec<StackedSegment>,
    /// Width of the band in pixels.
    pub(super) width_px: f64,
    /// Denominator that a tip's segments are divided by.
    pub(super) total: StackedTotal,
    /// How each tip's segments are drawn.
    pub(super) display: StackedDisplay,
    /// Gap in pixels between this track's bands; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
}

/// Read one stacked track entry: a `fields` list, optional `width_px`, `total`, and `max_total`.
///
/// `fields` is required and must be a non-empty list. Each entry is either a field name
/// (shorthand, coloured from `palette` by position) or an object with a `field`, and
/// optionally a `label` (default: the field name) and a `colour`. `name` and `color` are
/// accepted as aliases of `field` and `colour`. `palette` must not be empty.
/// `total` (a positive fixed denominator) and `max_total` (`true` for the largest tip sum)
/// cannot be combined; by default each tip's own sum is the denominator.
pub(super) fn parse_stacked_track(
    config: &Value,
    palette: &[String],
) -> Result<StackedTrack, String> {
    Ok(StackedTrack {
        segments: parse_segments(config, palette)?,
        width_px: parse_width_px(config, "stacked track")?,
        total: parse_total(config)?,
        display: parse_display(config)?,
        bar_gap_px: parse_bar_gap_px(config)?,
    })
}

/// Read the `fields` list into segments, each with its position's default colour.
fn parse_segments(config: &Value, palette: &[String]) -> Result<Vec<StackedSegment>, String> {
    let fields = config
        .get("fields")
        .and_then(Value::as_array)
        .filter(|fields| !fields.is_empty())
        .ok_or("stacked track needs a non-empty \"fields\" list")?;
    fields
        .iter()
        .enumerate()
        .map(|(index, entry)| parse_segment(entry, &palette[index % palette.len()]))
        .collect()
}

/// Read one entry of `fields`: a field name, or an object with `field`, `label`, and `colour`.
fn parse_segment(entry: &Value, default_colour: &str) -> Result<StackedSegment, String> {
    let (field, label, colour) = match entry {
        Value::String(field) => (field.as_str(), field.as_str(), default_colour),
        _ => {
            let field = entry_field(entry).unwrap_or("");
            let label = entry.get("label").and_then(Value::as_str).unwrap_or(field);
            let colour = ["colour", "color"]
                .iter()
                .find_map(|key| entry.get(key).and_then(Value::as_str))
                .unwrap_or(default_colour);
            (field, label, colour)
        }
    };
    if field.is_empty() {
        return Err("each stacked track field needs a non-empty field name".to_string());
    }
    Ok(StackedSegment {
        field: field.to_string(),
        label: label.to_string(),
        colour: colour.to_string(),
    })
}

/// Read `total` and `max_total`; at most one of them may be set.
fn parse_total(config: &Value) -> Result<StackedTotal, String> {
    let max_total = match config.get("max_total") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(other) => {
            return Err(format!(
                "stacked track max_total must be true or false, got {other}"
            ))
        }
    };
    match config.get("total").filter(|total| !total.is_null()) {
        Some(_) if max_total => Err("set at most one of stacked track total and max_total".into()),
        Some(total) => match total.as_f64() {
            Some(fixed) if fixed.is_finite() && fixed > 0.0 => Ok(StackedTotal::Fixed(fixed)),
            _ => Err(format!(
                "stacked track total must be a positive number, got {total}"
            )),
        },
        None if max_total => Ok(StackedTotal::MaxTip),
        None => Ok(StackedTotal::PerTip),
    }
}

/// Read `display`: `"bar"` (the default), `"pie"`, `"donut"`, or `"dot"`.
fn parse_display(config: &Value) -> Result<StackedDisplay, String> {
    let name = match config.get("display") {
        None | Some(Value::Null) => "bar",
        Some(Value::String(name)) => name.as_str(),
        Some(other) => {
            return Err(format!(
                "stacked track display must be a string, got {other}"
            ))
        }
    };
    match name {
        "bar" => Ok(StackedDisplay::Bar),
        "pie" => Ok(StackedDisplay::Pie),
        "donut" => Ok(StackedDisplay::Donut),
        "dot" => Ok(StackedDisplay::Dot),
        other => Err(format!(
            "stacked track display must be \"bar\", \"pie\", \"donut\", or \"dot\", got \"{other}\""
        )),
    }
}

/// Add the stacked segments for `tips` and their legend to `spec`.
///
/// `tips` pairs each leaf's `taxon_id` with its position, and `band` gives the bar geometry.
/// `index` keeps the Vega names unique when a tree has several tracks. `options` sets the axis font.
pub(super) fn add_stacked(
    spec: &mut Value,
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    band: ValueBand,
    track: &StackedTrack,
    options: &TreeRenderOptions,
    index: usize,
) {
    let taxon_ids: Vec<&str> = tips.iter().map(|(taxon_id, _)| *taxon_id).collect();
    let largest_total = largest_tip_total(tree_nodes, &taxon_ids, track);
    let rows: Vec<Value> = tips
        .iter()
        .flat_map(|(taxon_id, tip)| {
            stacked_rows(tree_nodes, taxon_id, *tip, band, track, largest_total)
        })
        .collect();
    let data_name = format!("{DATA_STACKED}{index}");
    insert_layer(
        spec,
        &data_name,
        rows,
        stacked_mark(&data_name, band, track.display),
        usize::MAX,
    );
    add_stacked_axis(spec, band, track, largest_total, options, index);
    add_stacked_legend(spec, track, index);
}

/// Gridlines and tick labels for a bar-display stacked track on a straight band.
///
/// Radial bands and the pie, donut, and dot displays draw no axis, since their tick labels would
/// crowd the tracks beside them. Nothing is drawn when the denominator is not positive.
fn add_stacked_axis(
    spec: &mut Value,
    band: ValueBand,
    track: &StackedTrack,
    largest_total: f64,
    options: &TreeRenderOptions,
    index: usize,
) {
    if band.is_radial() || track.display != StackedDisplay::Bar {
        return;
    }
    let Some(axis) = stacked_axis(track.total, largest_total) else {
        return;
    };
    axis_marks(&axis, band, options, AxisStyle::DEFAULT)
        .insert_into(spec, &format!("Stacked{index}"));
}

/// Axis for a stacked track's band.
///
/// A per-tip track runs from 0% to 100% of each tip's sum. A fixed or largest-tip track runs from
/// zero to its denominator, labelled in data units. Returns `None` when the denominator is not positive.
pub(super) fn stacked_axis(total: StackedTotal, largest_total: f64) -> Option<AxisMeta> {
    let (domain_max, as_share) = match total {
        StackedTotal::PerTip => (1.0, true),
        StackedTotal::Fixed(fixed) => (fixed, false),
        StackedTotal::MaxTip => (largest_total, false),
    };
    if domain_max <= 0.0 {
        return None;
    }
    let tick_values = vec![0.0, domain_max / 2.0, domain_max];
    let tick_labels = tick_values
        .iter()
        .map(|value| {
            if as_share {
                format!("{:.0}%", value * 100.0)
            } else {
                format_number(*value)
            }
        })
        .collect();
    Some(AxisMeta {
        field: String::new(),
        label: None,
        scale: "linear".to_string(),
        domain: [0.0, domain_max],
        tick_values,
        tick_labels,
        value_type: "float".to_string(),
        tick_label_placement: TickLabelPlacement::OnTick,
        tick_label_stride: 1,
        tick_label_max_length: None,
    })
}

/// Marks for one tip, shaped by the track's display.
fn stacked_rows(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    tip: (f64, f64),
    band: ValueBand,
    track: &StackedTrack,
    largest_total: f64,
) -> Vec<Value> {
    let values = tip_values(tree_nodes, taxon_id, track);
    let tip_total: f64 = values.iter().sum();
    let reference = radius_reference(track.total, largest_total);
    match track.display {
        StackedDisplay::Bar => bar_rows(
            &track.segments,
            &values,
            tip,
            band,
            bar_denominator(track.total, tip_total, largest_total),
        ),
        StackedDisplay::Pie => wedge_rows(&track.segments, &values, tip, band, reference, 0.0),
        StackedDisplay::Donut => wedge_rows(
            &track.segments,
            &values,
            tip,
            band,
            reference,
            DONUT_HOLE_SHARE,
        ),
        StackedDisplay::Dot => ring_rows(&track.segments, &values, tip, band, reference),
    }
}

/// Mark that draws the rows of `data_name` for `display`: a path for bars, a fill for pies and donuts, and circles for dots.
fn stacked_mark(data_name: &str, band: ValueBand, display: StackedDisplay) -> Value {
    match display {
        StackedDisplay::Bar => band.region_mark(data_name),
        StackedDisplay::Pie | StackedDisplay::Donut => fill_mark(data_name),
        StackedDisplay::Dot => dot_mark(data_name),
    }
}

/// Reference that pie, donut, and dot radii are measured against.
///
/// A fixed `total` is the reference. Otherwise the largest tip sum is, so the largest tip has the full radius.
fn radius_reference(total: StackedTotal, largest_total: f64) -> f64 {
    match total {
        StackedTotal::PerTip | StackedTotal::MaxTip => largest_total,
        StackedTotal::Fixed(fixed) => fixed,
    }
}

/// Denominator that a bar-display tip's segments are divided by.
fn bar_denominator(total: StackedTotal, tip_total: f64, largest_total: f64) -> f64 {
    match total {
        StackedTotal::PerTip => tip_total,
        StackedTotal::Fixed(fixed) => fixed,
        StackedTotal::MaxTip => largest_total,
    }
}

/// Bar segment rows for one tip, each spanning its share of `denominator`.
///
/// Returns no rows when the denominator is not positive, so a tip with no values draws nothing.
fn bar_rows(
    segments: &[StackedSegment],
    values: &[f64],
    tip: (f64, f64),
    band: ValueBand,
    denominator: f64,
) -> Vec<Value> {
    if denominator <= 0.0 {
        return Vec::new();
    }
    let mut cumulative = 0.0;
    segments
        .iter()
        .zip(values.iter().copied())
        .filter_map(|(segment, value)| {
            let from = share(cumulative, denominator);
            cumulative += value;
            let to = share(cumulative, denominator);
            (to > from).then(|| {
                json!({
                    "path": band.region_path(tip, from * band.band_px, to * band.band_px),
                    "colour": segment.colour,
                    "width": band.thickness_px,
                })
            })
        })
        .collect()
}

/// Pie or donut slice rows for one tip.
///
/// The slices split the tip's own sum. The radius reflects that sum against `reference`, and
/// `hole_share` sets the inner radius as a share of the outer one (zero for a pie).
fn wedge_rows(
    segments: &[StackedSegment],
    values: &[f64],
    tip: (f64, f64),
    band: ValueBand,
    reference: f64,
    hole_share: f64,
) -> Vec<Value> {
    let tip_total: f64 = values.iter().sum();
    if tip_total <= 0.0 || reference <= 0.0 {
        return Vec::new();
    }
    let outer = radius_px(tip_total / reference, max_radius_px(band));
    let inner = outer * hole_share;
    let centre = band_centre(band, tip);
    let mut cumulative = 0.0;
    segments
        .iter()
        .zip(values.iter().copied())
        .filter(|(_, value)| *value > 0.0)
        .map(|(segment, value)| {
            let from = cumulative / tip_total;
            cumulative += value;
            let to = cumulative / tip_total;
            json!({
                "path": wedge_path(centre, inner, outer, share_angle(from), share_angle(to)),
                "colour": segment.colour,
            })
        })
        .collect()
}

/// Dot rows for one tip: one ring per field in stacking order, sized by the cumulative sum.
///
/// Rows run outermost first, so the inner rings draw over the outer ones.
fn ring_rows(
    segments: &[StackedSegment],
    values: &[f64],
    tip: (f64, f64),
    band: ValueBand,
    reference: f64,
) -> Vec<Value> {
    if reference <= 0.0 {
        return Vec::new();
    }
    let centre = band_centre(band, tip);
    let max_radius = max_radius_px(band);
    let mut cumulative = 0.0;
    let mut rings: Vec<Value> = segments
        .iter()
        .zip(values.iter().copied())
        .filter(|(_, value)| *value > 0.0)
        .map(|(segment, value)| {
            cumulative += value;
            let radius = radius_px(cumulative / reference, max_radius);
            dot_row(centre, radius, &segment.colour)
        })
        .collect();
    rings.reverse();
    rings
}

/// `part` as a fraction of `denominator`, capped at 1.0 so the stack stays in the band.
fn share(part: f64, denominator: f64) -> f64 {
    (part / denominator).min(1.0)
}

/// Largest sum of segment values over `taxon_ids`; zero when there are none.
pub(super) fn largest_tip_total(
    tree_nodes: &Map<String, Value>,
    taxon_ids: &[&str],
    track: &StackedTrack,
) -> f64 {
    taxon_ids
        .iter()
        .map(|taxon_id| tip_values(tree_nodes, taxon_id, track).iter().sum::<f64>())
        .fold(0.0, f64::max)
}

/// Segment values of `taxon_id`, in the order of `track.segments`.
fn tip_values(tree_nodes: &Map<String, Value>, taxon_id: &str, track: &StackedTrack) -> Vec<f64> {
    track
        .segments
        .iter()
        .map(|segment| segment_value(tree_nodes, taxon_id, &segment.field))
        .collect()
}

/// Numeric `display_value` of `field` on `taxon_id`; missing or negative values count as zero.
fn segment_value(tree_nodes: &Map<String, Value>, taxon_id: &str, field: &str) -> f64 {
    leaf_number(tree_nodes, taxon_id, field, "display_value")
        .filter(|value| *value > 0.0)
        .unwrap_or(0.0)
}

/// Add an ordinal colour scale and a bottom legend with one entry per segment.
fn add_stacked_legend(spec: &mut Value, track: &StackedTrack, index: usize) {
    let scale_name = format!("{STACKED_SCALE}{index}");
    let labels: Vec<&str> = track
        .segments
        .iter()
        .map(|segment| segment.label.as_str())
        .collect();
    let colours: Vec<&str> = track
        .segments
        .iter()
        .map(|segment| segment.colour.as_str())
        .collect();
    append_to(
        spec,
        "scales",
        json!({
            "name": &scale_name,
            "type": "ordinal",
            "domain": labels,
            "range": colours,
        }),
    );
    append_to(
        spec,
        "legends",
        json!({"fill": &scale_name, "orient": "bottom"}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_bars::BandShape;
    use crate::report::tree_layout::{TipAlignment, TreeRenderOptions};
    use crate::report::tree_rect;
    use crate::report::tree_track::{TreeTrack, DEFAULT_TRACK_WIDTH_PX};

    const PALETTE: [&str; 2] = ["#aaaaaa", "#bbbbbb"];

    fn palette() -> Vec<String> {
        PALETTE.iter().map(|colour| colour.to_string()).collect()
    }

    fn parse(config: Value) -> Result<StackedTrack, String> {
        parse_stacked_track(&config, &palette())
    }

    fn two_field_track(total: StackedTotal) -> StackedTrack {
        StackedTrack {
            segments: vec![
                StackedSegment {
                    field: "x".to_string(),
                    label: "X".to_string(),
                    colour: "#111111".to_string(),
                },
                StackedSegment {
                    field: "y".to_string(),
                    label: "Y".to_string(),
                    colour: "#222222".to_string(),
                },
            ],
            width_px: 12.0,
            total,
            display: StackedDisplay::Bar,
            bar_gap_px: None,
        }
    }

    fn band() -> ValueBand {
        ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 50.0,
            },
            band_px: 12.0,
            thickness_px: 6.0,
        }
    }

    fn add(track: &StackedTrack, tree_nodes: &Value, tips: &[(&str, (f64, f64))]) -> Value {
        let mut spec = json!({"data": [], "marks": [], "scales": [], "legends": []});
        add_stacked(
            &mut spec,
            tree_nodes.as_object().unwrap(),
            tips,
            band(),
            track,
            &TreeRenderOptions::default(),
            0,
        );
        spec
    }

    fn layer_names(spec: &Value) -> Vec<String> {
        spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|entry| entry["name"].as_str().map(str::to_string))
            .collect()
    }

    fn rows(spec: &Value) -> &[Value] {
        spec["data"][0]["values"].as_array().unwrap()
    }

    #[test]
    fn parse_accepts_field_names_as_shorthand() {
        let track = parse(json!({"fields": ["x", {"field": "y", "colour": "#000000"}]})).unwrap();
        let labels: Vec<&str> = track.segments.iter().map(|s| s.label.as_str()).collect();
        let colours: Vec<&str> = track.segments.iter().map(|s| s.colour.as_str()).collect();
        assert_eq!(labels, ["x", "y"]);
        assert_eq!(colours, ["#aaaaaa", "#000000"]);
    }

    #[test]
    fn parse_accepts_name_and_color_aliases_for_field_and_colour() {
        let track = parse(json!({"fields": [{"name": "x", "color": "#000000"}]})).unwrap();
        assert_eq!(track.segments[0].field, "x");
        assert_eq!(track.segments[0].colour, "#000000");
    }

    #[test]
    fn parse_requires_non_empty_fields_with_a_field_name() {
        assert!(parse(json!({})).is_err());
        assert!(parse(json!({"fields": []})).is_err());
        assert!(parse(json!({"fields": [{"label": "no field"}]})).is_err());
        assert!(parse(json!({"fields": [{"field": ""}]})).is_err());
    }

    #[test]
    fn parse_defaults_labels_to_field_and_colours_by_position_cycling() {
        let track = parse(json!({
            "fields": [
                {"field": "x"},
                {"field": "y", "label": "Why", "colour": "#000000"},
                {"field": "z"}
            ]
        }))
        .unwrap();

        let labels: Vec<&str> = track.segments.iter().map(|s| s.label.as_str()).collect();
        let colours: Vec<&str> = track.segments.iter().map(|s| s.colour.as_str()).collect();
        assert_eq!(labels, ["x", "Why", "z"]);
        assert_eq!(colours, ["#aaaaaa", "#000000", "#aaaaaa"]);
        assert_eq!(track.width_px, DEFAULT_TRACK_WIDTH_PX);
        assert_eq!(track.total, StackedTotal::PerTip);
    }

    #[test]
    fn parse_reads_fixed_total_and_max_total() {
        let fixed = parse(json!({"fields": [{"field": "x"}], "total": 10})).unwrap();
        let largest = parse(json!({"fields": [{"field": "x"}], "max_total": true})).unwrap();
        assert_eq!(fixed.total, StackedTotal::Fixed(10.0));
        assert_eq!(largest.total, StackedTotal::MaxTip);
    }

    #[test]
    fn parse_rejects_total_with_max_total_and_bad_totals() {
        let both = json!({"fields": [{"field": "x"}], "total": 5, "max_total": true});
        let zero = json!({"fields": [{"field": "x"}], "total": 0});
        let text = json!({"fields": [{"field": "x"}], "total": "big"});
        let not_bool = json!({"fields": [{"field": "x"}], "max_total": "yes"});
        assert!(parse(both).is_err());
        assert!(parse(zero).is_err());
        assert!(parse(text).is_err());
        assert!(parse(not_bool).is_err());
    }

    #[test]
    fn parse_rejects_non_positive_width() {
        let config = json!({"fields": [{"field": "x"}], "width_px": -1});
        assert!(parse(config).is_err());
    }

    #[test]
    fn per_tip_sum_splits_the_band_by_each_fields_share() {
        let tree_nodes =
            json!({"a": {"fields": {"x": {"display_value": 1.0}, "y": {"display_value": 3.0}}}});
        let spec = add(
            &two_field_track(StackedTotal::PerTip),
            &tree_nodes,
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "M100.00,10.00L103.00,10.00");
        assert_eq!(rows[0]["colour"], "#111111");
        assert_eq!(rows[1]["path"], "M103.00,10.00L112.00,10.00");
        assert_eq!(rows[1]["colour"], "#222222");
        assert_eq!(rows[0]["width"], 6.0);
    }

    #[test]
    fn fixed_total_leaves_the_unused_band_at_the_end() {
        let tree_nodes =
            json!({"a": {"fields": {"x": {"display_value": 1.0}, "y": {"display_value": 3.0}}}});
        let spec = add(
            &two_field_track(StackedTotal::Fixed(8.0)),
            &tree_nodes,
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows[0]["path"], "M100.00,10.00L101.50,10.00");
        assert_eq!(rows[1]["path"], "M101.50,10.00L106.00,10.00");
    }

    #[test]
    fn fixed_total_clips_a_sum_larger_than_the_total() {
        let tree_nodes =
            json!({"a": {"fields": {"x": {"display_value": 1.0}, "y": {"display_value": 3.0}}}});
        let spec = add(
            &two_field_track(StackedTotal::Fixed(2.0)),
            &tree_nodes,
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows[0]["path"], "M100.00,10.00L106.00,10.00");
        assert_eq!(rows[1]["path"], "M106.00,10.00L112.00,10.00");
    }

    #[test]
    fn max_total_scales_every_tip_to_the_largest_tip_sum() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 4.0}}},
            "b": {"fields": {"x": {"display_value": 1.0}}}
        });
        let mut track = two_field_track(StackedTotal::MaxTip);
        track.segments.truncate(1);
        let spec = add(
            &track,
            &tree_nodes,
            &[("a", (100.0, 10.0)), ("b", (100.0, 30.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows[0]["path"], "M100.00,10.00L112.00,10.00");
        assert_eq!(rows[1]["path"], "M100.00,30.00L103.00,30.00");
    }

    #[test]
    fn zero_and_negative_values_draw_nothing_and_negatives_count_as_zero() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 0.0}, "y": {"display_value": -2.0}}},
            "b": {"fields": {"x": {"display_value": -2.0}, "y": {"display_value": 1.0}}}
        });
        let spec = add(
            &two_field_track(StackedTotal::PerTip),
            &tree_nodes,
            &[("a", (100.0, 10.0)), ("b", (100.0, 30.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["path"], "M100.00,30.00L112.00,30.00");
        assert_eq!(rows[0]["colour"], "#222222");
    }

    #[test]
    fn legend_has_one_entry_per_segment() {
        let spec = add(&two_field_track(StackedTotal::PerTip), &json!({}), &[]);

        assert_eq!(spec["scales"][0]["name"], "stackedTrackScale0");
        assert_eq!(spec["scales"][0]["domain"], json!(["X", "Y"]));
        assert_eq!(spec["scales"][0]["range"], json!(["#111111", "#222222"]));
        assert_eq!(spec["legends"][0]["fill"], "stackedTrackScale0");
    }

    #[test]
    fn rect_layout_draws_segments_only_for_tips_with_values() {
        let tree = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {
                "scientific_name": "Alpha",
                "children": {},
                "fields": {"assembly_span": {"display_value": 1.0}}
            },
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let track = parse(json!({"fields": [{"field": "assembly_span"}]})).unwrap();
        let spec = tree_rect::rect_tree_vega(
            tree.as_object().unwrap(),
            800,
            600,
            None,
            None,
            &[TreeTrack::Stacked(track)],
            TreeRenderOptions::with_alignment(TipAlignment::None),
        )
        .unwrap();

        let data = spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "stackedTrack0")
            .unwrap();
        assert_eq!(data["values"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn per_tip_axis_labels_are_shares_of_each_tip() {
        let axis = stacked_axis(StackedTotal::PerTip, 42.0).unwrap();

        assert_eq!(axis.tick_values, vec![0.0, 0.5, 1.0]);
        assert_eq!(axis.tick_labels, vec!["0%", "50%", "100%"]);
    }

    #[test]
    fn max_tip_axis_labels_are_in_data_units() {
        let axis = stacked_axis(StackedTotal::MaxTip, 10.0).unwrap();

        assert_eq!(axis.domain, [0.0, 10.0]);
        assert_eq!(axis.tick_labels, vec!["0", "5", "10"]);
    }

    #[test]
    fn fixed_total_axis_runs_to_the_fixed_total() {
        let axis = stacked_axis(StackedTotal::Fixed(200.0), 0.0).unwrap();

        assert_eq!(axis.domain, [0.0, 200.0]);
        assert_eq!(axis.tick_labels, vec!["0", "100", "200"]);
    }

    #[test]
    fn axis_is_absent_when_the_denominator_is_not_positive() {
        assert!(stacked_axis(StackedTotal::MaxTip, 0.0).is_none());
        assert!(stacked_axis(StackedTotal::Fixed(0.0), 5.0).is_none());
    }

    #[test]
    fn linear_band_adds_gridlines_and_tick_labels() {
        let spec = add(&two_field_track(StackedTotal::PerTip), &json!({}), &[]);
        let names = layer_names(&spec);

        assert!(names.contains(&"valueGridStacked0".to_string()));
        assert!(names.contains(&"valueTicksStacked0".to_string()));
    }

    #[test]
    fn radial_band_adds_no_axis() {
        let radial = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 10.0,
                leaf_radius: 100.0,
                start_angle: 0.0,
                sweep: 1.0,
            },
            band_px: 12.0,
            thickness_px: 6.0,
        };
        let mut spec = json!({"data": [], "marks": [], "scales": [], "legends": []});
        add_stacked(
            &mut spec,
            &Map::new(),
            &[],
            radial,
            &two_field_track(StackedTotal::PerTip),
            &TreeRenderOptions::default(),
            0,
        );

        assert!(!layer_names(&spec)
            .iter()
            .any(|name| name.starts_with("valueGrid") || name.starts_with("valueTicks")));
    }

    fn with_display(display: StackedDisplay, total: StackedTotal) -> StackedTrack {
        StackedTrack {
            display,
            ..two_field_track(total)
        }
    }

    fn two_field_tree(x: f64, y: f64) -> Value {
        json!({"a": {"fields": {"x": {"display_value": x}, "y": {"display_value": y}}}})
    }

    #[test]
    fn parse_reads_display_and_defaults_to_bar() {
        assert_eq!(
            parse(json!({"fields": ["x"]})).unwrap().display,
            StackedDisplay::Bar
        );
        assert_eq!(
            parse(json!({"fields": ["x"], "display": "pie"}))
                .unwrap()
                .display,
            StackedDisplay::Pie
        );
        assert_eq!(
            parse(json!({"fields": ["x"], "display": "donut"}))
                .unwrap()
                .display,
            StackedDisplay::Donut
        );
        assert_eq!(
            parse(json!({"fields": ["x"], "display": "dot"}))
                .unwrap()
                .display,
            StackedDisplay::Dot
        );
    }

    #[test]
    fn parse_rejects_unknown_or_non_string_display() {
        assert!(parse(json!({"fields": ["x"], "display": "wedge"})).is_err());
        assert!(parse(json!({"fields": ["x"], "display": 3})).is_err());
    }

    #[test]
    fn pie_slices_split_the_tip_sum_and_the_radius_reflects_it() {
        let spec = add(
            &with_display(StackedDisplay::Pie, StackedTotal::PerTip),
            &two_field_tree(1.0, 3.0),
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows.len(), 2);
        assert!(rows[0]["path"]
            .as_str()
            .unwrap()
            .starts_with("M106.00,7.00A3.00,3.00 0 0 1 "));
        assert!(rows[1]["path"]
            .as_str()
            .unwrap()
            .starts_with("M109.00,10.00"));
        assert!(rows[1]["path"]
            .as_str()
            .unwrap()
            .ends_with("L106.00,10.00Z"));
        assert_eq!(rows[1]["colour"], "#222222");
        assert_eq!(spec["marks"][0]["type"], "path");
    }

    #[test]
    fn pie_radius_is_set_by_the_fixed_total_with_area_scaling() {
        let spec = add(
            &with_display(StackedDisplay::Pie, StackedTotal::Fixed(16.0)),
            &two_field_tree(1.0, 3.0),
            &[("a", (100.0, 10.0))],
        );

        let path = rows(&spec)[0]["path"].as_str().unwrap().to_string();
        assert!(path.contains("A1.50,1.50 0 0 1 "));
    }

    #[test]
    fn donut_has_an_inner_arc_at_half_the_outer_radius() {
        let spec = add(
            &with_display(StackedDisplay::Donut, StackedTotal::PerTip),
            &two_field_tree(1.0, 3.0),
            &[("a", (100.0, 10.0))],
        );

        let path = rows(&spec)[0]["path"].as_str().unwrap().to_string();
        assert!(path.contains("A1.50,1.50 0 0 0 "));
    }

    #[test]
    fn dot_rings_grow_with_the_cumulative_sum_and_draw_outermost_first() {
        let spec = add(
            &with_display(StackedDisplay::Dot, StackedTotal::PerTip),
            &two_field_tree(1.0, 3.0),
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(spec["marks"][0]["type"], "symbol");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["size"], 36.0);
        assert_eq!(rows[0]["colour"], "#222222");
        assert_eq!(rows[1]["size"], 9.0);
        assert_eq!(rows[1]["colour"], "#111111");
    }

    #[test]
    fn dot_radius_uses_the_fixed_total() {
        let spec = add(
            &with_display(StackedDisplay::Dot, StackedTotal::Fixed(16.0)),
            &two_field_tree(1.0, 3.0),
            &[("a", (100.0, 10.0))],
        );

        let rows = rows(&spec);
        assert_eq!(rows[0]["size"], 9.0);
        assert_eq!(rows[1]["size"], 2.25);
    }

    #[test]
    fn pie_and_dot_tips_with_no_values_draw_nothing() {
        let tree = two_field_tree(0.0, 0.0);
        let pie = add(
            &with_display(StackedDisplay::Pie, StackedTotal::PerTip),
            &tree,
            &[("a", (100.0, 10.0))],
        );
        let dot = add(
            &with_display(StackedDisplay::Dot, StackedTotal::PerTip),
            &tree,
            &[("a", (100.0, 10.0))],
        );

        assert!(rows(&pie).is_empty());
        assert!(rows(&dot).is_empty());
    }

    #[test]
    fn pie_dot_and_donut_add_no_axis_but_keep_the_legend() {
        for display in [
            StackedDisplay::Pie,
            StackedDisplay::Donut,
            StackedDisplay::Dot,
        ] {
            let spec = add(
                &with_display(display, StackedTotal::PerTip),
                &two_field_tree(1.0, 3.0),
                &[("a", (100.0, 10.0))],
            );
            let names = layer_names(&spec);

            assert!(!names.iter().any(|name| name.starts_with("valueGrid")));
            assert_eq!(spec["legends"][0]["fill"], "stackedTrackScale0");
        }
    }
}
