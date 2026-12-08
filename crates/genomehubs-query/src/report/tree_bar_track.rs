//! Composable value and category tracks for tip tracks.
//!
//! A value track draws its `field`'s values per tip as bars, arcs, or ramp tiles, scaled by
//! that field's own bounds, in the track's position within the band order. A category track
//! draws each tip's color for its `field` as one cell. Both take `color` (legacy `colour` also
//! accepted): `"category"` (the default), `"palette"` for the track's palette color, or a
//! `#rrggbb` color for every tip. A
//! value track's `display` is `"bar"` (the default), `"arc"`, `"ramp"`, or `"dot"`; arcs fall back
//! to bars where the band is linear, and dots are centred in the band with no error whiskers.

use serde_json::{json, Map, Value};

use super::palette::is_hex_color;
use super::plot_spec::AxisMeta;
use super::tree_bars::{
    add_ramp_legend, path_mark, slot_band, value_band_px, value_marks_styled, AxisStyle,
    GridlineStyle, ValueBand, RAMP_SCALE,
};
use super::tree_category::{field_color, insert_layer, node_color};
use super::tree_dot::{band_centre, dot_mark, dot_row, max_radius_px, ring_mark};
use super::tree_layout::{
    parse_bar_gap_px, parse_error_bar_width, CollapsedValues, ErrorBarWidth, TreeRenderOptions,
    ValueDisplay,
};
use super::tree_track::{entry_field, parse_width_px, TrackInputs, DEFAULT_TRACK_WIDTH_PX};
use super::tree_value_axis::with_explicit_ticks;

/// Vega data name prefix of category track cells; the track index is appended.
const DATA_CATEGORY: &str = "categoryTrack";
/// Suffix appended to a category track's data name for its open (ambiguous) cells.
const DATA_CATEGORY_OPEN: &str = "Open";
/// Node key holding each collapsed field's mixed-category flags.
const CAT_MIXED_KEY: &str = "catMixed";
/// Grey drawn for an ambiguous collapsed category, as an open outline or ring.
const AMBIGUOUS_COLOR: &str = "#9e9e9e";
/// Stroke width in pixels of an ambiguous collapsed category outline.
const AMBIGUOUS_OUTLINE_PX: f64 = 1.0;
/// Suffix prefix for value track marks; the track index is appended.
const VALUE_SUFFIX: &str = "Track";

/// Where a value or category track takes its color from.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackColor {
    /// The tip's category color. Value tracks fall back to the default bar color; category tracks leave the tip blank.
    Category,
    /// The palette color at this track's position in the track list.
    Palette(String),
    /// One fixed color for every tip.
    Fixed(String),
}

/// Which ticks a value track draws, from its `ticks` list.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum TickSpec {
    /// The axis's own ticks, placed by its `gridlines` count.
    Default,
    /// These values in ascending order. Values outside the axis domain are dropped.
    Values(Vec<f64>),
    /// No gridlines or tick labels, and no layout space reserved for them.
    Hidden,
}

/// A track that draws the report's y axis per tip as bars, arcs, or ramp tiles.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueTrack {
    /// Field whose tip values the marks show.
    pub(super) field: String,
    /// Mark drawn for each tip: `Bar`, `Arc`, `Ramp`, or `Dot`.
    pub(super) display: ValueDisplay,
    /// Band width in pixels; `None` takes the default share of the layout extent.
    pub(super) width_px: Option<f64>,
    /// Color of each tip's mark.
    pub(super) color: TrackColor,
    /// Error bar marker width; `None` inherits the tree-level `error_bar_width`.
    pub(super) error_bar_width: Option<ErrorBarWidth>,
    /// Gap in pixels between this track's bars or arcs; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
    /// Which value a collapsed tip's solid mark shows; resolved from `collapsed_values`.
    pub(super) collapsed_values: CollapsedValues,
    /// Ticks the axis draws for this track.
    pub(super) ticks: TickSpec,
    /// How the gridlines are drawn.
    pub(super) gridlines: GridlineStyle,
    /// Axis of `field`, set by `attach_value_axes`; `None` when the field has no numeric values.
    pub(super) axis: Option<AxisMeta>,
}

