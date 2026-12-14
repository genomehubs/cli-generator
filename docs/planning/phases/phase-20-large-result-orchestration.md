# Phase 20: Large-result orchestration and PhyloPic client cache

Status: complete. Scatter collapse, outliers and legends are done (section 20.25). API
slope, slope display, internal tree bands, tree histograms, tree category tracks and user
tree/data tracks move to [Phase 21](./phase-21-slopes-and-user-tracks.md).

Phase 19 stays a display-polish phase. This phase covers the timeout risk for
large result sets and the PhyloPic lookup path that feeds them. It is larger in
scope because it changes how the CLI and API split work.

---

## Problem

1. **Timeouts on large results.** Tree and scatter reports are built fully on
   the API before any response is returned. Tree reports can reach 100 000 nodes
   (`MAX_TREE_NODES` in `crates/genomehubs-api/src/report/report_types.rs`), built
   from 500-hit `search_after` pages. Large sets can exceed the client or proxy
   timeout.
2. **PhyloPic probes run ahead in batches (done).** `attach_tree_phylopics` in
   `crates/genomehubs-api/src/report/tree_phylopic.rs` probes the planner's next
   candidate together with `PhylopicSlotPlan::lookahead(PREFETCH_WINDOW)`
   concurrently and caches each result per taxon. The planner still decides from
   recorded results in order, so chosen images match a sequential run. The cost
   is extra PhyloPic and ES requests for candidates that are never chosen.
3. **Re-plotting repeats lookups.** Changing plot parameters (size, rank, track
   choice) re-runs the whole request, including PhyloPic lookups for taxa that
   were already resolved.
4. **Stale PhyloPic build.** The build is refreshed every 86 400 s
   (`crates/genomehubs-api/src/main.rs`). A version change after startup is not
   detected, so cached misses keyed to the old build persist until the refresh.
   See the "PhyloPic version check" item below.
5. **Unbounded tree output.** A full taxonomy tree (about 2 000 000 species) has
   far more tips than a plot can show. Paging fixes transfer time, not
   readability. The tree needs to collapse clades into summarised nodes so the
   default output is usable.

## Existing pieces to reuse

| Piece                 | Location                                                                                   | Use                                                     |
| --------------------- | ------------------------------------------------------------------------------------------ | ------------------------------------------------------- |
| `search_after` paging | `crates/genomehubs-query/src/parse.rs`, `query/url.rs`                                     | Cursor paging for the CLI and API                       |
| Python paged search   | `python/cli_generator/query.py` (~line 1099), `templates/python/query.py.tera` (~line 918) | Existing CLI-side paging loop                           |
| Batch reports         | `crates/genomehubs-api/src/routes/report_batch.rs`                                         | Runs whole reports (max 50). Does not split one report. |
| PhyloPic cache        | `crates/genomehubs-api/src/phylopic_client.rs` (`PhylopicCache`)                           | Build-tagged, misses cached per build                   |
| Display spec builder  | `crates/genomehubs-query/src/report/plot_builder.rs` (`build_plot_spec`)                   | Moved to core in 20.10 slice 2                          |

## Design constraints

- **Logic lives in `src/core/` and `crates/*`.** The CLI orchestration (paging,
  merging, batching) must be written once in Rust and exposed through PyO3 and
  templates. Do not re-implement tree merging in Python, R, or JS.
- **Tree merging needs lineage.** The API currently builds the tree from lineage
  walks. Partial pages from the server must carry enough lineage data for the
  CLI to merge them without a second server-side build.
- **Cache key includes build.** Any client-side PhyloPic cache must store the
  build it was fetched under and drop entries when the API reports a different
  build.
- **Collapsing is computed server-side from aggregations.** Collapsed clades
  come from ES aggregations at the collapse rank, not from fetching every leaf.
  The CLI renders what it receives and does not re-collapse.

## Workstreams

### 20.1 Measure before changing anything

- Reproduce a timeout with a large tree (for example 100 000 nodes) and a large
  scatter.
- Record time per stage: ES paging, tree build, PhyloPic probes, serialisation.
- Confirm whether PhyloPic probes or tree build dominate. This decides whether
  batching PhyloPic or paging the tree comes first.

### 20.2 PhyloPic version check (small, independent)

- In `attach_tree_phylopics`, if every probe for a tree fails, re-fetch the
  build with `phylopic_client::fetch_current_build`.
- If the build differs from `cache.current_build`, update it. The cache is
  build-tagged, so stale misses are then ignored.
- Retry the tree's probes once.
- Test: all-fail with a changed build triggers one refresh and one retry. A
  refresh with an unchanged build does not retry again.

### 20.3 Batched PhyloPic lookup

- Add a batch endpoint (for example `POST /api/v3/phylopic/batch`) that accepts
  a list of taxon ids and returns records and the build they were resolved
  under.
- Probe concurrently with a bounded semaphore, matching the pattern in
  `report_batch.rs`.
- Keep the single-taxon `phylopic` route unchanged.

### 20.4 CLI-side PhyloPic cache

- Store records on disk under the user cache directory, keyed by
  `(taxon_id, taxonomy, build)`.
- User commands:
  - `refresh`: re-fetch the cached entries for the requested taxa.
  - `clear`: delete the cache.
  - `ignore`: bypass the cache for one run. Neither read nor write.
- On each response, compare the reported build with the cached build. Drop
  stale entries on mismatch.
- Do not cache errors. Cache hits and confirmed misses only.

### 20.5 Paged tree and scatter

- Add a cursor to tree and scatter responses (`searchAfter`), with a
  configurable page size and a `hasMore` flag. Page by ES hits (500 per page by
  default). Paging by completed subtrees is deferred until a dynamic tree UI
  needs it.
- The CLI loops pages, merges node records, and builds the tree client-side in
  Rust core. The server returns node records, not a full tree, for paged calls.
- The non-paged path stays as is for small results.

### 20.6 CLI orchestration wiring

- Expose the paged-merge function through PyO3 (`src/lib.rs`, `.pyi` stub).
- Wire the Python SDK, R, and JS templates to call the Rust function.
- Apply the six-point checklist in `AGENTS.md` for each new PyO3 function.

### 20.7 Verification

- Unit tests for each new function (happy path and at least one invariant).
- `CARGO_TARGET_DIR=target/api cargo test -p genomehubs-api`.
- `cargo test -p genomehubs-query`.
- `bash scripts/verify_code.sh`.
- `bash scripts/dev_site.sh --python goat` after any generated-project change.
- Re-run the timing from 20.1 and record before and after.

