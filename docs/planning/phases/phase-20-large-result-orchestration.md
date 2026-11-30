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

## Suggested order

1. 20.1 (measure)
2. 20.2 (version check, independent, can ship first)
3. 20.3 and 20.4 (PhyloPic batch and CLI cache)
4. 20.5 (paged tree and scatter)
5. 20.6 and 20.7 (wiring and verification)

## Decisions

- **PhyloPic cache location.** On disk under the user cache directory, so it
  survives CLI restarts. Commands: refresh, clear, ignore (see 20.4).
- **Tree paging unit.** By ES hits (500 per page). Paging by completed subtrees
  is deferred to a later phase, for dynamic tree building in a UI.
- **Page size.** Configurable for both tree and scatter.
- **Build reporting.** Every PhyloPic-bearing response includes the build tag,
  so the CLI can detect changes without an extra call.
