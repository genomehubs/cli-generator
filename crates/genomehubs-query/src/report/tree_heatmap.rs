//! Heatmap track for tree reports: one row of coloured cells per tip, one column per field.
//!
//! Every cell is coloured on one domain shared by all fields and tips, so columns compare
//! directly. Cells without a numeric `display_value` are left blank. The band is split into
//! equal columns, and the legend is one colour ramp over the domain.

use serde_json::{json, Map, Value};

use super::tree_bars::{leaf_number, ValueBand};
use super::tree_category::insert_layer;
use super::tree_layout::{optional_number, parse_bar_gap_px};
use super::tree_ramp::{
    append_ramp_legend, parse_ramp_colours, parse_scale, ramp_scale, scale_fraction,
    transform_value, RampColours,
};
use super::tree_track::{entry_field, parse_width_px};

/// Vega data name prefix of heatmap cells; the track's index is appended.
const DATA_HEATMAP: &str = "heatmapTrack";
/// Vega scale name prefix of the heatmap legend; the track's index is appended.
const HEATMAP_SCALE: &str = "heatmapTrackScale";
/// Longest legend title line, in characters, before field names move to the next line.
const TITLE_WRAP_CHARS: usize = 40;

/// A track with one coloured cell per tip for each field, on a shared numeric domain.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapTrack {
    /// Fields in column order, from the band start outward.
    pub(super) fields: Vec<String>,
    /// Width of the band in pixels, split equally between the columns.
    pub(super) width_px: f64,
    /// Scale that maps values onto the ramp: `linear`, `log10`, `log2`, or `sqrt`.
    pub(super) scale: String,
    /// Domain start; `None` uses the smallest value in the data.
    pub(super) min: Option<f64>,
    /// Domain end; `None` uses the largest value in the data.
    pub(super) max: Option<f64>,
    /// Two-colour ramp from the low to the high end of the domain.
    pub(super) ramp: RampColours,
    /// Gap in pixels between this track's columns; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
}

/// Read one heatmap track entry: a non-empty `fields` list, plus optional `width_px`, `scale`,
/// `min`, `max`, and `colours`.
///
/// Each field is a name, or an object with `field` (or `name`). Colours are set on the track
/// as `colours`, so a field-level `colour` is rejected rather than ignored.
pub(super) fn parse_heatmap_track(config: &Value) -> Result<HeatmapTrack, String> {
    let entries = config
        .get("fields")
        .and_then(Value::as_array)
        .filter(|entries| !entries.is_empty())
        .ok_or("heatmap track needs a non-empty \"fields\" list")?;
    let fields = entries
        .iter()
        .map(parse_heatmap_field)
        .collect::<Result<Vec<String>, String>>()?;
    let min = optional_number(config, "min")?;
    let max = optional_number(config, "max")?;
    if min.zip(max).is_some_and(|(low, high)| low >= high) {
        return Err("heatmap track min must be below max".to_string());
    }
    Ok(HeatmapTrack {
        fields,
        width_px: parse_width_px(config, "heatmap track")?,
        scale: parse_scale(config.get("scale"))?,
        min,
        max,
        ramp: parse_ramp_colours(config.get("colours"))?,
        bar_gap_px: parse_bar_gap_px(config)?,
    })
}

/// Read one heatmap field: a name, or an object with a `field` and no `colour`.
fn parse_heatmap_field(entry: &Value) -> Result<String, String> {
    if ["colour", "color"]
        .iter()
        .any(|key| entry.get(key).is_some())
    {
        return Err(
            "heatmap track fields take no colour; set \"colours\" on the heatmap track".to_string(),
        );
    }
    entry_field(entry)
        .filter(|field| !field.is_empty())
        .map(str::to_string)
        .ok_or_else(|| "each heatmap track field needs a non-empty field name".to_string())
}

