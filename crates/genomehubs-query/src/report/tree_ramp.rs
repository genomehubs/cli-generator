//! Sequential color ramps and value scales shared by value bands and tree heatmaps.
//!
//! A ramp runs from `low` at fraction 0 to `high` at fraction 1. Fractions are linear in the
//! scale's transformed space, so Rust and the Vega scale built by [`ramp_scale`] agree on colors.

use serde_json::{json, Value};

use super::palette::{hex_from_rgb, interpolate, rgb_from_hex, Palette, Rgb};
use super::tree_category::append_to;

/// Default low end of the ramp, a pale blue.
const DEFAULT_LOW: [u8; 3] = [247, 251, 255];
/// Default high end of the ramp, a dark navy.
const DEFAULT_HIGH: [u8; 3] = [8, 48, 107];
/// Scale used when none is given.
const DEFAULT_SCALE: &str = "linear";
/// Thickness of the legend's color bar, in pixels.
const GRADIENT_THICKNESS_PX: f64 = 8.0;
/// Length of the legend's color bar, in pixels.
const GRADIENT_LENGTH_PX: f64 = 160.0;
/// Widest legend title in pixels, so wrapped title lines are not truncated.
const LEGEND_TITLE_LIMIT_PX: f64 = 400.0;
/// d3-format for legend values: three significant digits with SI suffixes.
const LEGEND_VALUE_FORMAT: &str = ".3~s";

/// Sequential ramp through its ordered color stops, from the low end (fraction 0) to the high end.
///
/// Stops are spaced evenly in the scale's transformed space, so two stops give a plain blend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RampColors {
    stops: Vec<Rgb>,
}

impl Default for RampColors {
    fn default() -> Self {
        Self {
            stops: vec![DEFAULT_LOW, DEFAULT_HIGH],
        }
    }
}

impl RampColors {
    /// The stop at `fraction` along the ramp, for the legend and the Vega range.
    pub fn color_at(&self, fraction: f64) -> String {
        hex_from_rgb(interpolate(&self.stops, fraction))
    }
}

/// Parse a `colors` list of two or more `#rrggbb` strings; absent means the default ramp.
pub fn parse_ramp_colors(colors: Option<&Value>) -> Result<RampColors, String> {
    let Some(colors) = colors else {
        return Ok(RampColors::default());
    };
    let Some(values) = colors.as_array().filter(|values| values.len() >= 2) else {
        return Err(format!(
            "colors must be a list of at least two hex colors, got {colors}"
        ));
    };
    let stops = values
        .iter()
        .map(parse_hex)
        .collect::<Result<Vec<Rgb>, String>>()?;
    Ok(RampColors { stops })
}

/// Resolve the ramp for a track or heatmap from its config and the report palette.
///
/// An explicit `colors` list wins, then the track's own `palette`, then the report palette when
/// it can form a ramp. Otherwise the default two-color ramp is used.
pub(super) fn ramp_colors(config: &Value, report: &Palette) -> Result<RampColors, String> {
    if let Some(colors) = colors_setting(config) {
        return parse_ramp_colors(Some(colors));
    }
    if let Some(setting) = config.get("palette") {
        return Ok(RampColors {
            stops: Palette::parse(Some(setting))?.ramp_stops()?,
        });
    }
    if report.is_ramp_capable() {
        return Ok(RampColors {
            stops: report.ramp_stops()?,
        });
    }
    Ok(RampColors::default())
}

/// Read the `colors` setting, falling back to the legacy `colours` key.
pub(super) fn colors_setting(config: &Value) -> Option<&Value> {
    config.get("colors").or_else(|| config.get("colours"))
}

/// Parse a `#rrggbb` color from a JSON string.
fn parse_hex(value: &Value) -> Result<Rgb, String> {
    value
        .as_str()
        .and_then(rgb_from_hex)
        .ok_or_else(|| format!("color must be #rrggbb, got {value}"))
}

/// Parse a `scale` name: `linear`, `log10`, `log2`, or `sqrt`. Absent means `linear`.
pub fn parse_scale(scale: Option<&Value>) -> Result<String, String> {
    let Some(scale) = scale else {
        return Ok(DEFAULT_SCALE.to_string());
    };
    match scale.as_str() {
        Some(name @ ("linear" | "log10" | "log2" | "sqrt")) => Ok(name.to_string()),
        _ => Err(format!(
            "scale must be linear, log10, log2, or sqrt, got {scale}"
        )),
    }
}

