---
date: 2026-04-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Replace hide_tip_labels with tip_label_width, add arc bars, ramp legend without gridlines, and angle-aware axis reserve for tree plots
files_changed:
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_ring.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_category.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/mod.rs
---

## Task summary

Follow-up to the tree value-bar feature. Requested changes: fix date bars
(epoch ms conversion, done in the API), replace the `hide_tip_labels` boolean
with `tip_label_width` (max label width in px, truncation with an ellipsis, `0`
hides labels), add an `arc` value display for circ, radial and ring layouts,
show `ramp` with a legend and no gridlines, and reserve space for axis labels
on polar and ring layouts unless `total_angle` is explicitly `360`.

## Key decisions

- **Decision:** `tip_label_width` is `Option<f64>` in pixels. `None` auto-sizes
  labels to at most 50% of the plot extent (`AUTO_LABEL_SHARE`). `0` hides tip
  labels. Negative or non-finite values are rejected.
  **Alternative considered:** keep the boolean and add a separate max-width
  field. Rejected because the user asked for the boolean to be replaced.
- **Decision:** Labels shorter than `MIN_LABEL_CHARS` (3) after truncation are
  omitted rather than shown as stubs.
- **Decision:** `arc` on `rect` returns an error. Linear layouts have no arc
  geometry, so silent fallback would hide a misconfiguration.
- **Decision:** On circ and ring, `arc` draws one filled sector per leaf from
  the inner radius to the value radius. Curved bands were not built.
  **Alternative considered:** a continuous curved band per leaf. Deferred until
  the user confirms the intended look.
- **Decision:** Axis space is reserved unless `total_angle` is explicitly `360`.
  Radial layouts always reserve space.
- **Decision:** The polar layout uses two passes. The first measures the widest
  label; the second sizes the label band from that width and caps labels at the
  remaining room.
- **Decision:** Shared `label_cap_px` keeps the label cap rule identical across
  rect and polar layouts.

## Interaction log

| Turn | Role  | Summary                                                                                                |
| ---- | ----- | ------------------------------------------------------------------------------------------------------ |
| 1    | User  | Date bars need int conversion; gap between labels and bars too large; replace `hide_tip_labels`        |
| 2    | Agent | Implemented `tip_label_width`, arc, ramp legend, and axis reserve; added unit tests                    |
| 3    | User  | Requested visual checks of each variant                                                                |
| 4    | Agent | Rendered variants. Found `tip_label_width` appeared to have no effect                                  |
| 5    | Agent | Traced the display JSON. Found the running API on port 3000 was a stale build that dropped the new key |
| 6    | Agent | Restarted the API from current source and re-rendered all variants. Truncation and width 0 confirmed   |

## Changes made

- `tree_layout.rs`: `ValueDisplay` gains `Arc`. `TreeRenderOptions` gains
  `tip_label_width`, `reserve_axis_labels` and `labels_hidden()`. Adds
  `resolve_tip_label_width`, `label_cap_px`, `label_band_px`, `truncate_label`.
- `tree_rect.rs`: The label band is sized to the fitted labels. Labels are
  truncated to the cap.
- `tree_polar.rs`: Two-pass sizing. Labels are capped to the label band.
  `polar_metrics` returns `PolarMetrics`.
- `tree_ring.rs`: Leaf labels capped by `tip_label_width`. Outer radius is
  floored at 0.
- `tree_bars.rs`: `shows_gridlines` is true for bar and arc only. Adds
  `tree_bands` with axis reserve. Adds arc marks and `add_ramp_legend`.
- `tree_category.rs`: `append_to` helper.
- `display.rs`: `TreeOptions.tip_label_width` replaces `hide_tip_labels`.
- `mod.rs`: Parses `tip_label_width`, `value_display: arc`, and
  `reserve_axis_labels`. Errors for arc on rect. Adds a ramp legend.

## Notes / warnings

- Historical entry `2026-04-30_001_tree-value-bars.md` still mentions
  `hide_tip_labels`. It is left unchanged on purpose.
- The `report` command fetches the plot spec from the API. A stale API build
  drops newer display keys silently. Restart the API after changing
  `genomehubs-query` display structs.
- Visual check at 900x900: rect bar, rect ramp, rect labels at 60 px and 0 px,
  circ arc at 300 degrees, circ bar at 360 degrees, circ ramp at 300 degrees,
  and ring arc all render as expected. Axis labels at 12 o'clock overlap the
  first bar on circ and ring layouts. This is not yet fixed.
- Radial tick label placement has not been checked visually.
- `hide_ancestral_bars` and `hide_source_colors` are parsed but not wired.
- Ring internal clade labels are not capped by `tip_label_width`.
- Verification: `cargo test -p genomehubs-query` (570 passed),
  `cargo clippy -p genomehubs-query --all-targets -- -D warnings` (clean),
  `cargo fmt --all -- --check` (clean),
  `cargo test -p genomehubs-api --bins` (179 passed, earlier run).
