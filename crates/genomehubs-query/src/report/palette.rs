//! Color palettes for report categories, tracks, and ramps.
//!
//! `display.palette` names a built-in palette (Vega `category10`, a ColorBrewer scheme, a
//! viridis-family ramp, or an R palette such as `heat.colors`) or lists `#rrggbb` colors.
//! Qualitative palettes and lists cycle through their colors. Sequential and diverging palettes
//! are sampled evenly, so `n` categories span the whole ramp. R palettes give the colors R
//! produces for `n`. Only palettes other than qualitative can form a ramp.

use super::palette_data::{COLORBREWER, HCL_SCHEMES, RAMPS};
use super::r_palettes::{RPalette, RAMP_STOP_COUNT, R_PALETTES};
use serde_json::Value;

/// An sRGB color as channel values.
pub(super) type Rgb = [u8; 3];

/// Colors of Vega's `category10` scheme, in order.
const CATEGORY10: [&str; 10] = [
    "#1f77b4", "#ff7f0e", "#2ca02c", "#d62728", "#9467bd", "#8c564b", "#e377c2", "#7f7f7f",
    "#bcbd22", "#17becf",
];

/// How a palette's colors are used when a report needs more colors than it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaletteKind {
    /// Distinct hues that cycle; they cannot form a ramp.
    Qualitative,
    /// Ordered stops from low to high, sampled evenly for categories.
    Sequential,
    /// Ordered stops through a neutral midpoint, sampled evenly for categories.
    Diverging,
    /// A user list of colors that cycles for categories and forms a ramp when used as stops.
    Custom,
}

/// A resolved palette: a name, how its colors are used, and its colors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Palette {
    name: String,
    kind: PaletteKind,
    stops: Vec<Rgb>,
    /// Index into `R_PALETTES` for R palettes, whose colors depend on the count requested.
    r_palette: Option<usize>,
}

impl Palette {
    /// Resolve the palette named by `display.palette`.
    ///
    /// A missing or null value gives `category10`. A name is matched case-insensitively against
    /// the built-in palettes. An array gives a custom palette of `#rrggbb` colors. An unknown
    /// name, an empty array, or an invalid color is an error.
    pub fn parse(setting: Option<&Value>) -> Result<Self, String> {
        match setting {
            None | Some(Value::Null) => Ok(Self::category10()),
            Some(Value::String(name)) => {
                named_palette(name).ok_or_else(|| format!("unknown palette \"{name}\""))
            }
            Some(Value::Array(colors)) => custom_palette(colors),
            Some(_) => Err("palette must be a palette name or an array of hex colors".to_string()),
        }
    }

    /// Vega's `category10` palette, used when a report names no palette.
    pub fn category10() -> Self {
        Self::from_hexes("category10", PaletteKind::Qualitative, &CATEGORY10)
    }

    /// Whether this palette can form a ramp (every kind except qualitative).
    pub fn is_ramp_capable(&self) -> bool {
        self.kind != PaletteKind::Qualitative
    }

    /// The first `count` colors of this palette as `#rrggbb` strings.
    ///
    /// Qualitative and custom palettes cycle. Sequential and diverging palettes sample `count`
    /// colors evenly from low to high; a single color is taken from the midpoint.
    pub fn colors(&self, count: usize) -> Vec<String> {
        if let Some(index) = self.r_palette {
            return (R_PALETTES[index].generate)(count)
                .into_iter()
                .map(hex_from_rgb)
                .collect();
        }
        match self.kind {
            PaletteKind::Qualitative | PaletteKind::Custom => (0..count)
                .map(|index| hex_from_rgb(self.stops[index % self.stops.len()]))
                .collect(),
            PaletteKind::Sequential | PaletteKind::Diverging => sample_evenly(&self.stops, count)
                .into_iter()
                .map(hex_from_rgb)
                .collect(),
        }
    }

    /// The ordered ramp stops from low to high, or an error for a qualitative palette.
    pub fn ramp_stops(&self) -> Result<Vec<Rgb>, String> {
        if !self.is_ramp_capable() {
            return Err(format!(
                "palette \"{}\" is qualitative and cannot be used as a ramp",
                self.name
            ));
        }
        Ok(self.stops.clone())
    }

    fn from_hexes(name: &str, kind: PaletteKind, hexes: &[&str]) -> Self {
        let stops = hexes.iter().filter_map(|hex| rgb_from_hex(hex)).collect();
        Self {
            name: name.to_string(),
            kind,
            stops,
            r_palette: None,
        }
    }

    fn generated(index: usize, entry: &RPalette) -> Self {
        Self {
            name: entry.name.to_string(),
            kind: entry.kind,
            stops: (entry.generate)(RAMP_STOP_COUNT),
            r_palette: Some(index),
        }
    }
}

