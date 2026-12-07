---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Move the plot spec builder into core and add a size-bucketed PNG option to /phylopic
files_changed:
  - crates/genomehubs-query/src/report/plot_builder.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/report/plot_spec.rs
  - crates/genomehubs-api/src/report/mod.rs
  - crates/genomehubs-api/src/routes/report.rs
  - crates/genomehubs-api/src/routes/report_batch.rs
  - crates/genomehubs-api/src/routes/phylopic.rs
  - crates/genomehubs-api/src/phylopic_client.rs
  - crates/genomehubs-api/src/phylopic_raster.rs
  - crates/genomehubs-api/src/report/tree_phylopic.rs
  - crates/genomehubs-api/src/main.rs
  - crates/genomehubs-api/Cargo.toml
  - Cargo.lock
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Slices 2 and 3 of plan section 20.10, combined into one code slice at the user's request.
The spec builder moves from the API into `genomehubs-query` so SDKs can build a spec
without an API call. `/phylopic` gains `format=png` with a size-bucketed raster cache.

## Key decisions

- **Pure move for the spec builder.** `build_plot_spec` and `build_arc_plot_spec_from_reports`
  moved to `genomehubs-query::report::plot_builder` with their tests. The routes call the
  core functions. PyO3 and WASM exposure is deferred, per the SDK sequencing decision.
- **`/phylopic` keeps JSON as the default.** The JSON record already carries `vector_url`,
  so `format` defaults to the record. Changing the default to SVG would break existing callers.
- **`resvg` for rasterising.** Pure Rust with no system dependencies. Approved by the user.
  The rasteriser runs under `spawn_blocking`.
- **Size buckets 64, 128, 256 and 512 px.** `size` rounds up to a bucket, clamped at 512.
  The default is 256.
- **Rasters are cached per `(taxon_id, bucket)`**, tagged with the PhyloPic build. A build
  change invalidates them, the same as the record cache.

## Verification

- `genomehubs-query` lib tests pass.
- `genomehubs-api` unit tests pass (234, including 3 raster and 1 raster cache test).
- `e2e_scatter_axis_types` fails only because it needs a live API on localhost:3000.
- Clippy `-D warnings` is clean for `genomehubs-api`.
- Not yet verified live: `/phylopic?format=png` against PhyloPic, and the tree render check.
