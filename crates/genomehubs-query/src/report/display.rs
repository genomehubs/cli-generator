//! Presentation and visual style options for a report.
//!
//! [`DisplaySpec`] is parsed from the `display` field in the API request and
//! returned unchanged in the response. Rendering is always client-side.
//!
//! Per-report-type options live in the typed sub-structs (`histogram`, `scatter`,
//! `tree`, etc.) embedded in [`DisplaySpec`]. Universal options (title, size,
//! legend, color) are top-level fields.

use serde::{Deserialize, Serialize};

// ── Universal helpers ─────────────────────────────────────────────────────────

/// Legend position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LegendPosition {
    /// No legend.
    None,
    /// Legend above the plot.
    Top,
    /// Legend to the right of the plot (default).
    #[default]
    Right,
    /// Legend below the plot.
    Bottom,
    /// Legend to the left of the plot.
    Left,
}

/// Controls whether tick labels sit directly on tick marks or between them.
///
/// Tick marks always fall on bin boundaries regardless of this setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TickLabelPlacement {
    /// Label is centred on the tick mark.
    ///
    /// Natural for numeric/range bins where the tick value is the boundary
    /// (e.g. a genome-size histogram showing `1Mb`, `10Mb`, `100Mb` at each
    /// boundary tick).
    OnTick,
    /// Label is centred between two consecutive tick marks.
    ///
    /// Natural for keyword/category bins where the label names the bar
    /// occupying that interval (e.g. assembly-level bins: `"chromosome"`,
    /// `"scaffold"`, …).
    BetweenTicks,
}

/// Per-axis tick label and overflow options.
///
/// Embedded in per-report sub-structs for any configurable axis.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AxisOptions {
    /// Override label text for this axis.
    pub label: Option<String>,
    /// Rotate tick labels by this many degrees (positive = counter-clockwise).
    ///
    /// Default: `0` (horizontal). Use `-90` for vertical labels when tick
    /// values are long strings.
    pub tick_label_angle: Option<i16>,
    /// Show every Nth tick label when there are too many to fit without
    /// overlapping.
    ///
    /// `1` = show every label (default). `2` = every other label. `3` = one
    /// in three. `None` = auto: the renderer picks the largest stride that
    /// fits cleanly.
    pub tick_label_stride: Option<u32>,
    /// Maximum characters per keyword tick label before truncation with `…`.
    ///
    /// Applied to string labels only; numeric labels are not truncated.
    /// `None` means no truncation.
    pub tick_label_max_length: Option<usize>,
    /// Position of tick labels relative to tick marks.
    ///
    /// `None` = auto: `OnTick` for numeric/range axes, `BetweenTicks` for
    /// keyword/category axes.
    pub tick_label_placement: Option<TickLabelPlacement>,
    /// Show or hide tick labels entirely.
    /// `None` = auto: show when plot width ≥ `compact_width`.
    pub show_tick_labels: Option<bool>,
    /// d3 format string for tick values on this axis (e.g. `".2s"`).
    /// Overrides `DisplaySpec.number_format` for this axis only.
    pub number_format: Option<String>,
}

// ── Per-report-type sub-structs ───────────────────────────────────────────────

/// Histogram-specific display options.
///
/// Set via `display.histogram` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HistogramOptions {
    /// Stack category series instead of overlaying them.
    pub stacked: Option<bool>,
    /// Display mode for categorized histograms: "stacked", "grouped", or "facet".
    /// When present, overrides `stacked` where applicable.
    pub mode: Option<String>,
    /// Cumulative sum mode: each bar shows the sum of all preceding bars.
    pub cumulative: Option<bool>,
    /// Y-axis scale: `"linear"` (default), `"log10"`, or `"proportion"`.
    ///
    /// `"proportion"` normalises each bar to 1.0.
    pub y_scale: Option<String>,
    /// For cumulative proportions only: `true` (default) makes each bar sum to 1.0;
    /// `false` divides the running totals by the grand total so the last bar reaches 1.0.
    pub per_bin: Option<bool>,
    /// Show each category's total count in the top legend. Default: `true`.
    pub legend_counts: Option<bool>,
    /// X-axis tick label and overflow options.
    pub x_axis: Option<AxisOptions>,
    /// Y-axis tick label and overflow options.
    pub y_axis: Option<AxisOptions>,
}

