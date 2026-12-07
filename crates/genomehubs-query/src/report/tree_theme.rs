//! Color theme for tree reports.
//!
//! Every tree color that a track does not set comes from one [`TreeTheme`]. A theme starts from a
//! preset (`"light"` or `"dark"`), and any role can be overridden. The `display.tree.theme` config
//! sets the base, and a top-level `style` on the input overrides it. Explicit per-track colors
//! still win over the theme.

use serde_json::Value;

use super::palette::is_hex_color;

/// Key that names the preset inside a theme object.
const PRESET_KEY: &str = "preset";
/// Preset used when no theme is given.
const DEFAULT_PRESET: &str = "light";

/// Color of each role that a tree report draws.
#[derive(Debug, Clone, PartialEq)]
pub struct TreeTheme {
    /// Canvas background, written to the spec's top-level `background`.
    pub background: String,
    /// Tip labels and legend text.
    pub text: String,
    /// Tick labels on the value axis.
    pub tick: String,
    /// Gridlines on the value axis.
    pub grid: String,
    /// Gridlines drawn over the shaded band of an inverted axis.
    pub invert_grid: String,
    /// Shaded band behind an inverted axis.
    pub invert_shade: String,
    /// Whisker lines of error bars.
    pub whisker: String,
    /// Bars drawn without a color of their own.
    pub default_bar: String,
    /// Binary track cells where the value is present.
    pub present: String,
    /// Binary track cells where the value is absent.
    pub absent: String,
    /// Credit text for image attributions.
    pub credit: String,
    /// Fill of ring sectors that have no category color.
    pub ring_fill: String,
    /// Sector borders and labels on the ring.
    pub ring_light: String,
    /// Branches and links of categories that are not colored.
    pub tree_lines: String,
    /// Leader lines from the tips to the value axis.
    pub leader: String,
    /// Fill of rotated PhyloPic silhouettes.
    pub silhouette: String,
    /// Fill of wedges that stand for collapsed clades.
    pub wedge: String,
    /// Whether rotated PhyloPic markup has its greyscale paints inverted, leaving other colors alone.
    pub invert_greyscale_paint: bool,
}

impl Default for TreeTheme {
    /// The `light` preset.
    fn default() -> Self {
        Self::light()
    }
}

impl TreeTheme {
    /// The `light` preset: the colors that tree reports have always used.
    pub fn light() -> Self {
        Self {
            background: "#ffffff".into(),
            text: "#000000".into(),
            tick: "#666666".into(),
            grid: "#d0d0d0".into(),
            invert_grid: "#ffffff".into(),
            invert_shade: "#eeeeee".into(),
            whisker: "#333333".into(),
            default_bar: "#4e79a7".into(),
            present: "#4e79a7".into(),
            absent: "#e0e0e0".into(),
            credit: "#666666".into(),
            ring_fill: "#9b9ca1".into(),
            ring_light: "#ffffff".into(),
            tree_lines: "#555555".into(),
            leader: "#999999".into(),
            silhouette: "#000000".into(),
            wedge: "#9b9ca1".into(),
            invert_greyscale_paint: false,
        }
    }

    /// The `dark` preset: light text and muted fills on a near-black background.
    pub fn dark() -> Self {
        Self {
            background: "#121212".into(),
            text: "#e6e6e6".into(),
            tick: "#9e9e9e".into(),
            grid: "#3a3a3a".into(),
            invert_grid: "#121212".into(),
            invert_shade: "#2a2a2a".into(),
            whisker: "#d0d0d0".into(),
            default_bar: "#6c9bd2".into(),
            present: "#6c9bd2".into(),
            absent: "#3a3a3a".into(),
            credit: "#9e9e9e".into(),
            ring_fill: "#4a4d54".into(),
            ring_light: "#e6e6e6".into(),
            tree_lines: "#bbbbbb".into(),
            leader: "#888888".into(),
            silhouette: "#ffffff".into(),
            wedge: "#6b6d72".into(),
            invert_greyscale_paint: true,
        }
    }

