//! Tip value bars, whiskers, the color ramp, and gridlines for a tree's value band.
//!
//! A tip's value sets how far its bar extends into the value band, measured from the
//! band's inner edge. [`BandShape`] describes the band: a straight band for rectangular
//! trees, or a radial band for circular and ring trees. One mark builder serves both.

use std::f64::consts::{PI, TAU};

use serde_json::{json, Map, Value};

use super::plot_spec::AxisMeta;
use super::tree_category::{insert_layer, node_color};
use super::tree_dot::{band_centre, dot_mark, dot_row, max_radius_px, radius_px};
use super::tree_layout::{
    Band, BandKind, CollapsedValues, ErrorBarWidth, TipBandOrder, TreeBands, TreeRenderOptions,
    ValueDisplay,
};
use super::tree_ramp::{append_ramp_legend, ramp_scale, scale_fraction, RampColors};
use super::tree_theme::TreeTheme;
use super::tree_track::LabelSlot;

/// Gap between the tips and the first band beside them, in pixels.
const TIP_GAP_PX: f64 = 10.0;
/// Gap between the last value band and its axis tick labels, in pixels.
const AXIS_LABEL_GAP_PX: f64 = 10.0;
/// Share of the plot extent reserved for value bars and arcs.
const BAR_BAND_FRACTION: f64 = 0.2;
/// Share of the plot extent reserved for the color ramp.
const RAMP_BAND_FRACTION: f64 = 0.06;
const WHISKER_WIDTH_PX: f64 = 1.0;
/// Whisker end-cap half-length as a share of the bar thickness, with a floor of one pixel.
const CAP_FRACTION: f64 = 0.5;
const MIN_CAP_PX: f64 = 1.0;
/// Error bar width in pixels at or below which the whisker is a bare line with no caps.
const BARE_ERROR_BAR_PX: f64 = 1.0;
/// Dash pattern of gridlines under the `dash` style, in pixels.
const DASH_PATTERN_PX: [f64; 2] = [4.0, 3.0];
/// Gap between a straight band's tick labels and the end of its gridlines, in pixels.
pub(super) const TICK_OFFSET_PX: f64 = 3.0;
/// Average glyph width as a share of the font size, used to estimate tick label length.
const TICK_CHAR_WIDTH_FRACTION: f64 = 0.6;
/// Line height as a share of the font size, used to estimate the thickness of a tick label.
const TICK_LINE_HEIGHT_FRACTION: f64 = 1.2;
/// Share of the leaf spacing that a bar or tile fills.
const BAR_ROW_FILL: f64 = 0.6;
const MIN_BAR_PX: f64 = 1.0;
/// Shortest bar or arc, in pixels, that a value with any positive fraction draws.
const MIN_VISIBLE_BAR_PX: f64 = 2.0;
const MAX_BAR_PX: f64 = 10.0;
/// Largest sweep drawn as one arc; a full turn stops just short so SVG keeps the arc.
const MAX_ARC_SWEEP: f64 = TAU - 1e-4;
const DATA_GRID: &str = "valueGrid";
const DATA_SHADE: &str = "valueShade";
const DATA_BARS: &str = "valueBars";
const DATA_ARCS: &str = "valueArcs";
const DATA_DOTS: &str = "valueDots";
const DATA_TICKS: &str = "valueTicks";
/// Vega scale name of the legacy value ramp; value tracks append their index.
pub(super) const RAMP_SCALE: &str = "valueRamp";

/// Pixel width of the value band for `display` within a plot extent of `extent_px`.
pub(super) fn value_band_px(display: ValueDisplay, extent_px: f64) -> f64 {
    let share = match display {
        ValueDisplay::Bar | ValueDisplay::Arc | ValueDisplay::Dot => BAR_BAND_FRACTION,
        ValueDisplay::Ramp => RAMP_BAND_FRACTION,
        ValueDisplay::Off => 0.0,
    };
    extent_px * share
}

/// Angle in radians that `px` subtends on a ring of `leaf_radius`; zero for a non-positive radius.
fn angle_for_px(leaf_radius: f64, px: f64) -> f64 {
    if leaf_radius > 0.0 {
        px / leaf_radius
    } else {
        0.0
    }
}

/// Angle in radians that a radial gridline at `radius` runs past each end leaf.
///
/// It is `extend_px` of arc on the gridline's own ring, but no more than a quarter of the gap
/// left by `sweep`, so the gridline keeps a clear break and never wraps round to close a ring.
fn radial_grid_extension(sweep: f64, radius: f64, extend_px: f64) -> f64 {
    let gap = (TAU - sweep).max(0.0);
    angle_for_px(radius, extend_px).min(gap / 4.0)
}

/// Start angle and sweep of the radial arc at `radius` that a gridline or shaded area spans.
///
/// The arc runs past each end of the leaf sweep by [`radial_grid_extension`], and stays under a full turn.
fn extended_arc(start_angle: f64, sweep: f64, radius: f64, extend_px: f64) -> (f64, f64) {
    let extension = radial_grid_extension(sweep, radius, extend_px);
    (
        start_angle - extension,
        (sweep + 2.0 * extension).clamp(0.0, MAX_ARC_SWEEP),
    )
}

/// Whether `display` draws gridlines and tick labels; bars and arcs do. Dots and ramps draw no axis.
pub(super) fn shows_gridlines(display: ValueDisplay) -> bool {
    matches!(display, ValueDisplay::Bar | ValueDisplay::Arc)
}

/// How a value band draws its gridlines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum GridlineStyle {
    /// No gridlines. Tick labels still show.
    Off,
    /// Solid light grey lines.
    #[default]
    Solid,
    /// Dashed light grey lines.
    Dash,
    /// Light grey shading between the outermost gridlines, with white gridlines.
    Invert,
}

impl GridlineStyle {
    /// Read a `gridlines` key: `none`, `default`, `dash`, or `invert`. Absent means `default`.
    pub(super) fn parse(value: Option<&str>) -> Result<Self, String> {
        match value {
            None | Some("default") => Ok(Self::Solid),
            Some("none") => Ok(Self::Off),
            Some("dash") => Ok(Self::Dash),
            Some("invert") => Ok(Self::Invert),
            Some(other) => Err(format!(
                "gridlines must be \"none\", \"default\", \"dash\", or \"invert\", got {other}"
            )),
        }
    }
}

/// Which axis marks a value band draws: its gridline style, and whether tick labels show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AxisStyle {
    /// Style of the gridlines.
    pub(super) gridlines: GridlineStyle,
    /// Whether tick labels are drawn.
    pub(super) ticks: bool,
}

impl AxisStyle {
    /// Solid gridlines with tick labels, as every band draws when no style is set.
    pub(super) const DEFAULT: Self = Self {
        gridlines: GridlineStyle::Solid,
        ticks: true,
    };
}

/// Axis tick-label space beyond the value band, reserved only when gridlines are drawn.
///
/// The space is reserved when `options.reserve_axis_labels` is set and `value_drawn` is true.
/// Its height follows the axis font size.
fn axis_label_px(options: &TreeRenderOptions, value_drawn: bool) -> f64 {
    if value_drawn && options.reserve_axis_labels && shows_gridlines(options.value_display) {
        options.axis_font_px() + TICK_OFFSET_PX + AXIS_LABEL_GAP_PX
    } else {
        0.0
    }
}

/// Pixel length of the longest of `labels` set in `font_px`, estimated from glyph counts.
pub(super) fn longest_label_px<S: AsRef<str>>(labels: &[S], font_px: f64) -> f64 {
    labels
        .iter()
        .map(|label| label_len_px(label.as_ref(), font_px))
        .fold(0.0, f64::max)
}

/// Estimated length in pixels of `text` set in `font_px`.
fn label_len_px(text: &str, font_px: f64) -> f64 {
    text.chars().count() as f64 * TICK_CHAR_WIDTH_FRACTION * font_px
}

/// Pixel space for a tree's label, track, value, and axis bands.
///
/// `label_px` is the label space already fitted by the layout, and `track_px` holds the width
/// of each tip track in list order (empty when there are none). The value band is sized from
/// `extent_px` and reserved only when `value_drawn` is true. The tracks always sit immediately
/// before the value band. Bands run from the tips outward in `options.band_order`, and the
/// axis always follows the value band.
pub(super) fn tree_bands(
    label_px: f64,
    extent_px: f64,
    options: &TreeRenderOptions,
    value_drawn: bool,
    track_px: &[f64],
) -> TreeBands {
    let value_px = if value_drawn {
        value_band_px(options.value_display, extent_px)
    } else {
        0.0
    };
    let gap_px = options.track_gap();
    let value = Band {
        kind: BandKind::Value,
        px: value_px,
    };
    let axis = Band {
        kind: BandKind::Axis,
        px: axis_label_px(options, value_drawn),
    };
    let bands: Vec<Band> = match &options.label_slot {
        Some(slot) => label_slot_bands(slot, label_px, value, axis, track_px, gap_px),
        None => {
            let label = Band {
                kind: BandKind::Label,
                px: label_px,
            };
            let tracks = track_bands(track_px, gap_px);
            match options.band_order {
                TipBandOrder::LabelFirst => std::iter::once(label)
                    .chain(tracks)
                    .chain([value, axis])
                    .collect(),
                TipBandOrder::ValueFirst => {
                    tracks.into_iter().chain([value, axis, label]).collect()
                }
            }
        }
    };
    TreeBands {
        bands: with_tip_gap(bands),
    }
}

/// Bands for a tree with a label track, which replaces `band_order`.
///
/// From the tips outward: the tracks listed before the label, the value band, the label, the
/// tracks listed after it, and the axis last. The label takes `width_px` when set, otherwise
/// `label_px`.
fn label_slot_bands(
    slot: &LabelSlot,
    label_px: f64,
    value: Band,
    axis: Band,
    track_px: &[f64],
    gap_px: f64,
) -> Vec<Band> {
    let (before, after) = track_px.split_at(slot.tracks_before.min(track_px.len()));
    let label = Band {
        kind: BandKind::Label,
        px: slot.width_px.unwrap_or(label_px),
    };
    let group_gap = (!after.is_empty()).then_some(Band {
        kind: BandKind::TrackGap,
        px: gap_px,
    });
    track_bands(before, gap_px)
        .into_iter()
        .chain([value, label])
        .chain(group_gap)
        .chain(track_bands(after, gap_px))
        .chain([axis])
        .collect()
}

/// Insert the tip gap before the first band that holds space and is not a label.
///
/// The gap separates the tips from the first band beside them. When no such band has width,
/// nothing is inserted.
fn with_tip_gap(mut bands: Vec<Band>) -> Vec<Band> {
    let Some(index) = bands
        .iter()
        .position(|band| band.kind != BandKind::Label && band.px > 0.0)
    else {
        return bands;
    };
    bands.insert(
        index,
        Band {
            kind: BandKind::TipGap,
            px: TIP_GAP_PX,
        },
    );
    bands
}

