//! Ring (sunburst-style) tree layout for tree reports.
//!
//! Each taxon is an annular sector. Its ring follows its hop count from the root,
//! so branch lengths are ignored and every ring has the same thickness. Leaves
//! share the full sweep evenly and reach the outer edge; an internal node spans
//! all of its leaves. A sector taller than it is wide gets a radial label, and a
//! sector wider than it is tall gets its label curved along the arc. Labels that
//! cannot fit are omitted.

use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, PI};

use serde_json::{json, Map, Value};

use super::plot_spec::AxisMeta;
use super::tree_bars::{
    bar_thickness_px, category_bar_color, polar_point, tree_bands, value_marks, BandShape,
    ValueBand,
};
use super::tree_category::node_color;
use super::tree_layout::{
    check_band_budget, truncate_label, BandKind, LabelOrientation, TipAlignment, TreeBands,
    TreeLayoutNode, TreeRenderOptions, GLYPH_WIDTH_EM,
};
use super::tree_polar::{validate_angles, CENTRE_HOLE_PX};
use super::tree_rect::{
    collapsed_leaf_ids, layout_nodes_from_tree_nodes, leaf_ids, leaf_tip_states, tip_label,
    topology, PADDING_PX,
};
use super::tree_track::{
    add_tracks, draws_axis, legacy_value_axis, track_widths, TrackInputs, TreeTrack,
};
use super::tree_wedge::resolve_leaf_weights;

/// Label font size in pixels when no `font_size` is set; shared by every sector.
const DEFAULT_RING_FONT_PX: f64 = 10.0;
/// Stroke width of the sector borders in pixels.
const RING_BORDER_PX: f64 = 0.5;

/// Spacing along the outer edge between the hatch lines drawn over a collapsed sector.
const HATCH_SPACING_PX: f64 = 4.0;
const HATCH_WIDTH_PX: f64 = 0.75;
/// Share of the arc length that a label's font height may fill.
const RING_FONT_ARC_FILL: f64 = 0.8;
/// Pixel gap kept between a label and the sector edges along the radius.
const RING_LABEL_PAD_PX: f64 = 2.0;
/// Angle in radians kept free so a full-circle sector still has distinct end points.
const FULL_TURN_GAP_RAD: f64 = 1e-4;

/// A taxon drawn as an annular sector, with angles in radians.
#[derive(Debug, Clone, PartialEq)]
pub struct RingArc {
    /// Taxon identifier.
    pub taxon_id: String,
    /// Radius of the inner edge in pixels.
    pub inner_radius: f64,
    /// Radius of the outer edge in pixels.
    pub outer_radius: f64,
    /// Angle of the first edge in radians, clockwise from the positive x axis.
    pub start_angle: f64,
    /// Angle of the last edge in radians, clockwise from the positive x axis.
    pub end_angle: f64,
    /// Whether the taxon is a leaf, which sits on the outer edge.
    pub is_leaf: bool,
}

/// Build a Vega v6 spec for a ring tree whose leaves span `total_angle` degrees.
///
/// Angles are in degrees, measured clockwise from the positive x axis, and the
/// leaves start at `start_angle`. The root is not drawn. `options.alignment` does
/// not apply: every leaf already reaches the outer edge. Labels use
/// `options.font_size` when set, otherwise the default ring size. Each track in `tracks`
/// gets its own band beside the leaves, in list order. When `value_axis` is given, value
/// value bars or the color ramp sit outside the leaves. Returns an error when an angle is
/// invalid or the tree is invalid.
#[allow(clippy::too_many_arguments)]
pub fn ring_tree_vega(
    tree_nodes: &Map<String, Value>,
    width: u64,
    height: u64,
    title: Option<&str>,
    total_angle: f64,
    start_angle: f64,
    value_axis: Option<&AxisMeta>,
    tracks: &[TreeTrack],
    options: TreeRenderOptions,
) -> Result<Value, String> {
    let (plot_width, plot_height) = (width as f64, height as f64);
    let half = plot_width.min(plot_height) / 2.0;
    let legacy_axis = legacy_value_axis(value_axis, tracks);
    let bands = tree_bands(
        0.0,
        half,
        &options,
        legacy_axis.is_some(),
        &track_widths(tracks, half),
    );
    check_band_budget(&bands, half - PADDING_PX)?;
    let nodes = layout_nodes_from_tree_nodes(tree_nodes);
    let font_px = options.tip_font_px(|| DEFAULT_RING_FONT_PX);
    let outer = ring_outer_radius(plot_width, plot_height, bands.clone());
    let weights = ring_leaf_weights(tree_nodes, &nodes, &options, outer, total_angle, font_px);
    let arcs = layout_ring(
        &nodes,
        plot_width,
        plot_height,
        total_angle,
        start_angle,
        bands.clone(),
        &weights,
    )?;
    let centre = (plot_width / 2.0, plot_height / 2.0);
    let paths: Vec<Value> = arcs
        .iter()
        .map(|arc| {
            let color =
                node_color(tree_nodes, &arc.taxon_id).unwrap_or(options.theme.ring_fill.as_str());
            json!({ "d": arc_path(arc, centre), "color": color })
        })
        .collect();
    let labels = ring_labels(
        tree_nodes,
        &arcs,
        centre,
        font_px,
        options.label_orientation,
        options.tip_label_width,
    );
    let collapsed = collapsed_leaf_ids(&leaf_tip_states(tree_nodes, &leaf_ids(&nodes)));
    let hatches: Vec<Value> = arcs
        .iter()
        .filter(|arc| arc.is_leaf && collapsed.contains(&arc.taxon_id))
        .map(|arc| json!({ "d": hatch_path(arc, centre) }))
        .collect();
    let mut spec = ring_vega_spec(
        paths,
        hatches,
        labels,
        width,
        height,
        title,
        &options.theme.ring_light,
    );
    let leaves = ring_leaf_tips(&arcs, centre);
    let arc_px = outer * total_angle.to_radians() / leaves.len().max(1) as f64;
    let thickness_px = bar_thickness_px(arc_px, options.bar_gap_px);
    let inputs = TrackInputs {
        tree_nodes,
        tips: &leaves,
        options: &options,
    };
    add_tracks(
        &mut spec,
        &inputs,
        tracks,
        &bands.spans(BandKind::Track),
        |offset, px, gap| {
            ring_band(
                centre,
                outer,
                outer + offset,
                px,
                (start_angle, total_angle),
                bar_thickness_px(arc_px, gap),
            )
        },
    );
    if let Some(axis) = legacy_axis {
        let band = ring_band(
            centre,
            outer,
            outer + bands.offset_px(BandKind::Value),
            bands.px(BandKind::Value),
            (start_angle, total_angle),
            thickness_px,
        );
        value_marks(
            tree_nodes,
            &leaves,
            axis,
            band,
            &options,
            category_bar_color(tree_nodes, &options.theme.default_bar),
        )
        .insert_into(&mut spec, "");
    }
    Ok(spec)
}