    /// Look up a preset by name. Errors for any name other than `light` or `dark`.
    pub fn preset(name: &str) -> Result<Self, String> {
        match name {
            "light" => Ok(Self::light()),
            "dark" => Ok(Self::dark()),
            other => Err(format!(
                "unknown theme preset \"{other}\"; expected \"light\" or \"dark\""
            )),
        }
    }

    /// Mutable access to the color of `role`, or `None` when the role name is unknown.
    fn role_mut(&mut self, role: &str) -> Option<&mut String> {
        let color = match role {
            "background" => &mut self.background,
            "text" => &mut self.text,
            "tick" => &mut self.tick,
            "grid" => &mut self.grid,
            "invert_grid" => &mut self.invert_grid,
            "invert_shade" => &mut self.invert_shade,
            "whisker" => &mut self.whisker,
            "default_bar" => &mut self.default_bar,
            "present" => &mut self.present,
            "absent" => &mut self.absent,
            "credit" => &mut self.credit,
            "ring_fill" => &mut self.ring_fill,
            "ring_light" => &mut self.ring_light,
            "tree_lines" => &mut self.tree_lines,
            "leader" => &mut self.leader,
            "silhouette" => &mut self.silhouette,
            "wedge" => &mut self.wedge,
            _ => return None,
        };
        Some(color)
    }
}

/// Read the theme from `config` (`display.tree.theme`) and `style` (top-level `style`).
///
/// Each value is a preset name, or an object with an optional `preset` and color overrides keyed
/// by role. The preset comes from `style` first, then `config`, and otherwise `light`. Overrides
/// apply in order, so `style` wins over `config`. Unknown presets, unknown roles, and values that
/// are not hex colors are errors.
pub fn resolve(config: Option<&Value>, style: Option<&Value>) -> Result<TreeTheme, String> {
    let layers: Vec<&Value> = [config, style]
        .into_iter()
        .flatten()
        .filter(|layer| !layer.is_null())
        .collect();
    let mut preset = DEFAULT_PRESET.to_string();
    for layer in &layers {
        if let Some(name) = layer_preset(layer)? {
            preset = name;
        }
    }
    let mut theme = TreeTheme::preset(&preset)?;
    for layer in &layers {
        apply_overrides(&mut theme, layer)?;
    }
    Ok(theme)
}

/// The preset that `layer` names, or `None` when it names none.
///
/// Errors when the layer is neither a string nor an object, or when `preset` is not a string.
fn layer_preset(layer: &Value) -> Result<Option<String>, String> {
    match layer {
        Value::String(name) => Ok(Some(name.clone())),
        Value::Object(fields) => match fields.get(PRESET_KEY) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(name)) => Ok(Some(name.clone())),
            Some(_) => Err(format!("theme \"{PRESET_KEY}\" must be a string")),
        },
        _ => Err("theme must be a preset name or an object".to_string()),
    }
}

