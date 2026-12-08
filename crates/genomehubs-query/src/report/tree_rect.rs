//! Rectangular cladogram geometry and Vega v6 marks for tree reports.
//!
//! Horizontal position is the cumulative branch length scaled across the plot
//! area, so default lengths give hop depth. Tips share the vertical range evenly
//! in depth-first order, and an internal node sits midway between its first and
//! last child. Coordinates are pixels, so the Vega spec needs no scales.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Map, Value};

use super::plot_spec::AxisMeta;
use super::tree_bars::{
    bar_thickness_px, category_bar_color, longest_label_px, shows_gridlines, tree_bands,
    value_marks, BandShape, ValueBand, ValueMarks, TICK_OFFSET_PX,
};
use super::tree_category::{category_marks, link_rows, parent_by_child, BoxShape};
use super::tree_layout::{
    check_band_budget, cumulative_depths, label_band_px, label_cap_px, label_width_px,
    tip_aligned_depths, truncate_label, ultrametric_depths, BandKind, TipAlignment, TreeBands,
    TreeLayoutNode, TreeRenderOptions, AUTO_LABEL_SHARE,
};
use super::tree_stacked::{largest_tip_total, stacked_axis};
use super::tree_track::{
    add_tracks, draws_axis, label_colors, legacy_value_axis, track_widths, LabelAlign, TrackInputs,
    TreeTrack,
};
use super::tree_wedge::{
    insert_wedges, leaf_positions, resolve_leaf_weights, tip_slot_px, wedge_half_heights,
    wedge_row, LeafTip,
};

/// Pixel margin between the plot edge and the outermost root, tips, and label band.
pub(super) const PADDING_PX: f64 = 10.0;
/// Pixel gap between a leaf and its tip label.
pub(super) const LABEL_OFFSET_PX: f64 = 4.0;
/// Pixel length of the root branch, drawn from the left padding to the root.
pub(super) const ROOT_BRANCH_PX: f64 = 12.0;
/// Smallest tip label font size in pixels; keeps the spec valid when rows are very tight.
const MIN_TIP_FONT_PX: f64 = 1.0;
/// Largest tip label font size in pixels.
const MAX_TIP_FONT_PX: f64 = 12.0;
/// Fraction of a leaf row that a tip label may fill vertically.
const TIP_ROW_FILL: f64 = 0.8;

/// Pixel geometry for one node of a rectangular cladogram.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    /// Taxon identifier.
    pub taxon_id: String,
    /// Horizontal position in pixels.
    pub x: f64,
    /// Vertical position in pixels.
    pub y: f64,
    /// Whether the node has no children.
    pub is_leaf: bool,
    /// Horizontal arm from the parent's x to this node's x at this node's y; the root's arm runs from the left padding.
    pub arm_path: Option<String>,
    /// Vertical bar at this node's x spanning its first to last child; `None` for tips.
    pub bar_path: Option<String>,
}

/// Lookup tables shared by every node while building the layout.
struct Geometry<'a> {
    children: HashMap<&'a str, Vec<&'a str>>,
    parent_of: HashMap<&'a str, &'a str>,
    x_by_id: HashMap<&'a str, f64>,
    y_by_id: HashMap<&'a str, f64>,
}

/// Lay out a rectangular cladogram for a plot of `width` by `height` pixels.
///
/// `bands` reserves the label column and value band on the right, so the tree
/// spans the width that remains. `leaf_weights` sets each leaf's share of the height,
/// keyed by taxon ID; leaves missing from it weigh `1`, which gives even spacing.
/// Returns nodes in depth-first order with children
/// sorted by `taxon_id`. Empty input gives an empty layout. Returns an error when
/// the tree has no single root or a branch length is invalid.
pub fn layout_rectangular(
    nodes: &[TreeLayoutNode],
    width: f64,
    height: f64,
    alignment: TipAlignment,
    bands: TreeBands,
    leaf_weights: &HashMap<String, f64>,
) -> Result<Vec<LayoutNode>, String> {
    if nodes.is_empty() {
        return Ok(Vec::new());
    }
    let topo = topology(nodes, alignment)?;
    let y_span = (height - 2.0 * PADDING_PX).max(0.0);
    let leaf_order: Vec<&str> = topo
        .order
        .iter()
        .copied()
        .filter(|id| topo.children[id].is_empty())
        .collect();
    let positions = leaf_positions(&leaf_weight_vec(&leaf_order, leaf_weights));
    let y_by_id = spread_positions(&topo.order, &topo.children, |row, _| {
        PADDING_PX + positions.fractions[row] * y_span
    });
    let geometry = Geometry {
        x_by_id: horizontal_positions(nodes, &topo.depths, width, &bands),
        y_by_id,
        parent_of: topo.parent_of,
        children: topo.children,
    };
    Ok(topo
        .order
        .iter()
        .map(|id| rect_node(id, &geometry))
        .collect())
}

/// Font size in pixels for a tip label given the spacing between neighbouring leaves.
pub(super) fn tip_font_for_row(row_px: f64) -> f64 {
    (row_px * TIP_ROW_FILL).clamp(MIN_TIP_FONT_PX, MAX_TIP_FONT_PX)
}

/// Font size in pixels for tip labels, shrinking as leaf rows get tighter.
pub fn tip_font_size(height: f64, leaf_count: usize) -> f64 {
    if leaf_count <= 1 {
        return MAX_TIP_FONT_PX;
    }
    tip_font_for_row((height - 2.0 * PADDING_PX) / (leaf_count - 1) as f64)
}

/// Build layout nodes from a `treeNodes` object, taking each parent from its `children`.
///
/// A node's optional numeric `branch_length` is used as its edge length.
pub fn layout_nodes_from_tree_nodes(tree_nodes: &Map<String, Value>) -> Vec<TreeLayoutNode> {
    let parent_of = parent_by_child(tree_nodes);
    tree_nodes
        .iter()
        .map(|(taxon_id, node)| TreeLayoutNode {
            taxon_id: taxon_id.clone(),
            parent_id: parent_of
                .get(taxon_id.as_str())
                .map(|parent| (*parent).to_string()),
            branch_length: node.get("branch_length").and_then(Value::as_f64),
        })
        .collect()
}

