//! Cumulative branch-length depths for tree reports.
//!
//! A node's `branch_length` is the length of the edge to its parent. Depth is the
//! sum of edge lengths from the root, so the root has depth 0 and its own length is
//! not used. A missing length counts as 1.0, which makes an all-default tree report
//! hop counts.

use super::tree_ramp::RampColors;
use super::tree_theme::TreeTheme;
use super::tree_track::LabelSlot;
use super::tree_wedge::WedgeScale;
use std::collections::{HashMap, HashSet};

/// How tip positions are chosen for a tree report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TipAlignment {
    /// Depths follow branch lengths and tip labels sit at their tips.
    #[default]
    None,
    /// Branch lengths are ignored and every tip sits at the same depth.
    Tips,
    /// Branch lengths are kept and tip labels sit in a column joined by dotted leaders.
    Labels,
    /// Branch lengths are kept and terminal branches extend so all tips share one depth.
    Ultrametric,
}

impl TipAlignment {
    /// Parse the `tip_alignment` display option; a missing value means `None`.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("none") => Ok(Self::None),
            Some("tips") => Ok(Self::Tips),
            Some("labels") => Ok(Self::Labels),
            Some("ultrametric") => Ok(Self::Ultrametric),
            Some(other) => Err(format!("unknown tip_alignment: {other}")),
        }
    }
}

/// How circular tip labels are rotated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LabelOrientation {
    /// Labels read outward, and the left half is turned around so the text stays upright.
    #[default]
    Flip,
    /// Labels read outward all the way round, so the left half reads upside down.
    Continuous,
}

impl LabelOrientation {
    /// Parse the `label_orientation` display option; a missing value means `Flip`.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("flip") => Ok(Self::Flip),
            Some("continuous") => Ok(Self::Continuous),
            Some(other) => Err(format!("unknown label_orientation: {other}")),
        }
    }
}

/// How category labels are drawn on a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CategoryDisplay {
    /// Ring arcs are filled with their category color.
    #[default]
    Fill,
    /// Each categorised node gets a colored dot.
    Dot,
    /// Each branch is colored by the category of the node it leads to.
    Branch,
    /// Each clade of connected nodes sharing a category is enclosed in a colored box.
    Box,
}

impl CategoryDisplay {
    /// Parse the `category_display` option; a missing value means `"fill"` on ring and `"dot"` elsewhere.
    ///
    /// `"fill"` applies to ring layouts only, and `"dot"`, `"branch"`, and `"box"` apply to the other layouts only.
    pub fn resolve(value: Option<&str>, ring: bool) -> Result<Self, String> {
        let display = match value {
            None if ring => Self::Fill,
            None => Self::Dot,
            Some("fill") => Self::Fill,
            Some("dot") => Self::Dot,
            Some("branch") => Self::Branch,
            Some("box") => Self::Box,
            Some(other) => return Err(format!("unknown category_display: {other}")),
        };
        match (display, ring) {
            (Self::Fill, true) | (Self::Dot | Self::Branch | Self::Box, false) => Ok(display),
            (Self::Fill, false) => {
                Err("category_display \"fill\" applies to tree_style \"ring\" only".to_string())
            }
            (_, true) => {
                Err("category_display \"ring\" layouts color arcs with \"fill\" only".to_string())
            }
        }
    }
}

/// What each tip shows beside the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueDisplay {
    /// A horizontal bar per tip, with min-max whiskers when available.
    #[default]
    Bar,
    /// A wedge per tip on circular layouts, with min-max whiskers when available.
    Arc,
    /// A tile per tip colored along a sequential ramp by value.
    Ramp,
    /// A dot per tip centred in its band, with a radius that scales with the value.
    Dot,
    /// No value marks.
    Off,
}

impl ValueDisplay {
    /// Parse the `value_display` option; a missing value means `Bar`.
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("bar") => Ok(Self::Bar),
            Some("arc") => Ok(Self::Arc),
            Some("ramp") => Ok(Self::Ramp),
            Some("dot") => Ok(Self::Dot),
            Some("none") => Ok(Self::Off),
            Some(other) => Err(format!("unknown value_display: {other}")),
        }
    }
}

/// Which tip-side band comes first: labels nearest the tips, or values nearest the tips.
///
/// The axis always follows the value band, so the value side is `Value` then `Axis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TipBandOrder {
    /// Labels sit nearest the tips, so node-aligned labels stay at their tips.
    #[default]
    LabelFirst,
    /// Values sit nearest the tips and labels sit outward, in a column joined to their tips by leaders.
    ValueFirst,
}

impl TipBandOrder {
    /// Parse the `band_order` display option; a missing value means `["label", "value"]`.
    ///
    /// The list runs from the tips outward and must name `"label"` and `"value"` once each.
    pub fn parse(names: Option<&[&str]>) -> Result<Self, String> {
        match names {
            None | Some(["label", "value"]) => Ok(Self::LabelFirst),
            Some(["value", "label"]) => Ok(Self::ValueFirst),
            Some(other) => Err(format!(
                "band_order must list \"label\" and \"value\" once each, got {other:?}"
            )),
        }
    }
}

/// What a tip-associated band holds; each kind is drawn and positioned separately.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BandKind {
    /// Tip labels.
    Label,
    /// Empty space between the tips and the first band beside them; nothing is drawn in it.
    TipGap,
    /// Tip track cells; each track has its own band, and the bands sit before the value band.
    Track,
    /// Empty space between two adjacent tip tracks; nothing is drawn in it.
    TrackGap,
    /// Value bars or the color ramp.
    Value,
    /// Axis tick labels beyond the value band; zero when no gridlines are drawn.
    Axis,
}

/// One band of pixel space beside the tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    /// What the band holds.
    pub kind: BandKind,
    /// Width in pixels for rectangular layouts, radial depth for polar and ring layouts.
    pub px: f64,
}

/// Pixel space reserved beside the tree, ordered outward from the tips.
///
/// The first band sits nearest the tips. For polar and ring layouts the last band sits at
/// the canvas edge.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeBands {
    /// Bands from the tips outward.
    pub bands: Vec<Band>,
}

impl TreeBands {
    /// Total pixels of all bands of `kind`; zero when there are none.
    pub fn px(&self, kind: BandKind) -> f64 {
        self.bands
            .iter()
            .filter(|band| band.kind == kind)
            .fold(0.0, |total, band| total + band.px)
    }

    /// Clear the width of every value band, for layouts that draw no value band.
    pub fn without_value_band(mut self) -> Self {
        for band in self
            .bands
            .iter_mut()
            .filter(|band| band.kind == BandKind::Value)
        {
            band.px = 0.0;
        }
        self
    }

    /// Total pixels of every band, from the tips to the outermost edge.
    pub fn total_px(&self) -> f64 {
        self.bands.iter().fold(0.0, |total, band| total + band.px)
    }

    /// Pixels of the bands between the tips and the first band of `kind`; zero when there is none.
    pub fn offset_px(&self, kind: BandKind) -> f64 {
        match self.bands.iter().position(|band| band.kind == kind) {
            Some(index) => self.bands[..index]
                .iter()
                .fold(0.0, |total, band| total + band.px),
            None => 0.0,
        }
    }