/// Apply the color overrides in `layer` to `theme`. String layers carry no overrides.
fn apply_overrides(theme: &mut TreeTheme, layer: &Value) -> Result<(), String> {
    let Value::Object(fields) = layer else {
        return Ok(());
    };
    for (role, value) in fields
        .iter()
        .filter(|(role, _)| role.as_str() != PRESET_KEY)
    {
        let color = value
            .as_str()
            .filter(|text| is_hex_color(text))
            .ok_or_else(|| {
                format!("theme role \"{role}\" must be a hex color such as \"#1e1e1e\"")
            })?;
        let slot = theme
            .role_mut(role)
            .ok_or_else(|| format!("unknown theme role \"{role}\""))?;
        *slot = color.to_string();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Every color in the theme, in field order.
    fn all_colors(theme: &TreeTheme) -> Vec<&str> {
        vec![
            &theme.background,
            &theme.text,
            &theme.tick,
            &theme.grid,
            &theme.invert_grid,
            &theme.invert_shade,
            &theme.whisker,
            &theme.default_bar,
            &theme.present,
            &theme.absent,
            &theme.credit,
            &theme.ring_fill,
            &theme.ring_light,
            &theme.tree_lines,
            &theme.leader,
            &theme.silhouette,
            &theme.wedge,
        ]
        .into_iter()
        .map(String::as_str)
        .collect()
    }

    #[test]
    fn default_theme_is_light() {
        assert_eq!(TreeTheme::default(), TreeTheme::light());
    }

    #[test]
    fn light_preset_keeps_the_colors_tree_reports_used() {
        let theme = TreeTheme::light();
        assert_eq!(theme.default_bar, "#4e79a7");
        assert_eq!(theme.grid, "#d0d0d0");
        assert_eq!(theme.ring_fill, "#9b9ca1");
        assert_eq!(theme.tree_lines, "#555555");
        assert_eq!(theme.leader, "#999999");
    }

    #[test]
    fn dark_preset_has_a_dark_background_and_light_text() {
        let theme = TreeTheme::dark();
        assert_eq!(theme.background, "#121212");
        assert_eq!(theme.text, "#e6e6e6");
    }

    #[test]
    fn presets_use_hex_colors_for_every_role() {
        for theme in [TreeTheme::light(), TreeTheme::dark()] {
            for color in all_colors(&theme) {
                assert!(is_hex_color(color), "not a hex color: {color}");
            }
        }
    }

    #[test]
    fn preset_lookup_rejects_unknown_names() {
        assert_eq!(TreeTheme::preset("dark").unwrap(), TreeTheme::dark());
        assert!(TreeTheme::preset("neon").unwrap_err().contains("neon"));
    }

    #[test]
    fn resolve_without_input_is_light() {
        assert_eq!(resolve(None, None).unwrap(), TreeTheme::light());
        assert_eq!(
            resolve(Some(&Value::Null), None).unwrap(),
            TreeTheme::light()
        );
    }

    #[test]
    fn resolve_accepts_a_preset_name_as_a_string() {
        let config = json!("dark");
        assert_eq!(resolve(Some(&config), None).unwrap(), TreeTheme::dark());
    }

    #[test]
    fn resolve_applies_role_overrides_to_the_preset() {
        let config = json!({"preset": "dark", "grid": "#ff0000"});
        let theme = resolve(Some(&config), None).unwrap();
        assert_eq!(theme.grid, "#ff0000");
        assert_eq!(theme.background, TreeTheme::dark().background);
    }

    #[test]
    fn style_preset_overrides_config_preset() {
        let config = json!({"preset": "light"});
        let style = json!("dark");
        assert_eq!(
            resolve(Some(&config), Some(&style)).unwrap(),
            TreeTheme::dark()
        );
    }

    #[test]
    fn style_override_wins_over_config_override() {
        let config = json!({"grid": "#111111"});
        let style = json!({"grid": "#222222"});
        let theme = resolve(Some(&config), Some(&style)).unwrap();
        assert_eq!(theme.grid, "#222222");
    }

    #[test]
    fn unknown_role_is_an_error() {
        let config = json!({"gird": "#ffffff"});
        assert!(resolve(Some(&config), None).unwrap_err().contains("gird"));
    }

    #[test]
    fn non_hex_color_is_an_error() {
        let config = json!({"grid": "grey"});
        assert!(resolve(Some(&config), None).unwrap_err().contains("grid"));
    }

    #[test]
    fn non_string_preset_is_an_error() {
        let config = json!({"preset": 3});
        assert!(resolve(Some(&config), None).is_err());
    }

    #[test]
    fn theme_that_is_neither_string_nor_object_is_an_error() {
        let config = json!(42);
        assert!(resolve(Some(&config), None).is_err());
    }

    #[test]
    fn unknown_preset_in_config_is_an_error() {
        let config = json!({"preset": "neon"});
        assert!(resolve(Some(&config), None).unwrap_err().contains("neon"));
    }
}