/// Build a Vega v6 specification for a rectangular cladogram from a `treeNodes` object.
///
/// Elbow connectors are emitted as `links` and tip labels as `tips`, both in pixels.
/// Tip labels are truncated to `options.tip_label_width`, and the label band is sized
/// to the widest fitted label. Each track in `tracks` gets its own band beside the tips, in
/// list order. When `value_axis` is given, value bars or the color ramp sit in their
/// band beyond the tips. Bands are ordered by `options.band_order`.
/// Returns an error when the tree has no single root or a branch length is invalid.
pub fn rect_tree_vega(
    tree_nodes: &Map<String, Value>,
    width: u64,
    height: u64,
    title: Option<&str>,
    value_axis: Option<&AxisMeta>,
    tracks: &[TreeTrack],
    options: TreeRenderOptions,
) -> Result<Value, String> {
    let (plot_width, plot_height) = (width as f64, height as f64);
    let nodes = layout_nodes_from_tree_nodes(tree_nodes);
    let leaves = leaf_ids(&nodes);
    let leaf_count = leaves.len();
    let legacy_axis = legacy_value_axis(value_axis, tracks);
    let has_axis = draws_axis(tracks, &options, legacy_axis.is_some());
    let tick_label_px = longest_tick_label_px(legacy_axis, tracks, tree_nodes, &leaves, &options);
    let tree_height = rect_tree_height(
        plot_height,
        leaf_count,
        has_axis,
        options.axis_font_px(),
        tick_label_px,
    );
    let font_size = options.tip_font_px(|| tip_font_size(tree_height, leaf_count));
    let tip_states = leaf_tip_states(tree_nodes, &leaves);
    let span_px = (tree_height - 2.0 * PADDING_PX).max(0.0);
    let weights = resolve_leaf_weights(
        &tip_states,
        options.wedge_scale,
        options.wedge_max_multiple,
        span_px,
        font_size,
    );
    let collapsed_ids = collapsed_leaf_ids(&tip_states);
    let (_, tip_slots) = tip_slot_px(&tip_states, &weights, span_px);
    let options = TreeRenderOptions {
        tip_slots,
        ..options
    };
    let cap_px = label_cap_px(options.tip_label_width_px(), plot_width, AUTO_LABEL_SHARE);
    let labels = fit_tip_labels(tree_nodes, &leaves, font_size, cap_px);
    let labels = TipLabels {
        colors: label_colors(
            options.label_slot.as_ref(),
            tree_nodes,
            &leaves,
            &options.theme.text,
        ),
        ..labels
    };
    // Ticks sit below the lowest tip, so the tree reserves their space instead of the band.
    let band_options = TreeRenderOptions {
        reserve_axis_labels: false,
        ..options.clone()
    };
    let bands = tree_bands(
        label_band_px(labels.widest_px),
        plot_width,
        &band_options,
        legacy_axis.is_some(),
        &track_widths(tracks, plot_width),
    );
    check_band_budget(&bands, plot_width - 2.0 * PADDING_PX)?;
    let rect_nodes = layout_rectangular(
        &nodes,
        plot_width,
        tree_height,
        options.alignment,
        bands.clone(),
        &weights,
    )?;
    let links = link_rows(
        &rect_nodes,
        tree_nodes,
        options.category_display,
        &options.theme.tree_lines,
    );
    let (tips, leaders) = rect_tip_marks(
        &rect_nodes,
        plot_width,
        &bands,
        options.labels_in_column(),
        options
            .label_slot
            .as_ref()
            .is_some_and(|slot| slot.align == Some(LabelAlign::Right)),
        &labels,
        &options.theme.leader,
    );
    let sizes = SpecSizes {
        font_px: font_size,
        line_px: options.line_thickness(),
        leader_px: options.leader_width(),
        leader_dash: options.leader_dash(),
    };
    let mut spec = tree_vega_spec(links, leaders, tips, width, height, title, sizes);
    if options.internal_labels {
        let internal_px = options.internal_font_px(font_size);
        let rows = internal_label_rows(
            tree_nodes,
            &rect_nodes,
            internal_px,
            options.internal_full_names,
        );
        insert_internal_labels(&mut spec, rows, internal_px);
    }
    let wedges = rect_wedge_rows(
        &rect_nodes,
        &weights,
        &collapsed_ids,
        span_px,
        &leaf_parent_points(&rect_nodes, tree_nodes),
        &options.theme.wedge,
    );
    if !wedges.is_empty() {
        insert_wedges(&mut spec, wedges);
    }
    category_marks(
        tree_nodes,
        &rect_nodes,
        options.category_display,
        BoxShape::Rect,
        options.dot_style(),
    )
    .insert_into(&mut spec);
    let space = RectValueBand {
        plot_width,
        plot_height: tree_height,
        leaf_count,
        bands,
        bar_gap_px: options.bar_gap_px,
    };
    let leaf_tips = leaf_points(&rect_nodes);
    let inputs = TrackInputs {
        tree_nodes,
        tips: &leaf_tips,
        options: &options,
    };
    add_tracks(
        &mut spec,
        &inputs,
        tracks,
        &space.bands.spans(BandKind::Track),
        |offset, px, gap| rect_band_at(&space, offset, px, gap),
    );
    if let Some(axis) = legacy_axis {
        rect_value_marks(tree_nodes, &rect_nodes, axis, &space, &options)
            .insert_into(&mut spec, "");
    }
    Ok(spec)
}

/// Space a rectangular tree leaves for its value band.
#[derive(Debug, Clone)]
struct RectValueBand {
    plot_width: f64,
    plot_height: f64,
    leaf_count: usize,
    bands: TreeBands,
    bar_gap_px: Option<f64>,
}

/// Band geometry for `kind` in a rectangular layout, starting beyond the tips.
///
/// The band starts after any band nearer the tips in `options.band_order`, and spans the
/// leaves top to bottom.
fn rect_band(space: &RectValueBand, kind: BandKind) -> ValueBand {
    rect_band_at(
        space,
        space.bands.offset_px(kind),
        space.bands.px(kind),
        space.bar_gap_px,
    )
}

/// Band geometry starting `offset` pixels beyond the tips and `band_px` wide, with bars `bar_gap_px` apart.
///
/// The band spans the leaves top to bottom.
fn rect_band_at(
    space: &RectValueBand,
    offset: f64,
    band_px: f64,
    bar_gap_px: Option<f64>,
) -> ValueBand {
    let start_x = tip_edge_x(space.plot_width, &space.bands) + offset;
    let bottom = space.plot_height - PADDING_PX;
    let row_px = leaf_row_px(space.plot_height, space.leaf_count);
    ValueBand {
        shape: BandShape::Linear {
            start_x,
            top: PADDING_PX,
            bottom,
        },
        band_px,
        thickness_px: bar_thickness_px(row_px, bar_gap_px),
    }
}

/// Vertical distance between neighbouring leaves in an extent of `extent_px` pixels.
///
/// A single leaf gets the whole extent, since it sits alone.
fn leaf_row_px(extent_px: f64, leaf_count: usize) -> f64 {
    if leaf_count > 1 {
        (extent_px - 2.0 * PADDING_PX) / (leaf_count - 1) as f64
    } else {
        extent_px
    }
}

/// Height left for the tree when an axis is drawn below it.
///
/// The reserve covers half a leaf row, half the axis font (the gridline reach), the tick offset,
/// and the longest tick label, which runs down from its gridline. Returns `plot_height`
/// unchanged when no axis is drawn.
fn rect_tree_height(
    plot_height: f64,
    leaf_count: usize,
    has_axis: bool,
    axis_font_px: f64,
    longest_label_px: f64,
) -> f64 {
    if !has_axis {
        return plot_height;
    }
    let half_row_px = leaf_row_px(plot_height, leaf_count).max(1.0) / 2.0;
    let reserve_px = half_row_px + axis_font_px / 2.0 + TICK_OFFSET_PX + longest_label_px;
    (plot_height - reserve_px).max(0.0)
}

