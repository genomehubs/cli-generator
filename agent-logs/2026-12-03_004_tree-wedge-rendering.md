---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Render collapsed tree tips as scaled wedges in rect, ring and polar tree layouts
files_changed:
  - crates/genomehubs-query/src/report/tree_wedge.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_ring.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/tree_theme.rs
  - crates/genomehubs-query/src/report/mod.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Collapsed clades in a tree report are single tips with a `matchCount`. They
need a visible wedge whose size reflects how many species they hide, while
expanded tips keep their normal width. This step adds that rendering to all
three tree layouts (rect, ring, polar). Options are parsed in the Rust core.

## Key decisions

- **Wedge scale:** `wedge_scale` is `sqrt` (default), `linear` or `log10`,
  applied to the ratio of a collapsed tip's `matchCount` to the mean expanded
  tip's `matchCount`. The default is a choice made here and has not been
  confirmed with the user.
- **Wedge cap:** `wedge_max_multiple` caps a wedge at this multiple of an
  expanded tip's width. When unset, the cap is dynamic:
  `(slots - expanded) / (2 * collapsed)`, where `slots` is the available span
  divided by the tip font size.
- **Inset layout:** leaves are spaced by their weights (`leaf_positions` in
  `tree_wedge.rs`). Each leaf takes a slot as wide as its weight, so adjacent
  slots tile exactly. Uniform trees move from `i / (n - 1)` to `(i + 0.5) / n`,
  so the end leaves move half a row inward. This changes existing rect output.
- **Ring:** no inset. Cumulative weights set the arc lengths, so the arc is the
  wedge. Uniform weights reproduce the previous integer spans.
- **Polar:** annular sectors (`polar_sector_path`) from the tip radius outward,
  using the same angular half-width as the leaf slot.

## Verification

- `cargo test -p genomehubs-query`: 963 unit tests pass. New tests include
  `collapsed_tip_gets_wedge_and_label_clears_it` (rect),
  `heavier_leaf_takes_a_proportionally_wider_arc` (ring),
  `heavier_leaf_spaces_its_neighbours_proportionally` (polar), and
  `polar_sector_path_zero_width_collapses_to_radial_segment`.
- `cargo clippy -p genomehubs-query -p genomehubs-api --all-targets -- -D warnings`: clean.
- Live circular render, Eukaryota (2759) → genus, `tree_threshold` 150, one
  value band and one category band: 204 nodes, 149 collapsed. Collapsed tips
  draw sector wedges, and expanded tips keep their width.
- Live rect render, Lepidoptera (7088) → genus: collapsed tips draw wedges and
  their labels sit after the wedge. The band tracks render.

## Open points

- Eukaryota → genus with `tree_threshold` 150 took about 6 minutes end to end.
  The earlier planner run at the default threshold took about 28–30 s. The cause
  is not yet known.
- The collapsed-clade band recount (counting only species under presented
  genera) is deferred. It is documented as a known gap in phase 20.9.
- In the circular render, labels for adjacent collapsed tips overlap in
  crowded arcs. This comes from the existing label layout.