/// Scatter-specific display options.
///
/// Set via `display.scatter` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScatterOptions {
    /// Z-axis (heatmap density cell color) scale.
    /// One of `"linear"` (default), `"log10"`, `"proportion"`, `"sqrt"`.
    pub z_scale: Option<String>,
    /// Stack mode — color heatmap cells by category proportion.
    pub stacked: Option<bool>,
    /// Reverse the Y axis (high values at bottom).
    pub reversed: Option<bool>,
    /// Highlight a rectangular region of the plot: `"x_min,x_max,y_min,y_max"`
    /// in axis-space coordinates.
    ///
    /// All four bounds are required; use the axis min/max to highlight a full
    /// row or column. Values are in the native axis scale (e.g. log10 values
    /// when the axis is log-scaled).
    pub highlight_area: Option<String>,
    /// Render a reference line from a mathematical equation.
    ///
    /// Accepts a simple two-variable expression in terms of `x` and `y`
    /// (e.g. `"y = x"`, `"y = 2*x + 1"`, `"y = x^2"`). The renderer
    /// evaluates the expression over the visible axis range and draws the
    /// resulting curve. Only one equation line is supported per plot.
    pub equation_line: Option<String>,
    /// Maximum raw data points to overlay before switching to heatmap-only.
    pub scatter_threshold: Option<u32>,
    /// What to do when the point count exceeds `scatter_threshold`: `"collapse"`
    /// (default, summarise clades as rangefinder and kite glyphs) or `"bin"`
    /// (heatmap only).
    pub scatter_overflow: Option<String>,
    /// Lower quantile for the outlier band of a collapsed clade, in percent.
    /// The band runs from this value to `100 - collapse_quantile`. Default: `2.5`.
    pub collapse_quantile: Option<f64>,
    /// Minimum points in a group before it is collapsed; smaller groups are
    /// drawn as individual points. Default: `10`.
    pub collapse_threshold: Option<u32>,
    /// Taxonomic rank used to group points into clades when collapsing. When
    /// unset, the rank comes from the tree planner.
    pub collapse_rank: Option<String>,
    /// Shape of each plotted scatter point: `"dot"` (default, filled circle),
    /// `"ring"` (unfilled circle), `"square"`, or `"cross"`.
    pub point_shape: Option<String>,
    /// Shape of each collapsed-clade marker, from the same set as `point_shape`.
    /// Default: `"ring"`.
    pub collapsed_shape: Option<String>,
    /// Colour of a collapsed marker whose group holds several categories: `"range"`
    /// (default) draws it grey, `"mode"` uses the most common category's colour.
    pub collapsed_values: Option<String>,
    /// Size scale of collapsed markers over their point count: `"sqrt"` (default)
    /// or `"log"`.
    pub marker_scale: Option<String>,
    /// Shape of the kite drawn around each collapsed clade: `"rhombus"` (default)
    /// or `"ellipse"`.
    pub kite_shape: Option<String>,
    /// Opacity of the slope line through each collapsed clade, from 0 to 1.
    /// Default: `0.1`.
    pub slope_opacity: Option<f64>,
    /// Diameter in pixels of the smallest collapsed marker. Default: `9`.
    pub collapsed_min_size: Option<f64>,
    /// Diameter in pixels of the largest collapsed marker. Default: `25`.
    pub collapsed_max_size: Option<f64>,
    /// X-axis options.
    pub x_axis: Option<AxisOptions>,
    /// Y-axis options.
    pub y_axis: Option<AxisOptions>,
}

/// Default lower quantile (percent) for collapsed-clade outlier bands.
pub const DEFAULT_COLLAPSE_QUANTILE: f64 = 2.5;
/// Default minimum group size for collapsing a clade.
pub const DEFAULT_COLLAPSE_THRESHOLD: u32 = 10;
/// Scatter point shapes accepted in `point_shape`.
pub const POINT_SHAPES: [&str; 4] = ["dot", "ring", "square", "cross"];
/// Kite shapes accepted in `kite_shape`.
pub const KITE_SHAPES: [&str; 2] = ["rhombus", "ellipse"];
/// Mixed-group colour rules accepted in `collapsed_values`.
pub const COLLAPSED_VALUES: [&str; 2] = ["range", "mode"];
/// Marker size scales accepted in `marker_scale`.
pub const MARKER_SCALES: [&str; 2] = ["sqrt", "log"];
/// Default slope-line opacity for collapsed clades.
pub const DEFAULT_SLOPE_OPACITY: f64 = 0.1;
/// Default diameter (px) of the smallest collapsed marker.
pub const DEFAULT_COLLAPSED_MIN_SIZE: f64 = 9.0;
/// Default diameter (px) of the largest collapsed marker.
pub const DEFAULT_COLLAPSED_MAX_SIZE: f64 = 25.0;
/// Largest accepted marker diameter (px), so markers stay inside the plot.
pub const MAX_COLLAPSED_SIZE: f64 = 100.0;
/// Points returned per collapsed group for kite fitting. Groups at or below
/// `collapse_threshold` are drawn from this sample, so the threshold cannot exceed it.
pub const COLLAPSE_SAMPLE_PER_GROUP: u32 = 50;

