//! Dots and pie wedges for tree tracks, sized on one shared radial scale.
//!
//! A radius is `max_radius * sqrt(fraction)`, so the area of a dot or wedge is proportional to
//! its fraction of the reference. Value dots, binary dots, and stacked pies, donuts, and dots all
//! use this scale, so a dot and a pie with the same fraction have the same size.

use std::f64::consts::{FRAC_PI_2, TAU};

use serde_json::{json, Value};

use super::tree_bars::{polar_point, ValueBand};

/// Share of the outer radius that a donut's hole takes; the ring is half its outer radius thick.
pub(super) const DONUT_HOLE_SHARE: f64 = 0.5;

/// Smallest radius in pixels of a dot or wedge that has any value, so small values stay visible.
pub(super) const MIN_VISIBLE_RADIUS_PX: f64 = 2.0;

/// Radius in pixels for `fraction` of the reference, with area proportional to the fraction.
///
/// Fractions outside 0 to 1 are clamped to that range. A non-finite fraction or a zero fraction
/// gives no radius. A positive fraction gets at least [`MIN_VISIBLE_RADIUS_PX`], capped at `max_radius_px`.
pub(super) fn radius_px(fraction: f64, max_radius_px: f64) -> f64 {
    if !fraction.is_finite() || fraction <= 0.0 {
        return 0.0;
    }
    let radius = max_radius_px * fraction.clamp(0.0, 1.0).sqrt();
    radius.max(MIN_VISIBLE_RADIUS_PX.min(max_radius_px))
}

/// Largest radius in pixels that a dot or wedge takes in `band`.
///
/// A band no wider than it is thick caps the radius at half its thickness. A wider band lets the
/// dot reach `overlap` of a band into each neighbouring bin, so the diameter grows to the
/// thickness plus `2 * overlap` thicknesses, and never beyond the band width.
pub(super) fn max_radius_px(band: ValueBand, overlap: f64) -> f64 {
    let thickness = band.thickness_px.max(0.0);
    let reach = if band.band_px > thickness {
        thickness * (1.0 + 2.0 * overlap)
    } else {
        thickness
    };
    band.band_px.min(reach).max(0.0) / 2.0
}

/// Centre of a dot or wedge at `tip`: the middle of the band's width.
pub(super) fn band_centre(band: ValueBand, tip: (f64, f64)) -> (f64, f64) {
    band.point_at(tip, band.band_px / 2.0)
}

/// Angle in radians of `share` of a full turn, measured clockwise from twelve o'clock.
pub(super) fn share_angle(share: f64) -> f64 {
    -FRAC_PI_2 + TAU * share
}

/// Data row for a filled dot of `radius_px` at `centre`, sized for `dot_mark`.
pub(super) fn dot_row(centre: (f64, f64), radius_px: f64, colour: &str) -> Value {
    json!({
        "x": centre.0,
        "y": centre.1,
        "size": (2.0 * radius_px).powi(2),
        "colour": colour,
    })
}

/// Vega circle symbol mark for the rows of `data_name`, each sized by its `size` field.
pub(super) fn dot_mark(data_name: &str) -> Value {
    json!({
        "type": "symbol",
        "from": {"data": data_name},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "shape": {"value": "circle"},
            "size": {"field": "size"},
            "fill": {"field": "colour"},
        }},
    })
}

/// Open ring mark for the rows of `data_name`: the dot outline, used where a collapsed value is ambiguous.
pub(super) fn ring_mark(data_name: &str) -> Value {
    json!({
        "type": "symbol",
        "from": {"data": data_name},
        "encode": {"enter": {
            "x": {"field": "x"},
            "y": {"field": "y"},
            "shape": {"value": "circle"},
            "size": {"field": "size"},
            "fill": {"value": null},
            "stroke": {"field": "colour"},
            "strokeWidth": {"value": 1},
        }},
    })
}

/// SVG path of a wedge around `centre`, from `start` to `end` radians, between `inner` and `outer` radius.
///
/// Each arc is split at its midpoint so that every arc spans at most a half turn; the SVG
/// large-arc flag is therefore always zero. An `inner` of zero gives a pie slice.
pub(super) fn wedge_path(
    centre: (f64, f64),
    inner: f64,
    outer: f64,
    start: f64,
    end: f64,
) -> String {
    let mid = (start + end) / 2.0;
    let on = |radius: f64, angle: f64| point_text(polar_point(centre, radius, angle));
    let mut path = format!("M{}", on(outer, start));
    path += &format!("A{outer:.2},{outer:.2} 0 0 1 {}", on(outer, mid));
    path += &format!("A{outer:.2},{outer:.2} 0 0 1 {}", on(outer, end));
    if inner > 0.0 {
        path += &format!("L{}", on(inner, end));
        path += &format!("A{inner:.2},{inner:.2} 0 0 0 {}", on(inner, mid));
        path += &format!("A{inner:.2},{inner:.2} 0 0 0 {}", on(inner, start));
    } else {
        path += &format!("L{}", point_text(centre));
    }
    path.push('Z');
    path
}

