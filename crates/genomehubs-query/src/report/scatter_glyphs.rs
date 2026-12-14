//! Vega-Lite layers that draw collapsed scatter clades beside individual points.
//!
//! Each large group is drawn as a kite fill and a slope line below the points, and as a
//! collapsed marker at its median above them. The geometry comes from [`scatter_collapse`], so
//! the shapes stay straight on log axes and are clipped to the raw data extent.

use serde_json::{json, Map, Value};

use std::f64::consts::FRAC_PI_4;

use super::display::{
    ScatterOptions, COLLAPSED_VALUES, DEFAULT_COLLAPSED_MAX_SIZE, DEFAULT_COLLAPSED_MIN_SIZE,
    DEFAULT_SLOPE_OPACITY, KITE_SHAPES, MARKER_SCALES, POINT_SHAPES,
};
use super::scatter_collapse::{
    group_geometry, in_data_space, AxisScale, Band, DataGeometry, Frame, GroupSummary, KiteShape,
};

/// Neutral colour for slope lines and for groups with no category, so they do not take one.
const GLYPH_COLOUR: &str = "#555555";
/// Colour of a mixed collapsed marker or kite under `collapsed_values: "range"`.
const MIXED_COLOUR: &str = "#999999";
/// Opacity of a kite fill.
const KITE_OPACITY: f64 = 0.1;
/// Minimum opacity of the slope line of a group with no spread on one axis, so it stays visible.
const FLAT_LINE_OPACITY: f64 = 0.19;

/// Area in px² of an outlier diamond, larger than a single point so it stands out.
const OUTLIER_AREA: f64 = 60.0;
/// Default collapsed-marker shape: unfilled, so the category colour reads as an outline.
const DEFAULT_COLLAPSED_SHAPE: &str = "ring";

/// How a collapsed marker takes its category colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MixedValues {
    /// Mixed groups are grey; single-category groups take their category colour.
    #[default]
    Range,
    /// Every group takes its most common category colour.
    Mode,
}

/// Scale of the collapsed-marker size, applied to the group's point count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkerScale {
    #[default]
    Sqrt,
    Log,
}

/// Drawing options for collapsed groups, read from `display.scatter`.
#[derive(Debug, Clone, PartialEq)]
pub struct GlyphStyle {
    pub kite_shape: KiteShape,
    pub collapsed_shape: &'static str,
    pub mixed_values: MixedValues,
    pub marker_scale: MarkerScale,
    /// Opacity of the slope line through each collapsed clade.
    pub slope_opacity: f64,
    /// Marker area range (px²) from the smallest to the largest group, from the diameters.
    pub marker_area_range: [f64; 2],
}

/// Area (px²) of a circle with the given diameter, which is how Vega-Lite sizes markers.
fn diameter_to_area(diameter: f64) -> f64 {
    FRAC_PI_4 * diameter * diameter
}

impl GlyphStyle {
    /// Read the glyph options from a `display` object, rejecting unknown values.
    pub fn from_display(display: &Value) -> Result<Self, String> {
        let options: ScatterOptions = match display.get("scatter").filter(|value| !value.is_null())
        {
            Some(value) => serde_json::from_value(value.clone())
                .map_err(|e| format!("invalid display.scatter: {e}"))?,
            None => ScatterOptions::default(),
        };
        options.validate_collapse()?;
        let kite = choice(
            "kite_shape",
            options.kite_shape.as_deref(),
            &KITE_SHAPES,
            "rhombus",
        )?;
        let shape = choice(
            "collapsed_shape",
            options.collapsed_shape.as_deref(),
            &POINT_SHAPES,
            DEFAULT_COLLAPSED_SHAPE,
        )?;
        let mixed = choice(
            "collapsed_values",
            options.collapsed_values.as_deref(),
            &COLLAPSED_VALUES,
            "range",
        )?;
        let scale = choice(
            "marker_scale",
            options.marker_scale.as_deref(),
            &MARKER_SCALES,
            "sqrt",
        )?;
        Ok(Self {
            kite_shape: if kite == "ellipse" {
                KiteShape::Ellipse
            } else {
                KiteShape::Rhombus
            },
            collapsed_shape: shape,
            mixed_values: if mixed == "mode" {
                MixedValues::Mode
            } else {
                MixedValues::Range
            },
            marker_scale: if scale == "log" {
                MarkerScale::Log
            } else {
                MarkerScale::Sqrt
            },
            slope_opacity: options.slope_opacity.unwrap_or(DEFAULT_SLOPE_OPACITY),
            marker_area_range: [
                diameter_to_area(
                    options
                        .collapsed_min_size
                        .unwrap_or(DEFAULT_COLLAPSED_MIN_SIZE),
                ),
                diameter_to_area(
                    options
                        .collapsed_max_size
                        .unwrap_or(DEFAULT_COLLAPSED_MAX_SIZE),
                ),
            ],
        })
    }
}