impl ScatterOptions {
    /// Validate the collapse keys, returning an error message for invalid values.
    ///
    /// `collapse_quantile` must lie in `(0, 50)` so the lower and upper bands do
    /// not overlap; `collapse_threshold` must lie in `1..=50` so every group at or
    /// below the threshold is fully contained in its sample; `scatter_overflow` must
    /// be `"collapse"` or `"bin"`.
    pub fn validate_collapse(&self) -> Result<(), String> {
        if let Some(threshold) = self.collapse_threshold {
            if !(1..=COLLAPSE_SAMPLE_PER_GROUP).contains(&threshold) {
                return Err(format!(
                    "collapse_threshold must be in 1..={COLLAPSE_SAMPLE_PER_GROUP}, got {threshold}"
                ));
            }
        }
        if let Some(shape) = &self.point_shape {
            if !POINT_SHAPES.contains(&shape.as_str()) {
                return Err(format!(
                    "point_shape must be one of {POINT_SHAPES:?}, got \"{shape}\""
                ));
            }
        }
        if let Some(mode) = &self.scatter_overflow {
            if mode != "collapse" && mode != "bin" {
                return Err(format!(
                    "scatter_overflow must be \"collapse\" or \"bin\", got \"{mode}\""
                ));
            }
        }
        if let Some(quantile) = self.collapse_quantile {
            if !(quantile > 0.0 && quantile < 50.0) {
                return Err(format!(
                    "collapse_quantile must be in (0, 50), got {quantile}"
                ));
            }
        }
        let choices: [(&str, Option<&str>, &[&str]); 4] = [
            (
                "collapsed_shape",
                self.collapsed_shape.as_deref(),
                &POINT_SHAPES,
            ),
            ("kite_shape", self.kite_shape.as_deref(), &KITE_SHAPES),
            (
                "collapsed_values",
                self.collapsed_values.as_deref(),
                &COLLAPSED_VALUES,
            ),
            ("marker_scale", self.marker_scale.as_deref(), &MARKER_SCALES),
        ];
        for (name, value, allowed) in choices {
            if let Some(text) = value {
                if !allowed.contains(&text) {
                    return Err(format!("{name} must be one of {allowed:?}, got \"{text}\""));
                }
            }
        }
        self.validate_glyph_lengths()
    }

    /// Validate the slope opacity and collapsed marker sizes.
    ///
    /// Sizes are diameters in pixels; the minimum must not exceed the maximum, and unset
    /// values use their defaults in that comparison.
    fn validate_glyph_lengths(&self) -> Result<(), String> {
        if let Some(opacity) = self.slope_opacity {
            if !(0.0..=1.0).contains(&opacity) {
                return Err(format!("slope_opacity must be in 0..=1, got {opacity}"));
            }
        }
        for (name, size) in [
            ("collapsed_min_size", self.collapsed_min_size),
            ("collapsed_max_size", self.collapsed_max_size),
        ] {
            if let Some(size) = size {
                if !(size > 0.0 && size <= MAX_COLLAPSED_SIZE) {
                    return Err(format!(
                        "{name} must be in (0, {MAX_COLLAPSED_SIZE}], got {size}"
                    ));
                }
            }
        }
        let min = self
            .collapsed_min_size
            .unwrap_or(DEFAULT_COLLAPSED_MIN_SIZE);
        let max = self
            .collapsed_max_size
            .unwrap_or(DEFAULT_COLLAPSED_MAX_SIZE);
        if min > max {
            return Err(format!(
                "collapsed_min_size ({min}) must not exceed collapsed_max_size ({max})"
            ));
        }
        Ok(())
    }

