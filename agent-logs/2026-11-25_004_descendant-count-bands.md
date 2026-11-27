---
date: 2026-11-25
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Add conditional count bands (count_filter) to value tracks for tree reports
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
---

## Task summary

The user wants per-node counts that are restricted by a second condition, for example the number of species at each tip with a chromosome-level assembly. The user chose option 1: a single ancestor-bucket aggregation that returns all band counts in one request. The design is also the seam for a future histogram track (step 8.6). Histograms are not implemented here.

## Key decisions

- **Decision:** band counts are index-wide. They are not scoped by the base query or the status filter. The counts cover all taxa under the node in the index.
- **Decision:** a band has exactly one condition: a single attribute comparison or an existence check. Multiple conditions are rejected with an error.
- **Decision:** a band is declared on a `value` track as `count_filter`, with the label in `field` or `name`. Labels that are rank or attribute names, `descendant_count`, or not identifiers are rejected.
- **Decision:** band counts are not drawn on stacked tracks. Stacked counts would double-count descendants.
- **Decision:** invalid band configuration returns a clear error. It is not silently ignored.
- **Decision:** the band aggregation (`ancestor_count_aggs`) and bucket reader (`band_counts_from_bucket`) are shared. A histogram can reuse them later.
- **Open question:** `report.rank` is ignored by tree reports. It is not yet decided whether to reject it or document it.

## Interaction log

| Turn | Role  | Summary                                                                        |
| ---- | ----- | ------------------------------------------------------------------------------ |
| 1    | User  | Asked for counts of a child rank per tip                                       |
| 2    | Agent | Assessed options for conditional count bands                                   |
| 3    | User  | Chose option 1, index-wide counts, single-condition filters, no stacked counts |
| 4    | Agent | Implemented bands in `report_types.rs` with tests                              |

## Changes made

- `report_types.rs`: `parse_count_bands` and `parse_count_band` read `count_filter` from value tracks. `validate_count_band_field` checks labels. `build_nested_attribute_query` builds each clause. `ancestor_count_aggs` adds one filter per band under `reverse_nested`. `band_counts_from_bucket` reads the filtered doc counts. `insert_descendant_count_fields` copies band totals into node `fields`. `fetch_descendant_counts` uses both paths and fills `band_counts`.

## Verification

- `cargo fmt --all` and `cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-api --bins`: 199 passed (191 before, 8 new).
- Live check against the restarted API (`/tmp/band-query.json`, `assembly_level=chromosome` on `canidae`): per-node values match Elasticsearch. 9608 = 2, 9611 = 1, 9625 = 1, and all other nodes are 0.
- An earlier empty result came from a stale API process. It is not a code fault.
- The user's `tree-query-2v2c.json` was not modified.

## Notes / warnings

- Band counts are unfiltered by the query. Say so in any user-facing text.
- `genomehubs-query` ignores `count_filter` on value tracks. Validation therefore lives in the API.
- Do not copy the existing silent fallback in `status_filter`. Bad config here must error.
- Histogram (8.6) reuses `ancestor_count_aggs` and `band_counts_from_bucket`. It is not implemented here.

## Follow-up: `count_filter` uses main-query conventions

- **Decision:** `count_filter` accepts the main query's attribute syntax. Comma lists are OR (`assembly_level=chromosome,scaffold`). Values can be negated with `!` (`=!scaffold,!null`). `!=` excludes values. `null` matches entries with no value and cannot be mixed with other values. Existence is a bare name.
- **Decision:** keyword attributes compile through `build_search_body`, so the clauses are the same as the main query's.
- **Decision:** numeric attributes accept one comparison (`>`, `>=`, `<`, `<=`) on the metadata-declared value field, or an existence check.
- **Decision:** keyword comparisons (`assembly_level>chromosome`) return an error. The main query does not support them, and enum order is not defined yet.
- **Changes:** `genomehubs-query/src/query/mod.rs` adds `parse_attribute_expression`. `genomehubs-api/src/report/filter_expr.rs` adds `attribute_condition_to_es_query`. `report_types.rs` `parse_count_band` uses both.
- **Verification:** `cargo test -p genomehubs-query`: 762 passed. `cargo test -p genomehubs-api --bins`: 209 passed. Clippy clean.
- **Live check:** root node 2759, species only. `assembly_level` exists 41, `=chromosome,scaffold` 36, `=!scaffold,!null` 26. ES `_count` returns 41, 36, 26. Chromosome 21 + scaffold 15 = 36, and 41 - 15 = 26.
- Counts are index-wide and unfiltered by the base query. Say so in any user-facing text.

## Follow-up 2: shared filter grammar and stricter errors

- **Decision (supersedes the keyword decision above):** keyword `>`, `>=`, `<`, `<=` select by position in `constraint.enum`, which is best-first. `>` is strictly before the named value, `<` is strictly after, and `>=` and `<=` include it. The semantics follow legacy v2. Values outside the enum are errors. A keyword attribute with no enum rejects ordering and says to use `=` or `!=`.
- **Decision:** `null` is OR-ed with other values. `chromosome,null` means "chromosome or no value". `!null` requires a value.
- **Decision:** `status_filter`, arc filters, and named-query `filter_expr` use the same parser (`parse_attribute_expression`). Named-query and arc filters keep `AND` chaining (one condition per filter). Min(field) and `AND` inside a single expression are no longer accepted.
- **Decision:** `status_filter` errors propagate with the filter text. The old silent fallback to `base_query` is removed.
- **Decision:** CLI API failures (`status.success == false`) bail, so the process exits 1. No error JSON is written to stdout.
- **Decision:** tree reports reject report-level `rank`. The rank comes from the query. `required_axes` for tree is empty, and the URL-to-report mapping no longer copies `rank`.
- **Changes:** `genomehubs-query/src/query/mod.rs` (`AttributeExpression` and `parse_attribute_expression`). `genomehubs-api/src/report/field.rs` (`get_attribute_enum`). `genomehubs-api/src/report/filter_expr.rs` (compiler rewrite and tests). `report_types.rs` (status_filter error, tree rank guard). `arc.rs` (`feature_reference_filter`). `query_validation.rs` (named-query names). `genomehubs-query/src/report/mod.rs` and `validation.rs` (tree rank).
- **Verification:** `cargo clippy -p genomehubs-query --all-targets -- -D warnings` and `cargo clippy -p genomehubs-api --all-targets -- -D warnings` are clean. `cargo clippy --all-targets -- -D warnings` at the top level is clean. `cargo test -p genomehubs-query`: 766 passed. `cargo test -p genomehubs-api --bins`: 206 passed. `cargo test runtime_query` (top level): 53 passed.
- **Live checks (API on localhost:3000):**
  - Tree with report-level `rank` (`examples/report/tree.json`): exit 1, message "report type 'tree' does not accept 'rank'; set the rank in the query".
  - `count_filter` `assembly_level>scaffold`, `assembly_level<=chromosome`, `assembly_level=chromosome,null`: exit 0.
  - `assembly_level>=bogus`: exit 1, "'bogus' is not a value of 'assembly_level'; expected one of: complete genome, chromosome, scaffold, contig".
  - `assembly_level>chromosome,null`: exit 1, "'>' for 'assembly_level' takes one value, without ',', '!', or 'null'".
  - Arc report (`examples/report/arc.json`, `arc-query.json`): exit 0. This example has no filter, so the arc filter path is not live-checked.
  - Not live-checked: `status_filter` error path.
- **Open:** `examples/report/tree.json` still has report-level `rank: genus`, which the API now rejects. Docs under `docs/planning/` still describe the old grammar.
