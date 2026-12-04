//! Sizing of collapsed tips drawn as wedges in tree layouts.
//!
//! An expanded tip has weight `1`. A collapsed tip is weighted by its match count
//! relative to the mean expanded tip, passed through a scale and clamped to
//! `[1, max_multiple]`. Leaves are spaced by the mean of neighbouring weights, so
//! wedges tile the span without overlap, and uniform weights reproduce even spacing.

use std::collections::HashMap;

use serde_json::{json, Value};

/// Pixel length of a wedge from its apex at the branch end, in multiples of the tip font size.
const WEDGE_LENGTH_FONT_MULTIPLE: f64 = 2.0;

/// How a collapsed tip's match count maps onto its wedge height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WedgeScale {
    /// Height grows in proportion to the match count ratio.
    Linear,
    /// Height grows with the square root of the ratio, the default.
    #[default]
    Sqrt,
    /// Height grows with the logarithm of the ratio, offset so a ratio of 10 gives 2.
    Log10,
}

impl WedgeScale {
    /// Parse `"linear"`, `"sqrt"` or `"log10"`.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "linear" => Ok(Self::Linear),
            "sqrt" => Ok(Self::Sqrt),
            "log10" => Ok(Self::Log10),
            other => Err(format!(
                "wedge_scale must be \"linear\", \"sqrt\" or \"log10\", got \"{other}\""
            )),
        }
    }

    /// Map a match count ratio onto an unclamped height multiple.
    pub fn apply(self, ratio: f64) -> f64 {
        match self {
            Self::Linear => ratio,
            Self::Sqrt => ratio.sqrt(),
            Self::Log10 => 1.0 + ratio.log10(),
        }
    }
}

/// Resolve an optional `wedge_scale` string, defaulting to [`WedgeScale::Sqrt`].
pub fn resolve_wedge_scale(value: Option<&str>) -> Result<WedgeScale, String> {
    value.map_or(Ok(WedgeScale::default()), WedgeScale::parse)
}

/// Resolve an optional `wedge_max_multiple`, which must be finite and at least `1`.
pub fn resolve_wedge_max_multiple(value: Option<f64>) -> Result<Option<f64>, String> {
    match value {
        Some(multiple) if multiple.is_finite() && multiple >= 1.0 => Ok(Some(multiple)),
        Some(multiple) => Err(format!(
            "wedge_max_multiple must be a finite number of at least 1, got {multiple}"
        )),
        None => Ok(None),
    }
}

/// Tip state needed to weight a leaf.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeafTip {
    /// Whether the leaf stands for a collapsed clade.
    pub collapsed: bool,
    /// Species count of the leaf's clade, or its own count when expanded.
    pub match_count: f64,
}

/// Smallest dynamic maximum multiple, so collapsed tips keep visible wedges in crowded trees.
pub const DYNAMIC_MAX_FLOOR: f64 = 4.0;

/// Largest wedge multiple used when the user does not set one.
///
/// Collapsed tips may use half the slots left after the expanded tips, shared between them,
/// but never less than [`DYNAMIC_MAX_FLOOR`]. `slots` is the number of tip-sized rows the span can hold.
pub fn dynamic_max_multiple(expanded: usize, collapsed: usize, slots: f64) -> f64 {
    if collapsed == 0 {
        return DYNAMIC_MAX_FLOOR;
    }
    ((slots - expanded as f64) / (2.0 * collapsed as f64)).max(DYNAMIC_MAX_FLOOR)
}

/// Median match count of every tip with a positive count, or `1` when there is none.
fn reference_count(tips: &[(&str, LeafTip)]) -> f64 {
    let mut counts: Vec<f64> = tips
        .iter()
        .map(|(_, tip)| tip.match_count)
        .filter(|count| *count > 0.0)
        .collect();
    if counts.is_empty() {
        return 1.0;
    }
    counts.sort_by(f64::total_cmp);
    let middle = counts.len() / 2;
    if counts.len().is_multiple_of(2) {
        (counts[middle - 1] + counts[middle]) / 2.0
    } else {
        counts[middle]
    }
}