impl ValueTrack {
    /// The track's axis with its explicit ticks applied, or unchanged when it sets none.
    pub(super) fn ticked_axis(&self, axis: &AxisMeta) -> AxisMeta {
        match &self.ticks {
            TickSpec::Values(values) => with_explicit_ticks(axis, values),
            TickSpec::Default | TickSpec::Hidden => axis.clone(),
        }
    }

    /// The axis marks this track draws: none when its ticks are hidden.
    pub(super) fn axis_style(&self) -> AxisStyle {
        match self.ticks {
            TickSpec::Hidden => AxisStyle {
                gridlines: GridlineStyle::Off,
                ticks: false,
            },
            TickSpec::Default | TickSpec::Values(_) => AxisStyle {
                gridlines: self.gridlines,
                ticks: true,
            },
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct CategoryTrack {
    /// Field whose category labels color the cells.
    pub(super) field: String,
    /// Name other tracks use to reference this category, such as a phylopic `tip_color_by`.
    pub(super) id: String,
    /// Band width in pixels; `None` takes `DEFAULT_TRACK_WIDTH_PX`.
    pub(super) width_px: Option<f64>,
    /// Color of each tip's cell.
    pub(super) color: TrackColor,
    /// Gap in pixels between this track's cells; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
    /// Mark drawn for each tip: a bar cell or a dot.
    pub(super) display: CategoryCellDisplay,
    /// How a collapsed tip with mixed categories is drawn.
    pub(super) collapsed_values: CategoryCollapsed,
}

/// How a collapsed tip's category is drawn when its children disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CategoryCollapsed {
    /// An open grey outline (or ring for dots) when the children are mixed; the dominant color otherwise.
    #[default]
    Range,
    /// The dominant category's color, whether or not the children are mixed.
    Mode,
}

/// Read a category track's `collapsed_values`: `"range"` (the default) or `"mode"`.
fn parse_category_collapsed(config: &Value) -> Result<CategoryCollapsed, String> {
    match optional_str(config, "collapsed_values")? {
        None | Some("range") => Ok(CategoryCollapsed::Range),
        Some("mode") => Ok(CategoryCollapsed::Mode),
        Some(other) => Err(format!(
            "category track collapsed_values must be \"range\" or \"mode\", got \"{other}\""
        )),
    }
}

/// The mark a category track draws for each tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CategoryCellDisplay {
    /// A cell across the tip's band, or its wedge slot on a collapsed tip.
    #[default]
    Bar,
    /// A dot at the single-tip size, colored by category.
    Dot,
}

/// Read a category track's `display`: `"bar"` (the default, also spelt `"arc"`) or `"dot"`.
///
/// Categories have no arc geometry beyond the band, so `"arc"` draws the same cells as `"bar"`.
fn parse_category_display(config: &Value) -> Result<CategoryCellDisplay, String> {
    match optional_str(config, "display")? {
        None | Some("bar") | Some("arc") => Ok(CategoryCellDisplay::Bar),
        Some("dot") => Ok(CategoryCellDisplay::Dot),
        Some(other) => Err(format!(
            "category track display must be \"bar\", \"arc\", or \"dot\", got \"{other}\""
        )),
    }
}

/// Read a value track from `config`: optional `display`, `width_px`, `color` (legacy `colour` also
/// accepted), `bar_gap_px`, error bar settings (`error_bar_width` or `hide_error_bars`), `ticks`,
/// and `gridlines`.
///
/// `palette_color` is the color used when `color` is `"palette"`. A display of
/// `"none"` is rejected because a track that draws nothing is a configuration error.
pub(super) fn parse_value_track(config: &Value, palette_color: &str) -> Result<ValueTrack, String> {
    let display = ValueDisplay::parse(optional_str(config, "display")?)?;
    if display == ValueDisplay::Off {
        return Err(
            "value track display must be \"bar\", \"arc\", \"ramp\", or \"dot\"".to_string(),
        );
    }
    Ok(ValueTrack {
        field: track_field(config, "value track")?,
        display,
        width_px: optional_width_px(config, "value track")?,
        color: parse_track_color(config, palette_color)?,
        error_bar_width: parse_error_bar_width(config)?,
        bar_gap_px: parse_bar_gap_px(config)?,
        collapsed_values: parse_collapsed_values(config, display)?,
        ticks: parse_ticks(config)?,
        gridlines: GridlineStyle::parse(optional_str(config, "gridlines")?)?,
        axis: None,
    })
}

/// Read `collapsed_values` for a value track: `"range"` (the default for bars, arcs, and dots),
/// `"min"`, `"max"`, or `"midpoint"` (the default for ramps).
///
/// A ramp cannot show a range, so `"range"` on a ramp is rejected.
fn parse_collapsed_values(
    config: &Value,
    display: ValueDisplay,
) -> Result<CollapsedValues, String> {
    let Some(name) = optional_str(config, "collapsed_values")? else {
        return Ok(match display {
            ValueDisplay::Ramp => CollapsedValues::Midpoint,
            _ => CollapsedValues::Range,
        });
    };
    let mode = CollapsedValues::parse(name)?;
    if display == ValueDisplay::Ramp && mode == CollapsedValues::Range {
        return Err("ramp value track collapsed_values cannot be \"range\"".to_string());
    }
    Ok(mode)
}

/// Read `ticks`: absent or null keeps the axis's own ticks, an empty list hides them, and a
/// list of numbers places them.
fn parse_ticks(config: &Value) -> Result<TickSpec, String> {
    let Some(entries) = config.get("ticks").filter(|ticks| !ticks.is_null()) else {
        return Ok(TickSpec::Default);
    };
    let entries = entries
        .as_array()
        .ok_or("track ticks must be a list of numbers, or an empty list to hide the axis")?;
    if entries.is_empty() {
        return Ok(TickSpec::Hidden);
    }
    entries
        .iter()
        .map(|entry| {
            entry
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("track ticks must be finite numbers, got {entry}"))
        })
        .collect::<Result<Vec<f64>, String>>()
        .map(TickSpec::Values)
}