/// Pixel length of the longest tick label the rectangular tree draws below its tips.
///
/// Only axes that draw gridlines count, matching [`draws_axis`]. Stacked tracks are measured
/// with the same denominator used when they are drawn.
fn longest_tick_label_px(
    legacy_axis: Option<&AxisMeta>,
    tracks: &[TreeTrack],
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
    options: &TreeRenderOptions,
) -> f64 {
    let mut labels: Vec<String> = Vec::new();
    if let Some(axis) = legacy_axis.filter(|_| shows_gridlines(options.value_display)) {
        labels.extend(axis.tick_labels.iter().cloned());
    }
    for track in tracks {
        labels.extend(track_tick_labels(track, tree_nodes, leaves).unwrap_or_default());
    }
    longest_label_px(&labels, options.axis_font_px())
}

/// Tick labels that a track draws on its gridlined axis, or `None` when it draws none.
fn track_tick_labels(
    track: &TreeTrack,
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
) -> Option<Vec<String>> {
    match track {
        TreeTrack::Value(value) if shows_gridlines(value.display) => {
            value.axis.as_ref().map(|axis| axis.tick_labels.clone())
        }
        TreeTrack::Stacked(stacked) => {
            let largest_total = largest_tip_total(tree_nodes, leaves, stacked);
            stacked_axis(stacked.total, largest_total).map(|axis| axis.tick_labels)
        }
        _ => None,
    }
}

/// Value bars, whiskers, or ramp tiles for the leaves of a rectangular layout.
fn rect_value_marks(
    tree_nodes: &Map<String, Value>,
    rect_nodes: &[LayoutNode],
    axis: &AxisMeta,
    space: &RectValueBand,
    options: &TreeRenderOptions,
) -> ValueMarks {
    let tips = leaf_points(rect_nodes);
    value_marks(
        tree_nodes,
        &tips,
        axis,
        rect_band(space, BandKind::Value),
        options,
        category_bar_color(tree_nodes, &options.theme.default_bar),
    )
}

/// Tip label anchors and dotted leaders for the leaves of a rectangular layout.
///
/// Leaves without a fitted label get no tip or leader. When `in_column` is set every
/// label moves to the label column and a leader runs from its tip to that column.
/// Otherwise labels sit just past their tips.
fn rect_tip_marks(
    rect_nodes: &[LayoutNode],
    plot_width: f64,
    bands: &TreeBands,
    in_column: bool,
    right_aligned: bool,
    labels: &TipLabels,
    leader_color: &str,
) -> (Vec<Value>, Vec<Value>) {
    let label_x = label_column_x(plot_width, bands);
    let right_x = label_x + bands.px(BandKind::Label) - LABEL_OFFSET_PX;
    let mut leaders: Vec<Value> = Vec::new();
    let tips: Vec<Value> = rect_nodes
        .iter()
        .filter(|node| node.is_leaf)
        .filter_map(|node| {
            let text = labels.text.get(&node.taxon_id)?;
            let tip_x = node.x;
            let (x, align) = if in_column {
                let leader = leader_path((tip_x, node.y), (label_x, node.y));
                leaders.push(json!({ "d": leader, "color": leader_color }));
                if right_aligned {
                    (right_x, "right")
                } else {
                    (label_x, "left")
                }
            } else {
                (tip_x + LABEL_OFFSET_PX, "left")
            };
            let mut row = json!({
                "x": x,
                "y": node.y,
                "label": text,
                "angle": 0,
                "align": align
            });
            attach_label_color(&mut row, labels, &node.taxon_id);
            Some(row)
        })
        .collect();
    (tips, leaders)
}

/// Add a `color` to a tip's text row when a label track colours the labels.
pub(super) fn attach_label_color(row: &mut Value, labels: &TipLabels, taxon_id: &str) {
    if let Some(color) = labels.colors.get(taxon_id) {
        row["color"] = json!(color);
    }
}

/// Pixel sizes shared by the marks of a tree spec.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SpecSizes {
    /// Tip label font size in pixels.
    pub(super) font_px: f64,
    /// Stroke width in pixels of the branch links.
    pub(super) line_px: f64,
    /// Stroke width in pixels of the tip leaders.
    pub(super) leader_px: f64,
    /// Dash pattern in pixels of the tip leaders; empty draws them solid.
    pub(super) leader_dash: Vec<f64>,
}

/// Build a Vega v6 spec from link, leader, and tip label data in pixel coordinates.
///
/// Each tip carries its anchor, rotation in degrees, and alignment, so the text
/// mark only maps fields to channels. Branch links use `sizes.line_px`; leaders use `sizes.leader_px` and `sizes.leader_dash`.
pub(super) fn tree_vega_spec(
    links: Vec<Value>,
    leaders: Vec<Value>,
    tips: Vec<Value>,
    width: u64,
    height: u64,
    title: Option<&str>,
    sizes: SpecSizes,
) -> Value {
    let tips_have_color = tips.iter().any(|tip| tip.get("color").is_some());
    let mut spec = json!({
        "$schema": "https://vega.github.io/schema/vega/v6.json",
        "width": width,
        "height": height,
        "data": [
            {"name": "links", "values": links},
            {"name": "tips", "values": tips},
            {"name": "leaders", "values": leaders}
        ],
        "marks": [
            {
                "type": "path",
                "from": {"data": "links"},
                "encode": {"enter": {
                    "path": {"field": "d"},
                    "stroke": {"field": "color"},
                    "strokeWidth": {"value": sizes.line_px},
                    "strokeCap": {"value": "round"}
                }}
            },
            {
                "type": "path",
                "from": {"data": "leaders"},
                "encode": {"enter": {
                    "path": {"field": "d"},
                    "stroke": {"field": "color"},
                    "strokeWidth": {"value": sizes.leader_px},
                    "strokeDash": {"value": sizes.leader_dash}
                }}
            },
            {
                "type": "text",
                "from": {"data": "tips"},
                "encode": {"enter": {
                    "x": {"field": "x"},
                    "y": {"field": "y"},
                    "text": {"field": "label"},
                    "angle": {"field": "angle"},
                    "align": {"field": "align"},
                    "baseline": {"value": "middle"},
                    "fontSize": {"value": sizes.font_px},
                    "fontStyle": {"value": "normal"}
                }}
            }
        ]
    });
    if let Some(text) = title {
        spec["title"] = json!({"text": text});
    }
    if tips_have_color {
        if let Some(text_mark) = spec["marks"]
            .as_array_mut()
            .and_then(|marks| marks.last_mut())
        {
            text_mark["encode"]["enter"]["fill"] = json!({"field": "color"});
        }
    }
    spec
}

/// Text rows for the names of internal nodes, placed just above each node's arm.
///
/// A label ends `LABEL_OFFSET_PX` before its node and runs back along the arm, cut to fit unless `full_names`.
/// The root has no arm and leaves have no children, so neither gets a label.
fn internal_label_rows(
    tree_nodes: &Map<String, Value>,
    rect_nodes: &[LayoutNode],
    font_px: f64,
    full_names: bool,
) -> Vec<Value> {
    let parents = parent_by_child(tree_nodes);
    let x_by_id: HashMap<&str, f64> = rect_nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), node.x))
        .collect();
    rect_nodes
        .iter()
        .filter(|node| !node.is_leaf)
        .filter_map(|node| {
            let parent_id = parents.get(node.taxon_id.as_str()).copied()?;
            let parent_x = *x_by_id.get(parent_id)?;
            let room_px = node.x - parent_x - 2.0 * LABEL_OFFSET_PX;
            let text = internal_label_text(
                &tip_label(tree_nodes, &node.taxon_id),
                room_px,
                font_px,
                full_names,
            )?;
            Some(json!({
                "x": node.x - LABEL_OFFSET_PX,
                "y": node.y - LABEL_OFFSET_PX,
                "label": text,
                "angle": 0.0,
                "align": "right"
            }))
        })
        .collect()
}