### 20.8 Silhouette markup for all PhyloPic images

- Phase 19 recolors silhouettes only on rotated tracks. Their markup is the only
  part Vega can style, through the `silhouette` theme role on the rotated group's
  `fill`.
- Fetch and store the SVG markup for every PhyloPic track, not only rotated ones.
  Embed upright images as data URIs through the same rewrite, so the dark theme
  can recolor all silhouettes.
- Depends on the fetch changes in 20.3 and 20.4. Do this with them, not before.
- Test: upright and rotated images both carry the theme fill. Only the markup
  source changes, so a `url`-only record still renders unchanged.

### 20.9 Automatic collapsing of large results

Goal: a full-taxonomy tree with value bands returns a usable tree with no
options. Collapsing is server-side and driven by ES aggregations. Scope covers
tree and scatter now. Map is deferred to a later phase.

**Collapse model**

- Two inputs. `rank` or `depth` gives the minimum resolution. `tree_threshold`
  is a cap: expand the largest clades first until the leaf count reaches the target.
- Default on. A tree or scatter request with no collapse options gets the
  default target below.
- Polytomies are collapsed per node, not per tree. Collapse depth can differ
  across branches, so low-count groups stay resolved while broad polytomies
  collapse.
- Target clades (`taxonId` or a named taxon) are budgeted like any other clade.
  An ancestor of a target keeps spare slots for the target's direct children,
  so the target can open without exceeding the budget.
- Ties are broken by taxon ID. Hidden children of a clade are merged into one
  group tip (`parent_id`, `direct_descendant_count`, `match_count`).
- `tree_threshold` is parsed from the `treeThreshold` URL parameter and
  validated to be greater than 0 (`crates/genomehubs-query/src/report/mod.rs`,
  `crates/genomehubs-query/src/validation.rs`). In Rust the field is
  `tree_threshold` (snake case), matching `scatter_threshold`. It is clamped to
  `MAX_TREE_NODES` when applied.
- Collapse is on by default. When `tree_threshold` is unset the server uses a
  fixed fallback of 400 leaves (`DEFAULT_TREE_LEAF_TARGET`). The height-based
  default (`round(height_px / 8)`) is deferred until the request carries a height.
  `tree_threshold` is clamped to `MAX_TREE_NODES` when applied. Renderers do not
  yet draw collapsed tips, so collapse is limited to trees under the
  100 000-hit `MAX_TREE_NODES` check until the server-side per-branch
  aggregations land.
- Value axes are computed on the full tree before collapsing, so collapsing does
  not change their range. Depths are computed before collapsing for the same reason.
- Collapsed output: drawn taxon tips gain `collapsed`, `directDescendantCount` and
  `matchCount`. Hidden children are returned in `collapsedGroups` as
  `{parentId, directDescendantCount, matchCount}`.
- `collapse_monotypic` is a display convenience. It is not replaced by collapsing.
  It runs after the planned tree is built, on the planned subset, so it no longer
  forces the full-fetch path. Large trees with `collapse_monotypic: true` therefore
  stay within `tree_threshold`. Monotypic removal only drops internal nodes, so the
  leaf count does not grow. A full-tree monotypic pass would be exact but needs the
  planner to understand single-child chains (deferred). `status_filter` still forces
  the full fetch.
- Hit totals come from `track_total_hits: true`. Without it, ES caps the total at
  10 000 and the tree size check is wrong.

**Default leaf target**

- Tree: `leafTarget = round(height_px / 8)`. Polar: `leafTarget = round((canvas_width - tracks_width) × π / 8)`,
  using arc length in place of height.
- An explicit `leafTarget` overrides the default. Clamp to a minimum of 1 and a
  maximum of `treeThreshold`. `treeThreshold` is the URL parameter that the
  GOAT UI already sends (see `tests/fixtures/parity/v2/tree/tree_01.url`). In
  Rust the field is `tree_threshold` (snake case), matching `scatter_threshold`.

**Collapsed node contents**

Each collapsed node is a leaf in the response with:

- `collapsed: true`, `rank`, and `taxonId` of the collapse root.
- `directDescendantCount`: number of direct children collapsed into this node.
- `matchCount`: number of matching taxa under it. On the taxon index these are the
  base query's rank-filtered taxa, which are species at species rank.
- `minDistanceToTip` and `maxDistanceToTip`, for wedge width and depth.
- One aggregate per requested display (counts, bands, stacked, heatmap). Each
  is computed from the same field and band definitions as the expanded
  leaves, so a collapsed node renders with the same legend.
- Known gap (accepted, deferred): band totals count every species in a node's
  lineage, including species with no genus-rank ancestor (for
  example `Pezizomycotina sp. ARF18`, whose lineage has a "no rank" node that is
  not in the tree). Those species are never under a presented genus, so a
  collapsed node's bands can exceed the sum over its presented genera by a few
  species. On Eukaryota → genus this affected 9 expanded parents, each by a few
  species. Band totals for presented genera match Elasticsearch exactly. Fixing it
  needs a genus-ancestor restriction on collapsed nodes only, applied after
  collapse. The change is deferred; the docs explain the behaviour.
- Member taxon IDs: not returned, only the count is. A separate query lists
  members when needed.

**Display**

- Tree: a collapsed tip is drawn as a wedge whose angular or vertical width is
  scaled by `matchCount`, or by `directDescendantCount` where that is the
  intent. Expanded tips keep their current width.
- Wedge sizing (decided):
  - `wedge_scale`: `linear`, `sqrt` or `log10`, applied to the ratio of a
    collapsed tip's `matchCount` to the median positive `matchCount` across
    tips (`reference_count`). Collapsed weights are clamped to `[1, max]`. The
    median is used because a mean over expanded tips gives a ratio of 1 when
    every tip is collapsed. Default `sqrt`.
  - `wedge_max_multiple`: the largest wedge, as a multiple of an expanded tip's
    width. User settable. When unset, the dynamic maximum below applies.
  - Dynamic maximum: when `wedge_max_multiple` is not set, derive it from the
    collapsed and uncollapsed tip counts and the available space (plot height or
    arc length divided by font size). The result is floored at
    `DYNAMIC_MAX_FLOOR` (4.0) so collapsed wedges stay visible on crowded trees.
    Expanded tips must keep a legible minimum width.
  - Options are parsed in the Rust core (`tree_wedge.rs`, `tree_layout.rs`), not
    in templates.
