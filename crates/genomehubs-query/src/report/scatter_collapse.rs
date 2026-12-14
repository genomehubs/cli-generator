//! Summary geometry for collapsed scatter clades.
//!
//! A collapsed clade is drawn as a rhombus (its kite) centred on the median, with diagonals set
//! by the x and y quantile bands and turned to the slope of the clade's points. A slope line runs
//! through the median along the same axis. Geometry is computed in pixel space so the diagonals
//! are perpendicular on screen, then clipped to the plot frame and mapped back to data.

use std::collections::{HashMap, HashSet};
use std::f64::consts::FRAC_PI_2;

use super::tree_collapse::{CollapseNode, CollapsePlan, CollapsedTip};

/// Lower and upper quantile values, with the median, for one axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    pub lower: f64,
    pub median: f64,
    pub upper: f64,
}

/// The plot frame: the data extent of a scatter mapped onto a `width` by `height` pixel rectangle.
///
/// Pixel space has its origin at the lower left with y increasing upwards, so that a unit of
/// x and a unit of y are drawn at the same scale as the reader sees them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x_min: f64,
    pub y_min: f64,
    pub x_span: f64,
    pub y_span: f64,
    pub width: f64,
    pub height: f64,
}

/// The summary of one collapsed group: its quantile bands and the sampled points that orient it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupSummary {
    pub x: Band,
    pub y: Band,
    /// Points with both values present, used only to find the group's slope.
    pub sample: Vec<[f64; 2]>,
}

/// How one axis maps data values onto the straight-line geometry drawn on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisScale {
    Linear,
    /// Geometry is built in log10 space, so straight edges stay straight on a log axis.
    Log10,
}

impl AxisScale {
    /// Map a data value into axis space. `None` when a log axis cannot show the value.
    pub fn forward(self, value: f64) -> Option<f64> {
        match self {
            Self::Linear => value.is_finite().then_some(value),
            Self::Log10 => (value.is_finite() && value > 0.0).then(|| value.log10()),
        }
    }

    /// Map an axis-space value back to data.
    pub fn inverse(self, value: f64) -> f64 {
        match self {
            Self::Linear => value,
            Self::Log10 => 10f64.powf(value),
        }
    }
}

/// Drawable geometry for one collapsed group, in axis space (see [`AxisScale`]).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupGeometry {
    /// Median point, where the collapsed marker is drawn.
    pub median: [f64; 2],
    /// Clipped rhombus vertices. Empty when either axis range is zero, since the group is then a line.
    pub kite: Vec<[f64; 2]>,
    /// Slope segment through the median, clipped to the frame. `None` when both ranges are zero.
    pub slope: Option<[[f64; 2]; 2]>,
}

/// Group geometry in data coordinates, with every edge densified so it stays straight on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct DataGeometry {
    pub median: [f64; 2],
    /// Closed rhombus outline. Empty for a line group.
    pub kite: Vec<[f64; 2]>,
    /// Open slope polyline. Empty when the group has no slope.
    pub slope: Vec<[f64; 2]>,
}

/// Linearly interpolated quantile of values sorted ascending; `fraction` is in `0.0..=1.0`.
pub fn quantile_sorted(sorted: &[f64], fraction: f64) -> Option<f64> {
    if sorted.is_empty() {
        return None;
    }
    let position = fraction.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let below = position.floor() as usize;
    let above = position.ceil() as usize;
    let weight = position - below as f64;
    Some(sorted[below] + (sorted[above] - sorted[below]) * weight)
}

/// Median and the `quantile_percent` and `100 - quantile_percent` bounds of `values`.
pub fn band(values: &[f64], quantile_percent: f64) -> Option<Band> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    sorted.sort_by(f64::total_cmp);
    let lower_fraction = quantile_percent / 100.0;
    Some(Band {
        lower: quantile_sorted(&sorted, lower_fraction)?,
        median: quantile_sorted(&sorted, 0.5)?,
        upper: quantile_sorted(&sorted, 1.0 - lower_fraction)?,
    })
}

