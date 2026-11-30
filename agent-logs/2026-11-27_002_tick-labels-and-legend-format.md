---
date: 2026-11-27
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 1 follow-ups - gridline extent, tick label orientation and omission, rect reserve for long labels, SI legend format, phylopic rect fallback
files_changed:
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_stacked.rs
  - crates/genomehubs-query/src/report/tree_ramp.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

Follow-up batch on item 1 of `docs/planning/phases/phase-19-tree-display-polish.md`.
Gridlines extend past the outer bar or arc by half a tick font size. Tick labels
run parallel to their gridline, and internal labels are omitted when they would
overlap. Rect trees reserve space for the longest rotated tick label. Legend
values use the `.3~s` SI format. Phylopic `rotate` on rect trees falls back to
upright images without an error.

## Key decisions

- **Decision:** Tick labels are rotated to run parallel to the gridline rather
  than kept horizontal. Consecutive plots can collide even with label skipping.
- **Decision:** Gridlines extend half a tick font past the outer bar. A linear
  band starts at the leaf centre, so its reach is half the bar plus half the font.
  A radial band starts at the sector edge, so its reach is half the font alone.
  Radial extensions are sized as arc length on the gridline's own ring, capped at
  a quarter of the gap.
- **Decision:** Label omission keeps the first and last labels and drops internal
  labels by priority until the rest fit the available width.
- **Decision:** The rect reserve is sized to the longest tick label, so rotated
  labels are not clipped.
- **Decision:** Stacked tracks feed their largest tip total into the axis
  (`largest_tip_total`), so the reserve matches the stacked axis.
- **Decision:** The phylopic rect fallback needed no new code in this batch. The
  rect check in `tree_phylopic_rotates` already returns `false` for rect styles.
  The API error seen during verification came from a stale `genomehubs-api`
  process, not from the current source.

## Interaction log

| Turn | Role  | Summary                                                                                             |
| ---- | ----- | --------------------------------------------------------------------------------------------------- |
| 1    | User  | Asked for gridline extent, tick orientation and omission, legend SI format, and the plan-doc update |
| 2    | Agent | Added `largest_tip_total`, `stacked_axis`, and the rect reserve with longest label                  |
| 3    | Agent | Added `LEGEND_VALUE_FORMAT` (`.3~s`) and its test                                                   |
| 4    | Agent | Fixed a non-exhaustive `TreeTrack` match with a `_ => None` arm                                     |
| 5    | Agent | Rendered rect output; the circ render failed with a rotate-on-rect API error                        |
| 6    | Agent | Found the API on port 3000 was a stale build. Rebuilt and restarted it                              |
| 7    | Agent | Re-rendered `tree-query-2v2c.json` (rect, rotating phylopic); it now renders                        |
| 8    | Agent | Updated the phase-19 plan doc under item 1                                                          |
| 9    | Agent | Radial gridlines overshot by about 62 px. Changed the radial reach to half a font; re-rendered circ |

## Changes made

- `tree_bars.rs`: `TICK_OFFSET_PX`, `TICK_CHAR_WIDTH_FRACTION`,
  `TICK_LINE_HEIGHT_FRACTION`, `angle_for_px`, `longest_label_px`,
  `BandShape::grid_path(offset, extend_px)`, `BandShape::tick_anchor`,
  `label_priority`, `fitting_labels`, `ValueBand::gridline_reach_px`. Gridlines
  extend by half the axis font size from the bar edge. `gridline_reach_px` is
  shape-aware (linear: half bar plus half font; radial: half font). Tick text is
  rotated parallel to the grid. Radial reach is measured from the sector edge, so
  it sits about half a bar gap (about 2 px at r=596) past the bar edge.
- `tree_rect.rs`: `rect_tree_height(plot_height, leaf_count, has_axis,
axis_font_px, longest_label_px)`. Reserve is half a row, plus half the axis
  font, plus `TICK_OFFSET_PX`, plus the longest label. New helpers
  `longest_tick_label_px` and `track_tick_labels`. Tests updated to five
  arguments, with a new grow-with-longest-label test.
- `tree_stacked.rs`: `largest_tip_total(tree_nodes, taxon_ids, track)`.
  `stacked_axis` is `pub(super)`.
- `tree_ramp.rs`: `LEGEND_VALUE_FORMAT = ".3~s"`, emitted on the legend, with a
  test.
- `docs/planning/phases/phase-19-tree-display-polish.md`: follow-up bullets added
  under item 1.

## Verification

- `cargo fmt --all`: clean.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 841 passed, 0 failed (`tree_bars`: 58).
- Circ re-render from the saved report: radial gridline start at -180.77 degrees
  against a bar edge at -179.82 degrees, down from -186 degrees. Visually
  checked.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`: 209 passed in the
  main suite, all other targets passed.
- Render `examples/report/tree-query-2v2c.json` (rect, rotating phylopic) with the
  restarted API: succeeds, silhouettes upright, SI legend (`1G`, `2G`).

## Notes / warnings

- **Possible overlap at the bottom right.** The `0` and `34` labels on the last
  stacked axis appear to sit on top of each other in the 2v2c render. Not yet
  confirmed at full resolution. Check the omission logic on that axis.
- **Stale API process.** The API on port 3000 had been running an older build.
  Restart it after any `genomehubs-query` change, or the report endpoint will
  return old behaviour.
- The phylopic PhyloPic lookup for taxon 9619 returns 404 or a network error.
  This is an expected WARN and does not affect the render.
- Untracked outputs (`tree.png`, `tree2.png`, `radial-tree.png`,
  `examples/report/tree-query-leps.json`, `examples/report/tree-query-2v2c.json`)
  are not part of this change.
- Nothing is committed or pushed.