- Leaf inset layout: leaves are spaced by their weights, so each leaf occupies a
  slot whose width is its weight. Uniform trees therefore place leaves at
  `(i + 0.5) / n` of the span, which moves the end leaves half a row inward from
  the previous `i / (n - 1)` spacing. This is a visible change to rect output.
- Collapsed clades draw a deep wedge: the final tip branch, from the parent node
  out to the tip. Rect uses a wedge whose apex is at the parent x. Polar uses a
  tapered wedge from the parent radius to the tip radius. Labels stay at the tip
  and reserve no space for wedges. Ring has no inset: its arcs fill the sweep,
  so the arc itself is the wedge.
- API timeout: requests use `GENOMEHUBS_API_TIMEOUT_SECS` (default 300 s, was
  30 s) so larger trees can be tested against a remote index.
- Polar layouts fill the canvas. The Value and Axis bands are reserved only when
  the legacy value axis is drawn (`TreeBands::without_value_band`).
- Ring marks collapsed leaves with radial hatching, about 4 px apart
  (`HATCH_SPACING_PX`). Density is unvalidated.
- Collapsed tips take their values from their direct children, not their
  ancestor. This is done in `tree_collapsed.rs` with one batched `parent` terms
  query per chunk of 100 tips:
  - Enum attributes (e.g. `assembly_level`): the earliest enum value present
    wins, whatever the mode.
  - Numeric attributes (e.g. `assembly_span`, `genome_size`): the tip gets a
    `{min, max}` range and no error bars. Medians are not recomputed.
  - Non-enum categories: the API writes the dominant child label (most children,
    ties to the smaller value) into `cat`, and sets `catMixed: {field: true}` when
    more than one value is present. The choice between colors is made by the
    renderer through the track's `collapsed_values` (see round 3).
  - Limitation: only direct children are read. A tip whose children are
    intermediate ranks without the attribute gets no value.
  - Collapsed value tips draw a translucent range bar (alpha `0x59`) with a dot
    at the midpoint. Collapsed count bars use the clade-wide counts and are drawn
    like uncollapsed ones. Colors may be 8-digit `#rrggbbaa`. Collapsed bars
    truncate to six digits before adding their own alpha.
  - `show_ancestral_values` controls `source: ancestor` attributes on uncollapsed
    tips. It is set at report level and can be overridden per value track. A
    track setting wins over the report default. `descendant` values are always kept.
  - Numeric categories are deferred (covered by heatmap and ramp tracks).
- Ring and polar layouts use the same rule, with arc length in place of height.

**Collapsed display rules (round 3, design)**

Wedge bars should match ordinary bars. The current dot replacement is wrong.

- Count bands (`count_filter`): same code path as uncollapsed tips. Presented
  as bar, arc, dot, or ramp, as for non-wedge data.
- Field values as bar or arc: follow the non-wedge path, with error bars from
  `min` to `max`.
  - Bar height is the smallest `<summary>_value`.
  - A range is shown as the existing translucent alpha bar, extending to the
    possible maximum.
  - For arc, the translucent range bar is replaced by an arc.
- Field values as dot: the core dot shows the smaller value. If there is a
  range, a larger dot with alpha is drawn behind it, or as a ring, to show the
  larger value.
- Field values as ramp or heatmap: a collapsed tip shows one value. Option
  `collapsed_values: midpoint | min | max | range`. Default `midpoint` for ramp and
  heatmap. `range` is an error on these displays. Implemented per value track
  (`tree_bar_track.rs`, `parse_collapsed_values`); `midpoint` replaces the
  earlier `mean` name.
- Field values, other displays: default `range`.
- Categories: `collapsed_values: range | mode`, per category track. Default
  `range`. A mixed collapsed tip (`catMixed`) under `range` is drawn as an open
  grey outline (bar or arc) or a grey ring (dot). Under `mode`, the dominant
  color is drawn with no outline. Categories support `display: bar | dot`
  (`arc` is an alias for `bar`).
- Implemented in `tree_bar_track.rs` (`CategoryCollapsed`, `category_cell`,
  `add_category_track`) and `tree_dot.rs` (`ring_mark`). Outline geometry is
  `ValueBand::outline_path` in `tree_bars.rs`.
- Open: the mixed outline is drawn on tree tip tracks only. The axis `cat`
  path does not draw it.
- Dot overlap scaling respects `bar_gap_px`. At zero overlap there is spacing
  between dots whenever `bar_gap_px > 0`.
- Radial trees: wedges must radiate from the parent node's position on the
  circle. The current alignment is wrong.
- Tree branches use rounded line caps, so joins are not jagged.
- Colors may be 8-digit hex (done).

Decisions (round 3, confirmed by user):
- `collapsed_values` is set per track, with the defaults above.
- Dot overlap with `bar_gap_px > 0`: dots shrink to fit the slot minus the gap.
- `display: dot` on categories: constant size, with color giving the category.
- Scatter, taxon index: an additional key, applied only when the point count
  exceeds `scatter_threshold`. It switches the overflow from binning to
  collapsing. Collapsed clades draw one marker at the summary value, sized by
  `matchCount`. The binning path is kept. Other indexes ignore the key and
  always bin.
  *Superseded by 20.25: collapse applies to taxon, assembly and sample indexes
  (phylogenetic by default), and `scatter_overflow` selects bin or collapse.*

**Tests**

- Unit (Rust core): the expansion loop reaches the leaf target without
  exceeding it, expands targets first, and conserves `matchCount` between
  expanded leaves and collapsed nodes.
- Unit: a polytomy with 5 000 children and one named target keeps the target
  expanded and collapses the rest.
- Integration: a full-tree request with default options returns no more leaves
  than the default target, and every band count sums to the total.
- Polar default uses arc length, not height.

**Interaction with 20.5 (paging)**

- Collapsing reduces the output a tree needs. Paging still applies to
  uncollapsed requests and to scatter raw points above the threshold.
- Paging unit (ES hits) is unchanged.

**Fetch strategy (implemented)**

- Hybrid, chosen by total hit count. At or below `tree_lean_max_hits` (ES config,
  default 20 000) the API pages the matching taxa once and builds the tree in
  memory (`fetch_lean_tree`). Above it, the batched top-down planner runs
  (`fetch_planned_tree`). Set `tree_lean_max_hits = 0` to force the planner.
- Measured on Eukaryota → family (10 385 families): lean about 9 s, planner about
  22–44 s, and both produce identical output. Lean at genus (139 042) takes about
  303 s, which is why the cut-off exists.
- The cut-off is configurable because production balance may change with
  optimised code and less index lag.

### 20.10 Responsibility split: spec in core, images by reference

