//! Circular and radial tree layouts for tree reports.
//!
//! Radius is the cumulative branch length scaled to the outer ring, so the root
//! sits at the centre hole (circular) or the centre (radial). Each leaf takes an
//! equal share of the arc, and an internal node sits at the mid-angle of its first
//! and last child. Radial layouts then nudge internal nodes off that midpoint when
//! a straight arm would otherwise cross a sibling's subtree. Coordinates are pixels.

use std::collections::{HashMap, HashSet};
use std::f64::consts::PI;

use serde_json::{json, Map, Value};

use super::plot_spec::AxisMeta;
use super::tree_bars::{
    bar_thickness_px, category_bar_color, tree_bands, value_marks, BandShape, ValueBand,
};
use super::tree_category::{category_marks, link_rows, parent_by_child, BoxShape};
use super::tree_layout::{
    check_band_budget, label_band_px, label_cap_px, BandKind, LabelOrientation, TipAlignment,
    TreeBands, TreeLayoutNode, TreeRenderOptions, LABEL_BAND_PAD_PX, POLAR_AUTO_LABEL_SHARE,
};
use super::tree_rect::{
    attach_label_color, collapsed_leaf_ids, fit_tip_labels, insert_internal_labels,
    internal_label_text, layout_nodes_from_tree_nodes, leader_path, leaf_ids, leaf_parent_points,
    leaf_points, leaf_tip_states, leaf_weight_vec, spread_positions, tip_font_for_row, tip_label,
    topology, tree_vega_spec, LayoutNode, SpecSizes, TipLabels, Topology, LABEL_OFFSET_PX,
    PADDING_PX,
};
use super::tree_track::{
    add_tracks, draws_axis, label_colors, legacy_value_axis, track_widths, LabelAlign, TrackInputs,
    TreeTrack,
};
use super::tree_wedge::{
    insert_wedges, leaf_positions, polar_wedge_path, resolve_leaf_weights, tip_slot_px,
    wedge_half_heights,
};

/// Radius of the empty centre in circular and ring layouts, in pixels.
pub(super) const CENTRE_HOLE_PX: f64 = 12.0;

/// How a node connects to its parent.
#[derive(Clone, Copy)]
enum Connector {
    /// Radial stub at the node's angle plus an arc at the parent's radius (circular).
    Arc,
    /// Straight line from the parent's point to the node's point (radial). Branch angles are
    /// adjusted so these lines do not cross sibling subtrees.
    Ray,
}

/// Angular extent, start angle, and connector shape of a polar tree.
#[derive(Clone, Copy)]
struct PolarSweep {
    total_angle: f64,
    start_angle: f64,
    connector: Connector,
    /// Radius of the empty centre in pixels; the root sits here.
    hole_px: f64,
}

/// Build a Vega v6 spec for a circular tree whose leaves span `total_angle` degrees from `start_angle`.
///
/// Angles are in degrees, measured clockwise from the positive x axis. Each track in
/// `tracks` gets its own band beside the leaves, in list order. When `value_axis` is given,
/// value bars or the color ramp sit outside the leaves.
/// Returns an error when `total_angle` is outside `(0, 360]` or `start_angle` is not finite.
#[allow(clippy::too_many_arguments)]
pub fn circ_tree_vega(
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
    let sweep = PolarSweep {
        total_angle,
        start_angle,
        connector: Connector::Arc,
        hole_px: CENTRE_HOLE_PX,
    };
    polar_tree_vega(
        tree_nodes, width, height, title, sweep, value_axis, tracks, options,
    )
}

/// Build a Vega v6 spec for a radial tree whose leaves span `total_angle` degrees from `start_angle`.
///
/// When `tracks` is given, each track gets its own band beside the leaves, in list order.
/// When `value_axis` is given, value bars or the color ramp sit outside the leaves.
/// Returns an error when `total_angle` is outside `(0, 360]` or `start_angle` is not finite.
#[allow(clippy::too_many_arguments)]
pub fn radial_tree_vega(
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
    let sweep = PolarSweep {
        total_angle,
        start_angle,
        connector: Connector::Ray,
        hole_px: 0.0,
    };
    polar_tree_vega(
        tree_nodes, width, height, title, sweep, value_axis, tracks, options,
    )
}

/// Lay out a polar tree from a `treeNodes` object and assemble its Vega v6 spec.
///
/// The label band, leaf ring, and tip font depend on each other; [`size_polar_layout`]
/// settles them before the layout is built.
#[allow(clippy::too_many_arguments)]
fn polar_tree_vega(
    tree_nodes: &Map<String, Value>,
    width: u64,
    height: u64,
    title: Option<&str>,
    sweep: PolarSweep,
    value_axis: Option<&AxisMeta>,
    tracks: &[TreeTrack],
    options: TreeRenderOptions,
) -> Result<Value, String> {
    let plot = (width as f64, height as f64);
    let nodes = layout_nodes_from_tree_nodes(tree_nodes);
    let leaves = leaf_ids(&nodes);
    let legacy_axis = legacy_value_axis(value_axis, tracks);
    let value_drawn = draws_axis(tracks, &options, legacy_axis.is_some());
    let cap_px = label_cap_px(
        options.tip_label_width_px(),
        plot.0.min(plot.1) / 2.0,
        POLAR_AUTO_LABEL_SHARE,
    );
    let (metrics, labels) = size_polar_layout(
        tree_nodes,
        &leaves,
        plot,
        sweep,
        &options,
        value_drawn,
        legacy_axis.is_some(),
        &track_widths(tracks, plot.0.min(plot.1) / 2.0),
        cap_px,
    )?;
    let outer = outer_radius(plot.0, plot.1, metrics.bands.clone());
    let total_rad = sweep.total_angle.to_radians();
    let tip_states = leaf_tip_states(tree_nodes, &leaves);
    let weights = resolve_leaf_weights(
        &tip_states,
        options.wedge_scale,
        options.wedge_max_multiple,
        outer * total_rad,
        metrics.font_px,
    );
    let collapsed_ids = collapsed_leaf_ids(&tip_states);
    let (single_tip_px, tip_slots) = tip_slot_px(&tip_states, &weights, outer * total_rad);
    let options = TreeRenderOptions {
        tip_slots,
        ..options
    };
    let polar_nodes = layout_polar(
        &nodes,
        plot.0,
        plot.1,
        sweep,
        options.alignment,
        metrics.bands.clone(),
        &weights,
    )?;
    let centre = (plot.0 / 2.0, plot.1 / 2.0);
    let label_radius = outer + metrics.bands.offset_px(BandKind::Label) + LABEL_OFFSET_PX;
    let links = link_rows(
        &polar_nodes,
        tree_nodes,
        options.category_display,
        &options.theme.tree_lines,
    );
    let (tips, leaders) = polar_tip_marks(
        &polar_nodes,
        centre,
        label_radius,
        metrics.bands.px(BandKind::Label),
        &labels,
        options.clone(),
    );
    let sizes = SpecSizes {
        font_px: metrics.font_px,
        line_px: options.line_thickness(),
        leader_px: options.leader_width(),
        leader_dash: options.leader_dash(),
    };
    let mut spec = tree_vega_spec(links, leaders, tips, width, height, title, sizes);
    if options.internal_labels {
        let internal_px = options.internal_font_px(metrics.font_px);
        let rows = polar_internal_label_rows(
            tree_nodes,
            &polar_nodes,
            centre,
            sweep.connector,
            internal_px,
            options.label_orientation,
            options.internal_full_names,
        );
        insert_internal_labels(&mut spec, rows, internal_px);
    }
    let wedges = polar_wedge_rows(
        &polar_nodes,
        &WedgeInputs {
            centre,
            weights: &weights,
            collapsed_ids: &collapsed_ids,
            total_rad,
            parent_points: &leaf_parent_points(&polar_nodes, tree_nodes),
            connector: sweep.connector,
            color: &options.theme.wedge,
        },
    );
    insert_wedges(&mut spec, wedges);
    category_marks(
        tree_nodes,
        &polar_nodes,
        options.category_display,
        BoxShape::Sector { centre },
        options.dot_style(),
    )
    .insert_into(&mut spec);
    let leaf_tips = leaf_points(&polar_nodes);
    let thickness_px = bar_thickness_px(single_tip_px, options.bar_gap_px);
    let inputs = TrackInputs {
        tree_nodes,
        tips: &leaf_tips,
        options: &options,
    };
    add_tracks(
        &mut spec,
        &inputs,
        tracks,
        &metrics.bands.spans(BandKind::Track),
        |offset, px, gap| {
            polar_band(
                centre,
                sweep,
                outer,
                outer + offset,
                px,
                bar_thickness_px(single_tip_px, gap),
            )
        },
    );
    if let Some(axis) = legacy_axis {
        let band = polar_band(
            centre,
            sweep,
            outer,
            outer + metrics.bands.offset_px(BandKind::Value),
            metrics.bands.px(BandKind::Value),
            thickness_px,
        );
        value_marks(
            tree_nodes,
            &leaf_tips,
            axis,
            band,
            &options,
            category_bar_color(tree_nodes, &options.theme.default_bar),
        )
        .insert_into(&mut spec, "");
    }
    Ok(spec)
}