impl Frame {
    /// Frame covering the extent of `points`. A zero extent on an axis gets a span of 1.
    ///
    /// Returns `None` when there are no points.
    pub fn fit(points: &[[f64; 2]], width: f64, height: f64) -> Option<Frame> {
        let x_values: Vec<f64> = points.iter().map(|p| p[0]).collect();
        let y_values: Vec<f64> = points.iter().map(|p| p[1]).collect();
        let (x_min, x_span) = extent_of(&x_values)?;
        let (y_min, y_span) = extent_of(&y_values)?;
        Some(Frame {
            x_min,
            y_min,
            x_span,
            y_span,
            width,
            height,
        })
    }

    /// Frame covering the raw data extent `x` and `y`, each given as `(min, max)`.
    ///
    /// A constant axis gets a span of 1, as in [`Frame::fit`].
    pub fn from_extent(x: (f64, f64), y: (f64, f64), width: f64, height: f64) -> Frame {
        let x_span = x.1 - x.0;
        let y_span = y.1 - y.0;
        Frame {
            x_min: x.0,
            y_min: y.0,
            x_span: if x_span > 0.0 { x_span } else { 1.0 },
            y_span: if y_span > 0.0 { y_span } else { 1.0 },
            width,
            height,
        }
    }

    /// Map a data point to pixel space, with y increasing upwards.
    pub fn to_pixel(&self, point: [f64; 2]) -> [f64; 2] {
        [
            (point[0] - self.x_min) / self.x_span * self.width,
            (point[1] - self.y_min) / self.y_span * self.height,
        ]
    }

    /// Map a pixel-space point back to axis space.
    pub fn to_axis(&self, pixel: [f64; 2]) -> [f64; 2] {
        [
            self.x_min + pixel[0] / self.width * self.x_span,
            self.y_min + pixel[1] / self.height * self.y_span,
        ]
    }
}

/// Minimum and span of `values`, with the span set to 1 when all values are equal.
fn extent_of(values: &[f64]) -> Option<(f64, f64)> {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let min = finite.iter().copied().reduce(f64::min)?;
    let max = finite.iter().copied().reduce(f64::max)?;
    let span = max - min;
    Some((min, if span > 0.0 { span } else { 1.0 }))
}

/// Drawable geometry for one collapsed group within `frame`, in axis space.
///
/// The rhombus has its diagonals on the group's rangefinder half-spans, turned to the slope of
/// the sample. It is built in pixel space so its diagonals are perpendicular on screen. Its
/// vertices are clipped to the frame, since the true range cannot extend past the data bounds.
pub fn group_geometry(summary: &GroupSummary, frame: &Frame, shape: KiteShape) -> GroupGeometry {
    let median = [summary.x.median, summary.y.median];
    let median_pixel = frame.to_pixel(median);
    let sample_pixels: Vec<[f64; 2]> = summary
        .sample
        .iter()
        .map(|point| frame.to_pixel(*point))
        .collect();
    let along = minimum_rotation_axis(&sample_pixels);
    let across = [-along[1], along[0]];
    let reach_x = reach_of(summary.x, frame.x_span, frame.width);
    let reach_y = reach_of(summary.y, frame.y_span, frame.height);
    let kite_pixels = if reach_x.total() > 0.0 && reach_y.total() > 0.0 {
        match shape {
            KiteShape::Rhombus => rhombus_pixels(median_pixel, along, across, reach_x, reach_y),
            KiteShape::Ellipse => ellipse_pixels(median_pixel, along, across, reach_x, reach_y),
        }
    } else {
        Vec::new()
    };
    let kite = clip_polygon(&kite_pixels, frame.width, frame.height)
        .iter()
        .map(|vertex| frame.to_axis(*vertex))
        .collect();
    // The slope runs along the x diagonal. A group with no x spread is a vertical line, so it
    // runs along the y diagonal instead.
    let slope = if reach_x.total() > 0.0 {
        slope_segment(median_pixel, along, reach_x, frame)
    } else if reach_y.total() > 0.0 {
        slope_segment(median_pixel, across, reach_y, frame)
    } else {
        None
    };
    GroupGeometry {
        median,
        kite,
        slope,
    }
}