Audit finding: display spec construction is split across crates. `build_plot_spec`
(`crates/genomehubs-api/src/report/spec_builder.rs`) runs in the API, while the
Vega render (`plot_spec_to_render_json` in `crates/genomehubs-query/src/report/mod.rs`)
runs in core. The route reads `display.tree.tracks` before fetching data
(`crates/genomehubs-api/src/routes/report.rs`), and `attach_tree_phylopics` embeds
PhyloPic SVG as data URIs after the spec is built. So SDKs need an API call to get
a spec, and every spec carries network-fetched payloads.

Target split:

| Layer                   | Owns                                                                                              |
| ----------------------- | ------------------------------------------------------------------------------------------------- |
| `genomehubs-query` core | `DisplaySpec`, track resolution, `build_plot_spec`, PhyloPic planning, Vega render (WASM, PyO3)     |
| `genomehubs-api`        | ES fetch, collapse aggregation, `/phylopic` lookup, cache and raster. Returns data and assets only |
| CLI and SDKs            | Calls the API for data, builds the spec through core, resolves image references, renders          |

Rules:

- Core has no network, filesystem cache, or raster code. Its only PhyloPic role is
  planning, which is already pure.
- Specs carry image references, not payloads. A tip holds `{taxon_id, build, format,
  size}` in place of a data URI. A resolver fills in the image when rendering.
  The `url`-only fallback from 20.8 still applies.
- `/phylopic` returns SVG by default. A `format=png` option returns a raster cached
  by taxon, build, format and size bucket. The size bucket comes from the tip height
  in the layout, so the same taxon can be cached at several sizes.
- The display spec is a pure function of `(report data, display)`. Fetching data
  and building the spec are separate calls, so any caller can re-plot without
  refetching.

Slices:

1. **Image references (first code slice).** Replace data-URI embedding with
   references in the spec and add the resolver in the CLI (`plot_to_spec` path).
   The API still builds the spec and emits refs at the end of the route. Test: a
   spec with refs renders identically to the current inline spec for the same taxa.
   *Status: implemented, pending the live render check.* The API stores the URL only
   and drops the SVG markup. Rotating trees fetch markup from `url` in `plot_to_spec`
   through `plot_spec_to_render_json_with_markup`. Core stays network-free, and an
   image whose SVG cannot be fetched is drawn upright.
2. **Move `build_plot_spec` into core.** Pure move with its tests. The API keeps
   only the route wiring. *Status: implemented (`crates/genomehubs-query/src/report/plot_builder.rs`),
   combined with slice 3 in one code slice.* PyO3 and WASM exposure is deferred
   until the Rust core is stable, per the SDK sequencing decision.
3. **Raster option on `/phylopic`.** Add `format=png` and the size-bucketed cache.
   *Status: implemented.* `format` defaults to the JSON record, not SVG. The JSON
   response already carries `vector_url`, so changing the default would break
   existing callers. `format=png` rasterises the SVG with `resvg` at a longest side
   of 64, 128, 256 or 512 px (`size` rounds up; default 256). Rasters are cached per
   taxon and bucket, tagged with the PhyloPic build, and are invalidated by it.
   Test: per-size cache entries and build invalidation are covered by unit tests.
   A live `/phylopic?format=png` check is still to do.


Out of scope here: rasterising inside `scripts/spec_to_image.py`, and changes to
the phylopic lookup cascade (see the miss-rate findings in 20.3).

### 20.11 Dark-mode silhouette inversion

Rotated PhyloPic markup is recolored in core (`tree_phylopic.rs`) from the theme,
so the spec carries the final colors. Light keeps the markup's paints. Dark inverts
only greyscale paints (`#rgb` or `#rrggbb` with equal channels, inverted as
`255 - channel`) and leaves colored paints and `none` untouched. The switch is
`TreeTheme.invert_greyscale_paint`, set by the `dark` preset.
*Status: implemented.* Unit tests cover short and long hex, colored and named paints,
and the light and dark themes.

Future: a colored silhouette (e.g. `#ff7001`) needs a contrast rule. Pick black or
white as the contrast color, invert the greyscale value if needed, then map the
greyscale value onto a ramp from the silhouette color to the contrast color.

*Status: implemented for `/phylopic?format=png` and `format=svg`.* The API takes `color`
(`#rgb` or `#rrggbb`, default `#000000`) and `invert` (boolean, default false). `invert` is
the chosen name for the dark flag. Solid greyscale paints (black) take `color`. Lighter
greys ramp from `color` towards a paper colour: white on dark inks and black on light
inks. With `invert`, greys ramp towards black instead, so a dark theme keeps the silhouette
in `color` and flips the greys. Colored paints are kept. The raster cache key is
`(taxon, size bucket, color[-inverted])`. `format=json` ignores both parameters.
`format=svg` returns the recoloured markup with `image/svg+xml`, does not rasterise, and
ignores `size`. It is not cached, because the source SVG download is the main cost.

Tree rendering does not yet take a silhouette colour. The core `silhouette_svg` helper
is shared, so wiring it into the tree track is a follow-up.

### 20.12 Band configuration (option c)

Bands stay as one combined form, `display.tree.bands`. They are treated as data to
show on the tree, not as axes. A data-only API request can omit display keys, and any
display keys it includes (colour, font size) are ignored by the API. This avoids a
split between report YAML and display config, at the cost of carrying display keys in
the request when a full config is sent.

### 20.13 Spelling: `color`

`color` is the public spelling in identifiers, output keys, query parameters and
docs. `colour` and `colours` remain accepted as legacy config aliases. Species names
(for example `versicolor`) and `CARGO_TERM_COLOR` are unchanged. Rendered tree text
now reads "colored by".

### 20.14 Silhouette colour defaults and tree track colour

*Status: invert default done.* `invert` with no value is a flag, so `&invert` and
`&invert=true` both enable it. Previously a bare `&invert` failed to parse. When
`invert` is set and `color` is absent, the colour defaults to `#ffffff`, so the
silhouette stays visible on a dark background. An explicit `color` always wins.

*Status: tip colour done, key names and category ids confirmed.* Tree tips can take the
silhouette colour, and the colour can follow a category. The category source is option A:

- **A. Reference a category track field (chosen).** `tip_color_by` on the `phylopic`
  track names the `id` of a `category` track (default id: its field). The tip colour
  comes from that track's field category colours, so there is no extra fetch and the
  data stays in the tracks list as 20.12 decided. Parsing rejects an unknown id.
