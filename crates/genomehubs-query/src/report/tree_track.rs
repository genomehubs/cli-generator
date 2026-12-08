//! Tip tracks for tree reports, listed under `tracks`.
//!
//! Each track is an object whose `kind` is `"binary"`, `"stacked"`, `"heatmap"`, `"value"`,
//! `"category"`, or `"phylopic"`. Tracks draw in list order, outward from the tips, and sit before
//! the value band, so they follow `band_order`. A binary track draws one two-color cell per tip:
//! "present" when the tip has a `display_value` for its field, "absent" otherwise. With `display`
//! `"dot"` it draws one two-color dot per tip instead (see `tree_dot`). A stacked track draws
//! one multi-segment bar per tip, or a pie, donut, or dot per tip (see `tree_stacked`). A heatmap
//! track draws one colored cell per tip and field (see `tree_heatmap`). A value track draws the
//! report's y axis per tip (see `tree_bar_track`), and a category track draws each tip's category
//! color as one cell. A phylopic track draws a silhouette on each node of a rank (see
//! `tree_phylopic`).

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Map, Value};

use super::palette::Palette;
use super::plot_spec::AxisMeta;
use super::tree_bar_track::{
    add_category_track, add_value_track, category_track_width, parse_category_id,
    parse_category_track, parse_value_track, value_track_width, CategoryTrack, TickSpec,
    ValueTrack,
};
use super::tree_bars::{shows_gridlines, ValueBand};
use super::tree_category::field_color;
use super::tree_category::{append_to, insert_layer};
use super::tree_dot::{band_centre, dot_mark, dot_row, max_radius_px};
use super::tree_heatmap::{add_heatmap, parse_heatmap_track, HeatmapTrack};
use super::tree_layout::{parse_bar_gap_px, TreeRenderOptions};
use super::tree_phylopic::normalise_hex_color;
use super::tree_phylopic::{add_phylopics, parse_phylopic_track, PhylopicTrack};
use super::tree_ramp::colors_setting;
use super::tree_stacked::{add_stacked, parse_stacked_track, StackedDisplay, StackedTrack};
use super::tree_theme::TreeTheme;

/// Band width in pixels, when none is configured.
pub(super) const DEFAULT_TRACK_WIDTH_PX: f64 = 12.0;
/// Vega data name prefix of binary track cells; the track's index is appended.
const DATA_TRACK: &str = "binaryTrack";
/// Vega scale name prefix of binary track legends; the track's index is appended.
const TRACK_SCALE: &str = "binaryTrackScale";
/// Legend labels for the two states of a binary track.
const PRESENT_LABEL: &str = "present";
const ABSENT_LABEL: &str = "absent";

/// How a binary track draws each tip's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum BinaryDisplay {
    /// A full-width cell per tip across the band.
    #[default]
    Cell,
    /// A dot per tip, centred in the band, at the band's full radius.
    Dot,
}

/// One tip track configured for a tree, of either kind.
#[derive(Debug, Clone, PartialEq)]
pub enum TreeTrack {
    /// One present or absent cell per tip.
    Binary(BinaryTrack),
    /// One segment per field, stacked along each tip's bar.
    Stacked(StackedTrack),
    /// One colored cell per tip and field, on a shared domain.
    Heatmap(HeatmapTrack),
    /// The report's y axis per tip, as bars, arcs, or ramp tiles.
    Value(Box<ValueTrack>),
    /// Each tip's category color as one cell.
    Category(CategoryTrack),
    /// A silhouette on each node of one rank, as a box of fixed size.
    Phylopic(PhylopicTrack),
}

/// A track that marks each tip as present or absent for one field.
#[derive(Debug, Clone, PartialEq)]
pub struct BinaryTrack {
    /// Field whose `display_value` decides the state of each tip.
    pub(super) field: String,
    /// Width of the band in pixels.
    pub(super) width_px: f64,
    /// Fill color of tips with a value for `field`.
    pub(super) present_color: String,
    /// Fill color of tips without a value for `field`.
    pub(super) absent_color: String,
    /// Gap in pixels between this track's bands; `None` inherits the tree-level `bar_gap_px`.
    pub(super) bar_gap_px: Option<f64>,
    /// How each tip's state is drawn.
    pub(super) display: BinaryDisplay,
}

/// Read the `tracks` tree option: a list of track objects, listed from the tips outward.
///
/// Returns no tracks when `tracks` is absent or null. Each entry needs a `kind` of `"binary"`,
/// `"stacked"`, `"heatmap"`, `"value"`, or `"category"`. `palette` supplies default colors; an
/// entry may name its own `palette`, and the color of a value or category track is chosen by its
/// position in the list.
pub(super) fn parse_tree_tracks(
    tree: &Value,
    palette: &Palette,
    theme: &TreeTheme,
) -> Result<Vec<TreeTrack>, String> {
    let Some(entries) = tree.get("tracks").filter(|tracks| !tracks.is_null()) else {
        return Ok(Vec::new());
    };
    let entries = entries
        .as_array()
        .ok_or("tracks must be a list of track objects")?;
    let entries: Vec<&Value> = entries
        .iter()
        .filter(|entry| !is_label_entry(entry))
        .collect();
    let tracks: Vec<TreeTrack> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let track_palette = track_palette(entry, palette)?;
            parse_track(entry, index, entries.len(), &track_palette, theme)
        })
        .collect::<Result<_, _>>()?;
    let phylopic_count = tracks
        .iter()
        .filter(|track| matches!(track, TreeTrack::Phylopic(_)))
        .count();
    if phylopic_count > 1 {
        return Err("only one phylopic track is supported per tree".to_string());
    }
    resolve_tip_color_by(&tracks)?;
    Ok(tracks)
}

/// Where a `"label"` track sits among the tips and how it draws tip names.
///
/// The label band sits outward of the `tracks_before` tip tracks listed before it, and the value
/// band sits just inward of the label (see `tree_bands`).
#[derive(Debug, Clone, PartialEq)]
pub struct LabelSlot {
    /// Tip tracks listed before the label, which sit between the tips and the label.
    pub tracks_before: usize,
    /// Label band width in pixels; `None` fits the band to the longest kept label.
    pub width_px: Option<f64>,
    /// Text alignment within the band for `"rect"` layouts; `None` keeps left.
    pub align: Option<LabelAlign>,
    /// Font size in pixels for tip labels; `None` keeps the layout's size.
    pub font_size_px: Option<f64>,
    /// Id of the category track whose color fills each tip's label; `None` keeps the default text color.
    pub tip_color_by: Option<String>,
}

/// Text alignment of a label track's names within its band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LabelAlign {
    /// Names start at the band's inner edge.
    Left,
    /// Names end at the band's outer edge.
    Right,
}

/// Whether `entry` is a `"label"` track, which [`parse_label_slot`] reads instead of a tip track.
fn is_label_entry(entry: &Value) -> bool {
    entry.get("kind").and_then(Value::as_str) == Some("label")
}

/// Read the optional `"label"` track of `tree`: where it sits among the tracks and how it draws tip names.
///
/// At most one is allowed. Its `tip_color_by` must name the id of a category track.
pub(super) fn parse_label_slot(tree: &Value) -> Result<Option<LabelSlot>, String> {
    let Some(entries) = tree.get("tracks").and_then(Value::as_array) else {
        return Ok(None);
    };
    let mut slot: Option<LabelSlot> = None;
    let mut tip_tracks_seen = 0;
    for entry in entries {
        if !is_label_entry(entry) {
            tip_tracks_seen += 1;
            continue;
        }
        if slot.is_some() {
            return Err("only one label track is supported per tree".to_string());
        }
        slot = Some(parse_label_entry(entry, tip_tracks_seen)?);
    }
    let Some(slot) = slot else {
        return Ok(None);
    };
    check_label_color_by(entries, &slot)?;
    Ok(Some(slot))
}

