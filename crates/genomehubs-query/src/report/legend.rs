//! Category legend shared by arc, histogram and scatter reports.
//!
//! Each entry is a colour bar with its name and optional counts right-aligned beside it.
//! Entries fill columns of rows that wrap; the last row is right-aligned. Geometry is
//! expressed in multiples of a `unit` so each report picks its own scale.

use serde_json::{json, Value};

/// Gap between the plot and the legend, as a multiple of the unit.
pub const LEGEND_GAP_RATIO: f64 = 0.08;

/// Height of one legend row, as a multiple of the unit.
pub const LEGEND_ROW_RATIO: f64 = 0.17;

/// Legend name text size as a multiple of the unit.
const NAME_RATIO: f64 = 0.055;

/// Legend counts text size as a multiple of the unit.
const COUNTS_RATIO: f64 = 0.045;

/// Legend bar width as a multiple of the unit.
const BAR_RATIO: f64 = 0.024;

/// Legend text padding as a multiple of the unit.
const PAD_RATIO: f64 = 0.02;

/// Average glyph width of bold legend text in em, generous so names never overlap the next column.
const CHAR_EM: f64 = 0.66;

/// Cap height of legend text in em, used to centre the name line on its bar.
const CAP_EM: f64 = 0.72;

/// Colour of the counts text.
const COUNTS_COLOR: &str = "#666666";

/// One category in the legend.
#[derive(Clone, Debug)]
pub struct LegendEntry {
    pub label: String,
    /// Compact counts text shown under the name, or `None` to omit the counts line.
    pub counts: Option<String>,
    pub color: String,
}

/// Unit whose legend name text is `name_px` tall.
pub fn unit_for_name_size(name_px: f64) -> f64 {
    name_px / NAME_RATIO
}

/// Horizontal padding of the legend grid, in the same pixels as `unit`.
pub fn pad(unit: f64) -> f64 {
    unit * PAD_RATIO
}

/// Number of rows needed for `count` entries in `columns` columns.
pub fn rows(count: usize, columns: usize) -> usize {
    count.div_ceil(columns.max(1))
}

/// Height of a legend grid of `count` entries in `columns` columns, in the same pixels as `unit`.
pub fn grid_height(count: usize, columns: usize, unit: f64) -> f64 {
    rows(count, columns) as f64 * unit * LEGEND_ROW_RATIO
}

/// Width of one entry as a multiple of the unit, from its own text.
fn item_em(entry: &LegendEntry) -> f64 {
    let name = entry.label.chars().count() as f64 * NAME_RATIO;
    let counts = entry
        .counts
        .as_deref()
        .map_or(0.0, |text| text.chars().count() as f64 * COUNTS_RATIO);
    name.max(counts) * CHAR_EM + 2.0 * PAD_RATIO + BAR_RATIO
}

/// Grid column of entry `index`, with the last row right-aligned.
fn column_of(index: usize, count: usize, columns: usize) -> usize {
    let row_start = index / columns * columns;
    let row_len = (count - row_start).min(columns);
    columns - row_len + index - row_start
}

/// Widest entry in each grid column, in multiples of the unit, when entries fill `columns` columns.
pub fn column_em(entries: &[LegendEntry], columns: usize) -> Vec<f64> {
    let mut widths = vec![0.0_f64; columns];
    for (index, entry) in entries.iter().enumerate() {
        let column = column_of(index, entries.len(), columns);
        widths[column] = widths[column].max(item_em(entry));
    }
    widths
}

/// Most columns whose full grid fits within `max_width` pixels.
pub fn columns_fitting(entries: &[LegendEntry], max_width: f64, unit: f64) -> usize {
    (1..=entries.len().max(1))
        .rev()
        .find(|&columns| column_em(entries, columns).iter().sum::<f64>() * unit <= max_width)
        .unwrap_or(1)
}

