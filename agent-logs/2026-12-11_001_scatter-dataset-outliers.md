---
date: 2026-12-11
agent: GitHub Copilot
model: unknown
task: Roll back sub-kites and add dataset-wide outliers to collapsed scatter reports
files_changed:
  - crates/genomehubs-api/src/report/scatter_outliers.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/report/mod.rs
  - crates/genomehubs-api/src/report/scatter_collapsed.rs
  - crates/genomehubs-api/src/report/field.rs
  - crates/genomehubs-query/src/report/scatter_glyphs.rs
  - crates/genomehubs-query/src/report/scatter_collapse.rs
  - crates/genomehubs-query/src/report/mod.rs
  - annotated_examples/scatter-annotated.yaml
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Sub-kites were rolled back, so each group has one kite. Outliers are now found from the
dataset-wide scatter bins, not from each kite. Occupied bins with no kite coverage are searched
with one ES request, and the results are drawn as filled diamonds coloured by category.

## Key decisions

- **Coverage is per category** for keyword categories, and overall for other categories.
- **Budget** is `scatter_threshold / 20`, split by population, with at least one per region.
- **Search regions** are one per uncovered occupied cell. Each gets up to 3 outliers, and the rest
  of the budget is shared by population.
- **Parsing** reads ES filter aggregations under `aggregations/{region}`. The first version read
  them at the top level and passed its tests because the fixture had the same wrong shape. The
  live check caught it.

## Limitations

- Contiguous-bin merging is not implemented.
- Outlier points on a kite boundary can appear because the lower bound uses `gte`.
- A small `scatter_threshold` gives a budget of 1 outlier (`max(1, threshold / 20)`), so most
  outliers are dropped. Whether to add a floor is still open.

## Fixes found by the `genome_size > 6G` check

- **Category case**: kite categories are case-folded (`scaffold`) but bin labels keep case
  (`Scaffold`). `covers()` now compares categories case-insensitively. Before, a covered cell
  was reported again as an outlier beside its own kite.
- **Point kites**: a count-1 group has a zero-width rectangle, which never overlapped a bin under
  strict comparison. `overlaps()` now treats a zero-width span as a point inside the other span.
- **Other bucket**: the `other` category now queries every raw value outside the listed groups
  with `must_not` terms. Before, it matched the literal string `other` and returned nothing.

## Verification

- `cargo clippy -p genomehubs-api -p genomehubs-query --all-targets -- -D warnings` is clean.
- `cargo test -p genomehubs-api --bins`: 279 passed.
- Live run (threshold 1000, `annotated_examples/scatter-annotated.yaml`): 4 outliers, all in the
  uncovered Scaffold bin, rendered as diamonds at the plot periphery.

## Far-right outliers missed (cell regions and rank names)

- **Region planning**: uncovered cells outside the kites' box were merged into four strips, and
  each strip's `top_hits` (sorted by `taxon_id` as a string) returned the lowest-sorting taxa.
  Points at 8.2G were never reached. Each uncovered occupied cell is now its own region.
- **Floor and spread**: each region gets up to 3 outliers (`REGION_FLOOR`). The rest of the
  budget is shared by population across regions that are still open.
- **Rank keying**: rank categories are keyed by lineage taxon ID everywhere (group
  `category.value`, outlier `category`, point `cat`, colour domain). The scientific name is
  display-only in `category.label` and `category_label`, so matching no longer depends on names.
- **Live check** (Mammalia, `cat=phylum`): colour domains are taxon IDs with no "other" entries,
  and collapsed groups carry labels (for example `ctenophora`, from `category.label`).
- **Log-scale domain**: scatter bucket keys are log10 values, but the Vega `log` scale and the
  raw point data need raw units. The domain and ticks are now converted by
  `scatter_raw_boundaries` (log10 only). Before this, the spec was 94080×53202 px with the data
  clustered top-right. It now renders at 2142×1532 px with visible axes.