/// Read a category track from `config`: optional `id`, `display`, `width_px`, and `color` (legacy
/// `colour` also accepted).
///
/// `id` defaults to the field name and must be unique among the category tracks of a tree.
/// `palette_color` is the color used when `color` is `"palette"`. A `values` list is
/// applied by the API, which resolves aliases into the labels this track draws, so it is
/// not read here.
pub(super) fn parse_category_track(
    config: &Value,
    palette_color: &str,
) -> Result<CategoryTrack, String> {
    let field = track_field(config, "category track")?;
    let id = parse_category_id(config, &field)?;
    Ok(CategoryTrack {
        field,
        id,
        width_px: optional_width_px(config, "category track")?,
        color: parse_track_color(config, palette_color)?,
        bar_gap_px: parse_bar_gap_px(config)?,
        display: parse_category_display(config)?,
        collapsed_values: parse_category_collapsed(config)?,
    })
}

/// Read the optional category `id`, which defaults to `field` and must not be empty.
pub(super) fn parse_category_id(config: &Value, field: &str) -> Result<String, String> {
    match optional_str(config, "id")? {
        None => Ok(field.to_string()),
        Some("") => Err("category track id must not be empty".to_string()),
        Some(id) => Ok(id.to_string()),
    }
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

/// Read `color` (or the legacy `colour`): `"category"` (the default), `"palette"`, or a `#rrggbb` color.
///
/// Giving both keys is rejected rather than guessing which one applies.
fn parse_track_color(config: &Value, palette_color: &str) -> Result<TrackColor, String> {
    let value = match (config.get("color"), config.get("colour")) {
        (Some(_), Some(_)) => {
            return Err("track takes \"color\" or \"colour\", not both".to_string())
        }
        (Some(_), None) => optional_str(config, "color")?,
        _ => optional_str(config, "colour")?,
    };
    match value {
        None | Some("category") => Ok(TrackColor::Category),
        Some("palette") => Ok(TrackColor::Palette(palette_color.to_string())),
        Some(hex) if is_hex_color(hex) => Ok(TrackColor::Fixed(hex.to_string())),
        Some(other) => Err(format!(
            "track color must be \"category\", \"palette\", or a #rrggbb color, got {other}"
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

/// Color of `taxon_id` under `color`; `None` when a category color is needed but absent.
fn track_color(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    color: &TrackColor,
) -> Option<String> {
    match color {
        TrackColor::Category => node_color(tree_nodes, taxon_id).map(str::to_string),
        TrackColor::Palette(text) | TrackColor::Fixed(text) => Some(text.clone()),
    }
}

/// Color of `taxon_id` for a category track: its own colors under `Category`, else `track_color`.
fn category_track_color(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    track: &CategoryTrack,
) -> Option<String> {
    match &track.color {
        TrackColor::Category => field_color(tree_nodes, taxon_id, &track.id).map(str::to_string),
        color => track_color(tree_nodes, taxon_id, color),
    }
}

/// Color function for value marks: the track color, or `default_bar` when a tip has no category color.
fn value_color_of<'a>(
    tree_nodes: &'a Map<String, Value>,
    color: &'a TrackColor,
    default_bar: &'a str,
) -> impl Fn(&str) -> String + 'a {
    move |taxon_id| {
        track_color(tree_nodes, taxon_id, color).unwrap_or_else(|| default_bar.to_string())
    }
}

/// Add a value track's marks for the tips in `band`, scaled by the track's own field axis.
///
/// The marks use the track's `display` and color, and a ramp track adds its own legend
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
        bar_gap_px: track.bar_gap_px.or(inputs.options.bar_gap_px),
        collapsed_values: track.collapsed_values,
        ..inputs.options.clone()
    };
    let suffix = format!("{VALUE_SUFFIX}{index}");
    let ticked = track.ticked_axis(axis);
    value_marks_styled(
        inputs.tree_nodes,
        inputs.tips,
        &ticked,
        band,
        &options,
        track.axis_style(),
        value_color_of(
            inputs.tree_nodes,
            &track.color,
            &inputs.options.theme.default_bar,
        ),
    )
    .insert_into(spec, &suffix);
    if track.display == ValueDisplay::Ramp {
        add_ramp_legend(
            spec,
            &ticked,
            &options.ramp,
            &format!("{RAMP_SCALE}{suffix}"),
        );
    }
}

/// Add a category track's marks for the tips in `band`; a tip with no color gets no mark.
///
/// A `bar` cell fills the tip's band, or its wedge slot on a collapsed tip. A `dot` is the
/// single-tip size wherever it sits, so a collapsed tip never draws a larger dot.
pub(super) fn add_category_track(
    spec: &mut Value,
    inputs: &TrackInputs,
    band: ValueBand,
    track: &CategoryTrack,
    index: usize,
) {
    let data_name = format!("{DATA_CATEGORY}{index}");
    let open_name = format!("{data_name}{DATA_CATEGORY_OPEN}");
    match track.display {
        CategoryCellDisplay::Bar => {
            insert_layer(
                spec,
                &data_name,
                category_cell_rows(inputs, band, track, false),
                band.region_mark(&data_name),
                usize::MAX,
            );
            let open_rows = category_cell_rows(inputs, band, track, true);
            if !open_rows.is_empty() {
                insert_layer(
                    spec,
                    &open_name,
                    open_rows,
                    path_mark(&open_name),
                    usize::MAX,
                );
            }
        }
        CategoryCellDisplay::Dot => {
            insert_layer(
                spec,
                &data_name,
                category_dot_rows(inputs, band, track, false),
                dot_mark(&data_name),
                usize::MAX,
            );
            let open_rows = category_dot_rows(inputs, band, track, true);
            if !open_rows.is_empty() {
                insert_layer(
                    spec,
                    &open_name,
                    open_rows,
                    ring_mark(&open_name),
                    usize::MAX,
                );
            }
        }
    }
}

/// A tip's category color and whether it is drawn as an open, ambiguous mark.
struct CategoryCell {
    color: String,
    outlined: bool,
}

/// The category cell for `taxon_id`, or `None` when the tip has no color.
///
/// A collapsed tip is outlined when `collapsed_values` is `range` and its children disagree.
fn category_cell(
    inputs: &TrackInputs,
    taxon_id: &str,
    track: &CategoryTrack,
) -> Option<CategoryCell> {
    let color = category_track_color(inputs.tree_nodes, taxon_id, track)?;
    let outlined = track.collapsed_values == CategoryCollapsed::Range
        && is_mixed_category(inputs.tree_nodes, taxon_id, &track.field);
    Some(CategoryCell { color, outlined })
}

/// Whether a collapsed tip's children disagree on `field`, from its `catMixed` flag.
fn is_mixed_category(tree_nodes: &Map<String, Value>, taxon_id: &str, field: &str) -> bool {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get(CAT_MIXED_KEY))
        .and_then(|mixed| mixed.get(field))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Cell rows for a category track's bars: each tip's cell, sized to its wedge slot when collapsed.
///
/// `outlined` selects the ambiguous cells, drawn as a grey outline, or the solid ones.
fn category_cell_rows(
    inputs: &TrackInputs,
    band: ValueBand,
    track: &CategoryTrack,
    outlined: bool,
) -> Vec<Value> {
    let gap_px = track.bar_gap_px.or(inputs.options.bar_gap_px);
    inputs
        .tips
        .iter()
        .filter_map(|(taxon_id, tip)| {
            let cell = category_cell(inputs, taxon_id, track)?;
            if cell.outlined != outlined {
                return None;
            }
            let slot_px = inputs.options.tip_slots.get(*taxon_id).copied();
            let shape = slot_band(band, slot_px, gap_px);
            if outlined {
                return Some(json!({
                    "path": shape.outline_path(*tip, 0.0, shape.band_px),
                    "color": AMBIGUOUS_COLOR,
                    "width": AMBIGUOUS_OUTLINE_PX,
                }));
            }
            Some(json!({
                "path": shape.region_path(*tip, 0.0, shape.band_px),
                "color": cell.color,
                "width": shape.thickness_px,
            }))
        })
        .collect()
}

/// Dot rows for a category track: every tip's dot at the single-tip radius, centred in the band.
///
/// `outlined` selects the ambiguous dots, drawn as a grey ring, or the solid ones.
fn category_dot_rows(
    inputs: &TrackInputs,
    band: ValueBand,
    track: &CategoryTrack,
    outlined: bool,
) -> Vec<Value> {
    let radius_px = max_radius_px(band, inputs.options.dot_overlap());
    inputs
        .tips
        .iter()
        .filter_map(|(taxon_id, tip)| {
            let cell = category_cell(inputs, taxon_id, track)?;
            if cell.outlined != outlined {
                return None;
            }
            let color = if outlined {
                AMBIGUOUS_COLOR.to_string()
            } else {
                cell.color
            };
            Some(dot_row(band_centre(band, *tip), radius_px, &color))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::display::TickLabelPlacement;
    use crate::report::plot_spec::AxisMeta;
    use crate::report::tree_bars::BandShape;
    use crate::report::tree_layout::TipAlignment;

    const PALETTE_COLOR: &str = "#aaaaaa";
    const DEFAULT_BAR_COLOR: &str = "#4e79a7";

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

    /// Tree where `a` and `c` have category colors (`catColor` and `rank` field colors) and `a` and `b` have a genome size.
    fn tree_nodes() -> Map<String, Value> {
        json!({
            "a": {"catColor": "#ff0000", "fieldColors": {"rank": "#ff0000"}, "fields": {"genome_size": {"display_value": 50.0}}},
            "b": {"fields": {"genome_size": {"display_value": 80.0}}},
            "c": {"catColor": "#00ff00", "fieldColors": {"rank": "#00ff00"}}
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
    fn value_track_defaults_to_bar_and_category_color() {
        let track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
        assert_eq!(track.field, "genome_size");
        assert_eq!(track.display, ValueDisplay::Bar);
        assert_eq!(track.width_px, None);
        assert_eq!(track.color, TrackColor::Category);
    }

    #[test]
    fn value_track_reads_display_width_and_palette_color() {
        let config =
            json!({"field": "genome_size", "display": "arc", "width_px": 30, "color": "palette"});
        let track = parse_value_track(&config, PALETTE_COLOR).unwrap();
        assert_eq!(track.display, ValueDisplay::Arc);
        assert_eq!(track.width_px, Some(30.0));
        assert_eq!(track.color, TrackColor::Palette(PALETTE_COLOR.to_string()));
    }

    #[test]
    fn value_track_rejects_display_none_unknown_and_non_string() {
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": "none"}),
            PALETTE_COLOR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": "ribbon"}),
            PALETTE_COLOR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "display": 3}),
            PALETTE_COLOR
        )
        .is_err());
    }

    #[test]
    fn value_track_reads_error_bar_and_gap_overrides() {
        let track = parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": 1, "bar_gap_px": 0}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(track.error_bar_width, Some(ErrorBarWidth::Px(1.0)));
        assert_eq!(track.bar_gap_px, Some(0.0));

        let hidden = parse_value_track(
            &json!({"field": "genome_size", "hide_error_bars": true}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(hidden.error_bar_width, Some(ErrorBarWidth::Px(0.0)));

        let inherited = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
        assert_eq!(inherited.error_bar_width, None);
        assert_eq!(inherited.bar_gap_px, None);
    }

    #[test]
    fn value_track_rejects_negative_error_bar_width_and_gap() {
        assert!(parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": -1}),
            PALETTE_COLOR
        )
        .is_err());
        assert!(parse_value_track(
            &json!({"field": "genome_size", "bar_gap_px": -2}),
            PALETTE_COLOR
        )
        .is_err());
    }

    #[test]
    fn value_track_error_bar_width_overrides_tree_level() {
        let nodes = json!({"a": {"catColor": "#ff0000", "fields": {"genome_size": {"display_value": 50.0, "min": 20.0, "max": 70.0}}}})
            .as_object()
            .unwrap()
            .clone();
        let tip_points = [("a", (100.0, 10.0))];
        let mut inherit =
            parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
        inherit.axis = Some(axis());
        let mut hidden = parse_value_track(
            &json!({"field": "genome_size", "error_bar_width": 0}),
            PALETTE_COLOR,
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
            PALETTE_COLOR
        )
        .is_err());
    }

    #[test]
    fn track_color_accepts_fixed_hex_and_rejects_others() {
        let fixed =
            parse_category_track(&json!({"field": "rank", "color": "#123456"}), PALETTE_COLOR)
                .unwrap();
        assert_eq!(fixed.color, TrackColor::Fixed("#123456".to_string()));
        let legacy = parse_category_track(
            &json!({"field": "rank", "colour": "#123456"}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(legacy.color, TrackColor::Fixed("#123456".to_string()));
        assert!(
            parse_category_track(&json!({"field": "rank", "color": "red"}), PALETTE_COLOR).is_err()
        );
    }

    #[test]
    fn track_color_rejects_both_keys() {
        assert!(parse_category_track(
            &json!({"field": "rank", "color": "#123456", "colour": "#123456"}),
            PALETTE_COLOR
        )
        .is_err());
    }

    #[test]
    fn category_track_defaults_to_category_color_and_default_width() {
        let track = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOR).unwrap();
        assert_eq!(track.color, TrackColor::Category);
        assert_eq!(category_track_width(&track), DEFAULT_TRACK_WIDTH_PX);
    }

    #[test]
    fn value_track_width_defaults_to_display_share_of_extent() {
        let bar = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
        assert_eq!(
            value_track_width(&bar, 500.0),
            value_band_px(ValueDisplay::Bar, 500.0)
        );
        let ramp = parse_value_track(
            &json!({"field": "genome_size", "display": "ramp"}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(
            value_track_width(&ramp, 500.0),
            value_band_px(ValueDisplay::Ramp, 500.0)
        );
        let fixed = parse_value_track(
            &json!({"field": "genome_size", "width_px": 9}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(value_track_width(&fixed, 500.0), 9.0);
    }

    #[test]
    fn category_track_width_uses_explicit_width() {
        let track =
            parse_category_track(&json!({"field": "rank", "width_px": 7}), PALETTE_COLOR).unwrap();
        assert_eq!(category_track_width(&track), 7.0);
    }

    #[test]
    fn category_track_colors_tips_by_category_and_leaves_blanks_empty() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let track = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOR).unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 0);
        let rows = data_rows(&spec, "categoryTrack0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["color"], "#ff0000");
        assert_eq!(rows[1]["color"], "#00ff00");
    }

    #[test]
    fn category_track_fixed_color_paints_every_tip() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let track =
            parse_category_track(&json!({"field": "rank", "color": "#123456"}), PALETTE_COLOR)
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
        assert!(rows.iter().all(|row| row["color"] == "#123456"));
    }

    #[test]
    fn value_track_draws_bars_for_tips_with_values() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let mut track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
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
        assert_eq!(rows[0]["color"], "#ff0000");
        assert_eq!(rows[1]["color"], DEFAULT_BAR_COLOR);
    }

    #[test]
    fn value_track_ramp_adds_legend_scoped_to_its_index() {
        let nodes = tree_nodes();
        let tip_points = tips();
        let mut track = parse_value_track(
            &json!({"field": "genome_size", "display": "ramp"}),
            PALETTE_COLOR,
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
        let track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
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

    #[test]
    fn parse_ticks_absent_or_null_keeps_default_ticks() {
        let absent = json!({"field": "genome_size"});
        let null = json!({"field": "genome_size", "ticks": null});
        for config in [absent, null] {
            let track = parse_value_track(&config, PALETTE_COLOR).unwrap();
            assert!(matches!(track.ticks, TickSpec::Default));
        }
    }

    #[test]
    fn parse_ticks_empty_list_hides_the_axis() {
        let track = parse_value_track(&json!({"field": "genome_size", "ticks": []}), PALETTE_COLOR)
            .unwrap();
        assert!(matches!(track.ticks, TickSpec::Hidden));
    }

    #[test]
    fn parse_ticks_numeric_list_places_ticks() {
        let track = parse_value_track(
            &json!({"field": "genome_size", "ticks": [50, 0.5]}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert!(matches!(&track.ticks, TickSpec::Values(values) if values == &vec![50.0, 0.5]));
    }

    #[test]
    fn parse_ticks_rejects_non_numeric_entries_and_non_lists() {
        for ticks in [json!(["fifty"]), json!("all"), json!({"at": 5})] {
            let config = json!({"field": "genome_size", "ticks": ticks});
            assert!(parse_value_track(&config, PALETTE_COLOR).is_err());
        }
    }

    #[test]
    fn parse_value_track_rejects_unknown_gridlines() {
        let config = json!({"field": "genome_size", "gridlines": "wavy"});
        assert!(parse_value_track(&config, PALETTE_COLOR).is_err());
    }

    #[test]
    fn ticked_axis_uses_explicit_ticks_within_domain() {
        let mut track = parse_value_track(
            &json!({"field": "genome_size", "ticks": [75, 25, 200]}),
            PALETTE_COLOR,
        )
        .unwrap();
        track.axis = Some(axis());
        let ticked = track.ticked_axis(&axis());
        assert_eq!(ticked.tick_values, vec![25.0, 75.0]);
        assert_eq!(ticked.tick_labels.len(), 2);
    }

    #[test]
    fn ticked_axis_keeps_the_axis_ticks_by_default() {
        let track = parse_value_track(&json!({"field": "genome_size"}), PALETTE_COLOR).unwrap();
        let mut meta = axis();
        meta.tick_values = vec![0.0, 100.0];
        meta.tick_labels = vec!["0".into(), "100".into()];
        assert_eq!(track.ticked_axis(&meta), meta);
    }

    #[test]
    fn axis_style_follows_ticks_and_gridlines() {
        let hidden =
            parse_value_track(&json!({"field": "genome_size", "ticks": []}), PALETTE_COLOR)
                .unwrap();
        assert_eq!(
            hidden.axis_style(),
            AxisStyle {
                gridlines: GridlineStyle::Off,
                ticks: false,
            }
        );
        let dashed = parse_value_track(
            &json!({"field": "genome_size", "gridlines": "dash"}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(
            dashed.axis_style(),
            AxisStyle {
                gridlines: GridlineStyle::Dash,
                ticks: true,
            }
        );
    }

    #[test]
    fn collapsed_values_defaults_by_display_and_rejects_range_on_ramp() {
        let bar = parse_collapsed_values(&json!({}), ValueDisplay::Bar).unwrap();
        let ramp = parse_collapsed_values(&json!({}), ValueDisplay::Ramp).unwrap();
        assert_eq!(bar, CollapsedValues::Range);
        assert_eq!(ramp, CollapsedValues::Midpoint);
        let ramp_range = json!({"collapsed_values": "range"});
        assert!(parse_collapsed_values(&ramp_range, ValueDisplay::Ramp).is_err());
        let bar_mean = json!({"collapsed_values": "mean"});
        assert!(parse_collapsed_values(&bar_mean, ValueDisplay::Bar).is_err());
    }

    #[test]
    fn category_display_accepts_bar_arc_and_dot_only() {
        assert_eq!(
            parse_category_display(&json!({})).unwrap(),
            CategoryCellDisplay::Bar
        );
        assert_eq!(
            parse_category_display(&json!({"display": "arc"})).unwrap(),
            CategoryCellDisplay::Bar
        );
        assert_eq!(
            parse_category_display(&json!({"display": "dot"})).unwrap(),
            CategoryCellDisplay::Dot
        );
        assert!(parse_category_display(&json!({"display": "ramp"})).is_err());
    }

    /// Tree where `a` is a collapsed tip with mixed children and `c` is a single-category tip.
    fn mixed_tree_nodes() -> Map<String, Value> {
        json!({
            "a": {"catLabels": {"rank": "genus"}, "catMixed": {"rank": true}, "fieldColors": {"rank": "#ff0000"}},
            "c": {"fieldColors": {"rank": "#00ff00"}}
        })
        .as_object()
        .unwrap()
        .clone()
    }

    fn layer_names(spec: &Value) -> Vec<String> {
        spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn category_collapsed_values_defaults_to_range_and_rejects_unknown() {
        let default = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOR).unwrap();
        assert_eq!(default.collapsed_values, CategoryCollapsed::Range);
        let mode = parse_category_track(
            &json!({"field": "rank", "collapsed_values": "mode"}),
            PALETTE_COLOR,
        )
        .unwrap();
        assert_eq!(mode.collapsed_values, CategoryCollapsed::Mode);
        assert!(parse_category_track(
            &json!({"field": "rank", "collapsed_values": "mean"}),
            PALETTE_COLOR
        )
        .is_err());
    }

    #[test]
    fn mixed_collapsed_category_is_an_open_grey_outline_under_range() {
        let nodes = mixed_tree_nodes();
        let tip_points = tips();
        let track = parse_category_track(&json!({"field": "rank"}), PALETTE_COLOR).unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 0);
        let solid = data_rows(&spec, "categoryTrack0");
        let open = data_rows(&spec, "categoryTrack0Open");
        assert_eq!(solid.len(), 1);
        assert_eq!(solid[0]["color"], "#00ff00");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0]["color"], AMBIGUOUS_COLOR);
        assert!(open[0]["path"].as_str().unwrap().ends_with('Z'));
    }

    #[test]
    fn mode_draws_the_dominant_color_and_no_open_layer() {
        let nodes = mixed_tree_nodes();
        let tip_points = tips();
        let track = parse_category_track(
            &json!({"field": "rank", "collapsed_values": "mode"}),
            PALETTE_COLOR,
        )
        .unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 0);
        let rows = data_rows(&spec, "categoryTrack0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["color"], "#ff0000");
        assert!(!layer_names(&spec).contains(&"categoryTrack0Open".to_string()));
    }

    #[test]
    fn mixed_collapsed_category_dot_is_a_grey_ring_under_range() {
        let nodes = mixed_tree_nodes();
        let tip_points = tips();
        let track =
            parse_category_track(&json!({"field": "rank", "display": "dot"}), PALETTE_COLOR)
                .unwrap();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &tip_points,
            options: &TreeRenderOptions::default(),
        };
        let mut spec = empty_spec();
        add_category_track(&mut spec, &inputs, band(), &track, 0);
        let open = data_rows(&spec, "categoryTrack0Open");
        assert_eq!(open.len(), 1);
        assert_eq!(open[0]["color"], AMBIGUOUS_COLOR);
        let marks = spec["marks"].as_array().unwrap();
        let ring = marks
            .iter()
            .find(|mark| mark["from"]["data"] == "categoryTrack0Open")
            .unwrap();
        assert!(ring["encode"]["enter"]["fill"]["value"].is_null());
    }
}
