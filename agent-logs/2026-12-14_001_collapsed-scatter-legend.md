---
date: 2026-12-14
agent: GitHub Copilot
model: unknown
task: Fix collapsed scatter legends (size key values, top row placement, category legend)
files_changed:
  - crates/genomehubs-query/src/report/scatter_glyphs.rs
  - crates/genomehubs-query/src/report/mod.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

The collapsed scatter size legend showed a 0 key and many automatic steps. The category legend
was missing for collapsed scatter. Glyph colour encodings set `legend: null`, which Vega-Lite
merges with the point layer's legend, so no category key was drawn.

## Key decisions

- **Size legend values.** `size_legend_values` gives the smallest group count, one rounded
  arithmetic mid value and the largest. Duplicates are removed, so a single value is returned
  when all groups are the same size.
- **Category legend kept.** `colour_encoding` no longer sets `legend: null`. `legend: top` still
  moves the category legend into the grid because `style_category_legend` nulls it there.
- **Size legend top row.** `orient_size_legends_top` sets `orient: top` and
  `direction: horizontal` on each layer's size legend, only when `display.legend` is `top`.

- **Scientific names in legends.** Rank categories keep the taxon ID as `cat` for matching.
  Rows also carry `cat_label` (lineage scientific name), set in `report_types.rs`. The right
  legend uses a `labelExpr` mapping ID to name. The top grid uses names as entry labels.
- **Geometric mid on log scale.** `size_legend_values` uses `sqrt(min*max)` for log and keeps
  the arithmetic mid for sqrt.

## Limitations

- The geometric mid is applied to log scale only. Sqrt keeps the arithmetic mid (assumed, to be
  confirmed with the user).
- Not verified against a live render in this log. The API on port 3000 was not running at the
  time of the check.

## Verification

- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 1099 unit tests and integration tests pass.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api --bins`: 287 pass.
