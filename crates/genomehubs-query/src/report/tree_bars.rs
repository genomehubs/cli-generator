//! Tip value bars, whiskers, the colour ramp, and gridlines for a tree's value band.
//!
//! A tip's value sets how far its bar extends into the value band, measured from the
//! band's inner edge. [`BandShape`] describes the band: a straight band for rectangular
//! trees, or a radial band for circular and ring trees. One mark builder serves both.

use std::f64::consts::{PI, TAU};

use serde_json::{json, Map, Value};

use super::plot_spec::AxisMeta;
use super::tree_category::{append_to, insert_layer, node_colour};
use super::tree_layout::{TreeBands, TreeRenderOptions, ValueDisplay};

/// Gap between the tree and the first value mark, and between the last mark and the labels, in pixels.
const VALUE_GAP_PX: f64 = 4.0;
/// Share of the plot extent reserved for value bars and arcs.
const BAR_BAND_FRACTION: f64 = 0.2;
/// Radial depth reserved for axis tick labels beyond the value band, in pixels.
const AXIS_LABEL_PX: f64 = TICK_FONT_PX + TICK_OFFSET_PX + VALUE_GAP_PX;
/// Share of the plot extent reserved for the colour ramp.
const RAMP_BAND_FRACTION: f64 = 0.06;
/// Bar colour for tips without a category colour.
const DEFAULT_BAR_COLOUR: &str = "#4e79a7";
const WHISKER_COLOUR: &str = "#333333";
const WHISKER_WIDTH_PX: f64 = 1.0;
/// Whisker end-cap half-length as a share of the bar thickness, with a floor of one pixel.
const CAP_FRACTION: f64 = 0.5;
const MIN_CAP_PX: f64 = 1.0;
const GRID_COLOUR: &str = "#d0d0d0";
const GRID_WIDTH_PX: f64 = 0.5;
const TICK_COLOUR: &str = "#666666";
const TICK_FONT_PX: f64 = 9.0;
/// Vertical gap between a straight band's tick labels and the lowest tip.
const TICK_OFFSET_PX: f64 = 3.0;
/// Share of the leaf spacing that a bar or tile fills.
const BAR_ROW_FILL: f64 = 0.6;
const MIN_BAR_PX: f64 = 1.0;
const MAX_BAR_PX: f64 = 10.0;
/// Low and high ends of the sequential colour ramp, as RGB.
const RAMP_LOW: [f64; 3] = [247.0, 251.0, 255.0];
const RAMP_HIGH: [f64; 3] = [8.0, 48.0, 107.0];
/// Largest sweep drawn as one arc; a full turn stops just short so SVG keeps the arc.
const MAX_ARC_SWEEP: f64 = TAU - 1e-4;
const DATA_GRID: &str = "valueGrid";
const DATA_BARS: &str = "valueBars";
const DATA_ARCS: &str = "valueArcs";
const DATA_TICKS: &str = "valueTicks";
const RAMP_SCALE: &str = "valueRamp";

/// Pixel width of the value band for `display` within a plot extent of `extent_px`.
pub(super) fn value_band_px(display: ValueDisplay, extent_px: f64) -> f64 {
    let share = match display {
        ValueDisplay::Bar | ValueDisplay::Arc => BAR_BAND_FRACTION,
        ValueDisplay::Ramp => RAMP_BAND_FRACTION,
        ValueDisplay::Off => 0.0,
    };
    extent_px * share
}

/// Whether `display` draws gridlines and tick labels; only bars and arcs do.
fn shows_gridlines(display: ValueDisplay) -> bool {
    matches!(display, ValueDisplay::Bar | ValueDisplay::Arc)
}

/// Axis tick-label space beyond the value band, reserved only when gridlines are drawn.
///
/// The space is reserved when `options.reserve_axis_labels` is set and `value_drawn` is true.
fn axis_label_px(options: &TreeRenderOptions, value_drawn: bool) -> f64 {
    if value_drawn && options.reserve_axis_labels && shows_gridlines(options.value_display) {
        AXIS_LABEL_PX
    } else {
        0.0
    }
}

