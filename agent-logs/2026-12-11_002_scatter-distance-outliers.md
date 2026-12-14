---
date: 2026-12-11
agent: GitHub Copilot
model: unknown
task: Find scatter outliers at the plot edges by distance, not per-region quotas
files_changed:
  - crates/genomehubs-api/src/report/scatter_outliers.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Outliers were missing from the scatter plot. Two causes were found. Region bounds were in log10
bin space, but ES stores raw values, so the range filters matched nothing. The region quotas also
spread the budget evenly and missed the edges. Outlier search now uses one uncovered-bins filter
and four distance sorts.

## Key decisions

- **One filter for all uncovered occupied bins**, instead of one filter aggregation per region.
- **Four `top_hits` sorts**: lowest and highest on x, lowest and highest on y. Each returns
  `outlier_budget / 4` points, so the edges of the range are searched first.
- **Scale-aware bounds**: `raw_span` converts log10 and log2 bin edges to raw values before the ES
  range. Sqrt bins are already keyed by raw value, so they pass through unchanged.
- **Dedupe by taxon ID**, since one taxon can be an extreme on both axes.
- The quota and floor logic (`allocate_quotas`, `evenly_spaced`, `REGION_FLOOR`) is removed.

## Limitations

- Sqrt scale: bins are keyed in raw space but the planner treats them as scaled, so this is
  consistent but unverified against a live sqrt example.
- Not verified against a live API in this session. The running API on port 3000 is an older
  binary and needs a restart.

## Verification

- `cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api --bins`: 287 passed.
- `e2e_scatter_axis_type_permutations` fails. The user reported it as a pre-existing failure.
