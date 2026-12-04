---
date: 2026-12-03
agent: GitHub Copilot
model: unspecified
task: Batch ES requests in the planned tree fetch to reduce round trips
files_changed:
  - crates/genomehubs-api/src/report/report_types.rs
  - crates/genomehubs-api/src/report/tree_fetch.rs
---

## Task summary

The top-down planned tree fetch sent one ES request per parent batch and one per
count chunk, each awaited in turn. This step batches them into `_msearch` calls so
each phase of a level is a single round trip.

## Key decisions

- **Shared count body and parser:** the candidate-ID count query was split out of
  `fetch_descendant_counts` into `candidate_count_body` and
  `parse_candidate_counts`. The tree driver can then send several count chunks in
  one `_msearch`. Behaviour of `fetch_descendant_counts` is unchanged.
- **Per-round child batching:** `fetch_children_batched` sends every pending parent
  batch in one `_msearch`. Pages that fill up continue in a later round from their
  `search_after` cursor. A failed first-page batch is still halved, as before.
  Cursor pages are not halved, because that would lose pairs.
- **Level cost:** a level is at most four round trips (children, counts,
  grandchildren, counts). Extra trips only occur when a page is full.

## Measurements (Eukaryota 2759, genus, planned at 400)

- Before: about 21 s, 488 nodes, 139 042 root count, exact conservation.
- After: about 21–26 s, same nodes and conservation.
- Of the run, 109 `_msearch` calls took about 17.8 s in total. About 10 s of that
  is the few large count batches over roughly 140k genus IDs. The rest is about
  100 small per-level calls at about 60–70 ms each.
- Conclusion: batching removed the fan-out within each level, but the top-down
  walk still needs one set of requests per tree depth. Count-query cost on large
  ID sets now dominates the batched phases.

## Verification

- `cargo fmt --all`, `cargo clippy -p genomehubs-api --all-targets -- -D warnings`
  pass.
- `genomehubs-api` unit tests: 218 pass.
- `tests/e2e_scatter_axis_types` needs a live API. It fails with connection refused
  when the server is stopped, which is expected and unrelated.