/// The option's value if it is one of `allowed`, or `default` when it is unset.
fn choice<'a>(
    name: &str,
    value: Option<&str>,
    allowed: &[&'a str],
    default: &'a str,
) -> Result<&'a str, String> {
    let Some(text) = value else {
        return Ok(default);
    };
    allowed
        .iter()
        .copied()
        .find(|option| *option == text)
        .ok_or_else(|| format!("{name} must be one of {allowed:?}, got \"{text}\""))
}

/// Plot size and axis scales that the glyph geometry is drawn in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plot {
    pub width: f64,
    pub height: f64,
    pub x_scale: AxisScale,
    pub y_scale: AxisScale,
}

/// Axis scale of a spec axis: `"log10"` is log, anything else is linear.
pub fn axis_scale(axis: Option<&Value>) -> AxisScale {
    match axis
        .and_then(|meta| meta.get("scale"))
        .and_then(Value::as_str)
    {
        Some("log10") => AxisScale::Log10,
        _ => AxisScale::Linear,
    }
}

/// Layers drawn under the point layer (`below`) and over it (`above`).
#[derive(Debug, Default, PartialEq)]
pub struct GlyphLayers {
    pub below: Vec<Value>,
    pub above: Vec<Value>,
}

impl GlyphLayers {
    /// Whether there is nothing to draw beside the points.
    pub fn is_empty(&self) -> bool {
        self.below.is_empty() && self.above.is_empty()
    }
}

/// Whether any collapsed group exists, so the point layer must be drawn even with no points.
pub fn has_collapsed_groups(collapsed: &Value) -> bool {
    groups_of(collapsed).iter().next().is_some()
}

fn groups_of(collapsed: &Value) -> &[Value] {
    collapsed
        .get("groups")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

fn threshold_of(collapsed: &Value) -> u64 {
    collapsed
        .get("threshold")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// Whether a group holds enough points to collapse (`count >= threshold`).
fn is_large(group: &Value, threshold: u64) -> bool {
    group
        .get("count")
        .and_then(Value::as_u64)
        .is_some_and(|count| count >= threshold)
}

/// Points `{x, y}` from every sampled point of a group small enough to draw in full.
///
/// Each group's sample holds all its points when the group is at or below the threshold, so
/// drawing the sample draws the whole group.
pub fn sample_points(collapsed: &Value) -> Vec<Value> {
    let threshold = threshold_of(collapsed);
    let mut rows = Vec::new();
    for group in groups_of(collapsed)
        .iter()
        .filter(|group| !is_large(group, threshold))
    {
        let Some(sample) = group.get("sample").and_then(Value::as_array) else {
            continue;
        };
        for pair in sample {
            if let (Some(x), Some(y)) = (pair.get(0), pair.get(1)) {
                rows.push(json!({"x": x, "y": y}));
            }
        }
    }
    rows
}

/// Append a collapsed scatter's sampled points to its raw point rows.
pub fn with_sample_points(cells: Value, collapsed: Option<&Value>) -> Value {
    let (Some(collapsed), Value::Array(mut rows)) = (collapsed, cells.clone()) else {
        return cells;
    };
    rows.extend(sample_points(collapsed));
    Value::Array(rows)
}

/// A large collapsed group, read from the API in data units.
struct Clade<'a> {
    key: &'a Value,
    count: u64,
    x: Band,
    y: Band,
    sample: Vec<[f64; 2]>,
    /// The category of the group, when the report has a category.
    category: Option<GroupCategory<'a>>,
}

/// A group's category: `id` matches the colour scale, `label` is the name shown in legends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GroupCategory<'a> {
    id: &'a str,
    label: &'a str,
    mixed: bool,
}