/// Map axis-space geometry to data values, densifying each edge so it stays straight on screen.
pub fn in_data_space(
    geometry: &GroupGeometry,
    x_scale: AxisScale,
    y_scale: AxisScale,
) -> DataGeometry {
    let slope_vertices: Vec<[f64; 2]> =
        geometry.slope.map(|ends| ends.to_vec()).unwrap_or_default();
    DataGeometry {
        median: [
            x_scale.inverse(geometry.median[0]),
            y_scale.inverse(geometry.median[1]),
        ],
        kite: densify_to_data(&geometry.kite, true, x_scale, y_scale),
        slope: densify_to_data(&slope_vertices, false, x_scale, y_scale),
    }
}

/// Number of samples per edge when mapping a polyline back to data.
const DENSIFY_STEPS: usize = 16;

/// Sample each edge of `vertices` in axis space and invert to data values.
///
/// A closed polygon also draws its last edge back to the first vertex.
fn densify_to_data(
    vertices: &[[f64; 2]],
    closed: bool,
    x_scale: AxisScale,
    y_scale: AxisScale,
) -> Vec<[f64; 2]> {
    let count = vertices.len();
    let edges = if closed {
        count
    } else {
        count.saturating_sub(1)
    };
    let mut data = Vec::with_capacity(edges * DENSIFY_STEPS + 1);
    for index in 0..edges {
        let start = vertices[index];
        let end = vertices[(index + 1) % count];
        for step in 0..DENSIFY_STEPS {
            let point = lerp(start, end, step as f64 / DENSIFY_STEPS as f64);
            data.push([x_scale.inverse(point[0]), y_scale.inverse(point[1])]);
        }
    }
    if !closed {
        if let Some(last) = vertices.last() {
            data.push([x_scale.inverse(last[0]), y_scale.inverse(last[1])]);
        }
    }
    data
}

/// Shape drawn around a collapsed group's median.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KiteShape {
    /// Four straight edges through the quantile bounds.
    #[default]
    Rhombus,
    /// Smooth outline with a separate semi-axis on each side of the median.
    Ellipse,
}

/// Number of vertices sampled around an ellipse.
const ELLIPSE_STEPS: usize = 72;

/// Distances from a median to the two ends of a band on one axis, in pixels.
///
/// The ends differ when the band is skewed, so the kite is asymmetric about the median.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reach {
    negative: f64,
    positive: f64,
}

impl Reach {
    fn total(self) -> f64 {
        self.negative + self.positive
    }
}

/// Reach of a band on one axis, measured separately below and above the median.
fn reach_of(band: Band, data_span: f64, pixels: f64) -> Reach {
    Reach {
        negative: (band.median - band.lower) / data_span * pixels,
        positive: (band.upper - band.median) / data_span * pixels,
    }
}

/// Rhombus vertices in pixel space. `along` carries the x reach and `across` the y reach.
fn rhombus_pixels(
    centre: [f64; 2],
    along: [f64; 2],
    across: [f64; 2],
    reach_x: Reach,
    reach_y: Reach,
) -> Vec<[f64; 2]> {
    vec![
        offset(centre, along, reach_x.positive),
        offset(centre, across, reach_y.positive),
        offset(centre, along, -reach_x.negative),
        offset(centre, across, -reach_y.negative),
    ]
}

/// Ellipse vertices in pixel space, with an area matching the rhombus with the same reaches.
///
/// Each quadrant uses the reach on its own side of the median. The radii are scaled by
/// `sqrt(2 / pi)`, since an ellipse with the rhombus's diagonals has `pi / 2` times its area.
fn ellipse_pixels(
    centre: [f64; 2],
    along: [f64; 2],
    across: [f64; 2],
    reach_x: Reach,
    reach_y: Reach,
) -> Vec<[f64; 2]> {
    let scale = (2.0 / std::f64::consts::PI).sqrt();
    (0..ELLIPSE_STEPS)
        .map(|step| {
            let angle = step as f64 / ELLIPSE_STEPS as f64 * std::f64::consts::TAU;
            let (sin, cos) = angle.sin_cos();
            let radius_x = if cos >= 0.0 {
                reach_x.positive
            } else {
                reach_x.negative
            };
            let radius_y = if sin >= 0.0 {
                reach_y.positive
            } else {
                reach_y.negative
            };
            let along_distance = cos * radius_x * scale;
            let across_distance = sin * radius_y * scale;
            offset(
                offset(centre, along, along_distance),
                across,
                across_distance,
            )
        })
        .collect()
}