/// Pixel space for a tree's label, value, and axis bands.
///
/// `label_px` is the label space already fitted by the layout. The value band is sized
/// from `extent_px` and reserved only when `value_drawn` is true.
pub(super) fn tree_bands(
    label_px: f64,
    extent_px: f64,
    options: &TreeRenderOptions,
    value_drawn: bool,
) -> TreeBands {
    let value_px = if value_drawn {
        value_band_px(options.value_display, extent_px)
    } else {
        0.0
    };
    TreeBands {
        label_px,
        value_px,
        axis_px: axis_label_px(options, value_drawn),
    }
}

/// Thickness of a bar or tile for leaves spaced `row_px` apart.
pub(super) fn bar_thickness_px(row_px: f64) -> f64 {
    (row_px * BAR_ROW_FILL).clamp(MIN_BAR_PX, MAX_BAR_PX)
}

/// Map `value` to a fraction in `0.0..=1.0` of the axis domain, or `None` if it cannot be placed.
///
/// Values outside the domain are clamped to the nearest end. Log scales reject
/// non-positive values, and unknown scales (including `"proportion"`) yield `None`.
pub(super) fn value_fraction(value: f64, axis: &AxisMeta) -> Option<f64> {
    let [low, high] = axis.domain;
    let t_low = transform(&axis.scale, low)?;
    let t_high = transform(&axis.scale, high)?;
    let t_value = transform(&axis.scale, value)?;
    let span = t_high - t_low;
    if !span.is_finite() || span.abs() < f64::EPSILON {
        return None;
    }
    Some(((t_value - t_low) / span).clamp(0.0, 1.0))
}

/// Apply the scale transform named `scale` to `value`.
fn transform(scale: &str, value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    match scale {
        "linear" => Some(value),
        "log10" => (value > 0.0).then(|| value.log10()),
        "log2" => (value > 0.0).then(|| value.log2()),
        "sqrt" => (value >= 0.0).then(|| value.sqrt()),
        _ => None,
    }
}