- **B. Legacy `cat` axis.** Reuse the report `cat` axis as the colour source. This
  needs a second fetch of the same field, and keeps the split that 20.12 removed.
- **C. Dedicated colour field.** A new `tip_color` band type. Adds a data concept
  that only colour uses.

Placement: both keys sit on the `phylopic` track entry, not on `display.tree`, which
keeps `TreeRenderOptions` unchanged. `color` (`#rgb` or `#rrggbb`) is the
fallback for every tip. A tip uses its category colour when `tip_color_by` is set and
that tip has a hex category colour, otherwise `color`. With neither, the
image is not recoloured. Recolouring goes through `silhouette_svg`, so greys follow the
same ramp as `/phylopic`. The API fetches SVG for any coloured track, on every style.

Naming (user-confirmed): the key is `color`, with `silhouette_color` rejected as a
legacy key. A category track takes an optional `id` (defaulting to its `field`), which
must be unique among category tracks. `tip_color_by` names a category `id`, so the same
field can back several category bands unambiguously. Parsing resolves the id to the
category track takes an optional `id` (defaulting to its `field`), which
must be unique among category tracks. `tip_color_by` names a category `id`, so the same
field can back several category bands unambiguously. Parsing resolves the id to the
category's field, and rejects an unknown id or a repeated id.

### 20.15 Per-track `count_rank`

*Status: implemented in the API (`report_types.rs`), tests passing.* `count_rank`
was report-level only. It is now overridable per track, for value tracks and per
stacked segment (user-confirmed scope).

- **Inheritance.** A value track or stacked segment uses its own `count_rank`, otherwise
  the stacked track's `count_rank`, otherwise the report-level rank. Missing all three is an error.
  Segments without a `count_filter` do not inherit it.
- **Node field naming.** The report-level rank keeps the field `descendant_count`
  (backward compatible). Other ranks use `descendant_count_<rank>`. A value track must
  name its field to match its effective rank, otherwise parsing errors with the expected name.
- **Fetching.** One ES aggregation per distinct rank. The report-level rank is always
  fetched when set. Other ranks are fetched only when a track uses them.
- **Rejected.** `count_rank` on any track kind other than value or stacked.

### 20.16 Colour palettes

*Status: implemented, compiles, clippy clean, 1018 genomehubs-query tests pass. Live render
check of a sequential palette is pending.* One palette model applies to every report
type and to per-track colours.

- **One key.** `palette` replaces `color_scheme` and `color_palette`. The old names remain
  as deprecated aliases, used only when `palette` is absent. The value is a registry name or a
  list of strict `#rrggbb` hex colours (shorthand and alpha forms are rejected).
- **Registry.** ColorBrewer (35 schemes, largest size of each) and the viridis family
  (magma, inferno, plasma, viridis, cividis; 9-stop approximations), as static tables in
  `crates/genomehubs-query/src/report/palette_data.rs`. `category10` is also available.
- **Categories.** Qualitative palettes give their fixed list, cycling past their length.
  Sequential and diverging palettes are sampled evenly at `i/(n-1)`.
- **Values and heatmaps.** A value track or heatmap uses a ramp-capable palette. Qualitative
  palettes cannot be used as ramps and fall back to the default two-colour ramp. A `colors`
  array remains valid as a custom ramp and takes precedence.
- **Priority.** A per-track `color` wins. Otherwise the track's own `palette` applies, and
  otherwise the report-level `palette`.
- **Per-track palette.** A track can name its own palette, so it does not need to list
  every colour. Binary tracks use the palette's first two colours (present, absent) when
  they give no `colors`. PhyloPic tracks reject `palette` with an error: set `color`, or
  use `tip_color_by` to take colours from a category track's palette.
- **Partial custom colours.** When a track gives fewer colours than its categories
  need, the remaining categories are filled from the track palette, then the report
  palette.
- **Consistency.** Tree tracks, tree categories, and arc rings (`vl_arc_rings`) resolve
  colours from the same `Palette`. The arc ring colour scale uses an explicit `range`
  instead of the former hard-coded `category10` scheme.
- **Docs.** `annotated_examples/` use `palette: category10`. The former `tableau10` was
  rejected by the code and is removed.
- **R palettes and hcl.** R's `grDevices` palettes are included (see the R palettes entry
  below). The `hcl.colors` palettes are included as a static table (see the hcl entry below).

## Suggested order

Tree work comes first. PhyloPic work follows once the tree path is stable.

1. 20.9 (collapsing in Rust core, including `tree_threshold` parsing)
2. 20.5 (tree and scatter fetch path, using the 20.9 aggregations)
3. Tree display of collapsed wedges (part of 20.9)
4. 20.7 (verification of the tree path)
5. 20.1 (stress test): skipped for this phase. Data assumptions are checked against the live API instead.
6. PhyloPic: 20.2, 20.3, 20.4, 20.8, then 20.6 (wiring for the PhyloPic functions)
7. 20.10 slices 1 to 3 (image references, then the spec builder moves to core with the `/phylopic` raster option). Slices 2 and 3 are implemented together.


## Decisions

- **PhyloPic cache location.** On disk under the user cache directory, so it
  survives CLI restarts. Commands: refresh, clear, ignore (see 20.4).
- **Tree paging unit.** By ES hits (500 per page). Paging by completed subtrees
  is deferred to a later phase, for dynamic tree building in a UI.
- **Page size.** Configurable for both tree and scatter.
- **Build reporting.** Every PhyloPic-bearing response includes the build tag,
  so the CLI can detect changes without an extra call.
- **Collapsing computed server-side.** Aggregations at the collapse rank, not
  leaf fetch-and-collapse (see 20.9).
- **Collapse on by default.** A full-tree request with bands returns a usable
  tree with no options.
- **Budget and rank both apply.** Rank or depth is the floor, leaf target is the
  cap.
- **Target clades respect the budget.** A target's children are not always
  drawn. Ancestors reserve room so a target can still open (decided in 20.9).
- **Per-branch depth.** Collapse depth varies across the tree rather than being
  fixed globally (decided in 20.9).
- **Default leaf target.** Height in px / 8 for trees; arc length / 8 for polar.
  Capped at `treeThreshold`.
- **Collapsed IDs.** Counts only. Member lists are a separate query.
- **Scatter.** An additional key, applied when points exceed `scatter_threshold`.
  Collapses on the taxon index. Other indexes always bin.
- **Leaf cap.** `treeThreshold`, not a server constant.
- **Map.** Deferred. Not in this phase.
- **Spec construction in core.** `build_plot_spec` moves to `genomehubs-query`
  so SDKs get a spec without an API call (see 20.10). Decided by the user.