/// Weight of each leaf keyed by taxon ID: `1` for expanded tips, a clamped scaled ratio for collapsed ones.
///
/// The ratio is taken against the median match count of all tips, so a typical clade gets a
/// weight of `1` whether or not other tips are expanded. Collapsed tips are never thinner than `1`.
pub fn leaf_weights(
    tips: &[(&str, LeafTip)],
    scale: WedgeScale,
    max_multiple: f64,
) -> HashMap<String, f64> {
    let reference = reference_count(tips);
    tips.iter()
        .map(|(id, tip)| {
            let weight = if tip.collapsed {
                scale
                    .apply(tip.match_count / reference)
                    .clamp(1.0, max_multiple)
            } else {
                1.0
            };
            ((*id).to_string(), weight)
        })
        .collect()
}

/// Position of each leaf along a span, and the span's total length in weight units.
#[derive(Debug, Clone, PartialEq)]
pub struct LeafPositions {
    /// Fraction of the span from the first leaf (`0`) to the last (`1`), one per leaf.
    pub fractions: Vec<f64>,
    /// Length of the span in weight units; a leaf of weight `w` takes `w / total_units` of the span.
    pub total_units: f64,
}

/// Place leaves with the given weights, in order, along a span.
///
/// Neighbouring leaves are spaced by the mean of their weights, so each leaf's slot of
/// `weight` units runs exactly to the midpoint with each neighbour. The span includes half
/// of the first and last weights, so the outermost wedges stay inside it. A single leaf
/// sits in the middle.
pub fn leaf_positions(weights: &[f64]) -> LeafPositions {
    let (Some(first), Some(last)) = (weights.first(), weights.last()) else {
        return LeafPositions {
            fractions: Vec::new(),
            total_units: 1.0,
        };
    };
    if weights.len() == 1 {
        return LeafPositions {
            fractions: vec![0.5],
            total_units: 1.0,
        };
    }
    let mut cursor = first / 2.0;
    let mut offsets = vec![cursor];
    for pair in weights.windows(2) {
        cursor += (pair[0] + pair[1]) / 2.0;
        offsets.push(cursor);
    }
    let total = cursor + last / 2.0;
    LeafPositions {
        fractions: offsets.iter().map(|offset| offset / total).collect(),
        total_units: total,
    }
}

/// Half the height in pixels of each leaf's slot, for a span of `span_px` pixels.
///
/// With uniform weights each wedge is one row tall, so wedges touch their neighbours.
pub fn wedge_half_heights(weights: &[f64], span_px: f64) -> Vec<f64> {
    let total = leaf_positions(weights).total_units;
    weights
        .iter()
        .map(|weight| weight / (2.0 * total) * span_px)
        .collect()
}

/// Pixel width of a single tip's slot, and of each collapsed tip's slot, for a span of `span_px`.
///
/// Slots share the span in proportion to their weights, so a collapsed tip's slot is its weight
/// times the single-tip width.
pub fn tip_slot_px(
    tips: &[(&str, LeafTip)],
    weights: &HashMap<String, f64>,
    span_px: f64,
) -> (f64, HashMap<String, f64>) {
    let total: f64 = tips
        .iter()
        .map(|(taxon_id, _)| weights.get(*taxon_id).copied().unwrap_or(1.0))
        .sum();
    let single_px = span_px / total.max(f64::EPSILON);
    let slots = tips
        .iter()
        .filter(|(_, tip)| tip.collapsed)
        .map(|(taxon_id, _)| {
            let weight = weights.get(*taxon_id).copied().unwrap_or(1.0);
            ((*taxon_id).to_string(), weight * single_px)
        })
        .collect();
    (single_px, slots)
}

/// Pixel length of a wedge drawn from the branch end for a tip font of `font_px` pixels.
pub fn wedge_length_px(font_px: f64) -> f64 {
    font_px * WEDGE_LENGTH_FONT_MULTIPLE
}

