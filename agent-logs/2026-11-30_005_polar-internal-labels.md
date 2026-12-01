---
date: 2026-11-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Show internal node labels on circ and radial tree layouts, matching the ring layout
files_changed:
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

The user asked for internal node labels on rect, circ, and radial trees, as in
the ring layout, which names internal nodes such as "Canidae". Rect labels were
already working after the stale API process was restarted. This session added
labels to the circ and radial layouts, removed the circ error guard, and
recorded step 4 status in the phase-19 plan.

## Key decisions

- **Decision:** Place each polar label along its own arm, from the parent ring to the node. The text is truncated to the arm length minus `2 * LABEL_OFFSET_PX`.
- **Alternative considered:** Place labels at the arc midpoint. This was rejected because arcs can be short and labels would overlap the tips.
- **Decision:** Reuse `insert_internal_labels`, `tip_label`, and `LABEL_OFFSET_PX` from `tree_rect.rs`, so the layouts share one label path.

## Interaction log

| Turn | Role  | Summary                                                                                   |
| ---- | ----- | ----------------------------------------------------------------------------------------- |
| 1    | User  | Asked for internal labels on rect, circ, and radial                                       |
| 2    | Agent | Added polar label rows, removed the circ guard, and added tests                           |
| 3    | Agent | Rebuilt and restarted the API, then rendered all three layouts                            |
| 4    | Agent | Found circ and radial inputs had `internal_labels` unset; re-rendered                     |
| 5    | User  | Asked for independent internal font size, right-aligned labels, and an untruncated option |
| 6    | Agent | Added `internal_font_size` and `internal_full_names`, right-aligned labels, and tests     |

## Changes made

- `tree_polar.rs`: added `polar_internal_label_rows`, `arm_start`, and `arm_label_row`. `polar_tree_vega` now inserts the labels for circ and radial. Four tests were added.
- `tree_rect.rs`: `insert_internal_labels`, `tip_label`, and `LABEL_OFFSET_PX` are now `pub(super)` so the polar module can reuse them.
- `mod.rs` and `display.rs`: removed the circ rejection and updated the docs to cover rect, circ, and radial.
- `docs/planning/phases/phase-19-tree-display-polish.md`: added a step 4 status line.

Verification: `cargo fmt --all`, `cargo clippy -p genomehubs-query --all-targets -- -D warnings`, and `cargo test -p genomehubs-query` (906 passed).

## Follow-up: label options

- **Decision:** Internal labels are right-aligned by default. On rect, the text ends at `node.x - LABEL_OFFSET_PX`. On polar layouts, the text ends at the node, and the upright half uses a flipped orientation so text reads outward.
- **Decision:** `internal_font_size` (optional) sets the internal label size independently of the tip size. When unset, it follows the tip size scaled by `text_scale`.
- **Decision:** `internal_full_names` (default off) skips truncation, so names may overhang their arm. The default still truncates to fit.
- `tree_layout.rs`: `parse_internal_labels` is replaced by `parse_bool_option`. Added `internal_font_px`.
- `display.rs` and `mod.rs`: parse and document the two new `display.tree` keys.

Verification: `cargo fmt --all`, clippy clean, `cargo test -p genomehubs-query` (910 passed). A rect render of the leps fixture with `internal_font_size: 14` and `internal_full_names: true` was checked visually.

## Notes / warnings

- The test fixture has one non-root internal node (Canidae), so only one label is expected. The root is skipped because it has no parent arm.
- The API must be restarted after `genomehubs-query` changes, or the report stage serves old code.
- `tree_vega_for` in tests bypasses the API, so tests do not catch stale-service problems.
- Step 4(d) (`--scale` in `scripts/spec_to_image.py`) is covered and confirmed by the user.