    /// Radius of the middle of the track at `track_index`, for a leaf ring at `leaf_radius`.
    ///
    /// Returns zero when there is no such track, so no image slots are planned on it.
    pub fn track_centre_radius(&self, leaf_radius: f64, track_index: usize) -> f64 {
        self.spans(BandKind::Track)
            .get(track_index)
            .map_or(0.0, |&(offset, px)| leaf_radius + offset + px / 2.0)
    }

    /// Offset from the tips and width of each band of `kind`, in band order.
    pub fn spans(&self, kind: BandKind) -> Vec<(f64, f64)> {
        let mut offset = 0.0;
        let mut spans = Vec::new();
        for band in &self.bands {
            if band.kind == kind {
                spans.push((offset, band.px));
            }
            offset += band.px;
        }
        spans
    }
}

/// Largest share of the space beside the tree that the tip bands may take.
pub(super) const MAX_BAND_SHARE: f64 = 0.9;

/// Check that the bands in `bands` take at most [`MAX_BAND_SHARE`] of `available_px`.
///
/// `available_px` is the room the bands share with the tree. Returns an error naming both
/// totals when the bands take more, so the tree always keeps some room to draw.
pub(super) fn check_band_budget(bands: &TreeBands, available_px: f64) -> Result<(), String> {
    let used_px = bands.total_px();
    let limit_px = MAX_BAND_SHARE * available_px;
    if used_px <= limit_px {
        return Ok(());
    }
    Err(format!(
        "tip bands take {used_px:.1} px, more than {:.0}% of the {available_px:.1} px available; reduce the track widths, label width, or value band",
        MAX_BAND_SHARE * 100.0
    ))
}

/// Default tick label font size in pixels for value axes.
pub(super) const DEFAULT_AXIS_FONT_PX: f64 = 11.0;

/// Default legend label font size in pixels; legend titles are one pixel larger.
pub(super) const DEFAULT_LEGEND_FONT_PX: f64 = 11.0;

/// Default gridline stroke width in pixels.
pub(super) const DEFAULT_GRIDLINE_WIDTH_PX: f64 = 0.5;

/// Default stroke width in pixels of tree branches.
pub(super) const DEFAULT_LINE_THICKNESS_PX: f64 = 1.0;
/// Default stroke width in pixels of the dotted tip leaders.
pub(super) const DEFAULT_LEADER_WIDTH_PX: f64 = 1.0;
/// Default dash pattern in pixels of the tip leaders: a 2 px dash then a 3 px gap.
pub(super) const DEFAULT_LEADER_DASH: [f64; 2] = [2.0, 3.0];

/// Which value a collapsed tip's solid mark shows; the range is drawn as the faded extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollapsedValues {
    /// The bar, arc, or dot runs from the lowest to the highest child value.
    #[default]
    Range,
    /// The lowest child value.
    Min,
    /// The highest child value.
    Max,
    /// The midpoint of the child values.
    Midpoint,
}

impl CollapsedValues {
    /// Parse the `collapsed_values` option: `range`, `min`, `max`, or `midpoint`.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "range" => Ok(Self::Range),
            "min" => Ok(Self::Min),
            "max" => Ok(Self::Max),
            "midpoint" => Ok(Self::Midpoint),
            other => Err(format!(
                "collapsed_values must be \"range\", \"min\", \"max\", or \"midpoint\", got \"{other}\""
            )),
        }
    }
}

/// Display options shared by every tree layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeRenderOptions {
    /// Tip placement for `"rect"`, `"circ"`, and `"radial"` layouts.
    pub alignment: TipAlignment,
    /// Whether labels or values sit nearest the tips.
    pub band_order: TipBandOrder,
    /// The `"label"` track, which replaces `band_order` when present.
    pub label_slot: Option<LabelSlot>,
    /// Label rotation for `"circ"`, `"radial"`, and `"ring"` layouts.
    pub label_orientation: LabelOrientation,
    /// Label font size in pixels; `None` keeps each layout's default size.
    pub font_size: Option<f64>,
    /// How category labels are drawn; ring uses `Fill`, other layouts use `Dot`, `Branch`, or `Box`.
    pub category_display: CategoryDisplay,
    /// What each tip shows beside the tree.
    pub value_display: ValueDisplay,
    /// Which value a collapsed tip's solid value mark shows.
    pub collapsed_values: CollapsedValues,
    /// Maximum tip label width in pixels; `None` fits labels automatically and `Some(0.0)` hides them.
    pub tip_label_width: Option<f64>,
    /// Whether circular layouts reserve space for axis tick labels when gridlines are drawn.
    pub reserve_axis_labels: bool,
    /// Width of the min and max markers on value bar error bars; `Px(0.0)` draws no error bars.
    pub error_bar_width: ErrorBarWidth,
    /// Gap in pixels between adjacent bars or arcs; `None` keeps the default bar fill.
    pub bar_gap_px: Option<f64>,
    /// Two-color ramp for value ramp tiles.
    pub ramp: RampColors,
    /// Empty space in pixels between adjacent tip tracks; `None` keeps `DEFAULT_TRACK_GAP_PX`.
    pub track_gap_px: Option<f64>,
    /// Diameter in pixels of category dots; `None` keeps `DEFAULT_DOT_DIAMETER_PX`.
    pub dot_size_px: Option<f64>,
    /// Share of a band a dot may reach into each neighbouring bin; `None` keeps `DEFAULT_DOT_OVERLAP`.
    pub dot_overlap: Option<f64>,
    /// Whether category dots are hidden, for example when a category track already shows the same field.
    pub hide_tip_dots: bool,
    /// Tick label font size in pixels; `None` keeps `DEFAULT_AXIS_FONT_PX`.
    pub axis_font_size: Option<f64>,
    /// Legend label font size in pixels; `None` keeps `DEFAULT_LEGEND_FONT_PX`.
    pub legend_font_size: Option<f64>,
    /// Gridline stroke width in pixels; `None` keeps `DEFAULT_GRIDLINE_WIDTH_PX`.
    pub gridline_width_px: Option<f64>,
    /// Multiplier applied to every tree font size; `None` keeps sizes unchanged.
    pub text_scale: Option<f64>,
    /// Branch stroke width in pixels; `None` keeps `DEFAULT_LINE_THICKNESS_PX`.
    pub line_thickness_px: Option<f64>,
    /// Tip leader stroke width in pixels; `None` keeps `DEFAULT_LEADER_WIDTH_PX`.
    pub leader_width_px: Option<f64>,
    /// Tip leader dash pattern in pixels; `None` keeps `DEFAULT_LEADER_DASH`, and an empty list is solid.
    pub leader_dasharray: Option<Vec<f64>>,
    /// Whether internal nodes get their scientific name along their branch, ending at the node.
    pub internal_labels: bool,
    /// Whether internal names are drawn in full, even when they overhang their branch.
    pub internal_full_names: bool,
    /// Pixel width of each collapsed tip's wedge slot, keyed by taxon ID; set by the wedge layout.
    pub tip_slots: HashMap<String, f64>,
    /// Internal name font size in pixels; `None` keeps the tip label size.
    pub internal_font_size: Option<f64>,
    /// How a collapsed tip's match count sizes its wedge.
    pub wedge_scale: WedgeScale,
    /// Largest wedge as a multiple of an expanded tip; `None` derives it from the space available.
    pub wedge_max_multiple: Option<f64>,
    /// Colors for every tree mark that a track does not color itself.
    pub theme: TreeTheme,
}

