---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Redraw collapsed tip wedges as deep wedges from parent node to tip, fix width bug, and lengthen API timeout
files_changed:
  - crates/genomehubs-query/src/report/tree_wedge.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - src/core/runtime_query.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Follow-up to the wedge rendering step (2026-12-03_004). Test renders showed
three problems: wedge width was constant, the 30 s API timeout blocked larger
trees, and wedges sat in the label band. This step fixes each of them.

## Key decisions

- **Deep wedges:** each collapsed clade's final tip branch is drawn from its
  parent node to the tip. Labels stay at the tip and no longer reserve label
  space for wedges. Rect uses `rect_wedge_rows` with the apex at the parent x.
  Polar uses `polar_wedge_path`, a tapered wedge from the parent radius to the
  tip radius.
- **Width reference:** the reference is the median of positive match counts
  (`reference_count`), not the mean of expanded tips. Collapsed weights are
  clamped to `[1, max]`. The previous mean gave a ratio of 1 for all-collapsed
  trees.
- **Dynamic cap floor:** `dynamic_max_multiple` has a floor of
  `DYNAMIC_MAX_FLOOR` (4.0), so wedges stay visible on crowded trees.
- **Timeout:** `api_client()` in `src/core/runtime_query.rs` sets the request
  timeout from `GENOMEHUBS_API_TIMEOUT_SECS`, defaulting to 300 s (was 30 s).

## Verification

- `cargo test -p genomehubs-query wedge`: 16 pass, including
  `collapsed_tip_gets_wedge_and_label_clears_it` (rewritten for the new
  geometry) and `polar_wedge_path_apex_on_axis_and_arc_at_base`.
- `cargo test -p genomehubs-query tree`: 481 pass.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo build` (CLI) and `CARGO_TARGET_DIR=target/api cargo build -p genomehubs-api`: build.
- Live circular render of `examples/report/tree-query-2v2c.json`: collapsed
  tips draw tapered wedges from the parent node to the tip, with varying widths.

## Open points

- Polar layouts still do not fill the canvas. The outer band stops well short
  of the plot edge. `outer_radius` in `tree_polar.rs` and the band reservation
  in `size_polar_layout` are not yet diagnosed.
- Ring layout has no collapsed-clade indicator and its outer segment is not
  widened. This needs a design decision.
- The rect inset change (`(i + 0.5) / n` leaf spacing) is not yet approved by
  the user.
- The Eukaryota → genus timing (about 6 minutes against 28–30 s earlier) is not
  yet explained.