/// Read one `"label"` entry, which follows `tracks_before` tip tracks.
fn parse_label_entry(entry: &Value, tracks_before: usize) -> Result<LabelSlot, String> {
    let align = match entry.get("align") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) if name == "left" => Some(LabelAlign::Left),
        Some(Value::String(name)) if name == "right" => Some(LabelAlign::Right),
        Some(other) => {
            return Err(format!(
                "label align must be \"left\" or \"right\", got {other}"
            ))
        }
    };
    let tip_color_by = match entry.get("tip_color_by") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) if !id.is_empty() => Some(id.clone()),
        Some(other) => {
            return Err(format!(
                "label tip_color_by must be the id of a category track, got {other}"
            ))
        }
    };
    Ok(LabelSlot {
        tracks_before,
        width_px: optional_positive(entry, "width_px")?,
        align,
        font_size_px: optional_positive(entry, "font_size_px")?,
        tip_color_by,
    })
}

/// A positive number under `key`, or `None` when it is absent or null.
fn optional_positive(entry: &Value, key: &str) -> Result<Option<f64>, String> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|number| number.is_finite() && *number > 0.0)
            .map(Some)
            .ok_or_else(|| format!("label {key} must be a positive number, got {value}")),
    }
}

/// Reject a label `tip_color_by` that names no category track, so a typo fails loudly.
fn check_label_color_by(entries: &[Value], slot: &LabelSlot) -> Result<(), String> {
    let Some(id) = slot.tip_color_by.as_deref() else {
        return Ok(());
    };
    let known = raw_category_ids(entries)?;
    if known.iter().any(|known_id| known_id == id) {
        return Ok(());
    }
    Err(format!(
        "label tip_color_by \"{id}\" must be the id of a category track"
    ))
}

/// The id of each category entry in the raw `entries`, in list order.
fn raw_category_ids(entries: &[Value]) -> Result<Vec<String>, String> {
    entries
        .iter()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("category"))
        .map(|entry| {
            let field = entry_field(entry)
                .filter(|field| !field.is_empty())
                .ok_or("category track needs a non-empty \"field\"")?;
            parse_category_id(entry, field)
        })
        .collect()
}

/// Each leaf's category color for the label track's `tip_color_by` id, keyed by taxon id.
///
/// Every leaf is listed: one without a category color takes `text_color`.
pub(super) fn label_tip_colors(
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
    id: &str,
    text_color: &str,
) -> HashMap<String, String> {
    leaves
        .iter()
        .map(|taxon_id| {
            let color = field_color(tree_nodes, taxon_id, id)
                .and_then(normalise_hex_color)
                .unwrap_or_else(|| text_color.to_string());
            ((*taxon_id).to_string(), color)
        })
        .collect()
}

/// Label colour for each leaf when a label track sets `tip_color_by`; empty otherwise.
pub(super) fn label_colors(
    slot: Option<&LabelSlot>,
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
    text_color: &str,
) -> HashMap<String, String> {
    match slot.and_then(|slot| slot.tip_color_by.as_deref()) {
        Some(id) => label_tip_colors(tree_nodes, leaves, id, text_color),
        None => HashMap::new(),
    }
}

/// The id of each category track, in list order; rejects a repeated id.
fn category_ids(tracks: &[TreeTrack]) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = Vec::new();
    for track in tracks {
        let TreeTrack::Category(category) = track else {
            continue;
        };
        if ids.contains(&category.id) {
            return Err(format!(
                "category track id \"{}\" is used by more than one category track",
                category.id
            ));
        }
        ids.push(category.id.clone());
    }
    Ok(ids)
}

/// A category track's `(id, field, palette)` read from the raw `tree` config, in list order.
///
/// Each category track colors its cells from its own palette, stored under its `id`, so two
/// tracks on one field keep separate colors. The fields and ids here match the parsed tracks.
pub(super) fn category_track_palettes(
    tree: &Value,
    report: &Palette,
) -> Result<Vec<(String, String, Palette)>, String> {
    let Some(entries) = tree.get("tracks").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };
    entries
        .iter()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some("category"))
        .map(|entry| {
            let field = entry_field(entry)
                .filter(|field| !field.is_empty())
                .ok_or("category track needs a non-empty \"field\"")?;
            let id = parse_category_id(entry, field)?;
            Ok((id, field.to_string(), track_palette(entry, report)?))
        })
        .collect()
}

/// Check that each phylopic `tip_color_by` names the id of a category track, so a typo fails loudly.
fn resolve_tip_color_by(tracks: &[TreeTrack]) -> Result<(), String> {
    let ids = category_ids(tracks)?;
    for track in tracks {
        let TreeTrack::Phylopic(phylopic) = track else {
            continue;
        };
        let Some(id) = phylopic.tip_color_by.as_deref() else {
            continue;
        };
        if !ids.iter().any(|known| known == id) {
            return Err(format!(
                "phylopic tip_color_by \"{id}\" must be the id of a category track"
            ));
        }
    }
    Ok(())
}

/// Read one entry of `tracks` at position `index` of `count`, dispatching on its `kind`.
fn parse_track(
    entry: &Value,
    index: usize,
    count: usize,
    palette: &Palette,
    theme: &TreeTheme,
) -> Result<TreeTrack, String> {
    if let Some(kind) = entry
        .get("kind")
        .and_then(Value::as_str)
        .filter(|kind| *kind != "value")
    {
        reject_value_only_keys(entry, kind)?;
    }
    match entry.get("kind").and_then(Value::as_str) {
        Some("binary") => parse_binary_track(entry, palette, theme).map(TreeTrack::Binary),
        Some("stacked") => parse_stacked_track(entry, palette).map(TreeTrack::Stacked),
        Some("heatmap") => parse_heatmap_track(entry, palette).map(TreeTrack::Heatmap),
        Some("value") => parse_value_track(entry, &palette_color(palette, index, count))
            .map(|track| TreeTrack::Value(Box::new(track))),
        Some("category") => parse_category_track(entry, &palette_color(palette, index, count))
            .map(TreeTrack::Category),
        Some("phylopic") => parse_phylopic_track(entry).map(TreeTrack::Phylopic),
        Some(other) => Err(format!(
            "unknown track kind \"{other}\", expected \"binary\", \"stacked\", \"heatmap\", \"value\", \"category\", or \"phylopic\""
        )),
        None => Err(
            "each track needs a \"kind\" of \"binary\", \"stacked\", \"heatmap\", \"value\", \"category\", or \"phylopic\"".to_string(),
        ),
    }
}

/// Keys that only value tracks read; other kinds reject them rather than ignore them.
const VALUE_ONLY_KEYS: [&str; 2] = ["error_bar_width", "hide_error_bars"];

/// Reject a value-only error bar key on a track of `kind`, which does not draw error bars.
fn reject_value_only_keys(entry: &Value, kind: &str) -> Result<(), String> {
    match VALUE_ONLY_KEYS
        .iter()
        .find(|key| entry.get(**key).is_some())
    {
        Some(key) => Err(format!(
            "\"{key}\" applies only to value tracks, not {kind} tracks"
        )),
        None => Ok(()),
    }
}

/// The palette for one track: its own `palette` key when present, otherwise the report palette.
fn track_palette(entry: &Value, report: &Palette) -> Result<Palette, String> {
    match entry.get("palette") {
        None => Ok(report.clone()),
        Some(setting) => Palette::parse(Some(setting)),
    }
}