/// Pixel positions of each entry: columns right-aligned to `grid_right`, rows starting at `top`.
pub fn items(
    entries: &[LegendEntry],
    columns: usize,
    grid_right: f64,
    top: f64,
    unit: f64,
) -> Vec<Value> {
    let pad = pad(unit);
    let bar = unit * BAR_RATIO;
    let name_size = unit * NAME_RATIO;
    let counts_size = unit * COUNTS_RATIO;
    let row_height = unit * LEGEND_ROW_RATIO;
    let bar_height = name_size + counts_size * 1.7;
    let text_height = name_size * CAP_EM + counts_size * 1.4;
    let text_inset = (bar_height - text_height) / 2.0;
    let column_widths = column_em(entries, columns);
    let mut column_left = Vec::with_capacity(columns);
    let mut left = grid_right - column_widths.iter().sum::<f64>() * unit;
    for width in &column_widths {
        column_left.push(left);
        left += width * unit;
    }
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let column = column_of(index, entries.len(), columns);
            let row_top = top + (index / columns) as f64 * row_height;
            let bar_x1 = column_left[column] + column_widths[column] * unit - pad;
            let bar_x0 = bar_x1 - bar;
            let name_y = row_top + text_inset + name_size * CAP_EM;
            json!({
                "label": entry.label,
                "counts": entry.counts.clone().unwrap_or_default(),
                "bar_x0": bar_x0,
                "bar_x1": bar_x1,
                "bar_y0": row_top,
                "bar_y1": row_top + bar_height,
                "text_x": bar_x0 - pad,
                "name_y": name_y,
                "counts_y": name_y + counts_size * 1.4
            })
        })
        .collect()
}

/// Colour channel that maps legend labels to their colours.
pub fn color_encoding(entries: &[LegendEntry]) -> Value {
    let domain: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
    let range: Vec<&str> = entries.iter().map(|entry| entry.color.as_str()).collect();
    json!({
        "field": "label",
        "type": "nominal",
        "legend": null,
        "scale": {"domain": domain, "range": range}
    })
}

/// Colour bars, names, and (when any entry has counts) counts text for positioned `items`.
pub fn layers(items: &[Value], entries: &[LegendEntry], unit: f64) -> Vec<Value> {
    let name_size = unit * NAME_RATIO;
    let counts_size = unit * COUNTS_RATIO;
    let color = color_encoding(entries);
    let text_x = json!({"field": "text_x", "type": "quantitative", "scale": null});
    let mut layers = vec![
        json!({
            "data": {"values": items},
            "mark": {"type": "rect"},
            "encoding": {
                "x": {"field": "bar_x0", "type": "quantitative", "scale": null},
                "x2": {"field": "bar_x1", "type": "quantitative", "scale": null},
                "y": {"field": "bar_y0", "type": "quantitative", "scale": null},
                "y2": {"field": "bar_y1", "type": "quantitative", "scale": null},
                "color": color.clone()
            }
        }),
        json!({
            "data": {"values": items},
            "mark": {"type": "text", "align": "right", "baseline": "alphabetic", "fontSize": name_size, "fontWeight": "bold"},
            "encoding": {
                "x": text_x.clone(),
                "y": {"field": "name_y", "type": "quantitative", "scale": null},
                "text": {"field": "label", "type": "nominal"},
                "color": color
            }
        }),
    ];
    if entries.iter().any(|entry| entry.counts.is_some()) {
        layers.push(json!({
            "data": {"values": items},
            "mark": {"type": "text", "align": "right", "baseline": "alphabetic", "fontSize": counts_size, "color": COUNTS_COLOR},
            "encoding": {
                "x": text_x,
                "y": {"field": "counts_y", "type": "quantitative", "scale": null},
                "text": {"field": "counts", "type": "nominal"}
            }
        }));
    }
    layers
}

/// Stacks a legend grid above a Vega-Lite plot in a `vconcat`.
///
/// `$schema`, `title` and `config` move to the outer spec so the plot keeps its own encodings.
pub fn prepend_top_legend(plot: Value, entries: &[LegendEntry], width: f64, name_px: f64) -> Value {
    let unit = unit_for_name_size(name_px);
    let columns = columns_fitting(entries, width, unit);
    let pad = pad(unit);
    let height = grid_height(entries.len(), columns, unit) + 2.0 * pad;
    let grid = items(entries, columns, width, pad, unit);
    let legend_view = json!({
        "width": width,
        "height": height,
        "view": {"stroke": null},
        "layer": layers(&grid, entries, unit)
    });
    let mut outer = serde_json::Map::new();
    let mut main = plot;
    for key in ["$schema", "title", "config"] {
        if let Some(value) = main.get(key).cloned() {
            outer.insert(key.to_string(), value);
        }
        if let Some(main_obj) = main.as_object_mut() {
            main_obj.remove(key);
        }
    }
    outer.insert("vconcat".to_string(), json!([legend_view, main]));
    Value::Object(outer)
}