/// One track band per width, with a gap band of `gap_px` before every track after the first.
fn track_bands(track_px: &[f64], gap_px: f64) -> Vec<Band> {
    track_px
        .iter()
        .enumerate()
        .flat_map(|(index, &px)| {
            let gap = (index > 0).then_some(Band {
                kind: BandKind::TrackGap,
                px: gap_px,
            });
            gap.into_iter().chain(std::iter::once(Band {
                kind: BandKind::Track,
                px,
            }))
        })
        .collect()
}

/// Thickness of a bar or tile for leaves spaced `row_px` apart.
///
/// Without `gap_px` the bar fills [`BAR_ROW_FILL`] of the spacing, clamped to the bar limits.
/// With `gap_px` the bar is the spacing less the gap, and is never thinner than one pixel.
pub(super) fn bar_thickness_px(row_px: f64, gap_px: Option<f64>) -> f64 {
    match gap_px {
        None => (row_px * BAR_ROW_FILL).clamp(MIN_BAR_PX, MAX_BAR_PX),
        Some(gap) => (row_px - gap).max(MIN_BAR_PX),
    }
}

/// Thickness of a collapsed tip's bar or arc, which fills its wedge slot `slot_px` wide.
///
/// Unlike [`bar_thickness_px`] there is no 10px cap without a gap, so the wider slot shows as a wider bar.
fn collapsed_bar_px(slot_px: f64, gap_px: Option<f64>) -> f64 {
    match gap_px {
        None => slot_px * BAR_ROW_FILL,
        Some(_) => bar_thickness_px(slot_px, gap_px),
    }
}

/// Map `value` to a fraction in `0.0..=1.0` of the axis domain, or `None` if it cannot be placed.
///
/// Values outside the domain are clamped to the nearest end. See [`scale_fraction`].
pub(super) fn value_fraction(value: f64, axis: &AxisMeta) -> Option<f64> {
    scale_fraction(value, &axis.scale, axis.domain)
}

/// Shape of a value band: where it starts and how it is laid out around the tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum BandShape {
    /// A straight band for rectangular trees. Offsets run rightward from `start_x`;
    /// tips sit on their own rows and the band spans `top..=bottom` vertically.
    Linear { start_x: f64, top: f64, bottom: f64 },
    /// A radial band for circular and ring trees. Offsets run outward from `start_radius`
    /// around `centre`; the band's grid arcs span `sweep` radians from `start_angle`.
    Radial {
        centre: (f64, f64),
        start_radius: f64,
        /// Radius of the leaf ring, where a thickness is an arc length and sets the angular width.
        leaf_radius: f64,
        start_angle: f64,
        sweep: f64,
    },
}

impl BandShape {
    /// Point at `offset` pixels along the band, on the line through `tip`.
    fn point(&self, tip: (f64, f64), offset: f64) -> (f64, f64) {
        match *self {
            Self::Linear { start_x, .. } => (start_x + offset, tip.1),
            Self::Radial {
                centre,
                start_radius,
                ..
            } => polar_point(centre, start_radius + offset, radial_angle(centre, tip)),
        }
    }

    /// Unit vector perpendicular to the band at `tip`, used for whisker caps.
    fn normal(&self, tip: (f64, f64)) -> (f64, f64) {
        match *self {
            Self::Linear { .. } => (0.0, 1.0),
            Self::Radial { centre, .. } => {
                let angle = radial_angle(centre, tip);
                (-angle.sin(), angle.cos())
            }
        }
    }

    /// SVG path of the gridline at `offset` pixels along the band.
    ///
    /// The line runs `extend_px` beyond each end leaf, so it reaches past the outermost bars or arcs.
    fn grid_path(&self, offset: f64, extend_px: f64) -> String {
        match *self {
            Self::Linear {
                start_x,
                top,
                bottom,
            } => segment(
                (start_x + offset, top - extend_px),
                (start_x + offset, bottom + extend_px),
            ),
            Self::Radial {
                centre,
                start_radius,
                start_angle,
                sweep,
                ..
            } => {
                let radius = start_radius + offset;
                let (from_angle, sweep) = extended_arc(start_angle, sweep, radius, extend_px);
                let from = polar_point(centre, radius, from_angle);
                let to = polar_point(centre, radius, from_angle + sweep);
                let large_arc = u8::from(sweep > PI);
                format!(
                    "M{:.2},{:.2}A{radius:.2},{radius:.2} 0 {large_arc} 1 {:.2},{:.2}",
                    from.0, from.1, to.0, to.1
                )
            }
        }
    }

    /// SVG path of the area between offsets `from` and `to` pixels along the band.
    ///
    /// The area reaches `extend_px` past each end leaf, so its ends meet the ends of the gridlines.
    fn area_path(&self, from: f64, to: f64, extend_px: f64) -> String {
        match *self {
            Self::Linear {
                start_x,
                top,
                bottom,
            } => {
                let (left, right) = (start_x + from, start_x + to);
                let (y_top, y_bottom) = (top - extend_px, bottom + extend_px);
                format!("M{left:.2},{y_top:.2}L{right:.2},{y_top:.2}L{right:.2},{y_bottom:.2}L{left:.2},{y_bottom:.2}Z")
            }
            Self::Radial {
                centre,
                start_radius,
                start_angle,
                sweep,
                ..
            } => {
                let (inner, outer) = (start_radius + from, start_radius + to);
                let (inner_from, inner_sweep) = extended_arc(start_angle, sweep, inner, extend_px);
                let (outer_from, outer_sweep) = extended_arc(start_angle, sweep, outer, extend_px);
                let inner_start = polar_point(centre, inner, inner_from);
                let inner_end = polar_point(centre, inner, inner_from + inner_sweep);
                let outer_start = polar_point(centre, outer, outer_from);
                let outer_end = polar_point(centre, outer, outer_from + outer_sweep);
                let outer_large = u8::from(outer_sweep > PI);
                let inner_large = u8::from(inner_sweep > PI);
                format!(
                    "M{:.2},{:.2}A{outer:.2},{outer:.2} 0 {outer_large} 1 {:.2},{:.2}L{:.2},{:.2}A{inner:.2},{inner:.2} 0 {inner_large} 0 {:.2},{:.2}Z",
                    outer_start.0,
                    outer_start.1,
                    outer_end.0,
                    outer_end.1,
                    inner_end.0,
                    inner_end.1,
                    inner_start.0,
                    inner_start.1,
                )
            }
        }
    }

    /// Anchor and text style for the tick label at `offset` pixels along the band.
    ///
    /// Labels hang past the end of their gridline and run parallel with it.
    ///
    /// A straight band's labels turn 90 degrees to run down from the gridline. A radial band's
    /// labels run along the arc's tangent, away from the leaves.
    fn tick_anchor(&self, offset: f64, extend_px: f64) -> TickAnchor {
        match *self {
            Self::Linear {
                start_x, bottom, ..
            } => TickAnchor {
                x: start_x + offset,
                y: bottom + extend_px + TICK_OFFSET_PX,
                angle: 90.0,
            },
            Self::Radial {
                centre,
                start_radius,
                start_angle,
                sweep,
                ..
            } => {
                let radius = start_radius + offset;
                let extension = radial_grid_extension(sweep, radius, extend_px);
                let angle = start_angle - extension - angle_for_px(radius, TICK_OFFSET_PX);
                let (x, y) = polar_point(centre, radius, angle);
                TickAnchor {
                    x,
                    y,
                    angle: angle.to_degrees() - 90.0,
                }
            }
        }
    }
}

/// Where a tick label is anchored, and the angle its text runs at.
#[derive(Debug, Clone, Copy, PartialEq)]
struct TickAnchor {
    x: f64,
    y: f64,
    /// Text angle in degrees, clockwise on screen; zero for an upright label.
    angle: f64,
}

impl TickAnchor {
    /// Text alignment, baseline, and angle in degrees that place the label from its anchor.
    fn text_style(self) -> (&'static str, &'static str, f64) {
        if self.angle == 0.0 {
            ("center", "bottom", 0.0)
        } else {
            ("left", "middle", self.angle)
        }
    }

    /// Box the label occupies, given its estimated `text_px` length and `font_px` size.
    ///
    /// The box is the bounding box of the rotated text, so it follows the label's angle.
    fn bounds(self, text_px: f64, font_px: f64) -> Bounds {
        let line_px = font_px * TICK_LINE_HEIGHT_FRACTION;
        if self.angle == 0.0 {
            return Bounds {
                left: self.x - text_px / 2.0,
                top: self.y - line_px,
                right: self.x + text_px / 2.0,
                bottom: self.y,
            };
        }
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let half_line = line_px / 2.0;
        let corners = [
            (0.0, -half_line),
            (text_px, -half_line),
            (0.0, half_line),
            (text_px, half_line),
        ]
        .map(|(along, across)| {
            (
                self.x + along * cos - across * sin,
                self.y + along * sin + across * cos,
            )
        });
        let xs = corners.map(|corner| corner.0);
        let ys = corners.map(|corner| corner.1);
        Bounds {
            left: xs.iter().copied().fold(f64::INFINITY, f64::min),
            top: ys.iter().copied().fold(f64::INFINITY, f64::min),
            right: xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            bottom: ys.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        }
    }
}

/// Axis-aligned box in pixels, used to test tick labels for overlap.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Bounds {
    /// Whether the boxes share any area; boxes that only touch do not overlap.
    fn overlaps(self, other: Bounds) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

/// A tick label and its anchor, before it is turned into a mark row.
#[derive(Debug, Clone, PartialEq)]
struct TickLabel {
    anchor: TickAnchor,
    text: String,
}

/// Order in which tick labels claim space: both ends first, then the internal ticks in axis order.
fn label_priority(count: usize) -> Vec<usize> {
    match count {
        0 => Vec::new(),
        1 => vec![0],
        _ => [0, count - 1].into_iter().chain(1..count - 1).collect(),
    }
}

/// Keep the labels that do not overlap a label kept earlier in [`label_priority`] order.
///
/// The kept labels stay in axis order. Ends are kept ahead of internal ticks, so a crowded
/// axis still shows its range.
fn fitting_labels(labels: Vec<TickLabel>, font_px: f64) -> Vec<TickLabel> {
    let bounds: Vec<Bounds> = labels
        .iter()
        .map(|label| {
            label
                .anchor
                .bounds(label_len_px(&label.text, font_px), font_px)
        })
        .collect();
    let mut kept = vec![false; labels.len()];
    let mut kept_bounds: Vec<Bounds> = Vec::new();
    for index in label_priority(labels.len()) {
        if kept_bounds
            .iter()
            .all(|other| !other.overlaps(bounds[index]))
        {
            kept[index] = true;
            kept_bounds.push(bounds[index]);
        }
    }
    labels
        .into_iter()
        .zip(kept)
        .filter_map(|(label, keep)| keep.then_some(label))
        .collect()
}

