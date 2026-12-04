---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Aggregate collapsed-tip category and value from direct children instead of copying the ancestor
files_changed:
  - crates/genomehubs-api/src/report/tree_collapsed.rs
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/report/field.rs
  - crates/genomehubs-api/src/report/mod.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

The user rejected copying the ancestor's `cat` and `catLabels` onto collapsed
tips. Each collapsed tip now takes its category and values from its direct
children, following each attribute's aggregation rule.

## Key decisions

- **Query:** one `terms` aggregation on `parent` per chunk of 100 collapsed tips.
  Each field is a nested `attributes` filter on `attributes.key`. Categorical
  fields use `attributes.keyword_value` terms. Numeric fields use min and max
  on the `<type>_value` path, where the type comes from the cached metadata
  (`get_attribute_type` in `field.rs`).
- **Enum attributes:** the earliest enum value present wins, whatever the mode.
- **Non-enum categories:** `collapsed_category_mode` in the report YAML selects
  `dominant` (default) or `mixed`. An invalid value is an error.
- **Numeric attributes:** the tip gets a `{min, max}` range. No median is
  recomputed. Count band keys are kept.
- **Pure core:** selection and parsing (`choose_category`, `parse_child_summaries`)
  is separate from I/O (`fetch_child_summaries`), so it is unit tested without ES.
- **Parent field:** the live index stores the parent in `parent`, not
  `parent_taxon_id`. Verified against the mapping and a sample document.

## Verification

- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`: 229 unit tests and
  the integration tests pass. `cargo clippy -p genomehubs-api --all-targets -D warnings`
  is clean.
- Live render of `tree-query-2v2c` through the API on :3000. Paspalinae
  (1293359) has 20 direct children in ES. All 20 have assembly_span 540949507
  and genome_size 1036680000, which the report shows as min=max. The one
  `Chromosome` child maps to the `Complete` label.

## Limitations

- Only direct children are read. A tip whose children are intermediate ranks
  with no attribute gets no value.
- Renderer follow-ups: `mixed` still needs a grey box.
- Numeric binned category axes are not aggregated.

## Renderer and flag follow-up

- Collapsed value tips draw a translucent range bar with a midpoint dot
  (`collapsed_range_marks`, alpha `0x59`).
- Collapsed count bands were deleted by `set_collapsed_summary`. Fixed with
  `attribute_field_specs`, so count bars now draw for collapsed tips.
- `show_ancestral_values` is a report key and a per-track override
  (`AxisSpec.show_ancestral_values`). A track setting beats the report default.
- 8-digit `#rrggbbaa` colours are accepted. Collapsed bars truncate to six
  digits before adding their alpha.
- Verified: `genomehubs-query` 969 tests, `genomehubs-api` 232 tests, clippy
  clean on both crates. Rendered `examples/report/tree-query-phyla.json`
  (circular) and checked the collapsed count bars.