/// The label text, cut to `room_px` unless `full_names`; `None` when nothing fits.
pub(super) fn internal_label_text(
    label: &str,
    room_px: f64,
    font_px: f64,
    full_names: bool,
) -> Option<String> {
    if full_names {
        return Some(label.to_string());
    }
    truncate_label(label, room_px, font_px)
}

/// Add the internal label rows as a data set and a text mark on `spec`.
///
/// Each row carries its `angle` in degrees and `align`, so rectangular rows use zero and `right`
/// while polar rows turn the text along their arm.
pub(super) fn insert_internal_labels(spec: &mut Value, rows: Vec<Value>, font_px: f64) {
    if let Some(data) = spec["data"].as_array_mut() {
        data.push(json!({"name": "internal_labels", "values": rows}));
    }
    if let Some(marks) = spec["marks"].as_array_mut() {
        marks.push(json!({
            "type": "text",
            "from": {"data": "internal_labels"},
            "encode": {"enter": {
                "x": {"field": "x"},
                "y": {"field": "y"},
                "text": {"field": "label"},
                "angle": {"field": "angle"},
                "align": {"field": "align"},
                "baseline": {"value": "bottom"},
                "fontSize": {"value": font_px},
                "fontStyle": {"value": "normal"}
            }}
        }));
    }
}

/// Parent, child, depth, and depth-first structure shared by every tree layout.
pub(super) struct Topology<'a> {
    /// Children of each taxon, sorted by `taxon_id`.
    pub(super) children: HashMap<&'a str, Vec<&'a str>>,
    /// Parent of each non-root taxon.
    pub(super) parent_of: HashMap<&'a str, &'a str>,
    /// Taxa in depth-first order from the root.
    pub(super) order: Vec<&'a str>,
    /// Cumulative branch length from the root to each taxon.
    pub(super) depths: HashMap<String, f64>,
}

/// Build the shared topology for non-empty `nodes`.
///
/// Returns an error when the tree has no single root or a branch length is invalid.
pub(super) fn topology(
    nodes: &[TreeLayoutNode],
    alignment: TipAlignment,
) -> Result<Topology<'_>, String> {
    let children = children_by_parent(nodes);
    let order = depth_first_order(find_root(nodes)?, &children);
    let parent_of = nodes
        .iter()
        .filter_map(|node| Some((node.taxon_id.as_str(), node.parent_id.as_deref()?)))
        .collect();
    let depths = match alignment {
        TipAlignment::Tips => tip_aligned_depths(nodes)?,
        TipAlignment::Ultrametric => ultrametric_depths(nodes)?,
        TipAlignment::None | TipAlignment::Labels => cumulative_depths(nodes)?,
    };
    Ok(Topology {
        children,
        parent_of,
        order,
        depths,
    })
}

/// Map each taxon to its children, sorted by `taxon_id`. Every node has an entry.
fn children_by_parent(nodes: &[TreeLayoutNode]) -> HashMap<&str, Vec<&str>> {
    let mut children: HashMap<&str, Vec<&str>> = nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), Vec::new()))
        .collect();
    for node in nodes {
        if let Some(parent_id) = node.parent_id.as_deref() {
            children
                .entry(parent_id)
                .or_default()
                .push(node.taxon_id.as_str());
        }
    }
    for kids in children.values_mut() {
        kids.sort_unstable();
    }
    children
}

/// Return the only node without a parent.
fn find_root(nodes: &[TreeLayoutNode]) -> Result<&str, String> {
    let mut roots = nodes.iter().filter(|node| node.parent_id.is_none());
    let root = roots.next().ok_or("tree has no root node")?;
    if roots.next().is_some() {
        return Err("tree has more than one root node".to_string());
    }
    Ok(root.taxon_id.as_str())
}

/// List node ids depth-first, visiting children in the order given.
fn depth_first_order<'a>(root: &'a str, children: &HashMap<&'a str, Vec<&'a str>>) -> Vec<&'a str> {
    let mut order = Vec::with_capacity(children.len());
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        order.push(id);
        stack.extend(children[id].iter().rev().copied());
    }
    order
}

/// Scale each node's cumulative depth across the width left after the bands, from the left padding.
fn horizontal_positions<'a>(
    nodes: &'a [TreeLayoutNode],
    depths: &HashMap<String, f64>,
    width: f64,
    bands: &TreeBands,
) -> HashMap<&'a str, f64> {
    let max_depth = depths.values().copied().fold(0.0, f64::max);
    let start_px = PADDING_PX + ROOT_BRANCH_PX;
    let span = (width - bands.total_px() - start_px - PADDING_PX).max(0.0);
    nodes
        .iter()
        .map(|node| {
            let fraction = if max_depth > 0.0 {
                depths[&node.taxon_id] / max_depth
            } else {
                0.0
            };
            (node.taxon_id.as_str(), start_px + fraction * span)
        })
        .collect()
}

/// Place leaves with `place_leaf(row, leaf_count)` in depth-first order, then centre each internal node.
pub(super) fn spread_positions<'a>(
    order: &[&'a str],
    children: &HashMap<&'a str, Vec<&'a str>>,
    place_leaf: impl Fn(usize, usize) -> f64,
) -> HashMap<&'a str, f64> {
    let leaves: Vec<&'a str> = order
        .iter()
        .copied()
        .filter(|id| children[id].is_empty())
        .collect();
    let mut positions: HashMap<&'a str, f64> = leaves
        .iter()
        .enumerate()
        .map(|(row, &leaf)| (leaf, place_leaf(row, leaves.len())))
        .collect();
    // Pre-order puts every child after its parent, so reverse order sees children first.
    for &id in order.iter().rev() {
        if let (Some(first), Some(last)) = (children[id].first(), children[id].last()) {
            let midpoint = (positions[first] + positions[last]) / 2.0;
            positions.insert(id, midpoint);
        }
    }
    positions
}

/// Build the pixel geometry for one node from the shared lookup tables.
fn rect_node(id: &str, geometry: &Geometry) -> LayoutNode {
    let x = geometry.x_by_id[id];
    let y = geometry.y_by_id[id];
    let kids = &geometry.children[id];
    let arm_path = Some(match geometry.parent_of.get(id) {
        Some(parent) => {
            let parent_x = geometry.x_by_id[parent];
            format!("M{parent_x:.2},{y:.2}H{x:.2}")
        }
        None => format!("M{PADDING_PX:.2},{y:.2}H{x:.2}"),
    });
    let bar_path = match (kids.first(), kids.last()) {
        (Some(first), Some(last)) => {
            let first_y = geometry.y_by_id[first];
            let last_y = geometry.y_by_id[last];
            Some(format!("M{x:.2},{first_y:.2}V{last_y:.2}"))
        }
        _ => None,
    };
    LayoutNode {
        taxon_id: id.to_string(),
        x,
        y,
        is_leaf: kids.is_empty(),
        arm_path,
        bar_path,
    }
}