/// Palette color for the track at `index` of `count`, spread evenly across the palette.
fn palette_color(palette: &Palette, index: usize, count: usize) -> String {
    palette.colors(count)[index].clone()
}

/// Attribute names read by a `tracks` list, in list order with repeats.
///
/// Takes the raw `tracks` value so callers can fetch the fields before any palette is
/// known. Entries that name no field are skipped; `parse_tree_tracks` reports them.
pub fn track_field_names(tracks: &Value) -> Vec<String> {
    let Some(entries) = tracks.as_array() else {
        return Vec::new();
    };
    entries.iter().flat_map(entry_field_names).collect()
}

/// Field names of the tracks of `kind` in a `tracks` list, in list order with repeats.
pub fn track_field_names_of_kind(tracks: &Value, kind: &str) -> Vec<String> {
    let Some(entries) = tracks.as_array() else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|entry| entry.get("kind").and_then(Value::as_str) == Some(kind))
        .flat_map(entry_field_names)
        .collect()
}

/// Field names of one track entry: the field of a binary, value, or category track, or each stacked or heatmap field.
fn entry_field_names(entry: &Value) -> Vec<String> {
    match entry.get("kind").and_then(Value::as_str) {
        Some("binary" | "value" | "category") => {
            entry_field(entry).map(str::to_string).into_iter().collect()
        }
        Some("stacked" | "heatmap") => entry
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|field| entry_field(field).map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// The field named by a track entry: a bare string, or an object's `field` (alias `name`).
pub(super) fn entry_field(entry: &Value) -> Option<&str> {
    entry.as_str().or_else(|| {
        ["field", "name"]
            .iter()
            .find_map(|key| entry.get(key).and_then(Value::as_str))
    })
}

/// Read a binary track: a required `field`, optional `colors` as `[present, absent]`, and `width_px`.
///
/// Without `colors`, a track that names its own `palette` uses that palette's first two colors;
/// otherwise the theme's present and absent colors apply.
pub(super) fn parse_binary_track(
    config: &Value,
    palette: &Palette,
    theme: &TreeTheme,
) -> Result<BinaryTrack, String> {
    let field = entry_field(config)
        .filter(|field| !field.is_empty())
        .ok_or("binary track needs a non-empty \"field\"")?;
    let (present_color, absent_color) = parse_colors(config, palette, theme)?;
    Ok(BinaryTrack {
        field: field.to_string(),
        width_px: parse_width_px(config, "binary track")?,
        present_color,
        absent_color,
        bar_gap_px: parse_bar_gap_px(config)?,
        display: parse_binary_display(config)?,
    })
}

/// Read a binary track's `display`: `"cell"` (the default) or `"dot"`.
fn parse_binary_display(config: &Value) -> Result<BinaryDisplay, String> {
    match config.get("display") {
        None | Some(Value::Null) => Ok(BinaryDisplay::Cell),
        Some(Value::String(name)) if name == "cell" => Ok(BinaryDisplay::Cell),
        Some(Value::String(name)) if name == "dot" => Ok(BinaryDisplay::Dot),
        Some(other) => Err(format!(
            "binary track display must be \"cell\" or \"dot\", got {other}"
        )),
    }
}

/// Read `colors` as a list of exactly two color strings.
///
/// Without `colors`, a track with its own `palette` takes that palette's first two colors, and
/// other tracks take the theme's present and absent colors. The legacy `colours` key is still
/// accepted.
fn parse_colors(
    config: &Value,
    palette: &Palette,
    theme: &TreeTheme,
) -> Result<(String, String), String> {
    let Some(colors) = colors_setting(config).filter(|colors| !colors.is_null()) else {
        return Ok(default_binary_colors(config, palette, theme));
    };
    let pair = colors.as_array().and_then(|list| match list.as_slice() {
        [present, absent] => Some((present.as_str()?, absent.as_str()?)),
        _ => None,
    });
    pair.map(|(present, absent)| (present.to_string(), absent.to_string()))
        .ok_or_else(|| "binary track colors must be a list of two color strings".to_string())
}

/// The present and absent colors of a binary track that gives no `colors`.
fn default_binary_colors(config: &Value, palette: &Palette, theme: &TreeTheme) -> (String, String) {
    let names_palette = config
        .get("palette")
        .is_some_and(|setting| !setting.is_null());
    if !names_palette {
        return (theme.present.clone(), theme.absent.clone());
    }
    let pair = palette.colors(2);
    (pair[0].clone(), pair[1].clone())
}

/// Read a track's `width_px`, which defaults to `DEFAULT_TRACK_WIDTH_PX` and must be positive.
///
/// `option` names the track kind in the error message.
pub(super) fn parse_width_px(config: &Value, option: &str) -> Result<f64, String> {
    let width_px = config
        .get("width_px")
        .and_then(Value::as_f64)
        .unwrap_or(DEFAULT_TRACK_WIDTH_PX);
    if width_px.is_finite() && width_px > 0.0 {
        return Ok(width_px);
    }
    Err(format!(
        "{option} width_px must be a positive number, got {width_px}"
    ))
}

/// Widths in pixels of the tracks, in list order.
///
/// A value track without `width_px` takes its default share of `extent_px`, the layout's
/// extent across the tips.
pub(super) fn track_widths(tracks: &[TreeTrack], extent_px: f64) -> Vec<f64> {
    tracks
        .iter()
        .map(|track| match track {
            TreeTrack::Binary(binary) => binary.width_px,
            TreeTrack::Stacked(stacked) => stacked.width_px,
            TreeTrack::Heatmap(heatmap) => heatmap.width_px,
            TreeTrack::Value(value) => value_track_width(value, extent_px),
            TreeTrack::Category(category) => category_track_width(category),
            TreeTrack::Phylopic(phylopic) => phylopic.size_px,
        })
        .collect()
}

/// The `phylopic` track of `tracks`, if one is configured.
pub(super) fn phylopic_track(tracks: &[TreeTrack]) -> Option<(usize, &PhylopicTrack)> {
    tracks
        .iter()
        .enumerate()
        .find_map(|(index, track)| match track {
            TreeTrack::Phylopic(phylopic) => Some((index, phylopic)),
            _ => None,
        })
}

/// Whether a `phylopic` track that rotates draws turned images on `style`: `circ`, `radial`, or `ring`.
pub(super) fn style_turns_images(style: &str) -> bool {
    matches!(style, "circ" | "radial" | "ring")
}

/// Whether `tracks` includes a value track, which draws the y axis in place of the legacy value band.
pub(super) fn has_value_track(tracks: &[TreeTrack]) -> bool {
    tracks
        .iter()
        .any(|track| matches!(track, TreeTrack::Value(_)))
}

/// Whether any axis with gridlines is drawn on a straight band, so the tree needs room for its labels.
///
/// `legacy_axis_drawn` says whether the legacy value band draws its axis. A stacked track always
/// draws one when it has straight bands, and a value track draws one when it has an axis and gridlines.
pub(super) fn draws_axis(
    tracks: &[TreeTrack],
    options: &TreeRenderOptions,
    legacy_axis_drawn: bool,
) -> bool {
    let legacy_drawn = legacy_axis_drawn && shows_gridlines(options.value_display);
    legacy_drawn || tracks.iter().any(track_draws_axis)
}

/// Whether `track` draws an axis with gridlines on a straight band.
fn track_draws_axis(track: &TreeTrack) -> bool {
    match track {
        TreeTrack::Stacked(stacked) => stacked.display == StackedDisplay::Bar,
        TreeTrack::Value(value) => {
            value.axis.is_some()
                && shows_gridlines(value.display)
                && value.ticks != TickSpec::Hidden
        }
        _ => false,
    }
}

/// The y axis for the legacy value band, drawn only when no value track is configured.
pub(super) fn legacy_value_axis<'a>(
    value_axis: Option<&'a AxisMeta>,
    tracks: &[TreeTrack],
) -> Option<&'a AxisMeta> {
    value_axis.filter(|_| !has_value_track(tracks))
}