- **Images by reference.** Specs carry image references, not embedded data URIs.
  The CLI or SDK resolves them through `/phylopic` (see 20.10). Decided by the user.
- **Raster format.** `/phylopic` returns SVG by default. PNG is an option, cached
  per size bucket (see 20.10). Decided by the user.

### 20.17 Report axes: object form only, optional for trees

- **Object form.** Axes are declared only as `axes: [{position, field, ...}]`.
  Legacy `x`, `x_opts`, `y`, `cat` and `cat_opts` keys are still accepted by the API
  for existing request bodies, but annotated examples no longer use them.
- **Trees need no axis.** Tree reports read only `position: y` entries as metrics and
  ignore other positions. Omitting `axes` is valid. Histogram and scatter still
  require `x`.
- **Nested `report:` section.** Report configs may nest their keys under a `report:`
  mapping, as the annotated examples and `examples/report/tree-query-leps.json` do.
  The API lifts that mapping to the top level before reading the report type.
  Without this, the type was missed and the histogram handler ran, which raised the
  `'x' axis` error for tree reports.

### 20.18 Per-track category palettes keyed by `id`

*Status: implemented; 1,020 genomehubs-query tests pass and clippy is clean.* Fixes a
case where `palette: viridis` on a category track had no effect.

- **Cause.** Category cells were coloured from the report palette and stored per field.
  A track's own `palette` only supplied its fallback colour.
- **Design.** Each category track colours its cells from its own palette
  (`category_track_palettes` in `tree_track.rs`), stored under the track `id`
  (`fieldColors[id]`). The `id` defaults to the field name. Two category tracks on one
  field therefore keep separate colours and legends.
- **Phylopic `tip_color_by`.** Names a category track `id`. Tips take that track's colours.
  The value is validated when tracks are parsed, so an unknown id is an error.
- **Phylopic `palette`.** Rejected with an error. The palette does not apply to silhouettes,
  so the error points to `color` or `tip_color_by` (see 20.19).

### 20.19 Binary palettes, R palettes, phylopic credit wrapping

*Status: implemented; 1,031 genomehubs-query tests pass and clippy is clean.*

- **Phylopic `palette` rejected.** `parse_phylopic_track` returns an error when the key is
  present. Silhouettes take colour from `color` or `tip_color_by`.
- **Binary `palette`.** When a binary track names a palette and gives no `colors`, present
  and absent take `palette.colors(2)`. For a sequential palette these are the low and high
  ends. A binary track with no palette keeps the theme colours, so existing output is
  unchanged. An explicit `colors` always wins.
- **R palettes.** `rainbow`, `heat.colors`, `terrain.colors`, `topo.colors`, and
  `cm.colors` are generated with R's `grDevices` formulas (HSV, rounded as R does). The
  colours depend on the count requested, as in R, so they are not sampled from a fixed
  table. Each palette is looked up case-insensitively after ColorBrewer and ramps.
  `rainbow` and `topo.colors` are qualitative and cannot be ramps. `heat.colors`,
  `terrain.colors`, and `cm.colors` can. Unit tests compare the output with R for
  several counts.
- **hcl.colors (static table).** All 115 palettes from `hcl.pals()` are stored as nine
  stops each, generated once with `hcl.colors(9, name)`. Nine stops match the viridis-family
  ramps. A static table avoids porting the HCL maths. Palettes are grouped by kind
  (qualitative 9, sequential 70, diverging 36, from `divergingx` and `diverging`). Names
  need an `hcl.` prefix (for example `hcl.Blues 3`). The prefix prevents collisions with
  ColorBrewer and ramp names such as `Blues`, `Viridis`, and `Cividis`.
- **Credit wrapping.** The phylopic credit footer is top-anchored. Credit text is split into
  rows at word boundaries to fit the canvas width, and each row is drawn at its own y
  position. The canvas grows by the number of rows. The estimate uses a conservative 0.6 em
  average glyph width, so the footer may be slightly taller than needed but should not
  overflow.

### 20.20 Collapse keeps phylopic and category levels; collapsed clade silhouettes

*Status: implemented; genomehubs-query (1,034) and genomehubs-api (252) tests pass, and
clippy is clean. Verified live on Lepidoptera with a family-tip tree, `tree_threshold: 30`.*

- **Retained ranks.** Monotypic collapse keeps any rank named by a phylopic track, a
  category track, or `count_rank`, so these levels survive collapse. Before this fix,
  collapse removed category-rank nodes and dropped their `catLabels`.
- **Binary and keyword summaries.** Collapsed tips now summarise keyword attributes from
  their children. Previously a binary track on a collapsed tip had no value, so every
  collapsed tip was drawn as absent. Binary uses "any": a collapsed clade is present if any
  descendant has the attribute.
- **Representatives for silhouettes.** A collapsed clade carries up to
  `REPRESENTATIVES_PER_TIP` (3) sampled taxon ids in `representatives`. Only fetched when a
  phylopic track is present. Sampling uses an even spread over the first 30 direct children
  in taxon-id order, not over the whole clade. This is an approximation. Representatives are
  direct children only, so a family collapsed to genera may need a genus-level probe.
- **Probe order.** A collapsed tip above the phylopic rank is probed by its own id first,
  then its representatives in order, and the first image found is used. Ancestor-only
  matches are still misses.
- **Live result.** Of 24 collapsed clades, 16 received a silhouette. Category colours
  (`assembly_level`) and silhouette colours (`tip_color_by`) both carry through collapse.
  The binary track shows both present and absent.
- **Colour precedence.** When a phylopic track sets `tip_color_by`, its category colour
  overrides the track's `color`. Confirmed as the intended rule.
- **Not yet covered.** A `phylum` category on this tree has no values with or without
  collapse, so it does not test colour retention. Use a field that has values.



### 20.21 Tip label track (implemented)

Labels can be an entry in `display.tree.tracks`, so their band position is set by the list.
When a label entry is present, `display.tree.band_order` is ignored.

- **Entry.** `kind: label`, with keys `width_px` (label band width; replaces the automatic
  width and `tip_label_width` for this track), `font_size_px` (overrides `font_size` for the
  tree), `align` (`left` or `right`; rect trees only), and `tip_color_by` (a category track
  `id`, as for phylopic). Label colour follows the same precedence as phylopic: `tip_color_by`
  overrides the default text colour. Leaves without a category colour keep the text colour.
- **Position.** Tip tracks listed before the label sit tip-side of it. The value band follows
  them, then the label, then any tracks listed after it. The axis is always last, outermost.
