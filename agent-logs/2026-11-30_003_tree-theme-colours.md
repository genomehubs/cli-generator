---
date: 2026-11-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Phase 19 item 9 - move tree colours into a single theme object with light and dark presets
files_changed:
  - crates/genomehubs-query/src/report/tree_theme.rs
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/tree_bars.rs
  - crates/genomehubs-query/src/report/tree_bar_track.rs
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_ring.rs
  - crates/genomehubs-query/src/report/tree_track.rs
  - examples/report/tree-query-2v2c-theme.json
  - docs/planning/phases/phase-19-tree-display-polish.md
---

## Task summary

Completes item 9 of `docs/planning/phases/phase-19-tree-display-polish.md`
(theme colours). Tree colours now come from one `TreeTheme` object with `light`
(the existing look) and `dark` presets. The theme is set in the tree display
config, and a top-level `style` can override it. Per-track colours still win
over the theme. Also fixes the PhyloPic silhouette paint.

## Key decisions

- **Decision:** One `TreeTheme` struct with 16 named roles (background, text,
  axis text, grid, tick, whisker, default bar, present, absent, credit, ring
  fill, ring light, plain category, tree lines, leader, gridline invert fill).
  Each tree module reads its colours from the theme rather than module constants.
- **Decision:** `light` is the default preset (`DEFAULT_PRESET = "light"`), so
  existing reports render unchanged.
- **Decision:** Source precedence is `display.tree.theme` first, then top-level
  `style` on the `plot_to_spec` input, which overrides it. This matches the
  request in the phase doc.
- **Decision:** Per-track `colour` and `colours` keys still override the theme,
  so no existing per-track styling changes.
- **Decision:** `spec["background"]` is set from the theme. `spec_to_image.py`
  reads it, so PNG output matches the theme background.
- **Known gap (not fixed here):** the API route in
  `crates/genomehubs-api/src/routes/report.rs` extracts only `display` from the
  query file and does not forward a top-level `style`. For API requests, use
  `display.tree.theme`. Fixing the route is a separate change.

## Interaction log

| Turn | Role  | Summary                                                                                              |
| ---- | ----- | ---------------------------------------------------------------------------------------------------- |
| 1    | User  | Asked for theme colours with light and dark presets, from one theme object                           |
| 2    | Agent | Added `tree_theme.rs` with presets, `resolve`, `layer_preset`, `apply_overrides`, and `role_mut`     |
| 3    | Agent | Wired the theme through the tree modules and the spec background                                     |
| 4    | Agent | Fixed the PhyloPic silhouette paint; tests pass                                                      |
| 5    | User  | Reviewed the output ("great") and asked to check it against their own config                         |
| 6    | Agent | Created `examples/report/tree-query-2v2c-theme.json` (one line: `display.tree.theme` = dark)         |
| 7    | Agent | Rendered the dark preset to `tree-theme.png` (exit 0)                                                |
| 8    | Agent | Found that the API route drops top-level `style`; recorded as a known gap                            |
| 9    | Agent | Updated phase-19 item 9 status; wrote this log                                                       |

## Changes made

- `tree_theme.rs` (new):
  - `TreeTheme` with 16 role fields.
  - `light()` and `dark()` presets; `preset(name)` selects one.
  - `resolve(config, style)` applies the precedence rule above.
  - `layer_preset` and `apply_overrides` build a theme from a preset plus
    overrides; `role_mut` gives mutable access to a role by name.
  - `PRESET_KEY = "preset"` and `DEFAULT_PRESET = "light"`.
- `mod.rs`: sets `spec["background"]` from the theme; the legend text colour
  comes from `theme.text`.
- `tree_bars.rs`: `whisker`, `invert_shade`, `invert_grid`, `grid`, `tick`.
- `tree_bar_track.rs`: `default_bar`.
- `tree_phylopic.rs`: `silhouette` and `credit`.
- `tree_polar.rs`, `tree_rect.rs`: `tree_lines` and `leader`.
- `tree_ring.rs`: `ring_fill` and `ring_light`.
- `tree_track.rs`: `present` and `absent`.
- `display.rs`: reads `display.tree.theme`.
- `examples/report/tree-query-2v2c-theme.json` (new, untracked): a copy of
  `tree-query-2v2c.json` with `"theme": { "preset": "dark" }` under
  `display.tree`. It is the only difference.
- `docs/planning/phases/phase-19-tree-display-polish.md`: item 9 status is now
  "implemented, pending the user's config check", and the known gap is noted.

## Verification

- `cargo test -p genomehubs-query tree_phylopic`: 38 passed.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean (run
  earlier in the session, before the count-filter work).
- Dark render: the 2v2c theme example was rendered with `plot_to_spec` and
  `scripts/spec_to_image.py` to `tree-theme.png`; exit 0. The user reviewed the
  output and said it looked great.
- The full `cargo test -p genomehubs-query` run was not repeated for this log.
  The count-filter work in `genomehubs-query` was verified separately (see the
  count-filter log).

## Notes / warnings

- Nothing is committed or pushed.
- The user is checking the theme against their own config. Any change they
  request should be recorded in the phase doc.
- The untracked PNGs (`radial-tree.png`, `tree-circ.png`, `tree-theme.png`,
  `tree.png`, `tree2.png`) and the example JSON files are not committed.
- `docs/planning/phases/phase-20-large-result-orchestration.md` has an unrelated
  modification. It is not part of this change and must not be committed with it.