/// Add the heatmap cells for `tips` and their ramp legend to `spec`.
///
/// `index` keeps the Vega names unique when a tree has several tracks.
pub(super) fn add_heatmap(
    spec: &mut Value,
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    band: ValueBand,
    track: &HeatmapTrack,
    index: usize,
) {
    let domain = track_domain(shared_domain(tree_nodes, tips, track), track);
    let rows: Vec<Value> = tips
        .iter()
        .flat_map(|(taxon_id, tip)| tip_rows(tree_nodes, taxon_id, *tip, band, track, domain))
        .collect();
    let data_name = format!("{DATA_HEATMAP}{index}");
    insert_layer(
        spec,
        &data_name,
        rows,
        band.region_mark(&data_name),
        usize::MAX,
    );
    add_heatmap_legend(spec, track, domain, index);
}

/// Smallest and largest `display_value` over every tip and field; `None` without numbers.
fn shared_domain(
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    track: &HeatmapTrack,
) -> Option<(f64, f64)> {
    tips.iter()
        .flat_map(|(taxon_id, _)| {
            track
                .fields
                .iter()
                .filter_map(move |field| leaf_number(tree_nodes, taxon_id, field, "display_value"))
        })
        .fold(None, |domain, value| {
            Some(match domain {
                None => (value, value),
                Some((low, high)) => (low.min(value), high.max(value)),
            })
        })
}

/// The domain for `track`: the data's extremes, with `min` and `max` overriding either end.
fn track_domain(data: Option<(f64, f64)>, track: &HeatmapTrack) -> (f64, f64) {
    let (data_low, data_high) = data.unwrap_or((0.0, 1.0));
    (
        track.min.unwrap_or(data_low),
        track.max.unwrap_or(data_high),
    )
}

/// Cells for one tip: one segment per field, coloured by its value on `domain`.
///
/// Fields without a numeric value draw nothing.
fn tip_rows(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    tip: (f64, f64),
    band: ValueBand,
    track: &HeatmapTrack,
    domain: (f64, f64),
) -> Vec<Value> {
    let columns = track.fields.len() as f64;
    track
        .fields
        .iter()
        .enumerate()
        .filter_map(|(column, field)| {
            let value = leaf_number(tree_nodes, taxon_id, field, "display_value")?;
            let fraction = cell_fraction(value, track, domain)?;
            let from = column as f64 / columns;
            let to = (column + 1) as f64 / columns;
            Some(json!({
                "path": band.region_path(tip, from * band.band_px, to * band.band_px),
                "colour": track.ramp.colour_at(fraction),
                "width": band.thickness_px,
            }))
        })
        .collect()
}

/// Fraction of `value` along `domain` on the track's scale, or `None` if the scale cannot place it.
///
/// A flat domain colours every placeable value at the top of the ramp.
fn cell_fraction(value: f64, track: &HeatmapTrack, domain: (f64, f64)) -> Option<f64> {
    let (low, high) = domain;
    if low == high {
        return transform_value(&track.scale, value).map(|_| 1.0);
    }
    scale_fraction(value, &track.scale, [low, high])
}

/// Add the ramp scale over `domain` and a bottom legend whose title wraps the field names.
fn add_heatmap_legend(spec: &mut Value, track: &HeatmapTrack, domain: (f64, f64), index: usize) {
    let scale_name = format!("{HEATMAP_SCALE}{index}");
    let Some(scale) = ramp_scale(&scale_name, &track.scale, [domain.0, domain.1], track.ramp)
    else {
        return;
    };
    let title = json!(wrap_title(&track.fields, TITLE_WRAP_CHARS));
    append_ramp_legend(spec, scale, title);
}