fn offset(origin: [f64; 2], direction: [f64; 2], distance: f64) -> [f64; 2] {
    [
        origin[0] + direction[0] * distance,
        origin[1] + direction[1] * distance,
    ]
}

/// Slope segment through `centre` along `direction`, clipped to the frame, in axis space.
///
/// It runs from the negative reach to the positive reach, so it is asymmetric like the kite.
fn slope_segment(
    centre: [f64; 2],
    direction: [f64; 2],
    reach: Reach,
    frame: &Frame,
) -> Option<[[f64; 2]; 2]> {
    let start = offset(centre, direction, -reach.negative);
    let end = offset(centre, direction, reach.positive);
    let (clipped_start, clipped_end) = clip_segment(start, end, frame.width, frame.height)?;
    Some([frame.to_axis(clipped_start), frame.to_axis(clipped_end)])
}

/// Liang–Barsky clip of a segment to the rectangle `[0, width] x [0, height]`.
fn clip_segment(
    start: [f64; 2],
    end: [f64; 2],
    width: f64,
    height: f64,
) -> Option<([f64; 2], [f64; 2])> {
    let delta = [end[0] - start[0], end[1] - start[1]];
    let edges = [
        (-delta[0], start[0]),
        (delta[0], width - start[0]),
        (-delta[1], start[1]),
        (delta[1], height - start[1]),
    ];
    let mut enter = 0.0_f64;
    let mut exit = 1.0_f64;
    for (p, q) in edges {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
            continue;
        }
        let ratio = q / p;
        if p < 0.0 {
            if ratio > exit {
                return None;
            }
            enter = enter.max(ratio);
        } else {
            if ratio < enter {
                return None;
            }
            exit = exit.min(ratio);
        }
    }
    Some((lerp(start, end, enter), lerp(start, end, exit)))
}

/// Sutherland–Hodgman clip of a polygon to the rectangle `[0, width] x [0, height]`.
fn clip_polygon(polygon: &[[f64; 2]], width: f64, height: f64) -> Vec<[f64; 2]> {
    let half_planes: [(usize, f64, f64); 4] = [
        (0, 1.0, 0.0),
        (0, -1.0, width),
        (1, 1.0, 0.0),
        (1, -1.0, height),
    ];
    half_planes
        .iter()
        .fold(polygon.to_vec(), |current, &(axis, sign, offset_value)| {
            clip_half_plane(&current, |point| sign * point[axis] + offset_value)
        })
}

/// Keep the part of `polygon` where `signed_distance` is non-negative.
fn clip_half_plane(
    polygon: &[[f64; 2]],
    signed_distance: impl Fn([f64; 2]) -> f64,
) -> Vec<[f64; 2]> {
    let mut clipped = Vec::with_capacity(polygon.len() + 1);
    for index in 0..polygon.len() {
        let current = polygon[index];
        let next = polygon[(index + 1) % polygon.len()];
        let current_distance = signed_distance(current);
        let next_distance = signed_distance(next);
        let current_inside = current_distance >= 0.0;
        if current_inside {
            clipped.push(current);
        }
        if current_inside != (next_distance >= 0.0) {
            let fraction = current_distance / (current_distance - next_distance);
            clipped.push(lerp(current, next, fraction));
        }
    }
    clipped
}

fn lerp(start: [f64; 2], end: [f64; 2], fraction: f64) -> [f64; 2] {
    [
        start[0] + (end[0] - start[0]) * fraction,
        start[1] + (end[1] - start[1]) * fraction,
    ]
}

