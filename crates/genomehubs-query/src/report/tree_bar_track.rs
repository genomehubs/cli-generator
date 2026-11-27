//! Composable value and category tracks for tip tracks.
//!
//! A value track draws its `field`'s values per tip as bars, arcs, or ramp tiles, scaled by
//! that field's own bounds, in the track's position within the band order. A category track
//! draws each tip's colour for its `field` as one cell. Both take `colour`: `"category"` (the
//! default), `"palette"` for the track's palette colour, or a `#rrggbb` colour for every tip. A
//! value track's `display` is `"bar"` (the default), `"arc"`, or `"ramp"`; arcs fall back to
//! bars where the band is linear.

use serde_json::{json, Map, Value};

use super::palette::is_hex_colour;
use super::plot_spec::AxisMeta;
use super::tree_bars::{
    add_ramp_legend, value_band_px, value_marks, ValueBand, DEFAULT_BAR_COLOUR, RAMP_SCALE,
};
use super::tree_category::{field_colour, insert_layer, node_colour};
use super::tree_layout::{
    parse_bar_gap_px, parse_error_bar_width, ErrorBarWidth, TreeRenderOptions, ValueDisplay,
};
use super::tree_track::{entry_field, parse_width_px, TrackInputs, DEFAULT_TRACK_WIDTH_PX};

/// Vega data name prefix of category track cells; the track index is appended.
const DATA_CATEGORY: &str = "categoryTrack";
/// Suffix prefix for value track marks; the track index is appended.
const VALUE_SUFFIX: &str = "Track";

/// Where a value or category track takes its colour from.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackColour {
    /// The tip's category colour. Value tracks fall back to the default bar colour; category tracks leave the tip blank.
    Category,
    /// The palette colour at this track's position in the track list.
    Palette(String),
    /// One fixed colour for every tip.
    Fixed(String),
}

/// A track that draws the report's y axis per tip as bars, arcs, or ramp tiles.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueTrack {
    /// Field whose tip values the marks show.
    pub(super) field: String,
    /// Mark drawn for each tip: `Bar`, `Arc`, or `Ramp`.
    pub(super) display: ValueDisplay,
    /// Band width in pixels; `None` takes the default share of the layout extent.
    pub(super) width_px: Option<f64>,
    /// Colour of each tip's mark.
    pub(super) colour: TrackColour,
    /// Error bar marker width; `None` inherits the tree-level `error_bar_width`.
    pub(super) error_bar_width: Option<ErrorBarWidth>,
    /// Gap in pixels between this track's bars or arcs; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
    /// Axis of `field`, set by `attach_value_axes`; `None` when the field has no numeric values.
    pub(super) axis: Option<AxisMeta>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryTrack {
    /// Field whose category labels colour the cells.
    pub(super) field: String,
    /// Band width in pixels; `None` takes `DEFAULT_TRACK_WIDTH_PX`.
    pub(super) width_px: Option<f64>,
    /// Colour of each tip's cell.
    pub(super) colour: TrackColour,
    /// Gap in pixels between this track's cells; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
}

/// Read a value track from `config`: optional `display`, `width_px`, `colour`, `bar_gap_px`,
/// and error bar settings (`error_bar_width` or `hide_error_bars`).
///
/// `palette_colour` is the colour used when `colour` is `"palette"`. A display of
/// `"none"` is rejected because a track that draws nothing is a configuration error.
pub(super) fn parse_value_track(
    config: &Value,
    palette_colour: &str,
) -> Result<ValueTrack, String> {
    let display = ValueDisplay::parse(optional_str(config, "display")?)?;
    if display == ValueDisplay::Off {
        return Err("value track display must be \"bar\", \"arc\", or \"ramp\"".to_string());
    }
    Ok(ValueTrack {
        field: track_field(config, "value track")?,
        display,
        width_px: optional_width_px(config, "value track")?,
        colour: parse_track_colour(config, palette_colour)?,
        error_bar_width: parse_error_bar_width(config)?,
        bar_gap_px: parse_bar_gap_px(config)?,
        axis: None,
    })
}