/// Arc length in pixels of a ring's sweep of `total_angle` degrees, through the middle of the
/// track at `track_index`.
///
/// Images on a track are drawn at its middle radius, so the PhyloPic planner counts slots on
/// that arc. Sizes the ring the same way [`ring_tree_vega`] does, so planning needs no layout
/// to be built. The start angle does not change the arc length, so it is not an input. Errors
/// when the bands do not fit, as drawing would.
pub(super) fn ring_track_arc_px(
    plot: (f64, f64),
    total_angle: f64,
    value_axis: Option<&AxisMeta>,
    options: &TreeRenderOptions,
    tracks: &[TreeTrack],
    track_index: usize,
) -> Result<f64, String> {
    let half = plot.0.min(plot.1) / 2.0;
    let value_drawn = draws_axis(
        tracks,
        options,
        legacy_value_axis(value_axis, tracks).is_some(),
    );
    let bands = tree_bands(0.0, half, options, value_drawn, &track_widths(tracks, half));
    check_band_budget(&bands, half - PADDING_PX)?;
    let outer = ring_outer_radius(plot.0, plot.1, bands.clone());
    Ok(bands.track_centre_radius(outer, track_index) * total_angle.to_radians())
}

/// Band geometry on the ring starting at `start_radius` and spanning `band_px`.
///
/// `angles` is `(start_angle, total_angle)` in degrees. Thickness is given by the caller
/// so it follows the leaf arc, as for value bars. `leaf_radius` is the outer edge where the
/// leaves sit, where the thickness is measured as an arc.
fn ring_band(
    centre: (f64, f64),
    leaf_radius: f64,
    start_radius: f64,
    band_px: f64,
    angles: (f64, f64),
    thickness_px: f64,
) -> ValueBand {
    let (start_angle, total_angle) = angles;
    ValueBand {
        shape: BandShape::Radial {
            centre,
            start_radius,
            leaf_radius,
            start_angle: start_angle.to_radians(),
            sweep: total_angle.to_radians(),
        },
        band_px,
        thickness_px,
    }
}

/// Tip position of every leaf sector: the midpoint of its arc on the outer edge.
fn ring_leaf_tips(arcs: &[RingArc], centre: (f64, f64)) -> Vec<(&str, (f64, f64))> {
    arcs.iter()
        .filter(|arc| arc.is_leaf)
        .map(|arc| {
            let mid_angle = (arc.start_angle + arc.end_angle) / 2.0;
            let tip = polar_point(centre, arc.outer_radius, mid_angle);
            (arc.taxon_id.as_str(), tip)
        })
        .collect()
}

