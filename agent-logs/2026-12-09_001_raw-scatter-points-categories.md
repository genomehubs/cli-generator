---
date: 2026-12-09
agent: GitHub Copilot
model: unknown
task: Fix raw scatter points for rank and numeric categories, consolidate category handling, and plan scatter size, shape and clade collapse
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-query/src/report/cat_alias.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Fix raw scatter points so rank and numeric categories are supported, and route all category
handling through one shared core. Plan the scatter size channel, shape option and clade
collapse above `scatter_threshold`. The planning design was confirmed with the user.

## Key decisions

- **Shared category core:** raw points resolve categories through `RawCatSource`, which
  follows the same `group_for` and bucket path as aggregated categories.
  - **Alternative considered:** a separate raw-point category resolver. Rejected because it
    would drift from the aggregated path.
- **Raw fetch size:** capped at `RAW_POINT_WINDOW` (10,000), the ES `max_result_window`
  default.
  - **Alternative considered:** raising `index.max_result_window`. Rejected because it is an
    index-level setting outside this repository.
- **Silent failure:** the raw fetch now logs ES errors with `tracing::warn!` instead of
  returning null silently.

## Interaction log

| Turn | Role  | Summary                                                              |
| ---- | ----- | -------------------------------------------------------------------- |
| 1    | User  | Asked to fix raw scatter points and plan z-size, shape and collapse  |
| 2    | Agent | Fixed a broken test edit, and a `ValueType::Float` typo              |
| 3    | Agent | Added `half_float_value` to `find_attr_numeric`                      |
| 4    | Agent | Traced missing `rawData` to an ES result-window 400 and fixed it     |
| 5    | Agent | Verified rank and numeric raw points live                            |
| 6    | Agent | Asked design questions for z-size, shape and collapse; user answered |
| 7    | Agent | Recorded the confirmed design in phase doc section 20.25             |

## Changes made

- `report_types.rs`: `RawCatSource` drives raw point category keys. Raw fetch is capped at
  `RAW_POINT_WINDOW`. `find_attr_numeric` reads `half_float_value`. ES fetch errors are
  logged.
- `cat_alias.rs`: shared category and numeric bucket helpers.
- Phase doc: sections 20.24 (implemented) and 20.25 (planned).

## Notes / warnings

- Verified live: rank raw points (keys match `cats`, names in tick labels) and numeric
  `c_value` raw points (bucket keys match `cats`).
- Behaviour change: with `show_other` false, rank points with no lineage ancestor, and
  keyword points with a missing attribute, are now dropped.
- The map path still uses the keyword-only `resolve_cat_label` and is untested.
- Scatter z-size, shape and clade collapse are planned, not implemented. Open points are
  listed in phase doc section 20.25.