impl TreeRenderOptions {
    /// Options with the given tip alignment and every other option at its default.
    pub fn with_alignment(alignment: TipAlignment) -> Self {
        Self {
            alignment,
            ..Self::default()
        }
    }

    /// Multiplier applied to every tree font size, defaulting to `1.0`.
    pub fn text_ratio(&self) -> f64 {
        self.text_scale.unwrap_or(1.0)
    }

    /// Tip label font size in pixels: `font_size` when set, otherwise `fitted()`, times `text_ratio`.
    pub fn tip_font_px(&self, fitted: impl FnOnce() -> f64) -> f64 {
        self.font_size.unwrap_or_else(fitted) * self.text_ratio()
    }

    /// Internal name font size in pixels: `internal_font_size` times `text_ratio` when set, else `tip_px`.
    pub fn internal_font_px(&self, tip_px: f64) -> f64 {
        self.internal_font_size
            .map_or(tip_px, |size| size * self.text_ratio())
    }

    /// Tick label font size in pixels for value axes, times `text_ratio`.
    pub fn axis_font_px(&self) -> f64 {
        self.axis_font_size.unwrap_or(DEFAULT_AXIS_FONT_PX) * self.text_ratio()
    }

    /// Legend label font size in pixels, times `text_ratio`.
    pub fn legend_font_px(&self) -> f64 {
        self.legend_font_size.unwrap_or(DEFAULT_LEGEND_FONT_PX) * self.text_ratio()
    }

    /// Gridline stroke width in pixels, defaulting to `DEFAULT_GRIDLINE_WIDTH_PX`.
    pub fn gridline_width(&self) -> f64 {
        self.gridline_width_px.unwrap_or(DEFAULT_GRIDLINE_WIDTH_PX)
    }

    /// Branch stroke width in pixels, defaulting to `DEFAULT_LINE_THICKNESS_PX`.
    pub fn line_thickness(&self) -> f64 {
        self.line_thickness_px.unwrap_or(DEFAULT_LINE_THICKNESS_PX)
    }

    /// Tip leader stroke width in pixels, defaulting to `DEFAULT_LEADER_WIDTH_PX`.
    pub fn leader_width(&self) -> f64 {
        self.leader_width_px.unwrap_or(DEFAULT_LEADER_WIDTH_PX)
    }

    /// Tip leader dash pattern in pixels, defaulting to `DEFAULT_LEADER_DASH`; empty is solid.
    pub fn leader_dash(&self) -> Vec<f64> {
        self.leader_dasharray
            .clone()
            .unwrap_or_else(|| DEFAULT_LEADER_DASH.to_vec())
    }

    /// Whether tip labels are hidden, which is the case when their width is zero.
    pub fn labels_hidden(&self) -> bool {
        self.tip_label_width == Some(0.0)
    }

    /// Maximum tip label width in pixels: the label track's `width_px` when set, else `tip_label_width`.
    pub fn tip_label_width_px(&self) -> Option<f64> {
        self.label_slot
            .as_ref()
            .and_then(|slot| slot.width_px)
            .or(self.tip_label_width)
    }

    /// Whether tip labels sit in the label column, joined to their tips by leaders.
    ///
    /// Labels at their tips would sit over the bars when values come first, so they move to the column.
    pub fn labels_in_column(&self) -> bool {
        self.alignment == TipAlignment::Labels
            || self.band_order == TipBandOrder::ValueFirst
            || self.label_slot.is_some()
    }

    /// Gap in pixels between adjacent tip tracks, defaulting to `DEFAULT_TRACK_GAP_PX`.
    pub fn track_gap(&self) -> f64 {
        self.track_gap_px.unwrap_or(DEFAULT_TRACK_GAP_PX)
    }

    /// Diameter and visibility of category dots.
    pub(super) fn dot_style(&self) -> DotStyle {
        DotStyle {
            diameter_px: self.dot_size_px.unwrap_or(DEFAULT_DOT_DIAMETER_PX),
            shown: !self.hide_tip_dots,
        }
    }

    /// Share of a band that a dot may reach into each neighbouring bin.
    pub(super) fn dot_overlap(&self) -> f64 {
        self.dot_overlap.unwrap_or(DEFAULT_DOT_OVERLAP)
    }
}

/// Diameter in pixels of a category dot, when none is configured.
pub(super) const DEFAULT_DOT_DIAMETER_PX: f64 = 6.0;

/// Default share of a band that a dot may reach into each neighbouring bin when the band is wider than it is thick.
pub(super) const DEFAULT_DOT_OVERLAP: f64 = 0.5;
/// Empty space in pixels between adjacent tip tracks, when none is configured.
pub(super) const DEFAULT_TRACK_GAP_PX: f64 = 10.0;

/// How category dots are drawn: their diameter in pixels and whether they are shown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DotStyle {
    /// Diameter of each dot in pixels.
    pub(super) diameter_px: f64,
    /// Whether dots are drawn at all.
    pub(super) shown: bool,
}

impl Default for DotStyle {
    fn default() -> Self {
        Self {
            diameter_px: DEFAULT_DOT_DIAMETER_PX,
            shown: true,
        }
    }
}

/// Width of the min and max markers on a value bar's error bar.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum ErrorBarWidth {
    /// Markers as tall as the bar, the default.
    #[default]
    Bar,
    /// Markers this many pixels long; `0` draws no error bars and `1` draws a bare line.
    Px(f64),
}

impl ErrorBarWidth {
    /// Whether error bars are drawn at all.
    pub fn draws_whiskers(self) -> bool {
        self != ErrorBarWidth::Px(0.0)
    }
}

/// Read the error bar width from `error_bar_width` (pixels) or the boolean `hide_error_bars`.
///
/// `error_bar_width` wins when both are set. Returns `None` when neither key is present, so a
/// track inherits the tree-level width. `hide_error_bars: false` restores the default markers.
pub fn parse_error_bar_width(object: &serde_json::Value) -> Result<Option<ErrorBarWidth>, String> {
    if let Some(px) = optional_number(object, "error_bar_width")? {
        if !(px.is_finite() && px >= 0.0) {
            return Err(format!("error_bar_width must be zero or more, got {px}"));
        }
        return Ok(Some(ErrorBarWidth::Px(px)));
    }
    match object
        .get("hide_error_bars")
        .filter(|value| !value.is_null())
    {
        None => Ok(None),
        Some(serde_json::Value::Bool(true)) => Ok(Some(ErrorBarWidth::Px(0.0))),
        Some(serde_json::Value::Bool(false)) => Ok(Some(ErrorBarWidth::Bar)),
        Some(other) => Err(format!(
            "hide_error_bars must be true or false, got {other}"
        )),
    }
}

/// Resolve `tip_label_width` in pixels; a value must be finite and not negative.
pub fn resolve_tip_label_width(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("tip_label_width", value)
}

/// Resolve `bar_gap_px` in pixels; a value must be finite and not negative.
pub fn resolve_bar_gap_px(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("bar_gap_px", value)
}

/// Read an optional `bar_gap_px` from a track's `config`, validated as a tree-level gap is.
pub fn parse_bar_gap_px(config: &serde_json::Value) -> Result<Option<f64>, String> {
    resolve_bar_gap_px(optional_number(config, "bar_gap_px")?)
}