    /// Effective overflow mode, defaulting to `"collapse"`.
    pub fn overflow_mode(&self) -> &str {
        self.scatter_overflow.as_deref().unwrap_or("collapse")
    }

    /// Effective lower outlier quantile, defaulting to [`DEFAULT_COLLAPSE_QUANTILE`].
    pub fn effective_collapse_quantile(&self) -> f64 {
        self.collapse_quantile.unwrap_or(DEFAULT_COLLAPSE_QUANTILE)
    }

    /// Effective minimum group size for collapsing, defaulting to [`DEFAULT_COLLAPSE_THRESHOLD`].
    pub fn effective_collapse_threshold(&self) -> u32 {
        self.collapse_threshold
            .unwrap_or(DEFAULT_COLLAPSE_THRESHOLD)
    }
}

/// Count-per-rank bar chart display options.
///
/// Set via `display.count_per_rank` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CountPerRankOptions {
    /// Rank-axis (horizontal bar label) options.
    pub rank_axis: Option<AxisOptions>,
    /// Value-axis options.
    pub value_axis: Option<AxisOptions>,
}

/// Map report display options.
///
/// Set via `display.map` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MapOptions {
    /// Map projection.
    /// One of `"cylindricalEqualArea"` (default), `"mercator"`,
    /// `"naturalEarth1"`, `"orthographic"`.
    pub projection: Option<String>,
    /// Basemap visual theme: `"light"` or `"dark"`.
    pub theme: Option<String>,
    /// Display mode: `"hex"` (hexbin aggregation) or `"point"`.
    /// Auto-selected from point count vs `map_threshold` when `None`.
    pub map_type: Option<String>,
    /// Base layer type: `"map"` (flat 2-D projection, default) or `"globe"`
    /// (interactive 3-D orthographic sphere).
    ///
    /// When `"globe"`, the `projection` field is ignored and the renderer uses
    /// a drag-rotatable orthographic projection.
    pub base_type: Option<String>,
    /// Geographic bounding box: `"lon_min,lat_min,lon_max,lat_max"`.
    pub geo_bounds: Option<String>,
}

