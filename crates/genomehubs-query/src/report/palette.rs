//! Categorical color palettes for report categories.
//!
//! `display.color_scheme` names or lists the colors used for categories. The default
//! is Vega's `category10` scheme, so reports without a scheme are unchanged.

use serde_json::Value;

/// Colors of Vega's `category10` scheme, in order.
const CATEGORY10: [&str; 10] = [
    "#1f77b4", "#ff7f0e", "#2ca02c", "#d62728", "#9467bd", "#8c564b", "#e377c2", "#7f7f7f",
    "#bcbd22", "#17becf",
];

/// Resolve the categorical palette named by `display.color_scheme`.
///
/// A missing or null value and `"category10"` give the `category10` colors. An array of
/// `#rrggbb` strings gives those colors in order. Any other name, an empty array, or an
/// invalid color is an error. The returned palette is never empty.
pub fn categorical_palette(scheme: Option<&Value>) -> Result<Vec<String>, String> {
    match scheme {
        None | Some(Value::Null) => Ok(category10()),
        Some(Value::String(name)) if name == "category10" => Ok(category10()),
        Some(Value::String(name)) => Err(format!("unknown color_scheme \"{name}\"")),
        Some(Value::Array(colors)) => hex_palette(colors),
        Some(_) => Err("color_scheme must be a scheme name or an array of hex colors".to_string()),
    }
}

/// The `category10` colors as owned strings.
fn category10() -> Vec<String> {
    CATEGORY10.iter().map(|color| color.to_string()).collect()
}

/// Colors from a JSON array, each of which must be a `#rrggbb` string.
fn hex_palette(colors: &[Value]) -> Result<Vec<String>, String> {
    if colors.is_empty() {
        return Err("color_scheme array must not be empty".to_string());
    }
    colors
        .iter()
        .map(|color| match color.as_str() {
            Some(text) if is_hex_color(text) => Ok(text.to_string()),
            _ => Err(format!("invalid color in color_scheme: {color}")),
        })
        .collect()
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
    fn missing_scheme_gives_category10() {
        let palette = categorical_palette(None).unwrap();
        assert_eq!(palette.len(), 10);
        assert_eq!(palette[0], "#1f77b4");
        assert_eq!(palette[9], "#17becf");
    }

    #[test]
    fn null_scheme_gives_category10() {
        assert_eq!(
            categorical_palette(Some(&Value::Null)).unwrap(),
            categorical_palette(None).unwrap()
        );
    }

    #[test]
    fn named_category10_gives_category10() {
        let scheme = json!("category10");
        assert_eq!(
            categorical_palette(Some(&scheme)).unwrap(),
            categorical_palette(None).unwrap()
        );
    }

    #[test]
    fn unknown_scheme_name_is_an_error() {
        let scheme = json!("tableau10");
        let error = categorical_palette(Some(&scheme)).unwrap_err();
        assert!(
            error.contains("unknown color_scheme \"tableau10\""),
            "{error}"
        );
    }

    #[test]
    fn hex_array_gives_those_colors_in_order() {
        let scheme = json!(["#ABCDEF", "#000000"]);
        assert_eq!(
            categorical_palette(Some(&scheme)).unwrap(),
            vec!["#ABCDEF".to_string(), "#000000".to_string()]
        );
    }

    #[test]
    fn empty_array_is_an_error() {
        let scheme = json!([]);
        let error = categorical_palette(Some(&scheme)).unwrap_err();
        assert!(error.contains("must not be empty"), "{error}");
    }

    #[test]
    fn invalid_color_in_array_is_an_error() {
        for bad in [
            json!(["red"]),
            json!(["#12345"]),
            json!(["#12345g"]),
            json!([5]),
        ] {
            let error = categorical_palette(Some(&bad)).unwrap_err();
            assert!(error.contains("invalid color"), "{bad}: {error}");
        }
    }

    #[test]
    fn non_string_non_array_scheme_is_an_error() {
        let scheme = json!(42);
        let error = categorical_palette(Some(&scheme)).unwrap_err();
        assert!(error.contains("must be a scheme name"), "{error}");
    }
}