/// Band geometry on the radial track starting at `start_radius` and spanning `band_px`.
///
/// Thickness follows the leaf arc, as for value bars. `leaf_radius` is the ring the leaves sit
/// on, where the thickness is measured as an arc.
fn polar_band(
    centre: (f64, f64),
    sweep: PolarSweep,
    leaf_radius: f64,
    start_radius: f64,
    band_px: f64,
    thickness_px: f64,
) -> ValueBand {
    ValueBand {
        shape: BandShape::Radial {
            centre,
            start_radius,
            leaf_radius,
            start_angle: sweep.start_angle.to_radians(),
            sweep: sweep.total_angle.to_radians(),
        },
        band_px,
        thickness_px,
    }
}

/// Most passes spent settling the label band against the tip font.
const MAX_BAND_PASSES: usize = 8;
/// Band change in pixels below which the label band counts as settled.
const BAND_SETTLE_PX: f64 = 0.5;

/// Settle the label band, bands, and fitted tip labels for a polar layout of `plot` pixels.
///
/// A wider band shrinks the leaf ring, which shrinks the tip font and the widest label.
/// Starting from no band and repeating the fit, each band is no larger than the last, so
/// the sequence settles on the band the labels need at their final font. Labels are then
/// fitted within that band, so none spill into the value band.
#[allow(clippy::too_many_arguments)]
fn size_polar_layout(
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
    plot: (f64, f64),
    sweep: PolarSweep,
    options: &TreeRenderOptions,
    value_drawn: bool,
    legacy_value_band: bool,
    track_px: &[f64],
    cap_px: f64,
) -> Result<(PolarMetrics, TipLabels), String> {
    let mut label_px = 0.0;
    let mut metrics = polar_metrics(
        plot,
        sweep,
        leaves.len(),
        options,
        (value_drawn, legacy_value_band),
        track_px,
        label_px,
    );
    let mut labels = fit_tip_labels(tree_nodes, leaves, metrics.font_px, cap_px);
    for _ in 0..MAX_BAND_PASSES {
        let band_px = label_band_px(labels.widest_px);
        if (band_px - label_px).abs() < BAND_SETTLE_PX {
            break;
        }
        label_px = band_px;
        metrics = polar_metrics(
            plot,
            sweep,
            leaves.len(),
            options,
            (value_drawn, legacy_value_band),
            track_px,
            label_px,
        );
        let room_px = cap_px.min(label_px - LABEL_BAND_PAD_PX);
        labels = fit_tip_labels(tree_nodes, leaves, metrics.font_px, room_px);
    }
    let half = plot.0.min(plot.1) / 2.0;
    check_band_budget(&metrics.bands, half - PADDING_PX)?;
    labels.colors = label_colors(
        options.label_slot.as_ref(),
        tree_nodes,
        leaves,
        &options.theme.text,
    );
    Ok((metrics, labels))
}

/// Arc length in pixels through the middle of the track at `track_index` in a polar tree.
///
/// Images on a track are drawn at its middle radius, so planning counts slots on that arc.
/// The layout is sized the same way drawing does, so planning needs no layout to be built.
/// The start angle does not change the arc length, so it is not an input. Errors when the bands
/// do not fit, as drawing would.
pub(super) fn polar_track_arc_px(
    tree_nodes: &Map<String, Value>,
    plot: (f64, f64),
    total_angle: f64,
    value_axis: Option<&AxisMeta>,
    options: &TreeRenderOptions,
    tracks: &[TreeTrack],
    track_index: usize,
) -> Result<f64, String> {
    let sweep = PolarSweep {
        total_angle,
        start_angle: 0.0,
        connector: Connector::Arc,
        hole_px: CENTRE_HOLE_PX,
    };
    let nodes = layout_nodes_from_tree_nodes(tree_nodes);
    let leaves = leaf_ids(&nodes);
    let half = plot.0.min(plot.1) / 2.0;
    let cap_px = label_cap_px(options.tip_label_width_px(), half, POLAR_AUTO_LABEL_SHARE);
    let legacy = legacy_value_axis(value_axis, tracks);
    let value_drawn = draws_axis(tracks, options, legacy.is_some());
    let (metrics, _) = size_polar_layout(
        tree_nodes,
        &leaves,
        plot,
        sweep,
        options,
        value_drawn,
        legacy.is_some(),
        &track_widths(tracks, half),
        cap_px,
    )?;
    let outer = outer_radius(plot.0, plot.1, metrics.bands.clone());
    Ok(metrics.bands.track_centre_radius(outer, track_index) * total_angle.to_radians())
}