/// Lay out one annular sector per non-root taxon, in depth-first order.
///
/// Leaves share `total_angle` degrees starting at `start_angle`. `bands` reserves the
/// value band outside the leaves. A leaf's share of the sweep is its entry in `weights`
/// (default `1`), so a collapsed clade can take a wider arc. Returns an error when an angle
/// is invalid or the tree is invalid.
fn layout_ring(
    nodes: &[TreeLayoutNode],
    width: f64,
    height: f64,
    total_angle: f64,
    start_angle: f64,
    bands: TreeBands,
    weights: &HashMap<String, f64>,
) -> Result<Vec<RingArc>, String> {
    validate_angles(total_angle, start_angle)?;
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let topo = topology(nodes, TipAlignment::None)?;
    let levels = hop_levels(&topo.order, &topo.parent_of);
    let spans = leaf_spans(&topo.order, &topo.children, weights);
    let max_level = levels.values().copied().max().unwrap_or(0).max(1);
    let outer = ring_outer_radius(width, height, bands);
    let hole = CENTRE_HOLE_PX.min(outer);
    let band = (outer - hole) / max_level as f64;
    let leaf_total = spans[topo.order[0]].1;
    let slot = total_angle.to_radians() / leaf_total;
    let start = start_angle.to_radians();
    Ok(topo
        .order
        .iter()
        .filter(|id| topo.parent_of.contains_key(*id))
        .map(|id| {
            let level = levels[id];
            let (first, end) = spans[id];
            let is_leaf = topo.children[id].is_empty();
            RingArc {
                taxon_id: id.to_string(),
                inner_radius: hole + (level - 1) as f64 * band,
                outer_radius: if is_leaf {
                    outer
                } else {
                    hole + level as f64 * band
                },
                start_angle: start + first * slot,
                end_angle: start + end * slot,
                is_leaf,
            }
        })
        .collect())
}

/// Hop count from the root to each taxon, computed parents first.
fn hop_levels<'a>(
    order: &[&'a str],
    parent_of: &HashMap<&'a str, &'a str>,
) -> HashMap<&'a str, usize> {
    let mut levels = HashMap::with_capacity(order.len());
    for &id in order {
        let level = parent_of.get(id).map_or(0, |parent| levels[*parent] + 1);
        levels.insert(id, level);
    }
    levels
}

/// Radius of the outermost ring, leaving the plot padding, track, value band, and axis labels free.
fn ring_outer_radius(width: f64, height: f64, bands: TreeBands) -> f64 {
    (width.min(height) / 2.0 - PADDING_PX - bands.total_px()).max(0.0)
}

/// Half-open range of weighted slots `[first, end)` covered by each taxon.
///
/// Leaves are numbered in depth-first order, so each taxon's leaves are contiguous. A leaf
/// spans its weight in slots, `1` when it has no entry in `weights`.
fn leaf_spans<'a>(
    order: &[&'a str],
    children: &HashMap<&'a str, Vec<&'a str>>,
    weights: &HashMap<String, f64>,
) -> HashMap<&'a str, (f64, f64)> {
    let mut spans = HashMap::with_capacity(order.len());
    let mut leaf_total = 0.0;
    for &id in order {
        if children[id].is_empty() {
            let weight = weights.get(id).copied().unwrap_or(1.0);
            spans.insert(id, (leaf_total, leaf_total + weight));
            leaf_total += weight;
        }
    }
    // Pre-order puts every child after its parent, so reverse order sees children first.
    for &id in order.iter().rev() {
        if let (Some(first), Some(last)) = (children[id].first(), children[id].last()) {
            spans.insert(id, (spans[*first].0, spans[*last].1));
        }
    }
    spans
}

/// Leaf weights for the ring sweep, where `outer` and `total_angle` give the arc length a leaf
/// shares and `font_px` sets how many tip-sized slots that arc holds.
fn ring_leaf_weights(
    tree_nodes: &Map<String, Value>,
    nodes: &[TreeLayoutNode],
    options: &TreeRenderOptions,
    outer: f64,
    total_angle: f64,
    font_px: f64,
) -> HashMap<String, f64> {
    let tips = leaf_tip_states(tree_nodes, &leaf_ids(nodes));
    let span_px = outer * total_angle.to_radians();
    resolve_leaf_weights(
        &tips,
        options.wedge_scale,
        options.wedge_max_multiple,
        span_px,
        font_px,
    )
}

/// Radial lines across a collapsed sector, about `HATCH_SPACING_PX` apart on its outer edge.
///
/// The lines are drawn over the sector's fill, so the sector keeps its width.
fn hatch_path(arc: &RingArc, centre: (f64, f64)) -> String {
    let sweep = arc.end_angle - arc.start_angle;
    let outer_arc_px = arc.outer_radius * sweep;
    let line_count = ((outer_arc_px / HATCH_SPACING_PX).floor() as usize).max(1);
    (0..line_count)
        .map(|index| {
            let fraction = (index as f64 + 0.5) / line_count as f64;
            let angle = arc.start_angle + sweep * fraction;
            let (inner_x, inner_y) = polar_point(centre, arc.inner_radius, angle);
            let (outer_x, outer_y) = polar_point(centre, arc.outer_radius, angle);
            format!("M{inner_x:.2},{inner_y:.2}L{outer_x:.2},{outer_y:.2}")
        })
        .collect()
}