/// Read a category track from `config`: optional `width_px` and `colour`.
///
/// `palette_colour` is the colour used when `colour` is `"palette"`. A `values` list is
/// applied by the API, which resolves aliases into the labels this track draws, so it is
/// not read here.
pub(super) fn parse_category_track(
    config: &Value,
    palette_colour: &str,
) -> Result<CategoryTrack, String> {
    Ok(CategoryTrack {
        field: track_field(config, "category track")?,
        width_px: optional_width_px(config, "category track")?,
        colour: parse_track_colour(config, palette_colour)?,
        bar_gap_px: parse_bar_gap_px(config)?,
    })
}

/// Read the required `field` of a value or category track; `kind` names the track in the error.
fn track_field(config: &Value, kind: &str) -> Result<String, String> {
    entry_field(config)
        .filter(|field| !field.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{kind} needs a non-empty \"field\""))
}

/// Read an optional string field, rejecting a value that is present but not a string.
fn optional_str<'a>(config: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match config.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_str()
            .map(Some)
            .ok_or_else(|| format!("track {key} must be a string, got {value}")),
    }
}

/// Read `width_px` when given; `None` lets the layout choose the default.
fn optional_width_px(config: &Value, kind: &str) -> Result<Option<f64>, String> {
    match config.get("width_px") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => parse_width_px(config, kind).map(Some),
    }
}

/// Read `colour`: `"category"` (the default), `"palette"`, or a `#rrggbb` colour.
///
/// The key `color` is rejected rather than ignored, so a misspelt colour cannot pass silently.
fn parse_track_colour(config: &Value, palette_colour: &str) -> Result<TrackColour, String> {
    if config.get("color").is_some() {
        return Err("track takes \"colour\", not \"color\"".to_string());
    }
    match optional_str(config, "colour")? {
        None | Some("category") => Ok(TrackColour::Category),
        Some("palette") => Ok(TrackColour::Palette(palette_colour.to_string())),
        Some(hex) if is_hex_colour(hex) => Ok(TrackColour::Fixed(hex.to_string())),
        Some(other) => Err(format!(
            "track colour must be \"category\", \"palette\", or a #rrggbb colour, got {other}"
        )),
    }
}

/// Pixel width of a value track: its `width_px`, or the share of `extent_px` its display takes by default.
pub(super) fn value_track_width(track: &ValueTrack, extent_px: f64) -> f64 {
    track
        .width_px
        .unwrap_or_else(|| value_band_px(track.display, extent_px))
}

/// Pixel width of a category track: its `width_px`, or `DEFAULT_TRACK_WIDTH_PX`.
pub(super) fn category_track_width(track: &CategoryTrack) -> f64 {
    track.width_px.unwrap_or(DEFAULT_TRACK_WIDTH_PX)
}

/// Colour of `taxon_id` under `colour`; `None` when a category colour is needed but absent.
fn track_colour(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    colour: &TrackColour,
) -> Option<String> {
    match colour {
        TrackColour::Category => node_colour(tree_nodes, taxon_id).map(str::to_string),
        TrackColour::Palette(text) | TrackColour::Fixed(text) => Some(text.clone()),
    }
}

/// Colour of `taxon_id` for a category track: its own field's colour under `Category`, else `track_colour`.
fn category_track_colour(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    track: &CategoryTrack,
) -> Option<String> {
    match &track.colour {
        TrackColour::Category => {
            field_colour(tree_nodes, taxon_id, &track.field).map(str::to_string)
        }
        colour => track_colour(tree_nodes, taxon_id, colour),
    }
}

/// Colour function for value marks: the track colour, or the default bar colour when a tip has no category colour.
fn value_colour_of<'a>(
    tree_nodes: &'a Map<String, Value>,
    colour: &'a TrackColour,
) -> impl Fn(&str) -> String + 'a {
    move |taxon_id| {
        track_colour(tree_nodes, taxon_id, colour).unwrap_or_else(|| DEFAULT_BAR_COLOUR.to_string())
    }
}