/// Angle in radians from `centre` to `point`, measured clockwise on screen.
fn radial_angle(centre: (f64, f64), point: (f64, f64)) -> f64 {
    (point.1 - centre.1).atan2(point.0 - centre.0)
}

/// Point at `radius` and `angle` (radians, clockwise on screen) around `centre`.
pub(super) fn polar_point(centre: (f64, f64), radius: f64, angle: f64) -> (f64, f64) {
    (
        centre.0 + radius * angle.cos(),
        centre.1 + radius * angle.sin(),
    )
}

/// SVG annular sector around `centre` from `inner` to `outer` radius, `half_angle` radians either side of `angle`.
fn sector_path(centre: (f64, f64), inner: f64, outer: f64, angle: f64, half_angle: f64) -> String {
    let (start, end) = (angle - half_angle, angle + half_angle);
    let at = |radius: f64, theta: f64| polar_point(centre, radius, theta);
    let (inner_start, inner_end) = (at(inner, start), at(inner, end));
    let (outer_start, outer_end) = (at(outer, start), at(outer, end));
    format!(
        "M{:.2},{:.2}L{:.2},{:.2}A{outer:.2},{outer:.2} 0 0 1 {:.2},{:.2}L{:.2},{:.2}A{inner:.2},{inner:.2} 0 0 0 {:.2},{:.2}Z",
        inner_start.0,
        inner_start.1,
        outer_start.0,
        outer_start.1,
        outer_end.0,
        outer_end.1,
        inner_end.0,
        inner_end.1,
        inner_start.0,
        inner_start.1,
    )
}

/// Geometry of the value band for one tree.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ValueBand {
    /// Where the band starts and how it is laid out.
    pub(super) shape: BandShape,
    /// Full pixel width of the band, including the gaps at either end.
    pub(super) band_px: f64,
    /// Thickness of a bar or ramp tile, measured across the band.
    pub(super) thickness_px: f64,
}

impl ValueBand {
    /// Point `offset_px` pixels into the band from the tip at `tip`, along the band's direction.
    pub(super) fn point_at(&self, tip: (f64, f64), offset_px: f64) -> (f64, f64) {
        self.shape.point(tip, offset_px)
    }

    /// Tip position at `fraction` (0.0 to 1.0) of the leaf span, on the leaf edge the band starts from.
    ///
    /// Linear bands run top to bottom across the leaf rows; radial bands sweep the leaf arc.
    pub(super) fn tip_at_fraction(&self, fraction: f64) -> (f64, f64) {
        match self.shape {
            BandShape::Linear {
                start_x,
                top,
                bottom,
            } => (start_x, top + fraction * (bottom - top)),
            BandShape::Radial {
                centre,
                leaf_radius,
                start_angle,
                sweep,
                ..
            } => polar_point(centre, leaf_radius, start_angle + sweep * fraction),
        }
    }

    /// Pixel length available for a full-scale value: the whole band, which starts at the tips.
    fn length_px(&self) -> f64 {
        self.band_px.max(0.0)
    }

    /// Whether the band is radial, where arcs can be drawn. A linear band draws bars instead.
    pub(super) fn is_radial(&self) -> bool {
        matches!(self.shape, BandShape::Radial { .. })
    }

    /// Clockwise angle in degrees from the centre to `tip`, or `None` on a linear band.
    pub(super) fn radial_degrees(&self, tip: (f64, f64)) -> Option<f64> {
        match self.shape {
            BandShape::Linear { .. } => None,
            BandShape::Radial { centre, .. } => Some(radial_angle(centre, tip).to_degrees()),
        }
    }

    /// Pixel offset from the band start for a fraction of the full-scale length.
    fn offset(&self, fraction: f64) -> f64 {
        fraction * self.length_px()
    }

    /// SVG segment along the band for `tip`, from `from` to `to` fractions of full scale.
    fn span_path(&self, tip: (f64, f64), from: f64, to: f64) -> String {
        segment(
            self.shape.point(tip, self.offset(from)),
            self.shape.point(tip, self.offset(to)),
        )
    }

    /// Half the angular width of a radial cell, from `thickness_px` measured on the leaf ring.
    ///
    /// A linear band has no angle, so it returns zero.
    fn half_angle(&self) -> f64 {
        match self.shape {
            BandShape::Radial { leaf_radius, .. } => {
                angle_for_px(leaf_radius, self.thickness_px / 2.0)
            }
            _ => 0.0,
        }
    }

    /// Distance in pixels that a gridline runs beyond its end bar, which is half a tick font.
    ///
    /// A linear band starts at the leaf centre, so its reach also covers half the bar. A radial
    /// band starts at the sector edge, so the bar is already inside its start angle.
    fn gridline_reach_px(&self, font_px: f64) -> f64 {
        match self.shape {
            BandShape::Linear { .. } => self.thickness_px / 2.0 + font_px / 2.0,
            BandShape::Radial { .. } => font_px / 2.0,
        }
    }

    /// SVG path of the track region at `tip` from `from_px` to `to_px` along the band.
    ///
    /// A linear region is a centre-line segment, stroked by [`Self::region_mark`]. A radial region
    /// is an annular sector `thickness_px` wide on the leaf ring, so neighbouring leaves meet with
    /// no gap when the thickness fills the leaf spacing.
    pub(super) fn region_path(&self, tip: (f64, f64), from_px: f64, to_px: f64) -> String {
        match self.shape {
            BandShape::Linear { .. } => {
                segment(self.shape.point(tip, from_px), self.shape.point(tip, to_px))
            }
            BandShape::Radial {
                centre,
                start_radius,
                ..
            } => sector_path(
                centre,
                start_radius + from_px,
                start_radius + to_px,
                radial_angle(centre, tip),
                self.half_angle(),
            ),
        }
    }

    /// Closed SVG outline of the region at `tip` from `from_px` to `to_px`, for an open box.
    ///
    /// A linear outline is a rectangle `thickness_px` wide around the centre-line segment. A
    /// radial outline is the annular sector itself, which is already closed.
    pub(super) fn outline_path(&self, tip: (f64, f64), from_px: f64, to_px: f64) -> String {
        match self.shape {
            BandShape::Linear { .. } => {
                let (nx, ny) = self.shape.normal(tip);
                let half = self.thickness_px / 2.0;
                let corners = [
                    (from_px, half),
                    (to_px, half),
                    (to_px, -half),
                    (from_px, -half),
                ]
                .map(|(along, side)| {
                    let (x, y) = self.shape.point(tip, along);
                    (x + nx * side, y + ny * side)
                });
                let [first, second, third, fourth] = corners;
                format!(
                    "M{:.2},{:.2}L{:.2},{:.2}L{:.2},{:.2}L{:.2},{:.2}Z",
                    first.0, first.1, second.0, second.1, third.0, third.1, fourth.0, fourth.1
                )
            }
            BandShape::Radial { .. } => self.region_path(tip, from_px, to_px),
        }
    }

    /// Mark that draws the rows of `data_name` made by [`Self::region_path`] in their `color`.
    pub(super) fn region_mark(&self, data_name: &str) -> Value {
        match self.shape {
            BandShape::Linear { .. } => path_mark(data_name),
            BandShape::Radial { .. } => fill_mark(data_name),
        }
    }

    /// SVG cap across the band at `fraction`, `half` pixels to either side.
    fn cap_path(&self, tip: (f64, f64), fraction: f64, half: f64) -> String {
        let (x, y) = self.shape.point(tip, self.offset(fraction));
        let (nx, ny) = self.shape.normal(tip);
        segment(
            (x - nx * half, y - ny * half),
            (x + nx * half, y + ny * half),
        )
    }

    /// SVG wedge at `tip` from the band start out to `fraction` of full scale.
    ///
    /// The wedge is `thickness_px` wide on the leaf ring. Returns `None` for a linear band.
    fn wedge_path(&self, tip: (f64, f64), fraction: f64) -> Option<String> {
        match self.shape {
            BandShape::Linear { .. } => None,
            BandShape::Radial { .. } => {
                Some(self.region_path(tip, self.offset(0.0), self.offset(fraction)))
            }
        }
    }
}

/// Vega data rows and marks for a tree's value band.
#[derive(Debug, Default, PartialEq)]
pub(super) struct ValueMarks {
    /// One row per gridline with `path`, `color`, and `width`.
    grid: Vec<Value>,
    /// One row per arc wedge with `path` and `color`, drawn beneath the bars.
    arcs: Vec<Value>,
    /// One row per bar, tile, or whisker with `path`, `color`, and `width`.
    bars: Vec<Value>,
    /// One row per dot with `x`, `y`, `size`, and `color`, drawn above the bars.
    dots: Vec<Value>,
    /// One row per tick label with `x`, `y`, `label`, `align`, `baseline`, and `angle`.
    ticks: Vec<Value>,
    /// Font size in pixels of the tick labels.
    tick_font_px: f64,
    /// Color of the tick labels.
    tick_color: String,
    /// Whether the gridlines are dashed.
    grid_dash: bool,
    /// One row per shaded area with `path` and `color`, drawn beneath the gridlines.
    shade: Vec<Value>,
}

impl ValueMarks {
    /// Add the shading and gridline layers behind the tree, then the arc, bar, and tick layers over it.
    ///
    /// `suffix` is appended to each Vega data name, so several value tracks can share a spec.
    pub(super) fn insert_into(self, spec: &mut Value, suffix: &str) {
        let shade = format!("{DATA_SHADE}{suffix}");
        let grid = format!("{DATA_GRID}{suffix}");
        let arcs = format!("{DATA_ARCS}{suffix}");
        let bars = format!("{DATA_BARS}{suffix}");
        let dots = format!("{DATA_DOTS}{suffix}");
        let ticks = format!("{DATA_TICKS}{suffix}");
        insert_layer(spec, &grid, self.grid, grid_mark(&grid, self.grid_dash), 0);
        if !self.shade.is_empty() {
            insert_layer(spec, &shade, self.shade, fill_mark(&shade), 0);
        }
        insert_layer(spec, &arcs, self.arcs, fill_mark(&arcs), usize::MAX);
        insert_layer(spec, &bars, self.bars, path_mark(&bars), usize::MAX);
        if !self.dots.is_empty() {
            insert_layer(spec, &dots, self.dots, dot_mark(&dots), usize::MAX);
        }
        insert_layer(
            spec,
            &ticks,
            self.ticks,
            tick_mark(&ticks, self.tick_font_px, &self.tick_color),
            usize::MAX,
        );
    }
}

