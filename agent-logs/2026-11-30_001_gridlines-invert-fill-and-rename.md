---
date: 2026-11-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 2 completion - full-axis invert fill to gridline ends, white gridlines, and rename gridline_style to gridlines
files_changed:
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_bar_track.rs
  - examples/report/tree-query-2v2c.json
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

Completes item 2 of `docs/planning/phases/phase-19-tree-display-polish.md`
(ticks and gridlines). The `invert` style now fills the whole axis from its min
to its max, extending to the ends of the tick marks, with white gridlines on top.
The key `gridline_style` is renamed to `gridlines` in anticipation of better
style handling.

## Key decisions

- **Decision:** `invert` shading is one area per axis, not one strip per tip.
  Per-tip strips left gaps between tips and did not show the plot area.
- **Decision:** The area spans the axis from its min to its max, and extends by
  the same reach as the gridlines. This keeps the fill flush with the gridline
  ends. Linear: a rectangle. Radial: an annular sector, using the same
  `extended_arc` helper as the gridlines.
- **Decision:** `ValueMarks::shade_fill` is removed. Shading is always a filled
  area, so the flag no longer carries information.
- **Decision:** The key is renamed to `gridlines` in the parser, the error text,
  the docs, and the example JSON. No alias for `gridline_style` is kept, since
  the key was added earlier in this phase.
- **Decision:** Out-of-domain ticks are still dropped by `scale_fraction`
  clamping. This is recorded in the phase doc and not changed here.

## Interaction log

| Turn | Role  | Summary                                                                                           |
| ---- | ----- | ------------------------------------------------------------------------------------------------- |
| 1    | User  | Asked for the invert fill to run from axis min to max, out to the tick ends, with white gridlines |
| 2    | User  | Asked for `gridline_style` to be renamed to `gridlines`                                           |
| 3    | User  | Asked for this agent log to be written once the fixes are in, ahead of theme colours (step 9)     |
| 4    | Agent | Added `extended_arc` and `BandShape::area_path`; replaced `shade_rows` with `shade_row`           |
| 5    | Agent | Removed `shade_fill`; renamed the key in `tree_bar_track.rs`, the parse doc and error, and tests  |
| 6    | Agent | Added tests: linear exact path, radial annular structure, invert single-row check                 |
| 7    | Agent | Updated the example JSON and the phase-19 item 2 status note                                      |
| 8    | Agent | Ran fmt, clippy, and tests; rendered an invert variant of the circ report and viewed it           |

## Changes made

- `tree_bars.rs`:
  - `extended_arc(start_angle, sweep, radius, extend_px)`: the radial arc at a
    radius, extended by `radial_grid_extension` and clamped below a full turn.
    `grid_path` now uses it.
  - `BandShape::area_path(from, to, extend_px)`: a rectangle for linear bands,
    an annular sector for radial bands.
  - `shade_row(band, font_px)` replaces `shade_rows`. It returns one row covering
    offsets 0 to 1 of the band, with the gridline reach as the extension.
  - `axis_layers` no longer takes `tips`. `ValueMarks::shade_fill` is removed,
    and `insert_into` always uses `fill_mark` for the shade.
  - The parse doc and error text use `gridlines`.
  - Tests renamed to `gridlines_*`. The invert test now expects one shade row.
    New tests: `invert_shade_covers_axis_out_to_gridline_ends_on_linear_band` and
    `invert_shade_is_one_annular_area_on_radial_band`.
- `tree_bar_track.rs`: the `ValueTrack` field, the `optional_str` key, the doc
  comment, and two tests use `gridlines`.
- `examples/report/tree-query-2v2c.json`: `genome_size` track uses
  `"gridlines": "invert"`.
- `docs/planning/phases/phase-19-tree-display-polish.md`: item 2 uses the
  `gridlines` key. The status note describes the full-axis fill and no longer
  describes per-tip strips.

## Verification

- `cargo fmt --all`: clean.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 861 passed, 0 failed (859 before, plus the
  two new invert tests).
- Exact-path test on the linear band: the shade is
  `M100.00,{-reach}L220.00,{-reach}L220.00,{200+reach}L100.00,{200+reach}Z`,
  so it extends past both leaf centres by the gridline reach.
- Radial structural test: one path that starts with `M`, ends with `Z`, and
  contains the outer (`A220.00,220.00`) and inner (`A100.00,100.00`) arcs.
- Render: the `genome_size` track of `/tmp/circ-report.json` was set to
  `invert`, rendered with `plot_to_spec` and `scripts/spec_to_image.py`, and
  viewed. The shade appears as a light grey band behind the track. The full
  image is dense, so the edges were checked numerically through the tests above
  rather than by eye.

## Notes / warnings

- Nothing is committed or pushed.
- Out-of-domain explicit ticks are dropped by `scale_fraction` clamping. The
  invert shade still spans the axis domain, not the dropped ticks.
- The `/tmp` render inputs are outside the repo and are not part of this change.
- Next: step 9 (theme colours, phase 19 item 9). The gridline and shade colours
  are still constants in `tree_bars.rs` and are the first candidates to move into
  the theme.
