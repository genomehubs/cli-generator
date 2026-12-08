//! R's built-in HSV palettes, generated with the same formulas as `grDevices`.
//!
//! Each palette depends on the number of colors requested, so each is a generator rather than a
//! fixed table. The output matches R's hex values for the same count, including R's rounding of
//! each channel to 8 bits.

use super::palette::{PaletteKind, Rgb};

/// Produces the `count` colors of one palette.
pub(super) type Generator = fn(usize) -> Vec<Rgb>;

/// How many stops a generated palette stores as its ramp, enough for a smooth ramp.
pub(super) const RAMP_STOP_COUNT: usize = 9;

/// An R palette: its name as R spells it, how it is used, and its generator.
pub(super) struct RPalette {
    pub name: &'static str,
    pub kind: PaletteKind,
    pub generate: Generator,
}

/// The R palettes that can be named in `display.palette`.
pub(super) const R_PALETTES: [RPalette; 5] = [
    RPalette {
        name: "rainbow",
        kind: PaletteKind::Qualitative,
        generate: rainbow,
    },
    RPalette {
        name: "heat.colors",
        kind: PaletteKind::Sequential,
        generate: heat_colors,
    },
    RPalette {
        name: "terrain.colors",
        kind: PaletteKind::Sequential,
        generate: terrain_colors,
    },
    RPalette {
        name: "topo.colors",
        kind: PaletteKind::Qualitative,
        generate: topo_colors,
    },
    RPalette {
        name: "cm.colors",
        kind: PaletteKind::Diverging,
        generate: cm_colors,
    },
];

/// `count` values from `from` to `to` inclusive, evenly spaced, as R's `seq.int(length.out)`.
fn spread(from: f64, to: f64, count: usize) -> Vec<f64> {
    if count == 1 {
        return vec![from];
    }
    (0..count)
        .map(|index| from + (to - from) * index as f64 / (count - 1) as f64)
        .collect()
}

/// R's `hsv(hue, saturation, value)` with each argument in 0 to 1.
fn hsv(hue: f64, saturation: f64, value: f64) -> Rgb {
    let turns = hue - hue.floor();
    let scaled = turns * 6.0;
    let sector = scaled.floor() as u32 % 6;
    let fraction = scaled - scaled.floor();
    let low = value * (1.0 - saturation);
    let falling = value * (1.0 - saturation * fraction);
    let rising = value * (1.0 - saturation * (1.0 - fraction));
    let (red, green, blue) = match sector {
        0 => (value, rising, low),
        1 => (falling, value, low),
        2 => (low, value, rising),
        3 => (low, falling, value),
        4 => (rising, low, value),
        _ => (value, low, falling),
    };
    [red, green, blue].map(to_channel)
}

/// Scale a 0 to 1 channel to 8 bits, rounding half up as R does.
fn to_channel(fraction: f64) -> u8 {
    (255.0 * fraction + 0.5).clamp(0.0, 255.0) as u8
}

/// Full-saturation hues from `start` to `end` turns, as R's `rainbow` uses.
fn hues(start: f64, end: f64, count: usize) -> Vec<Rgb> {
    spread(start, end, count)
        .into_iter()
        .map(|hue| hsv(hue, 1.0, 1.0))
        .collect()
}

/// R's `rainbow(count)`: hues evenly spaced round the colour wheel.
fn rainbow(count: usize) -> Vec<Rgb> {
    let end = count.max(2) as f64 - 1.0;
    hues(0.0, end / count.max(1) as f64, count)
}

/// R's `heat.colors(count)`: red through yellow, then pale yellow to white.
fn heat_colors(count: usize) -> Vec<Rgb> {
    let fade_count = count / 4;
    let hue_count = count - fade_count;
    let mut colors = hues(0.0, 1.0 / 6.0, hue_count);
    colors.extend(
        spread(
            1.0 - 1.0 / (2.0 * fade_count as f64),
            1.0 / (2.0 * fade_count as f64),
            fade_count,
        )
        .into_iter()
        .map(|saturation| hsv(1.0 / 6.0, saturation, 1.0)),
    );
    colors
}