/// Bands, leaf arc length, and tip font for a polar layout of `plot` pixels with `label_px` of label space.
#[derive(Clone)]
struct PolarMetrics {
    bands: TreeBands,
    font_px: f64,
}

/// Size the bands, leaf arc, and tip font for a polar layout reserving `label_px` beyond its leaves.
fn polar_metrics(
    plot: (f64, f64),
    sweep: PolarSweep,
    leaf_count: usize,
    options: &TreeRenderOptions,
    (value_drawn, legacy_value_band): (bool, bool),
    track_px: &[f64],
    label_px: f64,
) -> PolarMetrics {
    let half = plot.0.min(plot.1) / 2.0;
    let bands = tree_bands(label_px, half, options, value_drawn, track_px);
    let bands = if legacy_value_band {
        bands
    } else {
        bands.without_value_band()
    };
    let outer = outer_radius(plot.0, plot.1, bands.clone());
    let arc_px = outer * sweep.total_angle.to_radians() / leaf_count.max(1) as f64;
    let font_px = options.tip_font_px(|| tip_font_for_row(arc_px));
    PolarMetrics { bands, font_px }
}

/// Inputs that place the collapsed-leaf wedges of a polar layout.
struct WedgeInputs<'a> {
    /// Centre of the polar layout.
    centre: (f64, f64),
    /// Share of the tree each leaf represents, keyed by taxon id.
    weights: &'a HashMap<String, f64>,
    /// Taxon ids of the collapsed leaves.
    collapsed_ids: &'a HashSet<String>,
    /// Total angle of the layout in radians.
    total_rad: f64,
    /// Parent point of each leaf, keyed by taxon id.
    parent_points: &'a HashMap<String, (f64, f64)>,
    /// Connector used to draw each leaf's branch.
    connector: Connector,
    /// Fill color of the wedges.
    color: &'a str,
}

/// Tapered wedges for the collapsed leaves of a polar layout, each apexing where its branch leaves the parent.
///
/// Each wedge spans the leaf's share of the total angle `total_rad`, so the wedges tile the ring.
fn polar_wedge_rows(polar_nodes: &[LayoutNode], inputs: &WedgeInputs) -> Vec<Value> {
    if inputs.collapsed_ids.is_empty() {
        return Vec::new();
    }
    let centre = inputs.centre;
    let leaves: Vec<&LayoutNode> = polar_nodes.iter().filter(|node| node.is_leaf).collect();
    let leaf_weights: Vec<f64> = leaves
        .iter()
        .map(|node| inputs.weights.get(&node.taxon_id).copied().unwrap_or(1.0))
        .collect();
    let halves = wedge_half_heights(&leaf_weights, inputs.total_rad);
    leaves
        .iter()
        .zip(halves)
        .filter(|(node, _)| inputs.collapsed_ids.contains(&node.taxon_id))
        .filter_map(|(node, half)| {
            let &parent = inputs.parent_points.get(&node.taxon_id)?;
            let end = (node.x, node.y);
            let apex = arm_start(parent, end, centre, inputs.connector)?;
            let (dx, dy) = (node.x - centre.0, node.y - centre.1);
            let path = polar_wedge_path(centre, apex, dx.hypot(dy), dy.atan2(dx), half);
            Some(json!({ "d": path, "color": inputs.color }))
        })
        .collect()
}

/// Tip label anchors and dotted leaders for the leaves of a polar layout.
///
/// Leaves without a fitted label get no tip or leader. When `options.labels_in_column()`
/// every label sits on a shared ring beyond the bands, and a leader runs from its tip to
/// the inner edge of that ring. A `"right"` label anchors at the ring's outer edge so its
/// outer ends line up; `"left"` (the default) anchors at the inner edge. Otherwise labels
/// sit just past their tips.
fn polar_tip_marks(
    polar_nodes: &[LayoutNode],
    centre: (f64, f64),
    label_radius: f64,
    label_band_px: f64,
    labels: &TipLabels,
    options: TreeRenderOptions,
) -> (Vec<Value>, Vec<Value>) {
    let far_end = options
        .label_slot
        .as_ref()
        .is_some_and(|slot| slot.align == Some(LabelAlign::Right));
    let far_radius = label_radius + label_band_px - 2.0 * LABEL_OFFSET_PX;
    let mut leaders: Vec<Value> = Vec::new();
    let tips: Vec<Value> = polar_nodes
        .iter()
        .filter(|node| node.is_leaf)
        .filter_map(|node| {
            let text = labels.text.get(&node.taxon_id)?;
            let angle = (node.y - centre.1).atan2(node.x - centre.0);
            let (rotation, near_align) = label_orientation(angle, options.label_orientation);
            let align = if far_end {
                far_end_align(near_align)
            } else {
                near_align
            };
            let tip = (node.x, node.y);
            let (x, y) = if options.labels_in_column() {
                let leader_end = (
                    centre.0 + label_radius * angle.cos(),
                    centre.1 + label_radius * angle.sin(),
                );
                leaders.push(
                    json!({ "d": leader_path(tip, leader_end), "color": options.theme.leader }),
                );
                let text_radius = if far_end { far_radius } else { label_radius };
                (
                    centre.0 + text_radius * angle.cos(),
                    centre.1 + text_radius * angle.sin(),
                )
            } else {
                (
                    tip.0 + LABEL_OFFSET_PX * angle.cos(),
                    tip.1 + LABEL_OFFSET_PX * angle.sin(),
                )
            };
            let mut row = json!({
                "x": x,
                "y": y,
                "label": text,
                "angle": rotation,
                "align": align
            });
            attach_label_color(&mut row, labels, &node.taxon_id);
            Some(row)
        })
        .collect();
    (tips, leaders)
}

/// Text rows for internal node names, each set along the arm that leads to its node.
///
/// The root has no arm and gets no label. Arms too short for the text get none either,
/// unless `full_names` keeps the whole name.
fn polar_internal_label_rows(
    tree_nodes: &Map<String, Value>,
    polar_nodes: &[LayoutNode],
    centre: (f64, f64),
    connector: Connector,
    font_px: f64,
    orientation: LabelOrientation,
    full_names: bool,
) -> Vec<Value> {
    let parents = parent_by_child(tree_nodes);
    let point_by_id: HashMap<&str, (f64, f64)> = polar_nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), (node.x, node.y)))
        .collect();
    polar_nodes
        .iter()
        .filter(|node| !node.is_leaf)
        .filter_map(|node| {
            let parent_id = parents.get(node.taxon_id.as_str()).copied()?;
            let parent = *point_by_id.get(parent_id)?;
            let end = (node.x, node.y);
            let start = arm_start(parent, end, centre, connector)?;
            arm_label_row(
                &tip_label(tree_nodes, &node.taxon_id),
                start,
                end,
                font_px,
                orientation,
                full_names,
            )
        })
        .collect()
}

