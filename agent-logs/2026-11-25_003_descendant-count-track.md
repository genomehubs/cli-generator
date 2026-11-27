---
date: 2026-11-25
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Draw per-tip descendant counts (count_rank) through a value track
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
  - examples/report/tree.json
---

## Task summary

The user asked whether tree tips can show a count of species (or another child rank). The existing `count_rank` config produced a `descendant_count` node field, but no render path drew it. The user chose raw, unfiltered counts with `count_rank: species`, and asked for the wiring.

## Key decisions

- **Decision:** the count is drawn as a normal value track with `field: descendant_count`. No new track kind.
- **Decision:** `descendant_count` is copied into each node's `fields` after status is computed. Status is computed first so that count-only nodes keep `status` 0 when there is no status filter.
- **Decision:** the field is typed as numeric. Inference would return keyword and give an ordinal scale, which the tree value axis rejects.
- **Alternative considered:** a track that references `descendant_count` without `count_rank` is silently ignored. Rejected: the request returns an error.

## Interaction log

| Turn | Role  | Summary                                                       |
| ---- | ----- | ------------------------------------------------------------- |
| 1    | User  | Asked for a per-tip species count                             |
| 2    | Agent | Explained `count_rank` counts are unfiltered and not drawn    |
| 3    | User  | Chose raw counts with `count_rank: species`, asked for wiring |
| 4    | Agent | Added the value-track wiring, the config default, and tests   |

## Changes made

- `report_types.rs`: `DESCENDANT_COUNT_FIELD`, `tracks_use_descendant_count`, `apply_tree_status`, `insert_descendant_count_fields`. Status is applied before injection. The final node loop is now a plain collect. `resolve_tree_field_specs` types the count as numeric. A track that uses `descendant_count` with no `count_rank` returns an error.
- `examples/report/tree.json`: added `"count_rank": "species"`.
- Tests: field injection, skipping nodes without a count, count-only status, and track detection.

## Verification

- `cargo fmt --all` and `cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-api --bins`: 191 passed.
- End-to-end POST of a temporary copy of `tree-query-2v2c.json` with a `descendant_count` value track: the spec includes `valueAxes/descendant_count` and track 6. Canidae 63, Canis 28, Vulpes 14. The user's query file was not modified.

## Notes / warnings

- Counts are index-wide. They ignore the query filters and `base_query`.
- Tree tips here are below species (subspecies and strains), so most tip counts are 1. Counts are informative on internal nodes and on tips at genus rank.
- The value axis domain is computed from the drawn tips, so it is [1, 2] for this tree.
