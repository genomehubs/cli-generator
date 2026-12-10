---
date: 2026-12-10
agent: GitHub Copilot
model: unknown
task: Implement scatter auto-collapse into per-clade quantile bands and kites, with point shape and axis formats
files_changed:
  - crates/genomehubs-query/src/report/scatter_collapse.rs
  - crates/genomehubs-query/src/report/scatter_layers.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-api/src/report/scatter_collapsed.rs
  - crates/genomehubs-api/src/report/mod.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/routes/report.rs
  - annotated_examples/scatter-annotated.yaml
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Scatter reports above `scatter_threshold` now collapse points per clade (taxon, assembly or
sample index) into a quantile band (rangefinder) and a kite, instead of reverting to a bin
heatmap. Geometry and statistics live in Rust. The API returns per-group stats, and the Vega-Lite
builder layers the glyphs over the point layer. Outliers are deferred to a later phase.

## Key decisions

- **Outliers deferred.** Points outside the kite are not drawn, to keep this iteration simple.
- **Alternative considered:** random sampling for kites. Not chosen. The sample is the first 50
  points by `taxon_id`, which is cheap and deterministic.
- **`collapse_threshold` capped at 50.** Groups at or below the threshold are drawn from the
  50-point sample, so the sample must be complete for them.
- **Overflow default.** `scatter_overflow` is `collapse` during development. The final default
  will be chosen from performance measurements.
- **Category colouring unsupported for collapsed scatter** for now.

## Interaction log

| Turn | Role  | Summary                                                          |
| ---- | ----- | ---------------------------------------------------------------- |
| 1    | User  | Asked for scatter collapse into bands and kites                  |
| 2    | Agent | Asked design questions about the kite, threshold and rank        |
| 3    | User  | Confirmed defaults: quantile 2.5, threshold 10, kite in Rust     |
| 4    | User  | Asked to drop outliers for this iteration                        |
| 5    | Agent | Implemented geometry, API stats, layers and axis format fixes    |

## Changes made

- `scatter_collapse.rs`: bands, kite, outside checks, `kite_outline`, `groups_from_plan`.
- `scatter_glyphs.rs`: kite fill, slope lines and collapsed markers layered around the point layer.
  Replaces the earlier `scatter_layers.rs`. Point layer keeps the axis.
- `display.rs`: `ScatterOptions` gains `scatter_overflow`, `collapse_quantile`,
  `collapse_threshold`, `collapse_rank` and `point_shape`. Validation covers threshold and shape.
- `mod.rs` (query): layer wiring, and number formats on every layer's x and y encodings.
- API: group stats endpoint, collapsed attach in `report_types.rs`, and validation in `routes/report.rs`.

## Notes / warnings

- `collapse_rank` restricts grouping. It is rejected when finer than the query rank. Rank order is
  the hard-coded `RANK_ORDER` in `tree_fetch.rs`.
- Keyword categories fold through `cat_alias`. Mixed groups are grey under `range`. Kites take
  their group colour. Slope lines stay neutral grey.
- Options `slope_opacity`, `collapsed_min_size` and `collapsed_max_size` (px diameters) are
  validated in `display.rs`. The size legend shows points per group.
- The z-size channel, `point_size`/`max_point_size` scaling for raw points, outliers and the
  shared rainbow-arc legend are deferred.
- Kites on linear axes can be dense. Verified visually on a Mammalia genome_size vs assembly_span
  render.
- The `e2e_scatter_axis_type_permutations` test requires a running API on localhost:3000.