/// Point where an arm leaves its parent: on the parent's ring at the node's angle for arcs,
/// or the parent's own point for rays. `None` when the node sits on the centre.
fn arm_start(
    parent: (f64, f64),
    end: (f64, f64),
    centre: (f64, f64),
    connector: Connector,
) -> Option<(f64, f64)> {
    match connector {
        Connector::Ray => Some(parent),
        Connector::Arc => {
            let node_radius = (end.0 - centre.0).hypot(end.1 - centre.1);
            if node_radius <= 0.0 {
                return None;
            }
            let parent_radius = (parent.0 - centre.0).hypot(parent.1 - centre.1);
            let scale = parent_radius / node_radius;
            Some((
                centre.0 + (end.0 - centre.0) * scale,
                centre.1 + (end.1 - centre.1) * scale,
            ))
        }
    }
}

/// One label row ending at the node `end` and running back along the arm toward `start`,
/// or `None` when the text cannot fit (unless `full_names`).
///
/// The text ends `LABEL_OFFSET_PX` before `end`. `orientation` flips the text on the left half,
/// so it stays upright.
fn arm_label_row(
    label: &str,
    start: (f64, f64),
    end: (f64, f64),
    font_px: f64,
    orientation: LabelOrientation,
    full_names: bool,
) -> Option<Value> {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let room_px = dx.hypot(dy) - 2.0 * LABEL_OFFSET_PX;
    let text = internal_label_text(label, room_px, font_px, full_names)?;
    let outward = dy.atan2(dx);
    let (rotation, align) = label_orientation(outward + PI, orientation);
    Some(json!({
        "x": end.0 - LABEL_OFFSET_PX * outward.cos(),
        "y": end.1 - LABEL_OFFSET_PX * outward.sin(),
        "label": text,
        "angle": rotation,
        "align": align
    }))
}

/// Lay out every taxon on the polar grid described by `sweep`, in depth-first order.
///
/// `bands` reserves the label and value bands beyond the leaf ring. Returns an error
/// when `total_angle` is outside `(0, 360]`, `start_angle` is not finite, or the tree
/// is invalid.
fn layout_polar(
    nodes: &[TreeLayoutNode],
    width: f64,
    height: f64,
    sweep: PolarSweep,
    alignment: TipAlignment,
    bands: TreeBands,
    leaf_weights: &HashMap<String, f64>,
) -> Result<Vec<LayoutNode>, String> {
    validate_angles(sweep.total_angle, sweep.start_angle)?;
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let topo = topology(nodes, alignment)?;
    let total = sweep.total_angle.to_radians();
    let start = sweep.start_angle.to_radians();
    let leaf_order: Vec<&str> = topo
        .order
        .iter()
        .copied()
        .filter(|id| topo.children[id].is_empty())
        .collect();
    let positions = leaf_positions(&leaf_weight_vec(&leaf_order, leaf_weights));
    let angles = spread_positions(&topo.order, &topo.children, |row, _| {
        start + total * positions.fractions[row]
    });
    let polar = Polar {
        centre: (width / 2.0, height / 2.0),
        radii: radii_by_id(
            &topo.order,
            &topo.depths,
            sweep.hole_px,
            outer_radius(width, height, bands),
        ),
        angles,
    };
    let polar = match sweep.connector {
        Connector::Ray => clear_branch_angles(&topo.order, &topo.children, polar),
        Connector::Arc => polar,
    };
    Ok(topo
        .order
        .iter()
        .map(|id| polar_node(id, &topo, &polar, sweep.connector))
        .collect())
}

/// Candidate positions, as fractions of a branch's leaf sector, tried in order for its angle.
///
/// The first is the equal-angle midpoint; the others are the quarter points of the sector.
const BRANCH_ANGLE_FRACTIONS: [f64; 3] = [0.5, 0.25, 0.75];

/// Choose each branch's angle so its straight arm does not cross an arm in a neighbouring sibling's subtree.
///
/// Leaves keep their angles, so each branch stays inside its own leaf sector and sibling subtrees never
/// reorder. Branches start at the equal-angle midpoint and move only when that avoids a crossing.
fn clear_branch_angles<'a>(
    order: &[&'a str],
    children: &HashMap<&'a str, Vec<&'a str>>,
    polar: Polar<'a>,
) -> Polar<'a> {
    let sectors = leaf_sectors(order, children, &polar.angles);
    let mut placer = BranchPlacer {
        children,
        sectors: &sectors,
        polar,
    };
    placer.place_below(order[0]);
    placer.polar
}

/// Angular extent `(first, last)` of the leaves under each taxon, in radians.
fn leaf_sectors<'a>(
    order: &[&'a str],
    children: &HashMap<&'a str, Vec<&'a str>>,
    angles: &HashMap<&'a str, f64>,
) -> HashMap<&'a str, (f64, f64)> {
    let mut sectors: HashMap<&'a str, (f64, f64)> = HashMap::new();
    // Pre-order puts every child after its parent, so reverse order sees children first.
    for &id in order.iter().rev() {
        let sector = match (children[id].first(), children[id].last()) {
            (Some(first), Some(last)) => (sectors[first].0, sectors[last].1),
            _ => (angles[id], angles[id]),
        };
        sectors.insert(id, sector);
    }
    sectors
}

/// Walks the tree parents-first, fixing each child's angle before its own children are placed.
struct BranchPlacer<'a, 'b> {
    children: &'b HashMap<&'a str, Vec<&'a str>>,
    sectors: &'b HashMap<&'a str, (f64, f64)>,
    polar: Polar<'a>,
}

