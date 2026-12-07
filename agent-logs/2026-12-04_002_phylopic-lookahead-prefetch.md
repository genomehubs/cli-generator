---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Speed up PhyloPic probing in tree reports by prefetching planner candidates concurrently
files_changed:
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-api/src/report/tree_phylopic.rs
  - crates/genomehubs-api/Cargo.toml
  - Cargo.lock
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Tree reports with a `phylopic` track probed PhyloPic one taxon at a time. Each probe is a
round-trip (ES lookup, NCBI, name search, GBIF, and SVG download for rotated tracks), so the
stage scaled with the number of probed taxa. This change probes the planner's next candidate
together with the candidates it is likely to need soon.

## Key decisions

- **Planner unchanged in outcome.** `PhylopicSlotPlan::lookahead(count)` only lists candidates.
  The planner still decides from recorded results in order, so the chosen images match a
  sequential run. A core test compares a prefetching simulation with sequential probing.
- **Per-taxon result cache.** `attach_tree_phylopics` stores each result, including misses, so a
  taxon is looked up at most once per request.
- **Bounded window.** `PREFETCH_WINDOW = 8` limits the extra PhyloPic and ES requests for
  candidates that are never chosen.
- **`futures-util` as a direct dependency.** It was already in `Cargo.lock` through axum and
  reqwest, so no new crate is added. It provides `join_all`.

## Verification

- `cargo test -p genomehubs-query report::tree_phylopic`: 40 passed.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `CARGO_TARGET_DIR=target/api cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api report::`: 144 passed.

Live timing on the phyla render is not yet measured.

## Open questions

- Acceptable PhyloPic request volume and whether the window should be tuned.
- Whether ES taxon-info fetches should also be batched.
