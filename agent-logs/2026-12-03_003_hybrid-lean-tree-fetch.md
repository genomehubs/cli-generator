---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Add a hybrid tree fetch: a lean single lineage scan for small hit counts, and the batched planner above a configurable cut-off
files_changed:
  - crates/genomehubs-api/src/report/tree_fetch.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/main.rs
  - config/es_integration.toml
---

## Task summary

The batched top-down planner (see `2026-12-03_002`) still needs one set of requests
per tree depth. For large hit counts this is acceptable, but for small counts a
single pass over the matching documents is cheaper. This step adds a lean path
that pages the matching taxa once and builds the collapsed tree in memory. The
planner handles everything above a configurable cut-off.

## Measurements (Eukaryota 2759, family rank, 10 385 families)

- Planner: about 22–44 s (load dependent), 538 nodes, one collapsed group.
- Lean scan: about 9 s, transfer about 13 MB.
- Lean scan at genus (139 042 genera): about 303 s, 227 MB transfer. Too slow.
- Single scan of the full subtree under Eukaryota for genus counts (aggregation): 12.3 s.
  The index stores no descendant counts, so counts must come from the scan or the planner.
- Conclusion: transfer size dominates. A single scan is not a general fix, so the
  hybrid keeps small results on the lean path and large results on the planner.

## Key decisions

- **Lean scan:** `fetch_lean_tree` pages `base_query` sorted by `taxon_id` with
  `search_after` (`LEAN_PAGE = 10_000`) and reads only `taxon_id`, `parent` and
  `lineage.taxon_id`. It then calls the pure `plan_collapse` on the complete tree.
- **Cut-off:** `tree_lean_max_hits` in the ES config (default `20_000`,
  `DEFAULT_TREE_LEAN_MAX_HITS`). It is configurable because the balance between
  scan cost and request count may change once the index is in production.
  Setting it to `0` forces the planner, which is how the live comparison was run.
- **Routing:** `run_tree_report` uses the lean path when `total_hits <=
  tree_lean_max_hits` and the planner can run (`!collapse_monotypic` and no status
  filter). The `MAX_TREE_NODES` error now applies only when the planner cannot run.
  `FULL_FETCH_MAX_HITS` is removed.
- **Canonical casing:** `anc_` placeholder IDs are lowercase in `lineage.taxon_id`.
  The lean scan maps them case-insensitively to the first-seen canonical form.

## Bugs found and fixed

- `lean_nodes_from_paths` set `is_new` from node existence. A node created as a
  parent placeholder then never got its own child edge, so 2806 (105 families)
  was missing under 2763. It now tracks linked parents in a `HashSet`.
- `fetch_planned_tree` used `scope.root_id`; it now takes `root_id` directly.
- A stale binary was used for the first live comparison. `cargo test` does not
  rebuild `target/api/debug/genomehubs-api`, so `cargo build` is needed before live checks.

## Verification

- Live family comparison: the lean run and planner run match exactly. Node set,
  LCA, collapsed groups and totals are identical (538 nodes, one group, total 10 385).
- `cargo fmt --all` and `cargo clippy -p genomehubs-api --all-targets -- -D warnings` pass.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api --bins --lib`: 222 pass.
  Four new tests cover the lean node and scan helpers.
- Genus (above the cut-off) remains on the planner path by construction.
- SDK parity and `scripts/verify_code.sh` are deferred for this phase.