/// Unit vector for the x diagonal of a kite, turned by the smallest angle that brings the
/// trend of `points` onto one of its axes.
///
/// The trend is the principal axis of the covariance. Folding it into `[-45, 45]` degrees
/// means the x diagonal turns while the y diagonal follows the trend when it is steeper.
/// Falls back to the x axis when there are no points.
fn minimum_rotation_axis(points: &[[f64; 2]]) -> [f64; 2] {
    if points.is_empty() {
        return [1.0, 0.0];
    }
    let count = points.len() as f64;
    let mean_x = points.iter().map(|p| p[0]).sum::<f64>() / count;
    let mean_y = points.iter().map(|p| p[1]).sum::<f64>() / count;
    let (mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0);
    for point in points {
        let dx = point[0] - mean_x;
        let dy = point[1] - mean_y;
        sxx += dx * dx;
        syy += dy * dy;
        sxy += dx * dy;
    }
    let trend = 0.5 * (2.0 * sxy).atan2(sxx - syy);
    let folded = trend - FRAC_PI_2 * (trend / FRAC_PI_2).round();
    [folded.cos(), folded.sin()]
}

/// The taxa whose points form one collapsed group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollapseGroup {
    /// The drawn taxon, or the parent whose undrawn children are merged.
    pub key: String,
    /// Taxa whose subtrees hold the group's points. Groups from one plan are disjoint.
    pub member_ids: Vec<String>,
}

