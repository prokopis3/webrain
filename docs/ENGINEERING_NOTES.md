# Engineering notes

Internal, non-normative notes that outlived the retired planning documents
(`PERF_AUDIT`, `PLATFORM_EXPOSURE_PLAN`, `TILE_PARSING_PLAN`,
`SERP_CLAIMS_REVIEW`, `CHAT_CAPABILITIES`, and the old architecture/agent
guides). They record **measured constraints and decisions**, not current
benchmarks for every machine. Re-measure before quoting a number, and verify
the referenced code before treating a note as a contract.

## 1. Memory and tab budget

Measured 2026-11-19 on Windows, 32 GB, headless Chrome, release build, a 4 KB
fixture page (source of `PER_TAB_MB` in `webrain-core/src/backends/cdp.rs`):

| tabs | urls | wall | rows/s | driver peak | browser delta |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 100 | 9.2 s | 10.9 | 11 MB | 85 MB |
| 4 | 100 | 3.1 s | 32.3 | 12 MB | 271 MB |
| 8 | 100 | 3.0 s | 33.4 | 12 MB | 514 MB |
| 16 | 100 | 3.0 s | 33.5 | 13 MB | 986 MB |
| 32 | 100 | 4.3 s | 23.2 | 13 MB | 1.84 GB |

- Throughput saturates around **8 tabs**; 32 tabs were slower than 16 for
  ~1.8 GB instead of ~1.0 GB. Past saturation, tabs buy memory and latency.
- Seed every budget with **~56 MB per browser tab**; the first tab costs
  ~85 MB, then +55–60 MB per added tab.
- The driver stays flat at **11–13 MB**, evidence that batch rows stream rather
  than accumulate per page. The reply body, not the tabs, is the memory hog at
  large URL counts; responses are capped/backpressured.
- Under 12% free memory the batch path halves workers instead of letting the OS
  kill a renderer. `PER_TAB_MB` and the hard tab ceiling live in
  `webrain-core/src/backends/cdp.rs`.
- Extraction, no browser (`cargo bench -p webrain-core --bench extract`):
  10,000 records in **92 ms** (autoschema), **125 ms** (4-field schema),
  ~**14 ms** (BM25 top-20) — ~80–110 K records/s. A batch's time is the browser,
  not the parser.

## 2. Tiles, vision, and PDF routing

Measured 2026-11-03 on a 804×1246 page, Chrome CDP, local Qwen3-VL-2B:

- One whole-page capture: **103 ms / 145 KB**. Two 900×1200 tiles:
  capture+crop+write **499 ms / 339 KB on disk**. Tool reply: **226 bytes**
  versus ~1.87 MB if the images were base64 — context, not CPU, is the win.
- Capture **once**, crop locally, and let vision consume tile **paths**. At small
  tile counts PNG decode/re-encode costs more than the clip it replaces; the
  path wins on round trips and context.
- The local 2B can emit a preamble before its answer; prompts must ask for the
  output directly and callers must tolerate one leading line.

PDF benchmark, 9-page arXiv paper, same local vision model:

| path | wall | output |
|---|---:|---:|
| text `op:extract` | **5.2 s** | 32,401 chars |
| tiles + vision | **157.9 s** | 17,330 chars |

- Vision was **95.6%** of the tiled path; tiling was 1.4%.
- Route, don't parallelise: extract text first, then render + vision only for
  pages whose text layer is empty/short or that carry a table/figure. On this
  paper that was 1 of 9 pages (page 7: 0 text chars, vision read 2,133) — ~16 s
  instead of 152 s, with better coverage than either path alone.
- `llama-server` is single-slot, so parallel page calls mostly queue.

## 3. Shared-instance and HTTP exposure

Credential values and browser profiles are **process-global**, not per-session.
A container serving multiple tenants must not expose stateful operations.

- `WEBRAIN_NO_STATE=1` refuses the stateful tools (`vault*`, `launch`, `login`,
  `session(op=login)`) through **one dispatch guard**, not per-tool guards.
- `WEBRAIN_HTTP_TOKEN` requires `Authorization: Bearer <secret>`; unset/empty
  keeps local behaviour. `GET /health` stays unauthenticated for probes.
- The HTTP server defaults to loopback and warns if bound to a non-loopback
  address without a token. `/readyz` was deliberately **not** built: CDP
  backends attach per session, so a listening process is ready; add it only
  when a real warm-up step exists.
- SIGTERM drains in-flight work, closes tabs and exits, so scale-in does not
  lose batch work.
- Keep the tab ceiling and reply-body bound in place for shared instances: one
  tenant must not be able to exhaust another's memory or worker budget.

## 4. SERP truthfulness

The `webrain_serp` machinery is real, but `engine=auto` is not “three engines
over HTTP”. Current code (`webrain-core/src/serp.rs`):

- `AUTO_HTTP_ENGINES = [duckduckgo, bing]`; DuckDuckGo is first.
- Google and Brave are **browser-rendered** (`AUTO_BROWSER_ENGINES`) and join
  `auto` only when a backend is attached; otherwise they report `skipped`.
- `filter_relevant` drops results that share no significant query token, per
  page and again at the merge. This is why a junk Bing page cannot dominate the
  final list.
- Replies carry `per_engine` (`status: ok|empty|skipped`, `count`) and the
  winning `source` after fallback.

Demos should use `engine=duckduckgo` for reproducible output. `auto` is a
best-effort merge, not a claim that every engine answered. `limit` is clamped
to **1..=100**.

## 5. Docs site constraints

The public docs are Mintlify pages; only files in `docs.json` navigation are
published.

- **Sanitizer:** strips `<canvas>`, `<circle>`, `<line>`; use DOM divs + CSS
  animation for the custom landing. JSX string expressions inside `<code>` can
  be dropped; fenced or inline code copies correctly.
- **Typographer:** converts `--` to em dashes in prose; keep commands in code
  spans/fences.
- **Orphan guard:** every `.md`/`.mdx` under `docs/` must be in `docs.json` nav
  or in `docs/.mintignore`. `check_docs_orphans.py` enforces this in CI, so
  internal notes never get published by accident.
- **Assets:** landing images are WebP; JS/CSS is pinned to a commit, not a
  moving CDN branch.
- **One fact, one home:** the tool count lives in `webrain-mcp/src/tools.rs`
  (`list_tools()`); the architecture map lives in the root `ARCHITECTURE.md`.
  Capability-driven claims only — never claim a challenge path the runtime does
  not provide.
- User-facing changes get a `docs/changelog.mdx` entry in the same PR.

## 6. Chat is optional, and its boundaries are upstream

`webrain chat` is behind the `chat` feature and can be omitted from static/musl
builds. As measured on `copilot-sdk` 2.0.1 (2026-11-23):

- `assistant.message_delta` carries only `{deltaContent, messageId}` — no agent
  or parent id — so a streamed worker line cannot be attributed while it
  streams. Re-filing needs per-message buffering; it is deferred, not promised.
- MCP sampling is handled as the protocol's reject: the hang is gone, but the
  completion is not run. The typed path cannot carry it because
  `McpExecuteSamplingRequest` is an empty struct.

Re-check these before relying on them; the SDK moves.

## 7. Deliberate non-goals

- No Python core or Python stealth sidecar; challenge handling is native (vault
  + TOTP) and interactive CAPTCHAs need a human in the headed browser.
- No parallel tile pages just to use cores: `llama-server` is single-slot.
- No `/readyz` without a real warm-up step.
- No second copy of the tool surface: `.github/skills/` is contributor-only;
  `skills/webrain/` is the shipped bundle.