impl<'a> BranchPlacer<'a, '_> {
    /// Set the angle of every child of `parent`, then recurse into each child.
    fn place_below(&mut self, parent: &'a str) {
        let children = self.children;
        for &kid in &children[&parent] {
            let angle = self.clear_angle(parent, kid, &children[&parent]);
            self.polar.angles.insert(kid, angle);
            self.place_below(kid);
        }
    }

    /// First candidate angle whose arm to `kid` clears its siblings, else the equal-angle midpoint.
    fn clear_angle(&self, parent: &'a str, kid: &'a str, kids: &[&'a str]) -> f64 {
        let (first, last) = self.sectors[&kid];
        if last <= first {
            return first;
        }
        BRANCH_ANGLE_FRACTIONS
            .iter()
            .map(|fraction| first + fraction * (last - first))
            .find(|&angle| !self.crosses_siblings(parent, kid, angle, kids))
            .unwrap_or((first + last) / 2.0)
    }

    /// Whether the arm from `parent` to `kid` at `angle` crosses an arm in a sibling's subtree.
    fn crosses_siblings(
        &self,
        parent: &'a str,
        kid: &'a str,
        angle: f64,
        kids: &[&'a str],
    ) -> bool {
        let parent_angle = self.polar.angles[parent];
        let (wedge_lo, wedge_hi) = (parent_angle.min(angle), parent_angle.max(angle));
        // Siblings are in angular order, so only those whose sector overlaps the arm's span can cross it.
        let start = kids.partition_point(|sib| self.sectors[sib].1 < wedge_lo);
        let end = kids
            .partition_point(|sib| self.sectors[sib].0 <= wedge_hi)
            .max(start);
        let chord = (
            self.polar.point(parent),
            self.polar.at(self.polar.radii[kid], angle),
        );
        kids[start..end]
            .iter()
            .filter(|&&sib| sib != kid)
            .any(|&sib| self.subtree_arms_cross(sib, chord))
    }

    /// Whether an arm from `sib` to its children or grandchildren crosses `chord`.
    fn subtree_arms_cross(&self, sib: &'a str, chord: ((f64, f64), (f64, f64))) -> bool {
        let sib_point = self.polar.point(sib);
        self.children[&sib].iter().any(|&child| {
            let child_point = self.polar.point(child);
            segments_cross(chord, (sib_point, child_point))
                || self.children[&child].iter().any(|&grandchild| {
                    segments_cross(chord, (child_point, self.polar.point(grandchild)))
                })
        })
    }
}

/// Whether segments `a` and `b` cross at a point interior to both; shared endpoints do not count.
fn segments_cross(a: ((f64, f64), (f64, f64)), b: ((f64, f64), (f64, f64))) -> bool {
    let (a_start, a_end) = a;
    let (b_start, b_end) = b;
    let side_of_a = (
        orientation(a_start, a_end, b_start),
        orientation(a_start, a_end, b_end),
    );
    let side_of_b = (
        orientation(b_start, b_end, a_start),
        orientation(b_start, b_end, a_end),
    );
    side_of_a.0 * side_of_a.1 < 0.0 && side_of_b.0 * side_of_b.1 < 0.0
}

/// Signed area of the triangle `p`, `q`, `r`: positive when `r` lies left of the line `p`→`q`.
fn orientation(p: (f64, f64), q: (f64, f64), r: (f64, f64)) -> f64 {
    (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
}

/// Reject angle settings that cannot produce a valid layout.
pub(super) fn validate_angles(total_angle: f64, start_angle: f64) -> Result<(), String> {
    if !(total_angle > 0.0 && total_angle <= 360.0) {
        return Err(format!(
            "total_angle must be in (0, 360], got {total_angle}"
        ));
    }
    if !start_angle.is_finite() {
        return Err(format!("start_angle must be finite, got {start_angle}"));
    }
    Ok(())
}

/// Radius of the leaf ring, leaving room outside it for the tip labels, value band, axis labels, and plot padding.
fn outer_radius(width: f64, height: f64, bands: TreeBands) -> f64 {
    let half = width.min(height) / 2.0;
    (half - bands.total_px() - PADDING_PX).max(0.0)
}

/// Scale each node's cumulative depth onto `[hole, outer]`, so the root sits at `hole`.
fn radii_by_id<'a>(
    order: &[&'a str],
    depths: &HashMap<String, f64>,
    hole: f64,
    outer: f64,
) -> HashMap<&'a str, f64> {
    let hole = hole.min(outer);
    let max_depth = depths.values().copied().fold(0.0, f64::max);
    order
        .iter()
        .map(|&id| {
            let radius = if max_depth > 0.0 {
                hole + depths[id] / max_depth * (outer - hole)
            } else {
                hole
            };
            (id, radius)
        })
        .collect()
}

/// Centre and per-taxon polar coordinates for one layout.
struct Polar<'a> {
    centre: (f64, f64),
    radii: HashMap<&'a str, f64>,
    angles: HashMap<&'a str, f64>,
}

impl Polar<'_> {
    /// Pixel position at `radius` along `angle` (radians) from the centre.
    fn at(&self, radius: f64, angle: f64) -> (f64, f64) {
        (
            self.centre.0 + radius * angle.cos(),
            self.centre.1 + radius * angle.sin(),
        )
    }

    /// Pixel position of a taxon.
    fn point(&self, taxon_id: &str) -> (f64, f64) {
        self.at(self.radii[taxon_id], self.angles[taxon_id])
    }
}

/// Build the pixel geometry and link paths for one taxon.
fn polar_node(
    taxon_id: &str,
    topo: &Topology<'_>,
    polar: &Polar<'_>,
    connector: Connector,
) -> LayoutNode {
    let (x, y) = polar.point(taxon_id);
    let kids = &topo.children[taxon_id];
    let bar_path = match (connector, kids.first(), kids.last()) {
        (Connector::Arc, Some(first), Some(last)) if polar.radii[taxon_id] > 0.0 => {
            Some(arc_path(taxon_id, first, last, polar))
        }
        _ => None,
    };
    LayoutNode {
        taxon_id: taxon_id.to_string(),
        x,
        y,
        is_leaf: kids.is_empty(),
        arm_path: match topo.parent_of.get(taxon_id) {
            Some(parent) => Some(arm_path(taxon_id, parent, polar, connector)),
            None => root_arm_path(taxon_id, polar, connector),
        },
        bar_path,
    }
}

/// Stub from the centre to the root, so a circular root with a centre hole is visible.
///
/// Only arc layouts with a non-zero hole need it. Radial layouts put the root on the centre.
fn root_arm_path(taxon_id: &str, polar: &Polar<'_>, connector: Connector) -> Option<String> {
    if !matches!(connector, Connector::Arc) || polar.radii[taxon_id] <= 0.0 {
        return None;
    }
    let (x, y) = polar.point(taxon_id);
    let (centre_x, centre_y) = polar.centre;
    Some(format!("M{centre_x:.2},{centre_y:.2}L{x:.2},{y:.2}"))
}

/// Path from the parent toward this taxon.
///
/// Arcs leave the parent's radius on this taxon's angle, so the stub is radial.
/// Rays join the parent's point and this taxon's point directly.
fn arm_path(taxon_id: &str, parent_id: &str, polar: &Polar<'_>, connector: Connector) -> String {
    let (x, y) = polar.point(taxon_id);
    let (start_x, start_y) = match connector {
        Connector::Arc => polar.at(polar.radii[parent_id], polar.angles[taxon_id]),
        Connector::Ray => polar.point(parent_id),
    };
    format!("M{start_x:.2},{start_y:.2}L{x:.2},{y:.2}")
}

/// Arc at this taxon's radius from its first child's angle to its last child's angle.
fn arc_path(taxon_id: &str, first_id: &str, last_id: &str, polar: &Polar<'_>) -> String {
    let radius = polar.radii[taxon_id];
    let (start_x, start_y) = polar.at(radius, polar.angles[first_id]);
    let (end_x, end_y) = polar.at(radius, polar.angles[last_id]);
    let large_arc = u8::from(polar.angles[last_id] - polar.angles[first_id] > PI);
    format!(
        "M{start_x:.2},{start_y:.2}A{radius:.2},{radius:.2} 0 {large_arc} 1 {end_x:.2},{end_y:.2}"
    )
}

