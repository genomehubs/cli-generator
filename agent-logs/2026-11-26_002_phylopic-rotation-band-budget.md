# Phylopic rotation and tip-band budget

## Task

Add a `rotate` option for `phylopic` tracks on polar and ring layouts, and make
trees error when tip bands take more than 90% of the space beside the tips.

## Changes

- `tree_phylopic.rs`: `rotate` field on `PhylopicTrack`. Vega ignores the `angle`
  of an image mark, so a rotating track redraws each silhouette's SVG turned
  (`rotated_svg_data_uri`) and draws it as a square data URI. Images without markup,
  or with no `viewBox`, stay upright at their own URL.
- `PhylopicImage` gains `svg: Option<String>`, which is set only when the track rotates.
- `rotated_svg_data_uri` scales each silhouette by its circumscribed circle
  (`circumscribed_scale`), so the drawn size is the same at every angle and no corner
  clips. A fixed share (1/sqrt(2)) shrank every silhouette to about 71% of its box.
  A bounding-box fit per angle shrank off-axis silhouettes more than axis-aligned ones.
  Upright silhouettes are smaller than the box than before (a 2:1 silhouette spans
  about 89% of the width). Raise `size_px` to compensate.
- `tree_bars.rs`: `ValueBand::radial_degrees` gives the outward angle of a band point.
- `tree_layout.rs`: `MAX_BAND_SHARE = 0.9` and `check_band_budget`.
- `tree_polar.rs`, `tree_ring.rs`, `tree_rect.rs`: call the budget check. Available
  space is `half - PADDING_PX` for polar and ring, and `width - 2 * PADDING_PX` for rect.
  `size_polar_layout` and the track-arc helpers now return `Result`.
- `tree_track.rs`: `check_phylopic_rotation` errors when `rotate` is used on a style
  other than `circ`, `radial`, or `ring`.
- `mod.rs`: the rotation check runs in `plot_spec_to_vega_json` and `tree_phylopic_plan`.
  `tree_phylopic_rotates` tells the API whether to fetch SVG markup.
- `genomehubs-api/src/report/tree_phylopic.rs`: when the track rotates, `probe_image`
  fetches each silhouette's SVG (`fetch_svg_markup`). Non-SVG or failed fetches are
  logged and skipped, so that taxon gets no image.

## Judgements

- The budget counts every tip band, including the label band.
- A test that used a 400 px label cap now uses 120 px, because that cap
  exceeds the budget by design.
- Rotation is done in Rust, not with a Vega `angle`, because Vega did not turn the
  image. Byte comparison of rotated and unrotated output confirmed this.
- A rotated track makes one extra HTTP request per silhouette. There is no SVG cache yet.
- `examples/report/tree-query-2v2c.json` was not edited. It has not been re-rendered
  against the 90% rule yet, so it may newly error.
- `scale_on_rotate` (default `true`) on a rotating phylopic track. `false` keeps turned
  images at their upright size (`1 / max(width, height)`), so `size_px` alone sets the
  band thickness. It errors unless `rotate` is true, and on non-boolean values.

## Verification

- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-query`: 815 passed (includes `scale_on_rotate` parse and fixed-size tests).
- `cargo clippy -p genomehubs-api --all-targets -- -D warnings`: clean.
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`: 209 passed.
- Render of `tree-query-2v2c.json` with `rotate: true` against a rebuilt API on port 3000,
  compared with a `rotate: false` copy. The final Vega spec has 12 turned data URIs and
  no raw SVG.

## Outstanding

- Integration tests for the error paths through `plot_spec_to_vega_json`.
- Raw SVG markup is serialized into the report JSON (`treeNodes/*/phylopic/svg`, about
  140 KB for the 2v2c report) only when phylopics are requested. Accepted by the user;
  `plot_to_spec` relies on it. Clean JSON remains the default.
- Shrink fix verified by eye only, not by pixel measurement.
