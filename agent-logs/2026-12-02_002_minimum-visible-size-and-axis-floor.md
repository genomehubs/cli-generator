---
date: 2026-12-02
agent: GitHub Copilot
model: unspecified
task: Keep the smallest values visible on tree bars, dots, pies, and donuts; add log scale to stacked radial tracks
files_changed:
  - crates/genomehubs-query/src/report/tree_value_axis.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_dot.rs
  - crates/genomehubs-query/src/report/tree_stacked.rs
  - crates/genomehubs-query/src/report/mod.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

The user reported that on bars and dots/pies the smallest value was invisible,
and that small values were lost. They asked whether log scaling is supported on
value and count axes. Log scaling already existed for value tracks and heatmaps,
but stacked radial tracks had no `scale` option. The default axis floor was the
data minimum, so the smallest value got zero length or zero radius. The user
chose a zero default floor, a minimum visible size for marks, and a `scale`
option on stacked pie, donut, and dot tracks.

## Key decisions

- **Decision:** Linear value axes floor 1% of the span below the smallest positive
  value, rounded up to a whole number for integer data. Non-positive data floors
  at zero. **Alternative considered:** a zero floor (the first pass). Rejected
  by the user as too wide an extension for data far from zero.
- **Decision:** log10 floors one decade below the smallest value. log2 floors one
  octave below (÷2). **Alternative considered:** one decade for every log base.
  Not chosen because the log2 floor is a more natural match to its base.
- **Decision:** Bars and arcs are at least 2 px long. Dots, pies, and donuts are
  at least 2 px in radius, capped to the available radius.
  **Alternative considered:** a minimum size as a configurable option. Not added,
  because no caller needs it (no speculative code).
- **Decision:** Stacked bar segments get no minimum length. They are shares of a
  total, so padding them would distort the proportions.
- **Decision:** The stacked log floor uses the smallest positive tip total, not the
  smallest segment value. **Alternative considered:** the smallest segment value.
  Rejected because the radius is set by the tip total.
- **Decision:** Dot overlap is a config option `dot_overlap` (default `0.5`). It
  applies only when the band is wider than the dot. The dot's reach becomes
  `thickness * (1 + 2 * overlap)`, capped at the band width, so the largest dot
  can double in diameter. **Alternative considered:** overlap for every band
  width. Not chosen, so narrow bands keep their current size.
- **Decision:** Dot tracks draw no gridlines, but keep their tick labels.
  Labels use normal weight, not italic.

  `display` is `bar`, because bar segments are not radius-scaled.

## Interaction log

| Turn | Role  | Summary                                                                        |
| ---- | ----- | ------------------------------------------------------------------------------ |
| 1    | User  | Reported invisible minimum values on bars and dots/pies; asked about log scale |
| 2    | Agent | Found existing log support on value tracks and heatmaps; asked for a fix path  |
| 3    | User  | Chose zero floor, minimum visible size, and stacked `scale`                    |
| 4    | Agent | Implemented the changes and updated tests                                      |
| 5    | Agent | Updated docs and doc string                                                    |
| 6    | User  | Asked for a 1% linear floor, normal labels, no dot gridlines, and dot overlap  |
| 7    | Agent | Implemented the changes, updated tests, and revised docs                       |

## Changes made

- `tree_value_axis.rs`: `default_floor` gives the default axis floor for each
  scale. `domain_for` uses it when `min` is unset.
- `tree_bars.rs`: `visible_fraction` gives bar and arc value marks at least 2 px.
- `tree_dot.rs`: `radius_px` gives dots at least `MIN_VISIBLE_RADIUS_PX` (2 px),
  capped to the maximum radius.
- `tree_stacked.rs`: `StackedTrack` has a `scale` option. `RadiusScale` maps a
  tip total onto the radius, and pie, donut, and dot rings share it.
- `mod.rs`: the tree report doc string covers the stacked `display` and `scale`
  options, and the new axis floor and minimum sizes.
- Phase 19 doc: items 6 and 7 record the new behaviour.

## Notes / warnings

- A 1% linear floor keeps data far from zero readable. Stacked linear radial
  tracks still use a zero floor, which is an open question.
- The stacked log floor uses the smallest positive tip total across taxa.
- The log2 floor of ÷2 is an assumption. The user's wording said "one decade".
- Heatmap defaults are unchanged. Their domain still uses the data extremes.
- Test expectations for pie, dot, and value axes changed because of the new
  floor and the dot overlap default. Narrow test bands are clamped to their
  maximum radius.
- The dev-site visual check and the full `scripts/verify_code.sh` run were not
  completed in this log. The user waived them for this pure Rust round.

## Follow-up round: scale, floors, gridlines, and axes

- `report_types.rs`: `add_track_inputs` passes a value track's `scale` onto its
  axis, so `log10` and other scales reach `valueAxes`.
- `tree_value_axis.rs`: `sqrt` uses the linear floor.
- `tree_stacked.rs`: `RadiusScale` takes its floor from `default_floor`. Per-tip
  stacked rings use a constant outer size with no overlap. Fixed and max-tip
  totals use the 1% floor.
- `tree_bars.rs`: dot tracks draw no axis, so no gridlines or tick labels.
- `tree_polar.rs` and `tree_ring.rs`: label space uses `draws_axis`, so radial
  stacked bar and value-track ticks reserve space too.
- `tree_stacked.rs`: `add_size_legend` adds a size legend for pie, donut, and dot
  tracks with a fixed or max-tip total. It uses three sample totals and no axis.
- Phase 19 doc and `mod.rs` doc string updated for items 6, 7, and 10.

Open points:

- PerTip rings ignore the track `scale`, so log and sqrt do not apply within a tip.
- Verified with `cargo test -p genomehubs-query --lib report::` (594 passed),
  `cargo clippy -p genomehubs-query --all-targets -- -D warnings`, and
  `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api --bin genomehubs-api report`
  (133 passed). Dev-site and `verify_code.sh` were waived for this round.
