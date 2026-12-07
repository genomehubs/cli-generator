---
date: 2026-12-07
agent: GitHub Copilot
model: unknown
task: Make invert keep the silhouette colour and add format=svg to /phylopic
files_changed:
  - crates/genomehubs-query/src/report/tree_phylopic.rs
  - crates/genomehubs-api/src/phylopic_raster.rs
  - crates/genomehubs-api/src/routes/phylopic.rs
  - docs/planning/phases/phase-20-large-result-orchestration.md
---

## Task summary

The user asked that `invert=true` apply `color` to the inverted image, so a dark theme can use a coloured silhouette. They also asked for the recoloured SVG to be returnable from `/phylopic`. The old invert path mapped a black silhouette to the paper colour, which lost the colour.

## Key decisions

- **Decision:** solid greyscale ink (black) always takes `color`. Greys ramp from `color` to white for a dark colour, or to black for a light colour. With `invert=true`, greys ramp from `color` to black. Other colours are kept.
  - **Alternative considered:** invert every greyscale paint, which turned the colour into its complement. Rejected by the user.
- **Decision:** `format=svg` returns `image/svg+xml` with `color` and `invert` applied. It is not cached, and `size` is ignored.
  - **Alternative considered:** cache SVG the same way as PNG. Not needed, since the recolour is cheap and no rasterisation happens.
- **Decision:** the API calls `phylopic_raster::recolour_silhouette` rather than the core `tree_phylopic` module directly. The API has its own `tree_phylopic` module that shadows the core one.

## Interaction log

| Turn | Role  | Summary                                                              |
| ---- | ----- | -------------------------------------------------------------------- |
| 1    | User  | Invert should apply colour; SVG should be returnable from /phylopic  |
| 2    | Agent | Found the old invert mapped black to paper, and asked the semantics  |
| 3    | User  | Solid ink takes colour; greys ramp to white or black, per invert     |
| 4    | Agent | Implemented ramp semantics and format=svg, ran tests and clippy      |

## Changes made

- `tree_phylopic.rs`: `silhouette_svg` uses `ramp_end(ink, invert)`. Greys map from `ink` at level 0 to the end colour at level 255. The earlier paper-based lookup was removed.
- `phylopic_raster.rs`: new `recolour_silhouette`. The invert test now checks that solid ink keeps the colour.
- `routes/phylopic.rs`: new `svg_response` and shared `fetch_source_svg`. `png_response` now uses the shared fetch and keeps its caching. The utoipa docs cover `format=svg`.
- Plan 20.11 describes the new semantics and the SVG endpoint.

## Verification

- `cargo test -p genomehubs-query --lib tree_phylopic`: 50 passed.
- `cargo test -p genomehubs-api --no-fail-fast`: all suites passed.
- `cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.

## Notes / warnings

- With `invert=true` and the default `color=#000000`, the silhouette is black on a dark background and is invisible. Callers on a dark theme must pass a light colour.
- No route-level test covers `format=svg`. Coverage is in core and in the raster helper.
- Not yet verified with a live `curl` against the running API.
- Tree track rendering does not yet use the silhouette colour. That is a follow-up, since `silhouette_svg` is shared and could be wired in.
- The tree dark theme (`invert_greyscale_paint`) is separate from the silhouette ramp and is unchanged.

## Addendum: invert default and tip colour

- `/phylopic`: a bare `&invert` (empty value) now parses as true through `deserialize_flag`. When `invert` is set without `color`, the colour is `#ffffff` (`DEFAULT_INVERTED_COLOR`).
- Tree `phylopic` track: new `color` and `tip_color_by` keys. Each tip takes its category colour when `tip_color_by` names a category track `id`, otherwise `color`. `silhouette_color` is rejected with a rename error. Category tracks take an optional `id` (default: the field), which must be unique. `parse_tree_tracks` resolves `tip_color_by` to the category's field and rejects an unknown id.
- Recolouring reuses `silhouette_svg`. `tree_phylopic_needs_markup` replaces `tree_phylopic_rotates`, so the API fetches SVG for a coloured track on any style.
- Plan 20.14 records the design, and the key names and category `id` are confirmed.

Verification: `cargo test -p genomehubs-query --lib` 1003 passed. `cargo test -p genomehubs-api --no-fail-fast` passed. `cargo clippy -p genomehubs-query -p genomehubs-api --all-targets -- -D warnings` clean.
