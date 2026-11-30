---
date: 2026-11-27
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 1 - configurable axis and legend fonts, larger defaults, gridlines and ticks inset from the outer bars, axis on stacked tracks
files_changed:
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_stacked.rs
  - crates/genomehubs-query/src/report/tree_track.rs
  - crates/genomehubs-query/src/report/tree_value_axis.rs
---

## Task summary

Implemented item 1 of `docs/planning/phases/phase-19-tree-display-polish.md`.
Axis and legend font sizes are now configurable through `display.tree`
(`axis_font_size`, `legend_font_size`), with defaults of 11px (the legend title
is 1px larger). Value-axis gridlines and tick labels stop at the inner edge of
the outermost bar instead of running to leaf centres. Stacked tracks now draw
their own axis and gridlines on linear (rect) trees. Rect trees reserve space
for the axis below the leaves.

## Key decisions

- **Decision:** Gridlines are inset by half the outermost bar's thickness, and
  tick labels sit below the bars. This removes the overlap with the lowest bar
  seen in the baseline render.
- **Decision:** Invalid font sizes (zero, negative, non-finite) return an error
  rather than falling back to the default, following the rule to error on bad
  input.
- **Decision:** Stacked axes use a suffixed layer name (`Stacked{index}`) so they
  do not clash with the value track's `valueGrid` and `valueTicks` layers.
- **Alternative considered:** Keep radial tick labels at the start-angle
  baseline unchanged. Not chosen for the radial stacked axis, which is deferred.
- **Alternative considered:** Scale the legend through the Vega `config` only.
  Kept, and the tree legend config is set from `legend_config()` in `mod.rs`.

## Interaction log

| Turn | Role  | Summary                                                                |
| ---- | ----- | ---------------------------------------------------------------------- |
| 1    | User  | Commit the pre-commit hook fix; start phase-19 item 1                  |
| 2    | Agent | Surveyed the tree render code and rendered before-images               |
| 3    | Agent | Implemented font options, inset gridlines, stacked axis, rect reserve  |
| 4    | Agent | Added unit tests; fixed one clippy lint (`clamp`)                      |
| 5    | Agent | Ran genomehubs-query and genomehubs-api tests (all passing)            |
| 6    | Agent | Re-rendered the rect and circ examples and compared with the baselines |

## Changes made

- `display.rs`: `TreeOptions` gains `axis_font_size` and `legend_font_size`.
- `tree_layout.rs`: `TreeRenderOptions` gains both fields, with `axis_font_px()`
  and `legend_font_px()` accessors (default 11). `resolve_text_size_px()`
  validates the values.
- `mod.rs`: wires the options into the render options and sets
  `config.legend` through `legend_config()`.
- `tree_bars.rs`: `inset_span()` and `angular_inset()` shorten the gridlines.
  `tick_anchor()` places the labels below the bars. `axis_marks()` is shared by
  value and stacked tracks. Tick text uses the configured font size (the old
  fixed size was 9px).
- `tree_stacked.rs`: a stacked axis for linear bands, with per-tip shares or
  data units depending on the scale.
- `tree_track.rs`: `draws_axis()` decides whether an axis is drawn. A stacked
  track always counts.
- `tree_rect.rs`: rect trees reserve the axis height below the leaves.

## Verification

- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 834 passed.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`: all passed.
- Rect render (`examples/report/tree-query.json`): tick labels no longer collide
  with the lowest bar. Gridlines stop at the bar edges.
- Circ render (`examples/report/tree-query-2v2c.json`): not yet fixed. See notes.

## Notes / warnings

- **Radial stacked axes are not drawn.** `add_stacked_axis` returns early for
  radial bands. Follow-up work.
- **Radial tick labels are still crowded.** Labels on the start-angle baseline
  overlap each other, and the ramp legend's labels ("1,000,000,000" and
  "2,000,000,000") overlap. The legend title "assembly_span, genome_size" is
  still clipped on the left. Needs a further pass.
- **Single-leaf rect trees** reserve about half the plot height for the axis
  (the half-row term uses the full extent). Accepted for now.
- Untracked outputs (`tree.png`, `tree2.png`, `radial-tree.png`) and
  `examples/report/tree-query-2v2c.json` are not part of this change.