/// `point` as SVG coordinates with two decimals.
fn point_text(point: (f64, f64)) -> String {
    format!("{:.2},{:.2}", point.0, point.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::tree_bars::BandShape;

    fn band() -> ValueBand {
        ValueBand {
            shape: BandShape::Linear {
                start_x: 100.0,
                top: 0.0,
                bottom: 50.0,
            },
            band_px: 12.0,
            thickness_px: 6.0,
        }
    }

    #[test]
    fn radius_is_proportional_to_the_square_root_of_the_fraction() {
        assert_eq!(radius_px(0.25, 4.0), 2.0);
        assert!((radius_px(0.5, 4.0) - 4.0 * 0.5_f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn radius_clamps_fractions_and_ignores_non_finite_ones() {
        assert_eq!(radius_px(0.0, 4.0), 0.0);
        assert_eq!(radius_px(-1.0, 4.0), 0.0);
        assert_eq!(radius_px(7.0, 4.0), 4.0);
        assert_eq!(radius_px(f64::NAN, 4.0), 0.0);
    }

    #[test]
    fn max_radius_is_half_the_smaller_of_band_width_and_thickness_without_overlap() {
        assert_eq!(max_radius_px(band(), 0.0), 3.0);
    }

    #[test]
    fn overlap_doubles_the_max_radius_of_a_band_wider_than_it_is_thick() {
        assert_eq!(max_radius_px(band(), 0.5), 6.0);
    }

    #[test]
    fn overlap_does_not_grow_a_band_narrower_than_it_is_thick() {
        let narrow = ValueBand {
            band_px: 4.0,
            ..band()
        };
        assert_eq!(max_radius_px(narrow, 0.5), 2.0);
    }

    #[test]
    fn band_centre_sits_in_the_middle_of_the_band_width() {
        assert_eq!(band_centre(band(), (100.0, 10.0)), (106.0, 10.0));
    }

    #[test]
    fn share_angle_starts_at_twelve_o_clock() {
        assert_eq!(share_angle(0.0), -FRAC_PI_2);
        assert!((share_angle(0.25)).abs() < 1e-12);
    }

    #[test]
    fn dot_row_sizes_the_symbol_by_its_diameter_squared() {
        let row = dot_row((1.0, 2.0), 3.0, "#123456");

        assert_eq!(row["x"], 1.0);
        assert_eq!(row["y"], 2.0);
        assert_eq!(row["size"], 36.0);
        assert_eq!(row["colour"], "#123456");
    }

    #[test]
    fn dot_mark_is_a_filled_circle_per_row() {
        let mark = dot_mark("dots");

        assert_eq!(mark["type"], "symbol");
        assert_eq!(mark["from"]["data"], "dots");
        assert_eq!(mark["encode"]["enter"]["shape"]["value"], "circle");
        assert_eq!(mark["encode"]["enter"]["size"]["field"], "size");
    }

    #[test]
    fn pie_slice_runs_from_the_centre_to_the_outer_arc() {
        let path = wedge_path((0.0, 0.0), 0.0, 10.0, 0.0, std::f64::consts::FRAC_PI_2);

        assert!(path.starts_with("M10.00,0.00A10.00,10.00 0 0 1 "));
        assert!(path.ends_with("L0.00,0.00Z"));
    }

    #[test]
    fn donut_wedge_has_an_inner_arc_drawn_back_the_other_way() {
        let path = wedge_path((0.0, 0.0), 5.0, 10.0, 0.0, std::f64::consts::FRAC_PI_2);

        assert!(path.contains("A5.00,5.00 0 0 0 "));
        assert!(!path.contains("L0.00,0.00"));
    }

    #[test]
    fn full_turn_wedge_splits_into_two_outer_arcs() {
        let path = wedge_path((0.0, 0.0), 0.0, 10.0, 0.0, TAU);

        assert_eq!(path.matches('A').count(), 2);
    }
}