/// Color of a value mark: the tip's category color, or `default_bar` for tips without one.
pub(super) fn category_bar_color<'a>(
    tree_nodes: &'a Map<String, Value>,
    default_bar: &'a str,
) -> impl Fn(&str) -> String + 'a {
    move |taxon_id| {
        node_color(tree_nodes, taxon_id)
            .unwrap_or(default_bar)
            .to_string()
    }
}

/// Build the value marks for `tips`, given as `(taxon_id, tip position)` pairs.
///
/// Tips without a numeric value for `axis.field` get no bar. `color_of` gives each tip's bar
/// color. Returns no marks when `options.value_display` is `Off` or the band has no room for a bar.
pub(super) fn value_marks(
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    axis: &AxisMeta,
    band: ValueBand,
    options: &TreeRenderOptions,
    color_of: impl Fn(&str) -> String,
) -> ValueMarks {
    value_marks_styled(
        tree_nodes,
        tips,
        axis,
        band,
        options,
        AxisStyle::DEFAULT,
        color_of,
    )
}

/// Build the value marks like [`value_marks`], drawing the axis marks that `axis_style` selects.
pub(super) fn value_marks_styled(
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    axis: &AxisMeta,
    band: ValueBand,
    options: &TreeRenderOptions,
    axis_style: AxisStyle,
    color_of: impl Fn(&str) -> String,
) -> ValueMarks {
    if options.value_display == ValueDisplay::Off || band.length_px() <= 0.0 {
        return ValueMarks::default();
    }
    let mut marks = axis_layers(axis, band, options, axis_style);
    for (taxon_id, tip) in tips {
        let color = color_of(taxon_id);
        let band = tip_band(band, taxon_id, options);
        let key = solid_key(tree_nodes, taxon_id, options);
        if options.value_display == ValueDisplay::Ramp {
            if let Some(fraction) = key_fraction(tree_nodes, taxon_id, axis, key) {
                marks
                    .bars
                    .push(tile_row(band, *tip, &options.ramp.color_at(fraction)));
            }
            continue;
        }
        let range = match options.collapsed_values {
            CollapsedValues::Range => collapsed_range(tree_nodes, taxon_id, axis),
            _ => None,
        };
        if let Some(range) = range {
            collapsed_range_marks(range, band, *tip, &color, options, &mut marks);
            if options.value_display != ValueDisplay::Dot
                && options.error_bar_width.draws_whiskers()
            {
                marks.bars.extend(whisker_row(
                    tree_nodes,
                    taxon_id,
                    axis,
                    band,
                    *tip,
                    options.error_bar_width,
                    &options.theme.whisker,
                ));
            }
            continue;
        }
        let Some(fraction) = key_fraction(tree_nodes, taxon_id, axis, key) else {
            continue;
        };
        push_value_mark(&mut marks, band, *tip, fraction, &color, options);
        if options.value_display != ValueDisplay::Dot && options.error_bar_width.draws_whiskers() {
            marks.bars.extend(whisker_row(
                tree_nodes,
                taxon_id,
                axis,
                band,
                *tip,
                options.error_bar_width,
                &options.theme.whisker,
            ));
        }
    }
    marks
}

/// The band for one tip: a collapsed tip's bar, arc, or tile takes its wedge slot less the band gap.
///
/// Dots keep the single-tip band so a collapsed dot never exceeds a single tip's dot.
fn tip_band(band: ValueBand, taxon_id: &str, options: &TreeRenderOptions) -> ValueBand {
    if options.value_display == ValueDisplay::Dot {
        return band;
    }
    slot_band(
        band,
        options.tip_slots.get(taxon_id).copied(),
        options.bar_gap_px,
    )
}

/// `band` with its thickness set to a collapsed tip's wedge slot `slot_px` less the gap, or `band` unchanged when `slot_px` is `None`.
pub(super) fn slot_band(band: ValueBand, slot_px: Option<f64>, gap_px: Option<f64>) -> ValueBand {
    match slot_px {
        Some(slot) => ValueBand {
            thickness_px: collapsed_bar_px(slot, gap_px),
            ..band
        },
        None => band,
    }
}

/// The value key whose fraction places a tip's solid mark: a collapsed tip follows `collapsed_values`, other tips show `display_value`.
fn solid_key(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    options: &TreeRenderOptions,
) -> &'static str {
    if !is_collapsed(tree_nodes, taxon_id) {
        return "display_value";
    }
    match options.collapsed_values {
        CollapsedValues::Min => "value_min",
        CollapsedValues::Max => "value_max",
        CollapsedValues::Midpoint | CollapsedValues::Range => "display_value",
    }
}

/// Fraction of full scale for the numeric `key` of `taxon_id`'s `axis` field.
fn key_fraction(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    axis: &AxisMeta,
    key: &str,
) -> Option<f64> {
    leaf_number(tree_nodes, taxon_id, &axis.field, key)
        .and_then(|value| value_fraction(value, axis))
}

/// Push the solid mark for one value at `fraction`: a dot, an arc on a radial band, or a bar.
fn push_value_mark(
    marks: &mut ValueMarks,
    band: ValueBand,
    tip: (f64, f64),
    fraction: f64,
    color: &str,
    options: &TreeRenderOptions,
) {
    match options.value_display {
        ValueDisplay::Dot => {
            let radius = radius_px(fraction, max_radius_px(band, options.dot_overlap()));
            marks
                .dots
                .push(dot_row(band_centre(band, tip), radius, color));
        }
        ValueDisplay::Arc if band.is_radial() => {
            marks
                .arcs
                .extend(arc_row(band, tip, visible_fraction(fraction, band), color));
        }
        _ => marks
            .bars
            .push(bar_row(band, tip, visible_fraction(fraction, band), color)),
    }
}

/// Opacity of a collapsed tip's range bar, about 35%.
const COLLAPSED_RANGE_ALPHA: u8 = 0x59;