/// Shared inputs for adding the tip tracks of one layout.
pub(super) struct TrackInputs<'a> {
    /// Tree nodes keyed by taxon id, for category colors and field values.
    pub(super) tree_nodes: &'a Map<String, Value>,
    /// Each leaf's `taxon_id` with its tip position.
    pub(super) tips: &'a [(&'a str, (f64, f64))],
    /// Render options for value tracks.
    pub(super) options: &'a TreeRenderOptions,
}

/// Give each value track the axis of its own field from `axes`.
///
/// A value track whose field has no entry in `axes` keeps no axis and draws nothing.
pub(super) fn attach_value_axes(tracks: &mut [TreeTrack], axes: &BTreeMap<String, AxisMeta>) {
    for track in tracks {
        if let TreeTrack::Value(value) = track {
            value.axis = axes.get(&value.field).cloned();
        }
    }
}

/// The field of each category track, in list order.
pub(super) fn category_track_fields(tracks: &[TreeTrack]) -> Vec<&str> {
    tracks
        .iter()
        .filter_map(|track| match track {
            TreeTrack::Category(category) => Some(category.field.as_str()),
            _ => None,
        })
        .collect()
}

/// Add every track's cells and legend to `spec`, each in its own band.
///
/// `spans` gives each track's `(offset, px)` from the tips in list order. `band_at` builds the
/// bar geometry for one span, given the bar gap that applies to that track.
pub(super) fn add_tracks(
    spec: &mut Value,
    inputs: &TrackInputs,
    tracks: &[TreeTrack],
    spans: &[(f64, f64)],
    band_at: impl Fn(f64, f64, Option<f64>) -> ValueBand,
) {
    for (index, (track, &(offset, px))) in tracks.iter().zip(spans).enumerate() {
        let band = band_at(offset, px, track_bar_gap(track, inputs.options));
        match track {
            TreeTrack::Binary(binary) => {
                add_binary(
                    spec,
                    inputs.tree_nodes,
                    inputs.tips,
                    band,
                    binary,
                    index,
                    inputs.options.dot_overlap(),
                );
            }
            TreeTrack::Stacked(stacked) => {
                add_stacked(
                    spec,
                    inputs.tree_nodes,
                    inputs.tips,
                    band,
                    stacked,
                    inputs.options,
                    index,
                );
            }
            TreeTrack::Heatmap(heatmap) => {
                add_heatmap(spec, inputs.tree_nodes, inputs.tips, band, heatmap, index);
            }
            TreeTrack::Value(value) => add_value_track(spec, inputs, band, value, index),
            TreeTrack::Category(category) => {
                add_category_track(spec, inputs, band, category, index);
            }
            TreeTrack::Phylopic(phylopic) => {
                add_phylopics(spec, inputs, band, phylopic, index);
            }
        }
    }
}

/// Bar gap in pixels for `track`: its own `bar_gap_px` when set, otherwise the tree-level gap.
fn track_bar_gap(track: &TreeTrack, options: &TreeRenderOptions) -> Option<f64> {
    let own = match track {
        TreeTrack::Binary(binary) => binary.bar_gap_px,
        TreeTrack::Stacked(stacked) => stacked.bar_gap_px,
        TreeTrack::Heatmap(heatmap) => heatmap.bar_gap_px,
        TreeTrack::Value(value) => value.bar_gap_px,
        TreeTrack::Category(category) => category.bar_gap_px,
        TreeTrack::Phylopic(_) => None,
    };
    own.or(options.bar_gap_px)
}

/// Add the binary track marks for `tips` and their two-entry legend to `spec`.
///
/// Each tip gets one cell across the full band, or one dot, colored by its state. `index` keeps
/// the Vega names unique when a tree has several tracks.
fn add_binary(
    spec: &mut Value,
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    band: ValueBand,
    track: &BinaryTrack,
    index: usize,
    overlap: f64,
) {
    let data_name = format!("{DATA_TRACK}{index}");
    let rows: Vec<Value> = tips
        .iter()
        .map(|(taxon_id, tip)| binary_row(tree_nodes, taxon_id, *tip, band, track, overlap))
        .collect();
    insert_layer(
        spec,
        &data_name,
        rows,
        binary_mark(&data_name, band, track.display),
        usize::MAX,
    );
    add_track_legend(spec, track, index);
}

/// Data row for one tip: a full-width cell, or a dot at the band's full radius, in its state color.
fn binary_row(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    tip: (f64, f64),
    band: ValueBand,
    track: &BinaryTrack,
    overlap: f64,
) -> Value {
    let color = track_color(tree_nodes, taxon_id, track);
    match track.display {
        BinaryDisplay::Cell => json!({
            "path": band.region_path(tip, 0.0, band.band_px),
            "color": color,
            "width": band.thickness_px,
        }),
        BinaryDisplay::Dot => dot_row(band_centre(band, tip), max_radius_px(band, overlap), color),
    }
}

/// Mark that draws the rows of `data_name` for `display`: paths for cells and circles for dots.
fn binary_mark(data_name: &str, band: ValueBand, display: BinaryDisplay) -> Value {
    match display {
        BinaryDisplay::Cell => band.region_mark(data_name),
        BinaryDisplay::Dot => dot_mark(data_name),
    }
}

/// Fill color of `taxon_id`: the present color when it has a value for the track field.
fn track_color<'a>(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    track: &'a BinaryTrack,
) -> &'a str {
    if has_value(tree_nodes, taxon_id, &track.field) {
        &track.present_color
    } else {
        &track.absent_color
    }
}

/// Whether `taxon_id` has a non-null `display_value` for `field`, whatever its type.
fn has_value(tree_nodes: &Map<String, Value>, taxon_id: &str, field: &str) -> bool {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get("fields"))
        .and_then(|fields| fields.get(field))
        .and_then(|leaf| leaf.get("display_value"))
        .is_some_and(|value| !value.is_null())
}