fn read_band(value: &Value) -> Option<Band> {
    Some(Band {
        lower: value.get("lower")?.as_f64()?,
        median: value.get("median")?.as_f64()?,
        upper: value.get("upper")?.as_f64()?,
    })
}

fn read_sample(value: &Value) -> Vec<[f64; 2]> {
    value.as_array().map_or_else(Vec::new, |pairs| {
        pairs
            .iter()
            .filter_map(|pair| Some([pair.get(0)?.as_f64()?, pair.get(1)?.as_f64()?]))
            .collect()
    })
}

fn read_category(category: &Value) -> Option<GroupCategory<'_>> {
    let id = category.get("value")?.as_str()?;
    Some(GroupCategory {
        id,
        label: category.get("label").and_then(Value::as_str).unwrap_or(id),
        mixed: category.get("mixed")?.as_bool()?,
    })
}

fn read_clade(group: &Value) -> Option<Clade<'_>> {
    let category = group.get("category").and_then(read_category);
    Some(Clade {
        key: group.get("key")?,
        count: group.get("count")?.as_u64()?,
        x: read_band(group.get("x")?)?,
        y: read_band(group.get("y")?)?,
        sample: group.get("sample").map_or_else(Vec::new, read_sample),
        category,
    })
}

fn large_clades(collapsed: &Value) -> Vec<Clade<'_>> {
    let threshold = threshold_of(collapsed);
    groups_of(collapsed)
        .iter()
        .filter(|group| is_large(group, threshold))
        .filter_map(read_clade)
        .collect()
}

fn axis_extent(range: &Value, scale: AxisScale) -> Option<(f64, f64)> {
    Some((
        scale.forward(range.get("min")?.as_f64()?)?,
        scale.forward(range.get("max")?.as_f64()?)?,
    ))
}

/// Frame over the raw data extent of all points, outliers included.
fn frame_of(collapsed: &Value, plot: &Plot) -> Option<Frame> {
    let extent = collapsed.get("extent")?;
    let x = axis_extent(extent.get("x")?, plot.x_scale)?;
    let y = axis_extent(extent.get("y")?, plot.y_scale)?;
    Some(Frame::from_extent(x, y, plot.width, plot.height))
}

fn axis_band(band: Band, scale: AxisScale) -> Option<Band> {
    Some(Band {
        lower: scale.forward(band.lower)?,
        median: scale.forward(band.median)?,
        upper: scale.forward(band.upper)?,
    })
}

/// Geometry of one clade in data units, or `None` when a log axis cannot show its values.
fn draw_clade(
    clade: &Clade,
    frame: &Frame,
    plot: &Plot,
    style: &GlyphStyle,
) -> Option<DataGeometry> {
    let summary = GroupSummary {
        x: axis_band(clade.x, plot.x_scale)?,
        y: axis_band(clade.y, plot.y_scale)?,
        sample: clade
            .sample
            .iter()
            .filter_map(|point| {
                Some([
                    plot.x_scale.forward(point[0])?,
                    plot.y_scale.forward(point[1])?,
                ])
            })
            .collect(),
    };
    let geometry = group_geometry(&summary, frame, style.kite_shape);
    Some(in_data_space(&geometry, plot.x_scale, plot.y_scale))
}

/// Rows of the glyph layers, collected across every large group.
#[derive(Default)]
struct GlyphRows {
    kites: Vec<Value>,
    slopes: Vec<Value>,
    flat_slopes: Vec<Value>,
    markers: Vec<Value>,
}

fn push_vertices(
    rows: &mut Vec<Value>,
    key: &Value,
    points: &[[f64; 2]],
    category: Option<GroupCategory>,
) {
    for (order, point) in points.iter().enumerate() {
        let mut row = json!({"key": key, "order": order, "x": point[0], "y": point[1]});
        if let Some(group) = category {
            row["cat"] = json!(group.id);
            row["cat_label"] = json!(group.label);
            row["mixed"] = json!(group.mixed);
        }
        rows.push(row);
    }
}

