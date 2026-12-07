//! Sequential color ramps and value scales shared by value bands and tree heatmaps.
//!
//! A ramp runs from `low` at fraction 0 to `high` at fraction 1. Fractions are linear in the
//! scale's transformed space, so Rust and the Vega scale built by [`ramp_scale`] agree on colors.

use serde_json::{json, Value};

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

/// Two-color sequential ramp from `low` (fraction 0) to `high` (fraction 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RampColors {
    low: [u8; 3],
    high: [u8; 3],
}

impl Default for RampColors {
    fn default() -> Self {
        Self {
            low: DEFAULT_LOW,
            high: DEFAULT_HIGH,
        }
    }
}

impl RampColors {
    /// Hex color at `fraction`; fractions outside `0.0..=1.0` are clamped.
    pub fn color_at(&self, fraction: f64) -> String {
        let t = fraction.clamp(0.0, 1.0);
        let channels: [u8; 3] = std::array::from_fn(|channel| {
            let (low, high) = (f64::from(self.low[channel]), f64::from(self.high[channel]));
            (low + (high - low) * t).round() as u8
        });
        hex(channels)
    }

    /// Hex colors of the low and high ends, in that order.
    fn ends(&self) -> [String; 2] {
        [hex(self.low), hex(self.high)]
    }
}

/// Parse a `colors` list of exactly two `#rrggbb` strings; absent means the default ramp.
pub fn parse_ramp_colors(colors: Option<&Value>) -> Result<RampColors, String> {
    let Some(colors) = colors else {
        return Ok(RampColors::default());
    };
    let Some([low, high]) = colors.as_array().map(Vec::as_slice) else {
        return Err(format!(
            "colors must be a list of two hex colors, got {colors}"
        ));
    };
    Ok(RampColors {
        low: parse_hex(low)?,
        high: parse_hex(high)?,
    })
}

/// Read the `colors` setting, falling back to the legacy `colours` key.
pub(super) fn colors_setting(config: &Value) -> Option<&Value> {
    config.get("colors").or_else(|| config.get("colours"))
}

/// Parse a `#rrggbb` color into its red, green and blue channels.
fn parse_hex(value: &Value) -> Result<[u8; 3], String> {
    let digits = value
        .as_str()
        .and_then(|text| text.strip_prefix('#'))
        .filter(|digits| digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let Some(digits) = digits else {
        return Err(format!("color must be #rrggbb, got {value}"));
    };
    Ok(std::array::from_fn(|channel| {
        u8::from_str_radix(&digits[channel * 2..channel * 2 + 2], 16).unwrap_or_default()
    }))
}

/// Format channels as a lowercase `#rrggbb` string.
fn hex(channels: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", channels[0], channels[1], channels[2])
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

/// Vega scale named `name` that maps `domain` on `scale` to the ends of `ramp`.
///
/// Returns `None` for scale names without a Vega color ramp.
pub fn ramp_scale(name: &str, scale: &str, domain: [f64; 2], ramp: RampColors) -> Option<Value> {
    let mut spec = match scale {
        "linear" => json!({"type": "linear"}),
        "sqrt" => json!({"type": "sqrt"}),
        "log10" => json!({"type": "log", "base": 10}),
        "log2" => json!({"type": "log", "base": 2}),
        _ => return None,
    };
    let [low, high] = ramp.ends();
    spec["name"] = json!(name);
    spec["domain"] = json!(domain);
    spec["range"] = json!([low, high]);
    Some(spec)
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
        assert_eq!(ramp.ends(), ["#000000".to_string(), "#ff0000".to_string()]);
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
        let scale = ramp_scale("s", "log10", [1.0, 100.0], RampColors::default()).unwrap();
        assert_eq!(scale["type"], "log");
        assert_eq!(scale["base"], 10);
        assert_eq!(scale["name"], "s");
        assert_eq!(scale["domain"], json!([1.0, 100.0]));
        assert_eq!(scale["range"], json!(["#f7fbff", "#08306b"]));
    }

    #[test]
    fn ramp_scale_skips_scales_without_a_color_ramp() {
        assert!(ramp_scale("s", "proportion", [0.0, 1.0], RampColors::default()).is_none());
    }

    #[test]
    fn append_ramp_legend_uses_a_thin_gradient_and_the_given_title() {
        let mut spec = json!({"scales": [], "legends": []});
        let scale = ramp_scale("s", "linear", [0.0, 1.0], RampColors::default()).unwrap();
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