/// SVG path of one annular sector around `centre`, drawn clockwise from its start angle.
fn arc_path(arc: &RingArc, centre: (f64, f64)) -> String {
    let end = arc
        .end_angle
        .min(arc.start_angle + 2.0 * PI - FULL_TURN_GAP_RAD);
    let large = u8::from(end - arc.start_angle > PI);
    let outer = arc.outer_radius;
    let inner = arc.inner_radius;
    let point = |radius: f64, angle: f64| {
        (
            centre.0 + radius * angle.cos(),
            centre.1 + radius * angle.sin(),
        )
    };
    let (outer_start_x, outer_start_y) = point(outer, arc.start_angle);
    let (outer_end_x, outer_end_y) = point(outer, end);
    let (inner_end_x, inner_end_y) = point(inner, end);
    let (inner_start_x, inner_start_y) = point(inner, arc.start_angle);
    format!(
        "M{outer_start_x:.2},{outer_start_y:.2}A{outer:.2},{outer:.2} 0 {large} 1 {outer_end_x:.2},{outer_end_y:.2}L{inner_end_x:.2},{inner_end_y:.2}A{inner:.2},{inner:.2} 0 {large} 0 {inner_start_x:.2},{inner_start_y:.2}Z"
    )
}

/// Label rows for every sector that can show its taxon name.
///
/// Leaf labels are capped at `leaf_cap_px` (the `tip_label_width`); `Some(0.0)` removes
/// them. Internal node labels are not capped.
fn ring_labels(
    tree_nodes: &Map<String, Value>,
    arcs: &[RingArc],
    centre: (f64, f64),
    font_px: f64,
    orientation: LabelOrientation,
    leaf_cap_px: Option<f64>,
) -> Vec<Value> {
    arcs.iter()
        .flat_map(|arc| {
            let label = tip_label(tree_nodes, &arc.taxon_id);
            let cap_px = if arc.is_leaf { leaf_cap_px } else { None };
            sector_label_rows(&label, arc, centre, font_px, orientation, cap_px)
        })
        .collect()
}

/// Narrow `room_px` to `cap_px` when a cap is set.
fn capped_room(room_px: f64, cap_px: Option<f64>) -> f64 {
    cap_px.map_or(room_px, |cap| room_px.min(cap))
}

/// Mid radius, arc length at mid radius, and ring thickness of a sector, in pixels.
fn sector_size(arc: &RingArc) -> (f64, f64, f64) {
    let mid_radius = (arc.inner_radius + arc.outer_radius) / 2.0;
    let arc_px = mid_radius * (arc.end_angle - arc.start_angle);
    (mid_radius, arc_px, arc.outer_radius - arc.inner_radius)
}

/// Label rows for one sector, curved when the arc is wider than the ring is thick.
fn sector_label_rows(
    label: &str,
    arc: &RingArc,
    centre: (f64, f64),
    font_px: f64,
    orientation: LabelOrientation,
    cap_px: Option<f64>,
) -> Vec<Value> {
    let (_, arc_px, radial_px) = sector_size(arc);
    if arc_px > radial_px {
        curved_label_rows(label, arc, centre, font_px, orientation, cap_px)
    } else {
        radial_label_rows(label, arc, centre, font_px, orientation, cap_px)
    }
}

/// Gap from the outer edge to a radial label's anchor; right-aligned text clears it by one glyph.
fn radial_outer_gap(align: &str, font_px: f64) -> f64 {
    if align == "right" {
        RING_LABEL_PAD_PX + GLYPH_WIDTH_EM * font_px
    } else {
        RING_LABEL_PAD_PX
    }
}

/// One radial label right aligned to the outer edge, or no rows when it cannot fit.
///
/// The text runs along the radius. `Flip` turns the left half around and aligns it
/// left, so the text stays inside the sector.
fn radial_label_rows(
    label: &str,
    arc: &RingArc,
    centre: (f64, f64),
    font_px: f64,
    orientation: LabelOrientation,
    cap_px: Option<f64>,
) -> Vec<Value> {
    let (_, arc_px, radial_px) = sector_size(arc);
    if font_px > arc_px * RING_FONT_ARC_FILL {
        return Vec::new();
    }
    let mid_angle = (arc.start_angle + arc.end_angle) / 2.0;
    let (rotation, align) = radial_orientation(mid_angle, orientation);
    let outer_gap = radial_outer_gap(align, font_px);
    let room_px = radial_px - outer_gap - RING_LABEL_PAD_PX;
    let Some(text) = truncate_label(label, capped_room(room_px, cap_px), font_px) else {
        return Vec::new();
    };
    let radius = arc.outer_radius - outer_gap;
    vec![json!({
        "x": centre.0 + radius * mid_angle.cos(),
        "y": centre.1 + radius * mid_angle.sin(),
        "label": text,
        "angle": rotation,
        "align": align,
        "fontSize": font_px
    })]
}