fn push_clade_rows(rows: &mut GlyphRows, clade: &Clade, geometry: &DataGeometry) {
    let key = clade.key;
    let category = clade.category.unwrap_or(GroupCategory {
        id: "",
        label: "",
        mixed: true,
    });
    if geometry.kite.is_empty() {
        push_vertices(&mut rows.flat_slopes, key, &geometry.slope, None);
    } else {
        push_vertices(&mut rows.kites, key, &geometry.kite, Some(category));
        push_vertices(&mut rows.slopes, key, &geometry.slope, None);
    }
    rows.markers.push(json!({
        "key": key,
        "x": geometry.median[0],
        "y": geometry.median[1],
        "count": clade.count,
        "cat": category.id,
        "cat_label": category.label,
        "mixed": category.mixed,
    }));
}

/// Layers for the collapsed groups; empty when no group is large or the frame is unusable.
///
/// `x_channel` and `y_channel` are the point layer's positional encodings, so the glyphs share
/// its scales.
pub fn group_layers(
    collapsed: &Value,
    plot: &Plot,
    style: &GlyphStyle,
    x_channel: &Value,
    y_channel: &Value,
) -> GlyphLayers {
    let clades = large_clades(collapsed);
    let Some(frame) = frame_of(collapsed, plot) else {
        return GlyphLayers::default();
    };
    let mut rows = GlyphRows::default();
    for clade in &clades {
        if let Some(geometry) = draw_clade(clade, &frame, plot, style) {
            push_clade_rows(&mut rows, clade, &geometry);
        }
    }
    if rows.markers.is_empty() {
        return GlyphLayers::default();
    }
    let has_category = clades.iter().any(|clade| clade.category.is_some());
    let mut below = Vec::new();
    if !rows.kites.is_empty() {
        below.push(kite_layer(
            &rows.kites,
            has_category,
            style.mixed_values,
            x_channel,
            y_channel,
        ));
    }
    if !rows.slopes.is_empty() {
        below.push(line_layer(
            &rows.slopes,
            style.slope_opacity,
            x_channel,
            y_channel,
        ));
    }
    if !rows.flat_slopes.is_empty() {
        let opacity = style.slope_opacity.max(FLAT_LINE_OPACITY);
        below.push(line_layer(&rows.flat_slopes, opacity, x_channel, y_channel));
    }
    let above = vec![marker_layer(
        &rows.markers,
        style,
        has_category,
        x_channel,
        y_channel,
    )];
    GlyphLayers { below, above }
}

/// Copy of a positional channel that plots `field`, keeping the point layer's axis.
///
/// Vega-Lite drops every shared axis when any layer sets `axis: null`, so the copy keeps the
/// same axis definition and the shared scale keeps every layer on the same coordinates.
fn positional(channel: &Value, field: &str) -> Value {
    let mut map = channel.as_object().cloned().unwrap_or_default();
    map.remove("bin");
    map.insert("field".to_string(), json!(field));
    map.entry("type".to_string())
        .or_insert_with(|| json!("quantitative"));
    Value::Object(map)
}

fn kite_layer(
    rows: &[Value],
    has_category: bool,
    mixed: MixedValues,
    x_channel: &Value,
    y_channel: &Value,
) -> Value {
    let mark = json!({
        "type": "line",
        "interpolate": "linear-closed",
        "filled": true,
        "stroke": null,
        "fillOpacity": KITE_OPACITY,
    });
    let mut layer = line_layer_with_mark(rows, mark, x_channel, y_channel);
    layer["encoding"]["color"] = colour_encoding(has_category, mixed);
    layer
}

fn line_layer(rows: &[Value], opacity: f64, x_channel: &Value, y_channel: &Value) -> Value {
    let mark = json!({
        "type": "line",
        "color": GLYPH_COLOUR,
        "strokeWidth": 1,
        "opacity": opacity,
    });
    line_layer_with_mark(rows, mark, x_channel, y_channel)
}

fn line_layer_with_mark(
    rows: &[Value],
    mark: Value,
    x_channel: &Value,
    y_channel: &Value,
) -> Value {
    json!({
        "data": {"values": rows},
        "mark": mark,
        "encoding": {
            "x": positional(x_channel, "x"),
            "y": positional(y_channel, "y"),
            "order": {"field": "order", "type": "quantitative"},
            "detail": {"field": "key", "type": "nominal"},
        },
    })
}