/// R's `terrain.colors(count)`: green lowlands rising to brown, then white.
fn terrain_colors(count: usize) -> Vec<Rgb> {
    let green_count = count / 2;
    let tail_count = count - green_count + 1;
    let mut colors: Vec<Rgb> = spread(4.0 / 12.0, 2.0 / 12.0, green_count)
        .into_iter()
        .zip(spread(0.65, 0.9, green_count))
        .map(|(hue, value)| hsv(hue, 1.0, value))
        .collect();
    let hues = spread(2.0 / 12.0, 0.0, tail_count);
    let saturations = spread(1.0, 0.0, tail_count);
    let values = spread(0.9, 0.95, tail_count);
    colors.extend((1..tail_count).map(|index| hsv(hues[index], saturations[index], values[index])));
    colors
}

/// R's `topo.colors(count)`: blue through green and yellow to pale orange.
fn topo_colors(count: usize) -> Vec<Rgb> {
    let third = count / 3;
    let blue_count = count - 2 * third;
    let mut colors = hues(43.0 / 60.0, 31.0 / 60.0, blue_count);
    colors.extend(hues(23.0 / 60.0, 11.0 / 60.0, third));
    colors.extend(
        spread(10.0 / 60.0, 6.0 / 60.0, third)
            .into_iter()
            .zip(spread(1.0, 0.3, third))
            .map(|(hue, saturation)| hsv(hue, saturation, 1.0)),
    );
    colors
}

/// R's `cm.colors(count)`: cyan fading to white, then white fading to magenta.
fn cm_colors(count: usize) -> Vec<Rgb> {
    let even = count.is_multiple_of(2);
    let half = count / 2;
    let cyan_count = half + 1 - usize::from(even);
    let magenta_count = count - half + usize::from(even);
    let mut colors = Vec::new();
    if cyan_count > 0 {
        let end_saturation = if even { 0.5 / half as f64 } else { 0.0 };
        colors.extend(
            spread(0.5, end_saturation, cyan_count)
                .into_iter()
                .map(|saturation| hsv(0.5, saturation, 1.0)),
        );
    }
    if magenta_count > 1 {
        colors.extend(
            spread(0.0, 0.5, magenta_count)
                .into_iter()
                .skip(1)
                .map(|saturation| hsv(10.0 / 12.0, saturation, 1.0)),
        );
    }
    colors
}

#[cfg(test)]
mod tests {
    use super::super::palette::hex_from_rgb;
    use super::*;

    fn hexes(generate: Generator, count: usize) -> Vec<String> {
        generate(count).into_iter().map(hex_from_rgb).collect()
    }

    fn assert_matches_r(generate: Generator, count: usize, expected: &str) {
        let expected: Vec<&str> = expected.split_whitespace().collect();
        assert_eq!(hexes(generate, count), expected);
    }

    #[test]
    fn rainbow_matches_r() {
        assert_matches_r(rainbow, 5, "#ff0000 #ccff00 #00ff66 #0066ff #cc00ff");
        assert_matches_r(rainbow, 1, "#ff0000");
    }

    #[test]
    fn heat_colors_match_r_for_even_and_odd_counts() {
        assert_matches_r(
            heat_colors,
            6,
            "#ff0000 #ff4000 #ff8000 #ffbf00 #ffff00 #ffff80",
        );
        assert_matches_r(heat_colors, 3, "#ff0000 #ff8000 #ffff00");
    }

    #[test]
    fn terrain_colors_match_r() {
        assert_matches_r(terrain_colors, 5, "#00a600 #e6e600 #eab64e #eeb99f #f2f2f2");
    }

    #[test]
    fn topo_colors_match_r() {
        assert_matches_r(
            topo_colors,
            6,
            "#4c00ff #00e5ff #00ff4d #e6ff00 #ffff00 #ffe0b3",
        );
    }

    #[test]
    fn cm_colors_match_r_for_odd_and_even_counts() {
        assert_matches_r(cm_colors, 5, "#80ffff #bfffff #ffffff #ffbfff #ff80ff");
        assert_matches_r(cm_colors, 2, "#80ffff #ff80ff");
    }

    #[test]
    fn zero_colors_is_empty_for_every_palette() {
        for palette in &R_PALETTES {
            assert!((palette.generate)(0).is_empty(), "{}", palette.name);
        }
    }
}
