# Phase 20: Large-result orchestration and PhyloPic client cache

Status: planned. Not started.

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
2. **PhyloPic probes run sequentially.** `attach_tree_phylopics` in
   `crates/genomehubs-api/src/report/tree_phylopic.rs` loops `plan.next_probe()`
   and awaits `probe_image` for each probe. Every probe is a network lookup, so
   this stage adds time proportional to the number of probed taxa.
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

- Phase 19 recolours silhouettes only on rotated tracks. Their markup is the only
  part Vega can style, through the `silhouette` theme role on the rotated group's
  `fill`.
- Fetch and store the SVG markup for every PhyloPic track, not only rotated ones.
  Embed upright images as data URIs through the same rewrite, so the dark theme
  can recolour all silhouettes.
- Depends on the fetch changes in 20.3 and 20.4. Do this with them, not before.
- Test: upright and rotated images both carry the theme fill. Only the markup
  source changes, so a `url`-only record still renders unchanged.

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
  group tip (`parent_id`, `direct_descendant_count`, `species_count`).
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
  `speciesCount`. Hidden children are returned in `collapsedGroups` as
  `{parentId, directDescendantCount, speciesCount}`.
- `collapse_monotypic` is a display convenience. It is not replaced by collapsing
  and may run before or after it.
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
- `speciesCount`: number of species under it.
- `minDistanceToTip` and `maxDistanceToTip`, for wedge width and depth.
- One aggregate per requested display (counts, bands, stacked, heatmap). Each
  is computed from the same field and band definitions as the expanded
  leaves, so a collapsed node renders with the same legend.
- Member taxon IDs: not returned, only the count is. A separate query lists
  members when needed.

**Display**

- Tree: a collapsed tip is drawn as a wedge whose angular or vertical width is
  scaled by `speciesCount`, or by `directDescendantCount` where that is the
  intent. Expanded tips keep their current width.
- Scatter, taxon index: an additional key, applied only when the point count
  exceeds `scatter_threshold`. It switches the overflow from binning to
  collapsing. Collapsed clades draw one marker at the summary value, sized by
  `speciesCount`. The binning path is kept. Other indexes ignore the key and
  always bin.

**Tests**

- Unit (Rust core): the expansion loop reaches the leaf target without
  exceeding it, expands targets first, and conserves `speciesCount` between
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

## Suggested order

Tree work comes first. PhyloPic work follows once the tree path is stable.

1. 20.9 (collapsing in Rust core, including `tree_threshold` parsing)
2. 20.5 (tree and scatter fetch path, using the 20.9 aggregations)
3. Tree display of collapsed wedges (part of 20.9)
4. 20.7 (verification of the tree path)
5. 20.1 (stress test): skipped for this phase. Data assumptions are checked against the live API instead.
6. PhyloPic: 20.2, 20.3, 20.4, 20.8, then 20.6 (wiring for the PhyloPic functions)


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

