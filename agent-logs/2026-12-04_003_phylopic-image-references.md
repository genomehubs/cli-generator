---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Store PhyloPic images as URL references in tree specs and fetch SVG markup at render time
files_changed:
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-api/src/report/tree_phylopic.rs
  - src/bin/plot_to_spec.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Tree specs from the API embedded each rotating silhouette's SVG markup, about 1.5 MB for 47
images, and the Vega output then embedded it again as data URIs. This change keeps only the
image URL in the API response. The renderer fetches the markup from that URL when it draws a
rotating track. This is slice 1 of plan section 20.10.

## Key decisions

- **API keeps the check, drops the payload.** `probe_image` still requires a readable SVG for
  rotating tracks, so hits and misses are unchanged. The markup is not stored on the node.
- **Core stays network-free.** `fill_svg_markup` takes a fetch closure. The
  `plot_spec_to_render_json_with_markup` wrapper applies it only when `tree_phylopic_rotates`
  is true, and otherwise renders the input unchanged.
- **Network lives in the CLI bin.** `plot_to_spec` builds one blocking client with a 20 s
  timeout. It fetches only `.svg` URLs. A failed fetch is logged to stderr and the image is
  drawn upright.
- **Known trade-off.** A rotated image is fetched twice: once in the API to validate it, and
  once at render time. Caching markup on the `/phylopic` side belongs to slice 3.

## Verification

- `cargo test -p genomehubs-query report::` passes (636 tests), including
  `fill_svg_markup_fetches_each_url_once_and_leaves_failures_upright` and
  `rotating_phylopic_markup_fetched_at_render_matches_inline_markup`. The second checks that
  a spec with URL references renders the same output as one with inline markup.
- `cargo test -p genomehubs-api report::` passes (144 tests).
- `cargo clippy -D warnings` is clean for both crates. `plot_to_spec` builds.
- Piping a rotating spec with an unreachable SVG URL logs the failure and still produces the
  Vega spec.
- Pending: live render of `examples/report/tree-query-phyla.json` against the API, compared
  with the previous output and timing.