/// Map each tip of a collapse plan to the taxa whose points it summarises.
///
/// A drawn taxon covers its own subtree. A group tip covers the children of its parent that
/// are not drawn. Errors when a group tip's parent is missing from `nodes`.
pub fn groups_from_plan(
    nodes: &HashMap<String, CollapseNode>,
    plan: &CollapsePlan,
) -> Result<Vec<CollapseGroup>, String> {
    let drawn: HashSet<&str> = plan
        .tips
        .iter()
        .filter_map(|tip| match tip {
            CollapsedTip::Taxon { taxon_id, .. } => Some(taxon_id.as_str()),
            CollapsedTip::Group { .. } => None,
        })
        .collect();
    plan.tips
        .iter()
        .map(|tip| match tip {
            CollapsedTip::Taxon { taxon_id, .. } => Ok(CollapseGroup {
                key: taxon_id.clone(),
                member_ids: vec![taxon_id.clone()],
            }),
            CollapsedTip::Group { parent_id, .. } => {
                let parent = nodes
                    .get(parent_id)
                    .ok_or_else(|| format!("group parent {parent_id} is not in the tree"))?;
                let member_ids = parent
                    .children
                    .iter()
                    .filter(|child| !drawn.contains(child.as_str()))
                    .cloned()
                    .collect();
                Ok(CollapseGroup {
                    key: parent_id.clone(),
                    member_ids,
                })
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantile_interpolates_between_sorted_values() {
        let sorted = [0.0, 10.0, 20.0, 30.0];
        assert_eq!(quantile_sorted(&sorted, 0.0), Some(0.0));
        assert_eq!(quantile_sorted(&sorted, 1.0), Some(30.0));
        assert_eq!(quantile_sorted(&sorted, 0.5), Some(15.0));
        assert_eq!(quantile_sorted(&[], 0.5), None);
    }

    #[test]
    fn band_uses_quantile_and_its_complement() {
        let values: Vec<f64> = (0..=100).map(f64::from).collect();
        let summary = band(&values, 25.0).unwrap();
        assert!((summary.lower - 25.0).abs() < 1e-9);
        assert!((summary.median - 50.0).abs() < 1e-9);
        assert!((summary.upper - 75.0).abs() < 1e-9);
    }

    fn unit_frame() -> Frame {
        Frame {
            x_min: 0.0,
            y_min: 0.0,
            x_span: 100.0,
            y_span: 100.0,
            width: 100.0,
            height: 100.0,
        }
    }

    fn summary_with(x: (f64, f64, f64), y: (f64, f64, f64), sample: Vec<[f64; 2]>) -> GroupSummary {
        GroupSummary {
            x: Band {
                lower: x.0,
                median: x.1,
                upper: x.2,
            },
            y: Band {
                lower: y.0,
                median: y.1,
                upper: y.2,
            },
            sample,
        }
    }

    #[test]
    fn frame_fit_gives_a_unit_span_to_a_constant_axis() {
        let frame = Frame::fit(&[[1.0, 5.0], [3.0, 5.0]], 100.0, 100.0).unwrap();
        assert_eq!(frame.x_span, 2.0);
        assert_eq!(frame.y_span, 1.0);
        assert!(Frame::fit(&[], 100.0, 100.0).is_none());
    }

    #[test]
    fn rhombus_turns_the_trend_onto_its_axes() {
        let diagonal: Vec<[f64; 2]> = (0..50).map(|i| [f64::from(i), f64::from(i)]).collect();
        let summary = summary_with((40.0, 50.0, 60.0), (40.0, 50.0, 60.0), diagonal);
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus);
        assert_eq!(geometry.kite.len(), 4);
        // A 45 degree trend folds to -45 degrees: the x diagonal runs down-right.
        let reach = 10.0 / std::f64::consts::SQRT_2;
        assert!((geometry.kite[0][0] - (50.0 + reach)).abs() < 1e-6);
        assert!((geometry.kite[0][1] - (50.0 - reach)).abs() < 1e-6);
    }

    #[test]
    fn rhombus_is_asymmetric_when_the_band_is_skewed() {
        let diagonal: Vec<[f64; 2]> = (0..50).map(|i| [f64::from(i), f64::from(i)]).collect();
        let summary = summary_with((40.0, 50.0, 80.0), (40.0, 50.0, 60.0), diagonal);
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus);
        let centre = [50.0, 50.0];
        // Projection onto the x diagonal, which runs along (1, -1) for this trend.
        let projections: Vec<f64> = geometry
            .kite
            .iter()
            .map(|vertex| {
                let offset_x = vertex[0] - centre[0];
                let offset_y = vertex[1] - centre[1];
                (offset_x - offset_y) / std::f64::consts::SQRT_2
            })
            .collect();
        let longest = projections.iter().copied().reduce(f64::max).unwrap();
        let shortest = projections.iter().copied().reduce(f64::min).unwrap();
        let long_reach = 30.0;
        let short_reach = 10.0;
        assert!((longest.abs().max(shortest.abs()) - long_reach).abs() < 1e-6);
        assert!((longest + shortest).abs() > 1.0);
        assert!((longest - shortest - (long_reach + short_reach)).abs() < 1e-6);
    }

    #[test]
    fn ellipse_has_one_vertex_per_step_and_asymmetric_reach() {
        let diagonal: Vec<[f64; 2]> = (0..50).map(|i| [f64::from(i), f64::from(i)]).collect();
        let summary = summary_with((40.0, 50.0, 80.0), (40.0, 50.0, 60.0), diagonal);
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Ellipse);
        assert_eq!(geometry.kite.len(), ELLIPSE_STEPS);
        let scale = (2.0 / std::f64::consts::PI).sqrt();
        let longest = geometry
            .kite
            .iter()
            .map(|vertex| ((vertex[0] - 50.0) - (vertex[1] - 50.0)) / std::f64::consts::SQRT_2)
            .map(f64::abs)
            .fold(0.0, f64::max);
        assert!((longest - 30.0 * scale).abs() < 1e-6);
    }

    #[test]
    fn frame_from_extent_uses_raw_bounds() {
        let frame = Frame::from_extent((0.0, 100.0), (5.0, 5.0), 100.0, 100.0);
        assert_eq!(frame.x_span, 100.0);
        assert_eq!(frame.y_span, 1.0);
        assert_eq!(frame.to_pixel([50.0, 5.0]), [50.0, 0.0]);
    }

    #[test]
    fn rhombus_is_clipped_to_the_frame() {
        let diagonal: Vec<[f64; 2]> = (0..50).map(|i| [f64::from(i), f64::from(i)]).collect();
        let summary = summary_with((60.0, 95.0, 130.0), (60.0, 95.0, 130.0), diagonal);
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus);
        assert!(geometry.kite.len() >= 3);
        for vertex in &geometry.kite {
            assert!(vertex[0] >= -1e-9 && vertex[0] <= 100.0 + 1e-9);
            assert!(vertex[1] >= -1e-9 && vertex[1] <= 100.0 + 1e-9);
        }
    }

    #[test]
    fn zero_width_group_is_a_slope_line_without_a_kite() {
        let vertical = vec![[50.0, 40.0], [50.0, 60.0]];
        let summary = summary_with((50.0, 50.0, 50.0), (40.0, 50.0, 60.0), vertical);
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus);
        assert!(geometry.kite.is_empty());
        let slope = geometry.slope.expect("slope");
        assert!((slope[0][1] - 40.0).abs() < 1e-6);
        assert!((slope[1][1] - 60.0).abs() < 1e-6);
    }

    #[test]
    fn log_geometry_is_densified_back_to_data() {
        let geometry = GroupGeometry {
            median: [1.0, 1.0],
            kite: Vec::new(),
            slope: Some([[0.0, 0.0], [2.0, 2.0]]),
        };
        let data = in_data_space(&geometry, AxisScale::Log10, AxisScale::Log10);
        assert_eq!(data.median, [10.0, 10.0]);
        assert_eq!(data.slope.len(), DENSIFY_STEPS + 1);
        let middle = data.slope[DENSIFY_STEPS / 2];
        assert!((middle[0] - 10.0).abs() < 1e-9 && (middle[1] - 10.0).abs() < 1e-9);
        assert!((data.slope[DENSIFY_STEPS][0] - 100.0).abs() < 1e-9);
    }

    #[test]
    fn log_scale_rejects_non_positive_values() {
        assert_eq!(AxisScale::Log10.forward(0.0), None);
        assert_eq!(AxisScale::Log10.forward(-3.0), None);
        assert!((AxisScale::Log10.forward(100.0).unwrap() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn point_group_has_no_kite_or_slope() {
        let summary = summary_with((50.0, 50.0, 50.0), (50.0, 50.0, 50.0), Vec::new());
        let geometry = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus);
        assert!(geometry.kite.is_empty());
        assert!(geometry.slope.is_none());
    }

    #[test]
    fn slope_is_clipped_to_the_frame() {
        let diagonal = vec![[0.0, 0.0], [50.0, 50.0], [100.0, 100.0]];
        let summary = summary_with((0.0, 50.0, 200.0), (0.0, 50.0, 200.0), diagonal);
        let slope = group_geometry(&summary, &unit_frame(), KiteShape::Rhombus)
            .slope
            .expect("slope");
        // The x diagonal runs along (1, -1) for this trend. Its negative end is inside the
        // frame, and its positive end leaves through the lower edge at (100, 0).
        let start_offset = 50.0 / std::f64::consts::SQRT_2;
        assert!((slope[0][0] - (50.0 - start_offset)).abs() < 1e-6);
        assert!((slope[0][1] - (50.0 + start_offset)).abs() < 1e-6);
        assert!((slope[1][0] - 100.0).abs() < 1e-6 && slope[1][1].abs() < 1e-6);
    }

    fn node(match_count: u64, children: &[&str]) -> CollapseNode {
        CollapseNode {
            match_count,
            children: children.iter().map(|id| id.to_string()).collect(),
        }
    }

    #[test]
    fn groups_split_a_polytomy_between_drawn_and_merged_children() {
        let nodes = HashMap::from([
            ("root".to_string(), node(4, &["a", "b", "c"])),
            ("a".to_string(), node(1, &[])),
            ("b".to_string(), node(1, &[])),
            ("c".to_string(), node(2, &[])),
        ]);
        let plan = CollapsePlan {
            expanded: Default::default(),
            tips: vec![
                CollapsedTip::Taxon {
                    taxon_id: "a".to_string(),
                    collapsed: false,
                    direct_descendant_count: 0,
                    match_count: 1,
                },
                CollapsedTip::Group {
                    parent_id: "root".to_string(),
                    direct_descendant_count: 2,
                    match_count: 3,
                },
            ],
        };
        let groups = groups_from_plan(&nodes, &plan).unwrap();
        assert_eq!(groups[0].member_ids, vec!["a".to_string()]);
        assert_eq!(groups[1].key, "root");
        assert_eq!(groups[1].member_ids, vec!["b".to_string(), "c".to_string()]);
    }

    #[test]
    fn groups_error_when_group_parent_is_missing() {
        let plan = CollapsePlan {
            expanded: Default::default(),
            tips: vec![CollapsedTip::Group {
                parent_id: "missing".to_string(),
                direct_descendant_count: 1,
                match_count: 1,
            }],
        };
        assert!(groups_from_plan(&HashMap::new(), &plan).is_err());
    }
}