/// Weight of every leaf for a span of `span_px` pixels drawn with tips of `font_px` pixels.
///
/// The maximum multiple is `max_override` when the user set one, otherwise the dynamic maximum
/// for the slots the span can hold.
pub fn resolve_leaf_weights(
    tips: &[(&str, LeafTip)],
    scale: WedgeScale,
    max_override: Option<f64>,
    span_px: f64,
    font_px: f64,
) -> HashMap<String, f64> {
    let expanded = tips.iter().filter(|(_, tip)| !tip.collapsed).count();
    let collapsed = tips.len() - expanded;
    let max_multiple = max_override.unwrap_or_else(|| {
        dynamic_max_multiple(expanded, collapsed, span_px / font_px.max(f64::EPSILON))
    });
    leaf_weights(tips, scale, max_multiple)
}

/// Vega row for a wedge with its apex at `(x, y)`, filled with `colour`.
pub fn wedge_row(x: f64, y: f64, half_height: f64, length: f64, colour: &str) -> Value {
    json!({
        "d": wedge_path(x, y, half_height, length),
        "colour": colour
    })
}

/// Add the wedge rows as a data set and a filled path mark on `spec`.
pub fn insert_wedges(spec: &mut Value, rows: Vec<Value>) {
    if let Some(data) = spec["data"].as_array_mut() {
        data.push(json!({"name": "wedges", "values": rows}));
    }
    if let Some(marks) = spec["marks"].as_array_mut() {
        marks.push(json!({
            "type": "path",
            "from": {"data": "wedges"},
            "encode": {"enter": {
                "path": {"field": "d"},
                "fill": {"field": "colour"},
                "stroke": {"value": "none"}
            }}
        }));
    }
}

/// Path of a wedge with its apex at `(x, y)` and its base `length` pixels to the right, spanning `half_height` either side of `y`.
pub fn wedge_path(x: f64, y: f64, half_height: f64, length: f64) -> String {
    let base = x + length;
    format!(
        "M{x},{y}L{base},{top}L{base},{bottom}Z",
        top = y - half_height,
        bottom = y + half_height
    )
}