- **Right alignment.** On rect trees, `align: right` right-aligns each name against the label
  band's outer edge. Leaders still run to the label column's start.
- **Polar.** `align` works on `circ` and `radial`. `left` (the default) anchors names at the
  inner edge of the label band, so the outer edge is jagged. `right` anchors them at the outer
  edge, so the outer edge is smooth. Leaders always end at the inner edge. `label_orientation`
  still decides how names are set, and the label band sits where its list position puts it.
- **Leader lines.** Set `leader_width_px` (default `1`) and `leader_dasharray` (default `[2, 3]`;
  `[]` for solid; entries must be non-negative numbers with a positive sum). Leader colour is
  the `leader` theme role, as for other colour controls.
- **Limits.** One label entry per tree. Leave it out to keep the existing `band_order` behaviour.
- **Open.** With no tracks before the label, the value band sits at the tips and the label
  sits outside it. Confirm that this is the wanted order.

### 20.22 Histogram categories, y-scale and top legend (implemented)

- **Case folding.** Category values match case-insensitively in the query (`build_by_value_agg`
  issues one `terms` filter per case group, via `fold_case_groups`) and in labels (the first
  spelling wins). `scaffold` and `Scaffold` form one series.
- **Order.** The cat axis `values` list (plain strings or `{value, label}`) sets series order.
- **`y_scale: proportion`.** Each bin is normalised to 1.0. `raw_count` keeps the original
  count. The y title defaults to "Proportion" and ticks to `.0%`. `y_axis.number_format`
  overrides the tick format. Without a cat axis it only changes the axis title and format.
- **Palette.** `display.palette` now applies to histogram series, so bars match the legend.
- **`legend: top`.** Draws the arc-style legend (swatch, name, and count when `legend_counts`
  is true, default on) as a pixel-space row above the chart via `vconcat`. `legend: right`
  keeps the compact Vega legend. The legend is built by the shared
  `report/legend.rs` module, which the arc report also uses. Right-aligned names, taller
  colour bars and row wrap match the rainbow arc. Tree is special-cased; map is deferred.
- **`legend_counts`** lives under `display.histogram` (not `display`).
- **Cumulative + proportion ("combined mode").** `histogram.per_bin` (default `true`) selects
  the normalisation. `true`: each bar is normalised to its own total, so every bar sums to 100%.
  `false`: values are divided by the grand total, so the final bar reaches 100%. `per_bin` is
  ignored for non-cumulative or non-proportion charts.
- **Open.** Scatter `legend: top` and shared axis formatting are planned next (see 20.23).

### 20.23 Scatter legend and shared axis formatting (implemented)

- **Shared helpers.** The category and axis helpers are generic and used by histogram and
  scatter: `category_names`, `category_totals`, `set_category_color_scale`,
  `style_numeric_axis`, and `style_category_legend`.
- **Scatter styling.** `style_scatter` applies `display.number_format` to quantitative x and y
  encodings, through `style_numeric_axis`. Log scales use raw values, so no exponent labels
  appear. `display.legend: top` draws the shared arc legend. The scatter legend has no counts
  because points carry none.
- **Case folding for scatter points.** The raw point builder in `fetch_raw_point_data`
  matched categories exactly, so `Scaffold` and `scaffold` split into two series. It now
  matches `cat_labels` ignoring case via `scatter_point_cat`, matching the bucket path.
- **Verified live.** A `legend: top`, viridis, `number_format: ".2s"` scatter with an
  `assembly_level` category renders four merged categories, a shared-style legend, and axis
  ticks such as `1.6G` and `15k`.

### 20.24 Category consolidation and raw scatter points (implemented)

- **One category core.** Case folding, aliases (`fixed_values` groups) and display labels
  live in `crates/genomehubs-query/src/report/cat_alias.rs` (`group_for`,
  `fold_case_labels`, `range_labels`, `numeric_bucket_labels`). Tree, histogram, scatter and
  bounds code call it, so there is no per-report reimplementation. `rank_display_labels`
  maps rank taxon IDs to names for histogram and scatter.
- **Numeric categories.** Numeric categories are bucketed by value range on tree, histogram
  and scatter. Labels are formatted as `a to b` (the histogram separator changed from
  `" to{}"`).
- **Root cause of dropped numeric scatter.** `c_value` is ES type `half_float`, which
  `infer_value_type_async` did not recognise. It defaulted to keyword, so the numeric
  category was silently dropped. `value_type_for_es_type` maps it to numeric. Attribute
  reads (`find_attr_numeric`) now include `half_float_value`.
- **Raw scatter points support rank and numeric categories.** `fetch_raw_point_data` takes a
  `RawCatSource`, which resolves a point's category key the same way as the aggregated
  path. Rank points use the lineage ancestor ID, and numeric points use the bucket key.
  Keys match `cats` and `by_cat`. A rank point with no lineage ancestor is dropped when
  `show_other` is false, and a keyword point with a missing attribute is now dropped in
  that case as well. Both are behaviour changes.
- **Raw point size is capped at the ES window.** `RAW_POINT_WINDOW` (10,000) caps
  `scatter_threshold` for the raw fetch. A larger threshold previously produced an ES
  `Result window is too large` 400, which was swallowed and returned no `rawData`. The
  failure is now logged with `tracing::warn!`. Raw points remain all-or-nothing: they are
  fetched only when total hits fit within the effective limit.
- **Verified live.** Rank categories (`order`) return raw points keyed by ancestor ID,
  with `other` present and names in `cat.tick_labels`. Numeric `c_value` returns raw points
  keyed by bucket start, matching `cats`.
- **Open.** The map path still uses the keyword-only `resolve_cat_label` and is untested.
  Scatter z-value size, point shape, and tufte-style collapse above `scatter_threshold` are
  planned in 20.25.

### 20.25 Scatter size channel, shape and clade collapse (complete)

Implementation status:

- **Legend labels.** Legend text shows scientific names (`cat_label`), while matching stays on
  the taxon ID (`cat`). Top grid labels and right-legend `labelExpr` both use the names.
- **Size legend mid.** Three rings: min, mid, max. The mid is geometric (`sqrt(min*max)`) on
  log scale and arithmetic on sqrt scale.
- **Deferred to Phase 21.** API-side slopes (per kite, per category and per dataset, replacing
  sample points). Slope display. These are not part of Phase 20.

