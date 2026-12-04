---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Fix circ wedge origin, make collapsed category bars fill the wedge slot, add category display dot and collapsed_values (range|mode)
files_changed:
  - crates/genomehubs-query/src/report/tree_bar_track.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_dot.rs
  - crates/genomehubs-query/src/report/tree_track.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_wedge.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-api/src/report/tree_collapsed.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

The user reviewed a live render of tree reports and asked for four fixes. Circular wedges
originated at the radial origin instead of the ring. Collapsed category bars and arcs were
sized like single tips. Categories needed a `display: dot` option and a `collapsed_values`
option. The API now reports whether a collapsed tip's children disagree on a category
(`catMixed`), and the renderer draws mixed tips as an open grey outline or ring under
`range`.

## Key decisions

- **Decision:** Arc connectors start on the ring at the leaf angle (`arm_start`). Ray connectors keep the parent point, so radial output is unchanged.
  **Alternative considered:** Moving the whole wedge to the leaf, which would have changed radial layout as well.
- **Decision:** `collapsed_values` on category tracks is `range` (default) or `mode`, set per track.
  **Alternative considered:** A report-level `collapsed_category_mode`. Removed because the user asked for per-track control.
- **Decision:** The API writes only the dominant label into `cat`, plus `catMixed`. The renderer chooses between colour and outline.
  **Alternative considered:** The API choosing the outcome. Rejected, because the display choice belongs to the track.
- **Decision:** Collapsed category bars fill the full wedge slot (`slot_band`). Dots keep the single-tip size (`max_radius_px`).
  **Alternative considered:** Scaling dots with the wedge. Rejected, because dots would then be larger than single tips.

## Interaction log

| Turn | Role  | Summary                                                                |
| ---- | ----- | ---------------------------------------------------------------------- |
| 1    | User  | Reported circ wedges originate at the radial origin; asked for fixes   |
| 2    | Agent | Fixed the apex in `polar_wedge_rows` (`WedgeInputs`, `arm_start`)      |
| 3    | User  | Asked for category bar full width, category dot, and collapsed_values  |
| 4    | Agent | Implemented API `CategorySummary` and renderer track options           |
| 5    | User  | Confirmed the design: per-track `range`/`mode`, outline for mixed tips |

## Changes made

- `tree_polar.rs`: circ wedge apex on the ring; `WedgeInputs` struct.
- `tree_bar_track.rs`: `CategoryCellDisplay` (bar|dot), `CategoryCollapsed` (range|mode), `category_cell` returns colour and an `outlined` flag, open outline layer `categoryTrack{n}Open`.
- `tree_bars.rs`: `ValueBand::outline_path` for closed outline rectangles or sectors.
- `tree_dot.rs`: `ring_mark` for a grey ring on mixed dots.
- `tree_layout.rs`, `mod.rs`: `collapsed_values` parsing and docs.
- API `tree_collapsed.rs`: `CategorySummary { value, mixed }`; `CategoryMode` removed.
- API `report_types.rs`: `set_collapsed_summary` writes `cat`, `catLabels`, and `catMixed`.

## Notes / warnings

- Tests: `cargo test -p genomehubs-query report::tree` (474 passed); `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api report::` (144 passed). Clippy is clean for both crates.
- The live render of circ wedges and categories has not yet been confirmed by the user.
- Open: the mixed outline is drawn on tip tracks only. The axis `cat` path does not draw it.
- Radial wedge alignment is deferred by user request.