/// Resolve `track_gap_px` in pixels; a value must be finite and not negative.
pub fn resolve_track_gap_px(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("track_gap_px", value)
}

/// Resolve `dot_overlap`; a value must be finite and not negative. Zero keeps dots within their own bin.
pub fn resolve_dot_overlap(value: Option<f64>) -> Result<Option<f64>, String> {
    match value {
        None => Ok(None),
        Some(share) if share.is_finite() && share >= 0.0 => Ok(Some(share)),
        Some(share) => Err(format!("dot_overlap must be zero or more, got {share}")),
    }
}

/// Resolve `dot_size_px` in pixels; a value must be finite and positive.
pub fn resolve_dot_size_px(value: Option<f64>) -> Result<Option<f64>, String> {
    match value {
        None => Ok(None),
        Some(px) if px.is_finite() && px > 0.0 => Ok(Some(px)),
        Some(px) => Err(format!("dot_size_px must be positive, got {px}")),
    }
}

/// Resolve `gridline_width_px` in pixels; a value must be finite and not negative. Zero hides gridlines.
pub fn resolve_gridline_width_px(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("gridline_width_px", value)
}

/// Resolve `text_scale`, a multiplier on every tree font size; a value must be finite and positive.
pub fn resolve_text_scale(value: Option<f64>) -> Result<Option<f64>, String> {
    value.map(|scale| positive(scale, "text_scale")).transpose()
}

/// Resolve `line_thickness_px` in pixels; a value must be finite and not negative. Zero hides branches.
pub fn resolve_line_thickness_px(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("line_thickness_px", value)
}

/// Resolve `leader_width_px` in pixels; a value must be finite and not negative. Zero hides leaders.
pub fn resolve_leader_width_px(value: Option<f64>) -> Result<Option<f64>, String> {
    resolve_non_negative_px("leader_width_px", value)
}

/// Read `leader_dasharray`, a list of dash and gap lengths in pixels. Absent or `null` keeps the default.
///
/// An empty list is valid and draws solid leaders. Otherwise every entry must be zero or more, and at least one must be positive.
pub fn parse_leader_dasharray(
    value: Option<&serde_json::Value>,
) -> Result<Option<Vec<f64>>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let items = value
        .as_array()
        .ok_or_else(|| "leader_dasharray must be a list of lengths in pixels".to_string())?;
    let dash = items
        .iter()
        .map(|item| match item.as_f64() {
            Some(px) if px.is_finite() && px >= 0.0 => Ok(px),
            _ => Err(format!(
                "leader_dasharray entries must be zero or more, got {item}"
            )),
        })
        .collect::<Result<Vec<f64>, String>>()?;
    if !dash.is_empty() && dash.iter().all(|px| *px == 0.0) {
        return Err("leader_dasharray needs at least one positive length".to_string());
    }
    Ok(Some(dash))
}

/// Read the boolean option `name`; absent and `null` mean `false`, otherwise the value must be a boolean.
pub fn parse_bool_option(name: &str, value: Option<&serde_json::Value>) -> Result<bool, String> {
    match value {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(serde_json::Value::Bool(flag)) => Ok(*flag),
        Some(other) => Err(format!("{name} must be true or false, got {other}")),
    }
}

/// Check that `value`, if set, is finite and not negative; `name` labels the error.
fn resolve_non_negative_px(name: &str, value: Option<f64>) -> Result<Option<f64>, String> {
    match value {
        None => Ok(None),
        Some(px) if px.is_finite() && px >= 0.0 => Ok(Some(px)),
        Some(px) => Err(format!("{name} must be zero or more, got {px}")),
    }
}

/// Read the optional number `key` from `object`; absent and `null` both give `None`.
pub fn optional_number(object: &serde_json::Value, key: &str) -> Result<Option<f64>, String> {
    match object.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number, got {value}")),
    }
}

/// Average glyph width of tip text as a multiple of the font size.
pub(super) const GLYPH_WIDTH_EM: f64 = 0.55;
/// Fewest characters worth showing; shorter labels are omitted.
const MIN_LABEL_CHARS: usize = 3;
/// Share of the canvas extent that automatically fitted tip labels may use in rectangular layouts.
pub(super) const AUTO_LABEL_SHARE: f64 = 0.5;
/// Share of the radius that automatically fitted tip labels may use in circular layouts.
pub(super) const POLAR_AUTO_LABEL_SHARE: f64 = 0.25;
/// Pixels reserved beyond the widest tip label so labels clear the value band.
pub(super) const LABEL_BAND_PAD_PX: f64 = 8.0;

/// Label room in pixels: `tip_label_width` when set, otherwise `share` of `extent_px`.
pub(super) fn label_cap_px(tip_label_width: Option<f64>, extent_px: f64, share: f64) -> f64 {
    tip_label_width.unwrap_or(extent_px * share)
}

/// Estimated width in pixels of `text` at `font_px`.
pub(super) fn label_width_px(text: &str, font_px: f64) -> f64 {
    text.chars().count() as f64 * GLYPH_WIDTH_EM * font_px
}

/// Label band in pixels for a widest label of `widest_px`; zero when there are no labels.
pub(super) fn label_band_px(widest_px: f64) -> f64 {
    if widest_px > 0.0 {
        widest_px + LABEL_BAND_PAD_PX
    } else {
        0.0
    }
}

/// Cut `label` to fit `room_px` at `font_px`, ending in an ellipsis when shortened.
///
/// Returns `None` when fewer than `MIN_LABEL_CHARS` characters fit.
pub(super) fn truncate_label(label: &str, room_px: f64, font_px: f64) -> Option<String> {
    let fits = (room_px / (GLYPH_WIDTH_EM * font_px)).floor().max(0.0) as usize;
    if fits < MIN_LABEL_CHARS {
        return None;
    }
    if label.chars().count() <= fits {
        return Some(label.to_string());
    }
    let kept: String = label.chars().take(fits - 1).collect();
    Some(format!("{kept}…"))
}

/// Resolve the label font size in pixels from `font_size` or `font_scale`.
///
/// `font_scale` is a share of the shorter canvas side. Returns an error when both
/// are set or either value is not a positive finite number.
pub fn resolve_font_size(
    font_size: Option<f64>,
    font_scale: Option<f64>,
    width: f64,
    height: f64,
) -> Result<Option<f64>, String> {
    match (font_size, font_scale) {
        (Some(_), Some(_)) => Err("set either font_size or font_scale, not both".to_string()),
        (Some(px), None) => positive(px, "font_size").map(Some),
        (None, Some(scale)) => {
            positive(scale, "font_scale").map(|scale| Some(scale * width.min(height)))
        }
        (None, None) => Ok(None),
    }
}

/// Return `value` when it is a positive finite number, otherwise an error naming `name`.
fn positive(value: f64, name: &str) -> Result<f64, String> {
    if value.is_finite() && value > 0.0 {
        return Ok(value);
    }
    Err(format!("{name} must be a positive number, got {value}"))
}

/// Validate an optional text size in pixels, which must be a positive finite number when set.
pub(super) fn resolve_text_size_px(size: Option<f64>, name: &str) -> Result<Option<f64>, String> {
    size.map(|px| positive(px, name)).transpose()
}

