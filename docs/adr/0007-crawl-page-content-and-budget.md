# ADR-007: crawl page text — keep it whole until dedupe, cap it at reply

- **Status:** Accepted (2026-12-10)
- **Project:** webrain
- **Related:** `webrain-core/src/engines.rs` (`fetch_page_session`, `crawl_http`),
  `webrain-mcp/src/tools.rs` (`cap_crawl_content`, `apply_crawl_budget`),
  `webrain-core/src/simhash.rs`

## Context

`webrain_crawl` needs two things from a page that pull in opposite directions:

1. **Near-duplicate detection** (`dedupe_pages`) needs the whole page text. SimHash
   over word 3-grams is only stable when it sees the document, not a prefix.
2. **The MCP reply** must stay bounded. There is no streaming response in this
   build, so the reply body — not the tabs — is the memory hog (the driver sits at
   11–13 MB across 1–32 tabs; `docs/ENGINE_NOTES.md` §1).

The parallel browser crawl and both HTTP crawl paths solved (2) by truncating
`PageResult.content` to 3 000 chars **at collection time**. `dedupe_pages` then
fingerprinted that prefix. Two distinct products under a shared 3 KB header
therefore hashed identically and the second was silently dropped; the serial
browser path (which kept full text) kept both, so the same crawl behaved
differently at `concurrency: 1` and `concurrency: 4`.

Separately, the crawl reply was exempt from `apply_response_budget` entirely:
5 000 rows × 3 KB of text plus a `links` array per row could exceed the 8 MB batch
budget with no `rows_truncated`/`bytes_returned` signal.

## Decision

- **Keep the full page text until after dedupe.** The three collection-time
  `take(3000)` caps are removed; the serial path already behaved this way.
- **Cap at reply time, after `dedupe_pages`.** `cap_crawl_content` trims each
  row's `content` to 3 000 chars and reports `content_truncated_pages`.
- **Apply the reply budget to crawl rows.** `apply_crawl_budget` counts
  `page.content` and `links` per row and blanks the payload of rows past
  `WEBRAIN_RESPONSE_BUDGET` (default 8 MB), keeping `url`/`title`/`error`, and
  reports `rows_truncated` and `bytes_returned`.

## Consequences

- `dedupe_pages` is now concurrency-independent and prefix-safe.
- A crawl reply cannot exceed the batch reply bound; a caller can see that rows
  were cut and how many pages were content-capped.
- The internal `SpiderResult` (checkpoint JSON, `cache_dir` entries) now stores
  full page text. The serial path already did, so this is a consistency fix, not
  a new memory class; `cache_dir` is a development aid, not a production store.
- **Behavior change:** the browser crawl returns at most 3 000 chars per page.
  That matches what the HTTP paths already returned. Callers that need the full
  text of one page should use `webrain_read` / `observe` for that URL.
- Dedupe still runs before the cap, so a resumed crawl (fingerprints recomputed
  from the checkpoint's full text) sees the same documents.

## Alternatives considered

- **Keep the cap and hash `content + length`.** Cheap, but two capped pages of
  equal length still collide, and any short page under the cap is unaffected while
  the dangerous long-page case remains.
- **Fingerprint at fetch time and carry it in `SpiderResult`.** Correct and keeps
  checkpoints small, but adds a field to a serialized public struct and loses the
  fingerprint on resume/cache replay unless it is persisted too. The reply-cap
  approach fixes both at once with less surface.
- **Raise the cap to a large number.** Moves the collision point; does not remove
  it, and makes the reply unbounded again.