/// Add an ordinal color scale and a bottom legend with the track's two states.
fn add_track_legend(spec: &mut Value, track: &BinaryTrack, index: usize) {
    let scale_name = format!("{TRACK_SCALE}{index}");
    append_to(
        spec,
        "scales",
        json!({
            "name": &scale_name,
            "type": "ordinal",
            "domain": [PRESENT_LABEL, ABSENT_LABEL],
            "range": [track.present_color, track.absent_color],
        }),
    );
    append_to(
        spec,
        "legends",
        json!({"fill": &scale_name, "title": track.field, "orient": "bottom"}),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::display::TickLabelPlacement;
    use crate::report::tree_bar_track::CategoryCellDisplay;
    use crate::report::tree_bar_track::CategoryCollapsed;
    use crate::report::tree_bar_track::TrackColor;
    use crate::report::tree_bars::{value_band_px, BandShape};
    use crate::report::tree_layout::{TipAlignment, TreeRenderOptions, ValueDisplay};
    use crate::report::{tree_polar, tree_rect, tree_ring};

    fn track() -> BinaryTrack {
        BinaryTrack {
            field: "assembly_span".to_string(),
            width_px: 12.0,
            present_color: "#111111".to_string(),
            absent_color: "#eeeeee".to_string(),
            bar_gap_px: None,
            display: BinaryDisplay::Cell,
        }
    }

    fn palette() -> Palette {
        Palette::parse(Some(&json!(["#aaaaaa"]))).unwrap()
    }

    fn parse(tree: Value) -> Result<Vec<TreeTrack>, String> {
        parse_tree_tracks(&tree, &palette(), &TreeTheme::light())
    }

    /// A parsed value track with `ticks` set and an axis attached, as the tree value axis would.
    fn value_track_with_axis(ticks: Value) -> TreeTrack {
        let mut tracks = parse(json!({"tracks": [
            {"kind": "value", "field": "genome_size", "ticks": ticks}
        ]}))
        .unwrap();
        let mut track = tracks.remove(0);
        if let TreeTrack::Value(value) = &mut track {
            value.axis = Some(AxisMeta {
                field: "genome_size".to_string(),
                label: None,
                scale: "linear".to_string(),
                domain: [0.0, 100.0],
                tick_values: vec![],
                tick_labels: vec![],
                value_type: "float".to_string(),
                tick_label_placement: TickLabelPlacement::OnTick,
                tick_label_stride: 1,
                tick_label_max_length: None,
            });
        }
        track
    }

    #[test]
    fn track_draws_axis_is_false_when_ticks_are_hidden() {
        assert!(!track_draws_axis(&value_track_with_axis(json!([]))));
        assert!(track_draws_axis(&value_track_with_axis(json!(null))));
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

    fn empty_spec() -> Value {
        json!({"data": [], "marks": [], "scales": [], "legends": []})
    }

    #[test]
    fn style_turns_images_for_radial_styles_only() {
        assert!(style_turns_images("circ"));
        assert!(style_turns_images("radial"));
        assert!(style_turns_images("ring"));
        assert!(!style_turns_images("rect"));
    }

    #[test]
    fn parse_tree_tracks_is_empty_when_absent_or_null() {
        assert_eq!(parse(json!({})), Ok(Vec::new()));
        assert_eq!(parse(json!({"tracks": null})), Ok(Vec::new()));
    }

    #[test]
    fn parse_tree_tracks_rejects_a_value_that_is_not_a_list() {
        assert!(parse(json!({"tracks": {"kind": "binary"}})).is_err());
    }

    #[test]
    fn parse_tree_tracks_keeps_list_order() {
        let parsed = parse(json!({"tracks": [
            {"kind": "binary", "field": "assembly_span"},
            {"kind": "stacked", "fields": ["contig_n50"], "width_px": 20}
        ]}))
        .unwrap();
        assert!(matches!(parsed[0], TreeTrack::Binary(_)));
        assert!(matches!(parsed[1], TreeTrack::Stacked(_)));
        assert_eq!(track_widths(&parsed, 500.0), vec![12.0, 20.0]);
    }

    #[test]
    fn parse_tree_tracks_rejects_missing_or_unknown_kind() {
        assert!(parse(json!({"tracks": [{"field": "a"}]})).is_err());
        assert!(parse(json!({"tracks": [{"kind": "ribbon", "field": "a"}]})).is_err());
    }

    #[test]
    fn parse_tree_tracks_reads_heatmap_entries_with_their_width() {
        let tracks =
            parse(json!({"tracks": [{"kind": "heatmap", "fields": ["x", "y"], "width_px": 30}]}))
                .unwrap();
        assert!(matches!(tracks[0], TreeTrack::Heatmap(_)));
        assert_eq!(track_widths(&tracks, 500.0), vec![30.0]);
    }

    #[test]
    fn parse_binary_track_requires_a_non_empty_field() {
        let palette = Palette::category10();
        assert!(
            parse_binary_track(&json!({"width_px": 8}), &palette, &TreeTheme::light()).is_err()
        );
        assert!(parse_binary_track(&json!({"field": ""}), &palette, &TreeTheme::light()).is_err());
    }

    #[test]
    fn parse_binary_track_rejects_non_positive_width() {
        let palette = Palette::category10();
        assert!(parse_binary_track(
            &json!({"field": "genome_size", "width_px": 0}),
            &palette,
            &TreeTheme::light()
        )
        .is_err());
        assert!(parse_binary_track(
            &json!({"field": "genome_size", "width_px": -3}),
            &palette,
            &TreeTheme::light()
        )
        .is_err());
    }

    #[test]
    fn parse_binary_track_applies_defaults_when_only_field_is_given() {
        let parsed = parse_binary_track(
            &json!({"field": "genome_size"}),
            &Palette::category10(),
            &TreeTheme::light(),
        )
        .unwrap();
        let theme = TreeTheme::light();
        assert_eq!(parsed.field, "genome_size");
        assert_eq!(parsed.width_px, DEFAULT_TRACK_WIDTH_PX);
        assert_eq!(parsed.present_color, theme.present);
        assert_eq!(parsed.absent_color, theme.absent);
    }

    #[test]
    fn parse_binary_track_reads_colors_and_width() {
        let parsed = parse_binary_track(
            &json!({"field": "genome_size", "width_px": 9.5, "colors": ["#000000", "#ffffff"]}),
            &Palette::category10(),
            &TreeTheme::light(),
        )
        .unwrap();
        assert_eq!(parsed.width_px, 9.5);
        assert_eq!(parsed.present_color, "#000000");
        assert_eq!(parsed.absent_color, "#ffffff");
    }

    #[test]
    fn parse_binary_track_defaults_follow_the_theme() {
        let dark = TreeTheme::dark();
        let parsed = parse_binary_track(
            &json!({"field": "genome_size"}),
            &Palette::category10(),
            &dark,
        )
        .unwrap();
        assert_eq!(parsed.present_color, dark.present);
        assert_eq!(parsed.absent_color, dark.absent);
    }

    #[test]
    fn parse_binary_track_with_its_own_palette_uses_the_first_two_colors() {
        let report = Palette::parse(Some(&json!("viridis"))).unwrap();
        let parsed = parse_binary_track(
            &json!({"field": "genome_size", "palette": "set1"}),
            &Palette::parse(Some(&json!("set1"))).unwrap(),
            &TreeTheme::light(),
        )
        .unwrap();
        assert_eq!(parsed.present_color, "#e41a1c");
        assert_eq!(parsed.absent_color, "#377eb8");
        let explicit = parse_binary_track(
            &json!({"field": "genome_size", "palette": "set1", "colors": ["#000000", "#ffffff"]}),
            &report,
            &TreeTheme::light(),
        )
        .unwrap();
        assert_eq!(explicit.present_color, "#000000");
        assert_eq!(explicit.absent_color, "#ffffff");
    }

    #[test]
    fn parse_binary_track_rejects_colors_that_are_not_two_strings() {
        let palette = Palette::category10();
        assert!(parse_binary_track(
            &json!({"field": "a", "colors": ["#000000"]}),
            &palette,
            &TreeTheme::light()
        )
        .is_err());
        assert!(parse_binary_track(
            &json!({"field": "a", "colors": [1, 2]}),
            &palette,
            &TreeTheme::light()
        )
        .is_err());
    }

    #[test]
    fn parse_width_px_names_the_option_in_its_error() {
        let zero = json!({"width_px": 0});
        let error = parse_width_px(&zero, "stacked track").unwrap_err();
        assert!(error.starts_with("stacked track width_px"));
    }

    #[test]
    fn has_value_accepts_any_non_null_display_value() {
        let tree_nodes = json!({
            "a": {"fields": {"assembly_span": {"display_value": 1200.0}}},
            "b": {"fields": {"assembly_level": {"display_value": "Chromosome"}}},
            "c": {"fields": {"assembly_span": {"count": 0}}},
            "d": {"fields": {"assembly_span": {"display_value": null}}},
            "e": {"fields": {"other": {"display_value": 5.0}}}
        });
        let map = tree_nodes.as_object().unwrap();
        assert!(has_value(map, "a", "assembly_span"));
        assert!(has_value(map, "b", "assembly_level"));
        assert!(!has_value(map, "c", "assembly_span"));
        assert!(!has_value(map, "d", "assembly_span"));
        assert!(!has_value(map, "e", "assembly_span"));
        assert!(!has_value(map, "missing", "assembly_span"));
    }

    #[test]
    fn track_color_colors_each_tip_by_state() {
        let tree_nodes = json!({
            "a": {"fields": {"assembly_span": {"display_value": 1200.0}}},
            "b": {"fields": {"assembly_span": {"count": 0}}}
        });
        let map = tree_nodes.as_object().unwrap();
        let track = track();
        assert_eq!(track_color(map, "a", &track), "#111111");
        assert_eq!(track_color(map, "b", &track), "#eeeeee");
        assert_eq!(track_color(map, "missing", &track), "#eeeeee");
    }

    #[test]
    fn parse_binary_display_defaults_to_cell_and_accepts_dot() {
        let cell = parse(json!({"tracks": [{"kind": "binary", "field": "a"}]})).unwrap();
        let dot =
            parse(json!({"tracks": [{"kind": "binary", "field": "a", "display": "dot"}]})).unwrap();

        assert!(
            matches!(&cell[0], TreeTrack::Binary(track) if track.display == BinaryDisplay::Cell)
        );
        assert!(matches!(&dot[0], TreeTrack::Binary(track) if track.display == BinaryDisplay::Dot));
    }

    #[test]
    fn parse_binary_display_rejects_unknown_or_non_string_values() {
        assert!(
            parse(json!({"tracks": [{"kind": "binary", "field": "a", "display": "bar"}]})).is_err()
        );
        assert!(
            parse(json!({"tracks": [{"kind": "binary", "field": "a", "display": 1}]})).is_err()
        );
    }

    #[test]
    fn binary_dots_sit_at_full_radius_in_their_state_color() {
        let tree_nodes = json!({
            "a": {"fields": {"assembly_span": {"display_value": 1.0}}},
            "b": {"fields": {}}
        });
        let map = tree_nodes.as_object().unwrap();
        let dot = BinaryTrack {
            display: BinaryDisplay::Dot,
            ..track()
        };

        let present = binary_row(map, "a", (100.0, 10.0), band(), &dot, 0.0);
        let absent = binary_row(map, "b", (100.0, 30.0), band(), &dot, 0.0);

        assert_eq!(present["x"], 106.0);
        assert_eq!(present["y"], 10.0);
        assert_eq!(present["size"], 36.0);
        assert_eq!(present["color"], "#111111");
        assert_eq!(absent["color"], "#eeeeee");
    }

    #[test]
    fn binary_dot_track_adds_a_symbol_mark_and_the_legend() {
        let tree_nodes = json!({"a": {"fields": {"assembly_span": {"display_value": 1.0}}}});
        let map = tree_nodes.as_object().unwrap();
        let mut spec = empty_spec();
        let tips = [("a", (100.0, 10.0))];
        let inputs = TrackInputs {
            tree_nodes: map,
            tips: &tips,
            options: &TreeRenderOptions::default(),
        };
        let dot = BinaryTrack {
            display: BinaryDisplay::Dot,
            ..track()
        };

        add_tracks(
            &mut spec,
            &inputs,
            &[TreeTrack::Binary(dot)],
            &[(0.0, 12.0)],
            |_, _, _| band(),
        );

        assert_eq!(spec["marks"][0]["type"], "symbol");
        assert_eq!(spec["data"][0]["values"][0]["size"], 144.0);
        assert_eq!(spec["legends"][0]["fill"], "binaryTrackScale0");
    }

    #[test]
    fn add_tracks_colors_each_tip_and_names_the_track_by_index() {
        let tree_nodes = json!({
            "a": {"fields": {"assembly_span": {"display_value": 1.0}}},
            "b": {"fields": {}}
        });
        let map = tree_nodes.as_object().unwrap();
        let mut spec = empty_spec();
        let tips = [("a", (100.0, 10.0)), ("b", (100.0, 30.0))];
        let inputs = TrackInputs {
            tree_nodes: map,
            tips: &tips,
            options: &TreeRenderOptions::default(),
        };

        add_tracks(
            &mut spec,
            &inputs,
            &[TreeTrack::Binary(track())],
            &[(0.0, 12.0)],
            |_, _, _| band(),
        );

        let rows = spec["data"][0]["values"].as_array().unwrap();
        assert_eq!(spec["data"][0]["name"], "binaryTrack0");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["color"], "#111111");
        assert_eq!(rows[1]["color"], "#eeeeee");
        assert_eq!(rows[0]["width"], 6.0);
        assert_eq!(rows[0]["path"], "M100.00,10.00L112.00,10.00");
        assert_eq!(spec["marks"][0]["from"]["data"], "binaryTrack0");
        assert_eq!(spec["scales"][0]["name"], "binaryTrackScale0");
        assert_eq!(spec["legends"][0]["fill"], "binaryTrackScale0");
    }

    #[test]
    fn add_tracks_gives_each_track_its_own_names_and_legend() {
        let mut spec = empty_spec();
        let tracks = [
            TreeTrack::Binary(track()),
            TreeTrack::Binary(BinaryTrack {
                field: "assembly_level".to_string(),
                ..track()
            }),
        ];
        let nodes = Map::new();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &[],
            options: &TreeRenderOptions::default(),
        };
        add_tracks(
            &mut spec,
            &inputs,
            &tracks,
            &[(0.0, 12.0), (12.0, 12.0)],
            |_, _, _| band(),
        );

        assert_eq!(spec["data"][0]["name"], "binaryTrack0");
        assert_eq!(spec["data"][1]["name"], "binaryTrack1");
        assert_eq!(spec["scales"][0]["name"], "binaryTrackScale0");
        assert_eq!(spec["scales"][1]["name"], "binaryTrackScale1");
        assert_eq!(spec["scales"][0]["domain"], json!(["present", "absent"]));
        assert_eq!(spec["scales"][0]["range"], json!(["#111111", "#eeeeee"]));
        assert_eq!(spec["legends"][1]["title"], "assembly_level");
    }

    #[test]
    fn add_tracks_without_tracks_leaves_spec_unchanged() {
        let mut spec = empty_spec();
        let before = spec.clone();
        let nodes = Map::new();
        let inputs = TrackInputs {
            tree_nodes: &nodes,
            tips: &[],
            options: &TreeRenderOptions::default(),
        };
        add_tracks(&mut spec, &inputs, &[], &[], |_, _, _| band());
        assert_eq!(spec, before);
    }

    fn linear_axis() -> AxisMeta {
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

    #[test]
    fn parse_tree_tracks_reads_value_and_category_entries() {
        let parsed = parse(json!({"tracks": [
            {"kind": "value", "field": "genome_size", "display": "arc"},
            {"kind": "category", "field": "rank", "color": "palette"}
        ]}))
        .unwrap();
        assert!(matches!(parsed[0], TreeTrack::Value(_)));
        assert_eq!(
            parsed[1],
            TreeTrack::Category(CategoryTrack {
                field: "rank".to_string(),
                id: "rank".to_string(),
                width_px: None,
                color: TrackColor::Palette("#aaaaaa".to_string()),
                bar_gap_px: None,
                display: CategoryCellDisplay::Bar,
                collapsed_values: CategoryCollapsed::Range,
            })
        );
    }

    #[test]
    fn track_bar_gap_prefers_track_then_tree_level() {
        let options = TreeRenderOptions {
            bar_gap_px: Some(4.0),
            ..TreeRenderOptions::default()
        };
        let inherited = parse_value_track(&json!({"field": "genome_size"}), "#aaaaaa").unwrap();
        let overridden =
            parse_value_track(&json!({"field": "genome_size", "bar_gap_px": 0}), "#aaaaaa")
                .unwrap();
        assert_eq!(
            track_bar_gap(&TreeTrack::Value(Box::new(inherited)), &options),
            Some(4.0)
        );
        assert_eq!(
            track_bar_gap(&TreeTrack::Value(Box::new(overridden)), &options),
            Some(0.0)
        );
    }

    #[test]
    fn track_bar_gap_reads_each_kinds_own_gap() {
        let options = TreeRenderOptions {
            bar_gap_px: Some(4.0),
            ..TreeRenderOptions::default()
        };
        let heatmap = parse(json!({"tracks": [
            {"kind": "heatmap", "fields": ["x"], "bar_gap_px": 0}
        ]}))
        .unwrap();
        let binary = parse(json!({"tracks": [
            {"kind": "binary", "field": "a", "bar_gap_px": 2}
        ]}))
        .unwrap();
        let category = parse(json!({"tracks": [{"kind": "category", "field": "rank"}]})).unwrap();
        assert_eq!(track_bar_gap(&heatmap[0], &options), Some(0.0));
        assert_eq!(track_bar_gap(&binary[0], &options), Some(2.0));
        assert_eq!(track_bar_gap(&category[0], &options), Some(4.0));
    }

    #[test]
    fn parse_tree_tracks_keeps_tip_color_by_as_the_category_id() {
        let parsed = parse(json!({"tracks": [
            {"kind": "category", "id": "order_band", "field": "order"},
            {"kind": "phylopic", "rank": "genus", "tip_color_by": "order_band"}
        ]}))
        .unwrap();
        let TreeTrack::Phylopic(phylopic) = &parsed[1] else {
            panic!("expected a phylopic track");
        };
        assert_eq!(phylopic.tip_color_by.as_deref(), Some("order_band"));
    }

    #[test]
    fn category_track_palettes_use_each_tracks_own_palette_under_its_id() {
        let tree = json!({"tracks": [
            {"kind": "category", "id": "order_band", "field": "order", "palette": "viridis"},
            {"kind": "category", "field": "order"},
            {"kind": "binary", "field": "assembly"}
        ]});
        let report = Palette::parse(None).unwrap();
        let viridis = Palette::parse(Some(&json!("viridis"))).unwrap();

        let palettes = category_track_palettes(&tree, &report).unwrap();

        assert_eq!(
            palettes,
            vec![
                ("order_band".to_string(), "order".to_string(), viridis),
                ("order".to_string(), "order".to_string(), report),
            ]
        );
    }

    #[test]
    fn parse_tree_tracks_defaults_category_id_to_its_field() {
        let parsed = parse(json!({"tracks": [
            {"kind": "category", "field": "order"},
            {"kind": "phylopic", "rank": "genus", "tip_color_by": "order"}
        ]}));
        assert!(parsed.is_ok());
    }

    #[test]
    fn parse_tree_tracks_rejects_a_tip_color_by_that_names_no_category_id() {
        let without_category = json!({"tracks": [
            {"kind": "value", "field": "genome_size"},
            {"kind": "phylopic", "rank": "genus", "tip_color_by": "order"}
        ]});
        assert!(parse(without_category).is_err());
        let field_not_id = json!({"tracks": [
            {"kind": "category", "id": "order_band", "field": "order"},
            {"kind": "phylopic", "rank": "genus", "tip_color_by": "order"}
        ]});
        assert!(parse(field_not_id).is_err());
    }

    #[test]
    fn parse_label_slot_reads_its_position_and_options() {
        let tree = json!({"tracks": [
            {"kind": "category", "id": "order_band", "field": "order"},
            {"kind": "label", "width_px": 80, "font_size_px": 9, "align": "right", "tip_color_by": "order_band"},
            {"kind": "value", "field": "genome_size"}
        ]});
        let slot = parse_label_slot(&tree).unwrap().unwrap();
        assert_eq!(slot.tracks_before, 1);
        assert_eq!(slot.width_px, Some(80.0));
        assert_eq!(slot.font_size_px, Some(9.0));
        assert_eq!(slot.align, Some(LabelAlign::Right));
        assert_eq!(slot.tip_color_by.as_deref(), Some("order_band"));
    }

    #[test]
    fn parse_label_slot_rejects_a_second_label_and_unknown_colour_or_align() {
        let two_labels = json!({"tracks": [{"kind": "label"}, {"kind": "label"}]});
        assert!(parse_label_slot(&two_labels).is_err());
        let unknown_colour = json!({"tracks": [{"kind": "label", "tip_color_by": "order"}]});
        assert!(parse_label_slot(&unknown_colour).is_err());
        let bad_align = json!({"tracks": [{"kind": "label", "align": "centre"}]});
        assert!(parse_label_slot(&bad_align).is_err());
    }

    #[test]
    fn parse_tree_tracks_rejects_a_repeated_category_id() {
        let error = parse(json!({"tracks": [
            {"kind": "category", "id": "band", "field": "order"},
            {"kind": "category", "id": "band", "field": "superfamily"}
        ]}))
        .unwrap_err();
        assert!(error.contains("more than one category track"));
    }

    #[test]
    fn parse_tree_tracks_rejects_an_empty_category_id() {
        let result = parse(json!({"tracks": [
            {"kind": "category", "id": "", "field": "order"}
        ]}));
        assert!(result.is_err());
    }

    #[test]
    fn parse_tree_tracks_rejects_error_bar_keys_on_non_value_tracks() {
        let error = parse(json!({"tracks": [
            {"kind": "heatmap", "fields": ["x"], "error_bar_width": 2}
        ]}))
        .unwrap_err();
        assert!(error.contains("error_bar_width"), "{error}");
    }

    #[test]
    fn track_widths_uses_extent_for_value_tracks_only() {
        let parsed = parse(json!({"tracks": [
            {"kind": "value", "field": "genome_size"},
            {"kind": "category", "field": "rank"},
            {"kind": "binary", "field": "a", "width_px": 8}
        ]}))
        .unwrap();
        assert_eq!(
            track_widths(&parsed, 500.0),
            vec![
                value_band_px(ValueDisplay::Bar, 500.0),
                DEFAULT_TRACK_WIDTH_PX,
                8.0
            ]
        );
    }

    #[test]
    fn value_track_replaces_legacy_value_axis() {
        let axis = linear_axis();
        let binary = parse(json!({"tracks": [{"kind": "binary", "field": "a"}]})).unwrap();
        let value = parse(json!({"tracks": [{"kind": "value", "field": "genome_size"}]})).unwrap();
        assert!(!has_value_track(&binary));
        assert!(has_value_track(&value));
        assert!(legacy_value_axis(Some(&axis), &binary).is_some());
        assert!(legacy_value_axis(Some(&axis), &value).is_none());
        assert!(legacy_value_axis(None, &binary).is_none());
    }

    #[test]
    fn add_tracks_dispatches_value_and_category_tracks_in_list_order() {
        let nodes = json!({"a": {"catColor": "#ff0000", "fields": {"genome_size": {"display_value": 50.0}}}});
        let map = nodes.as_object().unwrap();
        let tips = [("a", (100.0, 10.0))];
        let options = TreeRenderOptions::default();
        let inputs = TrackInputs {
            tree_nodes: map,
            tips: &tips,
            options: &options,
        };
        let mut value_track =
            parse_value_track(&json!({"field": "genome_size"}), "#aaaaaa").unwrap();
        value_track.axis = Some(linear_axis());
        let tracks = [
            TreeTrack::Category(
                parse_category_track(&json!({"field": "rank"}), "#aaaaaa").unwrap(),
            ),
            TreeTrack::Value(Box::new(value_track)),
        ];
        let mut spec = empty_spec();
        add_tracks(
            &mut spec,
            &inputs,
            &tracks,
            &[(0.0, 12.0), (12.0, 12.0)],
            |_, _, _| band(),
        );
        let names: Vec<&Value> = spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| &entry["name"])
            .collect();
        assert!(names.contains(&&json!("categoryTrack0")));
        assert!(names.contains(&&json!("valueBarsTrack1")));
    }

    fn layout_tree() -> Value {
        json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {
                "scientific_name": "Alpha",
                "children": {},
                "fields": {"assembly_span": {"display_value": 1.0}}
            },
            "b": {"scientific_name": "Beta", "children": {}}
        })
    }

    #[test]
    fn track_field_names_lists_binary_and_stacked_fields_in_order() {
        let tracks = json!([
            {"kind": "stacked", "fields": ["contig_n50", {"field": "scaffold_n50", "label": "Scaffold"}]},
            {"kind": "binary", "field": "assembly_level"}
        ]);
        assert_eq!(
            track_field_names(&tracks),
            vec!["contig_n50", "scaffold_n50", "assembly_level"]
        );
    }

    #[test]
    fn track_field_names_reads_heatmap_fields_and_name_alias() {
        let tracks = json!([
            {"kind": "heatmap", "fields": ["contig_n50", {"name": "scaffold_n50"}]},
            {"kind": "binary", "name": "assembly_level"}
        ]);
        assert_eq!(
            track_field_names(&tracks),
            vec!["contig_n50", "scaffold_n50", "assembly_level"]
        );
    }

    #[test]
    fn track_field_names_skips_entries_without_a_field() {
        let tracks = json!([{"kind": "binary"}, {"kind": "unknown", "field": "x"}, 7]);
        assert!(track_field_names(&tracks).is_empty());
    }

    #[test]
    fn track_field_names_is_empty_for_non_list() {
        assert!(track_field_names(&json!({"kind": "binary", "field": "x"})).is_empty());
    }

    #[test]
    fn track_field_names_of_kind_filters_by_kind_in_list_order() {
        let tracks = json!([
            {"kind": "value", "field": "genome_size"},
            {"kind": "category", "field": "rank"},
            {"kind": "value", "field": "assembly_span"},
            {"kind": "binary", "field": "assembly_level"}
        ]);
        assert_eq!(
            track_field_names_of_kind(&tracks, "value"),
            vec!["genome_size", "assembly_span"]
        );
        assert_eq!(track_field_names_of_kind(&tracks, "category"), vec!["rank"]);
        assert!(track_field_names_of_kind(&json!({}), "value").is_empty());
    }

    fn value_axis(track: &TreeTrack) -> Option<&AxisMeta> {
        match track {
            TreeTrack::Value(value) => value.axis.as_ref(),
            _ => None,
        }
    }

    #[test]
    fn attach_value_axes_gives_each_value_track_its_own_field_axis() {
        let mut tracks = vec![
            TreeTrack::Value(Box::new(
                parse_value_track(&json!({"field": "genome_size"}), "#aaaaaa").unwrap(),
            )),
            TreeTrack::Value(Box::new(
                parse_value_track(&json!({"field": "assembly_span"}), "#aaaaaa").unwrap(),
            )),
            TreeTrack::Category(
                parse_category_track(&json!({"field": "rank"}), "#aaaaaa").unwrap(),
            ),
        ];
        let mut axes = BTreeMap::new();
        axes.insert("genome_size".to_string(), linear_axis());
        attach_value_axes(&mut tracks, &axes);
        assert_eq!(
            value_axis(&tracks[0]).map(|axis| axis.field.as_str()),
            Some("genome_size")
        );
        assert!(value_axis(&tracks[1]).is_none());
        assert!(value_axis(&tracks[2]).is_none());
    }

    fn span_tracks() -> Vec<TreeTrack> {
        let binary = parse_binary_track(
            &json!({"field": "assembly_span", "width_px": 12.0}),
            &Palette::category10(),
            &TreeTheme::light(),
        );
        vec![TreeTrack::Binary(binary.unwrap())]
    }

    fn track_data(spec: &Value) -> Option<&Value> {
        spec["data"].as_array()?.iter().find(|entry| {
            entry["name"]
                .as_str()
                .is_some_and(|name| name.starts_with(DATA_TRACK))
        })
    }

    fn track_rows(spec: &Value) -> &[Value] {
        match track_data(spec).and_then(|data| data["values"].as_array()) {
            Some(rows) => rows,
            None => &[],
        }
    }

    fn has_track_legend(spec: &Value) -> bool {
        spec["legends"].as_array().is_some_and(|legends| {
            legends.iter().any(|legend| {
                legend["fill"]
                    .as_str()
                    .is_some_and(|fill| fill.starts_with(TRACK_SCALE))
            })
        })
    }

    fn assert_track_layout(spec: &Value) {
        let rows = track_rows(spec);
        assert_eq!(rows.len(), 2);
        let theme = TreeTheme::light();
        assert_eq!(rows[0]["color"], theme.present.as_str());
        assert_eq!(rows[1]["color"], theme.absent.as_str());
        assert!(has_track_legend(spec));
    }

    #[test]
    fn rect_layout_adds_one_track_cell_per_tip_and_a_legend() {
        let tree = layout_tree();
        let map = tree.as_object().unwrap();
        let spec = tree_rect::rect_tree_vega(
            map,
            800,
            600,
            None,
            None,
            &span_tracks(),
            TreeRenderOptions::with_alignment(TipAlignment::None),
        )
        .unwrap();
        assert_track_layout(&spec);
    }

    #[test]
    fn rect_layout_without_track_has_no_track_layer() {
        let tree = layout_tree();
        let map = tree.as_object().unwrap();
        let spec = tree_rect::rect_tree_vega(
            map,
            800,
            600,
            None,
            None,
            &[],
            TreeRenderOptions::with_alignment(TipAlignment::None),
        )
        .unwrap();
        assert!(track_data(&spec).is_none());
        assert!(!has_track_legend(&spec));
    }

    #[test]
    fn circ_layout_adds_one_track_cell_per_tip_and_a_legend() {
        let tree = layout_tree();
        let map = tree.as_object().unwrap();
        let spec = tree_polar::circ_tree_vega(
            map,
            800,
            600,
            None,
            360.0,
            -90.0,
            None,
            &span_tracks(),
            TreeRenderOptions::default(),
        )
        .unwrap();
        assert_track_layout(&spec);
    }

    #[test]
    fn radial_layout_adds_one_track_cell_per_tip_and_a_legend() {
        let tree = layout_tree();
        let map = tree.as_object().unwrap();
        let spec = tree_polar::radial_tree_vega(
            map,
            800,
            600,
            None,
            360.0,
            -90.0,
            None,
            &span_tracks(),
            TreeRenderOptions::default(),
        )
        .unwrap();
        assert_track_layout(&spec);
    }

    #[test]
    fn ring_layout_adds_one_track_cell_per_tip_and_a_legend() {
        let tree = layout_tree();
        let map = tree.as_object().unwrap();
        let spec = tree_ring::ring_tree_vega(
            map,
            800,
            600,
            None,
            360.0,
            -90.0,
            None,
            &span_tracks(),
            TreeRenderOptions::default(),
        )
        .unwrap();
        assert_track_layout(&spec);
    }
}