/// One node of a tree to lay out.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeLayoutNode {
    /// Taxon identifier, unique within the tree.
    pub taxon_id: String,
    /// Parent taxon identifier; `None` for the root.
    pub parent_id: Option<String>,
    /// Length of the edge to the parent; `None` means 1.0.
    pub branch_length: Option<f64>,
}

/// Compute the cumulative branch-length depth of every node, keyed by `taxon_id`.
///
/// Every `branch_length` must be finite and non-negative. Returns an error for an
/// invalid length, a parent that is not in `nodes`, or a cycle.
pub fn cumulative_depths(nodes: &[TreeLayoutNode]) -> Result<HashMap<String, f64>, String> {
    for node in nodes {
        edge_length(node)?;
    }
    let by_id: HashMap<&str, &TreeLayoutNode> = nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), node))
        .collect();
    nodes
        .iter()
        .map(|node| -> Result<(String, f64), String> {
            Ok((node.taxon_id.clone(), depth_from_root(node, &by_id)?))
        })
        .collect()
}

/// Compute tip-aligned depths that ignore branch lengths, keyed by `taxon_id`.
///
/// Each node sits at `max_height - height`, where `height` is the most hops from
/// the node down to a tip. Every tip therefore shares the maximum depth, and
/// shorter internal branches stretch to reach it.
pub fn tip_aligned_depths(nodes: &[TreeLayoutNode]) -> Result<HashMap<String, f64>, String> {
    let hop_nodes: Vec<TreeLayoutNode> = nodes
        .iter()
        .map(|node| TreeLayoutNode {
            branch_length: None,
            ..node.clone()
        })
        .collect();
    let hop_depths = cumulative_depths(&hop_nodes)?;
    let mut deepest_first: Vec<&TreeLayoutNode> = nodes.iter().collect();
    deepest_first.sort_by(|a, b| hop_depths[&b.taxon_id].total_cmp(&hop_depths[&a.taxon_id]));
    let mut heights: HashMap<&str, f64> = nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), 0.0))
        .collect();
    // Every child is strictly deeper than its parent, so children settle before their parent reads them.
    for node in deepest_first {
        let Some(parent_id) = node.parent_id.as_deref() else {
            continue;
        };
        let candidate = heights[node.taxon_id.as_str()] + 1.0;
        if let Some(parent_height) = heights.get_mut(parent_id) {
            *parent_height = parent_height.max(candidate);
        }
    }
    let max_height = heights.values().copied().fold(0.0, f64::max);
    Ok(heights
        .into_iter()
        .map(|(taxon_id, height)| (taxon_id.to_string(), max_height - height))
        .collect())
}

/// Compute cumulative depths with every tip extended to the deepest tip's depth.
///
/// Internal nodes keep their cumulative depth; only terminal branches are lengthened.
pub fn ultrametric_depths(nodes: &[TreeLayoutNode]) -> Result<HashMap<String, f64>, String> {
    let mut depths = cumulative_depths(nodes)?;
    let parent_ids: HashSet<&str> = nodes
        .iter()
        .filter_map(|node| node.parent_id.as_deref())
        .collect();
    let tip_ids: Vec<&str> = nodes
        .iter()
        .map(|node| node.taxon_id.as_str())
        .filter(|taxon_id| !parent_ids.contains(taxon_id))
        .collect();
    let deepest_tip = tip_ids
        .iter()
        .map(|taxon_id| depths[*taxon_id])
        .fold(0.0, f64::max);
    for taxon_id in tip_ids {
        depths.insert(taxon_id.to_string(), deepest_tip);
    }
    Ok(depths)
}

/// Sum edge lengths from `start` up to the root.
fn depth_from_root(
    start: &TreeLayoutNode,
    by_id: &HashMap<&str, &TreeLayoutNode>,
) -> Result<f64, String> {
    let mut depth = 0.0;
    let mut current = start;
    // A path longer than the node count must revisit a node, so it contains a cycle.
    for _ in 0..=by_id.len() {
        let Some(parent_id) = current.parent_id.as_deref() else {
            return Ok(depth);
        };
        depth += edge_length(current)?;
        current = by_id
            .get(parent_id)
            .copied()
            .ok_or_else(|| format!("unknown parent '{parent_id}'"))?;
    }
    Err(format!("cycle detected at '{}'", start.taxon_id))
}