/// Tree report display options.
///
/// Set via `display.tree` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TreeOptions {
    /// Tree layout style: `"rect"` (default), `"circ"` (circular), `"radial"`, or `"ring"` (sunburst, one ring per hop from the root; branch lengths ignored).
    pub tree_style: Option<String>,
    /// Arc span in degrees for `"circ"`, `"radial"`, and `"ring"` layouts (default: `360.0`, range `(0, 360]`).
    pub total_angle: Option<f64>,
    /// Angle in degrees of the first tip for `"circ"`, `"radial"`, and `"ring"` layouts, measured clockwise from 3 o'clock (default: `-90.0`, 12 o'clock).
    pub start_angle: Option<f64>,
    /// Tip placement for `"rect"`, `"circ"`, and `"radial"`: `"none"` (default, branch lengths set depth), `"tips"` (ignore branch lengths so all tips align), `"ultrametric"` (keep branch lengths, extend terminal branches so all tips align), or `"labels"` (keep branch lengths, align labels in a column with dotted leaders).
    pub tip_alignment: Option<String>,
    /// Label rotation for `"circ"`, `"radial"`, and `"ring"` layouts: `"flip"` (default, left-half labels turned around to stay upright) or `"continuous"` (labels read outward all the way round).
    pub label_orientation: Option<String>,
    /// Label font size in pixels for tree layouts, shared by every label. Default: a size fitted to the layout. Set at most one of `font_size` and `font_scale`.
    pub font_size: Option<f64>,
    /// Label font size as a share of the shorter canvas side for tree layouts. Set at most one of `font_size` and `font_scale`.
    pub font_scale: Option<f64>,
    /// Font size in pixels for axis tick labels on value and stacked tracks. Default: `11`.
    pub axis_font_size: Option<f64>,
    /// Font size in pixels for legend labels; the legend title is one pixel larger. Default: `11`.
    pub legend_font_size: Option<f64>,
    /// Gridline stroke width in pixels for value and stacked tracks. Default: `0.5`. `0` draws no visible lines.
    pub gridline_width_px: Option<f64>,
    /// Multiplier on every tree font size: labels, tick labels, legend, ring labels, and the credit footer. Applied after `font_size`, `font_scale`, and the fitted default, so one value rescales all text. Default: `1`.
    pub text_scale: Option<f64>,
    /// Stroke width in pixels of the branch lines (not the tip leaders). Default: `1`. `0` hides the branches.
    pub line_thickness_px: Option<f64>,
    /// Stroke width in pixels of the dotted tip leaders that join each tip to its label. Default: `1`. `0` hides the leaders.
    pub leader_width_px: Option<f64>,
    /// Dash pattern of the tip leaders as a list of dash and gap lengths in pixels, like SVG `stroke-dasharray`. Default: `[2, 3]`. `[]` draws solid leaders. Leader colour is the `leader` role in `theme`.
    pub leader_dasharray: Option<Vec<f64>>,
    /// Draw the scientific name of each internal node along its branch, ending at the node. Works for `"rect"`, `"circ"`, and `"radial"`; `"ring"` always names internal nodes. Default: `false`.
    pub internal_labels: Option<bool>,
    /// Font size in pixels for internal node names, times `text_scale`. Default: the tip label size.
    pub internal_font_size: Option<f64>,
    /// Draw internal node names whole, even when they overhang their branch. Default: `false`, which truncates them to fit.
    pub internal_full_names: Option<bool>,
    /// Color theme: a preset name (`"light"` or `"dark"`) or an object with a `preset` and per-role hex overrides. Default: `"light"`.
    pub theme: Option<serde_json::Value>,
    /// How the category axis is drawn: `"fill"` (ring arcs only, default for `"ring"`), `"dot"` (dot on each node, default elsewhere), `"branch"` (branch colored by its node's category), or `"box"` (box around each clade sharing a category). `"fill"` is only valid for `"ring"`; the other modes are only valid for the other styles.
    pub category_display: Option<String>,
    /// Value band beside the tips: `"bar"` (default, a bar per tip with error whiskers), `"arc"` (a wedge per tip with error whiskers; circular layouts only), `"ramp"` (a color tile per tip on a light-to-dark scale with a legend), or `"none"` (no value band). Applies to `"rect"`, `"circ"`, `"radial"`, and `"ring"`; `"arc"` falls back to `"bar"` on `"rect"`.
    pub value_display: Option<String>,
    /// Order of the tip-side bands, listed from the tips outward: `["label", "value"]` (default, labels at the tips) or `["value", "label"]` (values at the tips, labels in a column beyond them). Applies to `"rect"`, `"circ"`, and `"radial"`.
    pub band_order: Option<Vec<String>>,
    /// Tip tracks, listed from the tips outward: a list of objects with a `kind` of `"binary"`, `"stacked"`, `"heatmap"`, `"value"`, `"category"`, or `"phylopic"`. Applies to every layout when a `"phylopic"` track is set.
    pub tracks: Option<serde_json::Value>,
    /// Maximum width of tip labels in pixels; longer labels are truncated with an ellipsis. `0` hides tip labels. Default: fitted to the layout, up to half the canvas for `"rect"` and a quarter of the radius for circular layouts.
    pub tip_label_width: Option<f64>,
    /// Hide source color bars on tree nodes.
    pub hide_source_colors: Option<bool>,
    /// Hide error bars on value bars; same as `error_bar_width: 0`.
    pub hide_error_bars: Option<bool>,
    /// Length in pixels of the min and max markers on value bar error bars; `0` draws no error bars, `1` draws a bare line, and unset keeps markers as tall as the bar.
    pub error_bar_width: Option<f64>,
    /// Gap in pixels between adjacent bars or arcs; `0` fills the row, `1` leaves a one-pixel gap. Default: fill 60% of the row.
    pub bar_gap_px: Option<f64>,
    /// Two-color ramp for value ramp tiles and heatmaps: an object with `colors`, an array of two hex colors (low, high).
    pub ramp: Option<serde_json::Value>,
    /// Hide ancestral value bars (show only direct/descendant values).
    pub hide_ancestral_bars: Option<bool>,
}

/// Arc (Venn-style) report display options.
///
/// Set via `display.arc` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ArcOptions {
    /// Show percentage labels inside arc segments (default: `true`).
    pub show_labels: Option<bool>,
    /// Display mode for multiple arcs: "grouped", or "facet".
    pub mode: Option<String>,
    /// Shape of the arcs: "auto" (default), "ring", "pie", "rainbow", "horizontal" or "vertical".
    /// "auto" resolves to "ring" for single arc, and "rainbow" for 2 or more.
    pub shape: Option<String>,
}

