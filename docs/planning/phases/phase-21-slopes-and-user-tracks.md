# Phase 21: API slopes, tree internal bands and user tracks

Status: planned. Not started.

Follows [Phase 20](./phase-20-large-result-orchestration.md). Phase 20 closed with scatter
collapse, dataset-wide outliers, legends and bounds in place. Scope stays on the API and Rust
CLI. SDK work stays deferred until the Rust core is stable.

---

## 21.1 API slope (replace sample points)

- Remove the sample points returned per collapsed group (`scatter_collapsed.rs`, first 50 by
  `taxon_id`). The API returns slope statistics instead.
- Return per kite, per category and per dataset slopes (and intercepts) on the log or sqrt
  scale the axis uses.
- For collapsed groups, the cat and dataset slopes use the collapsed points (group counts and
  statistics), not the sample.
- Outliers are still returned as individual points (see 20.25, outliers by distance).
- Open: least squares or a robust estimator (e.g. Theil–Sen)? Weighting by group count?

## 21.2 Display slope

- Option to show slope and intercept on the plot (per dataset, per category, or per kite).
- Iterate against a fixture in design before touching Rust, to lock in the visual choices.
- Open: label placement, whether lines are drawn across the full domain or the kite extent.

## 21.3 Internal tree bands

- Allow `position: internal` (or similar) on tree bands so that dots, pies, etc. are drawn on
  internal nodes, not only tips.
- Needs a rule for aggregating values from descendants onto an internal node.

## 21.4 Histograms and sparklines on tree tips

- Support histogram tracks on tips (deferred from Phase 20).

## 21.5 Category label track on trees

- Category label track on the tree (deferred from Phase 19).

## 21.6 User trees with branch lengths and support values

- Load a Newick tree keyed on `taxon_id`.
- Use it in search and apply stored values to tips as tracks.
- Support collapse, as for the stored taxonomy tree.
- Branch lengths and support values are stored and available to tracks.

## 21.7 User data on trees

- Supply data as a TSV keyed on `taxon_id`.
- Support all major track and data types.

---

## Design questions to settle before implementation

1. Slope estimator and weighting (21.1).
2. Slope and intercept display defaults (21.2).
3. Aggregation rule for internal-node bands (21.3).
4. How user trees and stored taxonomy trees share the collapse code path (21.6).
5. TSV column typing and missing-value handling (21.7).