/// Return the edge length of `node`, defaulting to 1.0 when unset.
fn edge_length(node: &TreeLayoutNode) -> Result<f64, String> {
    let length = node.branch_length.unwrap_or(1.0);
    if length.is_finite() && length >= 0.0 {
        return Ok(length);
    }
    Err(format!(
        "branch_length for '{}' must be finite and non-negative, got {length}",
        node.taxon_id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn node(taxon_id: &str, parent_id: Option<&str>, branch_length: Option<f64>) -> TreeLayoutNode {
        TreeLayoutNode {
            taxon_id: taxon_id.to_string(),
            parent_id: parent_id.map(str::to_string),
            branch_length,
        }
    }

    fn bands_of(total_px: f64) -> TreeBands {
        TreeBands {
            bands: vec![Band {
                kind: BandKind::Track,
                px: total_px,
            }],
        }
    }

    #[test]
    fn band_budget_accepts_bands_up_to_the_share_limit() {
        assert!(check_band_budget(&bands_of(90.0), 100.0).is_ok());
        assert!(check_band_budget(&bands_of(0.0), 100.0).is_ok());
    }

    #[test]
    fn band_budget_rejects_bands_over_the_share_limit() {
        let error = check_band_budget(&bands_of(90.5), 100.0).unwrap_err();
        assert!(error.contains("90.5 px"), "{error}");
        assert!(error.contains("90%"), "{error}");
    }

    #[test]
    fn band_budget_rejects_bands_when_nothing_is_available() {
        assert!(check_band_budget(&bands_of(1.0), 0.0).is_err());
    }

    #[test]
    fn parse_error_bar_width_reads_width_then_hide_flag() {
        assert_eq!(parse_error_bar_width(&serde_json::json!({})), Ok(None));
        assert_eq!(
            parse_error_bar_width(&serde_json::json!({"error_bar_width": 1.5})),
            Ok(Some(ErrorBarWidth::Px(1.5)))
        );
        assert_eq!(
            parse_error_bar_width(&serde_json::json!({"hide_error_bars": true})),
            Ok(Some(ErrorBarWidth::Px(0.0)))
        );
        assert_eq!(
            parse_error_bar_width(&serde_json::json!({"hide_error_bars": false})),
            Ok(Some(ErrorBarWidth::Bar))
        );
        assert_eq!(
            parse_error_bar_width(
                &serde_json::json!({"error_bar_width": 4, "hide_error_bars": true})
            ),
            Ok(Some(ErrorBarWidth::Px(4.0)))
        );
    }

    #[test]
    fn parse_error_bar_width_rejects_negative_and_non_boolean_values() {
        assert!(parse_error_bar_width(&serde_json::json!({"error_bar_width": -1})).is_err());
        assert!(parse_error_bar_width(&serde_json::json!({"hide_error_bars": "yes"})).is_err());
    }

    #[test]
    fn error_bar_width_draws_whiskers_unless_zero() {
        assert!(ErrorBarWidth::Bar.draws_whiskers());
        assert!(ErrorBarWidth::Px(1.0).draws_whiskers());
        assert!(!ErrorBarWidth::Px(0.0).draws_whiskers());
    }

    #[test]
    fn bar_gap_resolves_absent_and_non_negative_values() {
        assert_eq!(resolve_bar_gap_px(None), Ok(None));
        assert_eq!(resolve_bar_gap_px(Some(0.0)), Ok(Some(0.0)));
        assert!(resolve_bar_gap_px(Some(-1.0)).is_err());
        assert!(resolve_bar_gap_px(Some(f64::NAN)).is_err());
    }

    #[test]
    fn track_gap_defaults_to_ten_and_resolves_non_negative_values() {
        assert_eq!(TreeRenderOptions::default().track_gap(), 10.0);
        assert_eq!(resolve_track_gap_px(None), Ok(None));
        assert_eq!(resolve_track_gap_px(Some(0.0)), Ok(Some(0.0)));
        assert!(resolve_track_gap_px(Some(-1.0)).is_err());
        assert!(resolve_track_gap_px(Some(f64::INFINITY)).is_err());
    }

    #[test]
    fn dot_size_defaults_to_six_and_resolves_positive_values() {
        assert_eq!(resolve_dot_size_px(None), Ok(None));
        assert_eq!(resolve_dot_overlap(Some(0.0)), Ok(Some(0.0)));
        assert_eq!(resolve_dot_overlap(Some(0.5)), Ok(Some(0.5)));
        assert!(resolve_dot_overlap(Some(-0.1)).is_err());
        assert!(resolve_dot_overlap(Some(f64::NAN)).is_err());
        assert_eq!(resolve_dot_size_px(Some(9.0)), Ok(Some(9.0)));
        assert!(resolve_dot_size_px(Some(0.0)).is_err());
        assert!(resolve_dot_size_px(Some(-2.0)).is_err());
        assert!(resolve_dot_size_px(Some(f64::NAN)).is_err());
        assert_eq!(
            TreeRenderOptions::default().dot_style(),
            DotStyle::default()
        );
    }

    #[test]
    fn hidden_tip_dots_clear_the_dot_style_shown_flag() {
        let options = TreeRenderOptions {
            hide_tip_dots: true,
            dot_size_px: Some(4.0),
            ..TreeRenderOptions::default()
        };
        assert_eq!(
            options.dot_style(),
            DotStyle {
                diameter_px: 4.0,
                shown: false
            }
        );
    }

    #[test]
    fn optional_number_reads_numbers_and_treats_null_as_absent() {
        let object = serde_json::json!({"a": 2, "b": null, "c": "x"});
        assert_eq!(optional_number(&object, "a"), Ok(Some(2.0)));
        assert_eq!(optional_number(&object, "b"), Ok(None));
        assert_eq!(optional_number(&object, "missing"), Ok(None));
        assert!(optional_number(&object, "c").is_err());
    }

    #[test]
    fn text_sizes_default_to_eleven_pixels() {
        let options = TreeRenderOptions::default();

        assert_eq!(options.axis_font_px(), 11.0);
        assert_eq!(options.legend_font_px(), 11.0);
    }

    #[test]
    fn text_sizes_use_the_configured_pixels() {
        let options = TreeRenderOptions {
            axis_font_size: Some(14.0),
            legend_font_size: Some(16.0),
            ..TreeRenderOptions::default()
        };

        assert_eq!(options.axis_font_px(), 14.0);
        assert_eq!(options.legend_font_px(), 16.0);
    }

    #[test]
    fn resolve_text_size_accepts_absent_and_positive_sizes() {
        assert_eq!(resolve_text_size_px(None, "axis_font_size"), Ok(None));
        assert_eq!(
            resolve_text_size_px(Some(12.5), "axis_font_size"),
            Ok(Some(12.5))
        );
    }

    #[test]
    fn resolve_text_size_rejects_zero_negative_and_non_finite_sizes() {
        for size in [0.0, -3.0, f64::NAN, f64::INFINITY] {
            let error = resolve_text_size_px(Some(size), "legend_font_size").unwrap_err();
            assert!(error.contains("legend_font_size"), "{error}");
        }
    }

    #[test]
    fn gridline_width_defaults_to_half_a_pixel_and_resolves_non_negative() {
        assert_eq!(TreeRenderOptions::default().gridline_width(), 0.5);
        assert_eq!(resolve_gridline_width_px(None), Ok(None));
        assert_eq!(resolve_gridline_width_px(Some(0.0)), Ok(Some(0.0)));
        assert_eq!(resolve_gridline_width_px(Some(2.0)), Ok(Some(2.0)));
        assert!(resolve_gridline_width_px(Some(-1.0)).is_err());
        assert!(resolve_gridline_width_px(Some(f64::NAN)).is_err());
    }

    #[test]
    fn text_scale_defaults_to_one_and_resolves_positive_values() {
        assert_eq!(TreeRenderOptions::default().text_ratio(), 1.0);
        assert_eq!(resolve_text_scale(None), Ok(None));
        assert_eq!(resolve_text_scale(Some(1.5)), Ok(Some(1.5)));
        assert!(resolve_text_scale(Some(0.0)).is_err());
        assert!(resolve_text_scale(Some(-2.0)).is_err());
        assert!(resolve_text_scale(Some(f64::INFINITY)).is_err());
    }

    #[test]
    fn leader_dasharray_accepts_lists_and_rejects_bad_entries() {
        assert_eq!(parse_leader_dasharray(None), Ok(None));
        assert_eq!(parse_leader_dasharray(Some(&json!(null))), Ok(None));
        assert_eq!(parse_leader_dasharray(Some(&json!([]))), Ok(Some(vec![])));
        assert_eq!(
            parse_leader_dasharray(Some(&json!([4, 1.5]))),
            Ok(Some(vec![4.0, 1.5]))
        );
        assert!(parse_leader_dasharray(Some(&json!("2 3"))).is_err());
        assert!(parse_leader_dasharray(Some(&json!([2, -1]))).is_err());
        assert!(parse_leader_dasharray(Some(&json!([0, 0]))).is_err());
    }

    #[test]
    fn line_thickness_defaults_to_one_and_resolves_non_negative() {
        assert_eq!(TreeRenderOptions::default().line_thickness(), 1.0);
        assert_eq!(resolve_line_thickness_px(None), Ok(None));
        assert_eq!(resolve_line_thickness_px(Some(0.0)), Ok(Some(0.0)));
        assert_eq!(resolve_line_thickness_px(Some(3.0)), Ok(Some(3.0)));
        assert!(resolve_line_thickness_px(Some(-1.0)).is_err());
        assert!(resolve_line_thickness_px(Some(f64::NAN)).is_err());
    }

    #[test]
    fn bool_options_parse_booleans_and_default_to_off() {
        assert_eq!(parse_bool_option("internal_labels", None), Ok(false));
        assert_eq!(
            parse_bool_option("internal_labels", Some(&serde_json::Value::Null)),
            Ok(false)
        );
        assert_eq!(
            parse_bool_option("internal_labels", Some(&serde_json::json!(true))),
            Ok(true)
        );
        assert!(parse_bool_option("internal_labels", Some(&serde_json::json!("yes"))).is_err());
    }

    #[test]
    fn internal_font_px_uses_tip_size_unless_set_and_follows_text_scale() {
        let tip_sized = TreeRenderOptions::default();
        assert_eq!(tip_sized.internal_font_px(10.0), 10.0);

        let scaled = TreeRenderOptions {
            internal_font_size: Some(14.0),
            text_scale: Some(0.5),
            ..TreeRenderOptions::default()
        };
        assert_eq!(scaled.internal_font_px(10.0), 7.0);
    }

    #[test]
    fn text_scale_multiplies_axis_and_legend_sizes() {
        let options = TreeRenderOptions {
            axis_font_size: Some(14.0),
            legend_font_size: Some(16.0),
            text_scale: Some(0.5),
            ..TreeRenderOptions::default()
        };

        assert_eq!(options.axis_font_px(), 7.0);
        assert_eq!(options.legend_font_px(), 8.0);
    }

    #[test]
    fn tip_font_px_scales_explicit_and_fitted_sizes() {
        let explicit = TreeRenderOptions {
            font_size: Some(10.0),
            text_scale: Some(2.0),
            ..TreeRenderOptions::default()
        };
        let fitted = TreeRenderOptions {
            text_scale: Some(2.0),
            ..TreeRenderOptions::default()
        };

        assert_eq!(explicit.tip_font_px(|| 99.0), 20.0);
        assert_eq!(fitted.tip_font_px(|| 6.0), 12.0);
    }

    #[test]
    fn explicit_lengths_accumulate_from_root() {
        let nodes = vec![
            node("root", None, None),
            node("a", Some("root"), Some(2.5)),
            node("b", Some("a"), Some(0.5)),
        ];

        let depths = cumulative_depths(&nodes).unwrap();

        assert_eq!(depths["root"], 0.0);
        assert_eq!(depths["a"], 2.5);
        assert_eq!(depths["b"], 3.0);
    }

    #[test]
    fn root_branch_length_is_not_counted() {
        let nodes = vec![node("root", None, Some(9.0)), node("a", Some("root"), None)];

        let depths = cumulative_depths(&nodes).unwrap();

        assert_eq!(depths["root"], 0.0);
        assert_eq!(depths["a"], 1.0);
    }

    #[test]
    fn negative_branch_length_is_error() {
        let nodes = vec![
            node("root", None, None),
            node("a", Some("root"), Some(-1.0)),
        ];

        let err = cumulative_depths(&nodes).unwrap_err();

        assert!(err.contains("'a'"), "unexpected error: {err}");
    }

    #[test]
    fn non_finite_branch_length_is_error() {
        for length in [f64::NAN, f64::INFINITY] {
            let nodes = vec![
                node("root", None, None),
                node("a", Some("root"), Some(length)),
            ];

            assert!(
                cumulative_depths(&nodes).is_err(),
                "length {length} was accepted"
            );
        }
    }

    #[test]
    fn unknown_parent_is_error() {
        let nodes = vec![node("a", Some("missing"), None)];

        let err = cumulative_depths(&nodes).unwrap_err();

        assert!(err.contains("missing"), "unexpected error: {err}");
    }

    #[test]
    fn cycle_is_error() {
        let nodes = vec![node("a", Some("b"), None), node("b", Some("a"), None)];

        let err = cumulative_depths(&nodes).unwrap_err();

        assert!(err.contains("cycle"), "unexpected error: {err}");
    }

    #[test]
    fn label_orientation_parses_known_values_and_rejects_others() {
        assert_eq!(LabelOrientation::parse(None), Ok(LabelOrientation::Flip));
        assert_eq!(
            LabelOrientation::parse(Some("flip")),
            Ok(LabelOrientation::Flip)
        );
        assert_eq!(
            LabelOrientation::parse(Some("continuous")),
            Ok(LabelOrientation::Continuous)
        );
        assert!(LabelOrientation::parse(Some("upside")).is_err());
    }

    #[test]
    fn font_size_is_absolute_or_scaled_to_shorter_side() {
        assert_eq!(resolve_font_size(None, None, 800.0, 600.0), Ok(None));
        assert_eq!(
            resolve_font_size(Some(7.0), None, 800.0, 600.0),
            Ok(Some(7.0))
        );
        assert_eq!(
            resolve_font_size(None, Some(0.02), 800.0, 600.0),
            Ok(Some(12.0))
        );
    }

    #[test]
    fn font_size_rejects_both_options_and_non_positive_values() {
        assert!(resolve_font_size(Some(7.0), Some(0.02), 800.0, 600.0).is_err());
        assert!(resolve_font_size(Some(0.0), None, 800.0, 600.0).is_err());
        assert!(resolve_font_size(None, Some(f64::NAN), 800.0, 600.0).is_err());
    }

    #[test]
    fn tip_alignment_parses_known_values_and_rejects_others() {
        assert_eq!(TipAlignment::parse(None), Ok(TipAlignment::None));
        assert_eq!(TipAlignment::parse(Some("none")), Ok(TipAlignment::None));
        assert_eq!(TipAlignment::parse(Some("tips")), Ok(TipAlignment::Tips));
        assert_eq!(
            TipAlignment::parse(Some("labels")),
            Ok(TipAlignment::Labels)
        );
        assert_eq!(
            TipAlignment::parse(Some("ultrametric")),
            Ok(TipAlignment::Ultrametric)
        );
        assert!(TipAlignment::parse(Some("sideways")).is_err());
    }

    #[test]
    fn tip_aligned_depths_ignore_branch_lengths_and_stretch_internal_nodes() {
        let nodes = vec![
            node("root", None, None),
            TreeLayoutNode {
                taxon_id: "a".to_string(),
                parent_id: Some("root".to_string()),
                branch_length: Some(5.0),
            },
            node("a1", Some("a"), Some(1.0)),
            node("b", Some("root"), Some(1.0)),
        ];

        let depths = tip_aligned_depths(&nodes).unwrap();

        assert_eq!(depths["root"], 0.0);
        assert_eq!(depths["a"], 1.0);
        assert_eq!(depths["a1"], 2.0);
        assert_eq!(depths["b"], 2.0);
    }

    #[test]
    fn tip_aligned_depths_reject_invalid_tree() {
        let nodes = vec![node("a", Some("missing"), None)];

        assert!(tip_aligned_depths(&nodes).is_err());
    }

    #[test]
    fn ultrametric_extends_only_terminal_branches() {
        let nodes = vec![
            node("root", None, None),
            node("a", Some("root"), Some(5.0)),
            node("a1", Some("a"), Some(1.0)),
            node("b", Some("root"), Some(1.0)),
        ];

        let depths = ultrametric_depths(&nodes).unwrap();

        assert_eq!(depths["root"], 0.0);
        assert_eq!(depths["a"], 5.0);
        assert_eq!(depths["a1"], 6.0);
        assert_eq!(depths["b"], 6.0);
    }

    #[test]
    fn ultrametric_depths_reject_invalid_tree() {
        let nodes = vec![node("a", Some("missing"), None)];

        assert!(ultrametric_depths(&nodes).is_err());
    }

    #[test]
    fn category_display_defaults_to_fill_on_ring_and_dot_elsewhere() {
        assert_eq!(
            CategoryDisplay::resolve(None, true),
            Ok(CategoryDisplay::Fill)
        );
        assert_eq!(
            CategoryDisplay::resolve(None, false),
            Ok(CategoryDisplay::Dot)
        );
    }

    #[test]
    fn category_display_accepts_modes_valid_for_the_layout() {
        assert_eq!(
            CategoryDisplay::resolve(Some("branch"), false),
            Ok(CategoryDisplay::Branch)
        );
        assert_eq!(
            CategoryDisplay::resolve(Some("box"), false),
            Ok(CategoryDisplay::Box)
        );
        assert_eq!(
            CategoryDisplay::resolve(Some("fill"), true),
            Ok(CategoryDisplay::Fill)
        );
    }

    #[test]
    fn category_display_rejects_modes_for_the_wrong_layout() {
        assert!(CategoryDisplay::resolve(Some("fill"), false).is_err());
        assert!(CategoryDisplay::resolve(Some("dot"), true).is_err());
        assert!(CategoryDisplay::resolve(Some("box"), true).is_err());
    }

    #[test]
    fn category_display_rejects_unknown_value() {
        let err = CategoryDisplay::resolve(Some("stripes"), false).unwrap_err();

        assert!(err.contains("stripes"), "unexpected error: {err}");
    }

    #[test]
    fn tip_label_width_accepts_zero_and_positive_and_rejects_others() {
        assert_eq!(resolve_tip_label_width(None), Ok(None));
        assert_eq!(resolve_tip_label_width(Some(0.0)), Ok(Some(0.0)));
        assert_eq!(resolve_tip_label_width(Some(120.0)), Ok(Some(120.0)));
        assert!(resolve_tip_label_width(Some(-1.0)).is_err());
        assert!(resolve_tip_label_width(Some(f64::NAN)).is_err());
        assert!(resolve_tip_label_width(Some(f64::INFINITY)).is_err());
    }

    #[test]
    fn label_cap_uses_explicit_width_or_share_of_extent() {
        assert_eq!(label_cap_px(Some(90.0), 800.0, AUTO_LABEL_SHARE), 90.0);
        assert_eq!(label_cap_px(None, 800.0, AUTO_LABEL_SHARE), 400.0);
        assert_eq!(label_cap_px(None, 800.0, POLAR_AUTO_LABEL_SHARE), 200.0);
    }

    #[test]
    fn label_band_is_zero_without_labels_and_pads_widest_label() {
        assert_eq!(label_band_px(0.0), 0.0);
        assert_eq!(label_band_px(100.0), 100.0 + LABEL_BAND_PAD_PX);
    }

    #[test]
    fn label_width_scales_with_characters_and_font_size() {
        let expected = 4.0 * GLYPH_WIDTH_EM * 10.0;
        assert!((label_width_px("abcd", 10.0) - expected).abs() < 1e-9);
    }

    #[test]
    fn truncate_label_keeps_short_labels_and_ellipsises_long_ones() {
        let font_px = 10.0;
        let room_px = 8.5 * GLYPH_WIDTH_EM * font_px;
        assert_eq!(
            truncate_label("Homo", room_px, font_px),
            Some("Homo".to_string())
        );
        assert_eq!(
            truncate_label("Homo sapiens sapiens", room_px, font_px),
            Some("Homo sa…".to_string())
        );
    }

    #[test]
    fn truncate_label_omits_labels_with_too_little_room() {
        assert_eq!(truncate_label("Homo", 0.0, 10.0), None);
        assert_eq!(
            truncate_label("Homo", 2.0 * GLYPH_WIDTH_EM * 10.0, 10.0),
            None
        );
    }

    #[test]
    fn options_with_zero_tip_label_width_hide_labels() {
        let hidden = TreeRenderOptions {
            tip_label_width: Some(0.0),
            ..TreeRenderOptions::default()
        };
        assert!(hidden.labels_hidden());
        assert!(!TreeRenderOptions::default().labels_hidden());
    }

    #[test]
    fn band_order_parses_label_and_value_orders_and_rejects_others() {
        assert_eq!(TipBandOrder::parse(None), Ok(TipBandOrder::LabelFirst));
        assert_eq!(
            TipBandOrder::parse(Some(&["label", "value"][..])),
            Ok(TipBandOrder::LabelFirst)
        );
        assert_eq!(
            TipBandOrder::parse(Some(&["value", "label"][..])),
            Ok(TipBandOrder::ValueFirst)
        );
        assert!(TipBandOrder::parse(Some(&["value"][..])).is_err());
        assert!(TipBandOrder::parse(Some(&["label", "label"][..])).is_err());
        assert!(TipBandOrder::parse(Some(&["label", "value", "track"][..])).is_err());
    }

    #[test]
    fn track_centre_radius_is_the_middle_of_each_track_from_the_leaf_ring() {
        let bands = TreeBands {
            bands: vec![
                Band {
                    kind: BandKind::Track,
                    px: 40.0,
                },
                Band {
                    kind: BandKind::Track,
                    px: 20.0,
                },
            ],
        };
        assert_eq!(bands.track_centre_radius(10.0, 0), 30.0);
        assert_eq!(bands.track_centre_radius(10.0, 1), 60.0);
        assert_eq!(bands.track_centre_radius(10.0, 2), 0.0);
    }

    #[test]
    fn offset_px_sums_only_the_bands_before_the_first_of_a_kind() {
        let bands = TreeBands {
            bands: vec![
                Band {
                    kind: BandKind::Value,
                    px: 30.0,
                },
                Band {
                    kind: BandKind::Axis,
                    px: 10.0,
                },
                Band {
                    kind: BandKind::Label,
                    px: 100.0,
                },
            ],
        };

        assert_eq!(bands.offset_px(BandKind::Value), 0.0);
        assert_eq!(bands.offset_px(BandKind::Label), 40.0);
        assert_eq!(TreeBands::default().offset_px(BandKind::Label), 0.0);
    }

    #[test]
    fn spans_give_each_track_its_own_offset_and_width() {
        let bands = TreeBands {
            bands: vec![
                Band {
                    kind: BandKind::Track,
                    px: 12.0,
                },
                Band {
                    kind: BandKind::Label,
                    px: 100.0,
                },
                Band {
                    kind: BandKind::Track,
                    px: 8.0,
                },
            ],
        };

        assert_eq!(
            bands.spans(BandKind::Track),
            vec![(0.0, 12.0), (112.0, 8.0)]
        );
        assert_eq!(bands.spans(BandKind::Value), Vec::new());
    }

    #[test]
    fn labels_join_column_when_aligned_or_values_come_first() {
        let value_first = TreeRenderOptions {
            band_order: TipBandOrder::ValueFirst,
            ..TreeRenderOptions::default()
        };

        assert!(!TreeRenderOptions::default().labels_in_column());
        assert!(TreeRenderOptions::with_alignment(TipAlignment::Labels).labels_in_column());
        assert!(value_first.labels_in_column());
    }

    proptest! {
        #[test]
        fn default_lengths_give_hop_depth(chain_length in 1usize..200) {
            let nodes: Vec<TreeLayoutNode> = (0..chain_length)
                .map(|index| TreeLayoutNode {
                    taxon_id: format!("t{index}"),
                    parent_id: index.checked_sub(1).map(|parent| format!("t{parent}")),
                    branch_length: None,
                })
                .collect();

            let depths = cumulative_depths(&nodes).unwrap();

            for (index, layout_node) in nodes.iter().enumerate() {
                prop_assert_eq!(depths[&layout_node.taxon_id], index as f64);
            }
        }
    }
}