/// The built-in palette called `name`, matched case-insensitively.
fn named_palette(name: &str) -> Option<Palette> {
    if name.eq_ignore_ascii_case("category10") {
        return Some(Palette::category10());
    }
    if let Some(scheme) = COLORBREWER
        .iter()
        .find(|scheme| scheme.name.eq_ignore_ascii_case(name))
    {
        return Some(Palette::from_hexes(scheme.name, scheme.kind, scheme.colors));
    }
    if let Some(ramp) = RAMPS
        .iter()
        .find(|ramp| ramp.name.eq_ignore_ascii_case(name))
    {
        return Some(Palette::from_hexes(
            ramp.name,
            PaletteKind::Sequential,
            ramp.stops,
        ));
    }
    if let Some(hcl_name) = strip_hcl_prefix(name) {
        return hcl_palette(hcl_name);
    }
    R_PALETTES
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.name.eq_ignore_ascii_case(name))
        .map(|(index, entry)| Palette::generated(index, entry))
}

/// The name after an `hcl.` prefix, matched case-insensitively, or `None` if absent.
fn strip_hcl_prefix(name: &str) -> Option<&str> {
    let prefix = "hcl.";
    let head = name.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&name[prefix.len()..])
    } else {
        None
    }
}

/// The R `hcl.colors` palette called `name`, matched case-insensitively.
fn hcl_palette(name: &str) -> Option<Palette> {
    HCL_SCHEMES
        .iter()
        .find(|scheme| scheme.name.eq_ignore_ascii_case(name))
        .map(|scheme| Palette::from_hexes(scheme.name, scheme.kind, scheme.colors))
}

/// A custom palette from a JSON array, each element of which must be a `#rrggbb` string.
fn custom_palette(values: &[Value]) -> Result<Palette, String> {
    if values.is_empty() {
        return Err("palette array must not be empty".to_string());
    }
    let stops = values
        .iter()
        .map(|value| {
            value
                .as_str()
                .and_then(rgb_from_hex)
                .ok_or_else(|| format!("invalid color in palette: {value}"))
        })
        .collect::<Result<Vec<Rgb>, String>>()?;
    Ok(Palette {
        name: "custom".to_string(),
        kind: PaletteKind::Custom,
        stops,
        r_palette: None,
    })
}

/// `count` colors sampled evenly across `stops`, from the first stop to the last.
fn sample_evenly(stops: &[Rgb], count: usize) -> Vec<Rgb> {
    (0..count)
        .map(|index| {
            let fraction = if count == 1 {
                0.5
            } else {
                index as f64 / (count - 1) as f64
            };
            interpolate(stops, fraction)
        })
        .collect()
}

/// The color at `fraction` (0 to 1) along `stops`, blending linearly between neighbouring stops.
///
/// `stops` must not be empty.
pub(super) fn interpolate(stops: &[Rgb], fraction: f64) -> Rgb {
    let last = stops.len() - 1;
    if last == 0 {
        return stops[0];
    }
    let position = fraction.clamp(0.0, 1.0) * last as f64;
    let lower = (position.floor() as usize).min(last - 1);
    let weight = position - lower as f64;
    let (start, end) = (stops[lower], stops[lower + 1]);
    std::array::from_fn(|channel| {
        let (from, to) = (f64::from(start[channel]), f64::from(end[channel]));
        (from + (to - from) * weight).round() as u8
    })
}

/// Parse a `#rrggbb` color into channel values.
pub(super) fn rgb_from_hex(text: &str) -> Option<Rgb> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |range: std::ops::Range<usize>| u8::from_str_radix(&digits[range], 16).ok();
    Some([channel(0..2)?, channel(2..4)?, channel(4..6)?])
}

