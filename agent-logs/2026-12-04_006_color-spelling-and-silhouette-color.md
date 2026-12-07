---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Standardise `color` spelling and add colour and invert to the PhyloPic PNG endpoint
files_changed:
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-api/src/phylopic_raster.rs
  - crates/genomehubs-api/src/phylopic_client.rs
  - crates/genomehubs-api/src/routes/phylopic.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
  - crates/genomehubs-query/src/**, crates/genomehubs-api/src/**, src/core/config.rs,
    templates/**, python/cli_generator/query.py and .pyi, docs/planning/** (spelling rename)
---

## Task summary

The user asked for `color` (US spelling) to be standard across identifiers, output
keys, parameters and docs, with `colour` kept only as a legacy input alias. The user
also asked for the PhyloPic PNG to support a full coloured silhouette via a `color`
hex parameter, plus an on-demand inverted PNG. Inversion must touch only greyscale
paints.

## Key decisions

- **Spelling.** Renamed to `color` throughout in one slice. Species epithets
  (`versicolor`, `unicolor`), `CARGO_TERM_COLOR`, historical `agent-logs/`, and fixtures
  were left unchanged. Legacy `colour` config keys still parse. `tree_bar_track.rs`
  rejects a config that sets both.
- **Greyscale ramp for colour.** Greyscale paints map from the requested colour (level 0)
  to a paper colour (level 255). Paper is black for light inks and white for dark ones.
  Coloured paints are kept.
- **`invert` flag name.** Chosen for the dark-background query flag. Plan 20.11 had left
  this name open.
- **Cache key.** Rasters are keyed by `(taxon, size bucket, color[-inverted])`, so a
  colour change cannot serve a stale image.
- **Validation.** A bad `color` returns a JSON error before any fetch or render.
- **Scope.** Only the PNG endpoint takes `color` and `invert`. Tree rendering does not
  use them yet.

## Verification

- `cargo test -p genomehubs-query --lib tree_phylopic`: 50 passed.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api --no-fail-fast`: all suites
  pass. `phylopic` filter: 32 passed.
- `cargo clippy` with `-D warnings`: clean for both crates.