/// Join `fields` with ", " into lines of at most `max_chars`; a field name is never split.
///
/// A wrapped line ends with a comma. A name longer than `max_chars` gets a line to itself.
fn wrap_title(fields: &[String], max_chars: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for field in fields {
        if !current.is_empty() && current.len() + ", ".len() + field.len() > max_chars {
            current.push(',');
            lines.push(std::mem::take(&mut current));
        }
        if !current.is_empty() {
            current.push_str(", ");
        }
        current.push_str(field);
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_bars::BandShape;
    use crate::report::tree_track::DEFAULT_TRACK_WIDTH_PX;

    fn parse(config: Value) -> Result<HeatmapTrack, String> {
        parse_heatmap_track(&config)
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

    fn two_field_track() -> HeatmapTrack {
        HeatmapTrack {
            fields: vec!["x".to_string(), "y".to_string()],
            width_px: 12.0,
            scale: "linear".to_string(),
            min: None,
            max: None,
            ramp: RampColours::default(),
            bar_gap_px: None,
        }
    }

    fn add(track: &HeatmapTrack, tree_nodes: &Value, tips: &[(&str, (f64, f64))]) -> Value {
        let mut spec = json!({"data": [], "marks": [], "scales": [], "legends": []});
        add_heatmap(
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
    fn parse_accepts_field_names_and_objects_with_field_or_name() {
        let track = parse(json!({"fields": ["x", {"field": "y"}, {"name": "z"}]})).unwrap();
        assert_eq!(track.fields, ["x", "y", "z"]);
    }

    #[test]
    fn parse_requires_non_empty_fields_with_a_field_name() {
        assert!(parse(json!({})).is_err());
        assert!(parse(json!({"fields": []})).is_err());
        assert!(parse(json!({"fields": [{"label": "no field"}]})).is_err());
        assert!(parse(json!({"fields": [""]})).is_err());
    }

    #[test]
    fn parse_defaults_width_px() {
        let track = parse(json!({"fields": ["x"]})).unwrap();
        assert_eq!(track.width_px, DEFAULT_TRACK_WIDTH_PX);
    }

    #[test]
    fn parse_rejects_colour_on_a_field_and_points_to_track_colours() {
        for key in ["colour", "color"] {
            let error = parse(json!({"fields": [{"field": "x", (key): "#fff"}]})).unwrap_err();
            assert!(error.contains("\"colours\""), "{key}: {error}");
        }
    }

    #[test]
    fn radial_cells_are_filled_sectors() {
        let tree_nodes = json!({"a": {"fields": {"x": {"display_value": 0.0}}}});
        let radial = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 100.0,
                start_angle: 0.0,
                sweep: std::f64::consts::TAU,
            },
            band_px: 12.0,
            thickness_px: 6.0,
        };
        let track = HeatmapTrack {
            fields: vec!["x".to_string()],
            ..two_field_track()
        };
        let mut spec = json!({"data": [], "marks": [], "scales": [], "legends": []});
        add_heatmap(
            &mut spec,
            tree_nodes.as_object().unwrap(),
            &[("a", (0.0, 100.0))],
            radial,
            &track,
            0,
        );

        assert!(spec["marks"][0]["encode"]["enter"]["fill"].is_object());
        let path = rows(&spec)[0]["path"].as_str().unwrap();
        assert!(path.ends_with('Z'), "expected a sector: {path}");
    }

    #[test]
    fn cells_split_the_band_into_equal_columns_per_tip() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 0.0}, "y": {"display_value": 10.0}}}
        });
        let spec = add(&two_field_track(), &tree_nodes, &[("a", (100.0, 10.0))]);

        let rows = rows(&spec);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["path"], "M100.00,10.00L106.00,10.00");
        assert_eq!(rows[1]["path"], "M106.00,10.00L112.00,10.00");
        assert_eq!(rows[0]["width"], 6.0);
    }

    #[test]
    fn colours_share_one_domain_across_fields_and_tips() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 0.0}, "y": {"display_value": 10.0}}},
            "b": {"fields": {"x": {"display_value": 5.0}}}
        });
        let tips = [("a", (100.0, 10.0)), ("b", (100.0, 20.0))];
        let spec = add(&two_field_track(), &tree_nodes, &tips);

        let rows = rows(&spec);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["colour"], "#f7fbff");
        assert_eq!(rows[1]["colour"], "#08306b");
        assert_eq!(rows[2]["colour"], RampColours::default().colour_at(0.5));
    }

    #[test]
    fn flat_domain_colours_every_cell_at_the_top_of_the_ramp() {
        let tree_nodes = json!({"a": {"fields": {"x": {"display_value": 4.0}}}});
        let track = HeatmapTrack {
            fields: vec!["x".to_string()],
            ..two_field_track()
        };
        let spec = add(&track, &tree_nodes, &[("a", (100.0, 10.0))]);
        assert_eq!(rows(&spec)[0]["colour"], "#08306b");
    }

    #[test]
    fn legend_is_one_ramp_over_the_shared_domain() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 2.0}, "y": {"display_value": 8.0}}}
        });
        let spec = add(&two_field_track(), &tree_nodes, &[("a", (100.0, 10.0))]);

        assert_eq!(spec["scales"].as_array().unwrap().len(), 1);
        assert_eq!(spec["scales"][0]["domain"], json!([2.0, 8.0]));
        assert_eq!(spec["legends"].as_array().unwrap().len(), 1);
        assert_eq!(spec["legends"][0]["title"], json!(["x, y"]));
    }

    #[test]
    fn parse_reads_scale_colours_and_domain_overrides() {
        let track = parse(json!({
            "fields": ["x"],
            "scale": "log10",
            "colours": ["#000000", "#ffffff"],
            "min": 1,
            "max": 100
        }))
        .unwrap();
        assert_eq!(track.scale, "log10");
        assert_eq!(track.ramp.colour_at(1.0), "#ffffff");
        assert_eq!((track.min, track.max), (Some(1.0), Some(100.0)));
    }

    #[test]
    fn parse_rejects_unknown_scales_and_bad_domains() {
        assert!(parse(json!({"fields": ["x"], "scale": "cube"})).is_err());
        assert!(parse(json!({"fields": ["x"], "min": 5, "max": 5})).is_err());
        assert!(parse(json!({"fields": ["x"], "min": 6, "max": 5})).is_err());
        assert!(parse(json!({"fields": ["x"], "min": "low"})).is_err());
    }

    #[test]
    fn min_and_max_override_the_data_domain() {
        let tree_nodes = json!({
            "a": {"fields": {"x": {"display_value": 2.0}, "y": {"display_value": 8.0}}}
        });
        let track = HeatmapTrack {
            min: Some(0.0),
            max: Some(10.0),
            ..two_field_track()
        };
        let spec = add(&track, &tree_nodes, &[("a", (100.0, 10.0))]);

        assert_eq!(spec["scales"][0]["domain"], json!([0.0, 10.0]));
        assert_eq!(
            rows(&spec)[1]["colour"],
            RampColours::default().colour_at(0.8)
        );
    }

    #[test]
    fn log_scale_places_cells_on_the_log_domain() {
        let tree_nodes = json!({"a": {"fields": {"x": {"display_value": 10.0}}}});
        let track = HeatmapTrack {
            fields: vec!["x".to_string()],
            scale: "log10".to_string(),
            min: Some(1.0),
            max: Some(100.0),
            ..two_field_track()
        };
        let spec = add(&track, &tree_nodes, &[("a", (100.0, 10.0))]);
        assert_eq!(
            rows(&spec)[0]["colour"],
            RampColours::default().colour_at(0.5)
        );
    }

    #[test]
    fn wrap_title_keeps_a_short_title_on_one_line() {
        assert_eq!(
            wrap_title(&["x".to_string(), "y".to_string()], 40),
            ["x, y"]
        );
    }

    #[test]
    fn wrap_title_breaks_between_fields_and_ends_wrapped_lines_with_commas() {
        let fields = ["aaaa", "bbbb", "cccc"].map(str::to_string);
        assert_eq!(wrap_title(&fields, 10), ["aaaa, bbbb,", "cccc"]);
    }

    #[test]
    fn wrap_title_gives_a_long_field_its_own_line() {
        let long = "a".repeat(20);
        let fields = ["x".to_string(), long.clone(), "y".to_string()];
        assert_eq!(
            wrap_title(&fields, 5),
            ["x,".to_string(), format!("{long},"), "y".to_string()]
        );
    }
}