/// Horizontal position of the tips' outer edge, which is the inner edge of the bands beyond the tips.
fn tip_edge_x(plot_width: f64, bands: &TreeBands) -> f64 {
    plot_width - bands.total_px() - PADDING_PX
}

/// Horizontal position of the tip label column, which is the label band's inner edge plus the label offset.
fn label_column_x(plot_width: f64, bands: &TreeBands) -> f64 {
    tip_edge_x(plot_width, bands) + bands.offset_px(BandKind::Label) + LABEL_OFFSET_PX
}

/// Tip positions of the leaves in `nodes`, as `(taxon_id, (x, y))` pairs.
pub(super) fn leaf_points(nodes: &[LayoutNode]) -> Vec<(&str, (f64, f64))> {
    nodes
        .iter()
        .filter(|node| node.is_leaf)
        .map(|node| (node.taxon_id.as_str(), (node.x, node.y)))
        .collect()
}

/// SVG path for a straight line between two pixel points.
pub(super) fn leader_path(from: (f64, f64), to: (f64, f64)) -> String {
    format!("M{:.2},{:.2}L{:.2},{:.2}", from.0, from.1, to.0, to.1)
}

/// Return the scientific name for a taxon, or its id when the name is absent.
pub(super) fn tip_label(tree_nodes: &Map<String, Value>, taxon_id: &str) -> String {
    tree_nodes
        .get(taxon_id)
        .and_then(|node| node.get("scientific_name"))
        .and_then(Value::as_str)
        .unwrap_or(taxon_id)
        .to_string()
}

/// Taxon ids of the leaves in `nodes`, which are the nodes that no other node names as parent.
pub(super) fn leaf_ids(nodes: &[TreeLayoutNode]) -> Vec<&str> {
    let parents: HashSet<&str> = nodes
        .iter()
        .filter_map(|node| node.parent_id.as_deref())
        .collect();
    nodes
        .iter()
        .map(|node| node.taxon_id.as_str())
        .filter(|taxon_id| !parents.contains(taxon_id))
        .collect()
}

/// Tip state of each leaf, read from its `treeNodes` entry.
pub(super) fn leaf_tip_states<'a>(
    tree_nodes: &Map<String, Value>,
    leaves: &[&'a str],
) -> Vec<(&'a str, LeafTip)> {
    leaves
        .iter()
        .map(|taxon_id| {
            let node = tree_nodes.get(*taxon_id);
            let collapsed = node
                .and_then(|value| value["collapsed"].as_bool())
                .unwrap_or(false);
            let match_count = node
                .and_then(|value| value["matchCount"].as_f64())
                .unwrap_or(0.0);
            (
                *taxon_id,
                LeafTip {
                    collapsed,
                    match_count,
                },
            )
        })
        .collect()
}

/// Taxon IDs of the leaves that stand for collapsed clades.
pub(super) fn collapsed_leaf_ids(tips: &[(&str, LeafTip)]) -> HashSet<String> {
    tips.iter()
        .filter(|(_, tip)| tip.collapsed)
        .map(|(taxon_id, _)| (*taxon_id).to_string())
        .collect()
}

/// Leaf weights in `leaf_order`, with `1` for any leaf missing from `weights`.
pub(super) fn leaf_weight_vec(leaf_order: &[&str], weights: &HashMap<String, f64>) -> Vec<f64> {
    leaf_order
        .iter()
        .map(|taxon_id| weights.get(*taxon_id).copied().unwrap_or(1.0))
        .collect()
}

/// Wedge rows for the collapsed leaves of a rectangular layout.
///
/// Each wedge spans the leaf's share of `span_px`, apexes at its parent's x and reaches the leaf's tip.
pub(super) fn rect_wedge_rows(
    rect_nodes: &[LayoutNode],
    weights: &HashMap<String, f64>,
    collapsed_ids: &HashSet<String>,
    span_px: f64,
    parent_points: &HashMap<String, (f64, f64)>,
    color: &str,
) -> Vec<Value> {
    if collapsed_ids.is_empty() {
        return Vec::new();
    }
    let leaves: Vec<&LayoutNode> = rect_nodes.iter().filter(|node| node.is_leaf).collect();
    let leaf_weights: Vec<f64> = leaves
        .iter()
        .map(|node| weights.get(&node.taxon_id).copied().unwrap_or(1.0))
        .collect();
    let halves = wedge_half_heights(&leaf_weights, span_px);
    leaves
        .iter()
        .zip(halves)
        .filter(|(node, _)| collapsed_ids.contains(&node.taxon_id))
        .filter_map(|(node, half)| {
            let (apex_x, _) = *parent_points.get(&node.taxon_id)?;
            Some(wedge_row(apex_x, node.y, half, node.x - apex_x, color))
        })
        .collect()
}

/// The position of each leaf's parent, keyed by leaf taxon id.
///
/// Leaves whose parent has no layout node are left out.
pub(super) fn leaf_parent_points(
    rect_nodes: &[LayoutNode],
    tree_nodes: &Map<String, Value>,
) -> HashMap<String, (f64, f64)> {
    let parents = parent_by_child(tree_nodes);
    let point_by_id: HashMap<&str, (f64, f64)> = rect_nodes
        .iter()
        .map(|node| (node.taxon_id.as_str(), (node.x, node.y)))
        .collect();
    rect_nodes
        .iter()
        .filter(|node| node.is_leaf)
        .filter_map(|node| {
            let parent_id = *parents.get(node.taxon_id.as_str())?;
            Some((node.taxon_id.clone(), *point_by_id.get(parent_id)?))
        })
        .collect()
}

/// Tip labels that fit the label band, keyed by taxon id.
pub(super) struct TipLabels {
    /// Truncated label text for each leaf that has room for a label.
    pub(super) text: HashMap<String, String>,
    /// Width in pixels of the widest label kept, or zero when none are kept.
    pub(super) widest_px: f64,
    /// Text colour for each leaf, set only when a label track names a `tip_color_by` category.
    pub(super) colors: HashMap<String, String>,
}