/// One row per glyph set along the arc at mid radius, or no rows when it cannot fit.
///
/// Vega cannot place text on a path, so each glyph is centred on its own point and
/// turned to the tangent of the arc.
fn curved_label_rows(
    label: &str,
    arc: &RingArc,
    centre: (f64, f64),
    font_px: f64,
    orientation: LabelOrientation,
    cap_px: Option<f64>,
) -> Vec<Value> {
    let (mid_radius, arc_px, radial_px) = sector_size(arc);
    if font_px > radial_px - 2.0 * RING_LABEL_PAD_PX {
        return Vec::new();
    }
    let room_px = arc_px - 2.0 * RING_LABEL_PAD_PX;
    let Some(text) = truncate_label(label, capped_room(room_px, cap_px), font_px) else {
        return Vec::new();
    };
    let mid_angle = (arc.start_angle + arc.end_angle) / 2.0;
    let direction = reading_direction(mid_angle, orientation);
    let glyph_px = GLYPH_WIDTH_EM * font_px;
    let glyph_count = text.chars().count() as f64;
    text.chars()
        .enumerate()
        .map(|(index, glyph)| {
            let offset = (index as f64 + 0.5 - glyph_count / 2.0) * glyph_px;
            let angle = mid_angle + direction * offset / mid_radius;
            json!({
                "x": centre.0 + mid_radius * angle.cos(),
                "y": centre.1 + mid_radius * angle.sin(),
                "label": glyph.to_string(),
                "angle": (angle + direction * FRAC_PI_2).to_degrees(),
                "align": "center",
                "fontSize": font_px
            })
        })
        .collect()
}

/// Rotation in degrees and alignment of a radial label at `mid_angle` radians.
///
/// `Continuous` reads outward on every half. `Flip` turns the left half around
/// and aligns it to the inner side.
fn radial_orientation(mid_angle: f64, orientation: LabelOrientation) -> (f64, &'static str) {
    let degrees = mid_angle.to_degrees();
    match orientation {
        LabelOrientation::Continuous => (degrees.rem_euclid(360.0), "right"),
        LabelOrientation::Flip if mid_angle.cos() < 0.0 => {
            ((degrees + 180.0).rem_euclid(360.0), "left")
        }
        LabelOrientation::Flip => (degrees.rem_euclid(360.0), "right"),
    }
}

/// Direction curved text reads along the arc: `1.0` clockwise, `-1.0` anticlockwise.
///
/// `Continuous` always reads clockwise. `Flip` reads whichever way keeps the text
/// upright along the bottom half.
fn reading_direction(mid_angle: f64, orientation: LabelOrientation) -> f64 {
    match orientation {
        LabelOrientation::Continuous => 1.0,
        LabelOrientation::Flip if mid_angle.sin() <= 0.0 => 1.0,
        LabelOrientation::Flip => -1.0,
    }
}