/// Format channel values as a lowercase `#rrggbb` color.
pub(super) fn hex_from_rgb(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// Whether `text` is a `#` followed by six (`#rrggbb`) or eight (`#rrggbbaa`) hexadecimal digits.
pub(super) fn is_hex_color(text: &str) -> bool {
    matches!(text.len(), 7 | 9)
        && text.starts_with('#')
        && text[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn missing_or_null_palette_gives_category10_and_cycles() {
        let palette = Palette::parse(None).unwrap();
        assert_eq!(palette, Palette::parse(Some(&Value::Null)).unwrap());
        let colors = palette.colors(11);
        assert_eq!(colors[0], "#1f77b4");
        assert_eq!(colors[9], "#17becf");
        assert_eq!(colors[10], "#1f77b4");
    }

    #[test]
    fn names_match_case_insensitively() {
        let set1 = Palette::parse(Some(&json!("SET1"))).unwrap();
        assert_eq!(set1.kind, PaletteKind::Qualitative);
        assert_eq!(set1.colors(1), vec!["#e41a1c".to_string()]);
        let viridis = Palette::parse(Some(&json!("Viridis"))).unwrap();
        assert_eq!(viridis.kind, PaletteKind::Sequential);
    }

    #[test]
    fn unknown_name_is_an_error() {
        let error = Palette::parse(Some(&json!("tableau10"))).unwrap_err();
        assert!(error.contains("unknown palette \"tableau10\""), "{error}");
    }

    #[test]
    fn qualitative_palette_cannot_be_a_ramp() {
        let palette = Palette::parse(Some(&json!("Set2"))).unwrap();
        assert!(!palette.is_ramp_capable());
        let error = palette.ramp_stops().unwrap_err();
        assert!(error.contains("qualitative"), "{error}");
    }

    #[test]
    fn sequential_palette_samples_its_ends_and_midpoint() {
        let palette = Palette::parse(Some(&json!("viridis"))).unwrap();
        let stops = RAMPS
            .iter()
            .find(|ramp| ramp.name == "viridis")
            .unwrap()
            .stops;
        let ends = palette.colors(2);
        assert_eq!(ends, vec![stops[0].to_string(), stops[8].to_string()]);
        assert_eq!(palette.colors(1), vec![stops[4].to_string()]);
    }

    #[test]
    fn custom_list_keeps_order_and_cycles_for_categories() {
        let palette = Palette::parse(Some(&json!(["#ABCDEF", "#000000"]))).unwrap();
        assert_eq!(palette.colors(3), vec!["#abcdef", "#000000", "#abcdef"]);
        assert_eq!(
            palette.ramp_stops().unwrap(),
            vec![[0xab, 0xcd, 0xef], [0, 0, 0]]
        );
    }

    #[test]
    fn empty_array_is_an_error() {
        let error = Palette::parse(Some(&json!([]))).unwrap_err();
        assert!(error.contains("must not be empty"), "{error}");
    }

    #[test]
    fn invalid_color_in_array_is_an_error() {
        for bad in [
            json!(["red"]),
            json!(["#12345"]),
            json!(["#12345g"]),
            json!([5]),
            json!(["#aabbccdd"]),
        ] {
            let error = Palette::parse(Some(&bad)).unwrap_err();
            assert!(error.contains("invalid color"), "{bad}: {error}");
        }
    }

    #[test]
    fn non_string_non_array_palette_is_an_error() {
        let error = Palette::parse(Some(&json!(42))).unwrap_err();
        assert!(error.contains("must be a palette name"), "{error}");
    }

    #[test]
    fn every_built_in_color_is_valid_hex() {
        let brewer_valid = COLORBREWER
            .iter()
            .all(|scheme| scheme.colors.iter().all(|hex| rgb_from_hex(hex).is_some()));
        let ramps_valid = RAMPS
            .iter()
            .all(|ramp| ramp.stops.iter().all(|hex| rgb_from_hex(hex).is_some()));
        assert!(brewer_valid && ramps_valid);
    }

    #[test]
    fn r_palette_names_give_the_colors_r_gives_for_each_count() {
        let heat = Palette::parse(Some(&json!("Heat.Colors"))).unwrap();
        assert_eq!(heat.kind, PaletteKind::Sequential);
        assert_eq!(heat.colors(3), vec!["#ff0000", "#ff8000", "#ffff00"]);
        let rainbow = Palette::parse(Some(&json!("rainbow"))).unwrap();
        assert_eq!(rainbow.colors(2), vec!["#ff0000", "#00ffff"]);
    }

    #[test]
    fn hcl_names_need_the_prefix_so_shared_names_keep_their_meaning() {
        let hcl_viridis = Palette::parse(Some(&json!("hcl.Viridis"))).unwrap();
        assert_eq!(hcl_viridis.kind, PaletteKind::Sequential);
        assert_eq!(hcl_viridis.colors(2), vec!["#4b0055", "#fde333"]);
        let ramp_viridis = Palette::parse(Some(&json!("viridis"))).unwrap();
        assert_ne!(ramp_viridis.colors(2), hcl_viridis.colors(2));
    }

    #[test]
    fn hcl_palette_kinds_follow_their_hcl_type() {
        let qualitative = Palette::parse(Some(&json!("HCL.Pastel 1"))).unwrap();
        assert_eq!(qualitative.kind, PaletteKind::Qualitative);
        let diverging = Palette::parse(Some(&json!("hcl.Blue-Red 2"))).unwrap();
        assert_eq!(diverging.kind, PaletteKind::Diverging);
        assert!(Palette::parse(Some(&json!("hcl.No Such Palette"))).is_err());
    }

    #[test]
    fn r_qualitative_palette_cannot_be_a_ramp_but_sequential_can() {
        let rainbow = Palette::parse(Some(&json!("rainbow"))).unwrap();
        assert!(rainbow.ramp_stops().is_err());
        let terrain = Palette::parse(Some(&json!("terrain.colors"))).unwrap();
        assert_eq!(terrain.ramp_stops().unwrap().len(), RAMP_STOP_COUNT);
    }

    #[test]
    fn interpolate_blends_between_neighbouring_stops() {
        let stops = [[0, 0, 0], [255, 255, 255]];
        assert_eq!(interpolate(&stops, 0.5), [128, 128, 128]);
        assert_eq!(interpolate(&stops, 2.0), [255, 255, 255]);
    }
}
