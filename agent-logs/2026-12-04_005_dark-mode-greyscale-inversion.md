---
date: 2026-12-04
agent: GitHub Copilot
model: unknown
task: Invert only greyscale paints in dark-mode rotated PhyloPic markup
files_changed:
  - crates/genomehubs-query/src/report/tree_theme.rs
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

Rotated PhyloPic silhouettes replaced every `fill` and `stroke` with the theme
silhouette colour. That changed coloured parts of the image. The user asked for
dark mode to invert only greyscale paints and for light mode to leave the markup alone.

## Key decisions

- **Flag on the theme, not the colour.** `TreeTheme.invert_greyscale_paint` is `true`
  only in the `dark` preset. Deriving it from the silhouette colour would be fragile.
- **Greyscale is equal `#rgb` or `#rrggbb` channels.** Inversion is `255 - channel`.
  Named colours, `none`, and alpha forms are left alone.
- **Light theme keeps paints.** The wrapper `<g fill>` still uses the silhouette colour,
  so unpainted parts inherit it as before.
- **Recolouring stays in core.** The rotated markup is built in core during spec
  construction, so the API raster path inherits the change.
- **Deferred.** A coloured silhouette needs a contrast ramp, and `/phylopic?format=png`
  has no dark flag yet. Both are recorded in plan section 20.11.

## Verification

- `cargo test -p genomehubs-query --lib`: 991 passed.
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo check -p genomehubs-api`: clean.
- New unit tests cover dark inversion, light pass-through, and `invert_greyscale` edge cases.
- No live render run. The user runs live renders.