/// Hex colour on the sequential ramp for `fraction` in `0.0..=1.0`.
pub(super) fn ramp_colour(fraction: f64) -> String {
    let t = fraction.clamp(0.0, 1.0);
    let channels: [u8; 3] = std::array::from_fn(|channel| {
        (RAMP_LOW[channel] + (RAMP_HIGH[channel] - RAMP_LOW[channel]) * t).round() as u8
    });
    format!("#{:02x}{:02x}{:02x}", channels[0], channels[1], channels[2])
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
    fn grid_path(&self, offset: f64) -> String {
        match *self {
            Self::Linear {
                start_x,
                top,
                bottom,
            } => segment((start_x + offset, top), (start_x + offset, bottom)),
            Self::Radial {
                centre,
                start_radius,
                start_angle,
                sweep,
            } => {
                let radius = start_radius + offset;
                let sweep = sweep.min(MAX_ARC_SWEEP);
                let from = polar_point(centre, radius, start_angle);
                let to = polar_point(centre, radius, start_angle + sweep);
                let large_arc = u8::from(sweep > PI);
                format!(
                    "M{:.2},{:.2}A{radius:.2},{radius:.2} 0 {large_arc} 1 {:.2},{:.2}",
                    from.0, from.1, to.0, to.1
                )
            }
        }
    }

    /// Anchor `(x, y)` and text baseline for the tick label at `offset` pixels along the band.
    fn tick_anchor(&self, offset: f64) -> (f64, f64, &'static str) {
        match *self {
            Self::Linear {
                start_x, bottom, ..
            } => (start_x + offset, bottom + TICK_OFFSET_PX, "top"),
            Self::Radial {
                centre,
                start_radius,
                start_angle,
                ..
            } => {
                let (x, y) = polar_point(centre, start_radius + offset, start_angle);
                (x, y, "bottom")
            }
        }
    }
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
    /// Pixel length available for a full-scale value.
    fn length_px(&self) -> f64 {
        (self.band_px - 2.0 * VALUE_GAP_PX).max(0.0)
    }

    /// Pixel offset from the band start for a fraction of the full-scale length.
    fn offset(&self, fraction: f64) -> f64 {
        VALUE_GAP_PX + fraction * self.length_px()
    }

    /// SVG segment along the band for `tip`, from `from` to `to` fractions of full scale.
    fn span_path(&self, tip: (f64, f64), from: f64, to: f64) -> String {
        segment(
            self.shape.point(tip, self.offset(from)),
            self.shape.point(tip, self.offset(to)),
        )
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
    /// The wedge spans `thickness_px` across its outer edge. Returns `None` for a linear band.
    fn wedge_path(&self, tip: (f64, f64), fraction: f64) -> Option<String> {
        let BandShape::Radial {
            centre,
            start_radius,
            ..
        } = self.shape
        else {
            return None;
        };
        let inner = start_radius + self.offset(0.0);
        let outer = start_radius + self.offset(fraction);
        let angle = radial_angle(centre, tip);
        let half_angle = self.thickness_px / 2.0 / outer;
        let (start, end) = (angle - half_angle, angle + half_angle);
        let at = |radius: f64, theta: f64| polar_point(centre, radius, theta);
        let (inner_start, inner_end) = (at(inner, start), at(inner, end));
        let (outer_start, outer_end) = (at(outer, start), at(outer, end));
        Some(format!(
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
        ))
    }
}

/// Vega data rows and marks for a tree's value band.
#[derive(Debug, Default, PartialEq)]
pub(super) struct ValueMarks {
    /// One row per gridline with `path`, `colour`, and `width`.
    grid: Vec<Value>,
    /// One row per arc wedge with `path` and `colour`, drawn beneath the bars.
    arcs: Vec<Value>,
    /// One row per bar, tile, or whisker with `path`, `colour`, and `width`.
    bars: Vec<Value>,
    /// One row per tick label with `x`, `y`, `label`, and `baseline`.
    ticks: Vec<Value>,
}

impl ValueMarks {
    /// Add the gridline layer behind the tree, then the arc, bar, and tick layers over it.
    pub(super) fn insert_into(self, spec: &mut Value) {
        insert_layer(spec, DATA_GRID, self.grid, path_mark(DATA_GRID), 0);
        insert_layer(spec, DATA_ARCS, self.arcs, fill_mark(DATA_ARCS), usize::MAX);
        insert_layer(spec, DATA_BARS, self.bars, path_mark(DATA_BARS), usize::MAX);
        insert_layer(spec, DATA_TICKS, self.ticks, tick_mark(), usize::MAX);
    }
}

/// Build the value marks for `tips`, given as `(taxon_id, tip position)` pairs.
///
/// Tips without a numeric value for `axis.field` get no bar. Returns no marks when
/// `options.value_display` is `Off` or the band has no room for a bar.
pub(super) fn value_marks(
    tree_nodes: &Map<String, Value>,
    tips: &[(&str, (f64, f64))],
    axis: &AxisMeta,
    band: ValueBand,
    options: &TreeRenderOptions,
) -> ValueMarks {
    if options.value_display == ValueDisplay::Off || band.length_px() <= 0.0 {
        return ValueMarks::default();
    }
    let gridlines = shows_gridlines(options.value_display);
    let mut marks = ValueMarks {
        grid: if gridlines {
            grid_rows(axis, band)
        } else {
            Vec::new()
        },
        arcs: Vec::new(),
        bars: Vec::new(),
        ticks: if gridlines {
            tick_rows(axis, band)
        } else {
            Vec::new()
        },
    };
    for (taxon_id, tip) in tips {
        let Some(fraction) = leaf_number(tree_nodes, taxon_id, &axis.field, "display_value")
            .and_then(|value| value_fraction(value, axis))
        else {
            continue;
        };
        if options.value_display == ValueDisplay::Ramp {
            marks
                .bars
                .push(tile_row(band, *tip, &ramp_colour(fraction)));
            continue;
        }
        let colour = node_colour(tree_nodes, taxon_id).unwrap_or(DEFAULT_BAR_COLOUR);
        if options.value_display == ValueDisplay::Arc {
            marks.arcs.extend(arc_row(band, *tip, fraction, colour));
        } else {
            marks.bars.push(bar_row(band, *tip, fraction, colour));
        }
        if !options.hide_error_bars {
            marks
                .bars
                .extend(whisker_row(tree_nodes, taxon_id, axis, band, *tip));
        }
    }
    marks
}

/// Numeric `key` (for example `display_value`, `min`, or `max`) of `field` on `taxon_id`.
fn leaf_number(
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

/// Gridline rows for every tick value that can be placed on the axis.
fn grid_rows(axis: &AxisMeta, band: ValueBand) -> Vec<Value> {
    axis.tick_values
        .iter()
        .filter_map(|value| value_fraction(*value, axis))
        .map(|fraction| {
            json!({
                "path": band.shape.grid_path(band.offset(fraction)),
                "colour": GRID_COLOUR,
                "width": GRID_WIDTH_PX,
            })
        })
        .collect()
}

/// Tick label rows; a tick without a matching label is skipped.
fn tick_rows(axis: &AxisMeta, band: ValueBand) -> Vec<Value> {
    axis.tick_values
        .iter()
        .zip(&axis.tick_labels)
        .filter_map(|(value, label)| {
            let fraction = value_fraction(*value, axis)?;
            let (x, y, baseline) = band.shape.tick_anchor(band.offset(fraction));
            Some(json!({"x": x, "y": y, "label": label, "baseline": baseline}))
        })
        .collect()
}

/// Bar row from the band start to `fraction` of full scale.
fn bar_row(band: ValueBand, tip: (f64, f64), fraction: f64, colour: &str) -> Value {
    json!({
        "path": band.span_path(tip, 0.0, fraction),
        "colour": colour,
        "width": band.thickness_px,
    })
}

/// Arc wedge row from the band start to `fraction` of full scale; `None` for a linear band.
fn arc_row(band: ValueBand, tip: (f64, f64), fraction: f64, colour: &str) -> Option<Value> {
    Some(json!({
        "path": band.wedge_path(tip, fraction)?,
        "colour": colour,
    }))
}

/// Colour tile spanning the full band length at `tip`.
fn tile_row(band: ValueBand, tip: (f64, f64), colour: &str) -> Value {
    json!({
        "path": band.span_path(tip, 0.0, 1.0),
        "colour": colour,
        "width": band.thickness_px,
    })
}

/// Whisker row from the tip's `min` to its `max`, with a cap at each end.
///
/// Returns `None` unless both bounds are numeric.
fn whisker_row(
    tree_nodes: &Map<String, Value>,
    taxon_id: &str,
    axis: &AxisMeta,
    band: ValueBand,
    tip: (f64, f64),
) -> Option<Value> {
    let low = value_fraction(leaf_number(tree_nodes, taxon_id, &axis.field, "min")?, axis)?;
    let high = value_fraction(leaf_number(tree_nodes, taxon_id, &axis.field, "max")?, axis)?;
    let cap_half = (band.thickness_px * CAP_FRACTION).max(MIN_CAP_PX);
    let path = format!(
        "{}{}{}",
        band.span_path(tip, low, high),
        band.cap_path(tip, low, cap_half),
        band.cap_path(tip, high, cap_half)
    );
    Some(json!({"path": path, "colour": WHISKER_COLOUR, "width": WHISKER_WIDTH_PX}))
}

/// SVG `M`/`L` segment from `from` to `to`.
fn segment(from: (f64, f64), to: (f64, f64)) -> String {
    format!("M{:.2},{:.2}L{:.2},{:.2}", from.0, from.1, to.0, to.1)
}

/// Path mark that strokes each row's `path` in its `colour` and `width`.
fn path_mark(data_name: &str) -> Value {
    json!({
        "type": "path",
        "from": {"data": data_name},
        "encode": {"enter": {
            "path": {"field": "path"},
            "stroke": {"field": "colour"},
            "strokeWidth": {"field": "width"},
            "strokeCap": {"value": "butt"},
        }},
    })
}

/// Filled path mark for each row's `path` in its `colour`, with no stroke.
fn fill_mark(data_name: &str) -> Value {
    json!({
        "type": "path",
        "from": {"data": data_name},
        "encode": {"enter": {
            "path": {"field": "path"},
            "fill": {"field": "colour"},
        }},
    })
}

/// Add a sequential colour scale for the value ramp and a legend titled with the axis label.
///
/// The scale follows `axis.scale` and `axis.domain`. Scales without a colour ramp are skipped.
pub(super) fn add_ramp_legend(spec: &mut Value, axis: &AxisMeta) {
    let Some(scale_type) = ramp_scale_type(&axis.scale) else {
        return;
    };
    let title = axis.label.clone().unwrap_or_else(|| axis.field.clone());
    let mut scale = scale_type;
    scale["name"] = json!(RAMP_SCALE);
    scale["domain"] = json!(axis.domain);
    scale["range"] = json!([ramp_colour(0.0), ramp_colour(1.0)]);
    append_to(spec, "scales", scale);
    append_to(
        spec,
        "legends",
        json!({"fill": RAMP_SCALE, "title": title, "orient": "bottom"}),
    );
}

/// Vega scale type for a value-axis `scale`, or `None` when no ramp legend applies.
fn ramp_scale_type(scale: &str) -> Option<Value> {
    match scale {
        "linear" => Some(json!({"type": "linear"})),
        "sqrt" => Some(json!({"type": "sqrt"})),
        "log10" => Some(json!({"type": "log", "base": 10})),
        "log2" => Some(json!({"type": "log", "base": 2})),
        _ => None,
    }
}

/// Text mark that draws each tick row's `label` at its anchor.
fn tick_mark() -> Value {
    json!({
        "type": "text",
        "from": {"data": DATA_TICKS},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "text": {"field": "label"},
            "align": {"value": "center"},
            "baseline": {"field": "baseline"},
            "fontSize": {"value": TICK_FONT_PX},
            "fill": {"value": TICK_COLOUR},
        }},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::display::TickLabelPlacement;
    use crate::report::tree_layout::TipAlignment;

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
            hide_error_bars,
            ..TreeRenderOptions::default()
        }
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
    fn ramp_colour_runs_from_light_to_dark() {
        assert_eq!(ramp_colour(0.0), "#f7fbff");
        assert_eq!(ramp_colour(1.0), "#08306b");
        assert_eq!(ramp_colour(2.0), "#08306b");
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
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["width"], 6.0);
        assert_eq!(marks.bars[0]["colour"], DEFAULT_BAR_COLOUR);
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
        );
        // Band length is 120 - 2 * 4 = 112; a full-scale value runs from x=104 to x=216.
        assert_eq!(marks.bars[0]["path"], "M104.00,10.00L216.00,10.00");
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
        );
        let hidden = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &meta,
            linear_band(),
            &options(ValueDisplay::Bar, true),
        );
        assert_eq!(shown.bars.len(), 2);
        assert_eq!(hidden.bars.len(), 1);
        assert_eq!(shown.bars[1]["colour"], WHISKER_COLOUR);
    }

    #[test]
    fn ramp_mode_draws_full_length_tiles_coloured_by_value_without_whiskers() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {
            "display_value": 100.0, "min": 20.0, "max": 80.0
        }}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Ramp, false),
        );
        assert_eq!(marks.bars.len(), 1);
        assert_eq!(marks.bars[0]["colour"], "#08306b");
        assert_eq!(marks.bars[0]["path"], "M104.00,10.00L216.00,10.00");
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
        );
        assert_eq!(marks.grid.len(), 3);
        assert_eq!(marks.ticks.len(), 3);
        assert_eq!(marks.ticks[1]["label"], "50");
        assert_eq!(marks.ticks[1]["baseline"], "top");
    }

    #[test]
    fn radial_band_bars_point_outward_from_start_radius() {
        let band = ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
                start_angle: 0.0,
                sweep: TAU,
            },
            band_px: 120.0,
            thickness_px: 4.0,
        };
        // A tip at angle 0 on the x axis: the bar runs along x from radius 104 to 216.
        let path = band.span_path((150.0, 0.0), 0.0, 1.0);
        assert_eq!(path, "M104.00,0.00L216.00,0.00");
    }

    #[test]
    fn full_turn_grid_arc_stops_short_of_closing() {
        let shape = BandShape::Radial {
            centre: (0.0, 0.0),
            start_radius: 100.0,
            start_angle: 0.0,
            sweep: TAU,
        };
        let path = shape.grid_path(0.0);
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
        );
        let mut spec = json!({"data": [], "marks": [{"type": "symbol"}]});
        marks.insert_into(&mut spec);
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

    fn radial_band() -> ValueBand {
        ValueBand {
            shape: BandShape::Radial {
                centre: (0.0, 0.0),
                start_radius: 100.0,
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
        );
        assert_eq!(marks.arcs.len(), 1);
        assert!(marks.bars.is_empty());
        assert!(marks.arcs[0]["path"].as_str().unwrap().contains('A'));
    }

    #[test]
    fn arc_display_draws_no_wedges_on_linear_band() {
        let nodes = tree(json!({"a": {"fields": {"genome_size": {"display_value": 50.0}}}}));
        let marks = value_marks(
            &nodes,
            &[("a", (100.0, 10.0))],
            &axis("linear", [0.0, 100.0]),
            linear_band(),
            &options(ValueDisplay::Arc, true),
        );
        assert!(marks.arcs.is_empty());
    }

    #[test]
    fn wedge_path_is_none_on_linear_band() {
        assert!(linear_band().wedge_path((100.0, 10.0), 0.5).is_none());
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
        );
        assert!(marks.grid.is_empty());
        assert!(marks.ticks.is_empty());
        assert_eq!(marks.bars.len(), 1);
    }

    #[test]
    fn gridlines_follow_bar_and_arc_only() {
        assert!(shows_gridlines(ValueDisplay::Bar));
        assert!(shows_gridlines(ValueDisplay::Arc));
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
        assert_eq!(axis_label_px(&reserving, true), AXIS_LABEL_PX);
        assert_eq!(axis_label_px(&reserving, false), 0.0);
        let ramp = TreeRenderOptions {
            value_display: ValueDisplay::Ramp,
            ..reserving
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
        let bands = tree_bands(30.0, 600.0, &options, true);
        assert_eq!(bands.label_px, 30.0);
        assert_eq!(bands.value_px, value_band_px(ValueDisplay::Bar, 600.0));
        assert_eq!(bands.axis_px, AXIS_LABEL_PX);
    }

    #[test]
    fn ramp_legend_adds_scale_and_legend_for_numeric_axes() {
        let mut spec = json!({"scales": [], "legends": []});
        add_ramp_legend(&mut spec, &axis("log10", [1.0, 100.0]));
        assert_eq!(spec["scales"][0]["name"], RAMP_SCALE);
        assert_eq!(spec["scales"][0]["type"], "log");
        assert_eq!(spec["legends"][0]["fill"], RAMP_SCALE);
    }

    #[test]
    fn ramp_legend_skipped_for_proportion_axis() {
        let mut spec = json!({"scales": [], "legends": []});
        add_ramp_legend(&mut spec, &axis("proportion", [0.0, 1.0]));
        assert!(spec["scales"].as_array().unwrap().is_empty());
        assert!(spec["legends"].as_array().unwrap().is_empty());
    }
}