- **Done.** Geometry and statistics in `scatter_collapse.rs`. Kite outline in Rust
  (`kite_outline`). Group stats endpoint in `genomehubs-api` (`scatter_collapsed.rs`). Vega-Lite
  glyph layers in `scatter_glyphs.rs`. `point_shape` (dot, ring, square, cross). Axis number
  formats apply to every layer.
- **Dataset-wide outliers.** Kites are not split into sub-kites. Outliers come from the scatter
  bins, not from each kite. Occupied bins with no kite coverage (per category, when the
  category is a keyword group) are searched with one ES request. Each uncovered occupied cell
  is its own region, so an outlier far beyond the kites is reached even when it is the only
  point in its direction. Each region is a filter aggregation with `top_hits` sorted by
  `taxon_id`. Budget is `scatter_threshold / 20`. Each region gets up to a floor of 3
  (`REGION_FLOOR`), and the rest is shared by population across open regions, with at least one
  per region. Regions are then evenly spaced if there are too many. Outliers are drawn as filled
  diamonds. Keyword coverage matches categories case-insensitively, and a point kite (count 1)
  covers the bin containing it. Rank categories are keyed by lineage taxon ID everywhere (group
  `category.value`, outlier `category`, point `cat`, colour domain). The scientific name is
  display-only (`category.label`, `category_label`). The "other" category searches every raw value
  outside the listed groups (`must_not` terms). Known limit: contiguous-bin merging is not
  implemented.
- **Histogram top edge.** Numeric histogram scripts cap values just below the domain maximum
  (`histogram_script` in `agg.rs`), so the maximum falls in the last bin. The grid keys are then
  the bin edges and the final key equals the domain maximum. Boundaries use the keys directly,
  with no extra right-hand step. Sqrt scale is unchanged. Category numeric histograms are not
  yet covered.
- **Outliers by distance.** Outlier regions are the occupied bins outside every kite, searched
  as one `should` filter. Each region's bounds are converted from scaled to raw values before the
  ES range (`raw_span`), since ES stores raw values. Four `top_hits` sorts (lowest and highest on
  each axis) return the points furthest from the rest, so the edges come first. Each sort is
  limited to `outlier_budget / 4`, and a taxon found by more than one sort is kept once.
- **Sample approximation.** Each collapsed group returns its first 50 points by `taxon_id`
  (not random), so kites are an approximation. `collapse_threshold` is limited to 1..=50 so
  that every group at or below the threshold has a complete sample.
- **Category colouring.** Collapsed markers and kites take their group's category colour, using
  the same `collapsed_values` (`range` | `mode`) options as tree collapsed tips. Keyword
  categories fold through `cat_alias`. Mixed groups are grey under `range`. Mixed tree tips are
  deferred.
- **Options.** `collapse_rank` restricts grouping. It must be no finer than the query rank.
  `collapsed_shape`, `marker_scale` (sqrt | log), `collapsed_min_size` and `collapsed_max_size`
  (px diameters), `kite_shape`, and `slope_opacity` control the glyphs.
- **Legends.** The size legend ("Points per group") shows three rings: the smallest group, one
  rounded mid value and the largest, with no zero key. With `legend: top` it is oriented as a
  single horizontal row beneath the category grid. The category colour legend is kept on the
  glyph layers so `legend: right` shows it, and `legend: top` moves it into the grid.
- **Deferred.** The z-size channel and its legend, `point_size` and `max_point_size`
  scaling for raw points, and the rainbow-arc legend across histogram, rainbow and scatter.

Design decisions confirmed with the user:

- **z-value size channel.** An optional `z` axis (`position: z`) carries a raw attribute value.
  It is never aggregated. Its min and max come from the raw values, for scaling only. The
  axis spec has a user-definable `scale` of `linear`, `sqrt` (default) or `log`, the same
  scale option as the histogram y axis. Area is proportional to the scaled value (`sqrt`
  default).
- **Size legend.** When `z` is set, the legend has a size entry with example circles at min,
  mid and max z values. The labels use `display.number_format`.
- **Size options.** `point_size` is the smallest size when `z` is set, and the single size
  when it is not. The new `max_point_size` is the largest size used by `z`. Both are in
  `display`.
- **Shape option.** `display.point_shape` takes `dot` (default), `ring`, `square` or `cross`.
  It applies to every scatter point, including collapsed-clade outliers.
- **Collapse above `scatter_threshold`.** Replaces revert-to-bin. The default grouping is
  phylogenetic (taxon, assembly or sample index, via lineage). Category grouping is an option.
  Collapse runs per group, and each group has two summaries, both drawn:
  - **Tufte rangefinder.** Median, inner and outer quantile bands.
  - **Kite (blobtoolkit style).** A median cross. Its major axis is oriented to the main
    correlation of the core points (PCA). Lines run from the median out to confidence
    intervals along each axis. A bounding box is formed by four lines that join the ends of
    the perpendicular lines. Outliers outside the box are drawn as individual points.

Decisions on the open points:

- **Clade granularity.** Defaults to the same granularity as trees. A `collapse_rank` setting
  overrides it.
- **Overflow mode.** `scatter_overflow: bin | collapse` keeps bin as an option. Collapse is the
  default during development. The final default will be chosen from performance measurements.
- **Quantile level.** One lower value, `collapse_quantile`, with a default of `2.5`. The
  rangefinder and kite use `collapse_quantile` and `100 - collapse_quantile`. For example,
  `collapse_quantile: 25` gives the 25/75 bands.
- **Minimum group size.** `collapse_threshold`, default `10`. A group with 10 or more points is
  collapsed. Smaller groups are drawn as points. The setting is user-settable.
- **Kite geometry.** Computed in Rust and returned as geometry, so the SDKs and the plot builder
  do not reimplement it.

Design for wide-range groups (not yet implemented):

- **Exists filters.** The API adds an existence check for every axis field to scatter and
  histogram queries before counting or fetching points. Population, bucket totals and groups
  then share one denominator, and groups with no coordinates are removed at source.
- **Log-space statistics.** For log-scaled axes, quantiles and medians are computed on log10
  values. Kites are drawn in log coordinates.
- **Spread limit.** A group is wide when its quantile band (`collapse_quantile` to
  `100 - collapse_quantile`) exceeds one tenth of the axis extent, measured in log10 units.
- **Sub-kites.** A wide group is split by recursive median on its log values. Each half is
  split again until every part is within the limit. Parts smaller than 5 points are merged with
  a neighbour. Splitting follows the data distribution, not the taxonomy.
- **Small groups.** Groups under 10 points fall back to individual points. This applies when a
  wide group is too small to split.
- **No whiskers.** Wide groups are not drawn as whisker and median marker.
