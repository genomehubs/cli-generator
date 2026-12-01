---
date: 2026-11-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 3 - compound count_filter with AND, and count_filter on stacked fields
files_changed:
  - crates/genomehubs-query/src/query/mod.rs
  - crates/genomehubs-api/src/report/filter_expr.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

Completes item 3 of `docs/planning/phases/phase-19-tree-display-polish.md`
(compound `count_filter`). A `count_filter` can now join conditions with `AND`,
for example `long_list=DTOL AND assembly_level=chromosome`. `OR` is rejected.
`count_filter` also works on each field of a stacked track.

## Key decisions

- **Decision:** Parsing of the `AND` split lives in `genomehubs-query`
  (`parse_attribute_conjunction`), as the phase doc requires. Elasticsearch
  compilation stays in `genomehubs-api` (`attribute_conjunction_to_es_query`),
  because the ES clause builders are there.
- **Decision:** The split is case-insensitive. The keyword is matched on an
  ASCII-uppercased copy of the string. `to_ascii_uppercase` keeps byte length, so
  indices from the copy are valid on the original string.
- **Decision:** `OR` is rejected with an explicit error, not parsed. The phase
  doc puts `OR` out of scope.
- **Decision:** A leading or trailing `AND` is an error, so an empty condition
  never reaches the ES compiler.
- **Decision:** One condition compiles to its own clause. Several conditions
  compile to `{"bool": {"must": [...]}}`.
- **Decision:** A stacked track accepts `count_filter` on each field object,
  not on the track. A `count_filter` on the track is an error that points to
  the fields. The stacked parser already ignores unknown keys, so no change was
  needed in `tree_stacked.rs`.
- **Decision:** Count bands are keyed by field name. A field used by more than
  one track, including a stacked field and a value track, is rejected. The
  existing node-value copy (`insert_descendant_count_fields`) then fills stacked
  fields the same way as value fields.

## Interaction log

| Turn | Role  | Summary                                                                                                  |
| ---- | ----- | -------------------------------------------------------------------------------------------------------- |
| 1    | User  | Asked for the theme to go in the agent log, then phase-19 item 3, and stacked-band support               |
| 2    | Agent | Added `parse_attribute_conjunction` and three tests in `query/mod.rs`                                    |
| 3    | Agent | Added `attribute_conjunction_to_es_query` and two tests in `filter_expr.rs`                              |
| 4    | Agent | Split count-band parsing into `parse_track_count_bands`, `parse_stacked_count_bands`, `parse_count_band` |
| 5    | Agent | Replaced the outdated multiple-conditions test; added AND, OR, stacked, and duplicate-field tests        |
| 6    | Agent | Ran fmt, clippy, and both test suites; fixed nothing further (all passed)                                |
| 7    | Agent | Ran clippy on `genomehubs-api`; updated the phase-19 item 3 status                                       |
| 8    | Agent | Wrote this log                                                                                           |

## Changes made

- `query/mod.rs`:
  - `parse_attribute_conjunction(expr)`: rejects `OR`, a leading `AND `, and a
    trailing ` AND`. It splits on `AND` and parses each part with
    `parse_attribute_expression`.
  - `parse_attribute_expression` is unchanged in behaviour. It still rejects
    `AND`, and its doc points to the conjunction parser.
  - Tests: `conjunction_splits_conditions_on_and`,
    `conjunction_keeps_a_single_condition`,
    `conjunction_rejects_or_and_missing_conditions`.
- `filter_expr.rs`:
  - `attribute_conjunction_to_es_query(expressions, cache)`: returns the single
    clause for one condition, or `bool.must` for several.
  - Tests: `conjunction_clause_combines_conditions_with_must`,
    `conjunction_clause_of_one_condition_is_not_wrapped`.
- `report_types.rs`:
  - `parse_count_bands` loops over tracks through `parse_track_count_bands`.
  - `parse_track_count_bands`: `value` tracks go to `parse_count_band`; `stacked`
    tracks go to `parse_stacked_count_bands`; other kinds with `count_filter` are
    an error.
  - `parse_stacked_count_bands`: rejects `count_filter` on the track, then parses
    each field object.
  - `parse_count_band`: uses `parse_attribute_conjunction` and
    `attribute_conjunction_to_es_query`.
  - Tests: `parse_count_bands_joins_conditions_with_and` (replaces the outdated
    "rejects multiple conditions" test), `parse_count_bands_rejects_or`,
    `parse_count_bands_reads_stacked_field_filters`,
    `parse_count_bands_rejects_count_filter_on_stacked_track`,
    `parse_count_bands_rejects_field_reused_across_stacked_and_value_tracks`.
- `docs/planning/phases/phase-19-tree-display-polish.md`: item 3 status note.

## Verification

- `cargo fmt --all`: exit 0.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: exit 0.
- `cargo test -p genomehubs-query`: 888 passed in the unit tests, with the other
  test targets passing (9 passed, 2 ignored in one target; 0 failed in all).
- `CARGO_TARGET_DIR=target/api cargo clippy -p genomehubs-api --all-targets -- -D warnings`:
  exit 0.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`: 215 unit tests
  passed, plus the other targets, 0 failed.
- The 11 `parse_count_bands` tests and the 2 `conjunction_clause` tests were
  run by name and passed.

## Notes / warnings

- Rendered end to end. `examples/report/tree-query-leps.json` has stacked fields
  with `count_filter`. The render through `plot_to_spec` and
  `scripts/spec_to_image.py` exited 0 and shows the Sequenced and Psyche Target
  bands in separate colours.
- The API route in `crates/genomehubs-api/src/routes/report.rs` is not changed
  by this work.
- Nothing is committed or pushed.
- `docs/planning/phases/phase-20-large-result-orchestration.md` has an unrelated
  modification. It is not part of this change and must not be committed with it.
