---
date: 2026-11-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 9a - configurable gridline width and a shared text scale for tree fonts
files_changed:
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_ring.rs
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/mod.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

Adds two tree display options. `gridline_width_px` sets the gridline stroke
width (default `0.5`). `text_scale` multiplies every tree font size by one
ratio (default `1`), so one value rescales all text instead of setting each
font size.

## Key decisions

- **Decision:** The shared ratio is named `text_scale`, not `font_scale`.
  `font_scale` already sets the tip font as a share of the canvas, so reusing
  the name would be confusing.
- **Decision:** `text_scale` applies after `font_size`, `font_scale`, and the
  fitted default. It multiplies the tip font before labels are fitted, so
  fitting still prevents overlap at the scaled size.
- **Decision:** The ratio covers tip labels, tick labels, legend, ring labels,
  and the credit footer. The credit footer's reserved strip height is scaled
  too, so the text does not clip.
- **Decision:** Options are tree-only. The Vega-Lite paths are unchanged.
- **Decision:** Per-track gridline width is not supported. The option is one
  value for the whole tree. This is a possible follow-up.
- **Decision:** `TreeRenderOptions` fields are `Option<f64>` with accessors, so
  the `f64` default of `0.0` from `Default` is never used as a real value.

## Interaction log

| Turn | Role  | Summary                                                                            |
| ---- | ----- | ---------------------------------------------------------------------------------- |
| 1    | User  | Asked for adjustable gridline widths and a shared font ratio, as part of step 9    |
| 2    | Agent | Added options, accessors, and resolvers in `tree_layout.rs`                        |
| 3    | Agent | Parsed `gridline_width_px` and `text_scale` in `mod.rs`; removed `GRID_WIDTH_PX`   |
| 4    | Agent | Routed tip fallbacks through `tip_font_px`; scaled the credit footer               |
| 5    | Agent | Documented both keys in `display.rs` and `mod.rs`; added the phase-19 item 9a note |
| 6    | Agent | Added resolver, accessor, grid width, and spec tests                               |
| 7    | Agent | Ran fmt, clippy, and tests; rendered a variant with both keys and viewed it        |

## Changes made

- `tree_layout.rs`:
  - `DEFAULT_GRIDLINE_WIDTH_PX` (`0.5`).
  - `gridline_width_px` and `text_scale` fields on `TreeRenderOptions`.
  - `text_ratio()`, `gridline_width()`, and `tip_font_px(fitted)`.
  - `axis_font_px()` and `legend_font_px()` multiply by `text_ratio()`.
  - `resolve_gridline_width_px` (non-negative) and `resolve_text_scale`
    (positive).
- `tree_bars.rs`: `GRID_WIDTH_PX` is removed. `grid_rows` takes `width_px` from
  `options.gridline_width()`.
- `tree_rect.rs`, `tree_polar.rs`, `tree_ring.rs`: the tip font fallback is
  `options.tip_font_px(...)`.
- `tree_phylopic.rs`: the credit font is `CREDIT_FONT_PX * text_ratio()`. It is
  passed to `add_credits`, `add_footer` (strip height), and `credit_mark`.
- `display.rs` and `mod.rs`: keys parsed from `display.tree` and documented.
- `docs/planning/phases/phase-19-tree-display-polish.md`: new item 9a.

## Verification

- `cargo fmt --all`: clean.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 868 passed, 0 failed (861 before, plus 7
  new tests).
- New tests cover the resolvers (accept and reject cases), the default values,
  `text_scale` on axis and legend sizes, `tip_font_px` on explicit and fitted
  sizes, grid row width in `tree_bars`, and the spec output for `text_scale` and
  `gridline_width_px`.
- Render: a copy of `/tmp/circ-report.json` with `text_scale: 1.5` and
  `gridline_width_px: 2` was rendered and viewed. The tick labels, legend, and
  credit footer are larger, and the gridlines are wider.

## Notes / warnings

- Nothing is committed or pushed.
- The colour theme (phase 19 item 9) is not part of this change. The gridline
  and shade colours are still constants in `tree_bars.rs`.
- The example JSON is unchanged. The new keys are not shown in it.