/// Path of a tapered polar wedge: a sharp apex at `apex`, widening to an arc of `base_radius` centred on `angle` and spanning `half_angle` radians either side.
///
/// The apex is passed as a point, not an angle, because it sits on the parent node, which need not share the leaf's angle.
pub fn polar_wedge_path(
    centre: (f64, f64),
    apex: (f64, f64),
    base_radius: f64,
    angle: f64,
    half_angle: f64,
) -> String {
    let point = |radius: f64, theta: f64| {
        (
            centre.0 + radius * theta.cos(),
            centre.1 + radius * theta.sin(),
        )
    };
    let base_start = point(base_radius, angle - half_angle);
    let base_end = point(base_radius, angle + half_angle);
    format!(
        "M{},{}L{},{}A{base_radius},{base_radius},0,0,1,{},{}Z",
        apex.0, apex.1, base_start.0, base_start.1, base_end.0, base_end.1,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tip(collapsed: bool, match_count: f64) -> LeafTip {
        LeafTip {
            collapsed,
            match_count,
        }
    }

    #[test]
    fn tip_slot_px_gives_a_collapsed_tip_its_weighted_share_of_the_span() {
        let tips = [
            ("a", tip(false, 1.0)),
            ("b", tip(true, 9.0)),
            ("c", tip(false, 1.0)),
        ];
        let weights = HashMap::from([
            ("a".to_string(), 1.0),
            ("b".to_string(), 3.0),
            ("c".to_string(), 1.0),
        ]);
        let (single_px, slots) = tip_slot_px(&tips, &weights, 100.0);
        assert!((single_px - 20.0).abs() < 1e-9, "{single_px}");
        assert_eq!(slots.len(), 1);
        assert!((slots["b"] - 60.0).abs() < 1e-9, "{:?}", slots);
    }

    #[test]
    fn scale_parses_names_and_defaults_to_sqrt() {
        assert_eq!(resolve_wedge_scale(None), Ok(WedgeScale::Sqrt));
        assert_eq!(WedgeScale::parse("linear"), Ok(WedgeScale::Linear));
        assert_eq!(WedgeScale::parse("log10"), Ok(WedgeScale::Log10));
        assert!(WedgeScale::parse("cube").is_err());
    }

    #[test]
    fn scale_maps_ratio_of_one_to_one_for_every_scale() {
        for scale in [WedgeScale::Linear, WedgeScale::Sqrt, WedgeScale::Log10] {
            assert!((scale.apply(1.0) - 1.0).abs() < 1e-12);
        }
        assert!((WedgeScale::Log10.apply(10.0) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn max_multiple_must_be_finite_and_at_least_one() {
        assert_eq!(resolve_wedge_max_multiple(None), Ok(None));
        assert_eq!(resolve_wedge_max_multiple(Some(5.0)), Ok(Some(5.0)));
        assert!(resolve_wedge_max_multiple(Some(0.5)).is_err());
        assert!(resolve_wedge_max_multiple(Some(f64::NAN)).is_err());
    }

    #[test]
    fn collapsed_tip_of_median_size_gets_weight_one_and_is_clamped() {
        let tips = [
            ("a", tip(false, 10.0)),
            ("b", tip(false, 30.0)),
            ("c", tip(true, 20.0)),
            ("d", tip(true, 2000.0)),
        ];
        let weights = leaf_weights(&tips, WedgeScale::Linear, 5.0);
        assert_eq!(weights["a"], 1.0);
        assert_eq!(weights["c"], 1.0);
        assert_eq!(weights["d"], 5.0);
    }

    #[test]
    fn collapsed_tips_differ_when_no_tip_is_expanded() {
        let tips = [
            ("a", tip(true, 8.0)),
            ("b", tip(true, 8.0)),
            ("c", tip(true, 32.0)),
        ];
        let weights = leaf_weights(&tips, WedgeScale::Linear, 100.0);
        assert_eq!(weights["a"], 1.0);
        assert_eq!(weights["c"], 4.0);
    }

    #[test]
    fn dynamic_max_shares_half_the_spare_slots_with_a_floor() {
        assert_eq!(dynamic_max_multiple(10, 0, 100.0), DYNAMIC_MAX_FLOOR);
        assert_eq!(dynamic_max_multiple(10, 5, 110.0), 10.0);
        assert_eq!(dynamic_max_multiple(10, 500, 4.0), DYNAMIC_MAX_FLOOR);
    }

    #[test]
    fn uniform_weights_are_evenly_spaced_inside_the_span() {
        let positions = leaf_positions(&[1.0, 1.0, 1.0, 1.0]);
        assert_eq!(positions.fractions, vec![0.125, 0.375, 0.625, 0.875]);
        assert_eq!(positions.total_units, 4.0);
    }

    #[test]
    fn single_leaf_sits_in_the_middle_and_takes_the_span() {
        let positions = leaf_positions(&[1.0]);
        assert_eq!(positions.fractions, vec![0.5]);
        assert_eq!(wedge_half_heights(&[1.0], 100.0), vec![50.0]);
    }

    #[test]
    fn wedge_slots_tile_the_span_without_gaps() {
        let weights = [1.0, 4.0, 1.0];
        let heights = wedge_half_heights(&weights, 120.0);
        let total_height: f64 = heights.iter().map(|half| half * 2.0).sum();
        assert!((total_height - 120.0).abs() < 1e-9);
        let positions = leaf_positions(&weights).fractions;
        let slot_centre_gap = (positions[1] - positions[0]) * 120.0;
        assert!((slot_centre_gap - (heights[0] + heights[1])).abs() < 1e-9);
    }

    #[test]
    fn wedge_path_opens_at_apex_and_closes_on_base() {
        assert_eq!(wedge_path(10.0, 20.0, 3.0, 8.0), "M10,20L18,17L18,23Z");
    }

    #[test]
    fn polar_wedge_path_apex_on_axis_and_arc_at_base() {
        assert_eq!(
            polar_wedge_path((0.0, 0.0), (10.0, 0.0), 20.0, 0.0, 0.0),
            "M10,0L20,0A20,20,0,0,1,20,0Z"
        );
    }

    #[test]
    fn polar_wedge_path_apex_is_the_given_point_off_the_base_angle() {
        let path = polar_wedge_path((0.0, 0.0), (0.0, 10.0), 20.0, 0.0, 0.1);
        assert!(path.starts_with("M0,10L"), "apex not at parent: {path}");
    }
}