/// Whether the node for `taxon_id` stands for a collapsed clade.
fn is_collapsed(tree_nodes: &Map<String, Value>, taxon_id: &str) -> bool {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get("collapsed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Fractions of full scale for the `value_min` and `value_max` of a collapsed tip, or `None` for other tips.
///
/// Count filters carry only `display_value`, so they return `None` and take the normal path.
fn collapsed_range(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    axis: &AxisMeta,
) -> Option<(f64, f64)> {
    if !is_collapsed(tree_nodes, taxon_id) {
        return None;
    }
    let fraction_of = |key: &str| {
        leaf_number(tree_nodes, taxon_id, &axis.field, key)
            .and_then(|value| value_fraction(value, axis))
    };
    fraction_of("value_min").zip(fraction_of("value_max"))
}

/// Marks for a collapsed tip over its `(low, high)` fraction range.
///
/// The translucent extent runs to `high` and the solid mark sits at `low`, drawn over it, so the
/// range shows as the faded part beyond the solid value. A dot pair puts the larger faded dot behind the core dot.
fn collapsed_range_marks(
    range: (f64, f64),
    band: ValueBand,
    tip: (f64, f64),
    color: &str,
    options: &TreeRenderOptions,
    marks: &mut ValueMarks,
) {
    let (low, high) = range;
    let faded = with_alpha(color, COLLAPSED_RANGE_ALPHA);
    push_value_mark(marks, band, tip, high, &faded, options);
    push_value_mark(marks, band, tip, low, color, options);
}
/// `color` as `#rrggbb` with `alpha` appended. Any explicit alpha in `color` is replaced.
/// Non-hex color names are returned unchanged.
fn with_alpha(color: &str, alpha: u8) -> String {
    match color.strip_prefix('#') {
        Some(hex) if matches!(hex.len(), 6 | 8) => format!("#{}{alpha:02x}", &hex[..6]),
        _ => color.to_string(),
    }
}

/// Numeric `key` (for example `display_value`, `min`, or `max`) of `field` on `taxon_id`.
pub(super) fn leaf_number(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    field: &str,
    key: &str,
) -> Option<f64> {
    tree_nodes
        .get(taxon_id)?
        .get("fields")?
        .get(field)?
        .get(key)?
        .as_f64()
}

/// Axis marks for a value band: gridlines and shading when the display draws them, and tick labels.
///
/// Empty when the display draws no axis. The `invert` shading covers the whole axis, so it needs no tips.
fn axis_layers(
    axis: &AxisMeta,
    band: ValueBand,
    options: &TreeRenderOptions,
    axis_style: AxisStyle,
) -> ValueMarks {
    if !shows_gridlines(options.value_display) {
        return ValueMarks::default();
    }
    let mut marks = axis_marks(axis, band, options, axis_style);
    if axis_style.gridlines == GridlineStyle::Invert {
        marks.shade = vec![shade_row(
            band,
            options.axis_font_px(),
            &options.theme.invert_shade,
        )];
    }
    marks
}

/// Gridline and tick-label marks for `axis` across `band`, with tick labels at the axis font size.
///
/// Used for value tracks and for stacked tracks. `axis_style` picks the gridline style and whether
/// tick labels show.
pub(super) fn axis_marks(
    axis: &AxisMeta,
    band: ValueBand,
    options: &TreeRenderOptions,
    axis_style: AxisStyle,
) -> ValueMarks {
    let font_px = options.axis_font_px();
    ValueMarks {
        grid: grid_rows(
            axis,
            band,
            font_px,
            axis_style.gridlines,
            options.gridline_width(),
            &options.theme,
        ),
        grid_dash: axis_style.gridlines == GridlineStyle::Dash,
        ticks: if axis_style.ticks {
            tick_rows(axis, band, font_px)
        } else {
            Vec::new()
        },
        tick_font_px: font_px,
        tick_color: options.theme.tick.clone(),
        ..ValueMarks::default()
    }
}

/// Shaded row for the `invert` style: the whole axis from its min to its max, out to the gridline ends.
fn shade_row(band: ValueBand, font_px: f64, color: &str) -> Value {
    json!({
        "path": band.shape.area_path(band.offset(0.0), band.offset(1.0), band.gridline_reach_px(font_px)),
        "color": color,
    })
}

/// Gridline rows for every tick value that can be placed on the axis; none when `style` is `Off`.
///
/// Each row is stroked `width_px` wide in the theme's gridline color.
fn grid_rows(
    axis: &AxisMeta,
    band: ValueBand,
    font_px: f64,
    style: GridlineStyle,
    width_px: f64,
    theme: &TreeTheme,
) -> Vec<Value> {
    if style == GridlineStyle::Off {
        return Vec::new();
    }
    let color = if style == GridlineStyle::Invert {
        theme.invert_grid.as_str()
    } else {
        theme.grid.as_str()
    };
    axis.tick_values
        .iter()
        .filter_map(|value| value_fraction(*value, axis))
        .map(|fraction| {
            json!({
                "path": band.shape.grid_path(band.offset(fraction), band.gridline_reach_px(font_px)),
                "color": color,
                "width": width_px,
            })
        })
        .collect()
}

/// Tick label rows that fit without overlapping; a tick without a matching label is skipped.
fn tick_rows(axis: &AxisMeta, band: ValueBand, font_px: f64) -> Vec<Value> {
    let labels: Vec<TickLabel> = axis
        .tick_values
        .iter()
        .zip(&axis.tick_labels)
        .filter_map(|(value, text)| {
            let fraction = value_fraction(*value, axis)?;
            let reach = band.gridline_reach_px(font_px);
            let anchor = band.shape.tick_anchor(band.offset(fraction), reach);
            Some(TickLabel {
                anchor,
                text: text.clone(),
            })
        })
        .collect();
    fitting_labels(labels, font_px)
        .into_iter()
        .map(tick_row)
        .collect()
}

/// Row for a tick label: its anchor, text, and the alignment, baseline, and angle that place it.
fn tick_row(label: TickLabel) -> Value {
    let (align, baseline, angle) = label.anchor.text_style();
    json!({
        "x": label.anchor.x,
        "y": label.anchor.y,
        "label": label.text,
        "align": align,
        "baseline": baseline,
        "angle": angle,
    })
}

/// Fraction of full scale that a bar or arc ends at, raised so a positive value is at least [`MIN_VISIBLE_BAR_PX`] long.
fn visible_fraction(fraction: f64, band: ValueBand) -> f64 {
    if fraction <= 0.0 {
        return fraction;
    }
    fraction.max((MIN_VISIBLE_BAR_PX / band.length_px()).min(1.0))
}

/// Bar row from the band start to `fraction` of full scale.
fn bar_row(band: ValueBand, tip: (f64, f64), fraction: f64, color: &str) -> Value {
    json!({
        "path": band.span_path(tip, 0.0, fraction),
        "color": color,
        "width": band.thickness_px,
    })
}

/// Arc wedge row from the band start to `fraction` of full scale; `None` for a linear band.
fn arc_row(band: ValueBand, tip: (f64, f64), fraction: f64, color: &str) -> Option<Value> {
    Some(json!({
        "path": band.wedge_path(tip, fraction)?,
        "color": color,
    }))
}

/// Color tile spanning the full band length at `tip`.
fn tile_row(band: ValueBand, tip: (f64, f64), color: &str) -> Value {
    json!({
        "path": band.span_path(tip, 0.0, 1.0),
        "color": color,
        "width": band.thickness_px,
    })
}

/// Whisker row from the tip's `min` to its `max`, with a cap at each end when `width` draws caps.
///
/// Returns `None` unless both bounds are numeric.
fn whisker_row(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    axis: &AxisMeta,
    band: ValueBand,
    tip: (f64, f64),
    width: ErrorBarWidth,
    color: &str,
) -> Option<Value> {
    let low = value_fraction(leaf_number(tree_nodes, taxon_id, &axis.field, "min")?, axis)?;
    let high = value_fraction(leaf_number(tree_nodes, taxon_id, &axis.field, "max")?, axis)?;
    let span = band.span_path(tip, low, high);
    let path = match cap_half_px(band, width) {
        Some(cap_half) => format!(
            "{}{}{}",
            span,
            band.cap_path(tip, low, cap_half),
            band.cap_path(tip, high, cap_half)
        ),
        None => span,
    };
    Some(json!({"path": path, "color": color, "width": WHISKER_WIDTH_PX}))
}

/// Half the length in pixels of each min and max cap, or `None` when the whisker has no caps.
///
/// The default `ErrorBarWidth::Bar` gives caps as tall as the bar, and a width of one pixel or less draws a bare line.
fn cap_half_px(band: ValueBand, width: ErrorBarWidth) -> Option<f64> {
    match width {
        ErrorBarWidth::Bar => Some((band.thickness_px * CAP_FRACTION).max(MIN_CAP_PX)),
        ErrorBarWidth::Px(px) if px > BARE_ERROR_BAR_PX => Some(px / 2.0),
        ErrorBarWidth::Px(_) => None,
    }
}

/// SVG `M`/`L` segment from `from` to `to`.
pub(super) fn segment(from: (f64, f64), to: (f64, f64)) -> String {
    format!("M{:.2},{:.2}L{:.2},{:.2}", from.0, from.1, to.0, to.1)
}

/// Path mark that strokes each row's `path` in its `color` and `width`.
pub(super) fn path_mark(data_name: &str) -> Value {
    json!({
        "type": "path",
        "from": {"data": data_name},
        "encode": {"enter": {
            "path": {"field": "path"},
            "stroke": {"field": "color"},
            "strokeWidth": {"field": "width"},
            "strokeCap": {"value": "butt"},
        }},
    })
}

/// Stroke mark for gridline rows, dashed when `dashed` is set.
fn grid_mark(data_name: &str, dashed: bool) -> Value {
    let mut mark = path_mark(data_name);
    if dashed {
        mark["encode"]["enter"]["strokeDash"] = json!({"value": DASH_PATTERN_PX});
    }
    mark
}

/// Filled path mark for each row's `path` in its `color`, with no stroke.
pub(super) fn fill_mark(data_name: &str) -> Value {
    json!({
        "type": "path",
        "from": {"data": data_name},
        "encode": {"enter": {
            "path": {"field": "path"},
            "fill": {"field": "color"},
        }},
    })
}

/// Add a sequential color scale named `scale_name` for the value ramp, and a legend titled with the axis label.
///
/// The scale follows `axis.scale` and `axis.domain`, colored by `ramp`. Scales without a
/// color ramp are skipped.
pub(super) fn add_ramp_legend(
    spec: &mut Value,
    axis: &AxisMeta,
    ramp: &RampColors,
    scale_name: &str,
) {
    let title = axis.label.clone().unwrap_or_else(|| axis.field.clone());
    if let Some(scale) = ramp_scale(scale_name, &axis.scale, axis.domain, ramp) {
        append_ramp_legend(spec, scale, json!(title));
    }
}

/// Text mark that draws each tick row's `label` at its anchor, from the rows named `data_name`.
fn tick_mark(data_name: &str, font_px: f64, color: &str) -> Value {
    json!({
        "type": "text",
        "from": {"data": data_name},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "text": {"field": "label"},
            "align": {"field": "align"},
            "baseline": {"field": "baseline"},
            "angle": {"field": "angle"},
            "fontSize": {"value": font_px},
            "fill": {"value": color},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::display::TickLabelPlacement;
    use crate::report::tree_layout::TipAlignment;

    /// Light theme colors that the tests compare against.
    const DEFAULT_BAR_COLOR: &str = "#4e79a7";
    const WHISKER_COLOR: &str = "#333333";
    const GRID_COLOR: &str = "#d0d0d0";
    const INVERT_GRID_COLOR: &str = "#ffffff";
    const INVERT_SHADE_COLOR: &str = "#eeeeee";

    fn axis(scale: &str, domain: [f64; 2]) -> AxisMeta {
        AxisMeta {
            field: "genome_size".to_string(),
            label: None,
            scale: scale.to_string(),
            domain,
            tick_values: vec![],
            tick_labels: vec![],
            value_type: "integer".to_string(),
            tick_label_placement: TickLabelPlacement::OnTick,
            tick_label_stride: 1,
            tick_label_max_length: None,
        }
    }

    fn tree(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    fn options(display: ValueDisplay, hide_error_bars: bool) -> TreeRenderOptions {
        TreeRenderOptions {
            alignment: TipAlignment::None,
            value_display: display,
            error_bar_width: if hide_error_bars {
                ErrorBarWidth::Px(0.0)
            } else {
                ErrorBarWidth::Bar
            },
            ..TreeRenderOptions::default()
        }
    }

    #[test]
    fn cap_half_px_follows_error_bar_width() {
        let band = linear_band();
        assert_eq!(cap_half_px(band, ErrorBarWidth::Bar), Some(3.0));
        assert_eq!(cap_half_px(band, ErrorBarWidth::Px(10.0)), Some(5.0));
        assert_eq!(cap_half_px(band, ErrorBarWidth::Px(1.0)), None);
        assert_eq!(cap_half_px(band, ErrorBarWidth::Px(0.0)), None);
    }

    #[test]
    fn grid_rows_stroke_at_the_configured_width() {
        let axis = AxisMeta {
            tick_values: vec![0.0, 50.0, 100.0],
            ..axis("linear", [0.0, 100.0])
        };

        let rows = grid_rows(
            &axis,
            linear_band(),
            11.0,
            GridlineStyle::Solid,
            2.0,
            &TreeTheme::light(),
        );

        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|row| row["width"] == 2.0), "{rows:?}");
    }

    #[test]
    fn grid_rows_default_width_comes_from_the_options() {
        let axis = AxisMeta {
            tick_values: vec![50.0],
            ..axis("linear", [0.0, 100.0])
        };
        let width = options(ValueDisplay::Bar, false).gridline_width();

        let rows = grid_rows(
            &axis,
            linear_band(),
            11.0,
            GridlineStyle::Solid,
            width,
            &TreeTheme::light(),
        );

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["width"], 0.5);
    }

    #[test]
    fn radial_degrees_is_clockwise_from_the_centre_and_none_on_linear_bands() {
        let radial = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 10.0,
                leaf_radius: 10.0,
                start_angle: 0.0,
                sweep: 1.0,
            },
            band_px: 5.0,
            thickness_px: 5.0,
        };
        let degrees = radial.radial_degrees((0.0, 10.0)).unwrap();
        assert!((degrees - 90.0).abs() < 1e-9, "{degrees}");
        assert_eq!(linear_band().radial_degrees((100.0, 0.0)), None);
    }

    #[test]
    fn collapsed_bar_takes_its_slot_while_dots_keep_the_single_tip_band() {
        let mut options = options(ValueDisplay::Bar, true);
        options.bar_gap_px = Some(2.0);
        options.tip_slots.insert("c".to_string(), 30.0);
        let bar = tip_band(linear_band(), "c", &options);
        assert_eq!(bar.thickness_px, collapsed_bar_px(30.0, Some(2.0)));
        options.bar_gap_px = None;
        let uncapped = tip_band(linear_band(), "c", &options);
        assert!(
            uncapped.thickness_px > MAX_BAR_PX,
            "{}",
            uncapped.thickness_px
        );
        options.value_display = ValueDisplay::Dot;
        let dot = tip_band(linear_band(), "c", &options);
        assert_eq!(dot.thickness_px, linear_band().thickness_px);
    }

    fn linear_band() -> ValueBand {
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

    #[test]
    fn bar_thickness_without_gap_keeps_the_default_fill() {
        assert_eq!(bar_thickness_px(10.0, None), 6.0);
        assert_eq!(bar_thickness_px(20.0, None), MAX_BAR_PX);
        assert_eq!(bar_thickness_px(1.0, None), MIN_BAR_PX);
    }

    #[test]
    fn bar_thickness_with_zero_gap_fills_the_row() {
        assert_eq!(bar_thickness_px(20.0, Some(0.0)), 20.0);
    }

    #[test]
    fn bar_thickness_with_gap_leaves_the_gap_between_rows() {
        assert_eq!(bar_thickness_px(20.0, Some(4.0)), 16.0);
    }

    #[test]
    fn bar_thickness_with_large_gap_floors_at_one_pixel() {
        assert_eq!(bar_thickness_px(20.0, Some(19.0)), MIN_BAR_PX);
        assert_eq!(bar_thickness_px(20.0, Some(25.0)), MIN_BAR_PX);
    }

    #[test]
    fn linear_fraction_is_proportional_within_domain() {
        let meta = axis("linear", [0.0, 100.0]);
        assert_eq!(value_fraction(50.0, &meta), Some(0.5));
    }

    #[test]
    fn fraction_clamps_values_outside_domain() {
        let meta = axis("linear", [0.0, 100.0]);
        assert_eq!(value_fraction(250.0, &meta), Some(1.0));
        assert_eq!(value_fraction(-5.0, &meta), Some(0.0));
    }

    #[test]
    fn log10_fraction_is_midpoint_of_decades() {
        let meta = axis("log10", [1.0, 100.0]);
        let fraction = value_fraction(10.0, &meta).unwrap();
        assert!((fraction - 0.5).abs() < 1e-12);
    }

    #[test]
    fn log_scale_rejects_non_positive_values() {
        let meta = axis("log10", [1.0, 100.0]);
        assert_eq!(value_fraction(0.0, &meta), None);
        assert_eq!(value_fraction(-3.0, &meta), None);
    }

    #[test]
    fn unknown_scale_and_non_finite_values_have_no_fraction() {
        assert_eq!(value_fraction(1.0, &axis("proportion", [0.0, 1.0])), None);
        assert_eq!(value_fraction(f64::NAN, &axis("linear", [0.0, 1.0])), None);
    }

    #[test]
    fn zero_width_domain_has_no_fraction() {
        assert_eq!(value_fraction(5.0, &axis("linear", [5.0, 5.0])), None);
    }

    #[test]
    fn value_band_is_zero_when_display_is_off() {
        assert_eq!(value_band_px(ValueDisplay::Off, 600.0), 0.0);
        assert_eq!(value_band_px(ValueDisplay::Bar, 600.0), 120.0);
        assert!(value_band_px(ValueDisplay::Ramp, 600.0) < 120.0);
    }

    #[test]
    fn bars_are_drawn_only_for_tips_with_numeric_values() {
        let nodes = tree(json!({
            "a": {"fields": {"genome_size": {"display_value": 50.0}}},
            "b": {"fields": {"genome_size": {"display_value": "2004-09-01"}}},
        }));
        let tips = [
            ("a", (100.0, 10.0)),
            ("b", (100.0, 30.0)),
            ("c", (100.0, 50.0)),
        ];
        let marks = value_marks(
            &nodes,
            &tips,
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Bar, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["width"], 6.0);
        assert_eq!(marks.bars[0]["color"], DEFAULT_BAR_COLOR);
    }

    #[test]
    fn bar_extends_from_band_start_in_proportion_to_value() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 100.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Bar, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        // Band length is 120; a full-scale value runs from the tip at x=100 to x=220.
        assert_eq!(marks.bars[0]["path"], "M100.00,10.00L220.00,10.00");
    }

    #[test]
    fn whiskers_are_added_only_when_bounds_present_and_not_hidden() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {
            "display_value": 50.0, "min": 20.0, "max": 80.0
        }}}}));
        let meta = axis("linear", [0.0, 100.0]);
        let shown = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Bar, false),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        let hidden = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Bar, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert_eq!(shown.bars.len(), 2);
        assert_eq!(hidden.bars.len(), 1);
        assert_eq!(shown.bars[1]["color"], WHISKER_COLOR);
    }

    #[test]
    fn ramp_mode_draws_full_length_tiles_colored_by_value_without_whiskers() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {
            "display_value": 100.0, "min": 20.0, "max": 80.0
        }}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Ramp, false),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["color"], "#08306b");
        assert_eq!(marks.bars[0]["path"], "M100.00,10.00L220.00,10.00");
    }

    #[test]
    fn display_off_produces_no_marks() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Off, false),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert_eq!(marks, ValueMarks::default());
    }

    #[test]
    fn gridlines_and_ticks_follow_tick_values() {
        let mut meta = axis("linear", [0.0, 100.0]);
        meta.tick_values = vec![0.0, 50.0, 100.0];
        meta.tick_labels = vec!["0".into(), "50".into(), "100".into()];
        let marks = value_marks(
            &tree(json!({})),
            &[],
            &meta,
            linear_band(),
            &options(ValueDisplay::Bar, false),
            category_bar_color(&tree(json!({})), DEFAULT_BAR_COLOR),
        );
        assert_eq!(marks.grid.len(), 3);
        assert_eq!(marks.ticks.len(), 3);
        assert_eq!(marks.ticks[1]["label"], "50");
        assert_eq!(marks.ticks[1]["baseline"], "middle");
        assert_eq!(marks.ticks[1]["angle"], 90.0);
    }

    fn styled_axis() -> AxisMeta {
        let mut meta = axis("linear", [0.0, 100.0]);
        meta.tick_values = vec![0.0, 50.0, 100.0];
        meta.tick_labels = vec!["0".into(), "50".into(), "100".into()];
        meta
    }

    fn styled_marks(style: AxisStyle) -> ValueMarks {
        value_marks_styled(
            &tree(json!({})),
            &[("a", (100.0, 10.0)), ("b", (100.0, 60.0))],
            &styled_axis(),
            linear_band(),
            &options(ValueDisplay::Bar, false),
            style,
            |_| DEFAULT_BAR_COLOR.to_string(),
        )
    }

    #[test]
    fn gridlines_none_draws_no_gridlines_but_keeps_ticks() {
        let marks = styled_marks(AxisStyle {
            gridlines: GridlineStyle::Off,
            ticks: true,
        });
        assert!(marks.grid.is_empty());
        assert!(marks.shade.is_empty());
        assert_eq!(marks.ticks.len(), 3);
    }

    #[test]
    fn gridlines_dash_sets_dashed_gridlines() {
        let marks = styled_marks(AxisStyle {
            gridlines: GridlineStyle::Dash,
            ticks: true,
        });
        assert_eq!(marks.grid.len(), 3);
        assert!(marks.grid_dash);
        assert_eq!(marks.grid[0]["color"], GRID_COLOR);
    }

    #[test]
    fn gridlines_invert_shades_axis_with_white_gridlines() {
        let marks = styled_marks(AxisStyle {
            gridlines: GridlineStyle::Invert,
            ticks: true,
        });
        assert!(marks
            .grid
            .iter()
            .all(|row| row["color"] == INVERT_GRID_COLOR));
        assert_eq!(marks.shade.len(), 1);
        assert_eq!(marks.shade[0]["color"], INVERT_SHADE_COLOR);
        assert!(!marks.grid_dash);
    }

    #[test]
    fn invert_shade_covers_axis_out_to_gridline_ends_on_linear_band() {
        let band = linear_band();
        let reach = band.gridline_reach_px(options(ValueDisplay::Bar, false).axis_font_px());
        let marks = styled_marks(AxisStyle {
            gridlines: GridlineStyle::Invert,
            ticks: true,
        });
        let expected = format!(
            "M100.00,{:.2}L220.00,{:.2}L220.00,{:.2}L100.00,{:.2}Z",
            -reach,
            -reach,
            200.0 + reach,
            200.0 + reach
        );
        assert_eq!(marks.shade[0]["path"], expected);
    }

    #[test]
    fn invert_shade_is_one_annular_area_on_radial_band() {
        let marks = value_marks_styled(
            &tree(json!({})),
            &[],
            &styled_axis(),
            radial_band(),
            &options(ValueDisplay::Arc, false),
            AxisStyle {
                gridlines: GridlineStyle::Invert,
                ticks: true,
            },
            |_| DEFAULT_BAR_COLOR.to_string(),
        );
        let path = marks.shade[0]["path"].as_str().unwrap();
        assert_eq!(marks.shade.len(), 1);
        assert!(path.starts_with('M') && path.ends_with('Z'));
        assert!(path.contains("A220.00,220.00") && path.contains("A100.00,100.00"));
    }

    #[test]
    fn ticks_off_hides_tick_labels_but_keeps_gridlines() {
        let marks = styled_marks(AxisStyle {
            gridlines: GridlineStyle::Solid,
            ticks: false,
        });
        assert!(marks.ticks.is_empty());
        assert_eq!(marks.grid.len(), 3);
    }

    #[test]
    fn gridlines_parse_reads_each_keyword_and_defaults_to_solid() {
        assert_eq!(GridlineStyle::parse(None), Ok(GridlineStyle::Solid));
        assert_eq!(
            GridlineStyle::parse(Some("default")),
            Ok(GridlineStyle::Solid)
        );
        assert_eq!(GridlineStyle::parse(Some("none")), Ok(GridlineStyle::Off));
        assert_eq!(GridlineStyle::parse(Some("dash")), Ok(GridlineStyle::Dash));
        assert_eq!(
            GridlineStyle::parse(Some("invert")),
            Ok(GridlineStyle::Invert)
        );
        assert!(GridlineStyle::parse(Some("wavy")).is_err());
    }

    /// Pixels the axis band takes at the default tick font: font, tick offset, and label gap.
    fn axis_band_px() -> f64 {
        TreeRenderOptions::default().axis_font_px() + TICK_OFFSET_PX + AXIS_LABEL_GAP_PX
    }

    #[test]
    fn angle_for_px_is_arc_length_over_leaf_radius() {
        assert!((angle_for_px(100.0, 3.0) - 0.03).abs() < 1e-12);
        assert_eq!(angle_for_px(0.0, 3.0), 0.0);
    }

    #[test]
    fn linear_gridline_runs_past_the_outer_bars_by_half_a_tick_font() {
        let band = linear_band();
        // Half the bar (3) plus half the tick font (5.5) past the leaves at 0 and 200.
        let reach = band.gridline_reach_px(11.0);
        assert_eq!(reach, 8.5);
        assert_eq!(
            band.shape.grid_path(0.0, reach),
            "M100.00,-8.50L100.00,208.50"
        );
    }

    #[test]
    fn linear_tick_labels_hang_below_the_gridline_and_run_parallel_to_it() {
        let band = linear_band();
        let anchor = band.shape.tick_anchor(0.0, band.gridline_reach_px(11.0));
        assert_eq!(
            anchor,
            TickAnchor {
                x: 100.0,
                y: 211.5,
                angle: 90.0,
            }
        );
        assert_eq!(anchor.text_style(), ("left", "middle", 90.0));
    }

    #[test]
    fn radial_gridline_widens_the_sweep_by_the_extension_at_both_ends() {
        let shape = BandShape::Radial {
            centre: (0.0, 0.0),
            start_radius: 100.0,
            leaf_radius: 100.0,
            start_angle: 0.0,
            sweep: 1.0,
        };
        // A 10 px extension on a 100 px leaf radius is 0.1 rad at each end, so the arc starts at -0.1 rad.
        let path = shape.grid_path(0.0, 10.0);
        assert!(
            path.starts_with("M99.50,-9.98A100.00,100.00 0 0 1 "),
            "unexpected path: {path}"
        );
    }

    #[test]
    fn radial_gridline_reach_is_half_a_tick_font_past_the_sector_edge() {
        let band = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 100.0,
                start_angle: 0.0,
                sweep: 1.0,
            },
            band_px: 100.0,
            thickness_px: 40.0,
        };
        // Only the tick font's half height, however thick the bar: the sector edge is the start angle.
        assert_eq!(band.gridline_reach_px(11.0), 5.5);
    }

    #[test]
    fn radial_extension_is_capped_at_a_quarter_of_the_gap() {
        let sweep = 336.0_f64.to_radians();
        let gap = TAU - sweep;
        assert!((radial_grid_extension(sweep, 100.0, 10.0) - 0.1).abs() < 1e-9);
        assert!((radial_grid_extension(sweep, 100.0, 1e6) - gap / 4.0).abs() < 1e-9);
        assert!(radial_grid_extension(TAU, 100.0, 1e6).abs() < 1e-9);
    }

    #[test]
    fn radial_extension_is_extend_px_of_arc_on_the_gridline_ring() {
        // An outer gridline at radius 200 needs half the angle of one at radius 100 for the same arc.
        let sweep = 1.0;
        let arc_px = radial_grid_extension(sweep, 200.0, 10.0) * 200.0;
        assert!((arc_px - 10.0).abs() < 1e-9);
    }

    #[test]
    fn radial_tick_labels_run_along_the_gridline_tangent() {
        let shape = BandShape::Radial {
            centre: (0.0, 0.0),
            start_radius: 100.0,
            leaf_radius: 100.0,
            start_angle: 0.0,
            sweep: 1.0,
        };
        // The label sits past the gridline's start end (0.1 rad) and a tick offset further on.
        let angle = -(0.1 + TICK_OFFSET_PX / 100.0);
        let anchor = shape.tick_anchor(0.0, 10.0);
        let (x, y) = polar_point((0.0, 0.0), 100.0, angle);
        assert!((anchor.x - x).abs() < 1e-9);
        assert!((anchor.y - y).abs() < 1e-9);
        // Text runs away from the leaves, which is the decreasing-angle direction.
        assert!((anchor.angle - (angle.to_degrees() - 90.0)).abs() < 1e-9);
        assert_eq!(anchor.text_style().0, "left");
    }

    #[test]
    fn label_priority_keeps_the_ends_before_internal_ticks() {
        assert_eq!(label_priority(0), Vec::<usize>::new());
        assert_eq!(label_priority(1), vec![0]);
        assert_eq!(label_priority(5), vec![0, 4, 1, 2, 3]);
    }

    fn rotated_label(text: &str, x: f64) -> TickLabel {
        TickLabel {
            anchor: TickAnchor {
                x,
                y: 0.0,
                angle: 90.0,
            },
            text: text.to_string(),
        }
    }

    #[test]
    fn fitting_labels_drops_internal_labels_that_would_overlap() {
        // At 10 px font, a rotated label is 12 px wide, so labels 10 px apart collide.
        let labels = (0..5)
            .map(|index| rotated_label(&index.to_string(), 10.0 * index as f64))
            .collect();
        let kept: Vec<String> = fitting_labels(labels, 10.0)
            .into_iter()
            .map(|label| label.text)
            .collect();
        assert_eq!(kept, vec!["0", "2", "4"]);
    }

    #[test]
    fn tick_bounds_run_along_the_label_direction() {
        let rotated = TickAnchor {
            x: 50.0,
            y: 100.0,
            angle: 90.0,
        }
        .bounds(30.0, 10.0);
        assert_eq!(
            rotated,
            Bounds {
                left: 44.0,
                top: 100.0,
                right: 56.0,
                bottom: 130.0,
            }
        );
        let upright = TickAnchor {
            x: 50.0,
            y: 100.0,
            angle: 0.0,
        }
        .bounds(30.0, 10.0);
        assert_eq!(
            upright,
            Bounds {
                left: 35.0,
                top: 88.0,
                right: 65.0,
                bottom: 100.0,
            }
        );
    }

    #[test]
    fn longest_label_px_estimates_from_the_longest_label() {
        assert!((longest_label_px(&["0", "1000"], 10.0) - 24.0).abs() < 1e-9);
        assert_eq!(longest_label_px::<&str>(&[], 10.0), 0.0);
    }

    #[test]
    fn radial_band_bars_point_outward_from_start_radius() {
        let band = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 100.0,
                start_angle: 0.0,
                sweep: TAU,
            },
            band_px: 120.0,
            thickness_px: 4.0,
        };
        // A tip at angle 0 on the x axis: the bar runs along x from radius 100 to 220.
        let path = band.span_path((150.0, 0.0), 0.0, 1.0);
        assert_eq!(path, "M100.00,0.00L220.00,0.00");
    }

    #[test]
    fn full_turn_grid_arc_stops_short_of_closing() {
        let shape = BandShape::Radial {
            centre: (0.0, 0.0),
            start_radius: 100.0,
            leaf_radius: 100.0,
            start_angle: 0.0,
            sweep: TAU,
        };
        let path = shape.grid_path(0.0, 0.0);
        assert!(path.contains(" 0 1 "), "expected large-arc flag 1: {path}");
        assert!(path.starts_with("M100.00,0.00A100.00,100.00 0 1 1 "));
    }

    #[test]
    fn insert_into_adds_layers_to_spec() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let mut meta = axis("linear", [0.0, 100.0]);
        meta.tick_values = vec![50.0];
        meta.tick_labels = vec!["50".into()];
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Bar, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        let mut spec = json!({"data": [], "marks": [{"type": "symbol"}]});
        marks.insert_into(&mut spec, "");
        let names: Vec<&str> = spec["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|data| data["name"].as_str())
            .collect();
        assert_eq!(names, vec![DATA_GRID, DATA_ARCS, DATA_BARS, DATA_TICKS]);
        let marks_list = spec["marks"].as_array().unwrap();
        assert_eq!(marks_list.len(), 5);
        assert_eq!(marks_list[0]["type"], "path");
        assert_eq!(marks_list[4]["type"], "text");
    }

    #[test]
    fn radial_half_angle_is_thickness_over_leaf_radius() {
        let band = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 200.0,
                start_angle: 0.0,
                sweep: TAU,
            },
            band_px: 120.0,
            thickness_px: 50.0,
        };
        assert!((band.half_angle() - 0.125).abs() < 1e-12);
    }

    #[test]
    fn radial_cells_of_adjacent_leaves_meet_when_thickness_fills_the_spacing() {
        // Leaves 0.1 radians apart on a leaf ring of radius 200 are 20 px apart.
        let band = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 200.0,
                start_angle: 0.0,
                sweep: TAU,
            },
            band_px: 120.0,
            thickness_px: 20.0,
        };
        assert!((2.0 * band.half_angle() - 0.1).abs() < 1e-12);
    }

    #[test]
    fn radial_region_is_a_closed_sector_on_the_band() {
        let path = radial_band().region_path((0.0, 200.0), 0.0, 120.0);
        assert!(path.starts_with('M'));
        assert!(path.ends_with('Z'));
        assert_eq!(path.matches('A').count(), 2);
    }

    #[test]
    fn linear_region_is_the_centre_line_segment() {
        let path = linear_band().region_path((100.0, 10.0), 4.0, 116.0);
        assert_eq!(path, "M104.00,10.00L216.00,10.00");
    }

    #[test]
    fn region_mark_fills_radial_rows_and_strokes_linear_rows() {
        let radial = radial_band().region_mark("rows");
        assert!(radial["encode"]["enter"]["fill"].is_object());
        assert!(radial["encode"]["enter"]["stroke"].is_null());
        let linear = linear_band().region_mark("rows");
        assert!(linear["encode"]["enter"]["stroke"].is_object());
    }

    fn radial_band() -> ValueBand {
        ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                leaf_radius: 100.0,
                start_angle: 0.0,
                sweep: TAU,
            },
            band_px: 120.0,
            thickness_px: 4.0,
        }
    }

    #[test]
    fn value_display_parses_arc_and_rejects_unknown_values() {
        assert_eq!(ValueDisplay::parse(Some("arc")), Ok(ValueDisplay::Arc));
        assert!(ValueDisplay::parse(Some("pie")).is_err());
    }

    #[test]
    fn arc_display_draws_wedges_instead_of_bars_on_radial_band() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 100.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (150.0, 0.0))],
            &axis("linear", [0.0, 100.0]),
            radial_band(),
            &options(ValueDisplay::Arc, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert_eq!(marks.arcs.len(), 1);
        assert!(marks.bars.is_empty());
        assert!(marks.arcs[0]["path"].as_str().unwrap().contains('A'));
    }

    #[test]
    fn arc_display_falls_back_to_bars_on_linear_band() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Arc, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert!(marks.arcs.is_empty());
        assert_eq!(marks.bars.len(), 1);
    }

    #[test]
    fn tip_gap_follows_the_labels_and_precedes_the_first_drawn_band() {
        let bands = with_tip_gap(vec![
            Band {
                kind: BandKind::Label,
                px: 30.0,
            },
            Band {
                kind: BandKind::Track,
                px: 12.0,
            },
        ]);
        let kinds: Vec<BandKind> = bands.iter().map(|band| band.kind).collect();
        assert_eq!(kinds, [BandKind::Label, BandKind::TipGap, BandKind::Track]);
        assert_eq!(bands[1].px, TIP_GAP_PX);
    }

    #[test]
    fn tip_gap_is_not_added_when_no_band_has_width() {
        let bands = vec![
            Band {
                kind: BandKind::Label,
                px: 30.0,
            },
            Band {
                kind: BandKind::Track,
                px: 0.0,
            },
        ];
        assert_eq!(with_tip_gap(bands.clone()), bands);
    }

    #[test]
    fn track_bands_put_a_gap_before_every_track_after_the_first() {
        let bands = track_bands(&[12.0, 8.0, 6.0], 5.0);
        let kinds: Vec<BandKind> = bands.iter().map(|band| band.kind).collect();
        assert_eq!(
            kinds,
            [
                BandKind::Track,
                BandKind::TrackGap,
                BandKind::Track,
                BandKind::TrackGap,
                BandKind::Track
            ]
        );
        assert_eq!(bands[1].px, 5.0);
        assert!(track_bands(&[], 5.0).is_empty());
    }

    #[test]
    fn wedge_path_is_none_on_linear_band() {
        assert!(linear_band().wedge_path((100.0, 10.0), 0.5).is_none());
    }

    #[test]
    fn dot_display_draws_no_axis() {
        let meta = {
            let mut meta = axis("linear", [0.0, 100.0]);
            meta.tick_values = vec![0.0, 50.0, 100.0];
            meta.tick_labels = vec!["0".into(), "50".into(), "100".into()];
            meta
        };
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Dot, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert!(marks.grid.is_empty());
        assert!(marks.ticks.is_empty());
    }

    #[test]
    fn collapsed_tip_draws_translucent_extent_behind_solid_min_bar() {
        let nodes = tree(json!({"a": {
            "collapsed": true,
            "fields": {"genome_size": {"value_min": 10.0, "value_max": 90.0, "min": 5.0, "max": 95.0, "display_value": 50.0}}
        }}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Bar, true),
            |_| "#336699".to_string(),
        );
        assert_eq!(marks.bars.len(), 2);
        assert_eq!(marks.bars[0]["color"], "#33669959");
        assert_eq!(marks.bars[1]["color"], "#336699");
        assert!(marks.dots.is_empty());
    }

    #[test]
    fn collapsed_tip_dot_pair_draws_larger_faded_dot_behind_core() {
        let nodes = tree(json!({"a": {
            "collapsed": true,
            "fields": {"genome_size": {"value_min": 10.0, "value_max": 90.0, "min": 5.0, "max": 95.0, "display_value": 50.0}}
        }}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Dot, true),
            |_| "#336699".to_string(),
        );
        assert_eq!(marks.dots.len(), 2);
        assert_eq!(marks.dots[0]["color"], "#33669959");
        assert_eq!(marks.dots[1]["color"], "#336699");
        assert!(marks.bars.is_empty());
    }

    #[test]
    fn collapsed_count_without_range_uses_normal_bar() {
        let nodes = tree(json!({"a": {
            "collapsed": true,
            "fields": {"genome_size": {"display_value": 50.0}}
        }}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Bar, true),
            |_| "#336699".to_string(),
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["color"], "#336699");
    }

    #[test]
    fn uncollapsed_tip_keeps_solid_bar_and_no_range() {
        let nodes = tree(json!({"a": {
            "fields": {"genome_size": {"min": 10.0, "max": 90.0, "display_value": 50.0}}
        }}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Bar, true),
            |_| "#336699".to_string(),
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["color"], "#336699");
        assert!(marks.dots.is_empty());
    }

    #[test]
    fn with_alpha_appends_only_to_six_digit_hex() {
        assert_eq!(with_alpha("#336699", 0x59), "#33669959");
        assert_eq!(with_alpha("red", 0x59), "red");
        assert_eq!(with_alpha("#336699cc", 0x59), "#33669959");
    }

    #[test]
    fn ramp_display_has_no_gridlines_or_ticks() {
        let mut meta = axis("linear", [0.0, 100.0]);
        meta.tick_values = vec![0.0, 100.0];
        meta.tick_labels = vec!["0".into(), "100".into()];
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Ramp, true),
            category_bar_color(&nodes, DEFAULT_BAR_COLOR),
        );
        assert!(marks.grid.is_empty());
        assert!(marks.ticks.is_empty());
        assert_eq!(marks.bars.len(), 1);
    }

    #[test]
    fn gridlines_follow_bar_and_arc_only() {
        assert!(shows_gridlines(ValueDisplay::Bar));
        assert!(shows_gridlines(ValueDisplay::Arc));
        assert!(!shows_gridlines(ValueDisplay::Dot));
        assert!(!shows_gridlines(ValueDisplay::Ramp));
        assert!(!shows_gridlines(ValueDisplay::Off));
    }

    #[test]
    fn axis_labels_reserved_only_when_requested_and_gridlines_drawn() {
        let reserving = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            reserve_axis_labels: true,
            ..TreeRenderOptions::default()
        };
        assert_eq!(axis_label_px(&reserving, true), axis_band_px());
        assert_eq!(axis_label_px(&reserving, false), 0.0);
        let ramp = TreeRenderOptions {
            value_display: ValueDisplay::Ramp,
            ..reserving.clone()
        };
        assert_eq!(axis_label_px(&ramp, true), 0.0);
        let not_reserved = TreeRenderOptions {
            reserve_axis_labels: false,
            ..reserving
        };
        assert_eq!(axis_label_px(&not_reserved, true), 0.0);
    }

    #[test]
    fn tree_bands_reserve_axis_space_beyond_value_band() {
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            reserve_axis_labels: true,
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0]);
        let kinds: Vec<BandKind> = bands.bands.iter().map(|band| band.kind).collect();
        assert_eq!(
            kinds,
            [
                BandKind::Label,
                BandKind::TipGap,
                BandKind::Track,
                BandKind::Value,
                BandKind::Axis
            ]
        );
        assert_eq!(bands.px(BandKind::Label), 30.0);
        assert_eq!(
            bands.px(BandKind::Value),
            value_band_px(ValueDisplay::Bar, 600.0)
        );
        assert_eq!(bands.px(BandKind::Axis), axis_band_px());
    }

    #[test]
    fn tree_bands_value_first_puts_value_and_axis_before_label() {
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            reserve_axis_labels: true,
            band_order: TipBandOrder::ValueFirst,
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0]);
        let kinds: Vec<BandKind> = bands.bands.iter().map(|band| band.kind).collect();
        assert_eq!(
            kinds,
            [
                BandKind::TipGap,
                BandKind::Track,
                BandKind::Value,
                BandKind::Axis,
                BandKind::Label
            ]
        );
        assert_eq!(
            bands.offset_px(BandKind::Label),
            TIP_GAP_PX + bands.px(BandKind::Track) + bands.px(BandKind::Value) + axis_band_px()
        );
    }

    #[test]
    fn label_slot_sits_after_tracks_before_it_and_before_the_rest() {
        let slot = LabelSlot {
            tracks_before: 1,
            width_px: Some(40.0),
            align: None,
            font_size_px: None,
            tip_color_by: None,
        };
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            reserve_axis_labels: true,
            label_slot: Some(slot),
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0, 8.0]);
        let kinds: Vec<BandKind> = bands
            .bands
            .iter()
            .map(|band| band.kind)
            .filter(|kind| {
                matches!(
                    kind,
                    BandKind::Track | BandKind::Value | BandKind::Label | BandKind::Axis
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                BandKind::Track,
                BandKind::Value,
                BandKind::Label,
                BandKind::Track,
                BandKind::Axis
            ]
        );
        assert_eq!(bands.px(BandKind::Label), 40.0);
    }

    #[test]
    fn track_band_sits_between_labels_and_value_band() {
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0]);
        let kinds: Vec<BandKind> = bands.bands.iter().map(|band| band.kind).collect();
        assert_eq!(
            kinds,
            [
                BandKind::Label,
                BandKind::TipGap,
                BandKind::Track,
                BandKind::Value,
                BandKind::Axis
            ]
        );
        assert_eq!(bands.px(BandKind::Track), 12.0);
        assert_eq!(bands.offset_px(BandKind::Track), 30.0 + TIP_GAP_PX);
        assert_eq!(bands.offset_px(BandKind::Value), 42.0 + TIP_GAP_PX);
    }

    #[test]
    fn track_band_sits_before_value_band_when_value_first() {
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            band_order: TipBandOrder::ValueFirst,
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0]);
        let kinds: Vec<BandKind> = bands.bands.iter().map(|band| band.kind).collect();
        assert_eq!(
            kinds,
            [
                BandKind::TipGap,
                BandKind::Track,
                BandKind::Value,
                BandKind::Axis,
                BandKind::Label
            ]
        );
        assert_eq!(bands.offset_px(BandKind::Track), TIP_GAP_PX);
        assert_eq!(bands.offset_px(BandKind::Value), TIP_GAP_PX + 12.0);
    }

    #[test]
    fn gap_separates_adjacent_tracks_only() {
        let options = TreeRenderOptions::default();
        let gap = options.track_gap();
        let bands = tree_bands(0.0, 600.0, &options, false, &[12.0, 8.0]);
        assert_eq!(bands.px(BandKind::TrackGap), gap);
        assert_eq!(
            bands.spans(BandKind::Track),
            vec![(TIP_GAP_PX, 12.0), (TIP_GAP_PX + 12.0 + gap, 8.0)]
        );
        let single = tree_bands(0.0, 600.0, &options, false, &[12.0]);
        assert_eq!(single.px(BandKind::TrackGap), 0.0);
    }

    #[test]
    fn total_px_sums_every_band() {
        let options = TreeRenderOptions {
            value_display: ValueDisplay::Bar,
            ..TreeRenderOptions::default()
        };
        let bands = tree_bands(30.0, 600.0, &options, true, &[12.0]);
        let summed: f64 = bands.bands.iter().map(|band| band.px).sum();
        assert_eq!(bands.total_px(), summed);
        assert!(bands.total_px() >= 42.0);
    }

    #[test]
    fn px_is_zero_for_absent_band_kind() {
        let bands = TreeBands {
            bands: vec![Band {
                kind: BandKind::Label,
                px: 12.0,
            }],
        };
        assert_eq!(bands.px(BandKind::Label), 12.0);
        assert_eq!(bands.px(BandKind::Value), 0.0);
    }

    #[test]
    fn ramp_legend_adds_scale_and_legend_for_numeric_axes() {
        let mut spec = json!({"scales": [], "legends": []});
        add_ramp_legend(
            &mut spec,
            &axis("log10", [1.0, 100.0]),
            &RampColors::default(),
            RAMP_SCALE,
        );
        assert_eq!(spec["scales"][0]["name"], RAMP_SCALE);
        assert_eq!(spec["scales"][0]["type"], "log");
        assert_eq!(spec["legends"][0]["fill"], RAMP_SCALE);
    }

    #[test]
    fn ramp_legend_skipped_for_proportion_axis() {
        let mut spec = json!({"scales": [], "legends": []});
        add_ramp_legend(
            &mut spec,
            &axis("proportion", [0.0, 1.0]),
            &RampColors::default(),
            RAMP_SCALE,
        );
        assert!(spec["scales"].as_array().unwrap().is_empty());
        assert!(spec["legends"].as_array().unwrap().is_empty());
    }
}