/// Add a value track's marks for the tips in `band`, scaled by the track's own field axis.
///
/// The marks use the track's `display` and colour, and a ramp track adds its own legend
/// named by `index`. Adds nothing when the track has no axis.
pub(super) fn add_value_track(
    spec: &mut Value,
    inputs: &TrackInputs,
    band: ValueBand,
    track: &ValueTrack,
    index: usize,
) {
    let Some(axis) = track.axis.as_ref() else {
        return;
    };
    let options = TreeRenderOptions {
        value_display: track.display,
        error_bar_width: track
            .error_bar_width
            .unwrap_or(inputs.options.error_bar_width),
        ..*inputs.options
    };
    let suffix = format!("{VALUE_SUFFIX}{index}");
    value_marks(
        inputs.tree_nodes,
        inputs.tips,
        axis,
        band,
        &options,
        value_colour_of(inputs.tree_nodes, &track.colour),
    )
    .insert_into(spec, &suffix);
    if track.display == ValueDisplay::Ramp {
        add_ramp_legend(spec, axis, options.ramp, &format!("{RAMP_SCALE}{suffix}"));
    }
}

/// Add a category track's cells for the tips in `band`; a tip with no colour gets no cell.
pub(super) fn add_category_track(
    spec: &mut Value,
    inputs: &TrackInputs,
    band: ValueBand,
    track: &CategoryTrack,
    index: usize,
) {
    let data_name = format!("{DATA_CATEGORY}{index}");
    let rows: Vec<Value> = inputs
        .tips
        .iter()
        .filter_map(|(taxon_id, tip)| {
            let colour = category_track_colour(inputs.tree_nodes, taxon_id, track)?;
            Some(json!({
                "path": band.region_path(*tip, 0.0, band.band_px),
                "colour": colour,
                "width": band.thickness_px,
            }))
        })
        .collect();
    insert_layer(
        spec,
        &data_name,
        rows,
        band.region_mark(&data_name),
        usize::MAX,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::display::TickLabelPlacement;
    use crate::report::plot_spec::AxisMeta;
    use crate::report::tree_bars::BandShape;
    use crate::report::tree_layout::TipAlignment;

    const PALETTE_COLOUR: &str = "#aaaaaa";

    fn axis() -> AxisMeta {
        AxisMeta {
            field: "genome_size".to_string(),
            label: None,
            scale: "linear".to_string(),
            domain: [0.0, 100.0],
            tick_values: vec![],
            tick_labels: vec![],
            value_type: "integer".to_string(),
            tick_label_placement: TickLabelPlacement::OnTick,
            tick_label_stride: 1,
            tick_label_max_length: None,
        }
    }

    fn band() -> ValueBand {
        ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 200.0,
            },
            band_px: 120.0,
            thickness_px: 6.0,
        }
    }

    /// Tree where `a` and `c` have category colours (`catColour` and `rank` field colours) and `a` and `b` have a genome size.
    fn tree_nodes() -> Map<String, Value> {
        json!({
            "a": {"catColour": "#ff0000", "fieldColours": {"rank": "#ff0000"}, "fields": {"genome_size": {"display_value": 50.0}}},
            "b": {"fields": {"genome_size": {"display_value": 80.0}}},
            "c": {"catColour": "#00ff00", "fieldColours": {"rank": "#00ff00"}}
        })
        .as_object()
        .unwrap()
        .clone()
    }

    fn tips() -> [(&'static str, (f64, f64)); 3] {
        [
            ("a", (100.0, 10.0)),
            ("b", (100.0, 60.0)),
            ("c", (100.0, 110.0)),
        ]
    }

    fn empty_spec() -> Value {
        json!({"data": [], "marks": [], "scales": [], "legends": []})
    }

    fn data_rows<'a>(spec: &'a Value, name: &str) -> &'a Vec<Value> {
        spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()["values"]
            .as_array()
            .unwrap()
    }

    fn options(display: ValueDisplay) -> TreeRenderOptions {
        TreeRenderOptions {
            alignment: TipAlignment::None,
            value_display: display,
            ..TreeRenderOptions::default()
        }
    }

    #[test]
    fn value_track_defaults_to_bar_and_category_colour() {
        let track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        assert_eq!(track.field, "genome_size");
        assert_eq!(track.display, ValueDisplay::Bar);
        assert_eq!(track.width_px, None);
        assert_eq!(track.colour, TrackColour::Category);
    }

    #[test]
    fn value_track_reads_display_width_and_palette_colour() {
        let config =
            json!({"field": "genome_size", "display": "arc", "width_px": 30, "colour": "palette"});
        let track = parse_value_track(&config, PALETTE_COLOUR).unwrap();
        assert_eq!(track.display, ValueDisplay::Arc);
        assert_eq!(track.width_px, Some(30.0));
        assert_eq!(
            track.colour,
            TrackColour::Palette(PALETTE_COLOUR.to_string())
        );
    }

    #[test]
    fn value_track_rejects_display_none_unknown_and_non_string() {
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": "none"}),
            PALETTE_COLOUR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": "ribbon"}),
            PALETTE_COLOUR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": 3}),
            PALETTE_COLOUR
        )
        .is_err());
    }

    #[test]
    fn value_track_reads_error_bar_and_gap_overrides() {
        let track = parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": 1, "bar_gap_px": 0}),
            PALETTE_COLOUR,
        )
        .unwrap();
        assert_eq!(track.error_bar_width, Some(ErrorBarWidth::Px(1.0)));
        assert_eq!(track.bar_gap_px, Some(0.0));

        let hidden = parse_value_track(
            &json!({"field": "genome_size", "hide_error_bars": true}),
            PALETTE_COLOUR,
        )
        .unwrap();
        assert_eq!(hidden.error_bar_width, Some(ErrorBarWidth::Px(0.0)));

        let inherited =
            parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        assert_eq!(inherited.error_bar_width, None);
        assert_eq!(inherited.bar_gap_px, None);
    }

    #[test]
    fn value_track_rejects_negative_error_bar_width_and_gap() {
        assert!(parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": -1}),
            PALETTE_COLOUR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "bar_gap_px": -2}),
            PALETTE_COLOUR
        )
        .is_err());
    }

    #[test]
    fn value_track_error_bar_width_overrides_tree_level() {
        let nodes = json!({"a": {"catColour": "#ff0000", "fields": {"genome_size": {"display_value": 50.0, "min": 20.0, "max": 70.0}}}})
            .as_object()
            .unwrap()
            .clone();
        let tip_points = [("a", (100.0, 10.0))];
        let mut inherit =
            parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        inherit.axis = Some(axis());
        let mut hidden = parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": 0}),
            PALETTE_COLOUR,
        )
        .unwrap();
        hidden.axis = Some(axis());
        let opts = options(ValueDisplay::Bar);
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &opts,
        };

        let mut inherited_spec = empty_spec();
        add_value_track(&mut inherited_spec, &inputs, band(), &inherit, 0);
        assert_eq!(data_rows(&inherited_spec, "valueBarsTrack0").len(), 2);

        let mut hidden_spec = empty_spec();
        add_value_track(&mut hidden_spec, &inputs, band(), &hidden, 0);
        assert_eq!(data_rows(&hidden_spec, "valueBarsTrack0").len(), 1);
    }

    #[test]
    fn value_track_rejects_non_positive_width() {
        assert!(parse_value_track(
            &json!({"field": "genome_size", "width_px": 0}),
            PALETTE_COLOUR
        )
        .is_err());
    }

    #[test]
    fn track_colour_accepts_fixed_hex_and_rejects_others() {
        let fixed = parse_category_track(
            &json!({"field": "rank", "colour": "#123456"}),
            PALETTE_COLOUR,
        )
        .unwrap();
        assert_eq!(fixed.colour, TrackColour::Fixed("#123456".to_string()));
        assert!(
            parse_category_track(&json!({"field": "rank", "colour": "red"}), PALETTE_COLOUR)
                .is_err()
        );
        assert!(parse_category_track(
            &json!({"field": "rank", "color": "#123456"}),
            PALETTE_COLOUR
        )
        .is_err());
    }

    #[test]
    fn category_track_defaults_to_category_colour_and_default_width() {
        let track = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOUR).unwrap();
        assert_eq!(track.colour, TrackColour::Category);
        assert_eq!(category_track_width(&track), DEFAULT_TRACK_WIDTH_PX);
    }

    #[test]
    fn value_track_width_defaults_to_display_share_of_extent() {
        let bar = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        assert_eq!(
            value_track_width(&bar, 500.0),
            value_band_px(ValueDisplay::Bar, 500.0)
        );
        let ramp = parse_value_track(
            &json!({"field": "genome_size", "display": "ramp"}),
            PALETTE_COLOUR,
        )
        .unwrap();
        assert_eq!(
            value_track_width(&ramp, 500.0),
            value_band_px(ValueDisplay::Ramp, 500.0)
        );
        let fixed = parse_value_track(
            &json!({"field": "genome_size", "width_px": 9}),
            PALETTE_COLOUR,
        )
        .unwrap();
        assert_eq!(value_track_width(&fixed, 500.0), 9.0);
    }

    #[test]
    fn category_track_width_uses_explicit_width() {
        let track =
            parse_category_track(&json!({"field": "rank", "width_px": 7}), PALETTE_COLOUR).unwrap();
        assert_eq!(category_track_width(&track), 7.0);
    }

    #[test]
    fn category_track_colours_tips_by_category_and_leaves_blanks_empty() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let track = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOUR).unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 0);
        let rows = data_rows(&spec, "categoryTrack0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["colour"], "#ff0000");
        assert_eq!(rows[1]["colour"], "#00ff00");
    }

    #[test]
    fn category_track_fixed_colour_paints_every_tip() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let track = parse_category_track(
            &json!({"field": "rank", "colour": "#123456"}),
            PALETTE_COLOUR,
        )
        .unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 1);
        let rows = data_rows(&spec, "categoryTrack1");
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| row["colour"] == "#123456"));
    }

    #[test]
    fn value_track_draws_bars_for_tips_with_values() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let mut track =
            parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        track.axis = Some(axis());
        let opts = options(ValueDisplay::Bar);
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &opts,
        };
        let mut spec = empty_spec();
        add_value_track(&mut spec, &inputs, band(), &track, 0);
        let rows = data_rows(&spec, "valueBarsTrack0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["colour"], "#ff0000");
        assert_eq!(rows[1]["colour"], DEFAULT_BAR_COLOUR);
    }

    #[test]
    fn value_track_ramp_adds_legend_scoped_to_its_index() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let mut track = parse_value_track(
            &json!({"field": "genome_size", "display": "ramp"}),
            PALETTE_COLOUR,
        )
        .unwrap();
        track.axis = Some(axis());
        let opts = options(ValueDisplay::Ramp);
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &opts,
        };
        let mut spec = empty_spec();
        add_value_track(&mut spec, &inputs, band(), &track, 2);
        let scale_names: Vec<&Value> = spec["scales"]
            .as_array()
            .unwrap()
            .iter()
            .map(|scale| &scale["name"])
            .collect();
        assert!(scale_names.contains(&&json!("valueRampTrack2")));
        assert_eq!(spec["legends"][0]["fill"], "valueRampTrack2");
    }

    #[test]
    fn value_track_without_axis_adds_nothing() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOUR).unwrap();
        let opts = options(ValueDisplay::Bar);
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &opts,
        };
        let mut spec = empty_spec();
        add_value_track(&mut spec, &inputs, band(), &track, 0);
        assert!(spec["data"].as_array().unwrap().is_empty());
        assert!(spec["marks"].as_array().unwrap().is_empty());
    }
}