/// Sources data-attribution bar chart display options.
///
/// Set via `display.sources` in the API request.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SourcesOptions {
    /// Source-name axis (horizontal bar labels) options.
    pub source_axis: Option<AxisOptions>,
    /// Value-axis options.
    pub value_axis: Option<AxisOptions>,
}

// ── DisplaySpec ───────────────────────────────────────────────────────────────

/// Presentation and visual style options for a report.
///
/// All fields are optional; missing fields use renderer defaults.
/// Parsed from the `display` field in the API request (which accepts either a
/// YAML string or a JSON object) and returned in the response unchanged.
///
/// Universal options are top-level. Per-report-type options live in the
/// `histogram`, `scatter`, `tree`, `map`, `arc`, `sources`, and
/// `count_per_rank` sub-structs. At most one sub-struct will be populated per
/// response.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DisplaySpec {
    // ── Presentation / layout ─────────────────────────────────────────────────
    /// Main plot title.
    pub title: Option<String>,
    /// Secondary title shown below the main title.
    pub subtitle: Option<String>,
    /// Figure caption shown below the plot.
    pub caption: Option<String>,
    /// Plot width in pixels.
    pub width: Option<u32>,
    /// Plot height in pixels.
    pub height: Option<u32>,
    /// Legend position (default: `right`).
    #[serde(default)]
    pub legend: LegendPosition,
    /// Compact (small colored squares) legend mode.
    ///
    /// `None` = auto-select: compact when plot width < `compact_width`.
    pub compact_legend: Option<bool>,
    /// Width threshold (pixels) below which compact legend is auto-selected.
    pub compact_width: Option<u32>,
    /// Override label for the X axis.
    pub x_label: Option<String>,
    /// Override label for the Y axis.
    pub y_label: Option<String>,
    /// Override label for the category (series) axis / legend header.
    pub cat_label: Option<String>,
    /// Additional fields to include in hover tooltips.
    #[serde(default)]
    pub tooltip_fields: Vec<String>,

    // ── Visual style ──────────────────────────────────────────────────────────
    /// Base font size in points for axis labels, legend text, and tick labels.
    pub font_size: Option<f32>,
    /// Base marker size in pixels for scatter plot points and legend swatches.
    pub marker_size: Option<f32>,
    /// d3 number format string (e.g. `".2s"`). Defaults to automatic.
    pub number_format: Option<String>,
    /// Report-wide color palette: a built-in name (ColorBrewer, viridis family, or
    /// `category10`) or an array of `#rrggbb` hex colors. Qualitative palettes cycle
    /// for categories; sequential and diverging palettes are sampled evenly for ramps.
    pub palette: Option<serde_json::Value>,
    /// Deprecated alias for `palette`. Used only when `palette` is absent.
    pub color_scheme: Option<serde_json::Value>,
    /// Deprecated alias for `palette`. Used only when `palette` and `color_scheme` are absent.
    pub color_palette: Option<String>,
    /// Line width in pixels.
    pub line_width: Option<f32>,
    /// Series opacity (0.0–1.0).
    pub opacity: Option<f32>,

    // ── Per-report-type sub-structs ────────────────────────────────────────────
    /// Histogram-specific options. Populated when `report = "histogram"`.
    pub histogram: Option<HistogramOptions>,
    /// Scatter-specific options. Populated when `report = "scatter"`.
    pub scatter: Option<ScatterOptions>,
    /// Count-per-rank options. Populated when `report = "countPerRank"`.
    pub count_per_rank: Option<CountPerRankOptions>,
    /// Map-specific options. Populated when `report = "map"`.
    pub map: Option<MapOptions>,
    /// Tree-specific options. Populated when `report = "tree"`.
    pub tree: Option<TreeOptions>,
    /// Arc-specific options. Populated when `report = "arc"`.
    pub arc: Option<ArcOptions>,
    /// Sources bar chart options. Populated when `report = "sources"`.
    pub sources: Option<SourcesOptions>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scatter_collapse_defaults_apply_when_unset() {
        let options = ScatterOptions::default();
        assert_eq!(options.overflow_mode(), "collapse");
        assert_eq!(options.effective_collapse_quantile(), 2.5);
        assert_eq!(options.effective_collapse_threshold(), 10);
        assert!(options.validate_collapse().is_ok());
    }

    #[test]
    fn scatter_collapse_rejects_unknown_overflow_mode() {
        let options = ScatterOptions {
            scatter_overflow: Some("hex".to_string()),
            ..Default::default()
        };
        assert!(options.validate_collapse().is_err());
    }

    #[test]
    fn scatter_collapse_quantile_must_leave_bands_disjoint() {
        let options = ScatterOptions {
            collapse_quantile: Some(50.0),
            ..Default::default()
        };
        assert!(options.validate_collapse().is_err());
    }

    #[test]
    fn scatter_collapse_threshold_is_bounded_by_sample_size() {
        let too_large = ScatterOptions {
            collapse_threshold: Some(COLLAPSE_SAMPLE_PER_GROUP + 1),
            ..Default::default()
        };
        assert!(too_large.validate_collapse().is_err());
        let at_limit = ScatterOptions {
            collapse_threshold: Some(COLLAPSE_SAMPLE_PER_GROUP),
            ..Default::default()
        };
        assert!(at_limit.validate_collapse().is_ok());
    }

    #[test]
    fn scatter_point_shape_rejects_unknown_shape() {
        let options = ScatterOptions {
            point_shape: Some("triangle".to_string()),
            ..Default::default()
        };
        assert!(options.validate_collapse().is_err());
        let ring = ScatterOptions {
            point_shape: Some("ring".to_string()),
            ..Default::default()
        };
        assert!(ring.validate_collapse().is_ok());
    }

    #[test]
    fn default_display_spec_is_all_none() {
        let spec = DisplaySpec::default();
        assert!(spec.title.is_none());
        assert!(spec.width.is_none());
        assert!(spec.height.is_none());
        assert_eq!(spec.legend, LegendPosition::Right);
        assert!(spec.tooltip_fields.is_empty());
        assert!(spec.histogram.is_none());
        assert!(spec.scatter.is_none());
        assert!(spec.cat_label.is_none());
        assert!(spec.compact_legend.is_none());
        assert!(spec.font_size.is_none());
        assert!(spec.marker_size.is_none());
    }

    #[test]
    fn round_trips_through_yaml_and_json() {
        let yaml = "title: Genome size\nwidth: 800\nheight: 500\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(spec.title.as_deref(), Some("Genome size"));
        assert_eq!(spec.width, Some(800));
        assert_eq!(spec.height, Some(500));

        let json = serde_json::to_string(&spec).unwrap();
        let roundtrip: DisplaySpec = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.title, spec.title);
        assert_eq!(roundtrip.width, spec.width);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let yaml = "title: Test\nunknown_key: ignored\n";
        let result: Result<DisplaySpec, _> = serde_yaml::from_str(yaml);
        assert!(result.is_ok());
    }

    #[test]
    fn legend_position_deserialises_lowercase() {
        let yaml = "legend: left\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(spec.legend, LegendPosition::Left);
    }

    #[test]
    fn histogram_sub_struct_round_trips() {
        let yaml = "title: Histogram\nhistogram:\n  stacked: true\n  y_scale: log10\n  cumulative: false\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let hist = spec.histogram.as_ref().unwrap();
        assert_eq!(hist.stacked, Some(true));
        assert_eq!(hist.y_scale.as_deref(), Some("log10"));
        assert_eq!(hist.cumulative, Some(false));

        let json = serde_json::to_string(&spec).unwrap();
        let rt: DisplaySpec = serde_json::from_str(&json).unwrap();
        assert_eq!(rt.histogram.as_ref().unwrap().stacked, Some(true));
    }

    #[test]
    fn scatter_highlight_area_round_trips() {
        let yaml = "scatter:\n  z_scale: log10\n  highlight_area: \"1e8,1e10,1e8,1e10\"\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let sc = spec.scatter.as_ref().unwrap();
        assert_eq!(sc.z_scale.as_deref(), Some("log10"));
        assert!(sc.highlight_area.is_some());
    }

    #[test]
    fn cat_label_and_compact_legend_round_trip() {
        let yaml = "cat_label: Assembly level\ncompact_legend: false\ncompact_width: 600\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(spec.cat_label.as_deref(), Some("Assembly level"));
        assert_eq!(spec.compact_legend, Some(false));
        assert_eq!(spec.compact_width, Some(600));
    }

    #[test]
    fn tree_options_bool_flags_round_trip() {
        let yaml = "tree:\n  tree_style: rect\n  hide_ancestral_bars: true\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let tree = spec.tree.as_ref().unwrap();
        assert_eq!(tree.tree_style.as_deref(), Some("rect"));
        assert_eq!(tree.hide_ancestral_bars, Some(true));
    }

    #[test]
    fn tree_options_tip_alignment_round_trip() {
        let yaml = "tree:\n  tip_alignment: labels\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let tree = spec.tree.as_ref().unwrap();
        assert_eq!(tree.tip_alignment.as_deref(), Some("labels"));
    }

    #[test]
    fn tree_options_band_order_round_trip() {
        let yaml = "tree:\n  band_order: [value, label]\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let tree = spec.tree.as_ref().unwrap();
        assert_eq!(
            tree.band_order,
            Some(vec!["value".to_string(), "label".to_string()])
        );
    }

    #[test]
    fn tree_options_font_and_orientation_round_trip() {
        let yaml = "tree:\n  font_size: 8\n  label_orientation: continuous\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let tree = spec.tree.as_ref().unwrap();
        assert_eq!(tree.font_size, Some(8.0));
        assert_eq!(tree.font_scale, None);
        assert_eq!(tree.label_orientation.as_deref(), Some("continuous"));
    }

    #[test]
    fn tree_options_value_display_round_trip() {
        let yaml = "tree:\n  value_display: ramp\n  tip_label_width: 0\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let tree = spec.tree.as_ref().unwrap();
        assert_eq!(tree.value_display.as_deref(), Some("ramp"));
        assert_eq!(tree.tip_label_width, Some(0.0));
    }

    #[test]
    fn axis_options_nested_round_trip() {
        let yaml = "histogram:\n  x_axis:\n    tick_label_angle: -90\n    show_tick_labels: true\n    label: \"Genome size (Gb)\"\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let ax = spec.histogram.as_ref().unwrap().x_axis.as_ref().unwrap();
        assert_eq!(ax.tick_label_angle, Some(-90));
        assert_eq!(ax.show_tick_labels, Some(true));
        assert_eq!(ax.label.as_deref(), Some("Genome size (Gb)"));
    }

    #[test]
    fn tick_label_stride_and_placement_round_trip() {
        let yaml = "histogram:\n  x_axis:\n    tick_label_stride: 3\n    tick_label_max_length: 12\n    tick_label_placement: between_ticks\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let ax = spec.histogram.as_ref().unwrap().x_axis.as_ref().unwrap();
        assert_eq!(ax.tick_label_stride, Some(3));
        assert_eq!(ax.tick_label_max_length, Some(12));
        assert_eq!(
            ax.tick_label_placement,
            Some(TickLabelPlacement::BetweenTicks)
        );

        let json = serde_json::to_string(&spec).unwrap();
        let rt: DisplaySpec = serde_json::from_str(&json).unwrap();
        let ax_rt = rt.histogram.as_ref().unwrap().x_axis.as_ref().unwrap();
        assert_eq!(
            ax_rt.tick_label_placement,
            Some(TickLabelPlacement::BetweenTicks)
        );
    }

    #[test]
    fn scatter_equation_line_separate_from_highlight_area() {
        let yaml =
            "scatter:\n  highlight_area: \"1e8,1e10,1e8,1e10\"\n  equation_line: \"y = x\"\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let sc = spec.scatter.as_ref().unwrap();
        assert!(sc.highlight_area.is_some());
        assert_eq!(sc.equation_line.as_deref(), Some("y = x"));
    }

    #[test]
    fn map_base_type_globe_round_trips() {
        let yaml = "map:\n  base_type: globe\n  projection: orthographic\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        let m = spec.map.as_ref().unwrap();
        assert_eq!(m.base_type.as_deref(), Some("globe"));
        assert_eq!(m.projection.as_deref(), Some("orthographic"));
    }

    #[test]
    fn font_and_marker_size_independent() {
        let yaml = "font_size: 14.0\nmarker_size: 8.0\n";
        let spec: DisplaySpec = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(spec.font_size, Some(14.0));
        assert_eq!(spec.marker_size, Some(8.0));
    }
}
