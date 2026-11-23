---
date: 2026-04-30
agent: GitHub Copilot
model: Claude Haiku 5.5
task: Fix polar tree sizing and tip-to-bar gap, fall back arc to bar on rect, and format value axis ticks with SI prefixes
files_changed:
  - crates/genomehubs-query/src/report/mod.rs
  - crates/genomehubs-query/src/report/display.rs
  - crates/genomehubs-query/src/report/tree_layout.rs
  - crates/genomehubs-query/src/report/tree_rect.rs
  - crates/genomehubs-query/src/report/tree_polar.rs
  - crates/genomehubs-api/src/report/tree_value_axis.rs
---

## Task summary

Follow-up to `2026-04-30_002_tree-label-width-arc-ramp.md`. Four changes were
requested: `arc` on `rect` should fall back to `bar` instead of erroring; ring
clade labels stay uncapped; circular and radial layouts should give the tree
more of the canvas (the label band was too large, leaving a small tree and a
gap before the bars); and value axis ticks should use SI suffixes (`1.22G`, not
`1.22e9`). Radial was checked by the user.

## Key decisions

- **Decision:** `arc` on `rect` maps to `bar` through `rect_value_display`.
  This supersedes the error recorded in the 002 entry.
  **Alternative considered:** keep the error. Rejected at the user's request.
- **Decision:** Polar label sizing uses `POLAR_AUTO_LABEL_SHARE` (0.25 of the
  radius). Rect keeps `AUTO_LABEL_SHARE` (0.5 of the extent).
- **Decision:** `size_polar_layout` iterates the label band until it settles
  (at most 8 passes, 0.5 px tolerance). The earlier two-pass approach measured
  labels at the largest font, then shrank the font, which over-allocated the
  band.
- **Decision:** Tick labels use SI prefixes from `1e3` (`k M G T P E Y Z`).
  Values below `1e-3` stay scientific. Values in between are plain numbers.
- **Alternative considered:** a fixed label band independent of label width.
  Rejected because short labels then leave an even larger gap. The settled
  band is tight but cannot remove the gap for short labels in a fixed ring.

## Interaction log

| Turn | Role  | Summary                                                                                                    |
| ---- | ----- | ---------------------------------------------------------------------------------------------------------- |
| 1    | User  | Arc on rect should fall back to bar; ring labels uncapped is correct; polar tree too small; SI axis labels |
| 2    | Agent | Implemented arc fallback, polar settle loop with 0.25 share, SI formatting; updated tests                  |
| 3    | Agent | Ran core tests, clippy, and API tests; rebuilt and restarted the API; rendered circ, radial, and rect arc  |
| 4    | Agent | Confirmed SI ticks (`1.22G`, `2.21G`, `3.2G`) and arc-to-bar on rect in the renders                        |
| 5    | User  | Radial should honour `start_angle` and `total_angle`                                                       |
| 6    | Agent | Passed `total_angle` through `radial_tree_vega`; updated docs and tests; re-rendered radial                |

## Changes made

- `mod.rs`: `rect_value_display` maps `Arc` to `Bar` on `rect`. Two unit tests
  cover the rect fallback and the circular styles. The `value_display` doc is
  updated.
- `display.rs`: `value_display` doc is updated. `tip_label_width` doc gives the
  new auto caps.
- `tree_layout.rs`: `label_cap_px` takes a `share` argument.
  `POLAR_AUTO_LABEL_SHARE` is added. The test covers the 0.5 and 0.25 shares.
- `tree_rect.rs`: passes `AUTO_LABEL_SHARE` to `label_cap_px`.
- `tree_polar.rs`: `polar_tree_vega` calls `size_polar_layout`, which settles
  the label band. A test checks that the settled band matches the fitted
  labels for a wide and a narrow cap.
- `tree_polar.rs`: `radial_tree_vega` takes `total_angle` (before
  `start_angle`) instead of forcing 360. A test checks that radial leaves stay
  inside a 300 degree span starting at 90.
- `mod.rs`: the `"radial"` arm passes `total_angle`. The `plot_spec_to_vega_json`
  doc lists radial. A dispatch test checks that `total_angle` 400 is rejected.
- `display.rs`: the `total_angle` doc covers `"radial"` and drops "Ignored".
- `tree_value_axis.rs` (API): `format_number` uses SI prefixes through
  `format_si` and `two_decimals`. The test covers `1k`, `3M`, `1.22G`,
  `-4.5T`, and `5.00e-4`.

## Verification

- `cargo test -p genomehubs-query`: 575 passed (includes the two new radial tests).
- `cargo clippy -p genomehubs-query --all-targets -- -D warnings`: clean.
- `cargo test -p genomehubs-api --bins`: 179 passed.
- API rebuilt and restarted on port 3000 before rendering.
- Renders checked: circ at 360 degrees with bars, radial with bars, and rect
  with `value_display: arc`.
- Radial with `start_angle` 90 and `total_angle` 300 (the example query): the
  leaves start at 6 o'clock and leave a 60 degree gap, as expected.

## Notes / warnings

- The tip-to-bar gap is reduced but not removed. A fixed bar ring follows the
  widest label, so shorter labels leave a gap.
- `hide_ancestral_bars` and `hide_source_colors` are still deferred.
- Ring clade labels are intentionally not capped by `tip_label_width`.
- A value that rounds up to the next prefix boundary (for example `999999`
  shown as `1000k`) is not normalised. This is accepted for now.