fn marker_layer(
    rows: &[Value],
    style: &GlyphStyle,
    has_category: bool,
    x_channel: &Value,
    y_channel: &Value,
) -> Value {
    let mut encoding = Map::new();
    encoding.insert("x".to_string(), positional(x_channel, "x"));
    encoding.insert("y".to_string(), positional(y_channel, "y"));
    let counts: Vec<f64> = rows
        .iter()
        .filter_map(|row| row["count"].as_f64())
        .collect();
    encoding.insert(
        "size".to_string(),
        size_encoding(
            style.marker_scale,
            style.marker_area_range,
            style.collapsed_shape,
            &size_legend_values(&counts, style.marker_scale),
        ),
    );
    encoding.insert(
        "color".to_string(),
        colour_encoding(has_category, style.mixed_values),
    );
    json!({
        "data": {"values": rows},
        "mark": point_mark(style.collapsed_shape).unwrap_or_else(|| json!("point")),
        "encoding": Value::Object(encoding),
    })
}

/// Ring sizes for the size legend: the smallest group, one mid value and the largest.
///
/// The mid is geometric on a log scale, so it sits halfway in the scale's own units.
/// Explicit values replace Vega's automatic ticks, which start at zero and show no group.
fn size_legend_values(counts: &[f64], scale: MarkerScale) -> Vec<f64> {
    let min = counts.iter().copied().fold(f64::INFINITY, f64::min);
    let max = counts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if !min.is_finite() || !max.is_finite() {
        return Vec::new();
    }
    let mid = match scale {
        MarkerScale::Sqrt => (min + max) / 2.0,
        MarkerScale::Log => (min * max).sqrt(),
    };
    let mut values = vec![min, mid.round(), max];
    values.dedup();
    values
}

/// Marker area from the group's point count. Vega-Lite sizes are areas, so the range is in px².
///
/// The legend shows the marker shape so a reader can match the size key to the plotted markers.
fn size_encoding(
    scale: MarkerScale,
    area_range: [f64; 2],
    shape: &str,
    legend_values: &[f64],
) -> Value {
    let (kind, zero) = match scale {
        MarkerScale::Sqrt => ("sqrt", true),
        MarkerScale::Log => ("log", false),
    };
    let (symbol, filled) = point_symbol(shape).unwrap_or(("circle", true));
    let mut legend = json!({"title": "Points per group", "symbolType": symbol});
    if !legend_values.is_empty() {
        legend["values"] = json!(legend_values);
    }
    if !filled {
        legend["symbolFillColor"] = json!("transparent");
        legend["symbolStrokeColor"] = json!(GLYPH_COLOUR);
    }
    json!({
        "field": "count",
        "type": "quantitative",
        "legend": legend,
        "scale": {"type": kind, "zero": zero, "range": area_range},
    })
}

fn colour_encoding(has_category: bool, mixed: MixedValues) -> Value {
    if !has_category {
        return json!({"value": GLYPH_COLOUR});
    }
    match mixed {
        MixedValues::Mode => json!({"field": "cat", "type": "nominal"}),
        MixedValues::Range => json!({
            "condition": {"test": "datum.mixed", "value": MIXED_COLOUR},
            "field": "cat",
            "type": "nominal",
        }),
    }
}

/// Layer for the dataset-wide outliers found outside the kites; `None` when there are none.
///
/// Outliers are filled diamonds, so they read apart from single points and collapsed rings.
pub fn outlier_layer(collapsed: &Value, x_channel: &Value, y_channel: &Value) -> Option<Value> {
    let rows: Vec<Value> = collapsed
        .get("outliers")?
        .as_array()?
        .iter()
        .filter_map(outlier_row)
        .collect();
    if rows.is_empty() {
        return None;
    }
    let has_category = rows.iter().any(|row| !row["cat"].is_null());
    Some(json!({
        "data": {"values": rows},
        "mark": {"type": "point", "shape": "diamond", "filled": true, "size": OUTLIER_AREA},
        "encoding": {
            "x": positional(x_channel, "x"),
            "y": positional(y_channel, "y"),
            "color": colour_encoding(has_category, MixedValues::Mode),
        },
    }))
}