/// Apply the scale transform named `scale` to `value`, or `None` if it cannot be placed.
///
/// Non-finite values fail everywhere; log scales reject non-positive values, and `sqrt`
/// rejects negative values. Unknown scale names also yield `None`.
pub fn transform_value(scale: &str, value: f64) -> Option<f64> {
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

/// Fraction of `value` between the ends of `domain` on `scale`, clamped to `0.0..=1.0`.
///
/// Returns `None` when the value or either domain end cannot be transformed, or when the
/// domain is flat.
pub fn scale_fraction(value: f64, scale: &str, domain: [f64; 2]) -> Option<f64> {
    let [low, high] = domain;
    let t_low = transform_value(scale, low)?;
    let t_high = transform_value(scale, high)?;
    let t_value = transform_value(scale, value)?;
    let span = t_high - t_low;
    if !span.is_finite() || span.abs() < f64::EPSILON {
        return None;
    }
    Some(((t_value - t_low) / span).clamp(0.0, 1.0))
}

/// Vega scale named `name` that maps `domain` on `scale` to the stops of `ramp`.
///
/// Two stops map the domain ends directly. More stops are placed at even steps in the scale's
/// transformed space, matching [`RampColors::color_at`].
/// Returns `None` for scale names without a Vega color ramp.
pub fn ramp_scale(name: &str, scale: &str, domain: [f64; 2], ramp: &RampColors) -> Option<Value> {
    let mut spec = match scale {
        "linear" => json!({"type": "linear"}),
        "sqrt" => json!({"type": "sqrt"}),
        "log10" => json!({"type": "log", "base": 10}),
        "log2" => json!({"type": "log", "base": 2}),
        _ => return None,
    };
    spec["name"] = json!(name);
    spec["range"] = json!(ramp
        .stops
        .iter()
        .map(|stop| hex_from_rgb(*stop))
        .collect::<Vec<_>>());
    if ramp.stops.len() == 2 {
        spec["domain"] = json!(domain);
    } else {
        spec["domain"] = json!(stop_domain(scale, domain, ramp.stops.len())?);
    }
    Some(spec)
}

/// `count` domain values evenly spaced in the transformed space of `scale`, from `domain`'s low
/// end to its high end.
fn stop_domain(scale: &str, domain: [f64; 2], count: usize) -> Option<Vec<f64>> {
    let [low, high] = domain;
    let (t_low, t_high) = (transform_value(scale, low)?, transform_value(scale, high)?);
    (0..count)
        .map(|index| {
            let t = t_low + (t_high - t_low) * index as f64 / (count - 1) as f64;
            inverse_transform(scale, t)
        })
        .collect()
}

/// Invert [`transform_value`] for `scale`, or `None` for an unknown scale name.
fn inverse_transform(scale: &str, transformed: f64) -> Option<f64> {
    match scale {
        "linear" => Some(transformed),
        "log10" => Some(10f64.powf(transformed)),
        "log2" => Some(2f64.powf(transformed)),
        "sqrt" => Some(transformed * transformed),
        _ => None,
    }
}

/// Append a ramp `scale` and a compact bottom legend that reads it.
///
/// `title` is a string or a list of lines. The color bar is kept thin to save vertical space.
/// Value labels use SI suffixes (`1k`, `2.5M`) to match the axis ticks.
pub(super) fn append_ramp_legend(spec: &mut Value, scale: Value, title: Value) {
    let fill = scale["name"].clone();
    append_to(spec, "scales", scale);
    append_to(
        spec,
        "legends",
        json!({
            "fill": fill,
            "title": title,
            "format": LEGEND_VALUE_FORMAT,
            "orient": "bottom",
            "direction": "horizontal",
            "titleLimit": LEGEND_TITLE_LIMIT_PX,
            "gradientThickness": GRADIENT_THICKNESS_PX,
            "gradientLength": GRADIENT_LENGTH_PX,
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_ramp_runs_from_light_to_dark_and_clamps() {
        let ramp = RampColors::default();
        assert_eq!(ramp.color_at(0.0), "#f7fbff");
        assert_eq!(ramp.color_at(1.0), "#08306b");
        assert_eq!(ramp.color_at(2.0), "#08306b");
        assert_eq!(ramp.color_at(-1.0), "#f7fbff");
    }

    #[test]
    fn custom_ramp_interpolates_between_its_ends() {
        let ramp = parse_ramp_colors(Some(&json!(["#000000", "#ff0000"]))).unwrap();
        assert_eq!(ramp.color_at(0.5), "#800000");
        assert_eq!(ramp.color_at(0.0), "#000000");
        assert_eq!(ramp.color_at(1.0), "#ff0000");
    }

    #[test]
    fn multi_stop_ramp_passes_through_each_stop() {
        let ramp = parse_ramp_colors(Some(&json!(["#000000", "#00ff00", "#ff0000"]))).unwrap();
        assert_eq!(ramp.color_at(0.5), "#00ff00");
        assert_eq!(ramp.color_at(0.25), "#008000");
    }

    #[test]
    fn ramp_colors_prefers_an_explicit_colors_list() {
        let config = json!({"colors": ["#000000", "#ffffff"], "palette": "viridis"});
        let report = Palette::parse(Some(&json!("Set1"))).unwrap();
        assert_eq!(
            ramp_colors(&config, &report).unwrap().color_at(1.0),
            "#ffffff"
        );
    }

    #[test]
    fn ramp_colors_uses_the_track_palette_then_the_report_palette() {
        let report = Palette::parse(Some(&json!("magma"))).unwrap();
        let track = ramp_colors(&json!({"palette": "viridis"}), &report).unwrap();
        assert_eq!(track.color_at(0.0), "#440154");
        let inherited = ramp_colors(&json!({}), &report).unwrap();
        assert_eq!(inherited.color_at(0.0), "#000004");
    }

    #[test]
    fn ramp_colors_falls_back_to_default_for_a_qualitative_report_palette() {
        let report = Palette::parse(Some(&json!("Set1"))).unwrap();
        assert_eq!(
            ramp_colors(&json!({}), &report).unwrap(),
            RampColors::default()
        );
    }

    #[test]
    fn ramp_colors_rejects_a_qualitative_track_palette() {
        let report = Palette::category10();
        assert!(ramp_colors(&json!({"palette": "Set1"}), &report).is_err());
    }

    #[test]
    fn multi_stop_ramp_scale_spaces_domain_evenly_in_transformed_space() {
        let ramp = parse_ramp_colors(Some(&json!(["#000000", "#808080", "#ffffff"]))).unwrap();
        let scale = ramp_scale("s", "log10", [1.0, 100.0], &ramp).unwrap();
        assert_eq!(scale["domain"], json!([1.0, 10.0, 100.0]));
        assert_eq!(scale["range"], json!(["#000000", "#808080", "#ffffff"]));
    }

    #[test]
    fn parse_ramp_colors_defaults_when_absent() {
        assert_eq!(parse_ramp_colors(None).unwrap(), RampColors::default());
    }

    #[test]
    fn parse_ramp_colors_requires_two_hex_colors() {
        assert!(parse_ramp_colors(Some(&json!(["#000000"]))).is_err());
        assert!(parse_ramp_colors(Some(&json!(["#000000", "#fff"]))).is_err());
        assert!(parse_ramp_colors(Some(&json!(["steelblue", "#ffffff"]))).is_err());
        assert!(parse_ramp_colors(Some(&json!("#000000"))).is_err());
        assert!(parse_ramp_colors(Some(&json!(["#00000g", "#ffffff"]))).is_err());
    }

    #[test]
    fn parse_scale_accepts_known_names_and_defaults_to_linear() {
        assert_eq!(parse_scale(None).unwrap(), "linear");
        assert_eq!(parse_scale(Some(&json!("log10"))).unwrap(), "log10");
        assert!(parse_scale(Some(&json!("proportion"))).is_err());
        assert!(parse_scale(Some(&json!(3))).is_err());
    }

    #[test]
    fn transform_rejects_values_each_scale_cannot_place() {
        assert_eq!(transform_value("log10", 0.0), None);
        assert_eq!(transform_value("sqrt", -1.0), None);
        assert_eq!(transform_value("linear", f64::NAN), None);
        assert_eq!(transform_value("proportion", 1.0), None);
    }

    #[test]
    fn scale_fraction_is_linear_in_transformed_space() {
        assert_eq!(scale_fraction(10.0, "log10", [1.0, 100.0]), Some(0.5));
        assert_eq!(scale_fraction(50.0, "linear", [0.0, 100.0]), Some(0.5));
        assert_eq!(scale_fraction(500.0, "linear", [0.0, 100.0]), Some(1.0));
        assert_eq!(scale_fraction(5.0, "linear", [5.0, 5.0]), None);
    }

    #[test]
    fn ramp_scale_maps_domain_to_ramp_ends() {
        let scale = ramp_scale("s", "log10", [1.0, 100.0], &RampColors::default()).unwrap();
        assert_eq!(scale["type"], "log");
        assert_eq!(scale["base"], 10);
        assert_eq!(scale["name"], "s");
        assert_eq!(scale["domain"], json!([1.0, 100.0]));
        assert_eq!(scale["range"], json!(["#f7fbff", "#08306b"]));
    }

    #[test]
    fn ramp_scale_skips_scales_without_a_color_ramp() {
        assert!(ramp_scale("s", "proportion", [0.0, 1.0], &RampColors::default()).is_none());
    }

    #[test]
    fn append_ramp_legend_uses_a_thin_gradient_and_the_given_title() {
        let mut spec = json!({"scales": [], "legends": []});
        let scale = ramp_scale("s", "linear", [0.0, 1.0], &RampColors::default()).unwrap();
        append_ramp_legend(&mut spec, scale, json!(["a", "b"]));
        assert_eq!(spec["scales"][0]["name"], "s");
        assert_eq!(spec["legends"][0]["fill"], "s");
        assert_eq!(spec["legends"][0]["title"], json!(["a", "b"]));
        assert_eq!(spec["legends"][0]["direction"], "horizontal");
        assert_eq!(spec["legends"][0]["format"], ".3~s");
        assert_eq!(
            spec["legends"][0]["gradientThickness"],
            GRADIENT_THICKNESS_PX
        );
    }
}
