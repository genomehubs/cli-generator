# Phase 19: Tree and Report Display Polish

**Depends on:** Phase 6 (tree reports), Phase 14 (PhyloPic integration)
**Blocks:** nothing downstream
**Estimated scope:** mini phase; changes in `genomehubs-query` report modules, `scripts/spec_to_image.py`, and the `plot_to_spec` path

---

## Goal

Collect small fixes and features for tree and stacked reports, in the order they should land.
Each item lists the intended behaviour and any decisions already made. Open questions are at the end.

---

## Work items

### 1. Axis and legend (quick fixes)

- Make axis and legend font sizes configurable, with larger defaults. Current sizes are too small.
- Centre axis labels on their tick or gridline.
- Stop axis and gridlines at the inner edge of the widest bar, so they no longer run under the outermost bars (mainly rect).
- Support axis and gridlines on stacked charts.
- Extend gridlines to the outer edge of the top and bottom bars or arcs, plus half a tick font size, so every gridline stays visible.
- Detect available width for tick labels and omit internal labels as needed to avoid overlap. The first and last labels are always kept.
- Rotate tick labels to run parallel to their gridline. Consecutive plots can collide even with skipping, so this is preferred over horizontal labels.
- Reserve enough rect-tree space for the longest rotated tick label.
- Format legend values with SI suffixes (`.3~s`) to match the ticks.
- Phylopic `rotate` falls back to upright images on rect trees instead of erroring. `scale_on_rotate` is removed.

### 2. Ticks and gridlines

- `ticks: [ ... ]` sets explicit tick positions.
- `ticks: []` hides the axis.
- Omitting `ticks` keeps the default ticks.
- `gridlines` accepts `none`, `default`, `dash`, or `invert`.
  - `none`: no gridlines.
  - `default`: the current light grey lines.
  - `dash`: dashed lines.
  - `invert`: fills the axis from its min to its max, out to the ends of the gridlines, with a plain light grey background and white gridlines.

Status: implemented. Explicit ticks outside the axis domain are dropped. Linear and radial `invert` shading is one area covering the full axis, not per-tip strips. Gridline and tick colors are still named constants in `tree_bars.rs`, ready to move into the theme (item 9).

### 3. Query: compound `count_filter`

- Support `AND` in `count_filter`, for example `long_list=DTOL AND assembly_level=chromosome`.
- `AND` only for this phase. `OR` is out of scope.
- Parsing belongs in `genomehubs-query`.

Status: implemented. `parse_attribute_conjunction` in `genomehubs-query` splits on `AND` (case-insensitive) and rejects `OR`, a leading `AND`, and a trailing `AND`. `attribute_conjunction_to_es_query` in `genomehubs-api` compiles several conditions to `bool.must`. `count_filter` also works on each stacked field; a `count_filter` on the stacked track itself is an error.

### 4. Tree rendering

- Add a root branch on rect and circ trees, so the root node is visible.
- Add a `line_thickness` parameter for tree lines.
- Add optional internal node labels, truncated to fit their branch.
- Add a scale flag to `scripts/spec_to_image.py` for PNG output.

Status: implemented. The root branch is drawn on rect and circ (`ROOT_BRANCH_PX`). `line_thickness_px` is parsed from the display spec. Internal labels work on rect, circ, and radial. They are right-aligned to their node and truncated to fit their arm by default. `internal_font_size` sets their size independently, and `internal_full_names` shows untruncated names, which may overhang. The ring layout always names internal nodes. `--scale` (default 2.0) in `scripts/spec_to_image.py` covers PNG output.

### 5. PhyloPic range indicator

- Draw an arc or line that shows the span of tips covered by a PhyloPic.

### 6. Stacked shapes

- Add `pie` and `donut` options for stacked values.
- Radius reflects the magnitude against a reference value, chosen by the scaling option:
  - `max_total`: the reference is the largest value in the dataset.
  - `total`: the reference is the user-specified number.

Status: implemented. A stacked track takes `display`: `bar` (default), `pie`, `donut`, or `dot`. Pie and donut use `total` or `max_total`, as bars do. Pie, donut, and dot share one radius scale in `tree_dot.rs`. Pie, donut, and dot draw no axis. A stacked bar draws gridlines and tick labels on a straight or radial band, with the same options as value tracks (see item 10). A radial stacked track takes `scale` (`linear` default, `log10`, `log2`, or `sqrt`), which sets the radius scale. Its floor follows the value axis rule below. Bar segments are shares of a total, so they have no minimum length.

### 7. Value display: dot

- Add `dot` alongside `bar` and `ramp`.
- Dot radius scales with the value.

Status: implemented. `display: dot` works on value tracks, on stacked tracks (see item 6), and on binary tracks, which default to `cell`. Dot radius is `max_radius * sqrt(fraction)`, so dot area is proportional to the value. Value and stacked dots share this scale with pie and donut.