/// Build the Vega v6 spec from sector paths and label rows in pixel coordinates.
fn ring_vega_spec(
    arcs: Vec<Value>,
    hatches: Vec<Value>,
    labels: Vec<Value>,
    width: u64,
    height: u64,
    title: Option<&str>,
    ring_light: &str,
) -> Value {
    let mut spec = json!({
        "$schema": "https://vega.github.io/schema/vega/v6.json",
        "width": width,
        "height": height,
        "data": [
            {"name": "arcs", "values": arcs},
            {"name": "labels", "values": labels},
            {"name": "hatches", "values": hatches}
        ],
        "marks": [
            {
                "type": "path",
                "from": {"data": "arcs"},
                "encode": {"enter": {
                    "path": {"field": "d"},
                    "fill": {"field": "color"},
                    "stroke": {"value": ring_light},
                    "strokeWidth": {"value": RING_BORDER_PX}
                }}
            },
            {
                "type": "path",
                "from": {"data": "hatches"},
                "encode": {"enter": {
                    "path": {"field": "d"},
                    "fill": {"value": null},
                    "stroke": {"value": ring_light},
                    "strokeWidth": {"value": HATCH_WIDTH_PX}
                }}
            },
            {
                "type": "text",
                "from": {"data": "labels"},
                "encode": {"enter": {
                    "x": {"field": "x"},
                    "y": {"field": "y"},
                    "text": {"field": "label"},
                    "angle": {"field": "angle"},
                    "align": {"field": "align"},
                    "baseline": {"value": "middle"},
                    "fontSize": {"field": "fontSize"},
                    "fill": {"value": ring_light}
                }}
            }
        ]
    });
    if let Some(text) = title {
        spec["title"] = json!({"text": text});
    }
    spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_phylopic::{CreditMode, PhylopicTrack};
    use proptest::prelude::*;

    const WIDTH: u64 = 800;
    const HEIGHT: u64 = 600;

    fn node(taxon_id: &str, parent_id: Option<&str>) -> TreeLayoutNode {
        TreeLayoutNode {
            taxon_id: taxon_id.to_string(),
            parent_id: parent_id.map(str::to_string),
            branch_length: None,
        }
    }

    /// Root `r` with children `a` (leaves `a1`, `a2`) and leaf `b`.
    fn nested() -> Vec<TreeLayoutNode> {
        vec![
            node("r", None),
            node("a", Some("r")),
            node("a1", Some("a")),
            node("a2", Some("a")),
            node("b", Some("r")),
        ]
    }

    fn layout(nodes: &[TreeLayoutNode], start_angle: f64) -> Vec<RingArc> {
        layout_ring(
            nodes,
            WIDTH as f64,
            HEIGHT as f64,
            360.0,
            start_angle,
            TreeBands::default(),
            &HashMap::new(),
        )
        .unwrap()
    }

    fn layout_weighted(nodes: &[TreeLayoutNode], weights: &HashMap<String, f64>) -> Vec<RingArc> {
        layout_ring(
            nodes,
            WIDTH as f64,
            HEIGHT as f64,
            360.0,
            0.0,
            TreeBands::default(),
            weights,
        )
        .unwrap()
    }

    fn by_id<'a>(arcs: &'a [RingArc], taxon_id: &str) -> &'a RingArc {
        arcs.iter().find(|arc| arc.taxon_id == taxon_id).unwrap()
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }

    #[test]
    fn track_arc_px_is_the_full_sweep_through_the_track_middle() {
        let plot = (WIDTH as f64, HEIGHT as f64);
        let options = TreeRenderOptions::default();
        let half = plot.0.min(plot.1) / 2.0;
        let tracks = [TreeTrack::Phylopic(PhylopicTrack {
            rank: "genus".to_string(),
            size_px: 30.0,
            credits: CreditMode::Footer,
            rotate: false,
            color: None,
            tip_color_by: None,
        })];
        let bands = tree_bands(0.0, half, &options, false, &track_widths(&tracks, half));
        let outer = ring_outer_radius(plot.0, plot.1, bands.clone());
        let centre = bands.track_centre_radius(outer, 0);
        let full = ring_track_arc_px(plot, 360.0, None, &options, &tracks, 0).unwrap();
        let half_sweep = ring_track_arc_px(plot, 180.0, None, &options, &tracks, 0).unwrap();
        assert_close(full, centre * std::f64::consts::TAU);
        assert_close(half_sweep, full / 2.0);
    }

    #[test]
    fn root_is_not_drawn_and_rings_follow_hop_depth() {
        let arcs = layout(&nested(), 0.0);
        let outer = ring_outer_radius(WIDTH as f64, HEIGHT as f64, TreeBands::default());
        let hole = CENTRE_HOLE_PX;
        let band = (outer - hole) / 2.0;

        assert_eq!(arcs.len(), 4);
        assert!(arcs.iter().all(|arc| arc.taxon_id != "r"));
        let a = by_id(&arcs, "a");
        assert_close(a.inner_radius, hole);
        assert_close(a.outer_radius, hole + band);
        let a1 = by_id(&arcs, "a1");
        assert_close(a1.inner_radius, hole + band);
        assert_close(a1.outer_radius, outer);
        let b = by_id(&arcs, "b");
        assert_close(b.inner_radius, hole);
        assert_close(b.outer_radius, outer);
    }

    #[test]
    fn leaves_share_the_sweep_and_parents_span_their_leaves() {
        let arcs = layout(&nested(), 0.0);
        let slot = 2.0 * PI / 3.0;

        let a1 = by_id(&arcs, "a1");
        assert_close(a1.start_angle, 0.0);
        assert_close(a1.end_angle, slot);
        let a = by_id(&arcs, "a");
        assert_close(a.start_angle, 0.0);
        assert_close(a.end_angle, 2.0 * slot);
        let b = by_id(&arcs, "b");
        assert_close(b.start_angle, 2.0 * slot);
        assert_close(b.end_angle, 3.0 * slot);
    }

    #[test]
    fn start_angle_rotates_the_whole_ring() {
        let arcs = layout(&nested(), -90.0);

        assert_close(by_id(&arcs, "a1").start_angle, -PI / 2.0);
    }

    #[test]
    fn non_finite_start_angle_is_rejected() {
        let err = layout_ring(
            &nested(),
            WIDTH as f64,
            HEIGHT as f64,
            360.0,
            f64::NAN,
            TreeBands::default(),
            &HashMap::new(),
        )
        .unwrap_err();

        assert!(err.contains("start_angle"), "unexpected error: {err}");
    }

    #[test]
    fn full_turn_sector_is_drawn_as_two_arcs() {
        let arc = RingArc {
            taxon_id: "a".to_string(),
            inner_radius: 0.0,
            outer_radius: 100.0,
            start_angle: 0.0,
            end_angle: 2.0 * PI,
            is_leaf: false,
        };

        let path = arc_path(&arc, (400.0, 300.0));

        assert_eq!(path.matches('A').count(), 2);
        assert!(!path.contains("NaN"), "{path}");
    }

    fn sector(inner: f64, outer: f64, start: f64, end: f64) -> RingArc {
        RingArc {
            taxon_id: "a".to_string(),
            inner_radius: inner,
            outer_radius: outer,
            start_angle: start,
            end_angle: end,
            is_leaf: false,
        }
    }

    fn labelled_tree() -> Value {
        json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {"a1": true, "a2": true}},
            "a1": {"scientific_name": "Alpha one", "children": {}},
            "a2": {"scientific_name": "Alpha two", "children": {}},
            "b": {"scientific_name": "Beta", "children": {}}
        })
    }

    #[test]
    fn total_angle_sets_the_sweep_of_the_leaves() {
        let arcs = layout_ring(
            &nested(),
            WIDTH as f64,
            HEIGHT as f64,
            180.0,
            0.0,
            TreeBands::default(),
            &HashMap::new(),
        )
        .unwrap();

        assert_close(by_id(&arcs, "b").end_angle, PI);
        assert_close(by_id(&arcs, "a").end_angle, 2.0 * PI / 3.0);
    }

    #[test]
    fn non_positive_total_angle_is_rejected() {
        assert!(layout_ring(
            &nested(),
            WIDTH as f64,
            HEIGHT as f64,
            0.0,
            0.0,
            TreeBands::default(),
            &HashMap::new(),
        )
        .is_err());
    }

    #[test]
    fn heavier_leaf_takes_a_proportionally_wider_arc() {
        let weights = HashMap::from([("a1".to_string(), 3.0)]);
        let arcs = layout_weighted(&nested(), &weights);

        let wide = by_id(&arcs, "a1");
        let narrow = by_id(&arcs, "a2");
        assert_close(
            wide.end_angle - wide.start_angle,
            3.0 * (narrow.end_angle - narrow.start_angle),
        );
        assert_close(by_id(&arcs, "b").end_angle, 2.0 * PI);
        assert_close(narrow.start_angle, wide.end_angle);
    }

    #[test]
    fn truncate_label_keeps_short_names_whole() {
        assert_eq!(
            truncate_label("Chordata", 60.0, 10.0),
            Some("Chordata".to_string())
        );
    }

    #[test]
    fn truncate_label_ends_with_ellipsis_when_shortened() {
        // 23 px of room at a 10 px font fits 4 glyphs of 5.5 px.
        assert_eq!(
            truncate_label("Chordata", 23.0, 10.0),
            Some("Cho…".to_string())
        );
    }

    #[test]
    fn truncate_label_omits_text_that_cannot_fit() {
        assert_eq!(truncate_label("Chordata", 6.0, 10.0), None);
    }

    #[test]
    fn radial_orientation_flip_turns_left_half_inward() {
        let (rotation, align) = radial_orientation(PI, LabelOrientation::Flip);

        assert_eq!(align, "left");
        assert_close(rotation, 0.0);
    }

    #[test]
    fn radial_orientation_continuous_reads_outward_on_every_half() {
        let (rotation, align) = radial_orientation(PI, LabelOrientation::Continuous);

        assert_eq!(align, "right");
        assert_close(rotation, 180.0);
    }

    #[test]
    fn radial_label_is_right_aligned_one_glyph_inside_outer_edge() {
        let arc = sector(0.0, 100.0, 0.0, 0.5);
        let rows = radial_label_rows(
            "Chordata",
            &arc,
            (0.0, 0.0),
            10.0,
            LabelOrientation::Continuous,
            None,
        );

        assert_eq!(rows.len(), 1);
        let mid: f64 = 0.25;
        let radius = 100.0 - RING_LABEL_PAD_PX - GLYPH_WIDTH_EM * 10.0;
        assert_eq!(rows[0]["align"], "right");
        assert_close(rows[0]["x"].as_f64().unwrap(), radius * mid.cos());
        assert_close(rows[0]["y"].as_f64().unwrap(), radius * mid.sin());
    }

    #[test]
    fn radial_label_on_left_half_keeps_only_the_pad() {
        let arc = sector(0.0, 100.0, PI - 0.25, PI + 0.25);
        let rows = radial_label_rows(
            "Chordata",
            &arc,
            (0.0, 0.0),
            10.0,
            LabelOrientation::Flip,
            None,
        );

        assert_eq!(rows[0]["align"], "left");
        assert_close(rows[0]["x"].as_f64().unwrap(), -(100.0 - RING_LABEL_PAD_PX));
    }

    #[test]
    fn narrow_sector_omits_radial_label_when_font_exceeds_arc() {
        let arc = sector(0.0, 100.0, 0.0, 0.01);

        assert!(radial_label_rows(
            "Chordata",
            &arc,
            (0.0, 0.0),
            10.0,
            LabelOrientation::Flip,
            None
        )
        .is_empty());
    }

    #[test]
    fn wide_sector_gets_one_curved_glyph_per_character() {
        let arc = sector(100.0, 110.0, 0.0, 1.0);
        let centre = (400.0, 300.0);

        let rows = sector_label_rows("Chordata", &arc, centre, 4.0, LabelOrientation::Flip, None);

        let text: String = rows
            .iter()
            .map(|row| row["label"].as_str().unwrap())
            .collect();
        assert_eq!(text, "Chordata");
        for row in &rows {
            assert_eq!(row["align"], "center");
            let x = row["x"].as_f64().unwrap() - centre.0;
            let y = row["y"].as_f64().unwrap() - centre.1;
            let position = y.atan2(x).to_degrees();
            let tangent = row["angle"].as_f64().unwrap();
            assert!(((tangent - position).rem_euclid(180.0) - 90.0).abs() < 1e-6);
        }
    }

    #[test]
    fn font_size_option_sets_every_ring_label() {
        let tree = labelled_tree();
        let options = TreeRenderOptions {
            font_size: Some(7.0),
            ..TreeRenderOptions::default()
        };

        let spec = ring_tree_vega(
            tree.as_object().unwrap(),
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            options,
        )
        .unwrap();

        let labels = spec["data"][1]["values"].as_array().unwrap();
        assert!(!labels.is_empty());
        assert!(labels.iter().all(|row| row["fontSize"] == 7.0));
    }

    #[test]
    fn default_ring_font_is_ten_pixels() {
        let tree = labelled_tree();

        let spec = ring_tree_vega(
            tree.as_object().unwrap(),
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        let labels = spec["data"][1]["values"].as_array().unwrap();
        assert!(labels
            .iter()
            .all(|row| row["fontSize"] == DEFAULT_RING_FONT_PX));
    }

    #[test]
    fn sector_borders_are_half_a_pixel() {
        let tree = labelled_tree();

        let spec = ring_tree_vega(
            tree.as_object().unwrap(),
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        assert_eq!(
            spec["marks"][0]["encode"]["enter"]["strokeWidth"]["value"],
            0.5
        );
    }

    #[test]
    fn ring_tree_vega_emits_one_arc_per_non_root_taxon() {
        let tree_nodes = json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {"a1": true, "a2": true}},
            "a1": {"scientific_name": "Alpha one", "children": {}},
            "a2": {"scientific_name": "Alpha two", "children": {}},
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = ring_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            Some("Ring"),
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        assert_eq!(
            spec["$schema"],
            "https://vega.github.io/schema/vega/v6.json"
        );
        assert_eq!(spec["data"][0]["name"], "arcs");
        assert_eq!(spec["data"][0]["values"].as_array().unwrap().len(), 4);
        assert_eq!(spec["title"]["text"], "Ring");
    }

    #[test]
    fn ring_tree_vega_hatches_only_collapsed_leaves() {
        let tree_nodes = json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {"a1": true}},
            "a1": {"scientific_name": "Alpha one", "children": {}, "collapsed": true, "matchCount": 50},
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = ring_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        let hatches = spec["data"][2]["values"].as_array().unwrap();
        assert_eq!(spec["data"][2]["name"], "hatches");
        assert!(!hatches.is_empty());
        assert!(hatches
            .iter()
            .all(|hatch| hatch["d"].as_str().unwrap().starts_with('M')));
    }

    #[test]
    fn ring_vega_spec_draws_separators_in_the_given_light_color() {
        let spec = ring_vega_spec(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            100,
            100,
            None,
            "#123456",
        );
        assert!(spec.to_string().contains("#123456"));
    }

    #[test]
    fn ring_tree_vega_empty_tree_has_no_arcs() {
        let spec = ring_tree_vega(
            &Map::new(),
            WIDTH,
            HEIGHT,
            None,
            360.0,
            0.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        assert!(spec["data"][0]["values"].as_array().unwrap().is_empty());
        assert!(spec["data"][1]["values"].as_array().unwrap().is_empty());
    }

    #[test]
    fn leaf_tips_sit_on_the_outer_edge_at_mid_angle() {
        let arcs = layout(&nested(), 0.0);
        let outer = ring_outer_radius(WIDTH as f64, HEIGHT as f64, TreeBands::default());

        let tips = ring_leaf_tips(&arcs, (0.0, 0.0));

        assert_eq!(tips.len(), 3);
        for &(_, (x, y)) in &tips {
            assert_close(x.hypot(y), outer);
        }
    }

    #[test]
    fn zero_tip_label_width_removes_leaf_labels() {
        let tree = labelled_tree();
        let map = tree.as_object().unwrap();
        let hidden_options = TreeRenderOptions {
            tip_label_width: Some(0.0),
            ..TreeRenderOptions::default()
        };

        let shown = ring_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();
        let hidden = ring_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            None,
            360.0,
            -90.0,
            None,
            &[],
            hidden_options,
        )
        .unwrap();

        let shown_labels = shown["data"][1]["values"].as_array().unwrap().len();
        let hidden_labels = hidden["data"][1]["values"].as_array().unwrap().len();
        assert!(hidden_labels < shown_labels);
    }

    proptest! {
        #[test]
        fn arcs_stay_inside_outer_ring_and_radii_are_ordered(leaf_count in 1usize..40) {
            let mut nodes = vec![node("root", None)];
            nodes.extend((0..leaf_count).map(|i| node(&format!("leaf{i:03}"), Some("root"))));

            let arcs = layout(&nodes, 0.0);
            let outer = ring_outer_radius(WIDTH as f64, HEIGHT as f64, TreeBands::default());

            prop_assert!(arcs.iter().all(|arc| arc.inner_radius >= -1e-9
                && arc.inner_radius <= arc.outer_radius + 1e-9
                && arc.outer_radius <= outer + 1e-9));
            prop_assert!(arcs.iter().all(|arc| arc.start_angle <= arc.end_angle));
        }
    }
}
