---
date: 2026-11-26
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Add a composable PhyloPic silhouette track to tree reports with configurable rank and size, capacity-aware even spacing and lazy PhyloPic lookups.
files_changed:
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_ring.rs
  - crates/genomehubs-query/src/report/tree_track.rs
  - crates/genomehubs-query/src/report/tree_bar_track.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-api/src/phylopic_client.rs
  - crates/genomehubs-api/src/routes/phylopic.rs
  - crates/genomehubs-api/src/routes/report.rs
  - crates/genomehubs-api/src/report/tree_phylopic.rs
  - crates/genomehubs-api/src/report/mod.rs
---

## Task summary

The user asked for PhyloPic silhouettes as a composable tip track on tree reports. The track takes a `size_px` and a `rank` (which may be internal, such as genus for a species tree). The slot count is set by the available space. Silhouettes are spread roughly evenly around the tree. PhyloPic is queried lazily: candidates are probed nearest-first, and a probe is skipped once enough slots are filled. This session implemented the core planner, the rect, polar and ring integration, the API lookup with negative caching, and the credit footer.

## Key decisions

- **Decision:** `kind: "phylopic"` with `rank` and `size_px` replaces the flat `show_phylopics`, `phylopic_rank` and `phylopic_size` fields.
  **Alternative considered:** keep the flat fields. Rejected because they cannot be composed with other tracks.
- **Decision:** `size_px` defaults to 16.
- **Decision:** the planner probes nearest-first and never re-probes a candidate that was missing. Candidates within `min_gap` of a chosen one are skipped.
  **Alternative considered:** query every tip. Rejected for dense trees.
- **Decision:** negative lookups are cached per PhyloPic build.
- **Decision:** one phylopic track per tree.
- **Decision:** full-circle layouts (`total_angle >= 360`) wrap, so the planner uses wrap-around spacing.
- **Decision:** ring style is supported. The planner measures the ring's full sweep arc at the outer edge (`tree_ring::ring_arc_px`) and uses angular leaf spacing (`RingSpacing::Angular`), matching the radial planner's arc model.
- **Decision:** radial and circ images are placed on the leaf edge with `ValueBand::tip_at_fraction` and `point_at`, not at each node's own (x, y). Internal nodes would otherwise draw one image at the root.
- **Decision:** credits are a per-track `credits` key: `footer` (default, strip below the tree), `required` (skips CC0 images), `legend` (writes `phylopicCredits` data, draws nothing), `none` (hidden). The canvas grows 17 px for the footer strip, so the credit text no longer overlaps the tree.
- **Decision:** SVG is preferred, with a raster fallback.
- **Decision:** the credit footer names the contributor and licence. Attribution comes from the image resource (`attribution`, `_links.license`) when embedded data is absent. The licence is omitted when it is `unknown`.

## Interaction log

| Turn | Role  | Summary                                                                                                          |
| ---- | ----- | ---------------------------------------------------------------------------------------------------------------- |
| 1    | User  | Requested a sized, evenly spaced, lazily queried, rank-configurable PhyloPic track                               |
| 2    | Agent | Settled the design and implemented the core planner and tree integration                                         |
| 3    | Agent | Added API lookup, negative caching and report wiring                                                             |
| 4    | Agent | Live render showed the image attached, but the credit read "unknown contributor"                                 |
| 5    | Agent | Read contributor and licence from the image resource; omitted the unknown licence                                |
| 6    | Agent | Live re-render: credit reads "Margot Michaud (CC0-1.0)"; PNG shows silhouette beside tip                         |
| 7    | User  | Radial and circ left an empty band; ring unsupported; rect credits overlapped the tree; asked for credit options |
| 8    | Agent | Fixed radial and circ placement; added ring support; footer strip; credit modes; live renders of all four styles |
| 9    | User  | Polar slot count fell as `size_px` grew; at 80 px no images drawn and the track was empty                        |
| 10   | Agent | Planned polar and ring slots on the phylopic track's middle radius; re-rendered 30, 50 and 80 px                 |

## Changes made