/// One outlier as a plot row, or `None` when a coordinate is missing.
fn outlier_row(point: &Value) -> Option<Value> {
    let x = point.get("x")?.as_f64()?;
    let y = point.get("y")?.as_f64()?;
    let cat = point.get("category").cloned().unwrap_or(Value::Null);
    let cat_label = point.get("cat_label").cloned().unwrap_or(Value::Null);
    Some(json!({"x": x, "y": y, "cat": cat, "cat_label": cat_label}))
}

/// Move the point mark's `data`, `mark`, `encoding` and `transform` into the first layer, with
/// the glyph layers drawn below and above it.
pub fn wrap_point_layer(base: &mut Value, below: Vec<Value>, above: Vec<Value>) {
    let Some(map) = base.as_object_mut() else {
        return;
    };
    let mut point = Map::new();
    for key in ["data", "mark", "encoding", "transform"] {
        if let Some(value) = map.remove(key) {
            point.insert(key.to_string(), value);
        }
    }
    let mut layers = below;
    layers.push(Value::Object(point));
    layers.extend(above);
    map.insert("layer".to_string(), Value::Array(layers));
}

/// Vega-Lite symbol name and fill flag for a point shape name, or `None` when unrecognised.
fn point_symbol(shape: &str) -> Option<(&'static str, bool)> {
    match shape {
        "dot" => Some(("circle", true)),
        "ring" => Some(("circle", false)),
        "square" => Some(("square", true)),
        "cross" => Some(("cross", false)),
        _ => None,
    }
}

