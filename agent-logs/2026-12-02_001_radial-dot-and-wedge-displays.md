---
date: 2026-12-02
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Add shared radial dot and wedge scale; add display dot for value, stacked, and binary tracks; diagnose cargo slowdown
files_changed:
  - crates/genomehubs-query/src/report/tree_dot.rs
  - crates/genomehubs-query/src/report/tree_stacked.rs
  - crates/genomehubs-query/src/report/tree_track.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/mod.rs
  - docs/planning/phases/phase-19-tree-display-polish.md
  - .vscode/settings.json
---

## Task summary

Phase 19 items 6 and 7 were implemented together because they share a radial
scale. Item 6 adds `display` to stacked tracks (`bar`, `pie`, `donut`, `dot`).
Item 7 adds `display: dot` to value tracks. The binary track also gained
`display` (`cell`, `dot`). The shared radial code lives in `tree_dot.rs`. A
deferred design item (item 11, partial binary tracks) was recorded in the phase
doc, not built. Along the way, cargo runs were slow, so the session also
diagnosed and fixed the cause.

## Key decisions

- **Decision:** One radius scale for all radial dots and wedges, `radius = max * sqrt(fraction)`. Dot area is then proportional to value.
- **Alternative considered:** Linear radius. Rejected because the area grows too fast and misleads.
- **Decision:** Stacked `total` (fixed denominator) and `max_total` (largest tip sum) are mutually exclusive. Setting both is an error.
- **Decision:** No axis is drawn for stacked pie, donut, or dot displays, or on radial bands.
- **Decision:** Partial binary tracks (outline from one filter, fill from a second) are deferred to item 11 as a separate design item.
- **Decision:** `.vscode/settings.json` sets `rust-analyzer.cargo.targetDir` to `target/rust-analyzer`, so rust-analyzer's clippy-on-save stops blocking terminal cargo on the shared build lock.

## Interaction log

| Turn | Role  | Summary                                                                                        |
| ---- | ----- | ---------------------------------------------------------------------------------------------- |
| 1    | User  | Requested items 6 and 7 with shared radial scaling, plus binary and stacked dot displays       |
| 2    | User  | Requested a note for a future partial-binary design, as a separate item                        |
| 3    | User  | Reported cargo lock waits and stalls; asked for the cause                                      |
| 4    | Agent | Diagnosed swap pressure, rust-analyzer clippy-on-save sharing the lock, and a 37 GB target dir |
| 5    | User  | Approved targetDir setting, incremental prune, and a timed test run with captured output       |
| 6    | Agent | Implemented the display options, fixed `dot_radius_uses_the_fixed_total`, and ran the tests    |
| 7    | User  | Deferred test auditing; asked to finish the feature work and report slowdown causes            |
| 8    | Agent | Updated the phase doc, re-ran fmt and clippy, restarted the API, and rendered the variants     |

## Changes made

- `tree_dot.rs` (new): shared radial dot and wedge geometry. `wedge_path` draws wedges over 180 degrees. Used by value, stacked, and binary dots.
- `tree_stacked.rs`: `StackedDisplay { Bar, Pie, Donut, Dot }`, `display` parsing, `total` and `max_total` (`StackedTotal::Fixed` / `MaxTip` / `PerTip`), and wedge and ring geometry. Test `dot_radius_uses_the_fixed_total` now checks both rings. The old test expected only the outer ring.
- `tree_track.rs`: `BinaryDisplay { Cell, Dot }`, default `Cell`, parsed from `display`.
- `tree_bars.rs`: `ValueDisplay::Dot` in the band fraction and dot branch.
- `tree_layout.rs`: `ValueDisplay` gains `Dot`.
- `mod.rs`: registers `pub mod tree_dot;`.
- `docs/planning/phases/phase-19-tree-display-polish.md`: status lines for items 6 and 7; new deferred item 11.
- `.vscode/settings.json`: `rust-analyzer.cargo.targetDir` (approved).

## Verification

- `cargo fmt --all -- --check`: clean.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 933 unit tests, 1 and 1 integration tests, and 9 doc-tests (2 ignored), all passing.
- Render (full API, report, plot_to_spec, spec_to_image pipeline, leps config with `--report-yaml examples/report/tree.json`):
  - Stacked `display: pie`: wedges render at each tip, scaled to `max_total`. Confirmed.
  - Stacked `display: dot` plus binary `display: dot`: binary dots render on the outer ring, and stacked dots render as small magenta marks at the tips. Confirmed.
  - Value `display: dot`: not exercised. The leps config has no standalone value track, so only unit tests cover it.
  - Donut: not rendered; it shares the `wedge_path` code with pie.

## Notes / warnings

- **Slowdown causes found:** memory pressure (swap near 3 of 4 GB at times, VS Code plugin about 1.5 GB), rust-analyzer clippy-on-save sharing the build lock with terminal cargo, and `target/` at about 37 GB. Fixes applied: targetDir setting, pruned `target/debug/incremental` (about 12 GB), and detached test runs with `CARGO_BUILD_JOBS=2`.
- **Stale API:** the API must be restarted after `genomehubs-query` changes. Earlier renders used an old process and were misleading.
- **Report config:** a combined `--query-yaml` must not mix report keys with query keys. The render uses a separate `--report-yaml examples/report/tree.json`.
- **Unsupported example:** `examples/report/tree-query.json` sets `"display": "arc"` on a binary track. The binary parser accepts only `cell` or `dot`, so that example fails to parse. Left for the user to correct.
- **Flag:** `tests/tmp_ybuckets_check.rs` looks like leftover scratch. Not deleted; needs user confirmation.
- **Possible network use:** some report modules reference HTTP URLs. Not confirmed as a cause of test slowness.
- **Deferred:** item 11 (partial binary tracks) is design only. Not started.
- Nothing committed or pushed.