- Core (`genomehubs-query`): `tree_phylopic.rs` holds `PhylopicTrack`, `PhylopicImage`, `PhylopicSlotPlan`, `ring_candidates`, `set_node_image` and `add_phylopics`. `display.rs` gained the `kind: "phylopic"` track option. Rect, polar, ring and track modules now pass `nodes` through `TrackInputs`. `tree_bars.rs` gained `point_at`, and `tree_rect.rs` gained `node_points`.
- API (`genomehubs-api`): `phylopic_client.rs` gained a miss cache keyed by build, `attribution` on `ImageNode`, `license` on `ImageLinks`, and `licence_to_spdx`. `routes/phylopic.rs` gained `lookup_taxon_image`. `report/tree_phylopic.rs` attaches images to the PlotSpec. `routes/report.rs` calls it for tree reports.
- Session 2 (radial, circ, ring):
  - `tree_bars.rs`: `ValueBand::tip_at_fraction` added; `TrackInputs.nodes` removed in `tree_track.rs`, `tree_bar_track.rs`, `tree_rect.rs`, `tree_polar.rs`, `tree_ring.rs`; `node_points` removed from `tree_rect.rs`.
  - `tree_phylopic.rs`: `CreditMode` (`footer`, `required`, `legend`, `none`) parsed by `parse_credit_mode`; `add_footer` and `add_legend`; `RingSpacing` enum.
  - `tree_ring.rs`: `ring_arc_px` returns the full sweep arc at the outer edge (not per leaf). An earlier per-leaf version gave the planner too few slots (2 images instead of 12 on a 14-genus tree).
  - `mod.rs`: ring guard removed from `plot_spec_to_vega_json`; ring arm added to `tree_phylopic_plan`; error text now says "use rect, circ, or radial".
  - `display.rs`: doc updated to say the phylopic track applies to every layout.
- Tests: core 793 passed (includes `credit_line_omits_unknown_licence`, `arc_px_is_the_full_sweep_at_the_outer_edge`, `phylopic_plan_accepts_ring_trees`, `ring_tree_with_phylopic_track_renders`). API 208 unit tests passed. Clippy with `-D warnings` is clean for both crates.
- Live verification (`/tmp/phylo-{rect,circ,radial,ring}.png`): images sit on the leaf edge for all four styles; radial, circ and ring each show 12 of 14 genus images (the other 2 have no PhyloPic match, logged as 404); the credit footer sits below the tree on every style.

- Session 3 (polar slot count):
  - Cause: `polar_leaf_arc_px` and `ring_arc_px` measured the arc at the leaf ring. `outer_radius` subtracts every band width, including the phylopic band, so the leaf ring shrank as `size_px` grew (about 12 px at 80 px on the 2v2c query). Images are drawn at the track's middle radius (`outer + offset + px / 2`), so the planner counted slots on the wrong arc.
  - Fix: `TreeBands::track_centre_radius` returns the middle radius of a track. `polar_track_arc_px` and `ring_track_arc_px` plan on that arc for the phylopic track index. `tree_track::phylopic_track` now returns the track index too.
  - Tests: `track_centre_radius_is_the_middle_of_each_track_from_the_leaf_ring`, `track_arc_px_for_a_phylopic_track_shrinks_as_the_image_grows_but_stays_positive`, and `track_arc_px_is_the_full_sweep_through_the_track_middle` (ring). Core 795 passed; API 208 passed.
  - Live 2v2c render (circ, 1200 px): before, imaged counts were 4, 4 and 0 at sizes 30, 50 and 80. After, 5 images at each size. The 80 px PNG shows silhouettes on the track.
  - Trade-off: at large sizes the tree shrinks to the centre because value and track bands take most of the 1200 px plot. Not changed in this session.

## Notes / warnings

- `tip_label_width: 0` yields a zero label cap, which drops every tip label and tip mark. This is a test-input mistake, but the tree options could reject a zero width. Follow-up: validate `tip_label_width` as positive.
- Not yet verified: lazy-probe behaviour on a dense tree (probe count below candidate count). Not yet verified: the NCBI node embed path (`embed_primaryImage` on `/nodes` returned no `_embedded`).
- Test renders used a query copy with the report keys (`report`, `axes`, `collapse_monotypic`, `count_rank`) merged in from `examples/report/tree.json`; the copy is in `/tmp`, not the repo.
- Test name `chain_x_strictly_increases_and_all_nodes_share_the_tip_row` in `tree_rect.rs` is stale (optional rename).
- Not yet done: docs (`docs/planning/phases/phase-6-report-types.md` and related files), Python references (`python/cli_generator/query.py`, `tests/python/test_sdk_parity.py`), and `report_document.rs` tests that still use `rank: genus` on a tree.
- `examples/report/tree.json`, `tree-2-tax-names.json` and `tree-query-2v2c.json` still use the rejected report-level `rank` or old fields. Left unchanged pending user confirmation.
- Remote SVG fetch works through `scripts/spec_to_image.py`, which renders the silhouette. Raster fallback is not exercised.
