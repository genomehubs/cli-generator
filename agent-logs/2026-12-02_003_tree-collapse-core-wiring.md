---
date: 2026-12-02
agent: GitHub Copilot
model: unspecified
task: Refine phase 20 tree collapsing; add tree_threshold parsing, track_total_hits fix, and collapse wiring in run_tree_report
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/validation.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Refined the phase 20 plan for automatic clade collapsing in tree reports, with
scatter and map to follow. The user confirmed the design decisions. This step
implemented the core pieces: the `track_total_hits` fix in `find_tree_lca`,
`tree_threshold` parsing and validation, and collapse wiring in
`run_tree_report`. The planner `plan_collapse` was already in place. Its target
budgeting was changed to match the confirmed decision.

## Key decisions

- **Collapse is on by default:** when `tree_threshold` is unset, the server uses
  a fixed fallback of 400 leaves (`DEFAULT_TREE_LEAF_TARGET`). User-confirmed.
  - **Alternative considered:** off by default. Rejected because the user wants
    a usable full-tree output without options.
  - **Alternative considered:** height-based default (`round(height_px / 8)`).
    Deferred because the API does not receive a height yet.
- **Targets are budgeted like any clade:** an ancestor of a target reserves
  `path_fanout` slots for the target's children. User-confirmed as "respect_budget".
- **`MAX_TREE_NODES` stays a hard server limit:** `tree_threshold` is a user
  target clamped to that limit.
- **Collapse runs after depths and value axes:** both are computed on the full
  tree, so collapsing does not change their range.
- **Hit totals use `track_total_hits: true`:** without it ES caps totals at
  10 000, which broke the tree size check in `find_tree_lca`.
- **Collapsed output shape:** drawn taxon tips gain `collapsed`,
  `directDescendantCount` and `speciesCount`. Hidden children are returned as
  `collapsedGroups` entries (`parentId`, `directDescendantCount`, `speciesCount`).

## Interaction log

| Turn | Role  | Summary                                                                                        |
| ---- | ----- | ---------------------------------------------------------------------------------------------- |
| 1    | User  | Asked for a refined plan for collapsing in tree, scatter and map, with polytomy handling       |
| 2    | Agent | Asked structured design questions                                                              |
| 3    | User  | Confirmed the design; scatter collapse is an extra key; leaf target from `tree_threshold`     |
| 4    | User  | Reordered work so tree comes before PhyloPic; skipped the stress test                          |
| 5    | Agent | Checked `lineage.node_depth` against live v3 and measured polytomies                           |
| 6    | User  | Confirmed MAX_TREE_NODES as a hard limit, per-branch depth, start with the core function       |
| 7    | User  | Asked for `track_total_hits: true` to fix the 10 000 cap                                       |
| 8    | User  | Chose "respect_budget" for target clades                                                       |
| 9    | User  | Asked for `tree_threshold` parsing and `run_tree_report` wiring                                |
| 10   | User  | Said the verification script is SDK-parity and not relevant to this phase                      |
| 11   | Agent | Ran targeted fmt, clippy and tests for both crates instead                                     |
| 12   | User  | Chose collapse on by default; fallback of 400 leaves; no height parameter yet                  |
| 13   | User  | Asked for this agent log, then the next step                                                   |

## Changes made

- `report_types.rs`: `track_total_hits` in `find_tree_lca`. Collapse step in
  `run_tree_report` (after depths and value axes). Helpers `tree_leaf_target`,
  `collapse_tree_nodes`, `collapse_node_from_json`. `collapsedGroups` in the
  response. Unit tests for the leaf target clamp, the default, and the collapse
  adapter.
- `report/mod.rs`: `treeThreshold` to `tree_threshold` URL mapping, and the
  `report_yaml_from_url_tree_threshold` test.
- `validation.rs`: `tree_threshold` must be greater than 0.
- `phase-20-large-result-orchestration.md`: 20.9 and Decisions updated for
  parsing, default-on behaviour, the fallback, and the 100k limit.

`tree_collapse.rs` (the planner) was committed earlier in `1b700f1`. Its
target-budgeting change is in that commit.

Verified with `cargo fmt --check`, clippy `-D warnings` on `genomehubs-query`
and `genomehubs-api`, and the full `genomehubs-query` and `genomehubs-api` test
suites. `scripts/verify_code.sh` was not run because its SDK parity checks are
deferred in this phase.

## Notes / warnings

- **Default output changes:** any tree under 100 000 hits now collapses to 400
  leaves by default. Renderers do not yet draw collapsed tips, so large-tree
  display will differ until they do.
## Live validation

Run against the local `genomehubs-api` (port 3000) using the local ES with real
GOAT data. `POST /api/v3/report` with YAML `query`, `params` and `report`.
Mammalia (taxon 40674):

- **LCA present:** the LCA is in `treeNodes` in every run. The planner error
  path was not triggered.
- **Order rank, threshold 50 or unset:** 40 nodes, no collapse (under the
  target).
- **Order rank, threshold 8:** 12 nodes, 8 tips, 6 collapsed. No dangling
  child references. Species counts are conserved: the root count of 29 equals
  the sum of tip `speciesCount`.
- **Species rank, default (400):** 423 nodes, 399 tips, 389 collapsed, one
  group. Root count 12 583 = tip sum 12 380 + group `speciesCount` 203, so
  totals reconcile when `collapsedGroups` is included.

Finding: `collapsedGroups` entries carry species that are not in `treeNodes`.
The renderer must add them when it shows totals.

Local API stopped after validation.

## Notes / warnings

- **Default output changes:** any tree under 100 000 hits now collapses to 400
  leaves by default. Renderers do not yet draw collapsed tips, so large-tree
  display will differ until they do.
- **LCA assumption:** confirmed for the Mammalia cases above, not exhaustively.
  The planner still returns an error if the LCA is missing.
- **Full taxonomy unsupported:** the 2M-species tree still exceeds the 100 000
  limit. It needs the server-side per-branch aggregations.
- **Deferred:** height-based default (`round(height_px / 8)`), collapsed wedge
  rendering in `tree_rect.rs` and `tree_polar.rs`, scatter collapse, and map
  collapse.
