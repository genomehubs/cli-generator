//! Rasterise PhyloPic SVG silhouettes to PNG at a fixed set of sizes.
//!
//! Requested sizes are rounded up to a bucket so the raster cache holds a bounded number of
//! variants per taxon.

use genomehubs_query::report::tree_phylopic;

/// Sizes (longest side, px) that rasters are rendered at.
pub const SIZE_BUCKETS: [u32; 4] = [64, 128, 256, 512];

/// Round a requested longest-side size up to the nearest bucket, clamping to the largest.
pub fn size_bucket(requested_px: u32) -> u32 {
    SIZE_BUCKETS
        .into_iter()
        .find(|&bucket| requested_px <= bucket)
        .unwrap_or(SIZE_BUCKETS[SIZE_BUCKETS.len() - 1])
}

/// Render `svg` to PNG bytes, scaling so its longest side is `max_side_px`.
pub fn rasterise_svg(svg: &str, max_side_px: u32) -> Result<Vec<u8>, String> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default())
        .map_err(|error| format!("SVG parse failed: {error}"))?;
    let natural = tree.size();
    let scale = max_side_px as f32 / natural.width().max(natural.height());
    let width = (natural.width() * scale).ceil() as u32;
    let height = (natural.height() * scale).ceil() as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| format!("invalid raster size {width}x{height}"))?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| format!("PNG encode failed: {error}"))
}

/// Colour treatment for a rasterised silhouette.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Treatment {
    /// Silhouette colour as lowercase `#rrggbb`.
    pub color: String,
    /// Whether the greys ramp to black rather than paper, for dark backgrounds.
    pub invert: bool,
}

impl Treatment {
    /// Build a treatment from an optional `#rgb` or `#rrggbb` colour.
    ///
    /// Defaults to black, or white when `invert` is set so the silhouette stays visible on a dark background.
    pub fn new(color: Option<&str>, invert: bool) -> Result<Self, String> {
        let default = if invert {
            DEFAULT_INVERTED_COLOR
        } else {
            DEFAULT_COLOR
        };
        let requested = color.unwrap_or(default);
        let color = tree_phylopic::normalise_hex_color(requested)
            .ok_or_else(|| format!("color must be #rgb or #rrggbb, got {requested}"))?;
        Ok(Self { color, invert })
    }

    /// Cache key that is unique per normalised colour and invert flag.
    pub fn cache_key(&self) -> String {
        if self.invert {
            format!("{}-inverted", self.color)
        } else {
            self.color.clone()
        }
    }
}

/// Colour used when the request gives no `color`.
const DEFAULT_COLOR: &str = "#000000";

/// Colour used when the request gives no `color` but sets `invert`.
const DEFAULT_INVERTED_COLOR: &str = "#ffffff";

/// Render `svg` as a silhouette with `treatment` to PNG bytes, scaling so its longest side is `max_side_px`.
pub fn rasterise_silhouette(
    svg: &str,
    treatment: &Treatment,
    max_side_px: u32,
) -> Result<Vec<u8>, String> {
    let markup = recolour_silhouette(svg, treatment)
        .ok_or_else(|| "SVG has no drawable root element".to_string())?;
    rasterise_svg(&markup, max_side_px)
}

/// The SVG `svg` recoloured as a silhouette for `treatment`, or `None` when it has no drawable root.
pub fn recolour_silhouette(svg: &str, treatment: &Treatment) -> Option<String> {
    tree_phylopic::silhouette_svg(svg, &treatment.color, treatment.invert)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="20" viewBox="0 0 10 20"><rect width="10" height="20" fill="black"/></svg>"#;

    #[test]
    fn size_bucket_rounds_up_and_clamps() {
        assert_eq!(size_bucket(1), 64);
        assert_eq!(size_bucket(65), 128);
        assert_eq!(size_bucket(512), 512);
        assert_eq!(size_bucket(4096), 512);
    }

    #[test]
    fn rasterise_svg_scales_longest_side_and_writes_png() {
        let png = rasterise_svg(SQUARE_SVG, 64).expect("rasterise");
        assert_eq!(&png[1..4], b"PNG");
        let decoded = resvg::tiny_skia::Pixmap::decode_png(&png).expect("decode");
        assert_eq!((decoded.width(), decoded.height()), (32, 64));
    }

    #[test]
    fn rasterise_svg_rejects_invalid_markup() {
        assert!(rasterise_svg("not svg", 64).is_err());
    }

    #[test]
    fn treatment_defaults_to_black_and_rejects_bad_colors() {
        let default = Treatment::new(None, false).expect("default");
        assert_eq!(default.color, "#000000");
        assert_eq!(default.cache_key(), "#000000");
        assert!(Treatment::new(Some("red"), false).is_err());
    }

    #[test]
    fn treatment_defaults_to_white_when_inverted_without_color() {
        let inverted = Treatment::new(None, true).expect("inverted default");
        assert_eq!(inverted.color, "#ffffff");
        let explicit = Treatment::new(Some("#ff7001"), true).expect("explicit");
        assert_eq!(explicit.color, "#ff7001");
    }

    #[test]
    fn treatment_cache_key_separates_invert_and_color() {
        let plain = Treatment::new(Some("#4E79A7"), false).expect("plain");
        let inverted = Treatment::new(Some("#4e79a7"), true).expect("inverted");
        assert_eq!(plain.cache_key(), "#4e79a7");
        assert_ne!(plain.cache_key(), inverted.cache_key());
    }

    #[test]
    fn rasterise_silhouette_keeps_solid_ink_colour_when_inverted() {
        let treatment = Treatment::new(Some("#4e79a7"), true).expect("treatment");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 10 10"><rect width="10" height="10" fill="#000000"/></svg>"##;
        let png = rasterise_silhouette(svg, &treatment, 64).expect("rasterise");
        let decoded = resvg::tiny_skia::Pixmap::decode_png(&png).expect("decode");
        let centre = decoded.pixel(32, 32).expect("pixel");
        assert_eq!(
            (centre.red(), centre.green(), centre.blue()),
            (0x4e, 0x79, 0xa7)
        );
    }
}