/// Truncate each leaf's label to `cap_px` at `font_px`, keeping those that fit.
///
/// A zero `cap_px` keeps no labels, which hides them.
pub(super) fn fit_tip_labels(
    tree_nodes: &Map<String, Value>,
    leaves: &[&str],
    font_px: f64,
    cap_px: f64,
) -> TipLabels {
    let mut text = HashMap::new();
    let mut widest_px: f64 = 0.0;
    for &taxon_id in leaves {
        let Some(fitted) = truncate_label(&tip_label(tree_nodes, taxon_id), cap_px, font_px) else {
            continue;
        };
        widest_px = widest_px.max(label_width_px(&fitted, font_px));
        text.insert(taxon_id.to_string(), fitted);
    }
    TipLabels {
        text,
        widest_px,
        colors: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_layout::{Band, TipBandOrder};
    use proptest::prelude::*;

    const WIDTH: u64 = 800;

    #[test]
    fn tree_vega_spec_colors_each_leader_from_its_row() {
        let leaders = vec![json!({"d": "M0,0L10,0", "color": "#123456"})];
        let sizes = SpecSizes {
            font_px: 10.0,
            line_px: 1.0,
            leader_px: 1.0,
            leader_dash: vec![2.0, 3.0],
        };
        let spec = tree_vega_spec(Vec::new(), leaders, Vec::new(), WIDTH, WIDTH, None, sizes);
        let leader_mark = spec["marks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mark| mark["from"]["data"] == "leaders")
            .unwrap();
        assert_eq!(leader_mark["encode"]["enter"]["stroke"]["field"], "color");
    }

    #[test]
    fn tree_vega_spec_applies_line_thickness_to_links_and_leader_style_to_leaders() {
        let sizes = SpecSizes {
            font_px: 10.0,
            line_px: 2.5,
            leader_px: 0.5,
            leader_dash: vec![4.0, 1.0],
        };
        let spec = tree_vega_spec(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            WIDTH,
            WIDTH,
            None,
            sizes,
        );
        let marks = spec["marks"].as_array().unwrap();
        let mark_of = |data: &str| {
            marks
                .iter()
                .find(|mark| mark["from"]["data"] == data)
                .unwrap()["encode"]["enter"]
                .clone()
        };

        assert_eq!(mark_of("links")["strokeWidth"]["value"], json!(2.5));
        assert_eq!(mark_of("leaders")["strokeWidth"]["value"], json!(0.5));
        assert_eq!(mark_of("leaders")["strokeDash"]["value"], json!([4.0, 1.0]));
    }

    #[test]
    fn insert_internal_labels_adds_data_set_and_text_mark() {
        let mut spec = json!({"data": [], "marks": []});
        let rows = vec![json!({"x": 1.0, "y": 2.0, "label": "Alpha"})];

        insert_internal_labels(&mut spec, rows, 10.0);

        assert_eq!(spec["data"][0]["name"], "internal_labels");
        assert_eq!(spec["data"][0]["values"][0]["label"], "Alpha");
        let mark = &spec["marks"][0];
        assert_eq!(mark["type"], "text");
        assert_eq!(mark["from"]["data"], "internal_labels");
        assert_eq!(mark["encode"]["enter"]["fontSize"]["value"], 10.0);
    }
    const HEIGHT: u64 = 600;

    fn node(taxon_id: &str, parent_id: Option<&str>) -> TreeLayoutNode {
        TreeLayoutNode {
            taxon_id: taxon_id.to_string(),
            parent_id: parent_id.map(str::to_string),
            branch_length: None,
        }
    }

    /// Label column only, with no value band: the layout the tests were written against.
    fn label_bands() -> TreeBands {
        TreeBands {
            bands: vec![Band {
                kind: BandKind::Label,
                px: WIDTH as f64 * 0.25,
            }],
        }
    }

    fn layout(nodes: &[TreeLayoutNode]) -> Vec<LayoutNode> {
        layout_rectangular(
            nodes,
            WIDTH as f64,
            HEIGHT as f64,
            TipAlignment::None,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap()
    }

    fn by_id<'a>(rect: &'a [LayoutNode], taxon_id: &str) -> &'a LayoutNode {
        rect.iter().find(|n| n.taxon_id == taxon_id).unwrap()
    }

    #[test]
    fn leaf_row_px_gives_a_single_leaf_the_whole_extent() {
        assert_eq!(leaf_row_px(400.0, 1), 400.0);
        assert_eq!(leaf_row_px(400.0, 5), (400.0 - 2.0 * PADDING_PX) / 4.0);
    }

    #[test]
    fn rect_tree_height_keeps_full_height_without_an_axis() {
        assert_eq!(rect_tree_height(600.0, 10, false, 11.0, 40.0), 600.0);
    }

    #[test]
    fn rect_tree_height_reserves_half_a_row_gridline_reach_offset_and_longest_label() {
        let row_px = (600.0 - 2.0 * PADDING_PX) / 9.0;
        let expected = 600.0 - (row_px / 2.0 + 11.0 / 2.0 + TICK_OFFSET_PX + 40.0);

        assert!((rect_tree_height(600.0, 10, true, 11.0, 40.0) - expected).abs() < 1e-9);
    }

    #[test]
    fn rect_tree_height_grows_the_reserve_with_the_longest_label() {
        let short = rect_tree_height(600.0, 10, true, 11.0, 20.0);
        let long = rect_tree_height(600.0, 10, true, 11.0, 80.0);

        assert!((short - long - 60.0).abs() < 1e-9);
    }

    #[test]
    fn rect_tree_height_is_never_negative() {
        assert_eq!(rect_tree_height(20.0, 2, true, 50.0, 0.0), 0.0);
    }

    #[test]
    fn empty_tree_gives_empty_layout() {
        assert!(layout(&[]).is_empty());
    }

    #[test]
    fn single_node_sits_after_root_branch_at_middle_height() {
        let rect = layout(&[node("root", None)]);

        assert_eq!(rect.len(), 1);
        assert!(rect[0].is_leaf);
        assert_eq!(rect[0].x, PADDING_PX + ROOT_BRANCH_PX);
        assert_eq!(rect[0].y, HEIGHT as f64 / 2.0);
        assert_eq!(rect[0].bar_path, None);
    }

    #[test]
    fn root_branch_runs_from_left_padding_to_root() {
        let nodes = vec![
            node("root", None),
            node("a", Some("root")),
            node("a1", Some("a")),
        ];

        let rect = layout(&nodes);
        let root = by_id(&rect, "root");
        let expected = format!("M{PADDING_PX:.2},{y:.2}H{x:.2}", y = root.y, x = root.x);

        assert_eq!(root.x, PADDING_PX + ROOT_BRANCH_PX);
        assert_eq!(root.arm_path.as_deref(), Some(expected.as_str()));
    }

    #[test]
    fn internal_label_rows_name_internal_nodes_that_fit_their_arm() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": {}, "b": {}}},
            "a": {"scientific_name": "Alpha", "children": {"a1": {}}},
            "a1": {"scientific_name": "Alpha one", "children": {}},
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();
        let rect = layout(&layout_nodes_from_tree_nodes(map));

        let rows = internal_label_rows(map, &rect, 10.0, false);

        let a_x = by_id(&rect, "a").x;
        let a_y = by_id(&rect, "a").y;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["label"], "Alpha");
        assert_eq!(rows[0]["x"].as_f64(), Some(a_x - LABEL_OFFSET_PX));
        assert_eq!(rows[0]["y"].as_f64(), Some(a_y - LABEL_OFFSET_PX));
        assert_eq!(rows[0]["align"], "right");
    }

    #[test]
    fn internal_label_rows_drop_labels_without_room() {
        let tree_nodes = json!({
            "root": {"children": {"a": {}}},
            "a": {"scientific_name": "Alpha", "children": {"a1": {}}, "branch_length": 0.001},
            "a1": {"scientific_name": "Alpha one", "children": {}, "branch_length": 1.0}
        });
        let map = tree_nodes.as_object().unwrap();
        let rect = layout(&layout_nodes_from_tree_nodes(map));

        assert!(internal_label_rows(map, &rect, 10.0, false).is_empty());
    }

    #[test]
    fn internal_label_rows_keep_full_names_without_room() {
        let tree_nodes = json!({
            "root": {"children": {"a": {}}},
            "a": {"scientific_name": "Alpha", "children": {"a1": {}}, "branch_length": 0.001},
            "a1": {"scientific_name": "Alpha one", "children": {}, "branch_length": 1.0}
        });
        let map = tree_nodes.as_object().unwrap();
        let rect = layout(&layout_nodes_from_tree_nodes(map));

        let rows = internal_label_rows(map, &rect, 10.0, true);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["label"], "Alpha");
    }

    #[test]
    fn chain_x_strictly_increases_and_all_nodes_share_the_tip_row() {
        let nodes = vec![
            node("t0", None),
            node("t1", Some("t0")),
            node("t2", Some("t1")),
            node("t3", Some("t2")),
        ];

        let rect = layout(&nodes);
        let xs: Vec<f64> = (0..4).map(|i| by_id(&rect, &format!("t{i}")).x).collect();
        let ys: Vec<f64> = (0..4).map(|i| by_id(&rect, &format!("t{i}")).y).collect();

        assert!(xs.windows(2).all(|pair| pair[0] < pair[1]), "xs: {xs:?}");
        assert!(ys.windows(2).all(|pair| pair[0] == pair[1]), "ys: {ys:?}");
    }

    #[test]
    fn internal_node_lies_within_its_children_range() {
        let nodes = vec![
            node("root", None),
            node("a", Some("root")),
            node("a1", Some("a")),
            node("a2", Some("a")),
            node("a3", Some("a")),
            node("b", Some("root")),
            node("b1", Some("b")),
        ];

        let rect = layout(&nodes);
        let a_y = by_id(&rect, "a").y;
        let child_ys = [
            by_id(&rect, "a1").y,
            by_id(&rect, "a2").y,
            by_id(&rect, "a3").y,
        ];
        let low = child_ys.iter().copied().fold(f64::INFINITY, f64::min);
        let high = child_ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        assert!(
            a_y >= low && a_y <= high,
            "a_y {a_y} outside [{low}, {high}]"
        );
    }

    #[test]
    fn layout_is_independent_of_input_order() {
        let forward = vec![
            node("root", None),
            node("a", Some("root")),
            node("b", Some("root")),
            node("a1", Some("a")),
        ];
        let reversed: Vec<TreeLayoutNode> = forward.iter().rev().cloned().collect();

        assert_eq!(layout(&forward), layout(&reversed));
        assert_eq!(layout(&forward), layout(&forward));
    }

    #[test]
    fn branch_lengths_scale_horizontal_position() {
        let nodes = vec![
            TreeLayoutNode {
                taxon_id: "root".to_string(),
                parent_id: None,
                branch_length: None,
            },
            TreeLayoutNode {
                taxon_id: "short".to_string(),
                parent_id: Some("root".to_string()),
                branch_length: Some(1.0),
            },
            TreeLayoutNode {
                taxon_id: "long".to_string(),
                parent_id: Some("root".to_string()),
                branch_length: Some(3.0),
            },
        ];

        let rect = layout(&nodes);
        let origin = PADDING_PX + ROOT_BRANCH_PX;
        let short_offset = by_id(&rect, "short").x - origin;
        let long_offset = by_id(&rect, "long").x - origin;

        assert!((long_offset - 3.0 * short_offset).abs() < 1e-9);
    }

    #[test]
    fn multiple_roots_is_error() {
        let nodes = vec![node("a", None), node("b", None)];

        let err = layout_rectangular(
            &nodes,
            WIDTH as f64,
            HEIGHT as f64,
            TipAlignment::None,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap_err();

        assert!(
            err.contains("more than one root"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn tip_font_size_shrinks_with_leaf_count_within_bounds() {
        assert_eq!(tip_font_size(HEIGHT as f64, 2), MAX_TIP_FONT_PX);
        assert_eq!(tip_font_size(HEIGHT as f64, 10_000), MIN_TIP_FONT_PX);
        assert!(tip_font_size(HEIGHT as f64, 50) > tip_font_size(HEIGHT as f64, 100));
    }

    #[test]
    fn rect_tree_vega_emits_arms_bars_and_one_tip_per_leaf() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {"a1": true}},
            "a1": {"scientific_name": "Alpha one", "children": {}},
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = rect_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            Some("Tree"),
            None,
            &[],
            TreeRenderOptions::with_alignment(TipAlignment::None),
        )
        .unwrap();

        // Four arms (root, a, a1, b) and two bars (root, a).
        let links = spec["data"][0]["values"].as_array().unwrap();
        let tips = spec["data"][1]["values"].as_array().unwrap();
        assert_eq!(links.len(), 6);
        assert_eq!(tips.len(), 2);
        assert_eq!(tips[0]["label"], "Alpha one");
        assert_eq!(tips[1]["label"], "Beta");
        assert_eq!(spec["width"], WIDTH);
        assert_eq!(spec["title"]["text"], "Tree");
    }

    #[test]
    fn rect_tree_vega_empty_tree_has_no_marks_data() {
        let spec = rect_tree_vega(
            &Map::new(),
            WIDTH,
            HEIGHT,
            None,
            None,
            &[],
            TreeRenderOptions::with_alignment(TipAlignment::None),
        )
        .unwrap();

        assert_eq!(spec["data"][0]["values"].as_array().unwrap().len(), 0);
        assert_eq!(spec["data"][1]["values"].as_array().unwrap().len(), 0);
        assert!(spec.get("title").is_none());
    }

    #[test]
    fn tips_alignment_puts_every_leaf_in_one_column() {
        let nodes = vec![
            node("root", None),
            node("a", Some("root")),
            node("a1", Some("a")),
            node("b", Some("root")),
        ];

        let rect = layout_rectangular(
            &nodes,
            WIDTH as f64,
            HEIGHT as f64,
            TipAlignment::Tips,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();

        let a1_x = by_id(&rect, "a1").x;
        assert_eq!(a1_x, by_id(&rect, "b").x);
        assert_eq!(a1_x, PADDING_PX + (WIDTH as f64 * 0.75 - 2.0 * PADDING_PX));
        assert!(by_id(&rect, "a").x > by_id(&rect, "root").x);
        assert!(by_id(&rect, "a").x < a1_x);
    }

    #[test]
    fn ultrametric_alignment_aligns_tips_and_keeps_internal_lengths() {
        let nodes = vec![
            TreeLayoutNode {
                taxon_id: "root".to_string(),
                parent_id: None,
                branch_length: None,
            },
            TreeLayoutNode {
                taxon_id: "a".to_string(),
                parent_id: Some("root".to_string()),
                branch_length: Some(5.0),
            },
            node("a1", Some("a")),
            node("b", Some("root")),
        ];

        let ultrametric = layout_rectangular(
            &nodes,
            WIDTH as f64,
            HEIGHT as f64,
            TipAlignment::Ultrametric,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();
        let tips = layout_rectangular(
            &nodes,
            WIDTH as f64,
            HEIGHT as f64,
            TipAlignment::Tips,
            label_bands(),
            &HashMap::new(),
        )
        .unwrap();

        assert_eq!(by_id(&ultrametric, "a1").x, by_id(&ultrametric, "b").x);
        assert!(by_id(&ultrametric, "a").x > by_id(&tips, "a").x);
    }

    #[test]
    fn labels_alignment_moves_tips_to_label_column_with_leaders() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 3.0}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = rect_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            None,
            None,
            &[],
            TreeRenderOptions::with_alignment(TipAlignment::Labels),
        )
        .unwrap();

        let tips = spec["data"][1]["values"].as_array().unwrap();
        let leaders = spec["data"][2]["values"].as_array().unwrap();
        let label_x = tips[0]["x"].as_f64().unwrap();
        assert_eq!(tips.len(), 2);
        assert!(tips.iter().all(|tip| tip["x"].as_f64() == Some(label_x)));
        assert_eq!(leaders.len(), 2);
        assert!(leaders
            .iter()
            .all(|leader| leader["d"].as_str().unwrap().contains('L')));
    }

    #[test]
    fn label_and_value_positions_follow_band_offsets_in_either_order() {
        let label_first = TreeBands {
            bands: vec![
                Band {
                    kind: BandKind::Label,
                    px: 100.0,
                },
                Band {
                    kind: BandKind::Value,
                    px: 50.0,
                },
            ],
        };
        let value_first = TreeBands {
            bands: vec![
                Band {
                    kind: BandKind::Value,
                    px: 50.0,
                },
                Band {
                    kind: BandKind::Label,
                    px: 100.0,
                },
            ],
        };

        assert_eq!(tip_edge_x(800.0, &label_first), 640.0);
        assert_eq!(label_column_x(800.0, &label_first), 644.0);
        assert_eq!(tip_edge_x(800.0, &value_first), 640.0);
        assert_eq!(label_column_x(800.0, &value_first), 694.0);
    }

    #[test]
    fn value_first_moves_labels_to_column_joined_by_leaders() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 3.0}
        });
        let map = tree_nodes.as_object().unwrap();
        let options = TreeRenderOptions {
            band_order: TipBandOrder::ValueFirst,
            ..TreeRenderOptions::default()
        };

        let spec = rect_tree_vega(map, WIDTH, HEIGHT, None, None, &[], options).unwrap();

        let tips = spec["data"][1]["values"].as_array().unwrap();
        let leaders = spec["data"][2]["values"].as_array().unwrap();
        let label_x = tips[0]["x"].as_f64().unwrap();
        assert_eq!(tips.len(), 2);
        assert!(tips.iter().all(|tip| tip["x"].as_f64() == Some(label_x)));
        assert_eq!(leaders.len(), 2);
    }

    #[test]
    fn zero_tip_label_width_draws_no_tip_labels() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 3.0}
        });
        let map = tree_nodes.as_object().unwrap();
        let options = TreeRenderOptions {
            tip_label_width: Some(0.0),
            ..TreeRenderOptions::default()
        };

        let spec = rect_tree_vega(map, WIDTH, HEIGHT, None, None, &[], options).unwrap();

        let tips = spec["data"][1]["values"].as_array().unwrap();
        assert!(tips.is_empty());
    }

    #[test]
    fn collapsed_tip_gets_wedge_and_label_clears_it() {
        let tree_nodes = json!({
            "root": {"scientific_name": "Root", "children": {"a": true, "b": true}},
            "a": {"scientific_name": "Alpha", "children": {}, "branch_length": 1.0, "matchCount": 10},
            "b": {"scientific_name": "Beta", "children": {}, "branch_length": 1.0, "collapsed": true, "matchCount": 500}
        });
        let map = tree_nodes.as_object().unwrap();

        let spec = rect_tree_vega(
            map,
            WIDTH,
            HEIGHT,
            None,
            None,
            &[],
            TreeRenderOptions::default(),
        )
        .unwrap();

        let data = spec["data"].as_array().unwrap();
        let wedges = data
            .iter()
            .find(|set| set["name"] == "wedges")
            .expect("wedges data set")["values"]
            .as_array()
            .unwrap();
        assert_eq!(wedges.len(), 1);
        let tips = data[1]["values"].as_array().unwrap();
        let label_x = |text: &str| {
            tips.iter()
                .find(|tip| tip["label"] == text)
                .and_then(|tip| tip["x"].as_f64())
                .unwrap()
        };
        assert_eq!(label_x("Beta"), label_x("Alpha"));

        let apex_x: f64 = wedges[0]["d"]
            .as_str()
            .unwrap()
            .trim_start_matches('M')
            .split(',')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(apex_x < label_x("Beta"));
    }

    #[test]
    fn fit_tip_labels_truncates_to_cap_and_keeps_widest_within_it() {
        let tree_nodes = json!({
            "a": {"scientific_name": "Alphaproteobacteria", "children": {}},
            "b": {"scientific_name": "Beta", "children": {}}
        });
        let map = tree_nodes.as_object().unwrap();

        let labels = fit_tip_labels(map, &["a", "b"], 10.0, 40.0);

        let fitted = &labels.text["a"];
        assert!(fitted.ends_with('…'), "expected truncation: {fitted}");
        assert!(labels.widest_px <= 40.0);
        assert_eq!(labels.text["b"], "Beta");
    }

    #[test]
    fn fit_tip_labels_with_zero_cap_keeps_nothing() {
        let tree_nodes = json!({"a": {"scientific_name": "Alpha", "children": {}}});
        let map = tree_nodes.as_object().unwrap();

        let labels = fit_tip_labels(map, &["a"], 10.0, 0.0);

        assert!(labels.text.is_empty());
        assert_eq!(labels.widest_px, 0.0);
    }

    #[test]
    fn leaf_ids_lists_nodes_without_children() {
        let nodes = vec![
            node("root", None),
            node("a", Some("root")),
            node("b", Some("root")),
        ];

        assert_eq!(leaf_ids(&nodes), vec!["a", "b"]);
    }

    #[test]
    fn leader_path_joins_two_points() {
        assert_eq!(leader_path((1.0, 2.0), (3.5, 4.0)), "M1.00,2.00L3.50,4.00");
    }

    proptest! {
        #[test]
        fn leaf_rows_are_unique_and_within_plot(leaf_count in 1usize..60) {
            let mut nodes = vec![node("root", None)];
            nodes.extend((0..leaf_count).map(|i| node(&format!("leaf{i:03}"), Some("root"))));

            let rect = layout(&nodes);
            let mut leaf_ys: Vec<f64> = rect.iter().filter(|n| n.is_leaf).map(|n| n.y).collect();
            leaf_ys.sort_by(f64::total_cmp);
            let span = HEIGHT as f64 - 2.0 * PADDING_PX;
            let unit: Vec<f64> = leaf_ys.iter().map(|y| (y - PADDING_PX) / span).collect();

            prop_assert!(unit.iter().all(|u| *u >= -1e-9 && *u <= 1.0 + 1e-9));
            prop_assert!(unit.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}