/// The Vega-Lite mark for a point shape name, or `None` when the name is not recognised.
pub fn point_mark(shape: &str) -> Option<Value> {
    let (symbol, filled) = point_symbol(shape)?;
    Some(json!({"type": "point", "shape": symbol, "filled": filled}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLOT: Plot = Plot {
        width: 400.0,
        height: 300.0,
        x_scale: AxisScale::Linear,
        y_scale: AxisScale::Linear,
    };

    fn group(key: &str, count: u64, x: (f64, f64, f64), sample: Value) -> Value {
        json!({
            "key": key,
            "count": count,
            "x": {"lower": x.0, "median": x.1, "upper": x.2},
            "y": {"lower": 2.0, "median": 6.0, "upper": 10.0},
            "sample": sample,
            "category": {"value": "Mammalia", "mixed": false},
        })
    }

    fn fixture() -> Value {
        json!({
            "threshold": 10,
            "extent": {"x": {"min": 0.0, "max": 10.0}, "y": {"min": 0.0, "max": 12.0}},
            "groups": [
                group("small", 2, (1.0, 5.0, 9.0), json!([[1, 2], [3, 4]])),
                group("large", 40, (1.0, 5.0, 9.0), json!([[1, 2], [3, 4], [5, 6], [2, 8]])),
            ],
        })
    }

    fn style() -> GlyphStyle {
        GlyphStyle::from_display(&json!({})).expect("default style")
    }

    fn channel(field: &str) -> Value {
        json!({"field": field, "type": "quantitative"})
    }

    #[test]
    fn sample_points_come_only_from_groups_at_or_below_threshold() {
        let rows = sample_points(&fixture());
        assert_eq!(rows, vec![json!({"x": 1, "y": 2}), json!({"x": 3, "y": 4})]);
    }

    #[test]
    fn large_group_draws_kite_and_slope_below_and_marker_above() {
        let layers = group_layers(&fixture(), &PLOT, &style(), &channel("x"), &channel("y"));
        assert_eq!(layers.below.len(), 2);
        assert_eq!(layers.below[0]["mark"]["filled"], true);
        assert_eq!(layers.below[0]["encoding"]["color"]["field"], "cat");
        assert_eq!(layers.below[1]["mark"]["opacity"], DEFAULT_SLOPE_OPACITY);
        assert_eq!(layers.above.len(), 1);
        assert_eq!(layers.above[0]["data"]["values"][0]["key"], "large");
        assert_eq!(layers.above[0]["data"]["values"][0]["count"], 40);
    }

    #[test]
    fn group_with_no_spread_on_one_axis_draws_a_faint_line_and_no_kite() {
        let collapsed = json!({
            "threshold": 10,
            "extent": {"x": {"min": 0.0, "max": 10.0}, "y": {"min": 0.0, "max": 12.0}},
            "groups": [group("flat", 40, (5.0, 5.0, 5.0), json!([[5, 2], [5, 6]]))],
        });
        let layers = group_layers(&collapsed, &PLOT, &style(), &channel("x"), &channel("y"));
        assert_eq!(layers.below.len(), 1);
        assert_eq!(layers.below[0]["mark"]["opacity"], FLAT_LINE_OPACITY);
    }

    #[test]
    fn small_groups_only_produce_no_glyph_layers() {
        let collapsed = json!({
            "threshold": 10,
            "extent": {"x": {"min": 0.0, "max": 10.0}, "y": {"min": 0.0, "max": 12.0}},
            "groups": [group("small", 2, (1.0, 5.0, 9.0), json!([[1, 2]]))],
        });
        let layers = group_layers(&collapsed, &PLOT, &style(), &channel("x"), &channel("y"));
        assert!(layers.is_empty());
    }

    #[test]
    fn outliers_draw_one_diamond_layer_coloured_by_category() {
        let collapsed = json!({"outliers": [
            {"x": 1.0, "y": 2.0, "category": "complete", "taxon_id": "1"},
            {"x": 3.0, "y": 4.0, "category": null, "taxon_id": "2"},
        ]});
        let layer = outlier_layer(&collapsed, &channel("x"), &channel("y")).expect("layer");
        assert_eq!(layer["mark"]["shape"], "diamond");
        assert_eq!(layer["data"]["values"].as_array().map(Vec::len), Some(2));
        assert_eq!(layer["encoding"]["color"]["field"], "cat");
    }

    #[test]
    fn no_outliers_draws_no_outlier_layer() {
        assert!(outlier_layer(&json!({"outliers": []}), &channel("x"), &channel("y")).is_none());
        assert!(outlier_layer(&fixture(), &channel("x"), &channel("y")).is_none());
    }

    #[test]
    fn log_axis_without_positive_extent_draws_no_glyphs() {
        let plot = Plot {
            x_scale: AxisScale::Log10,
            ..PLOT
        };
        let layers = group_layers(&fixture(), &plot, &style(), &channel("x"), &channel("y"));
        assert!(layers.is_empty());
    }

    #[test]
    fn mixed_range_greys_mixed_groups_and_mode_does_not() {
        let range = colour_encoding(true, MixedValues::Range);
        assert_eq!(range["condition"]["value"], MIXED_COLOUR);
        let mode = colour_encoding(true, MixedValues::Mode);
        assert!(mode.get("condition").is_none());
        assert_eq!(
            colour_encoding(false, MixedValues::Range)["value"],
            GLYPH_COLOUR
        );
    }

    #[test]
    fn kite_rows_carry_category_so_kites_take_the_group_colour() {
        let mut rows = GlyphRows::default();
        let collapsed = fixture();
        let mut clade = large_clades(&collapsed).remove(0);
        clade.category = Some(GroupCategory {
            id: "plant",
            label: "Plantae",
            mixed: false,
        });
        let geometry = DataGeometry {
            kite: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            slope: vec![[0.0, 0.0], [1.0, 1.0]],
            median: [0.5, 0.5],
        };
        push_clade_rows(&mut rows, &clade, &geometry);
        assert_eq!(rows.kites[0]["cat"], "plant");
        assert_eq!(rows.kites[0]["mixed"], false);
        assert!(rows.slopes[0].get("cat").is_none());
    }

    #[test]
    fn slope_opacity_and_marker_diameters_come_from_options() {
        let style = GlyphStyle::from_display(&json!({"scatter": {
            "slope_opacity": 0.4,
            "collapsed_min_size": 10.0,
            "collapsed_max_size": 20.0,
        }}))
        .expect("valid style");
        assert_eq!(style.slope_opacity, 0.4);
        assert!((style.marker_area_range[0] - FRAC_PI_4 * 100.0).abs() < 1e-9);
        assert!((style.marker_area_range[1] - FRAC_PI_4 * 400.0).abs() < 1e-9);
    }

    #[test]
    fn invalid_glyph_lengths_are_rejected() {
        let invalid = [
            json!({"slope_opacity": 1.5}),
            json!({"collapsed_min_size": 0.0}),
            json!({"collapsed_max_size": 500.0}),
            json!({"collapsed_min_size": 30.0, "collapsed_max_size": 20.0}),
        ];
        for scatter in invalid {
            assert!(GlyphStyle::from_display(&json!({ "scatter": scatter })).is_err());
        }
    }

    #[test]
    fn size_legend_matches_collapsed_shape() {
        let ring = size_encoding(MarkerScale::Sqrt, [1.0, 2.0], "ring", &[]);
        assert_eq!(ring["legend"]["symbolType"], "circle");
        assert_eq!(ring["legend"]["symbolFillColor"], "transparent");
        let square = size_encoding(MarkerScale::Log, [1.0, 2.0], "square", &[]);
        assert_eq!(square["legend"]["symbolType"], "square");
        assert!(square["legend"].get("symbolFillColor").is_none());
    }

    #[test]
    fn size_legend_values_are_min_mid_max_without_zero() {
        assert_eq!(
            size_legend_values(&[3.0, 10.0, 41.0], MarkerScale::Sqrt),
            vec![3.0, 22.0, 41.0]
        );
        assert_eq!(
            size_legend_values(&[7.0, 7.0], MarkerScale::Sqrt),
            vec![7.0]
        );
        assert!(size_legend_values(&[], MarkerScale::Sqrt).is_empty());
    }

    #[test]
    fn size_legend_mid_is_geometric_on_log_scale() {
        assert_eq!(
            size_legend_values(&[1.0, 10000.0], MarkerScale::Log),
            vec![1.0, 100.0, 10000.0]
        );
    }

    #[test]
    fn outlier_and_kite_rows_carry_the_category_label() {
        let layer = outlier_layer(
            &json!({"outliers": [{"x": 1.0, "y": 2.0, "category": "6656", "cat_label": "Sebastes", "taxon_id": "1"}]}),
            &channel("x"),
            &channel("y"),
        )
        .expect("outlier layer");
        assert_eq!(layer["data"]["values"][0]["cat_label"], "Sebastes");
    }

    #[test]
    fn category_colour_keeps_its_legend_for_the_category_grid() {
        assert!(colour_encoding(true, MixedValues::Mode)
            .get("legend")
            .is_none());
        assert!(colour_encoding(true, MixedValues::Range)
            .get("legend")
            .is_none());
    }

    #[test]
    fn glyph_style_reads_options_and_rejects_unknown_values() {
        let style = GlyphStyle::from_display(&json!({"scatter": {
            "kite_shape": "ellipse",
            "collapsed_shape": "square",
            "collapsed_values": "mode",
            "marker_scale": "log",
        }}))
        .expect("valid style");
        assert_eq!(style.kite_shape, KiteShape::Ellipse);
        assert_eq!(style.collapsed_shape, "square");
        assert_eq!(style.mixed_values, MixedValues::Mode);
        assert_eq!(style.marker_scale, MarkerScale::Log);
        assert!(GlyphStyle::from_display(&json!({"scatter": {"kite_shape": "star"}})).is_err());
        assert!(
            GlyphStyle::from_display(&json!({"scatter": {"collapsed_values": "median"}})).is_err()
        );
    }

    #[test]
    fn wrap_point_layer_puts_glyphs_below_and_above_the_point_layer() {
        let mut spec =
            json!({"width": 300, "data": {"values": []}, "mark": "point", "encoding": {}});
        wrap_point_layer(
            &mut spec,
            vec![json!({"mark": "line"})],
            vec![json!({"mark": "circle"})],
        );
        assert!(spec.get("mark").is_none());
        assert_eq!(spec["layer"][0]["mark"], "line");
        assert_eq!(spec["layer"][1]["mark"], "point");
        assert_eq!(spec["layer"][2]["mark"], "circle");
        assert_eq!(spec["width"], 300);
    }

    #[test]
    fn point_mark_maps_each_named_shape() {
        assert_eq!(
            point_mark("ring").map(|m| m["filled"].clone()),
            Some(json!(false))
        );
        assert_eq!(
            point_mark("cross").map(|m| m["shape"].clone()),
            Some(json!("cross"))
        );
        assert!(point_mark("star").is_none());
    }
}