/// The Vega alignment that puts a label's far (outer) end at its anchor.
///
/// This is the opposite of the near-end alignment from [`label_orientation`].
fn far_end_align(near_align: &str) -> &'static str {
    if near_align == "left" {
        "right"
    } else {
        "left"
    }
}

/// Rotation in degrees and alignment for a tip label at `angle` radians.
///
/// `Flip` turns labels on the left half around, so the text stays upright and is
/// aligned to the anchor's inner side. `Continuous` keeps the radial rotation on
/// every half, so the left half reads upside down.
pub(super) fn label_orientation(angle: f64, orientation: LabelOrientation) -> (f64, &'static str) {
    let degrees = angle.to_degrees();
    match orientation {
        LabelOrientation::Continuous => (degrees.rem_euclid(360.0), "left"),
        LabelOrientation::Flip if angle.cos() < 0.0 => {
            ((degrees + 180.0).rem_euclid(360.0), "right")
        }
        LabelOrientation::Flip => (degrees.rem_euclid(360.0), "left"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_layout::Band;
    use crate::report::tree_layout::TipBandOrder;
    use crate::report::tree_phylopic::{CreditMode, PhylopicTrack};
    use proptest::prelude::*;

    #[test]
    fn far_end_align_flips_the_near_end_alignment() {
        assert_eq!(far_end_align("left"), "right");
        assert_eq!(far_end_align("right"), "left");
    }

    const WIDTH: f64 = 800.0;
    const HEIGHT: f64 = 600.0;

    fn tree_node(
        taxon_id: &str,
        parent_id: Option<&str>,
        branch_length: Option<f64>,
    ) -> TreeLayoutNode {
        TreeLayoutNode {
            taxon_id: taxon_id.to_string(),
            parent_id: parent_id.map(str::to_string),
            branch_length,
        }
    }

    /// Root `r` with leaves `a` and `b`; `a` is internal with leaves `a1` and `a2`.
    fn nested_tree() -> Vec<TreeLayoutNode> {
        vec![
            tree_node("r", None, None),
            tree_node("a", Some("r"), Some(1.0)),
            tree_node("a1", Some("a"), Some(1.0)),
            tree_node("a2", Some("a"), Some(1.0)),
            tree_node("b", Some("r"), Some(1.0)),
        ]
    }

    /// Root `r` with four unit-length leaves `a`, `b`, `c`, `d`.
    fn four_leaves() -> Vec<TreeLayoutNode> {
        vec![
            tree_node("r", None, None),
            tree_node("a", Some("r"), Some(1.0)),
            tree_node("b", Some("r"), Some(1.0)),
            tree_node("c", Some("r"), Some(1.0)),
            tree_node("d", Some("r"), Some(1.0)),
        ]
    }

    fn by_id<'a>(laid_out: &'a [LayoutNode], taxon_id: &str) -> &'a LayoutNode {
        laid_out.iter().find(|n| n.taxon_id == taxon_id).unwrap()
    }

    fn centre() -> (f64, f64) {
        (WIDTH / 2.0, HEIGHT / 2.0)
    }

    /// Label band only, with no value or axis band: the layout the tests were written against.
    fn label_bands() -> TreeBands {
        TreeBands {
            bands: vec![Band {
                kind: BandKind::Label,
                px: 0.25 * WIDTH.min(HEIGHT) / 2.0,
            }],
        }
    }

    /// Lay out with the default, unaligned tip placement.
    fn polar(
        nodes: &[TreeLayoutNode],
        total_angle: f64,
        start_angle: f64,
        connector: Connector,
    ) -> Result<Vec<LayoutNode>, String> {
        let sweep = PolarSweep {
            total_angle,
            start_angle,
            connector,
            hole_px: 0.0,
        };
        layout_polar(
            nodes,
            WIDTH,
            HEIGHT,
            sweep,
            TipAlignment::None,
            label_bands(),
            &HashMap::new(),
        )
    }

    /// Pairs of parent-to-child arms that cross in the laid-out tree.
    fn arm_crossings(nodes: &[TreeLayoutNode], laid_out: &[LayoutNode]) -> usize {
        let positions: HashMap<&str, (f64, f64)> = laid_out
            .iter()
            .map(|node| (node.taxon_id.as_str(), (node.x, node.y)))
            .collect();
        let arms: Vec<_> = nodes
            .iter()
            .filter_map(|node| {
                let parent = node.parent_id.as_deref()?;
                Some((positions[parent], positions[node.taxon_id.as_str()]))
            })
            .collect();
        let mut crossings = 0;
        for (index, first) in arms.iter().enumerate() {
            crossings += arms[index + 1..]
                .iter()
                .filter(|second| segments_cross(*first, **second))
                .count();
        }
        crossings
    }

    /// Deterministic random tree of `size` nodes, each attached to a random earlier node.
    fn random_tree(seed: u64, size: usize) -> Vec<TreeLayoutNode> {
        let mut state = seed;
        let mut nodes = vec![tree_node("n0", None, None)];
        for index in 1..size {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let parent = (state >> 33) as usize % index;
            nodes.push(tree_node(
                &format!("n{index}"),
                Some(&format!("n{parent}")),
                Some(1.0),
            ));
        }
        nodes
    }

    #[test]
    fn radial_arms_do_not_cross_on_random_trees() {
        for seed in 0..200 {
            let nodes = random_tree(seed, 60);
            let laid_out = polar(&nodes, 360.0, -90.0, Connector::Ray).unwrap();
            assert_eq!(
                arm_crossings(&nodes, &laid_out),
                0,
                "seed {seed} has crossing arms"
            );
        }
    }

    #[test]
    fn segments_cross_only_for_interior_intersections() {
        assert!(segments_cross(
            ((0.0, 0.0), (2.0, 2.0)),
            ((0.0, 2.0), (2.0, 0.0))
        ));
        assert!(!segments_cross(
            ((0.0, 0.0), (1.0, 0.0)),
            ((0.0, 1.0), (1.0, 1.0))
        ));
        assert!(!segments_cross(
            ((0.0, 0.0), (1.0, 1.0)),
            ((1.0, 1.0), (2.0, 0.0))
        ));
    }

    fn radius_of(point: &LayoutNode) -> f64 {
        let (cx, cy) = centre();
        (point.x - cx).hypot(point.y - cy)
    }

    fn angle_of(point: &LayoutNode) -> f64 {
        let (cx, cy) = centre();
        (point.y - cy).atan2(point.x - cx)
    }

    #[test]
    fn root_sits_at_centre() {
        let laid_out = polar(&four_leaves(), 360.0, -90.0, Connector::Arc).unwrap();
        let root = by_id(&laid_out, "r");
        let (cx, cy) = centre();
        assert!((root.x - cx).abs() < 1e-9);
        assert!((root.y - cy).abs() < 1e-9);
    }

    #[test]
    fn heavier_leaf_spaces_its_neighbours_proportionally() {
        let weights = HashMap::from([("a".to_string(), 3.0)]);
        let sweep = PolarSweep {
            total_angle: 360.0,
            start_angle: -90.0,
            connector: Connector::Arc,
            hole_px: 0.0,
        };
        let laid_out = layout_polar(
            &four_leaves(),
            WIDTH,
            HEIGHT,
            sweep,
            TipAlignment::None,
            label_bands(),
            &weights,
        )
        .unwrap();
        let full_turn = 2.0 * PI;
        let to_a = angle_of(by_id(&laid_out, "a"));
        let to_b = angle_of(by_id(&laid_out, "b"));
        let to_c = angle_of(by_id(&laid_out, "c"));
        assert!((to_b - to_a - full_turn * 2.0 / 6.0).abs() < 1e-9);
        assert!((to_c - to_b - full_turn / 6.0).abs() < 1e-9);
    }

    #[test]
    fn centre_hole_keeps_root_off_the_centre() {
        let sweep = PolarSweep {
            total_angle: 360.0,
            start_angle: -90.0,
            connector: Connector::Arc,
            hole_px: CENTRE_HOLE_PX,
        };
        let laid_out = layout_polar(
            &four_leaves(),
            WIDTH,
            HEIGHT,
            sweep,
            TipAlignment::None,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();
        assert!((radius_of(by_id(&laid_out, "r")) - CENTRE_HOLE_PX).abs() < 1e-9);
        let outer = outer_radius(WIDTH, HEIGHT, label_bands());
        for leaf in laid_out.iter().filter(|n| n.is_leaf) {
            assert!((radius_of(leaf) - outer).abs() < 1e-9);
        }
    }

    #[test]
    fn radius_scales_with_cumulative_depth() {
        let nodes = vec![
            tree_node("r", None, None),
            tree_node("a", Some("r"), Some(1.0)),
            tree_node("a1", Some("a"), Some(1.0)),
            tree_node("b", Some("r"), Some(3.0)),
        ];
        let laid_out = polar(&nodes, 360.0, -90.0, Connector::Arc).unwrap();
        let outer = outer_radius(WIDTH, HEIGHT, label_bands());
        assert!((radius_of(by_id(&laid_out, "b")) - outer).abs() < 1e-9);
        assert!((radius_of(by_id(&laid_out, "a1")) - outer * 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn track_arc_px_for_a_phylopic_track_shrinks_as_the_image_grows_but_stays_positive() {
        let options = TreeRenderOptions::default();
        let nodes = Map::new();
        let arc_for = |size_px: f64| {
            let tracks = [TreeTrack::Phylopic(PhylopicTrack {
                rank: "genus".to_string(),
                size_px,
                credits: CreditMode::Footer,
                rotate: false,
                color: None,
                tip_color_by: None,
            })];
            polar_track_arc_px(&nodes, (1200.0, 1200.0), 330.0, None, &options, &tracks, 0).unwrap()
        };
        let small = arc_for(30.0);
        let large = arc_for(80.0);
        assert!(large > 0.0, "arc at 80 px was {large}");
        assert!(
            large < small,
            "arc at 80 px ({large}) should be below arc at 30 px ({small})"
        );
    }

    #[test]
    fn leaves_stay_within_total_angle_span() {
        let laid_out = polar(&four_leaves(), 90.0, -90.0, Connector::Arc).unwrap();
        let start = (-90.0_f64).to_radians();
        let span = 90.0_f64.to_radians();
        for leaf in laid_out.iter().filter(|n| n.is_leaf) {
            let offset = (angle_of(leaf) - start).rem_euclid(2.0 * PI);
            assert!(
                offset > 0.0 && offset < span,
                "offset {offset} outside span"
            );
        }
    }

    #[test]
    fn radial_leaves_stay_within_partial_total_angle_span() {
        let laid_out = polar(&four_leaves(), 300.0, 90.0, Connector::Ray).unwrap();
        let start = 90.0_f64.to_radians();
        let span = 300.0_f64.to_radians();
        for leaf in laid_out.iter().filter(|n| n.is_leaf) {
            let offset = (angle_of(leaf) - start).rem_euclid(2.0 * PI);
            assert!(
                offset > 0.0 && offset < span,
                "offset {offset} outside span"
            );
        }
    }

    #[test]
    fn start_angle_places_first_leaf_at_three_oclock() {
        let nodes = vec![
            tree_node("r", None, None),
            tree_node("a", Some("r"), Some(1.0)),
            tree_node("b", Some("r"), Some(1.0)),
        ];
        let laid_out = polar(&nodes, 360.0, -90.0, Connector::Arc).unwrap();
        let first = by_id(&laid_out, "a");
        let second = by_id(&laid_out, "b");
        let (cx, cy) = centre();
        assert!((first.y - cy).abs() < 1e-9);
        assert!(first.x > cx);
        assert!(second.x < cx);
    }

    #[test]
    fn labels_on_left_half_are_flipped() {
        let (rotation, align) = label_orientation(0.0, LabelOrientation::Flip);
        assert_eq!(align, "left");
        assert!(rotation.abs() < 1e-9);

        let (rotation, align) = label_orientation(PI, LabelOrientation::Flip);
        assert_eq!(align, "right");
        let normalised = rotation.rem_euclid(360.0);
        assert!(normalised < 1e-9 || 360.0 - normalised < 1e-9);
    }

    #[test]
    fn continuous_labels_keep_radial_rotation_on_left_half() {
        let (rotation, align) = label_orientation(PI, LabelOrientation::Continuous);
        assert_eq!(align, "left");
        assert!((rotation - 180.0).abs() < 1e-9);
    }

    #[test]
    fn circular_uses_arcs_and_radial_uses_rays() {
        let circ = polar(&nested_tree(), 360.0, -90.0, Connector::Arc).unwrap();
        assert!(by_id(&circ, "a").bar_path.as_deref().unwrap().contains('A'));
        assert!(by_id(&circ, "r").bar_path.is_none());

        let rays = polar(&nested_tree(), 360.0, -90.0, Connector::Ray).unwrap();
        assert!(rays.iter().all(|n| n.bar_path.is_none()));
        assert!(rays
            .iter()
            .filter_map(|n| n.arm_path.as_deref())
            .all(|path| !path.contains('A')));
    }

    #[test]
    fn root_arm_stubs_from_centre_only_for_circular_layouts_with_a_hole() {
        let sweep = PolarSweep {
            total_angle: 360.0,
            start_angle: -90.0,
            connector: Connector::Arc,
            hole_px: 50.0,
        };
        let circ = layout_polar(
            &four_leaves(),
            WIDTH,
            HEIGHT,
            sweep,
            TipAlignment::None,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();
        let (cx, cy) = centre();
        let stub = by_id(&circ, "r").arm_path.as_deref().unwrap();
        assert!(stub.starts_with(&format!("M{cx:.2},{cy:.2}L")));

        let solid = polar(&four_leaves(), 360.0, -90.0, Connector::Arc).unwrap();
        assert!(by_id(&solid, "r").arm_path.is_none());

        let radial = polar(&four_leaves(), 360.0, -90.0, Connector::Ray).unwrap();
        assert!(by_id(&radial, "r").arm_path.is_none());
    }

    #[test]
    fn rejects_invalid_angles() {
        let nodes = four_leaves();
        assert!(polar(&nodes, 0.0, -90.0, Connector::Arc).is_err());
        assert!(polar(&nodes, 400.0, -90.0, Connector::Arc).is_err());
        assert!(polar(&nodes, 360.0, f64::NAN, Connector::Ray).is_err());
    }

    #[test]
    fn tips_alignment_puts_every_leaf_on_outer_ring() {
        let sweep = PolarSweep {
            total_angle: 360.0,
            start_angle: -90.0,
            connector: Connector::Arc,
            hole_px: 0.0,
        };
        let laid_out = layout_polar(
            &nested_tree(),
            WIDTH,
            HEIGHT,
            sweep,
            TipAlignment::Tips,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();
        let outer = outer_radius(WIDTH, HEIGHT, label_bands());
        for leaf in laid_out.iter().filter(|n| n.is_leaf) {
            assert!((radius_of(leaf) - outer).abs() < 1e-9);
        }
    }

    #[test]
    fn labels_alignment_places_labels_on_ring_with_leaders() {
        let tree_nodes = json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 3.0}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = circ_tree_vega(
            map,
            800,
            600,
            None,
            360.0,
            -90.0,
            None,
            &[],
            TreeRenderOptions::with_alignment(TipAlignment::Labels),
        )
        .unwrap();

        let tips = spec["data"][1]["values"].as_array().unwrap();
        let leaders = spec["data"][2]["values"].as_array().unwrap();
        let (cx, cy) = centre();
        assert_eq!(leaders.len(), 2);
        let radii: Vec<f64> = tips
            .iter()
            .map(|tip| {
                let x = tip["x"].as_f64().unwrap();
                let y = tip["y"].as_f64().unwrap();
                (x - cx).hypot(y - cy)
            })
            .collect();
        assert_eq!(radii.len(), 2);
        assert!((radii[0] - radii[1]).abs() < 1e-6);
    }

    #[test]
    fn value_first_places_labels_on_shared_ring_with_leaders() {
        let tree_nodes = json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 3.0}
        });
        let map = tree_nodes.as_object().unwrap();
        let options = TreeRenderOptions {
            band_order: TipBandOrder::ValueFirst,
            ..TreeRenderOptions::default()
        };

        let spec = circ_tree_vega(map, 800, 600, None, 360.0, -90.0, None, &[], options).unwrap();

        let tips = spec["data"][1]["values"].as_array().unwrap();
        let leaders = spec["data"][2]["values"].as_array().unwrap();
        let (cx, cy) = centre();
        assert_eq!(leaders.len(), 2);
        let radii: Vec<f64> = tips
            .iter()
            .map(|tip| (tip["x"].as_f64().unwrap() - cx).hypot(tip["y"].as_f64().unwrap() - cy))
            .collect();
        assert!((radii[0] - radii[1]).abs() < 1e-6);
    }

    #[test]
    fn settled_label_band_matches_fitted_labels() {
        let tree_nodes = json!({
            "r": {"scientific_name": "Root", "children": {"a": true, "b": true, "c": true}},
            "a": {"scientific_name": "Short", "children": {}},
            "b": {"scientific_name": "A considerably longer tip label", "children": {}},
            "c": {"scientific_name": "Medium length", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();
        let leaves = ["a", "b", "c"];
        let sweep = PolarSweep {
            total_angle: 360.0,
            start_angle: -90.0,
            connector: Connector::Arc,
            hole_px: CENTRE_HOLE_PX,
        };
        for cap_px in [120.0, 60.0] {
            let (metrics, labels) = size_polar_layout(
                map,
                &leaves,
                (WIDTH, HEIGHT),
                sweep,
                &TreeRenderOptions::default(),
                true,
                true,
                &[],
                cap_px,
            )
            .unwrap();
            assert!(labels.widest_px <= cap_px);
            let band = label_band_px(labels.widest_px);
            assert!((metrics.bands.px(BandKind::Label) - band).abs() < BAND_SETTLE_PX);
        }
    }

    #[test]
    fn arm_start_sits_on_parent_ring_for_arcs() {
        let start = arm_start((100.0, 0.0), (0.0, 200.0), (0.0, 0.0), Connector::Arc).unwrap();
        assert!(start.0.abs() < 1e-9);
        assert!((start.1 - 100.0).abs() < 1e-9);
    }

    #[test]
    fn arm_start_is_the_parent_point_for_rays() {
        let start = arm_start((1.0, 2.0), (3.0, 4.0), (0.0, 0.0), Connector::Ray);
        assert_eq!(start, Some((1.0, 2.0)));
    }

    #[test]
    fn arm_label_row_ends_text_at_the_node() {
        let row = arm_label_row(
            "Canidae",
            (0.0, 0.0),
            (200.0, 0.0),
            10.0,
            LabelOrientation::Flip,
            false,
        )
        .unwrap();
        assert!((row["x"].as_f64().unwrap() - (200.0 - LABEL_OFFSET_PX)).abs() < 1e-9);
        assert_eq!(row["label"], "Canidae");
        assert_eq!(row["angle"], 0.0);
        assert_eq!(row["align"], "right");
    }

    #[test]
    fn arm_label_row_is_none_when_arm_is_too_short() {
        let row = arm_label_row(
            "Canidae",
            (0.0, 0.0),
            (10.0, 0.0),
            10.0,
            LabelOrientation::Flip,
            false,
        );
        assert!(row.is_none());
    }

    #[test]
    fn arm_label_row_keeps_full_name_on_a_short_arm() {
        let row = arm_label_row(
            "Canidae",
            (0.0, 0.0),
            (10.0, 0.0),
            10.0,
            LabelOrientation::Flip,
            true,
        );
        assert_eq!(row.unwrap()["label"], "Canidae");
    }

    proptest! {
        #[test]
        fn leaves_stay_inside_outer_ring(
            leaf_count in 1usize..40,
            total in 1.0f64..=360.0,
            start in -720.0f64..720.0,
        ) {
            let mut nodes = vec![tree_node("root", None, None)];
            nodes.extend((0..leaf_count).map(|i| {
                tree_node(&format!("t{i:02}"), Some("root"), Some(1.0 + i as f64))
            }));
            let laid_out = polar(&nodes, total, start, Connector::Arc).unwrap();
            let outer = outer_radius(WIDTH, HEIGHT, label_bands());
            for leaf in laid_out.iter().filter(|n| n.is_leaf) {
                prop_assert!(radius_of(leaf) <= outer + 1e-6);
            }
        }
    }
}
