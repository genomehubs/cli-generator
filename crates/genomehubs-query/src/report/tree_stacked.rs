//! Stacked track for tree reports: one bar beside each tip, split into one segment per field.
//!
//! A segment's length is its field's `display_value` as a share of the tip's denominator.
//! The denominator is the tip's own sum, a fixed `total`, or the largest tip sum when
//! `max_total` is set. The track band sits beside the tips, as the binary track does, and
//! its legend has one entry per field.

use serde_json::{json, Map, Value};

use super::tree_bars::{leaf_number, ValueBand};
use super::tree_category::{append_to, insert_layer};
use super::tree_layout::parse_bar_gap_px;
use super::tree_track::{entry_field, parse_width_px};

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

/// A track that stacks one segment per field beside each tip.
#[derive(Debug, Clone, PartialEq)]
pub struct StackedTrack {
    /// Segments in stacking order, from the band start outward.
    pub(super) segments: Vec<StackedSegment>,
    /// Width of the band in pixels.
    pub(super) width_px: f64,
    /// Denominator that a tip's segments are divided by.
    pub(super) total: StackedTotal,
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

/// Add the stacked segments for `tips` and their legend to `spec`.
///
/// `tips` pairs each leaf's `taxon_id` with its position, and `band` gives the bar geometry.
/// `index` keeps the Vega names unique when a tree has several tracks.
pub(super) fn add_stacked(
    spec: &mut Value,
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    band: ValueBand,
    track: &StackedTrack,
    index: usize,
) {
    let largest_total = largest_tip_total(tree_nodes, tips, track);
    let rows: Vec<Value> = tips
        .iter()
        .flat_map(|(taxon_id, tip)| {
            tip_rows(tree_nodes, taxon_id, *tip, band, track, largest_total)
        })
        .collect();
    let data_name = format!("{DATA_STACKED}{index}");
    insert_layer(
        spec,
        &data_name,
        rows,
        band.region_mark(&data_name),
        usize::MAX,
    );
    add_stacked_legend(spec, track, index);
}

/// Segment rows for one tip, each spanning its share of the denominator.
///
/// Returns no rows when the denominator is zero, so a tip with no values draws nothing.
fn tip_rows(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    tip: (f64, f64),
    band: ValueBand,
    track: &StackedTrack,
    largest_total: f64,
) -> Vec<Value> {
    let values = tip_values(tree_nodes, taxon_id, track);
    let tip_total: f64 = values.iter().sum();
    let denominator = match track.total {
        StackedTotal::PerTip => tip_total,
        StackedTotal::Fixed(total) => total,
        StackedTotal::MaxTip => largest_total,
    };
    if denominator <= 0.0 {
        return Vec::new();
    }
    let mut cumulative = 0.0;
    track
        .segments
        .iter()
        .zip(values)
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

/// `part` as a fraction of `denominator`, capped at 1.0 so the stack stays in the band.
fn share(part: f64, denominator: f64) -> f64 {
    (part / denominator).min(1.0)
}

/// Largest sum of segment values over `tips`; zero when there are no tips.
fn largest_tip_total(
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    track: &StackedTrack,
) -> f64 {
    tips.iter()
        .map(|(taxon_id, _)| tip_values(tree_nodes, taxon_id, track).iter().sum::<f64>())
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
            0,
        );
        spec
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
}
