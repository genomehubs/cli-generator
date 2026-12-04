---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Fix missing anc_ genera in planned tree fetch and rename species count to match count
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/report/tree_fetch.rs
  - crates/genomehubs-query/src/report/tree_collapse.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Continued phase 20 top-down tree fetching on Eukaryota (2759) at genus rank.
The planned run was missing 140 species from the root count. The cause was a
case mismatch on `anc_` ancestral placeholder IDs. The fix also corrects a count
overwrite bug, and renames `speciesCount` to a neutral `matchCount`, because
the count is taxa matching the base query and not always species.

## Key decisions

- **Case-insensitive count lookup:** `lineage.taxon_id` is normalised to
  lowercase in Elasticsearch, so bucket keys for `anc_` IDs come back as
  `anc_ectostroma` while the candidate ID is `anc_Ectostroma`. The lookup in
  `fetch_descendant_counts` now maps bucket keys back to the requested IDs
  case-insensitively.
  - **Alternative considered:** lowercase every ID. Rejected because the
    returned IDs and tip labels must keep their original case.
- **Count guard:** `compute_subtree_counts` runs only when there is no planned
  collapse. It had been overwriting planner counts, so collapsed tips showed
  `count: 0`.
- **Rename to `match_count` / `matchCount`:** agreed with the user. Applied to
  Rust fields, JSON keys (tips and `collapsedGroups`), and the plan doc.
  Tip-level `count` keeps its name.

## Changes made

- `report_types.rs`: count guard (`planned.is_none()`), case-insensitive bucket
  mapping in `fetch_descendant_counts`, `matchCount` JSON key, and the updated
  unit test assertions.
- `tree_fetch.rs`: `register_taxa` uses the `match_count` field, and debug
  output was removed.
- `tree_collapse.rs`: `match_count` on `CollapseNode`, `CollapsedTip`, and
  `CollapsePlan` group tips, with the test helpers updated.
- `phase-20-large-result-orchestration.md`: `speciesCount` and `species_count`
  references updated to `matchCount` and `match_count`.

## Verification

- `cargo fmt --all`: clean.
- `cargo clippy -p genomehubs-api --all-targets -D warnings`: clean.
- `cargo clippy -p genomehubs-query --all-targets -D warnings`: clean.
- `cargo test -p genomehubs-api`: 218 passed.
- `cargo test -p genomehubs-query`: all suites passed.
- Live check, Eukaryota genus, threshold 400, local API on port 3000:
  - 24.9 s, 488 drawn nodes, 0 collapsed groups.
  - Leaf sum 139 042 equals the root count 139 042, so the 140-species gap is
    closed.
  - The 536 nodes and 1 group from the earlier run became 488 and 0. This is
    expected. The `anc_` genera now register as nodes, so the planner draws
    them instead of folding them into a group.

`scripts/verify_code.sh` was not run because its SDK parity checks are deferred
in this phase.

## Interaction log

| Turn | Role  | Summary                                                                             |
| ---- | ----- | ----------------------------------------------------------------------------------- |
| 1    | User  | Asked to compare family timings and fix the timing bug first                         |
| 2    | User  | Asked to prioritise closing the missing 140 species                                  |
| 3    | User  | Agreed to rename `speciesCount` to a neutral match count                             |
| 4    | Agent | Traced the gap to lowercase `anc_` keys and fixed the lookup                         |
| 5    | Agent | Applied the rename, ran checks, and reran the Eukaryota genus conservation check     |

## Notes / warnings

- **Check-script key:** the local `/tmp` conservation script still read
  `speciesCount` and reported a sum of 140. It now reads `matchCount` and
  reports 139 042. The API was correct throughout.
- **Round trips:** wall time is dominated by sequential round trips, not by the
  count chunk size. Reducing round trips in the planned path is the next
  performance step.
- **Unverified:** the small Arachnida and Diptera gaps from the earlier check
  have not been rechecked after the case fix.
- **Deferred:** SDK parity, scatter and map collapse, and PhyloPic decorations.