Small values stay visible. Without `min`, a linear value axis floors 1% of its span below the smallest positive value (rounded up to a whole number for integer data), and stays at zero when there are no positive values. A log10 axis floors one decade below the smallest value. A log2 axis floors one octave below. Bars and arcs are at least 2 px long, and dots are at least 2 px in radius. Stacked bar segments are not padded, because they are shares of a total.

Dot tracks draw no axis: no gridlines and no tick labels. A pie, donut, or dot track with a `total` or `max_total` adds a size legend: three sample totals (the reference, half, and a quarter), drawn at the radius the track gives them, with no axis or gridlines. Per-tip tracks and bar tracks get no size legend. Tick and tip labels use normal weight. When a dot's band is wider than the dot, the dot may spread into each neighbouring bin by `dot_overlap` (default `0.5`), so the largest dot can double in diameter.

### 8. Category labels (largest item)

- Add a `kind: category` track with `label_px`.
- The colored arc uses `width_px - label_px`. The text uses `label_px`.
- Validation:
  - `label_px == width_px`: draw no colored arcs.
  - `label_px > width_px`: error.
- Applies to rect trees and to polar and ring trees.
- Labels run across adjacent tips that share a category, oriented perpendicular to the tip labels.
- Row count comes from `label_px` relative to the label font size: `rows = floor(label_px / label_font_size)`.
- Overlap handling:
  - If one row fits, truncate labels to avoid overlap.
  - If more rows fit, move overflowing labels outward one row at a time until they no longer overlap.
- Row 1 holds the largest contiguous category group, closest to the primary category arc or rect. No underline.
- Outer rows are labels moved to a new row, further from the colored arc or rect. Each outer label gets a 2 px underline in its category color.
- On polar and ring layouts, labels follow the curvature of the band.

### 9. Theme colors

- Set every tree color from one theme object, with `light` (the current look) and `dark` presets.
- Theme roles: background, text, axis text, grid, tick, whisker, default bar, present and absent, credit, ring fill and light, plain category, tree lines, and gridline invert fill.
- Source: a `theme` object in the tree display config, or a top-level `style` override on the `plot_to_spec` input. The override wins over the config.
- Explicit per-track colors (`color`, `colors`; legacy `colour`, `colours` also accepted) still override the theme.
- `spec_to_image.py` reads the spec's `background`, so PNG output matches the theme.
  Status: implemented in `tree_theme.rs` and wired through the tree modules. Pending the user's check of their own config. The `dark` preset is exercised by `examples/report/tree-query-2v2c-theme.json`. Known gap: the API route does not forward a top-level `style`, so use `display.tree.theme` for API requests.

### 9a. Gridline width and shared text scale

- `display.tree.gridline_width_px` sets the gridline stroke width in pixels. Default `0.5`. Zero draws no visible lines. Applies to all value and stacked tracks.
- `display.tree.text_scale` multiplies every tree font size by one ratio: tip labels, tick labels, legend, ring labels, and the credit footer. Default `1`. It applies after `font_size`, `font_scale`, and the fitted default, so one value rescales all text.
- Both keys are tree-only. The Vega-Lite paths are unchanged. Per-track gridline width is not supported.

### 10. Polar stacked gridlines

- Draw gridlines on polar stacked tracks. The end-to-end render shows none.
- Stacked bars draw solid gridlines and tick labels, using the width from item 9a. Stacked tracks take no `gridlines` or `ticks` option yet. Pie, donut, and dot tracks are excluded (see item 6).

Status: implemented. A stacked bar on a radial band draws gridlines and tick labels through the shared `axis_marks` path, as a value track does.

### 11. Partial binary track (deferred)

- Add a track type, or extend `binary`, where one filter sets the outline and a second filter sets the fill.
- Example: `has assembly` draws the bar, arc, or dot outline, and `assembly_level >= chromosome` controls the fill.
- Separate item. Design first; not part of phase 19 scope.

Status: not started. Design note only.

---

## Suggested order

1. Items 1 and 2 (small, visible wins).
2. Items 3 to 5 (compound filter, tree and PhyloPic changes).
3. Stacked shapes (item 6) and dot values (item 7).
4. Category labels (item 8), last because they need the most layout work.
5. Theme colors (item 9). Pushed to the end by choice. Lands before any further color constants are added.
6. Polar stacked gridlines (item 10).

---

## Open questions

- Category labels: row rule `rows = floor(label_px / label_font_size)` is confirmed in essence. Exact rounding and minimum row height are to be checked during implementation.

---

## Verification

- Each new function needs a unit test. Property tests where an invariant applies.
- Category label validation: an error test for `label_px > width_px`, and a no-arc test for `label_px == width_px`.
- After template or report changes, run `bash scripts/dev_site.sh` and render the tree examples to PNG for a visual check.
