# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Security

- **Security audit remediation.** Hardened loopback listeners with Host/Origin
  and JSON content-type gates, bound MCP HTTP sessions to their owning caller,
  validated session/vision/conversation path inputs, closed the chat path-fence
  symlink gap, rejected yt-dlp option-shaped targets, bounded PDF/gzip
  decompression and download filenames, and blocked preview/custom-provider
  SSRF and environment-key exfiltration paths.

### Added

- **Harness benchmark runner and local results (ADR-008 step 6).**
  `bench/harness/run.mjs` (Node, no deps) serves 20 local fixture tasks across
  static extraction, pagination, JS rendering, shadow DOM/iframe and
  consent/challenge walls, and runs them through three arms: 19 MCP tools,
  `exec`, and CLI + `webrain-harness`. Raw JSON is in
  `docs/benchmarks/`. Local 20-task × 3-arm × 3-rep run: **all 60/60 for the
  19-tool and CLI arms**; `exec` was **59/60** on the first pass (one
  DeepSeek `fetch failed` before a final answer) and **60/60** after raising
  the harness transport retries from 3 to 5 (rerun in
  `docs/benchmarks/harness-local-3rep-arm-b.json`). Mean total tokens: **40 502
  (19 tools) vs 2 625 (`exec`, −93.5 %) vs 6 750 (CLI + skill,
  −83.3 %)**; mean tool calls 1.9 / 1.5 / 1.7; mean wall 4.4 / 3.4 / 6.5 s.
  Hermetic 5-task CI subset × 3 reps: 15/15 each arm, mean tokens 27 673 /
  1 900 / 4 808. The `exec` schema lists its available ops and an example.
- **`exec` opt-in mode (`WEBRAIN_MCP_MODE=exec`, ADR-008 step 3).** One
  tool schema, `{steps:[{op,args}], stop_on_error?}`, runs normal webrain tool
  calls sequentially through the existing dispatcher on one routed session
  (top-level `session_id`/`Mcp-Session-Id`; per-step `session_id`, nested exec,
  and session open/close/list are rejected). Per-step results/errors are kept,
  `stop_on_error` defaults to true, programs are capped at 64 steps, and oversized
  step results are replaced with a `truncated` marker under the response budget.
- **`cdp` opt-in raw CDP escape hatch (`WEBRAIN_CDP=1`, ADR-008 step 4).**
  `{method, params}` on the routed session; allowlisted domains only (`Page`,
  `DOM`, `Runtime`, `Network`, `Emulation`, `Input`, `Accessibility`, `CSS`,
  `Log`, `Target`, `Fetch`, `Storage`, `Performance`, `Overlay`), explicit
  deny list wins (`Browser.close/crash/restart`, `Target.closeTarget`,
  `Target.disposeBrowserContext`, `SystemInfo.getProcessInfo`,
  `ServiceWorker.stopAllWorkers`), cookie/auth-shaped reply fields are redacted,
  and calls are audit-logged. Hidden and refused unless the flag is set.
- **Bundled `webrain-harness` skill** (ADR-008 step 2). A CLI-first, code-first
  companion to the 19-tool surface: write small helpers under `./helpers`, run
  them with `webrain tool` (`webrain tool eval '{"js":"@helpers/x.js"}'`,
  `webrain tool batch op=eval`), and loop in the shell instead of loading tool
  schemas into the prompt. Ships three recipes — static extraction with `scrape`,
  a JS-rendered page with a saved helper, and an authenticated persistent profile
  with `webrain launch`/`webrain login`. Install with `webrain install skills`;
  read via `guide(topic="skill:webrain-harness")`. It also documents the
  Medium-style Cloudflare workaround: a plain-HTTP read can be blocked, while real
  headed Chrome on a clean persistent profile with `WEBRAIN_STEALTH_NOISE=0`
  reads the page via `webrain read --browser`.
- **LobeHub plugin manifest and root MCP metadata** — committed `lhm.plugin.json` (LobeHub listing `prokopis3-webrain`, version 0.25.0, 19 tools with input schemas), root `.mcp.json` (`webrain mcp` stdio with `WEBRAIN_STEALTH_NOISE=0`) and MCP Registry `server.json` (`io.github.prokopis3/webrain`, npm `@ixnk/webrain@0.25.0`), keeping repository scanners and the published listing in sync.
- **LobeHub listing auto-published on release, with setup docs** — `.github/workflows/publish-lobehub-market.yml` runs after a successful Release (or manual dispatch), downloads and SHA-256-verifies the Linux binary, refreshes the manifest with `lh market mcp init --refresh --stdio "webrain mcp" --version "$VERSION"`, dry-runs and publishes; requires repository secret `LOBEHUB_CLI_API_KEY`. New `docs/mcp/lobehub.mdx` (MCP Clients nav) documents LobeHub Desktop stdio, Cloud HTTP (`webrain mcp --http 9223`, `WEBRAIN_HTTP_TOKEN`, TLS/Bearer) and maintainer publishing.

### Changed

- **Core cleanup:** removed the unused Obscura `markdown` hook and trusted-typing
  `type_focused` method, dead vault click/OTP JavaScript helpers, and the unused
  `host_of` URL helper; deduplicated `jstr` and the byte-slice `sha256_hex`
  helper across core/CLI, and switched the extract benchmark to
  `std::hint::black_box` (clears its deprecation warnings).
- **ClawHub bundle and skill sync:** synced `clawhub/webrain/skills/webrain/` to the current 13-skill tree including `webrain-harness` (25 files), restored the OpenClaw `requires.bins` metadata on the root and harness skills, bumped the bundle manifest to 1.1.0, documented the opt-in `exec`/`cdp` flags and routed-page requirement in the skill/ClawHub docs, replaced stale `webrain_assets`/`webrain_get_images`/`webrain_wait` names with the current tools, corrected the bundled-skill count and env docs, and recorded the measured challenge/login behavior (`challenge:null` + `crippled:true` on sparse forms and in-flight Cloudflare verification; wait for the target marker/Turnstile token; CSRF/Turnstile login via one `exec` program).
- **Landing harness path and README addition:** kept the existing landing and its animations, art and palette; added the scraping-harness section (bundled `webrain-harness` skill, opt-in `exec` and `cdp`, 20-task local benchmark) and refreshed What shipped with the harness card; fixed code text and footer markup stripped by Mintlify, corrected challenge and local-state wording, added a Harness guide for CLI + skills, `exec` and `cdp`, added the scraping-harness benchmark and guide link to the README without removing existing README sections, and added a self-contained animated harness SVG above the README anchors and in the landing harness section.
- **Documentation domain migrated to `docs.webrain.sh`** — installation, README, landing, CLI, and changelog links now use the canonical documentation domain; Mintlify SEO metadata, the `docs/docs.json` site URL used for canonical URLs, and the install prompt are aligned, and `docs/robots.txt` defines the crawler policy.
- **Global npm and Bun installs promoted** — README, installation docs, landing install tabs/first-run and the wrapper README now lead with `npm install -g @ixnk/webrain` / `bun add -g @ixnk/webrain` for the plain `webrain` command; `npx` / `bunx` remain one-off options.
- **npm package published as `@ixnk/webrain@0.25.0`** — the existing repository `NPM_TOKEN` published the zero-dependency wrapper with npm provenance; `npx @ixnk/webrain@0.25.0 --version` downloads and SHA-256-verifies the release binary and prints `webrain 0.25.0`. README, docs and landing now show the published npx instructions.
- **npm package renamed to `@ixnk/webrain`** — the `@webrain` npm organization name was unavailable, so the wrapper now uses the existing `@ixnk` scope; workflow, README, docs and landing references updated.
- **Landing “What shipped” cards synced to v0.25.0** — replaced the v0.24.3 headlines with the all-engine SERP sets and wreq Chrome-145 browserless fallback; README, docs and changelog version pins remain at 0.25.0.
- **Docs discovery and SEO refresh** — cross-linked the LobeHub guide from README, the MCP server page and the landing FAQ/docs map; documented the verified browserless HTTPS fallback (`ureq` → `wreq` Chrome-145 fingerprint retry, per-path triggers, proxy handling, no toggle, musl builds ureq-only) in the CLI, tools and environment references; and keyword-aligned frontmatter titles/descriptions for the MCP client, server, quickstart, installation, tools and CLI pages. Also corrected the LobeHub auth/health notes, the browserless `search` description, the README platform matrix and npm-wrapper line references. Added a dedicated browserless scraping guide, verified Codex setup guide, expanded the Claude, Cursor and Copilot setup pages, and explicitly allowed AI search/citation crawlers in `robots.txt` while keeping model-training crawlers opted out.

### Fixed

- **Docs and agent-guide accuracy pass.** Quickstart and installation now start a
  CDP engine before browser calls (`webrain install` only downloads), the MCP
  client configs use each client's real schema, `webrain doctor` exit semantics
  and Cargo install paths are corrected, and the embedded `guide` plus skill
  references now describe the opt-in harness layer, Obscura launch env vars and
  version-following UA. `webrain help env` now shows the real
  `WEBRAIN_FETCH_TIMEOUT_SECS` default (60).
- **Runtime panic-safety hardening (Cloudflare outage methodology).** wreq
  impersonation runtime/worker failures now return errors instead of panicking;
  missing HTTP responses, empty drag paths, and missing local-vision stacks
  become normal errors; download/chat shared locks recover from poison; token
  accounting falls back to `chars / 4` if the bundled tokenizer fails. Added
  ADR-010 and regression tests for the worker-panic and poisoned-lock paths.
- **MCP PDF extraction keeps `ocr_needed`; `exec` PDF steps run offline.**
  The MCP `tools/call` path now uses the same `pdf_surface` implementation as
  the CLI, so scanned PDFs return `ocr_needed` and the duplicate MCP handlers
  are gone. Offline `webrain tool exec` preflight now treats PDF
  extract/render/images steps as browserless, and the `exec`/stats shared
  paths were deduplicated.
- **Drag jitter precedence and Rust lint cleanup.** The `drag_path`
  inter-point delay now applies the intended 10–13 ms jitter instead of
  0–3 ms, and the remaining clippy lints in `webrain-core`, `webrain-mcp` and
  the `chat` feature are cleared.
- **SERP single-browser launch guard and ADR.** Profile Chrome launch args are
  now built in one pure helper and covered by a regression test asserting
  normal Chrome (never `--incognito`/`--guest`) with the persistent
  `--user-data-dir`; ADR-009 records the incognito `Target.createTarget`
  second-window root cause and the v0.25.0 fix (stale v0.24.3 installs still
  need an upgrade).
- **SERP browser lifecycle parity across CLI and MCP.** Core now exposes shared
  browser-required and captcha-wall predicates, and every fallback path honors
  the HTTP-only opt-out. MCP `http:true` no longer attaches or launches Chrome;
  unkeyed `brave` auto-launches a normal-Chrome per-endpoint profile like
  `google`; CLI and MCP both retry walled/empty `baidu`/`yandex` (single engine
  or engine set) in an attached or one-shot auto-launched normal Chrome before
  provider fallback unless `--http`/`http:true` is used. The stale `search` tool
  schema now matches its documented browserless HTTP behavior.
- **Docker builder includes git and CMake for wreq/BoringSSL** — `btls-sys` runs git on its vendored BoringSSL tree and builds it with CMake; the Docker builder stage now installs `git`, `cmake`, `make`, `g++` and `libclang-dev`, fixing the v0.25.0 Engine image build.

## [0.25.0] - 2026-12-23

This minor release adds one-shot **all-engine SERP sets** (`webrain serp --engine all` / `--engines all`, and MCP `engine: "all"`) with RRF fusion in one reply, plus a **Rust wreq Chrome-145 HTTP/2 fallback** for browserless HTTPS fetches. It fixes multi-Chrome SERP routing (reuse the live `CDP_URL` browser, per-endpoint profiles), browserless `batch`/`search` without CDP, classification of HTTP-200 challenge shells, Linux/musl `chat` builds, and read/obscura navigation timeouts. Dependencies were refreshed, docs updated, and this release ships the rebuilt README, CLI guide, expanded landing page with recorded-run logs, and the Mintlify SEO pass.


### Changed — packaging & CI

- **@ixnk/webrain npm publishing workflow active** — `.github/workflows/publish-npm.yml` runs after a successful `Release` (or manual dispatch after assets exist), validates the zero-dependency shim, requires `package.json`/`Cargo.toml` versions to match, skips already-published versions, and publishes with provenance. Requires repository secret `NPM_TOKEN` with publish access to the `@ixnk` npm scope.

### Changed — SEO

- **Full Mintlify SEO pass** — global `seo.metatags` OG/Twitter cover on `docs.webrain.sh` (replaces 38 auto-OG URLs on `webrain.mintlify.site`); consolidated 37 duplicate body H1s into the optimized frontmatter title H1, preserving old H1 wording in titles/sidebar titles; optimized 21 meta descriptions to 70–160 characters while keeping original facts and keywords; added keywords to 31 pages; added `SoftwareApplication` + `FAQPage` structured data to the homepage.

### Changed — docs & landing (PR #194)

- **Landing proof section de-duplicated** — replaced the repeated HN `navigate` terminal in “Proven on real jobs” with the missing benchmark proof from the previous landing: 407-product run, 132-product batch, PDF text-layer vs render+vision timings, zero-LLM reproduce command, and links to method/caveats.
- **Landing recorded-run tabs show real logs** — tabs stay in the right-side hero terminal (two-column hero restored); each hero tab (Hacker News, GitHub Trending, Wikipedia, Reddit) splits into a left `stdout.log` pane with the actual captured output and a right command + typed JSON pane; fixed the shell caret to travel with typed reveal and restored the “Input in. Typed JSON out.” cards hidden by the hero `.wr-run` display rule.
- **Landing “Works with your agent” strip expanded** — added Zed, Codex, Qwen Code, Kimi, OpenCode and Cline logos alongside Claude, Cursor, Copilot, Gemini, Windsurf and DeepSeek; FAQ client list updated.
- **README captcha video now plays inline** — replaced the poster image link with the uploaded GitHub user attachment (`https://github.com/user-attachments/assets/dd0caca3-a6b6-4526-9def-1ef1fedd30cd`), which GitHub renders as a native video player; the repository MP4 stays as a fallback download. Poster image removed from the README.
- **README rebuilt as a landing page** — a local browser your agent can keep; install paths,
  no-LLM terminal recipes, prompt→tool→output examples, honest challenge table, comparison table and
  emoji-icon quick reference. Every docs link is live or lands with this PR; npx and Docker scope
  are called out explicitly.
- **README restored essentials from main** — the redesign had condensed away sections existing on main; added back compact docs-linked coverage for built-in agent chat/local UI, local video watch, updating/from-source, the browser-engine matrix, environment variables, MCP client setup and skills, the prompt-injection security model, testing/CI/contributing and troubleshooting.
- **README captcha-solve video (real OBS capture)** — the top recording is now a 1:52 cut (1:28→3:20) of the real OBS Studio desktop capture with the top Brave browser chrome removed: DSH chat on the left and real Chrome on a new profile on the right, showing MCP `webrain interact drag_path` solving Baidu's draw-the-curve CAPTCHA and the verified `svcp_stk` redirect to the Baidu SERP. Timing and content unchanged; `docs/images/video/captcha-solve.mp4` is muted (1600×790) and `captcha-solve-poster.png` links to it.
- **CLI guide: scrape from the terminal without an LLM** (`docs/reference/cli.mdx`) — quick start,
  which-command matrix and worked recipes for `webrain read`, `tool scrape`, `tool extract`,
  `serp`, `spider`/`crawl`, `pdf`, `screenshot`, `watch`, `diff`, `batch`, logged-in
  sessions and raw CDP control.
- **Landing page refresh** — hero with Agent-prompt-first install tabs (macOS/Linux, Windows,
  Dockerfile pulling the published GHCR image), Mintlify-style syntax-coloured code views, typed
  command lines with a green caret, auto-switching typed Workflow windows, rotating dot-matrix
  Earth + spider scene as a fixed left background, swipeable recorded-run carousel, structured
  search, local-by-design, real-terminal proof, first-run steps, comparison table and expanded FAQ.
- **Docker / GHCR documented** — `ghcr.io/prokopis3/webrain:latest` and version tags (linux/amd64)
  in README, deployment and the landing Dockerfile tab; local `docker build` kept as the source path.
- **SEO pass** — title/description refreshed, custom 1200×630 OG/Twitter cover at
  `docs/images/landing/og-cover.png` served absolutely from `https://docs.webrain.sh`, keyword
  frontmatter on high-intent pages, keyword-rich comparison heading and four new FAQ entries.
- **ARCHITECTURE / AGENTS** — MCP tool names corrected to bare names and the CLI-without-LLM surface
  and Docker image added as first-class entry points.

### Added

- **One-shot all-engine SERP sets.** `webrain serp --engine all` / `--engines all`
  (and MCP `engine: "all"` / `engines: ["all"]`) expands to every concrete engine
  (`duckduckgo`, `bing`, `google`, `brave`, `yahoo`, `baidu`, `yandex`) in one
  RRF-fused reply. The CLI launches one Chrome when a browser-bound engine is in
  the set and closes it after the search; single-engine `google` keeps its warm
  session.
- **Rust wreq Chrome-145 HTTP/2 fallback for browserless HTTPS fetches.** `ureq`
  still handles the fast pooled path first; when a WAF gates it (Cloudflare,
  Baidu BIOC, Yandex SmartCaptcha), times out, or returns a transport/non-2xx
  error, the request retries once through `wreq` with BoringSSL Chrome-145 TLS
  and HTTP/2 fingerprinting (per-proxy client cache, cookie jar, proxy auth,
  gzip/brotli/zstd). Covers scrape, schema/autoschema extraction, read,
  SERP/HTTP search helpers, `if_changed`, `fetch_links_http`, crawl bodies,
  sitemap discovery, URL validation, downloads and PDF URLs.

### Fixed

- **SERP multi-Chrome routing — reuse the live `CDP_URL` browser, never launch a
  second Chrome onto a busy port.** `webrain serp --engine google` (and browser
  sets/brave) attaches to the live endpoint selected by `CDP_URL` (default
  `http://127.0.0.1:9222`); if none is live it launches on that loopback port
  with a per-endpoint profile (`google`, `google-<port>`), so several Chrome
  CDPs stay isolated. A default 9222 occupied by a non-CDP listener falls back to
  a free 9230+ port instead of failing with "port already has a CDP endpoint";
  an explicit busy `CDP_URL` reports the attach error. The launch no longer uses
  `--incognito`: inside an incognito Chrome, `Target.createTarget` created tabs
  in the default context and opened a second real Chrome window. One-shot
  `brave`/sets hold and kill their launched Chrome; `--http` never connects a
  browser at all. Concurrent MCP sessions serialize cold launches through one
  process-wide lock, and a Chrome launch that hands off to an existing
  same-profile instance now adopts that instance's CDP endpoint instead of
  failing. Verified live: four concurrent CLI agents on one warm Chrome (all 5
  rows, 8.4 s wall, tabs back to baseline), four concurrent MCP sessions on one
  server (5.1 s wall), three concurrent MCP sessions cold-starting one endpoint
  (all 3 rows, one Chrome, one page), one 9222 Chrome across repeated Google runs,
  `CDP_URL=http://127.0.0.1:9455` launching/attaching its own profile,
  `--engines google,brave,yahoo` returning 10/10/10 rows, and `--engines all`
  returning 10 rows from five contributing engines in one command.
- **Browserless `webrain_batch` (`scrape`/`read`) and `webrain_search` work
  without CDP** from both MCP and `webrain tool`; they no longer demand a
  browser connection before reaching the HTTP engines.
- **HTTP-200 challenge shells are classified instead of emitted as content.**
  Baidu BIOC and Yandex SmartCaptcha pages are reported as explicit challenges
  in scrape/read/batch paths; `read` no longer returns captcha HTML as markdown.
- **`http_get_body` leaves non-gate statuses to the caller**, fixing the HTTP
  crawl `Retry-After` handling (429 must reach the retry scheduler, not be
  replaced by an imposter request).
- **Linux OpenSSL-backed `chat` builds link again:** wreq enables BoringSSL's
  `prefix-symbols` on Linux GNU, and the `webrain` build script passes the
  shared OS `libssl.so`/`libcrypto.so` by absolute path when `chat` is enabled
  so OS OpenSSL and prefixed BoringSSL can coexist in one binary.
- **Static musl builds stay on the ureq-only fallback** instead of requiring a
  C++ musl cross-toolchain for BoringSSL; non-musl Linux/macOS/Windows keep the
  wreq Chrome-145 escalation.
- **`webrain read --browser` and `webrain obscura` allow 60s for a page
  navigation** (was the 30s CDP/Obscura default unless explicitly overridden),
  so slow JS-heavy pages rendered by lightweight engines can finish instead of
  timing out.
- **MCP guide and reference docs now match current SERP/browser behavior.** The
  embedded `guide` and `serp` tool descriptions no longer claim an ephemeral
  incognito/guest Chrome; they describe normal per-endpoint Chrome, list
  parallel engine sets and `all`, include `network`/`autoschema` batch ops, and
  document `--engines`/`--http`, non-stealth launch, the additional
  Lightpanda/install environment variables, and refreshed dependency entries in
  the docs changelog.
- **Dependency refresh: `sysinfo` 0.40.5.** Memory probes now handle the
  fallible `System::new()` constructor and report unknown (`0` MB) instead of
  panicking; the `soak` example and tab-budget callers remain coherent.
- **Dependency refresh: `zip` 9.10.0.** Engine/archive extraction continues
  through the existing zip-slip guarded extractor with the refreshed crate.
- **Dependency refresh: `htmd` 0.8.1.** HTML-to-Markdown conversion for
  `webrain read` and batch markdown uses the refreshed converter.
- **Dependency refresh: `rusqlite` 0.44.0.** The `chat` feature's bundled
  SQLite conversation store uses the refreshed driver.
- **Dependency refresh: `copilot-sdk` 2.0.16.** The optional `chat` feature
  uses the refreshed SDK; its public API usage stays unchanged.

## [0.24.3] - 2026-12-18

This patch closes the gaps exposed after 0.24.0: Google result cards with
opaque `/goto` links and metadata-only cites now resolve every organic row in
its own scratch tab, MCP tool names are bare with per-tool `--help` and
copyable examples, and `interact` gains a trusted cross-call pointer holder
(`pointer_down` / `pointer_move` / `pointer_up`) for manual mid-drag steering.
The `/captcha-solve` skill and the reference docs are synced with the new
surface.

### Added

- **Trusted cross-call pointer holder: `interact action=pointer_down` / `pointer_move` / `pointer_up`.**
  Previously `hold` only pressed and released in place and `drag`/`drag_path` pressed, moved, and
  released inside one call, so an agent could not keep the mouse down while taking screenshots or
  evaluating state between moves. The new raw-CDP `Input.dispatchMouseEvent` actions press at
  `(x,y)`, move with the left button held across separate tool calls, and release at the last
  position — for manual mid-drag steering of sliders, canvas widgets, and cross-origin CAPTCHAs.
  One active gesture per backend (`pointer_move`/`pointer_up` require `pointer_down`), with the
  CAPTCHA workflow skill updated to use it.
- **`webrain tool <name> --help` — per-tool arguments and copyable examples.** The CLI
  printed one generic `tool` page, so the only way to learn a tool's JSON shape was to
  read the source. `tool_help()` in `webrain-mcp/src/tools.rs` now renders the advertised
  schema: `USAGE`, each argument's type / `required` / enum / default, one to three
  `webrain tool <name> '{...}'` examples (`tool_examples()`), and the exit codes. It is
  served by `webrain tool <name> --help`, `webrain help tool <name>`, and it stays out of
  `list_tools()` so the LLM-facing token cost is unchanged.
- **CLI warnings that name the fix instead of failing silently.** A missing required
  argument (`webrain tool navigate`), an unknown tool, a malformed JSON blob and the
  no-browser case now each print one stderr line plus `run: webrain tool <name> --help`
  and exit `2` (tool error keeps exit `1`, `--help`/success `0`). `webrain tool` with no
  name lists the 19 tools and the hint. `--url` now fills a required `url` argument
  instead of only pre-navigating, so `webrain tool scrape --url https://example.com` works.
- **Terminal-oriented docs.** `docs/reference/cli.mdx` gained a "`webrain tool` from a
  terminal" section — tool listing, `--help` sample output, JSON / `@args.json` / `--url`
  / `--raw` / `session_id` argument forms, the exit-code table, and the browserless tools
  (so a terminal user without Chrome knows which calls work). `docs/reference/tools.mdx`
  gained the naming note.

### Changed

- **MCP tool names are bare: `navigate`, `observe`, `extract`, … (no `webrain_` prefix).**
  The server advertises the 19 consolidated tools without the prefix, so MCP wire names
  read `webrain-navigate` instead of `webrain-webrain_navigate`. `normalize_name()` accepts
  the old `webrain_*` spelling everywhere (`map_surface`, `call_tool`, `family_of`,
  `handle_tools_call`, HTTP loop, `state_tool`, `keep_tools_for`), so saved prompts and older
  clients keep dispatching; `webrain_*` legacy executor names (`webrain_click`,
  `webrain_snapshot`, …) are unchanged internally. The chat permission card and the chat
  bridge label strip the prefix, `webrain install skills` no longer warns on the old
  spelling, and user-facing help/error strings now say the bare name (`guide(topic=…)`,
  the challenge retry hint, the proxy-credentials error). 841 references across 76
  docs/skill files were renamed to the bare names.

### Fixed

- **Google SERP results with opaque `/goto?url=CAES…` links and metadata-only `<cite>` cards are returned.**
  Google's current Instagram-style result cards ship no target URL in the DOM — the anchor is
  `/goto?url=…`, the `ping` repeats the opaque token, and `<cite>` is metadata such as
  "1.6K+ likes · 7 years ago". `parse_google` dropped every such row, so `webrain serp --engine google`
  retried four fresh tabs and returned zero results for ~50 s. The parser now keeps each opaque
  redirect, and the browser paths resolve every row in its own scratch tab (real Chrome runs
  Google's `/goto` JS challenge; a single-target backend falls back to the direct 302 `Location`).
  Rows that still cannot resolve are dropped, never returned as `google.com`. Measured on the
  reported query with a fresh profile: page 0/1/2 each resolved 9/9 organic rows (27 total), and
  `--limit 20` returned **20 real Instagram URLs** from three pages instead of no data;
  regression tests cover the metadata-cite parser shape and the redirect hop.
- **Google retry no longer leaks a scratch tab on a multi-tab browser.** `browser_search_isolated`
  already opens a fresh tab for each retry; `specific_engine` also opened and activated an extra
  tab before every retry. That outer tab is now opened only for a single-target backend.
- **Warm Chrome/engine launches detach caller stdio.** `spawn_and_wait` now routes the spawned
  Chrome/lightpanda/obscura stdin/stdout/stderr to null, so a deliberately warm browser cannot
  keep the caller's pipe open after `webrain` itself has exited.

## [0.24.0] - 2026-12-13

This minor puts the engine boundary under a reproducible check: Moli joins Chrome,
Obscura and Lightpanda as a documented, externally started CDP endpoint; the
`engine-conformance` fixture measures every endpoint the same way; and `caps()`
separates proven capability from a forgeable identity string. Search gains RRF
fusion in isolated tabs, extraction gains a real table grid and schema.org
microdata, crawl stops rendering static pages, and monitoring becomes a
conditional GET.

### Added

- **The README is now a landing page; the docs do the explaining.** It was 968 lines covering install,
  CLI, engines, captchas, benchmarks, env vars and architecture — everything a new reader needs *later*
  and nothing they need first. It is now ~170 lines: the one-sentence positioning, a real recorded run
  (`docs/images/demo-run.gif` — actual `webrain_navigate` + `webrain_extract` output captured
  2026-12-11 on Chrome 158, timed 1.9 s / 0.09 s), install in one command, one captured MCP
  input→output pair, the honest challenge table, four dated numbers and a docs map. The removed
  material lives in `concepts/architecture`, `concepts/capabilities`, `benchmarks`, `installation`,
  `reference/cli`, `reference/environment`, `concepts/browsers` and `guides/chat`. Three claims were
  corrected against the code while moving: navigation does **not** wait out an interstitial (only the
  login/launch flow does), "no Node.js" was false for the `copilot` runtime, and the capability table
  now separates implemented / best-effort / detect-only with a "widget cleared ≠ destination content"
  caveat. The static chat screenshot (`docs/images/chat-html-answer.png`) was removed; the real chat
  recording (`chat-turn.gif`) moved into the chat guide. Adds the `@ixnk/webrain` npx wrapper
  (`integrations/npm/webrain-cli`) — a zero-dependency downloader that SHA-256-verifies the release
  binary — with a manual publish workflow.
- **`observe{what:"pixel"}` honours `format`/`quality`.** Tiles were hard-wired to PNG: `format`
  was documented as screenshot-only because a *cropped* tile has to be re-encoded in-process (CDP's
  `Page.captureScreenshot` only encodes a capture it makes itself), and the payload field is still
  named `png_b64`. `TileEngine` now carries format+quality, re-encodes each tile, writes the matching
  extension and returns the requested bytes; `vision.rs` keeps PNG for the embedder path. Measured on
  one 360×381 puzzle crop: png 145,408 B, lossless webp 130,896 B (90%), jpeg q75 26,781 B (18%) —
  lossless webp preserves colour/edge fidelity for masks and OCR, jpeg is the size win but blurs.
  `avif` stays screenshot-only and is now an explicit error for tiles rather than a silent PNG.
- **`webrain_interact action=drag_path` — one trusted press-and-paint stroke.** Draw-the-curve
  CAPTCHAs (Baidu's `svcp_stk` gate) reject a two-point `drag`, separate strokes (each release
  resets the trace) and JS-dispatched events (`isTrusted` is not forgeable). `drag_path` takes
  `points:[[x,y],…]`: one `mousePressed` at the first point, `mouseMoved` through every point with
  the button held (~6 px steps, at most 8 per segment), one `mouseReleased` at the last — never
  released in between. The interpolation is a pure `stroke_positions()` with a unit test (vertices
  reached, last point exact, no teleport, short drags still move). Verified on the real gate:
  a 26-point stroke at `ms=200` on Chrome 158 was accepted ("Verifying…") and the redirect carried
  a valid `svcp_stk`; multi-stroke and JS paths failed first. The skill gained a CURVE section in
  `workflows/captcha-solve.md`, a classify bullet in `references/challenges.md` and a routing row
  (skill **0.14.0**, canonical + `clawhub` mirror).
- **Closed-shadow/OOPIF CAPTCHA frame geometry.** `webrain_interact
  action=frame_box` resolves an iframe through the same pierced
  `resolve_css_node` path used by click/upload and returns its page-space
  `{x,y,width,height}`, so CAPTCHA widgets inside closed shadow roots can be
  driven with ordinary `click_coords`. Tested on a Cloudflare Turnstile frame
  (300x65 box); no solver claim.
- **Anti-bot detection now covers the non-Cloudflare gates.** The browser path
  probes the DOM for markup-only signals that never reach `innerText`
  (`#challenge-form`, Turnstile/reCAPTCHA/hCaptcha widgets, PerimeterX,
  DataDome, Imperva, Kasada) and adds vendor block-page copy; a login form that
  carries a CAPTCHA widget is not a block. The browserless paths classify too:
  `cf-mitigated: challenge` plus the block body, so `webrain_scrape`,
  `webrain_read`/batch `op=read` and `webrain_crawl`'s HTTP paths say
  `challenge: <kind>` instead of returning the gate as content. Detection, not
  bypass: an interactive challenge still needs real Chrome + a persistent
  profile + a session.
- **Browserless HTTP reads decode with the response charset and a 32 MB bound.**
  Every fetch was `String::from_utf8_lossy` (a Shift_JIS/GBK/windows-1252 page
  was silent mojibake) and ureq's default 10 MB body cap turned a big page into
  "nothing readable". The extraction paths now decode via BOM / `Content-Type`
  charset / UTF-8 and read up to 32 MB (`engines::decode_http_text`,
  `http_body_text`).
- **`webrain_scrape {if_changed:true}` — conditional GET for recurring monitoring.** The
  revalidation cache already stored `ETag`/`Last-Modified` and a body hash, and its header says
  "a change stays detectable", but nothing exposed that to a caller: every check re-downloaded the
  page and no reply said whether it had changed. `if_changed` answers the monitor's question —
  `{url, status, changed}` — and includes the body **only when it changed**, so a recrawl loop pays
  no tokens for pages it already has. Two signals, in order: the stored validators (an unchanged
  page costs a `304` and no body) and, for an origin that sends no validator, the persistent body
  hash (`httpcache::fingerprint` finally has a consumer). Measured through the MCP server on
  `example.com` across two processes: first check `changed:true`, status 200, 577 bytes; second
  check `changed:false`, status 304, 0 bytes in **59 ms** — the disk layer revalidated without
  re-downloading. A `TcpListener` test pins both paths (304 revalidation and hash-only change
  detection); the default fetch path is untouched (opt-in). The same flag on
  `webrain_batch {op:"scrape"}` turns a list of watched pages into one row of flags: an unchanged
  row carries `data.changed:false` and skips extraction entirely, and a changed row is extracted
  from the SAME response (one GET per URL, not a check plus a second download). The shipped skill
  gained a "Monitoring a page for changes" recipe (skill version **0.13.6**, canonical + `clawhub`
  mirror), so an agent reaches for the conditional GET instead of re-scraping on a timer.

- **Bench recovery code path.** `webrain_pdf` extraction now marks a low-text
  result with `ocr_needed: true` so a scanned manual is routed to `op=render` +
  vision instead of being read as “no match”. Opt-in metadata only; no default
  extraction behavior changes.
- **Crawl: `render_if_needed` — render a page only when the page needs it.** The crawler rendered
  every URL, so a static site paid a browser tab and its load (~1-20 s/page) for HTML a pooled GET
  returns in ~100 ms. `webrain_crawl {render_if_needed:true}` (and
  `SpiderEngine::with_render_if_needed`) fetches each URL over HTTP first and consults the browser
  only when the body is a JS shell — no visible text in a full document, or a page that says it
  needs JavaScript (spider-rs "smart"; the 17,160-site render-if-needed study measured 20 % faster
  than always-render with no coverage loss). The decision now lives in `webrain_core::render_need`
  instead of `webrain-mcp`, so the crawler can ACT on the signal it used to only report. Verified
  end to end through the MCP server on `example.com`: **805 ms vs 1 174 ms** including process
  start, with `title` and body text parsed from the same GET; a JS shell still takes the render
  path, and the unit tests pin the classifier (script bodies are not "visible text", a title does
  not leak into the body).

- **`dedupe_pages` now drops NEAR-duplicates, not just identical text.** A paginated or faceted
  site returns the same template with one number changed, and the exact-text hash kept every copy —
  the caller paid tokens for N pages that differed by a numeral. Pages are fingerprinted with
  64-bit SimHash over word 3-grams (Charikar; Manku et al., WWW 2007) and a page within
  `DUPLICATE_RADIUS` bits of one already kept is dropped and counted in `duplicates`. The radius is
  6, not the literature's 3: measured on a ~120-word article, one edited word moves **5** bits
  while unrelated content moves **>10**, so 6 catches the edits dedupe exists for while leaving a
  ~4-bit margin to unrelated text (a short page is conservative — it misses rather than merges).
  Three unit tests pin the radius: one edited word stays a duplicate, unrelated text does not, an
  empty page hashes to 0. The shipped skill says the same now (`skills/webrain` and its `clawhub`
  mirror, skill version **0.13.5**).

- **`engine-conformance` example: one endpoint, pass/skip/fail per capability.**
  `webrain-core/examples/engine-conformance.rs` reads `CDP_URL`, serves a
  deterministic local fixture (relative script, stylesheet, 7x5 image, load-time
  console errors) and prints a markdown table. A missing engine capability —
  layout-disabled screenshots, a refused `file://` page, a single target — is a
  skip rather than a failure, which is what makes the report usable as the gate
  for adding an engine. The probe also covers trusted clicking through overlapping
  elements, cookie set → reload → page-visible, a two-phase profile-restart check
  (`CF_RESUME=1`), browser downloads into a temp dir, challenge detection on a
  deterministic gated fixture, and timezone/locale readback. Interactive
  challenge solving and proxy coherence remain explicit manual rows (local
  fixtures bypass proxies, and no fixture can solve a real challenge).

- **Moli documented as an externally started CDP engine.** No managed install or
  launch: `moli serve -p <port> [--lazy] [--resource]` plus `CDP_URL`. The docs
  state the flags that decide what works (`--mock` default, `--lazy` for pixels
  and coordinates, `--layout` as a hidden alias for `--lazy`, `--resource` for
  images/media), the 1.1.29 local-file and SPA-mount findings, the 9222 port
  collision and the Windows TEMP requirement.

- **skills: cross-origin OOPIF recipe.** `webrain_eval_in_frame` returning
  `null` on a real iframe means an out-of-process frame with its own CDP target.
  `pick:"largest"` selects the challenge frame directly on current builds; the
  workflows keep the manual path — attach to that target's websocket — for older
  builds, together with the three coordinate spaces and a scroll-staleness
  warning from a live run.

- **ADR-006: Chrome anti-detect is CDP control, not binary patching.** Records
  why the Rust binary drives real Chrome over CDP (no chromedriver, no
  `Runtime.enable`, no forged UA) and which anti-detect direction is worth
  engineering. It now ends with a ranked experiment list — E1 exit reputation vs
  fingerprint, E2 identity coherence, E3 CDP protocol leaks — so the next
  anti-detect investment is chosen from measurements instead of guesswork.

- **Engine conformance measured on Chrome, Obscura, Lightpanda and Moli.**
  Chrome for Testing 151 is the baseline at 20 passed / 4 skipped / 0 failed with
  timezone and locale emulation on. Obscura v0.2.7 (render+stealth,
  `--allow-private-network --allow-file-access`) scores 18 / 6 / 0; its skips are
  the ignored `Emulation.setTimezoneOverride`, the download row and the manual
  rows. Lightpanda 1.0.0-nightly.5816 (WSL) scores 10 / 14 / 0 — that build is
  single-target (1.0.7+ accepts parallel tabs), has no stylesheet cascade and no
  page text for challenge classification, returns a placeholder screenshot
  (1.0.6+ paints from its layout engine) and writes no download. Moli 1.1.29
  scores 19 / 5 / 0 with `--lazy --resource` and 16 / 8 / 0 on the default
  `--mock` layout, where the extra skips are the synthetic-geometry hit-test, the
  image without `--resource` and the screenshot without `--lazy`. The probe
  reaches an engine in another VM/container through `CF_FIXTURE_URL`.

### Changed

- **skills: ClawHub security-review fixes (skill content 0.13.9, published 1.0.6).** The published skill
  failed ClawHub's review (`security.status_not_clean`: ClawScan suspicious, SkillSpector 59/HIGH).
  Consent clicks now fail closed inside a verified consent dialog instead of falling back to a
  page-wide button search; every browser-launch recipe carries a CDP trust-boundary warning
  (loopback-only, dedicated profile, no port forwarding, retained login state, close afterwards);
  the paid CAPTCHA solver documents the third-party data it transmits; the credential skill's
  trigger is narrowed to an actionable authentication task (not a mention of "password" or
  "token"); anti-pattern bullets no longer read as autonomous high-impact actions; the build
  script reads its own `SKILL.md` entry instead of enumerating skill content; the lightpanda
  example binds `127.0.0.1` instead of `0.0.0.0`; auth-media-vision warns that its exported cookie
  jar is live authentication material and that download/mux overwrite output files. The mirror and the
  published bundle were regenerated from the repo source, and scripts/build-skill.sh ships LF line
  endings so it runs on Linux/WSL instead of failing with a CRLF syntax error.
- **Crawl/read correctness fixes.** An unreachable robots.txt (5xx or transport
  failure) now means complete disallow per RFC 9309 instead of allow-all;
  consecutive `User-agent` lines keep their group's rules; `Retry-After` is
  capped at 30 s in the browser path (a `86400` could sleep a day inside one
  page); `validate` reports 401/403/429 as `alive:true` with a `status` instead
  of dead; sitemap `<loc>` XML entities/CDATA and `.xml.gz` are decoded;
  `<base href>` is honoured by the HTTP link extractor. `webrain read` no longer
  invents a `.md` route for a URL with a query string (it returned a different
  document while looking successful). `base_selector`/adaptive selectors survive
  backslashes (Tailwind `md:flex`), autoschema CSS-escapes class names, and
  `wait_selector_state=attached` no longer treats a failed poll as attached.
- **A short single-engine reply is now filled to `--limit` from the other HTTP engines.** Paging
  alone cannot honour a deep limit when the requested engine stops serving: brave's HTML SERP
  yields 2 rows then repeats, bing can be GeoIP-locked to one SERP (~10), duckduckgo ~13. A
  `--limit 40` ask therefore came back at 2-13 rows with no signal that another engine could
  answer. With fallback enabled (the default) the reply is topped up in `duckduckgo → bing → yahoo
  → baidu → yandex` order, HTTP-only (it works with no browser attached), deduped with the same
  canonical key the RRF fusion uses, and every contributor is named in `per_engine`. Measured:
  `--engine brave --limit 40` → 40 rows (brave 2 + duckduckgo 12 + bing 10 + yahoo 16) in 13.5 s;
  `--engine bing --limit 40` → 40; `--engine duckduckgo --limit 40` → 40; `--engine yahoo` fills 40
  from its own pages in 5.3 s. Yahoo goes before baidu/yandex in the top-up order because it
  returns a full 40-row SERP in ~2 s while baidu is a 1.1 MB page that challenges and yandex is
  usually a SmartCaptcha.
- **Parallel searches run in their own tabs instead of fighting over the active one.** Four
  invocations sharing one browser (two CLI processes, two MCP calls, fused-set members) all
  navigated the active tab, so a page turn in one clobbered another's pagination: measured 27-40 s
  each with tabs left open. A multi-target backend now gives every browser search its own tab for
  its whole page sequence (`browser_search_isolated`; a page turn must keep the engine's session),
  closes it afterwards, and answers google's consent dialog in that tab (a JS click — consent is
  not bot detection; the trusted-input path needs the active tab). Measured in parallel on one
  Chrome: google 30 rows (20 from its own pages in-tab) 12.6 s, brave 30 (7 own) 7.0 s, yandex 3
  7.5 s, baidu 30 (21 own) 68.6 s — tabs before/after 6/6, no new Chrome. Four distinct queries on
  four engines in parallel each returned only their own query's rows (5/5, 5/5, 5/5, 4/4 matched),
  proving the tabs are isolated. A backend that advertises multiple tabs but refuses
  `Target.createTarget` (an unprobed single-target build) falls back to the active tab instead of
  failing the search; obscura v0.2.7 was verified live this way (two parallel brave searches,
  each in its own tab, tabs 1 → 1). Lightpanda 1.0.7+ is isolated too; older single-target builds
  take the active-tab path, which is the one thing they can do.
- **`serp --engines a,b,c` / `webrain_serp {"engines": [...]}`: the caller's own engine set, run at
  the same time and fused.** `auto` is a fixed ladder; this takes a list — HTTP engines on the
  pooled agent, browser engines each in their own tab (the per-tab API added for `auto`), merged by
  the same RRF and capped by the same host rule. Two classification bugs had to go first: `google`
  is a member of `HTTP_ENGINES` for the fallback chain, so the set path sent it down the HTTP branch
  and returned **0 rows in 4.6 s** — it now goes by a `browser_engine()` predicate; and a walled
  `yandex`/`baidu` in a set was reported skipped instead of being retried in a tab, which made a set
  strictly worse than a single engine. Measured: `--engines google --limit 10` → 10 rows in 5.3 s
  (was 0 rows); `--engines duckduckgo,yandex` → 10 rows in 2.6 s with **both** `ok` (yandex through
  the tab, using the solved-captcha profile); `--engines google,yahoo,duckduckgo` → 10 rows in 5.9 s,
  all three `ok/10`, wall ≈ google alone rather than the sum; through MCP,
  `{"engines":["google","yahoo","duckduckgo"],"limit":8}` → 8 rows, `engine: "set"`, no skips, 7.5 s
  including process start.

- **`auto`'s browser tier runs google and brave at the same time, each in its own tab.** They
  were rendered one after the other because `browser_search` drives the backend's single active
  tab — so the browser part cost the sum of two renders, and any attempt to overlap them failed:
  mixing one active-tab render with a tab render stalled google past the 20 s cap (`google=skipped`,
  brave answered, 30 s total). The backend trait now has per-tab `navigate_tab`/`eval_tab`/
  `html_tab` (defaulting to the active tab, so obscura/lightpanda keep working), `CdpBackend`
  implements them on the target's own CDP session, and `auto` gives EVERY browser engine its own
  tab — including google, which removes the shared-state race rather than working around it.
  Measured on `--limit 25` with the warm profile: with brave healthy, two runs at **12.3 s /
  13.3 s** and both engines answering (`google=ok/5`, `brave=ok/2`) where the mixed version took
  30 s and returned `google=skipped`. When brave's PoW wall is up the tier costs brave's 20 s cap
  instead — the debug log shows the two engines starting in the same instant (google done at
  3.0 s, brave at the cap), so that delay is brave's, not the scheduler's.
  Background tabs cannot receive trusted input, so the tab path skips the human-like mouse/scroll
  and consent click that the single-engine path keeps.

- **A walled `baidu`/`yandex` is retried in a browser instead of being reported skipped.**
  Both answer over plain HTTP until their IP reputation drops, then serve a JS captcha
  (SmartCaptcha / 百度安全验证) that only a real browser can clear — and `webrain_serp` had a
  browser attached or launchable and still gave up, so `engine=yandex` came back `source:
  duckduckgo` in 1.4 s while the user had already solved the captcha in their own Chrome. The
  MCP path now forces `fallback: false` on the first HTTP attempt (otherwise `fallback_chain`
  answered from DuckDuckGo and the retry never fired), and on an empty/refused result falls
  into the same guest-browser flow google uses. Verified through the built MCP server with the
  caller's warm profile: `engine=yandex` → `source: yandex`, 5 rows, 2.3 s, and the debug log
  shows `HTTP SERP was empty or refused; retrying in a browser`. `baidu` → `source: baidu`,
  2 rows, 15.8 s. A hard wall still ends in the fallback (one measured run: yandex re-wall,
  25.5 s of browser retries, `source: duckduckgo`).

- **A skipped engine now says why.** `auto`'s primary loop threw the error away (`Err(_)` →
  just the engine name) and its fill loop hard-coded `(challenged)` for every failure, so a
  DNS error or a 500 read as a captcha; `specific_engine` flattened a browser navigation
  failure to "empty" through `unwrap_or_default`, and a refused `BRAVE_API_KEY` was invisible.
  All four now carry the real reason in `skipped`, and the browser failure is prepended to the
  fallback's notes so a rescued query still explains what went wrong.

- **`engine=auto` fuses its engines instead of concatenating them.** The merge was
  `merged.extend(rs)` in arrival order and `dedupe_cap` took the first `limit`, so whichever
  engine answered first filled the reply and every later engine's rows were discarded — while
  `per_engine` still reported them as delivered. `auto` now keeps each engine's list and fuses
  them with Reciprocal Rank Fusion (`Σ 1/(60 + rank)`, Cormack et al., SIGIR 2009): agreement
  across engines outranks any single engine's favourite, the surviving row is the best-ranked
  copy (title included), and ties break on rank then first appearance so the order is
  deterministic. One host may take at most two rows before other hosts get the slot (a farm
  cannot own the reply), and any slot the cap leaves empty is filled from the skipped rows in
  the same score order, so the reply is never shortened. Equal engine weights are deliberate —
  no per-engine quality data is measured yet.

- **Result identity is canonical, so `?v=` pages stop collapsing into one row.** `dedupe_key`
  was host+path with the query dropped: `watch?v=1` and `watch?v=2` were one result, while
  `amp.example.com`, `m.example.com` and `/amp/` were three (three votes in the fusion). It now
  folds host/path case, `www.`/`amp.`/`m.`, a trailing `/` and `/amp`, drops `?amp=1`, strips
  campaign parameters (`utm_*`, `gclid`, `fbclid`, `msclkid`, `yclid`, `igshid`, `mc_cid`,
  `mc_eid`), and keeps + sorts the remaining query. End-to-end on `engine=auto`, `limit=15`:
  11 duckduckgo + 3 bing + 15 yahoo rows fused to 15 unique results in 8.2 s.

- **docs/skills: real-browser proxy egress guidance, plus a Lightpanda proxy path.**
  Added `skills/webrain/references/proxies.md` (and linked it from the skill router)
  covering the gap `WEBRAIN_PROXIES` deliberately leaves: browser exits are fixed at
  process/context creation, so rotate **lanes** (one browser per proxy + `cdp_urls`)
  or Chrome session contexts, not HTTP requests. Clarified that `cdp_urls` maps
  `url[i]` to `backend[i % n]`, duplicate endpoints add connections rather than IPs,
  tabs on one backend share proxy/cookies, and added a read-only
  `webrain proxy-lanes [--engine chrome|obscura|lightpanda]` planner that prints one
  lane per `WEBRAIN_PROXIES` exit plus a ready batch payload. Lightpanda now accepts
  `WEBRAIN_LIGHTPANDA_PROXY` (upstream `--http-proxy`) and optional
  `WEBRAIN_LIGHTPANDA_PROXY_BEARER_TOKEN`; a requested proxy is never retried
  without the flag, so a launch failure cannot silently expose the host IP.
  Also sharpened the MCP `cdp_urls` / `per_backend_concurrency` / session-proxy
  descriptions and the proxy-routing docs with affinity, health-check and
  sticky-profile rules. Skill version **0.13.4**.

- **skills: the shipped agent skill is hardened against its ClawHub audit findings, and its risky
  recipes now require explicit human approval.** The safety text no longer quotes scanner trigger
  phrases (main rules 6 and 14, Security & Permissions), and the skill gained a human-in-the-loop
  rule (core-rules 16 plus a SKILL.md bullet) covering payments, deletions, account changes,
  optional cookie consent, proxy routing and authenticated-state moves. The proxy,
  cookie-consent, auth-state export/import, cloud-vision and retained-session guidance gained the
  missing exposure warnings; the consent recipe now prefers reject/necessary-only and is scoped to
  the consent dialog; auth-state imports name the worker session instead of the shared default
  connection. `dist/webrain.skill` was rebuilt so every referenced artifact is in the bundle.
  Skill version **0.13.2**.

- **skills: the shipped skill content is market-agnostic.** `product-market-research` lost its
  Greek nutrition-label vocabulary, Greek retailer names and the single-currency example — it now
  teaches localized-label matching, per-unit value in any currency, and a shop-archetype table
  (server-rendered, static, Stencil, React/Next SPA, Angular SPA). `web-research`'s measured
  examples are anonymized to "two large e-commerce sites". `feed-and-news` and the news-research
  prompt swapped the Greek feed for DW World and a regional-topic example. The tracked `clawhub/`
  packaging mirror was resynced from `skills/webrain`. Sub-skill versions **1.0.1**.

- **docs: the 50-page benchmark card now uses WSL-native Lightpanda 1.0.7 runs
  through DSH MCP with 4 and 6 CDP connections.** The 4-connection run took
  **22.2 s** and the 6-connection run **21.6 s** (50/50, 0 errors), a marginal
  gain on this CPU/origin-bound workload. The chart's Lightpanda memory row is
  still labelled as the earlier Docker reference, not the native WSL run.

- **Release builds are LTO'd across crates into one codegen unit.** `[profile.release]`
  set only `strip`, so every published binary linked Cargo's defaults: 16 codegen units
  and `lto = false`, which is thin LTO *within* our crate only. Calls into `serde_json`,
  `regex` and tokio's futures therefore stayed out of line at every site in the dispatch
  path. `lto = "thin"` + `codegen-units = 1` extends thin LTO across crates and collapses
  the unit boundaries. The two keys are a pair: rustc disables LTO when
  `codegen-units = 1` and no explicit `-C lto` is passed, so `codegen-units = 1` alone
  would have made things *worse*.
  `target-cpu` is untouched on purpose: the shipped x86_64 build must run on any
  x86_64 CPU (pre-SSE4.2, Rosetta), so AVX2-class code stays an opt-in
  (`RUSTFLAGS="-C target-cpu=native"`). There is nothing hand-vectorisable in the
  crate anyway — extraction is serde_json/regex, and the heavy work (parse, layout,
  paint) happens inside Chrome, out of process.

- **core/caps: `caps()` reports engine identity and honest capability flags.**
  `CdpBackend::caps()` keeps `transport`, `parallel_tabs`, `single_target` and
  `stealth`, and adds `engine`, `version`, plus tri-state (`true`/`false`/`null`)
  `layout`, `screenshots`, `parallel_tabs_supported`, `pdf`, `a11y`,
  `trusted_input` and `geo_emulation`. Identity is parsed from the
  `/json/version` body webrain already fetches (`Moli-Version` → moli,
  `Browser` starting `Lightpanda` → lightpanda, version from its token); a
  Chrome-shaped `Browser` stays `unknown` because obscura mimics it, so no
  claim is made beyond proof. `null` means "not proven on this connection",
  never a guessed `false`: only Lightpanda's published cut-overs (layout
  ≥ 1.0.5, screenshots ≥ 1.0.6, parallel tabs ≥ 1.0.7) are derived statically;
  a coarse version such as `Lightpanda/1.0` is treated as unknown, never as
  1.0.0; obscura render/no-render and Moli mock/lazy modes remain unknown. `stealth`
  now also accounts for the `WEBRAIN_NO_STEALTH` path the attach code honours,
  through one shared predicate.

### Fixed

- **Cookie import works with no page attached, and into a proxied session's context.**
  `webrain_setcookies` / `restore_state` / `webrain setcookies` answered
  `CDP error [Network.setCookies]: -32601 'Network.setCookies' wasn't found` whenever the
  connection had no page yet (a fresh `restore_state`, an import before the first navigation):
  `Network` is a page-target domain, and `set_cookies` sent it browser-level. The write is now
  browser-scoped `Storage.setCookies` only (works at zero tabs, takes the proxied session's
  `browserContextId`); there is no page-level fallback — `Network.setCookies` at browser level is
  the failure being removed, and an engine without the Storage command gets its own error instead
  of a throw-away tab. The backend tracks the context `create_proxied_context` built, so a
  proxied session's import lands in *its* jar and the readback reads the same jar. Verified live:
  no-tab import `ok` (was `-32601`), a 403→200 pair after importing an auth cookie, and a
  proxied-context import present in that context and absent from the default one.
- **Curve-captcha guidance corrected against a measured Baidu pass.** Two claims in
  `workflows/captcha-solve.md` were wrong and each cost a live retry: (1) "Verifying…" was described
  as acceptance — it only means the stroke was *registered*, and a rejected stroke shows it too; the
  widget's own redirect (`svcp_stk` on `/s?wd=…`, title `<query>_百度搜索`) is the sole truth.
  (2) The pale/white start cap being `points[0]` is decisive, not cosmetic: the same 19 points at
  `ms=200`, ordered from the far end, reached "Verifying" and were rejected; reversed to start at the
  pale cap they redirected with a valid token first try. The section now also states that the guide is
  an open self-crossing arc (angle-sorting the mask registers and fails), gives symptom-based triage
  (never-started-on-cap / order / expired), records the capture default (`pixel`+`clip`+`webp`+
  `tiles_dir`), the variant tell by canvas count (draw ≈ 5, slider ≈ 17) and the 0.23.0 build skew
  (`drag_path`/`hold`/`frame_box` absent from the shipped binary). `clawhub` mirror synced.
- **An `http_only` crawl now respects `concurrency`.** The HTTP crawl was one
  serial loop, so `concurrency` (default 4) silently did nothing on the fast
  browserless path. It now keeps `concurrency` fetches in flight in a sliding
  window and absorbs results in claim order (per-domain start slots keep requests
  spaced); a fixed batch would wait for its slowest page before refilling.
  ureq is blocking, so each fetch runs on `spawn_blocking` (tokio's guidance for
  blocking I/O) instead of parking a worker; links, `rel=canonical` and
  `meta robots noindex` now come from one DOM parse instead of three, and one
  link list clone per page is gone. `render_if_needed` stays serial because it
  shares one backend. Measured on 16 real `rust-lang.org` pages, warm:
  **1 514 ms at `concurrency:1`, 656 ms at 4, 575 ms at 6, 615 ms at 8** (before
  the PR: 4 071 ms at 1 and 3 887 ms at 8 — no gain).
- **`webrain_tab list` reports the live URL.** The tab map stored only the URL
  passed to `navigate`, so after a click or an in-page route change the list
  still showed the opening URL while `location.href` had moved on. `list_tabs`
  now reads `Target.getTargets` for each tab's current URL (the cached value is
  the fallback when the browser cannot answer).
- **Selector clicks scroll the target into view first.** `webrain_interact
  {action:"click", selector}` dispatched the mouse event at `DOM.getContentQuads`
  coordinates without scrolling; those are viewport coordinates, so a link below
  the fold got a click outside the viewport and the tool answered `ok` while the
  page stayed put. It now calls `DOM.scrollIntoViewIfNeeded` before reading the
  quads. The index-based `webrain_click` path already worked.
- **HTTP transport reads chunked bodies, times out stalled clients, and bounds
  connections.** A valid chunked `initialize` was parsed as an empty body
  (`-32700 Parse error`) because only `Content-Length` was read; chunked framing
  is now decoded under the 16 MB cap. Each header/body read has a 10 s deadline
  (408 on timeout instead of holding the socket forever), and concurrent
  connection tasks are capped at 512.
- **An `http_only` / `render_if_needed` crawl now honours `cache_dir`.** Both
  browser crawls replayed the page cache (title, text, links, TTL) and counted
  `cache_hits`, but `crawl_http` — the fast path static sites use — never read
  or wrote it, so `webrain_crawl {http_only:true, cache_dir:"…"}` silently
  re-fetched every page. It now checks the cache before the GET (a hit skips
  the polite delay too, matching the browser path) and stores successful pages
  afterwards; the `TcpListener` test re-runs the crawl against a stopped origin
  to prove the replay.
- **`mode=table` builds a real grid.** `webrain_table` zipped a flat list of
  `th` text against `td` text, so a `colspan`/`rowspan` table (or a two-row
  header) shifted every value one column and a body `th` became a header. It now
  reads `<thead>` (first `<th>` row as fallback), lays `colspan`/`rowspan` out
  into cells, flattens a multi-level header to `Parent / Child` (`Price / USD`),
  and repeats a spanning cell into the rows/columns it covers.

- **Crawl routes by content type and reads the head correctly.** The HTTP crawl
  now decodes with a `<meta charset>` fallback after the transport charset, sends
  `application/pdf` through the PDF text layer (no text layer is an error, not
  mojibake), keeps JSON/XML/plain text with no links, and records other binaries
  as `skipped: content-type …`. `rel=canonical` targets are queued once
  (`stats.canonicalized`) and `meta robots noindex` pages are counted
  (`stats.noindex`) instead of being promoted as results.
- **`webrain tool` reaches the auth-state tools.** `save_state`/`restore_state`
  were MCP-transport only, because the executor lived inline in
  `handle_tools_call`; it is now a shared `state_tool` served by
  `tools::call_tool` and the CLI's pre-dispatch, with its own `cdp_url`/`port`
  target so no default browser is needed.
- **Crawl content is the article, not the chrome.** The HTTP crawl now uses a
  simplified Readability pass: `nav`/`footer`/`aside`/`header`/`form`/`button`
  (and SVG/iframe/template) are dropped, then the densest paragraph-ish block is
  kept when it holds at least a quarter of the visible text; an index page with no
  dominant block falls back to the scrubbed body, so rows are never lost. Nav and
  footer text also stopped poisoning near-duplicate detection.
- **`mode=jsonld` returns microdata too.** The tool and docs promised "JSON-LD /
  microdata", but only `<script type="application/ld+json">` was read. Schema.org
  microdata (`[itemscope]`/`[itemprop]`, walked per scope into the same shape) now
  arrives in the same list.
- **Extraction quality knobs.** `mode=schema` accepts `dedupe_rows` (SimHash,
  3-bit radius, off by default) and reports `duplicates`; autoschema candidates
  carry `rich` (repeats with >=2 leaf texts) and rank it above raw count, so a
  product card outranks a more-repeated nav list.
- **Tab bookkeeping stops leaking and lying.** A proxy switch closes the tabs it
  replaces (they stayed open, ~56 MB each, uncounted by the tab budget);
  `webrain_tab list` shows the committed URL instead of the `about:blank` a tab
  was opened with; and a crashed/closed target is dropped from the map on the
  first failed command instead of being reused for the rest of a queue.
- **Browser proxy:** `Target.createBrowserContext` no longer sends
  `proxyBypassList: "<-loopback>"` (Chrome's `<-loopback>` removes the implicit
  loopback bypass — the inverse of "loopback stays direct"), and a proxy URL with
  credentials is refused up front: Chrome's `--proxy-server` cannot authenticate
  and would answer 407 or `ERR_PROXY_AUTH_UNSUPPORTED`.
- **Launch readiness checks the CDP signature for Chrome.** The caller spells it
  `"Chrome"`, so a case-sensitive `name != "chrome"` made exactly the one engine
  that exposes `/json/version` take the weaker port-open fallback.
- **Render-if-needed sees SPA shells with a consent banner.** A mount root
  (`__next`/`__nuxt`/`root`/`app`) plus a large document and little visible text
  now asks for a render, and a cookie wall in a browserless crawl is recorded as
  `consent: …` rather than stored as the article. The HTTP crawl populates
  `links_*`/`retries`, and robots/`Retry-After` requests go through the proxy pool
  like the page fetches.
- **MCP session ids are unguessable and unknown ids are refused.** `Mcp-Session-Id`
  is a bearer token for one browser profile (cookies, localStorage), yet ids were
  minted as `sess-<n>` and any unknown header/argument id was created on demand —
  one client could route into another tenant's session. Ids are now 128 random bits
  and an unknown id answers 404, telling the client to initialize.
- **Cookie import names its rejections and keeps partition keys.** `setcookies`
  returns `rejected: [{name, domain, reason}]` for the cookies Chrome will drop
  (`SameSite=None` without `Secure`, expired, missing name) and forwards
  `partitionKey`, so a CHIPS cookie is no longer silently un-partitioned.
- **CLI argument and exit-code fixes.** `diff --max N` no longer counts `N` as a
  third page; `click`/`type` fail on a non-numeric index instead of clicking
  element 0; `login`/`setcookies` exit 2 on missing usage and 1 on missing
  credentials/empty cookie files; `launch`/`login` skip flags and their values when
  reading positionals (`--headless` was read as the URL); and `webrain tool` runs
  scrape/watch/serp/sitemap/`http_only` crawl without a CDP endpoint.
- **Cookie export can be scoped to a site, and import readback is honest.**
  `op=cookies` with `url`/`domain` returns only that host's cookies (`scope` in
  the reply); without one the whole profile jar is returned with `scope: null`,
  which makes the cross-site exposure explicit. `op=setcookies` adds `accepted`
  (sent cookies the jar actually holds by name + domain) beside the whole-jar
  `readback`, so a fully rejected import no longer looks like a success.
- **`webrain_navigate` reports the document that committed, and fails a
  navigation that did not.** The URL was copied from the request, so a redirect
  hid where the caller landed, and a download/204/aborted navigation returned the
  PREVIOUS page's text under the new URL. The CDP reply's `errorText`/`loaderId`
  now decide commit/failure, `location.href` is the reported URL, and a redirect
  or page-authored click to a link-local/metadata target is refused before any
  content is returned.
- **Crawl text is kept whole for dedupe and bounded in the reply.** The parallel
  and HTTP crawls truncated each page to 3 000 chars at collection time, so
  `dedupe_pages` fingerprinted a prefix and merged distinct pages that shared a
  header; the cap now runs after dedupe, the reply honours
  `WEBRAIN_RESPONSE_BUDGET` (`rows_truncated`/`bytes_returned`), and
  `content_truncated_pages` says how many pages were cut. `http_only`/
  `render_if_needed` refuse `crawldir`/`cache_dir`/`autothrottle` instead of
  silently ignoring them.
- **`webrain_batch op=interact` returns a structured JS result in `data`.**
  An array/object return was read as a string, seen as empty, and replaced by the
  whole page innerText — the list an interaction collected was thrown away.
- **`login` proves the session on the login host, not on some other site.** The
  session check read the whole profile jar and matched cookie names only, so a
  `laravel_session`/`PHPSESSID` left by an earlier visit (or another tab) made a
  failed login report `logged_in:true`. Cookies are now attributed to the target
  host (parent-domain rules, dot-boundary suffix match) before they count.
- **A CAPTCHA widget that never populates is no longer "cleared" after 2 s.**
  The wait predicate was true on every page that was not `/sorry`, so login
  submitted an empty token and then blamed the credentials. It now requires the
  widget to be gone, and TOTP verification accepts the RFC 6238 ±1 step;
  `otpauth://` provisioning URIs are accepted as seeds.
- **`seed_from_sitemap` no longer downloads the whole inventory first.** The
  sitemap walk is bounded by `max_pages` on the seed path (`mode=sitemap` still
  returns everything), so a publisher's 100k-URL index cannot stall a 20-page
  crawl.
- **`guard_url` blocks legacy IPv4 spellings of the metadata address.**
  `2852039166`, hex/octal parts and short forms like `169.254.43518` resolve to
  the same address Chrome would dial; they are now resolved before the
  link-local check, alongside `[::ffff:169.254.169.254]`.

- **`serp --engine brave` (and brave in an `engines` set) no longer opens or leaves a CDP
  connection it does not need.** Brave was scheduled as a browser engine unconditionally, so a
  keyed run still attached/launched a browser, and an unkeyed run against no attached browser
  guest-launched Chrome on 9222 and `mem::forget`d the handle — "warm session", which for a
  one-page brave render means the CDP endpoint and the Chrome process outlive the command. Now:
  with `BRAVE_API_KEY` set the search is one HTTPS call and the CLI never touches CDP; without a
  key, brave is **attach-only** (like bing, yandex, baidu, duckduckgo, yahoo) and an attached
  browser renders it, while a guest Chrome is held (killed at exit) only if one was actually
  launched. `browser_engine()` follows the same rule for engine sets, routing a keyed brave
  through the HTTP phase (`brave_api_search`) instead of a tab, and the MCP `webrain_serp` path
  matches: no guest launch for brave without a key, so serving `engine: "brave"` with no browser
  answers from the HTTP fallback chain (`skipped: brave`) instead of spawning Chrome.

- **Moli docs: screenshots and PDF work in `--lazy` *and* in experimental `--realtime`.** An
  independent macOS report (WebRain 0.22.0, Moli 1.1.29) got a screenshot of real page content and
  a one-page PDF whose text was selectable and JavaScript-generated in **both** modes, while the
  default `--mock` mode returns the `renderer layout is disabled; start Moli with --lazy or
  --realtime` error for *both* tools. The paint/layout, screenshot and PDF rows and the Moli
  section in `docs/concepts/browsers.mdx`, the Moli table row in `AGENTS.md` and the skill's
  `browser-selection.md` now say both modes work and that the layout error is a property of the
  default `--mock` mode, not of the tool. `--resource` stays a separate flag in either mode (the
  report's `--resource` note was confirmed). Skill version **0.13.5** (canonical + `clawhub`
  mirror).
- **`clawhub` mirror: restore the `openclaw.requires.bins` metadata.** The mirror is a packaged
  variant of the skill, not a byte-for-byte copy: it carries an `openclaw: requires: bins:
  ["webrain"]` block the canonical `SKILL.md` does not. Resyncing it from the canonical file during
  #167 dropped that declaration — restored here, and the mirror's Moli row is now in sync too.
- **The browserless crawl modes no longer require a browser.** `webrain_crawl {http_only:true}` and
  `mode:"sitemap"` are documented as "no browser" and neither touches a page, but the MCP
  pre-flight connected to CDP for every tool before dispatch, so on a machine without Chrome they
  answered `Cannot connect to browser: CDP endpoint not reachable` — the advertised fast path could
  not run at all. A third browserless short-circuit (next to `webrain_fetch_http` and
  `webrain_download`) now routes them through `SpiderEngine::crawl_http_only`, the core path that
  already takes `browser: None`. Verified against the built server with `CDP_URL` pointed at a dead
  port: `webrain_crawl {http_only:true}` returned the page (title + text) while `webrain_navigate`
  still failed with the CDP error. A unit test pins the decision (spider+`http_only` and sitemap are
  browserless; plain spider/scan/navigate are not).
- **A throttled crawl page is retried after `Retry-After`, not written off as dead.** The browser
  crawl always honoured a `429`/`503` plus `Retry-After`; the HTTP crawl (`http_only`, and the
  render-if-needed path) treated the status as a permanent failure, so a rate-limited origin lost
  every URL after its first burst and the crawl looked like a site of dead links. It now waits what
  the origin asked for (delta-seconds, capped at 30 s like the browser path) — or the shared
  backoff when the header is absent or an HTTP-date — and retries up to `retry`. Transport errors
  retry on the same backoff. Covered by a `TcpListener` fixture that answers the first request
  `429 Retry-After: 0` and the second `200`: the URL is requested twice and the page succeeds.
  The browserless crawl also returns `title` and body text parsed from that same GET now (it used
  to return links only), and no longer calls a short static page a JS shell.
- **Google ads are no longer parsed as organic results.** `div[data-hveid]` is a container the
  ad blocks share with organic rows, so a paid result could be emitted with a fabricated URL from
  its `<cite>` line and ranked like any other. Two layout-stable signals now drop a block before
  extraction: the "Sponsored" badge as the block's first text (windowed to 24 chars, so an organic
  snippet that merely mentions the word survives) and an `/aclk` / `googleadservices.com` /
  `/pagead/` link. Covered by a fixture with an ad-only block, an ad-href block and an organic
  block that mentions "sponsored" — one result survives. Live check on the same query: 10 organic
  rows, unchanged titles, so the filter costs no real results.

- **`webrain_serp`'s schema now declares `http`.** The argument was already read by
  `serp_from_args` (`http_only`: never touch a browser, no guest launch), but it was missing from
  the inputSchema — a schema-validating client could not reach it.

- **Crawl: three wrong paths, all of which lost work or politeness.** (1) The deadline was
  checked AFTER `pop`, and `pop` marks the URL visited — so a crawl that ran out of wall clock
  lost one frontier URL per run, never fetched and never resumed, while the comment above it
  claimed the opposite; the check now runs before the pop. (2) `crawl_http` (`http_only`) fetched
  ONE robots.txt — the seed's — and applied it to every URL, so a `--no-same-domain` crawl obeyed
  the wrong host's rules and never read the origin it was actually fetching; the policy is now
  per-origin at claim time, with that origin's `Crawl-delay` as the politeness floor instead of a
  bare `delay_ms`. (3) The browser crawl slept the politeness floor BEFORE the fetch and then
  again AFTER it when autothrottle was off, so `--delay 500` behaved like 1000 ms per request and
  halved every requested rate; the post-page sleep is gone (the pre-delay is the floor).

- **`webrain_batch` no longer returns a challenge page as content.** `run_on_tab` navigated,
  extracted and built a row with `error: null` — the only `detect_antibot` call in
  `engines.rs` was the crawl path — so a Cloudflare/Turnstile/captcha interstitial came back
  as a successful row whose text read like a page, and every downstream consumer (an LLM
  included) trusted it. The batch path classifies title+text with the same detector and fails
  the attempt instead, which routes it through `retry`/`retry_on` and lands as
  `error: "challenge: cloudflare_challenge"` (AGENTS.md rule 4). The verdict uses the new
  strong-marker-only `detect_antibot_strong`, because it fails a whole ROW: a docs page that
  quotes "403 Forbidden" and "access denied" still scrapes. Measured on two local `file://`
  pages through Chrome 158 — the interstitial row reports `errors: 1` and
  `error: "challenge: cloudflare_challenge"`, the docs row `error: null`.

- **engines/docs: Lightpanda 1.0.7 parallel tabs, and the heavy-page scaling trap.**
  The docs and code comments still described every Lightpanda build as single-target
  (`TargetAlreadyLoaded`), but 1.0.7 accepts multiple tabs on one connection. Measured
  on 8 example.com pages: 1 tab 2.15 s vs 4 tabs 0.36 s. On heavy same-origin Akis
  pages measured through DSH MCP/WSL, 4 CDP connections took **22.2 s** and 6 took
  **21.6 s** (50/50, 0 errors): connections help, but the heavy workload is
  CPU/origin-bound, so the sixth lane is marginal. `webrain_batch` already probes
  and reports the real capability; the claims now match it, and the docs say to use
  connections for heavy work and tabs for light work.

- **`Network.setBlockedURLs` is now optional.** Lightpanda answers `-31998
  UnknownMethod`; `set_blocked_urls` treats that answer as "engine has no block
  list" instead of an attach failure, so session tools work against it while a
  real transport error still propagates.

### Moli integration (issue #101, PRs #145, #166, #172, #173)

Issue #101, opened on 2026-11-12 by the Lexmount/Moli team, asked WebRain to
evaluate Moli through the existing CDP backend. The thread produced four merged
changes:

- [#145](https://github.com/prokopis3/webrain/pull/145) documents Moli as an
  externally started endpoint and adds the `engine-conformance` example
  (commit `17e4e21`, merged 2026-12-09).
- [#166](https://github.com/prokopis3/webrain/pull/166) adds engine identity and
  proven capability flags to `caps()` (commit `8350464`, merged 2026-12-09).
- [#172](https://github.com/prokopis3/webrain/pull/172) documents screenshots and
  PDF for `--lazy` and experimental `--realtime`, and scopes the layout-disabled
  error to the default `--mock` mode (commit `e8ae1bc`, merged 2026-12-10).
- [#173](https://github.com/prokopis3/webrain/pull/173) fixes the install-table
  pipe escape (commit `1940088`, merged 2026-12-10).

Measured on the conformance fixture: Chrome for Testing 151 **20/4/0**, Obscura
v0.2.7 **18/6/0**, Lightpanda 1.0.0-nightly.5816 **10/14/0** (that build is
single-target; 1.0.6+ paints and 1.0.7+ has parallel tabs), Moli 1.1.29
**19/5/0** with `--lazy --resource` and **16/8/0** on the default `--mock`
layout. The 2026-12-11 macOS follow-up reported **18/6/0** with
`--realtime --resource`, with the image-loading row passing. PDF remains a
manual check — the probe does not exercise it — and `--mock` does not hit-test
z-order, so coordinate work needs `--lazy` or `--realtime`. Moli remains an
externally started endpoint: this release adds no install or launch command for
it.

## [0.23.0] - 2026-12-05

### Added

- **captcha: `webrain_eval_in_frame` now sees inside cross-origin iframes.** hCaptcha,
  Cloudflare Turnstile and Stripe Elements are out-of-process iframes: they are separate
  CDP targets, so the old `Page.getFrameTree` + `createIsolatedWorld` lookup returned
  `null` (a live hCaptcha run read `{"result":null}` for a perfectly present widget).
  The tool now falls back to `Target.getTargets` + flattened `Target.attachToTarget` and
  evaluates in each url-matched target; `pick:"largest"` (the new default) chooses the
  biggest viewport, which is the challenge frame (~520×570) rather than its checkbox
  (~302×76) — the two hCaptcha iframes both match `hcaptcha` in their src.
- **pixel: motion bursts — `frames` + `gap_ms` + `clip` on `observe{what:"pixel"}`.**
  `TileEngine::frames` captures 1–8 screenshots `gap_ms` apart (default 420 ms), each
  clipped to `[x,y,w,h]` and written as `frame_NN_tile_000.png`; `clip_space:"viewport"`
  converts `getBoundingClientRect()` coordinates to the document space the capture API
  uses (the missing `+scrollY` is what shifts a clip off the puzzle). Animated
  challenges ("click the place where the dots are coming from") are unanswerable from
  one frame; two or more answer "which way is it moving" in a single tool call.
- **chat: a conversation keeps its runtime session, so closing the page or restarting the
  server no longer forgets it.** The SDK's session id is written per conversation and
  resumed on the next turn instead of starting blank with the transcript replayed on top;
  a new chat mints a new id, a deleted chat drops its row, and a handle the runtime no
  longer holds falls back to a fresh session rather than wedging the chat.
- **chat: a provider you saved can be removed from the model dialog.** The tab carries a
  `remove <id>` button, `DELETE /providers/<id>` drops the row, and the vendor's vault
  entry goes with it. Built-in rows are the catalogue and answer 404, so removal cannot
  delete a vendor the build did not add.


### Changed

- **docs: the README covers the two captcha fixes and their estimated effect.** hCaptcha's
  cross-origin widget now comes back from `webrain_eval_in_frame {pick:"largest"}` in one call,
  and `observe{what:"pixel"}` captures the time series, so the README's new "Hard captchas"
  section states the estimated ~26 min → ~3–6 min reduction (a reconstruction of one agent
  session, explicitly not a benchmark) and links the captcha workflow plus the OOPIF reference.
- **docs: removed stale internal planning and audit notes.** Deleted the old
  `PERF_AUDIT.md`, `ISSUES_OCR.md`, plan/handoff/research files, the duplicate
  legacy `docs/AGENT_DECISION_GUIDE.md`, and the stale `docs/ARCHITECTURE.md`;
  the root `ARCHITECTURE.md` is now the single current architecture map, and
  the durable measurements/constraints moved to `docs/ENGINEERING_NOTES.md`.
- **docs: one installation page.** Removed the duplicate agent-facing `/install`
  page and its nav, `llms.txt` and README links; installation paths live on the
  existing `/installation` page.
- **install: every download shows one portable percent bar.** The shared
  chunked and plain downloaders now render the same ASCII
  `[####----] 100%  X / Y  [rate]` line on Windows cmd/PowerShell, macOS and
  Linux — no ANSI erase escapes or Unicode blocks — and the plain fallback no
  longer prints only bytes/percent. Covers every `webrain install` target.
- **docs: the landing page leads with evidence instead of repetition.** The hero names the
  product and category, adds a copyable agent setup prompt and five proof chips; a proof
  strip one screen down carries the 407-product / 17-call / 0-token run with its measured
  date, a recorded terminal GIF and token bars. The comparison teaser folded into the fit
  matrix, the three-step install section was cut, a "what shipped this month" strip was
  added, and the fourth rotating terminal now covers serp, batch, pdf and watch. Mintlify's
  sanitizer was rewriting `stat` to `mint-stat` and dropping JSX string expressions inside
  `<code>`, while its typographer turned `--` into em dashes in commands; code is now
  fenced or inline, so it copies correctly. Four 1.2-1.4 MB PNG backgrounds became WebP
  (4.3 MB to 120 KB), the jsDelivr motion script is pinned to a commit, and a locally
  generated 196 KB mesh loop (with a WebP poster for reduced motion) sits behind the
  closing CTA. The build validates, and the broken-link and accessibility checks pass
  (primary colour `#3B82F6` -> `#2563EB` for AA contrast). A Vertex AI image generated from
  this machine's `gcloud` account (Gemini 2.5 Flash Image) replaces the workflow diagram in
  the local-first block, and the four command blocks give the copy button its own gutter so
  a long, horizontally scrolling command never runs underneath it.
- **docs: the Crawl4AI comparison is measured against the current release.** The same 40
  docs URLs through both tools, both headless Chromium, both producing markdown, both
  given 6 lanes: `webrain_batch` over the MCP HTTP transport finished in **5.6-11.8 s**
  (median 11.3 s) while **Crawl4AI 0.9.6** took **18.0-18.5 s** pinned to 6 lanes and
  **21.5-28.9 s** on its own default dispatcher. The page states the repeats, the median
  claim, the dispatcher Crawl4AI was given and what the gap is not (markdown conversion
  costs it ~10 ms/page, and 10 permits did not close the gap).
- **docs: the landing page is built around the runtime.** It opens on `The web is your
  agent's workspace.`, explains the three layers (agent, runtime, engines) with what each
  engine cannot do, compares itself to Playwright, Browser Use, Crawl4AI and hosted APIs,
  and ends with four commands from a cold start. The accent is webrain lime, with the
  previous cyan kept for technical detail.
- **docs: the crawl arguments are documented where readers land.** `respect_robots`,
  `seed_from_sitemap`, `retry`, `concurrency_per_domain`, `cache_dir` /
  `cache_ttl_secs`, `crawldir` and `autothrottle` existed only in the skill compiled into
  the binary; the decision guide now carries the table, and every page says 19 tools.
- **build: the CI cache is default-branch only.** All three `rust-cache` steps now save
  only from `main` and keep the artifacts of a failed run, so a PR can no longer evict
  the cache every other PR restores from.
- **core: one engine finder instead of two, and one settings/context upsert.**
  `find_lightpanda` and `find_obscura` were the same 30-line lookup (env var, PATH, home
  candidates, install cache) with two literals swapped, so a discovery fix reached one
  engine only; both call `find_engine` now. The per-conversation upserts behind
  `save_context` and `save_settings` share `save_body` for the same reason.
- **docs: the setup and benchmark sections show the run instead of describing it.** Two
  CSS-animated SVGs render as plain `<img>` — `docs/images/run-flow.svg` (7 KB) for the
  four `Run it` steps, and `docs/images/bench-50-pages.svg` (20 KB) in place of the ASCII
  bar chart. In the benchmark card the seven wall times grow at one rate, so a bar's length
  *is* its wall time, and the same card carries the working-set panel (951–1,001 MB Chrome
  vs 517–582 MB obscura, plus 179–349 MiB lightpanda container memory). No GIF, no script,
  no webfont; `prefers-reduced-motion` falls back to the finished frame rather than a blank
  one.

### Performance

- **docs: the benchmark card carries local lightpanda, measured on the same 50 pages.**
  The card was rebenchmarked through DSH MCP/WSL with 4 and 6 CDP connections: **22.2 s
  and 21.6 s** for the compact JSON-LD read (50/50, 0 errors; per-page means 1.61 s and
  2.33 s). That payload is not the 7-field full-extraction schema used by the
  Chrome/obscura rows, so the wall times are not directly comparable. The memory panel
  keeps the earlier **179–349 MiB Docker container reference**, which excludes the WSL2
  VM. The chart is sorted fastest to slowest on a **0–40 s** scale. `README.md` carries
  the two table rows and both caveats.
- **a11y: one snapshot stops building a path for every element on the page.** `observe`
  with `what=a11y` collected css paths and xpaths for the entire DOM and then kept only
  the nodes carrying a role or a name; the strings for the rest cost O(nodes x depth) and
  were dropped. Paths are now built only for the reported nodes, joined from a segment
  stack at the moment one is reached, and the whole `DOM.getDocument` walk is skipped when
  nothing is reportable. Measured on a synthetic 9 330-element tree: **1 241 682 bytes /
  29 ms** of path strings before, **41 447 bytes / 14 ms** after — 30x less garbage for the
  same output. The accessibility tree is also borrowed instead of deep-cloned before the
  filter runs.

### Fixed

- **core: lightpanda gets the launch flags its capabilities need, and every claim about
  it matches 1.0.7.** `webrain lightpanda` now passes `--cdp-allow-timezone-override` when
  `WEBRAIN_TZ` is set — from 1.0.6 on, without that flag `Emulation.setTimezoneOverride`
  is accepted and *ignored*, so the identity coherence `AGENTS.md` promises silently did
  nothing on this engine — and `--obey-robots` when `WEBRAIN_LIGHTPANDA_OBEY_ROBOTS=1`. A
  build that predates either flag is retried once without them instead of failing to
  start. `webrain doctor` prints the binary's own version, because the build now decides
  what the engine can do. The "no paint engine / fake placeholder PNG" claim is corrected
  wherever it was still published — `README.md`, `AGENTS.md`, the bundled skill, the
  docs pages and `install lightpanda --help` — to the v1.0.6 cut-over: screenshots draw
  from the layout engine there, and `--png-mode reader` restores the old text-only dump.
  The Docker fallback says to pin a version tag, not `:nightly`.
- **chat: a key you saved is used instead of whatever generic key is exported.** The
  model dialog said `catalogue unavailable — http status: 401` for a vendor whose key was
  in the vault, because `provider_target` consulted `WEBRAIN_CHAT_API_KEY` before the
  vault: one exported key was sent to every vendor, so the vendor that owns it answered
  and every other row 401'd. A row's own variables win, then its vault key, then the
  generic export — which still covers any row as a last resort.
- **chat: adding a provider from the model dialog now works with the key you have.** The
  only key-shaped box was the env-var *name*, so a pasted API key was rejected as one and
  the page said "check id, url, model and key env"; the box takes the secret now and the
  server puts it in the vault, and a page built before that change gets its pasted key
  honoured instead of refused. The id is slugified, so "Zro Moonmath" saves as
  `zro-moonmath` rather than failing on the space; saving the same id twice updates the
  row; a saved row under a built-in's name replaces that row's endpoint instead of being
  dropped; and a refusal names the field that was wrong.
- **chat: the provider tabs stop claiming a key they do not have.** `key_present` meant
  "any key is set", so one `WEBRAIN_CHAT_API_KEY` in the shell marked all sixteen
  catalogue rows "key in the environment". It reports that vendor's own variable now,
  with the vault alongside it.
- **release: the published notes are complete.** The body is the version header, the
  changelog section and an `## Install / upgrade` block; it had been the section alone,
  so v0.22.0 shipped without either. The title is passed explicitly, so a release reads
  `webrain vX.Y.Z` rather than the bare tag.
- **docs: the MIT license exists.** The README badge and `Cargo.toml` both declared MIT
  while the repository had no `LICENSE` file.

## [0.22.0] - 2026-11-29

> Per-origin robots and politeness for the crawler, sitemap-first link discovery without a browser, and a chat whose history, stream and background jobs survive a closed tab.

### Added

- **chat: a background job that ends with no tab open is still recorded.** The exit
  announcement only reached the event bus, so a job that finished while the page was
  closed — or while a different chat was on screen — left nothing but a row in a
  process-local registry, and a restart forgot it entirely. Every job row the list
  renders (command, pid, exit code, byte count, output tail) is now written to a `jobs`
  table before the announcement is broadcast, and `GET /jobs` merges stored rows whose
  id the live registry no longer has. A run killed by the OS or an unexpected crash
  still loses its pipe output — the process and its buffer are gone — but any job that
  *finishes* while the server runs survives the tab, the switch and the restart. Pinned
  by `a_finished_job_is_recorded_once_and_survives_a_restart`.
- **chat history: a turn that ends without a final message is committed, not stranded.**
  Stopping a turn, an interrupted tool, or a model error all end the stream with no
  `assistant.message`, which left the draft unsaved until the next boot — the text was
  durable but invisible in the chat that produced it. `assistant.idle`, `session.idle`
  and `agent.interrupted` now flush it into a message immediately (same idempotent
  `flush_drafts` path, so a reply that already committed is not appended twice).
- **chat history: a turn in flight is written as it streams.** `assistant.message`
  arrives once, at the END of a turn, so killing the process mid-answer threw the whole
  reply away. The session reader now keeps a draft — one row per conversation, replaced
  in place, **at most once a second regardless of token rate** — and clears it the
  moment the final message is appended. What a kill can now cost is the last second of
  text, not the answer. The draft is recovered into a message at boot
  (`flush_drafts(None)`, idempotent: a draft equal to the last assistant message was a
  turn that committed and died before the clear, and is only cleared) and before a chat
  is evicted from the live map, which is the one path where a background continuation
  could still be cut off. A deleted conversation takes its draft with it.
  Pinned by `a_draft_becomes_a_message_once_and_is_then_gone`.
- **chat: a reconnect mid-answer resumes from the draft.** `GET /events?convo=` sends
  one `webrain.resume` frame carrying the text this turn has produced so far, before any
  live frame, and the page paints it. That replaces the idea of an event log: the draft
  is already the authoritative "what has been said", it survives a kill as well as a
  reconnect, and nothing has to be retained per subscriber in memory. Pinned by
  `a_conversations_stream_only_carries_its_own_frames`.

- **Link discovery: sitemap-seeded and browserless crawls, plus a full asset
  inventory.** `webrain_crawl mode=spider` accepts `seed_from_sitemap` (seed the
  frontier from robots.txt/sitemap.xml, falling back to the seed URL) and
  `http_only` (pooled HTTP GET + `scraper` for `<a>/<area>`, no tab and no JS —
  the fast path for static sites). `webrain_assets` now also returns
  `documents` (stylesheets, scripts, preloads, iframes, forms, meta-refresh,
  manifest) and `network` (Resource Timing: every URL the page requested, with
  initiator type/transfer size), and its CSS-background pass scans a bounded,
  visible candidate set instead of every node. `webrain_batch op=assets` gained
  the same fields (per-array default 200, max 2000), and the new
  `webrain_batch op=network` collects requested URLs across many pages without
  CDP network arming. A bundled **`domain-links`** skill covers sitemap-first,
  no-sitemap, internal/external, media/documents/network and link-audit recipes.

### Changed

- **chat history: the transcript is stored compressed, and an unchanged save writes
  nothing.** The page rewrites the whole 400-row array every 1.2 s while a turn streams,
  and that body is the same dozen JSON keys repeated — about tenfold deflation. It is now
  gzipped at the fast level and stored as a BLOB when that is smaller (a one-row
  transcript stays plain, so nothing got slower for small chats), and the upsert carries
  `WHERE transcript.body != excluded.body`, so a debounced save that changed nothing
  costs no WAL record and no fsync. Decoding keys off the gzip magic, so a transcript
  written before this change still opens — no migration. Pinned by
  `a_transcript_compresses_round_trips_and_skips_identical_writes`, which also asserts a
  200-row body lands at under half its JSON size.

- `webrain_crawl` frontier canonicalisation now removes tracking/campaign
  parameters (`utm_*`, `fbclid`, `gclid`, `mc_cid`, …) before dedupe, so one page
  reached with different campaign tags is crawled once. Sitemap and HTTP-only
  crawls share the same seeded frontier and the same filters.

- **deps**: `scraper` 0.27 → 0.29, `htmd` 0.5 → 0.6, `ravif` 0.11 → 0.13,
  `criterion` 0.5 → 0.8 and `lopdf` 0.42 → **0.45**. The last one removes a
  duplicate: `pdf-inspector` already resolves lopdf 0.45, so 0.42 beside it
  compiled the whole PDF parser twice — `Cargo.lock` drops ~520 lines with it,
  and the rav1e 0.7 copy that `ravif` 0.11 pulled in went with the 0.13 bump.
  No source changed for any of them: `cargo check --workspace --all-targets
  --features pdfium,chat`, the 244 workspace tests and `clippy --workspace
  --all-targets` are green on the new versions. Actions, at the SHAs Dependabot
  resolved: `softprops/action-gh-release` 3.0.4, `docker/login-action` 4.8.0,
  `actions/setup-node` 7 (the job already pins `node-version: 22`),
  `amannn/action-semantic-pull-request` 6.1.4.

### Fixed

- **mcp: the tool surface's `json!` literal no longer overflows the macro budget.**
  `list_tools` is one nested map for every schema, and the crawl knobs push the
  128-level default recursion limit over the edge — the crate stopped compiling on
  `recursion_limit reached while expanding json_internal!`. The crate budget is 256
  rather than flattening the literal, which would hide the schema's shape.
- **chat: one event stream per conversation.** `/events` is a server-wide broadcast, so
  every tab received every chat's frames and the page filtered them itself — anything it
  did not recognise landed in whichever chat was on screen. `GET /events?convo=` now
  narrows the stream on the server (`convo_prefix`, pinned by
  `a_conversations_stream_only_carries_its_own_frames`), and the page opens one stream
  per conversation, reopening when `current` moves. Four frames the turn emits itself —
  `webrain.model`, both `webrain.error`s and `webrain.usage` — went out with no `convo`
  at all; they are built with `card_frame` now, which is what let another chat's model
  line and bill paint into the chat being read.
- **chat: a new conversation no longer opens "working".** `GET /sessions` reported
  `busy` from `shared.chat(&convo)`, which falls back to the PRIMARY chat for a
  conversation that has never run here — so the flag belonged to a different chat, and
  a brand-new one opened under the previous one's turn. It is now read from that
  conversation's own row, and `processing` is only asked of a conversation that has a
  session. `loadSessions()` stops trusting the summary scalar for the same reason: it
  raises `busy` from the row of the thread on screen, and a turn that ends in the chat
  this page was showing releases the composer even when the frame arrives after a
  switch.

### Fixed (history durability)

- **chat history: a store that cannot open now says so.** `Store::open_at` returned
  `None` on any failure — unwritable directory, locked or corrupt database — and the
  chat then ran memory-only with no word about it, so every message died with the
  process. Each failure now names the step that failed. Beside `journal_mode=WAL` it
  sets `synchronous=FULL` explicitly, so a committed message survives a power cut
  instead of depending on the build's default; a failed message insert is reported
  rather than dropped (`let _ = …` was the whole error path); a poisoned lock recovers
  instead of silently skipping every later write; and `save_rows` refuses to replace a
  saved transcript with `[]`, because the page writes that array whole and an empty one
  cannot be told apart from a read that failed.
- **chat history: the instruments report their own failure.** `record_turn`,
  `save_context` and `save_settings` returned a `bool` whose only reader logged
  `saved: false`, so a row that never landed left a reopened turn showing a column of
  dashes with nothing saying why. Each now names the conversation and the row it could
  not write.

## [0.21.0] - 2026-11-27

> Per-conversation chat sessions, the DeepSeek Harness bundle, and static-musl builds without `chat`.

### Added
- **`dsh-webrain`: webrain as an installable DeepSeek Harness bundle.** `dsh`
  composes MCP servers through Loader patches rather than a client-side JSON
  file, so webrain ships a bundle under `integrations/dsh-webrain`: one
  `@deepseek-ai/dsh-mcp-client` row over stdio (`webrain mcp`) exposing the
  tools as `mcp__webrain__*`, with display metadata, icon, detail document and
  eight locales. Installs from the `@ixnk` npm scope, a pinned commit, a local
  directory, or Plugins → Add plugin; configurable via an `id: webrain-mcp`
  patch and fails visibly when the binary/engine is missing. New
  `docs/mcp/deepseek-harness.mdx` covers the failure modes found while
  dogfooding; `scripts/check-bundle.mjs` validates the bundle and
  `.github/workflows/publish-dsh-plugin.yml` publishes it on release tags.
- **`dsh-webrain` starts webrain with `WEBRAIN_STEALTH_NOISE=0`.** The MCP row
  carries the same fingerprint-noise choice `webrain chat --serve` makes for
  itself; `'1'` in a row override restores the shim. Bundle `0.1.2`.

### Changed
- **crawl: a host's own `Crawl-delay` now applies to that host.** Enforcing
  robots per origin was incomplete while the politeness delay still came from
  the seed: a slow stranger and a fast seed were paced by the same number. The
  per-request delay is now `max(caller delay, seed floor, target origin floor)`
  on both crawl paths, so an origin asking for 2 s is honoured even when the
  seed asks for 0.2 s — and an explicit 3 s from the caller is never lowered.
  Three-case unit test covers the composition.
- **crawl: `cache_ttl_secs` bounds a replay cache's age.** `cache_dir` entries
  never expired by default — right for one selector session, wrong once the cache
  outlives a deploy. A TTL turns an older entry into a miss, deletes the file so
  the refetch replaces it cleanly, and still reports through
  `cache_hits`/`cache_misses`. `0`/omitted keeps the previous never-expire
  behaviour. Test writes an aged entry, proves the miss and the file removal, and
  that `TTL=0` still serves.
- **crawl: robots are enforced per origin, not per crawl.** A cross-host crawl
  (`same_domain:false`) used to fetch robots.txt once for the seed and apply that
  policy to every host it reached — blocking a stranger's pages by the seed's
  rules, or ignoring a stranger's `Disallow` entirely. Rules are now resolved at
  **claim time** for the URL's own origin and cached per origin for the rest of
  the crawl; the seed origin is pre-seeded, so a single-host crawl behaves as
  before. Enqueue-time robots filtering is gone: a link's origin is only known
  when it is about to load. Tests cover two stub origins with different
  policies resolving independently, and a cached answer still served after both
  servers are gone.
- **navigate / batch / crawl: per-request headers.** `extra_headers` (object)
  and its `referer` shortcut are applied with `Network.setExtraHTTPHeaders`
  before every navigation, merged with the browser's own header set. They are
  re-sent on each navigation and an empty list clears them, so one page's
  `Referer`/`X-*` cannot leak into the next page on a reused tab (CDP keeps the
  set sticky per session). Names/values containing CR/LF, a colon or spaces are
  dropped instead of forwarded — a CR/LF in a value is a request-splitting
  attempt, and a header object is a JSON boundary, not a header boundary.
  Verified against an echo endpoint: `X-Webrain-Test` + `Referer` present on the
  first navigation and absent on the next one that sent no headers.
- **crawl: `cache_dir` replays stored pages while iterating.** Successful pages
  (title, text, links) are written as one JSON per URL — atomic temp-file +
  rename — and a later run serves them from disk instead of the network: no
  fetch, no polite delay, no retry budget spent. Failures are never cached
  (replaying a transient error would look like a site that is still down), and
  an entry whose stored URL differs from the requested one is ignored rather
  than trusted. The stats block reports `cache_hits`/`cache_misses`. Verified on
  a 3-page crawl: first run 3 misses / 3.2 s, second run **3 hits / 0.3 s**.
- **crawl: per-domain concurrency cap.** New `concurrency_per_domain`
  (0–32, default `0` = off) bounds in-flight requests to a single host while the
  global `concurrency` still governs the worker count — so a crawl of many hosts
  can stay wide while one host is held to e.g. 2. The claim decision and the
  counter bump happen under the same lock, which is what stops the cap from
  overshooting; a URL that cannot start stays in the frontier (skipped, never
  dropped) and the next finishing worker picks it up. DFS still consumes from the
  back, so the cap does not silently reorder the crawl. Verified live: six
  same-domain links at `concurrency:3`, `concurrency_per_domain:1` → 6 pages in
  6.3 s, no stall, `pages_ok:6`.
- **crawl: the stats block now explains the crawl, not just its size.** Beside
  `pages_ok`/`pages_err` the reply carries `links_seen`, `links_offsite`,
  `links_filtered`, `links_robots`, `links_duplicate`, `challenged` and
  `retries`. A page that ended as a gate is counted in `challenged` (its error
  is `challenge: <kind>`), skipped links say *which* filter dropped them, and
  `retries` makes the backoff budget visible. Both crawl paths update the same
  `CrawlStats`, the parallel one under the shared lock, so a concurrent crawl
  reports identical counters to a serial one. Verified live: `links_seen:1`,
  `links_offsite:1` on a seed whose only link leaves the domain.
- **crawl: a blocked page is retried instead of recorded as content.** The
  `retry` budget now covers both load failures and anti-bot challenge pages:
  500 ms → 1 s → 2 s → 4 s (cap 30 s), raised to the origin's `Retry-After`
  when it sends one (delay-seconds or HTTP-date). A page still blocked after the
  budget is recorded with `error: "challenge: <kind>"`, so stats keep counting
  it as failed while the gate page itself is not mistaken for data. Both crawl
  paths share the policy; the parallel path now classifies a block with the same
  detector as the serial path. `retry` is clamped to 0–5 (each attempt can wait
  up to 30 s). Four unit tests cover the backoff curve, both `Retry-After`
  formats, epoch conversion, and a live 429 stub that proves the header is read.
- **crawl: `respect_robots` now applies a real robots policy.** `Allow` and
  `Disallow` are matched on PATH+QUERY with longest-match precedence (`Allow`
  wins an equal-length tie), `*` wildcards and a trailing `$` anchor are
  supported, and `Crawl-delay` / `Request-rate` become a politeness floor under
  `delay_ms` (a floor, never an override — an explicit 2 s delay is not lowered
  to a 0.5 s `Crawl-delay`). Before this, the crawler read only lowercase
  `Disallow:` prefixes: an `Allow:` carve-out inside a blocked tree was ignored,
  and `Crawl-delay`/`Request-rate` had no effect at all. Both the serial and the
  parallel crawl paths now share one `RobotsRules` parser, so their decisions
  cannot drift. Six unit tests cover carve-outs, other-agent groups,
  wildcards/anchors, a blank `Disallow`, the delay floor, and the floor-vs-delay
  precedence. Verified end to end with `webrain_crawl` (`respect_robots:true`).
- **chat: one runtime session per conversation.** Every conversation now owns
  its runtime session, live state, busy flag, settings, approval cards and
  uploads, so two chats can work concurrently instead of sharing a single
  `live`/`busy`/`convo`. `POST /turn` names its conversation and the other
  routes take `?convo=` with a last-opened fallback; turn state, uploads and
  approval cards are scoped to the conversation that raised them.

### Fixed
- **static musl builds ship without `chat`.** `copilot-sdk` 2.0.1 requires OS
  OpenSSL 3, `OPENSSL_STATIC=0`, and no vendored copy, so a static-pie binary
  cannot carry the feature. The two musl matrix rows build `pdfium` alone;
  every other target still ships `chat`, and the chat guide/install notes now
  state which binary includes it.
## [0.20.0] - 2026-11-24

> Batch extraction over HTTP, restart-safe chat context, and a resizable composer.

### Added

- **chat (html replies)**: the vocabulary a reply may build with grew the shapes a
  dashboard actually needs, and the standing instruction now hands the model a
  copyable skeleton instead of a list of adjectives. `span.pill` gained `.ok` /
  `.warn` / `.bad` tones (`--primary` / `--tertiary` / `--error` — no new palette),
  `div.grid.wide` splits a main column from a rail, `th.num` / `td.num` right-align
  monospaced figures, and a proportion inside a table row is a native `<progress>`
  (nothing needs an inline width, which the sanitiser strips). `check-html-vocab.mjs`
  asserts prompt and stylesheet name the same classes in **both** directions — a
  class the CSS lost renders as bare text, so that drift is silent without it.
- **chat (routes)**: `GET /pending` also reports what the *runtime* is holding —
  `runtime.external` (external tool calls awaiting a result) and
  `runtime.permissions` (prompts reconstructed from event history) — beside our
  own `asks`, in a separate key so an unaware renderer cannot break on them, and
  `POST /pending {request_id, result|error}` answers one. `GET /completions`
  answers the host-driven completion probe (`get_trigger_characters`). Both lists
  and the trigger list come back empty on a local session, so these three routes
  are instrumentation rather than new surface: they turn "does this capability
  exist here" from a reading of the SDK into one call. Verified live:
  `{"asks":[],"runtime":{"external":[],"permissions":[]}}`,
  `{"trigger_characters":[],"supported":false}`, `400 {"error":"request_id"}`,
  `{"handled":false}` for an unknown id.
- **chat (session identity)**: `--serve` names its session at creation
  (`SessionConfig.name = webrain-<convo>`), which is what makes the runtime persist
  it from the start instead of only after the first turn. `GET /name` and
  `POST /name` expose the runtime's own name (`session.name.get` / `.set`), and
  `GET /runtime/sessions` returns `ClientRpc.sessions.list` — the runtime's view,
  including threads this machine's store never wrote. Together they are the two
  halves a resume needs that are not the callback set. Verified live:
  `{"name":"webrain-c1795274324668"}`, a rename round-trip, and the runtime's list
  reporting the same name with `clientName sdk` and the cwd.
- **chat (long-running jobs)**: a process the agent starts with its own `terminal`
  tool outlived the turn but nothing could see it, and `read` *drained* the buffer,
  so only one of the two interested readers could ever have the output. The log is
  now a buffer plus a cursor: `terminal read` still returns only what is new, and
  the page reads the same bytes from the other end. `GET /jobs` lists id, command,
  pid, `running`, `exit`, byte count and a 1.5 KB tail; `POST /jobs {id}` kills
  one without eating the model's unread output. Finished jobs stay readable (the
  newest 20) and `terminal read` on one now ends with `exited with code N` instead
  of leaving the model polling a process that will never print. A new
  `terminal op=list` names every job the session still knows, which is what keeps
  one started many turns ago usable once the context that named it is gone, and
  `/jobs` in the composer shows those rows to the user. A job also *announces*
  its end: one thread per job watches it and publishes
  `{"type":"webrain.job","data":{"id","command","exit","running":false}}` on
  `/events`, because nothing polls the registry on its own and "did my build
  finish" is the question a background job exists to answer. Verified live: a
  `cmd.exe` job at `running:true, bytes:151`
  stayed readable after the model's `read` answered `(no new output)`, `where.exe`
  reported `running:false, exit:2`, and `POST /jobs` answered
  `{"stopped":true,"id":1,…}`.

### Fixed
- `chat`: **an attachment is readable by the agent that was told about it.** Uploads
  landed in `%TEMP%\webrain-chat\<conversation>\` while every file tool — the seven in
  `chat_tools` and the `preToolUse` fence in front of the runtime's built-ins — resolves
  against the directory the chat was started in. So the prompt carried
  `[attached: … → C:\…\Temp\webrain-chat\…]` and the model answered exactly what the fence
  says: *"outside the directory this session is allowed to read"*. A spec sheet could be
  attached, named, and never opened. The directory is now
  `.webrain/attachments/<conversation>/` inside the working directory — the same `.webrain`
  tree the tool-output spill already uses, and already in `.gitignore` — so the path in the
  receipt resolves inside the fence. `WEBRAIN_CHAT_FILES` still names another directory, and
  a read-only checkout still falls back to temp. `GET /attach/<convo>/<file>` also still
  serves a file uploaded before the move, so an old transcript keeps its picture. Verified
  against a running server: an upload answered
  `path: ".webrain\\attachments\\c1795…\\1795…-probe.txt"` (under the working directory),
  `GET` returned its bytes, a file seeded at the old temp path still answered `200`, and a
  missing name still `404`. Test: `an_attachment_lands_inside_the_fence`.
- `chat`: **history search opens in the middle of the page, not in the rail.** The field
  filtered the rail in place, so with a long history the match list landed below the fold
  and typing looked like nothing happened. It is now a dialog — the model picker's shell,
  `.mfilter` input, `.mlist` rows — opened by **Ctrl/⌘+K** or by the first keystroke in the
  rail field, with `↵` opening the selected row (the first, until an arrow moves it) and
  `esc` closing. The matched words in each title and snippet are wrapped in
  `<b class="hl">` and painted with the theme's accent
  (`--primary`), escaped before matching so `&`/`<` cannot split an entity in the `{@html}`
  path. Verified in the page: Ctrl+K opened and focused `#findq`, `install` gave 4 rows and
  8 highlighted spans at `rgb(78,222,163)` / weight 700, Esc cleared the query, typing
  `sentry` in the rail promoted to the dialog with the query carried over, and `↵` opened
  the first match (`/c222`). Budget raised 80 → 81 KB gz for the dialog, with the reason in
  `check-budget.mjs`.
- `chat`: **history search matches the words of a query, not the query as one string.** The
  store ran one `LIKE '%whole query%'`, so `fpv sale` found only a message that said those
  two words in that order — the phrasing nobody types. Each word is now a condition of its
  own, and the rows are ranked by how much of the query they answer: words hit (candidates
  with more of them first), then a hit in the thread's opening message (what the menu shows
  as its title), then the phrase surviving in one piece, then recency. Verified on a seeded
  history: `fpv sale` put the thread titled *find fpv drones for sale…* first, its own
  follow-up second (title hits carry four points), a *dji drone for sale* thread third, an
  `fpv build` thread last, and `groceries` matched nothing. `↑`/`↓` walk the rows (wrapping,
  scrolled into view, pointer hover moves the same selection), `↵` opens the selected row,
  and Ctrl+K takes focus on a **timer** as well as a frame callback: a background tab never
  paints, so the rAF-only path could leave the field unfocused — which is what "Ctrl+K does
  nothing while a turn is streaming" was. Highlights are per word and skip one-letter
  words, so a query of `a` searches without bolding every `a` on the page.
  Covered by `a_multi_word_query_matches_the_words_apart_and_ranks_by_coverage`.
- `chat`: **the model's context survives a restart, because it no longer lives in the
  temp directory.** The runtime's session store — session state, rewind points, plan file,
  tool history, i.e. the context itself — defaulted to
  `<temp>/webrain-copilot-home`, while the transcript and settings sat in
  `<app-data>/webrain`. Any temp cleanup or reboot therefore deleted the context behind a
  history that stayed on screen, and `POST /resume` had nothing to resume: it answers
  `resumed: false`, the page swallows the reply, and the next turn starts from scratch.
  The home now defaults to `copilot-home` beside `chat.db`, and an existing temp home is
  moved there once so current threads keep their resume key. Verified on an isolated
  instance: the dir moved (12 entries under `session-state/`, temp copy gone) and
  `POST /resume` answers `{"resumed":true,"name":"webrain-<convo>"}`.
- `chat`: **renaming a thread no longer breaks its resume key.** `PATCH /sessions/{id}`
  copied the user's title into the runtime's session *name* — the same name `POST /resume`
  looks up as `webrain-{convo}` — so every manually renamed conversation became
  unresumable, silently. The store owns the title; the runtime keeps its name.
- `chat`: **the context panel keeps the last snapshot.** `GET /context` reads the live
  attribution, which only exists while a session is up, so a reload (or a fresh session)
  answered zeros or `no snapshot yet` with the history still on screen. The route now
  stores the last snapshot per conversation and serves it back as `stale: true` with
  `savedAt` when the live answer is null; deleting a thread deletes its snapshot. The
  save half is verified live (a `context` row written on the first `/context` call), the
  read-back half is covered by
  `context_snapshot_is_one_row_per_conversation_and_dies_with_it`.
- `proxy`: **`WEBRAIN_PROXIES` now reaches every HTTP fetch, not just the tools that
  resolved it themselves.** The pool was consulted in `http_search` and in nine
  MCP handlers that called `.or_else(next_proxy)`; `http_agent(None)` still fell back to a
  direct connection, so `webrain read`, `webrain_batch op=scrape|read` and every
  engine-level fetch went out from the host IP even with the pool configured — and four
  tool descriptions promised the pool for exactly those paths. The fallback now lives in
  `http_agent` (per **request**, so a batch spreads across exits), and an explicit `proxy`
  still wins and never rotates. Verified with a dead exit in the pool: `read` fails
  `connection refused` instead of reaching the page, `op=read` fails one row per URL, and
  both succeed again with the pool unset.
- `mcp`: **`webrain_batch op=pdf` is gone instead of lying.** It sat in the op enum and
  the description ("PDF urls[] → markdown + tables + layout, browserless") but `run_batch`
  had no `pdf` arm, so the op fell through to `fetch` — a real PDF URL answered
  `status: ok`, `title: ""`, `text: 0 chars`, `data: null`. Removed from the enum and both
  descriptions, which now point at `webrain_pdf`. PDFs per URL are a real feature (download,
  temp file, extract), not a fall-through.
- `batch`: **every row says which document it read.** Only `op=fetch` filled `title`;
  markdown, extract, eval and interact hardcoded `""`, so a batch that landed on a
  challenge, consent or 404 page answered `status: ok` with `data: []` —
  indistinguishable from "the page had no matches", and impossible to satisfy AGENTS.md
  rule 4 (read the challenge signal) without a second call. One evaluate in
  `run_on_tab` now fills an empty title for all four ops, and the tool description
  spells out the row shape (`data` for extract/eval/interact, `text` for
  fetch/markdown). Measured: a 60-row extract now reports the page's own title at
  1,2 s (1,1–1,9 s before), and costs one extra round trip only on rows whose op did
  not supply a title.
- `read`: **a 403 stops the `.md` retries.** `webrain read` asked for the page, then the
  `.md` route, then `/index.md` even when the site had already refused the first
  request, so a hard-blocked URL spent three blocked requests to say so. The first
  401/403 now ends the loop, so such a URL reports `tried 1 form(s)` instead of 2–3, and
  a normal page still reads (`example.com` → `html, 172 chars`).
- `chat`: **the tab has an icon.** `/favicon.ico` was a 404 on every load. The
  server now answers it — and `/favicon.png` — with the docs site's own logo
  (`docs/images/webrain-logo-rounded.png`), downscaled to 64×64 and stripped to
  **5,100 bytes**; the served shell declares it, so a fresh load never reaches the
  implicit `.ico` request at all. Carried with `include_bytes!` rather than added to
  the verified asset set: it is a picture, it cannot ask anyone to approve anything,
  and the digest machinery exists for the page that can.
- `chat`: **the running state now belongs to the conversation that owns the turn.**
  `runningConvo` was derived from `current`, which moves the moment you open another
  thread — so with a turn running in one chat, every chat you opened showed the Stop
  button, the queue/steer buttons and the rail's running dot, as if the turn were
  theirs. The page now records `busyConvo` where it sets `busy`, and the composer
  draws its running controls only for `runningConvo === current`; everywhere else it
  draws a disabled Send whose title says a turn is running in another conversation,
  above the existing hint naming that conversation. The keystroke path and
  `stopTurn`/`stopAndSend` take the same owner check, so Ctrl+Enter can no longer
  abort a turn from a thread that does not own it. `check-keys.mjs` pins the four
  call sites. Measured in the page with a running turn: away from the owner the
  button reads `send` (disabled), the hint names the owner, there are no mini
  buttons and the dot stays on the owning row; back on the owner it reads `stop`
  again.
- `chat`: **the composer's state belongs to the thread too.** Four more places treated
  page state as if it were the conversation's, found by auditing for the same shape:
  - **The draft.** Text typed in one chat followed you into another's send box, one
    Enter from being posted to the wrong thread. `swapDraft` keeps a map of
    conversation → text and swaps it on all three thread changes (`openConvo`,
    `backToLive`, `newChat`). Measured: "alpha" typed in one thread, a second thread
    opens empty, "beta" typed there, back to the first reads "alpha" again.
  - **The queue of prompts behind a running turn.** Drawn above the composer while
    reading history, where its "send now"/"drop" act on a turn that thread does not
    own. Now only in the live pane.
  - **The cost panel.** `stats` preferred `turnUse` unconditionally, so opening an old
    thread showed the last live turn's tokens and cost instead of that thread's own
    ledger row.
  - **Attachments.** An upload's URL was built from `current` at *send* time, but the
    server stores a file under the conversation that was live when it arrived — a
    switch between upload and send pointed at a directory the file was never in. The
    upload now records its own conversation and the URL is built from that.
- `chat`: **a refresh or a second tab during a turn no longer loses the history.**
  `seedLive` used to bail on `busy` and nothing retried it, so a tab opened (or
  Ctrl+R'd) while a turn was running opened on the hero, or — once the turn ended
  — on the answer alone, with no question above it, until you clicked another
  thread and back. Measured on a 40-message thread: 33 rows before the reload,
  **2 after**, which is the reported symptom. The fix is a merge, not a re-seed:
  when the turn ends the tab reads the conversation once more and puts the rows it
  never saw *in front* of the ones it streamed. How much is missing comes from the
  server's message log — appended once per message and never replaced — so the
  count cannot drift with a stored transcript that is itself a turn behind. The
  prepended rows are re-keyed above the live ids (`each_key_duplicate`), and
  `rowsFor` is only claimed once the pane is whole, because the transcript save is
  a whole-array replace: a partial pane that claimed the conversation would have
  overwritten a complete transcript with its tail. Verified end to end against a
  local slow model: 2 rows mid-turn, 38 after idle, zero duplicate rows, and a
  plain reload still seeds without duplicating.
- `chat`: **nothing remote is fetched until you ask for it.** Two shapes, both about a
  reopened conversation doing network work nobody requested:
  - **The sources list is a disclosure now, and opening it is the fetch.**
    `<section class="evidence">` became `<details>`: collapsed by default, and
    `ontoggle` is what calls `primePreviews`, so each source's title and favicon is
    asked for only then. The rows render with the host and fill in the real title as
    the previews arrive. Measured on a 33-tool-row thread: collapsed, **0**
    `/preview` requests; one click on the summary, 5 requests and the first chip's
    text changing from `google.com` to the fetched page title.
  - **Model-written images are lazy.** A reply can point an `<img>` at any host, and
    reopening a thread used to fetch every one of them at paint time. The sanitiser's
    own hook now sets `loading="lazy"` + `decoding="async"` on every image it passes,
    markdown and raw HTML alike. Measured: two images in a seeded reply, **0**
    requests to their host while lazy — and forcing `loading="eager"` on the same two
    elements fires both requests, which is what shows the gate is the attribute and
    not a broken renderer.

### Added
- `chat`: **the composer's field is resizable, and has a one-click expand/shrink.** A prompt
  needing three screens of pasted text was stuck in a two-row box. The field now drags
  taller from a 9 px handle on its own top edge — `role="separator"`, so the arrow keys
  step the same number the pointer drags — clamped to one row and to
  `min(420px, 55vh)`, with the height remembered per browser like the two rail widths. A
  button at the field's top-right corner toggles one row ↔ 30% of the viewport, and its
  glyph and label follow the state (`ICON.up` / `ICON.down`, `maximise` / `minimise`).
  Verified in the page: a 120 px drag up took the field 70 → 190 px, a 900 px drag down
  clamped it at 41 px, a drag past the top clamped at 305 px (exactly `min(420, 55vh)`),
  ↑/↓ on the focused handle stepped 167 → 191 → 167, the button read `minimise the input`
  while tall and `maximise the input` once shrunk, and a reload came back at the same
  height. Budget 81 → 82 KB gz, reason in `check-budget.mjs`.
- `mcp`: **`webrain_batch` takes a `proxy` for its browserless ops.** The HTTP ops
  (`scrape`, `read`) had no way to name an exit at all — they always went out from
  whatever the engine chose. Now `proxy` pins one for those two ops (browser ops ignore
  it: their exit is the browser's, set at launch or by `cdp_urls`), and omitting it
  rotates the `WEBRAIN_PROXIES` pool per request. Verified: a bad `proxy` fails every
  row, the same call with `op=fetch` still returns the page, and with no pool the ops
  read normally.
- `mcp`: **`webrain_batch op=read` — `webrain read` for N URLs, no tab.** The reader
  itself was single-URL, so a docs crawl was N `read` invocations; `op=markdown` was the
  batch option but it renders in a tab and skips the negotiation. `op=read` runs the whole
  `read` path per URL on a bounded pool of blocking fetches — markdown negotiation, `.md`
  retry, nearest `llms.txt` — and puts the payload in `data` (`source` says `markdown` /
  `text` / `html`, never duplicated into `text`). `read`'s payload gained a `title`, so a
  batch row can name the document it read. Measured: 3 URLs in 1 333 ms, no tabs — a docs
  page answered `source: markdown`, 19 410 chars with its `llms.txt`; a static page
  `source: html`, 172 chars; a host that refuses HTTP failed as its own row.
  The verb's own selection works per row as well — `filter`, `outline`, `max_chars` — and
  `query`+`top_k` bm25-prune the markdown that row produced, through the one `prune_md`
  `op=markdown` now shares instead of its inline copy. Measured on two docs pages:
  19 410 → **247** and 14 096 → **292** chars for `install the SDK`, `outline` answered
  19 and 15 headings, and `filter: Initialize` returned that section in both rows.
- `mcp`: **`webrain_batch op=scrape` — the CSS schema as a batch, over plain HTTP.** The
  schema path existed twice and only one of them scaled: `webrain_extract` / `op=extract`
  ran it in a browser tab (56 MB each), while `webrain_scrape` ran it browserless for
  **one** URL. So N static pages meant N calls, or N tabs. `op=scrape` takes the same
  `base_selector`+`fields` and runs them on a bounded pool of blocking HTTP fetches —
  no tab, no render, chunked by `concurrency`. Each row is
  `{url, title, status, data, error, ms}`, and a host that refuses an HTTP client fails
  **that row** (`403`) instead of looking empty. Measured: 4 URLs in 736 ms total
  (82–168 ms per row), the blocked host reported as its own 403 row.
  `http_fetch_extract` also reports the document `title` now, which is what makes a
  challenge/consent page visible on the HTTP path.
- `cli`: **`webrain read --browser` — one URL as markdown, even when the host refuses
  an HTTP client.** `read` is plain HTTP by design (markdown negotiation, `.md` retry,
  `llms.txt`), so a shop host that answers 403 to every non-browser client had no answer
  in that verb, only "use `webrain_batch op=markdown` instead". `--browser` navigates the
  attached Chrome and runs the **same tail** — convert, `--outline`, `--filter`, `--max`
  — reporting `source: browser`, so the flag changes the transport and nothing else.
  `read_url`'s tail moved into one `finish()` both transports call, so the two cannot
  drift. The plain-HTTP failure now names the flag instead of leaving the caller to guess.
  Verified on three URLs: a static page still reads over HTTP (`html, 172 chars`); a
  store host that 403s HTTP returns 50 KB of markdown with `--browser`, its `--outline`
  tree and a `--filter` section holding the real spec table (FC, MCU, geometry, gyro,
  ESC, motors); a second bot-blocked host renders too.
- `mcp`: **a JS argument can be a file, so it never has to be escaped twice.** `js`
  (`webrain_eval`, `webrain_eval_in_frame`, `webrain_add_init_script`, `webrain_batch`
  `op=eval`) and `interaction` (`op=interact`) now accept `@path/to/file.js` and run the
  file's text verbatim. Inlining a script meant escaping every quote, backslash and
  `\s+` into JSON — a first attempt at a real scrape died on exactly that
  (`args must be JSON … key must be a string`), and only a retry through `@args.json`
  recovered. A leading `@` that names no file is still JS, so a typo fails loudly
  instead of running an empty script. Verified: `{"js":"@probe.js"}` answered the page
  title plus `anchors: 254`, and `js_arg_reads_a_file_only_when_it_exists` pins
  literal, missing-file and real-file.
- `chat`: **Settings → Skills lists the cross-tool tree, `~/.agents/skills`.** That is
  where the `npx`-style skill installers put their work, and the runtime reads only its
  own directory — so a skill installed for every other agent on the machine was in no
  list at all. `GET /skills` now answers with both: the runtime's rows, then every name
  under that tree the runtime did not already report, as `enabled: false, live: false`
  with `~/.agents/skills · not loaded by this session` as its note. `live: false` is what
  keeps a switch off those rows — a toggle there could only fail. Measured on this
  machine: **1 live skill + 896 from the cross-tool tree**, and exactly one switch in the
  list. Because that many rows needs a way in, the Skills and MCP tabs took the model
  picker's filter box (`filter 897 skills`; typing `figma` leaves `figma-automation`),
  and the empty state says when a filter is what emptied it.
  `webrain_core::skills::agents_dir()` is the read-only resolver — `HOME`, else
  `USERPROFILE`, and only when the directory exists — with a unit test for each of those
  three cases.
- `chat`: **the composer's menus are the session's, not a hard-coded sample.** `GET
  /catalog` asks the runtime for its own built-in descriptors
  (`session.tools.getBuiltinDescriptors`) instead of assuming four names, so `#` lists
  what this session can actually call — `web_fetch`, `grep`, `glob`, `view`,
  `apply_patch`, `update_todo`, `tool_search_tool`, the agent tools, the PowerShell
  pair. Measured on two live sessions: **32 and 33 built-ins** alongside 42 commands,
  43 tools and 8 skills, with **0 duplicate names**, because every row now enters
  through one `seen` set — a name reachable two ways is offered once, whatever its
  sigil. Other configured MCP servers' tools are enumerated too (only this binary's
  own server was ever listed), and an agent tool stays hidden while delegation is off
  because `tool_filter` withholds it.
- `chat`: **session info, behind the context ring.** The right rail's context bar is
  now a button: a 0–100 ring with `used / limit`, opening the runtime's own six
  buckets — `system prompt`, `instructions`, `tool definitions`, `messages`, `reserved
  for reply`, `free` — straight from `metadata.getContextAttribution`, so a category
  the page invented cannot appear. Measured on a mock turn: 483 + 2,426 + 31 + 6,400 +
  118,660 against a 128k limit, ring at 3.18/100. A **compact history** button runs the
  runtime's own `/compact` through `POST /command`, asks first, and is disabled while a
  turn is live — compaction rewrites the history that turn is reading. Verified:
  `compacting history (manual)…` → `history compacted — 1,386 tokens, 3 messages
  removed`.
- `chat`: **a picture in an answer is a picture, not a link.** Two sentences a model
  actually writes now render — a link whose target is an image (`[…/x.jpg](https://…
  /x.jpg)`), and inline code naming a file this machine already has
  (`` `output/shots/shot_*.jpg` ``). Both become the same `figure > a > img` +
  `figcaption` frame `![]()` already used: caption is the only name the model gave,
  capped at 22 rem so a 1080×1920 screenshot cannot own the column, `loading="lazy"`
  unchanged. A link is only upgraded for a real destination (`http(s)://`, `/`, `./`)
  — `javascript:alert(1).png` ends in a picture's extension and is not one — and only
  `.png/.jpg/.jpeg/.gif/.webp/.avif/.bmp`; `svg` is out because the frame's own link
  opens the file as a document. Measured in the browser: the reported
  `resize.indiatvnews.com/.../retrtytytyaaadd-1685528317.jpg` link rendered as a
  figure at **199×352** from a **1080×1920** source, and a local
  `output/shots/shot_1795457900851.jpg` at **354×352** from 929×925.
- `chat`: **`GET /local?p=<relative path>`**, so that second case has something to
  load. Three fences, because this is the one route that reads a path a model chose:
  relative only, still inside the directory the chat was started in *after*
  `canonicalize` (which collapses `..` and resolves a symlink to its real target), and
  an image by `mime_of` — that match is the whole allow-list, so JSON, CSV and HTML
  cannot be read back out. 32 MB cap checked before the read, `nosniff` on the reply.
  Verified against the running server: the two real artifacts returned `200
  image/jpeg` (83,173 and 607,823 bytes), while `notes.txt`, `../Cargo.toml`, a
  directory, an empty `p` and `C:\Windows\win.ini` all returned `404`. Unit test
  `a_local_picture_is_readable_and_nothing_else_is` pins the same set, including the
  same picture reached across the tree boundary.
  A path that only *looks* like a picture but is not there costs the frame and
  nothing else: one capture-phase `error` listener puts the `<code>` back in its
  place, so the sentence the path sits in survives the miss.
- `chat`: **the last turn can be edited, the way ChatGPT and the VS Code chat do it.**
  `retry` existed (send the same prompt again) but there was no way to change the
  wording. An `edit` button beside it reads the runtime's newest **rewind point**,
  asks before dropping anything, rewinds the conversation to that turn, and puts the
  old text back in the field for rewriting — the runtime keeps one rewind point per
  user turn, so the newest one *is* the last message. Both buttons are now hidden
  while an old thread is on screen: `lastUser` follows the pane, and sending it would
  post one conversation's question into another. Measured: one turn recorded, `edit`
  clicked, confirm accepted → the pane went to 0 rows, the field held the original
  text, and the note read `rewound · 26 events dropped`.
- `chat`: **five capabilities the page could describe but not use, closed against
  `copilot-sdk` 2.0.1** — the open rows in `docs/CHAT_CAPABILITIES.md`:
  - **An agent picker that switches a live session.** `session.agent.select` moves
    the selection without a rebuild, so `GET /agents` now carries `current`,
    `POST /agents/select {"name"}` switches it (or deselects to the built-in
    agent), and the Agents tab draws "in use" instead of a "use" button on the
    running one. The same reply reports what the session *now* runs rather than
    echoing the request.
  - **Approvals that outlive the card.** An "always allow" answer is stored as
    `server:tool` in `approvals.json` beside the settings, and `WebPermission`
    answers a matching prompt before raising a card — so a second tab, a reload,
    or a turn the model runs on its own is not asked again. Managed approvals are
    never auto-answered (the runtime is saying a policy wants a human), the
    auto-answer posts a `webrain.note` so a standing grant stays visible, and the
    new Approvals tab lists and revokes them. Deliberately not the SDK's
    `modify_rules`: its `kind` is still documented only by example, and a rule
    keyed on a kind that calls everything `tool` would stand for every tool.
  - **Citations, on a premise that was wrong.** The payload is typed after all
    (`Citations { sources[], spans[] }`), so a setting turns on
    `with_enable_citations(true)` and a cited answer lists its sources; off by
    default, because it is experimental and markers cost output tokens.
  - **Removing an MCP server**, which had a route for adding and none for
    forgetting: `POST /mcp/remove` removes it from the runtime's user config and
    reports `{removed, reloaded, attached}` — `attached` being the honest answer
    to "is it gone from *this* session", since a running session keeps what it
    attached.
  - **Attaching a new MCP server to the session that is already running.**
    `mcp.config.reload` re-reads the config file and attaches nothing, which is
    why the page used to promise the server "on the next start". The call that
    does the job is `session.mcp.startServer` **with no config**: it starts the
    already-registered server in this session. `/mcp/new` now makes both calls and
    reports `{added, reloaded, attached, status}`, with `attached` read from the
    session's own list. Measured on a session that had never seen the server:
    `GET /mcp` went from two servers to three, `webrain-self status=connected`, no
    restart.
    `attached` counts only a **connected** server: its first version checked
    presence in the list, so a command that could not spawn came back
    `attached: true` beside `attach_error` — a failure that reads as success.
    Measured both ways: `status=connected` for a real server, and
    `attached:false, status:"failed", attach_error:"… program not found"` for a
    bogus command.
  - `POST /permission` now takes `always` so the page can send the standing grant
    to the side that knows whether it could be written.
  - **A prompt or a resource you can actually use.** `/mcp/items` listed both and
    stopped there — the tab's own comment admitted they "only ever reached the
    model". A prompt is text, so `POST /mcp/prompt` renders its messages and
    `POST /mcp/resource` returns a resource's text; each row's `use` puts the
    result in the composer. Verified against a stdio fixture that ships one of
    each (nothing else here exposes a prompt): `Hello Rust from the fixture` with
    an argument, and `fixture document body`. The MCP tab's "add one" copy now
    says the server is started in this session, instead of "only if the reload
    connects".
- `cli`: **`webrain read <url>` — a page as markdown, over HTTP, with no browser
  and no model.** The last capability the agent-browser comparison called a gap:
  `webrain_scrape` returned raw HTML, so a docs page cost markup tokens and a
  caller who wanted prose had to look elsewhere. The request now asks for
  `text/markdown` first (docs.sentry.io answers it — measured `source:
  "markdown"`), retries `<path>.md` then `<path>/index.md`, and only then converts
  the page — through the same `htmd` converter `webrain_batch op=markdown` uses,
  so both paths produce identical markdown (measured: docs.perplexity.ai and
  astro.build convert, each reporting its nearest `llms.txt`). `source` in the
  reply says which of the three happened, because that is the number that
  explains the token count. `--outline` prints the heading tree (an outline that
  prints nothing now says `0 heading(s)` rather than looking broken), `--filter`
  returns one section, and a heading that does not exist lists the page's own
  instead of answering an empty section. The `llms.txt` walk goes up the path
  segments to the root and reports the nearest non-empty hit — reading it is
  another `read`, since it is plain text.
  One ordering defect was found by running it, not by the tests: `--filter` was
  applied after `--max`, so a cap could hide every heading and the command
  answered "no heading contains …" on a page that contained it. Selection now
  happens on the whole body and only the result is capped.
- `mcp`: **`webrain_network op=har`** — the same captured rows as a **HAR 1.2**
  document, for a tool that speaks HAR (DevTools import, a proxy replay, a test
  fixture). Headers and cookies are events this server does not subscribe to, so
  they are HAR's own *unknown* values (`[]` with `headersSize: -1`) rather than
  invented, and `timings` carries only what was measured (`wait`; send/receive 0).
  `startedDateTime` is real ISO-8601 from Hinnant's civil-from-days — the crate
  carries no date library — tested on the epoch and on a leap day. Verified live:
  2 entries with status, mime, wait and type, on Chrome and on Obscura.
  `op=har` also captures when given `url`/`wait_ms`, because the buffer lives on
  the connection and a one-shot CLI call would otherwise export an empty log from
  a fresh process.
- `core`: **the network plane now states what each engine delivers**, measured
  rather than assumed: Chrome 157 gives log + HAR + body; **Obscura 0.2.5 gives
  log + HAR but no body** (`-32601 No response body found for requestId …`); and
  Lightpanda is unverified. An empty capture now carries a `note` — "the page made
  no requests, or this engine does not implement the CDP Network domain" — because
  a bare `total: 0` reads as the wrong conclusion.
- `cli`: **`webrain tool` — the whole MCP surface from a shell, with no model in
  the loop.** A user without an LLM key could drive 7 webrain commands and could
  not extract anything structured: `docs/reference/cli.mdx` said "for CSS
  selectors use the MCP tools instead", which needs a client and a model. `webrain
  tool <name> '<json>' [--url URL] [--raw]` delegates to `webrain_mcp::call_tool`,
  so all 19 tools are reachable on an argv and a tool added to the server is
  reachable the same day — there is no second dispatch table to drift. Bare
  `webrain tool` lists the names; `--url` navigates first (most tools read the
  current page); `@file.json` passes args from a file; `*_b64` fields in a reply
  are replaced by their size unless `--raw` (a screenshot reply was 46 KB of
  base64 at a terminal). Exit 1 when the tool reports an error.
  Verified live: `webrain_extract mode=table` returned 13 tables from a Wikipedia
  page, `webrain_network op=log` returned the request rows for a URL, and
  `webrain_observe what=state` navigated and answered. One bug found and pinned
  by test while writing it: the first non-flag argument was taken as the JSON, so
  `--url <u>` fed a URL to `serde_json` and every call with `--url` and no
  explicit args died with "expected value at line 1 column 1" — the split is now a
  pure `parse_tool_argv` with four tests.
- `cli`: **`webrain pdf <file|url> [--json]`** — a PDF's text as markdown, and a
  stderr line naming the pages the text layer cannot deliver (`15 pages, 3
  image(s), vision needed on 5,6,7,…,15` on a 15-page paper). Browserless like
  `diff`: `pdf_extract` opens the file or fetches the URL itself. Verified with
  `CDP_URL` pointed at a dead port, which is the proof it needs no engine.
- `docs`: `reference/cli` gains a **No key, no model** table — the twelve jobs the
  binary does alone (fetch, extract, network log + body, assets, console, crawl,
  serp, screenshot, pdf, diff, watch, batch) with the exact command for each, and
  the three `webrain tool` recipes that replace the old "use the MCP tools
  instead" sentence. Its opening claim that "every engine and tool has a CLI twin"
  was false for 12 of the 19 tools and is now true via `tool`.

- `mcp`: **`webrain_network` — the page's own HTTP traffic, with bodies.** The
  commonest way to scrape a JavaScript app is to stop reading the DOM and read the
  XHR that holds the JSON; the server subscribed to no network events at all, so an
  agent had to reach for `eval` + `performance.getEntries()` and never got a body.
  `op=log` arms CDP capture (optionally navigating, then dwelling `wait_ms`) and
  returns one row per request — `id, url, method, type, status, mime, bytes, at,
  ms, failed`; `op=request` returns that response body (base64-decoded, 200 KB cap,
  a JSON body also parsed as `json`); `op=requests` re-reads the buffer; `op=clear`
  empties it; `filter`/`type`/`status`/`limit` narrow it. The reader now folds three
  events (`requestWillBeSent`, `responseReceived`, `loadingFinished`,
  `loadingFailed`) through one pure `absorb()`, and the URL list `capture_media`
  used became rows in the same buffer — one source of truth, both consumers.
  Measured on real Chrome: 97 requests on github.com across six resource types, a
  220-word JSON body read back from `api.github.com` (`stargazers_count` parsed),
  and a load-time `fetch` captured then read (511 bytes → 577-char body).
  Four things measurement changed while building it: the arm **stays on** after
  `log` so `log → interact → requests` shares one buffer; the buffer is cloned, not
  taken, because `op=requests` reads it twice; a redirect chain is one row, not one
  per hop; and an entry with `bytes: 0` has no body to give (Chrome answers "No data
  found for resource with given identifier") — a cache flag I added for that theory
  was **removed** once a cache-proof URL showed the flag was not the cause.
  Tool count 18 → 19 across the guide, README, reference page and docs.

- `chat`: **add an MCP server from the page** — the MCP tab could list and switch
  servers and had no way to add one. `POST /mcp/new` writes it with
  `mcp.config.add` (the public user-config RPC, not the internal
  `reloadWithConfig` shape), follows with `mcp.config.reload`, and the tab re-reads
  the list and says which of the two happened. Proven end to end: the entry landed
  in `mcp-config.json` in the runtime home, the next start listed it as
  `source: user, status: connected`, and a bad name or non-JSON config is a 400.
- `chat`: **elicitation** — a structured question from the agent or an MCP server is
  now answered instead of dropped. The JSON schema's fields are asked one at a time
  on the existing `ask_user` card (`enum` → buttons, `boolean` → yes/no,
  `integer`/`number` → parsed, `string` → freeform) and coerced to the declared
  type before `ui.handlePendingElicitation` accepts them. A field a card cannot
  draw — an object, an array — declines the whole request rather than submitting
  a value the server never asked for.
- `chat`: **MCP sampling is no longer a hang** — `sampling.requested` is resolved
  with the protocol's reject and a note naming the server that asked. Answering it
  is impossible on this SDK: `UIHandlePendingSamplingResponse` and
  `McpExecuteSamplingRequest` are both empty structs, so neither a completion we
  ran nor the raw MCP messages can cross the typed boundary.
- `chat`: **the runtime's own slash commands** — the composer's `/` menu was ours
  alone, so `/compact`, `/model`, `/usage` and 26 others existed and were never
  offered. `GET /catalog` now appends `session.commands.list` after our own
  entries (deduped by name), and picking one posts to the new `POST /command`,
  which invokes it and renders the answer: output text, a prompt placed in the
  composer, or a note that the command wants a surface the page does not have.
  `commands.execute` is not used — it refused all 29 with `No client found for
  command`, being the path for a host that registered handlers.
- `chat`: **agent-definition tools** — `read_agent`, `write_agent` and
  `list_agents` were in the hide list but never in the allowlist, so they were
  excluded whether delegation was on or off: `task` could spawn a worker and the
  model could not see what it may spawn from. They are served with the switch.
- `chat`: **all six `subagent.*` events** — `selected` becomes a note naming the
  definition and its tool count, `configured` writes the child's model and turn
  shape onto the running-agents row, `deselected` is recognised as empty by
  contract. `check-subagent-events.mjs` keeps the arms equal to the wire ids.
- `chat`: **resume** — `POST /resume` continues the current conversation on the
  runtime's own session (`sessions.list` → `resume_session`) instead of replaying
  the transcript onto a blank one, so the model gets its context back: plan file,
  rewind points, tool history. The page's transcript is unchanged.
- `chat`: **plan-mode and auto-mode handlers** — the agent can ask to leave plan
  mode (the card's buttons are the plan's own actions) and to retry a rate-limited
  turn on the auto model. Both reuse the `ask_user` card; without them the SDK
  sends `requestExitPlanMode: false` / `requestAutoModeSwitch: false` and the
  capability is silently absent.
- `chat`: **nine events the page was dropping** — reused approvals, mid-session
  tool/skill/MCP changes, spend checkpoints, runtime messages, a failed
  compaction, and a tool waiting for user input.
- `chat`: **`parallel_tools` switch** — one turn may ask for several tool calls
  at once (`inference.allow_multiple_tool_calls`, on by default in the Runtime
  tab). Creation-time in the SDK, so flipping it reports `restart: true`.
- `chat`: **model allowlist** — the Runtime tab's "models the runtime may use"
  (`policy.allowed_models`). Empty means unrestricted; naming models turns a typo
  into a refusal when the session is built instead of a provider error mid-turn.
- `chat`: sessions now identify themselves as `webrain` instead of the generic
  `sdk` in the runtime's own session list (`client_name`).

### Changed
- `chat`: **the two drawers are exclusive.** On a narrow screen both rails are overlays,
  and opening one left the other behind it — a tap on the sessions button could land on
  the instruments drawer. Each door now closes the other: the deck carries `open` or
  `instopen`, never both. Verified at 560 px by class after each click — `deck` →
  `deck open` → `deck instopen` → `deck open` → `deck instopen`.

### Changed
- `docs`: **the chat guide and the README now say what the page actually does.** Synced
  from the entries above: the picture frames and `GET /local`, `POST /command` and the
  session-info panel it drives (grouped percentages, the reservation as a count, compact
  history), the `/catalog` answer that includes the runtime's built-in descriptors and
  other MCP servers' tools, the cross-tool skill tree in Settings → Skills, edit-last-turn,
  both drawers (1100 px for instruments, 860 px for sessions), and the two rules the
  defects taught — a running turn belongs to its own conversation, and a reload merges
  rows instead of replacing them. The route table gained `/favicon.png` and `/local`.
- `chat`: **session info moved to the dock and speaks percentages.** It lived in
  the instruments rail, which is `display: none` below 1100px — on a tablet or a
  phone the context ring did not exist at all. It now sits in the composer's
  control row at the right corner beside the model button (it carries the `auto`
  margin; without a ring the model keeps it), and the panel opens upward as the
  mode menu does and **closes on any click outside it**, like the model dialog —
  verified: a click inside the panel leaves it open, a click on the transcript
  closes it. The rows are grouped and quoted the way the Copilot chat's own
  session-info panel reads — `Reserved for response` as a count (it overlaps the
  allowance rather than occupying it), then **System** (System Instructions,
  Tool Definitions) and **User Context** (Messages) as percentages of the prompt
  allowance, with a share under 0.1% printed as `<0.1%` instead of `0.0%`. Above
  them, one bar splits the same allowance into segments so the reservation and the
  occupied categories are visible on one line. Measured on a mock turn:
  `4k / 128k tokens · 3%`, System Instructions `0.4%`, Tool Definitions `1.9%`,
  Messages `<0.1%`, reserved `6k`, four bar segments. The header now reads the
  same `session.usage_info` figure the ring does, so the button and the panel can
  no longer disagree. The reservation is a **dashed** segment on the bar rather than a
  solid block: it overlaps the allowance instead of occupying it, and a solid fill read
  as tokens already spent.
- `chat`: **the panel grew the third group the Copilot one has — Uncategorized → Other.**
  It is the derived remainder: the runtime's `totalTokens` minus the categories it
  names, shown only when that remainder is non-zero, so a session that attributes
  everything gets no invented row. Verified by stubbing `/context` with a 5,000-token
  total against 4,788 named: `Other 0.2%`. There is deliberately **no Tool Results
  row** — this SDK reports user, assistant and tool messages as one `messages` figure,
  and splitting it would be a guess.
- `chat`: **the instruments rail has a door below 1100px, and the "latest" button no
  longer paints over the dock's panels.** The rail was `display: none` under the
  breakpoint, so on a tablet or phone the readouts simply did not exist; it is now a
  right-hand drawer opened by a small topbar icon — the mirror of the sessions drawer,
  stopping above the composer, closed by default. Measured at 1000px: off-screen at
  x=1000, 728–1000 when opened, off again when closed. The composer sat at z-index 3
  while the "latest" button is 10, so the context panel (a child of the composer)
  painted *under* it; the composer is 12 now, above the button and below both drawers
  (30) and the dialogs (40). Verified with `elementFromPoint` inside the overlap: the
  point resolves to the panel.
- `chat`: **settings lists scroll inside their box, and the form's action buttons match
  the dialogs'.** The Skills / MCP / Agents / Approvals lists (`.mng`) had no height cap,
  so a long registry pushed the form — and the button under it — out of the card; they
  now take the same `max-height: 40vh; overflow-y: auto` window the model picker's
  `.mlist` uses (measured: both compute to 360px at a 900px window). `create skill` /
  `add server` / `create agent` were bare `<button>`s inside the form, so they read as a
  quieter thing two tabs away from a dialog's `Save`; they are the same primary pill now
  — measured identical to `Save · deepseek-flash`: `rgb(78,222,163)`, radius `999px`,
  weight 600, 38px tall — with the disabled state dimmed rather than restyled.
- `docs`: **the streaming baseline is now a real provider turn, not a mock.**
  `PERF_AUDIT.md` → *Re-measuring* records a measured `deepseek-flash` turn
  (1,201 output tokens, page footer `129.9 tok/s · 9.3s`): a `MutationObserver`
  on the transcript saw **62 DOM updates for a 1,410-char reply — median 23 chars
  per update, p90 39, median gap 17 ms — with zero long tasks.** Reasoning tokens
  land before any answer text (first content update ~8.2 s in), then the answer
  streams in ~1.1 s, so per-frame render cost is bounded by chunk size, not token
  count. The 420-token synthetic stream stays as the harsher offline baseline.
  Two measurement traps are documented because they produced wrong numbers first:
  in-page `setTimeout` is throttled in a tab without OS focus (a 12.1 s turn
  measured as 93 s, rAF frozen 91 s, the whole reply coalesced into one
  1,427-char update), and the first turn navigates, destroying the evaluate
  context.
- `chat`: **`--serve` drops the fingerprint-noise shim by default, and says so.**
  The noise block is what gets a managed Cloudflare challenge through, and also
  the one thing measured to make a page render without ever hydrating (Next.js
  aborts inside `getInitialProps`; with it off, the same browser mounts). So
  `webrain chat --serve` now sets `WEBRAIN_STEALTH_NOISE=0` for itself — inherited
  by the child `webrain mcp` — but only when nobody set it, and only for that
  command: `webrain serp`, every CLI verb and every MCP session launched another
  way keep the shim. The page shows a banner (`stealth fingerprint noise off —
  pages mount reliably here, but a site that fingerprints the browser sees its
  real values. Set WEBRAIN_STEALTH_NOISE=1 and restart to restore`), the terminal
  gets the same paragraph at boot, and `GET /settings` now reports
  `stealth: {noise}` so the page states the switch it is actually running with.
  The switch has one definition (`webrain_core::backends::cdp::stealth_noise_on`)
  instead of the CLI guessing at it. Verified both ways: unset → `noise:false`,
  the stderr paragraph, the banner; `WEBRAIN_STEALTH_NOISE=1` → `noise:true`, no
  paragraph, no banner. Budget 78.2 KB gzipped (+0.2).
- `webrain-mcp`: **`handle_rpc` is protocol again.** Its `tools/call` arm was
  1,078 lines — the whole browser-connection, surface-folding, no-state guard and
  token-cost path inside a `match` — and it is now `handle_tools_call`, with
  `handle_rpc` down to **33 lines** (initialize, ping, tools/list, unknown). The
  body was copied range-exactly: the diff against the original arm is empty, and
  the workspace suite (176 tests) is unchanged. `handle_http_conn` (~720 lines of
  hand-rolled routing) is the last of the three and stays open in `PERF_AUDIT.md`.
- `webrain-mcp`: **`call_tool` is a dispatcher again.** Its 61 tool arms moved
  verbatim into nine family functions — `call_page`, `call_session`, `call_crawl`,
  `call_extract`, `call_interact`, `call_read`, `call_batch`, `call_media`,
  `call_toolbox` — so the dispatcher is **40 lines** (was 1,837) and a tool family
  can be read, and reached, without the other 55 tools in the way. The families are
  chosen by `family_of`, a table generated from the arms themselves, so the 61
  names are listed **once**; `every_advertised_tool_is_dispatched_somewhere`
  fails if a future tool is advertised and wired to nothing. The move was
  range-exact and machine-verified before committing: all nine blocks are
  byte-identical to the arms they replace, `nav_opts` moved to module scope, each
  family keeps its own `err` closure. `cargo fmt`/`build` clean, 177 tests pass.
- `chat`: **the shared atoms are one stylesheet again** (`ui/src/app.css`).
  `.tcheck`/`.box`, `.linky`, `.dim`, `.none`, `.gi` and `.ico` lived inside
  `App.svelte`'s scoped `<style>`, so the tools dialog could only *copy* them
  (~28 lines) and any further dialog would copy them again. They are now global,
  imported once by `index.html`, and both copies are deleted: `chat.css`
  89.0 → 87.5 kB (13.86 → 13.78 gzipped) with no visual change. This is the
  prerequisite the settings split needed — a tab component now costs no form CSS.
  One deliberate change: the dialog's search button follows the scale pass
  (2.2 → 2.5 rem) instead of being a second, smaller icon size.
- `chat`: **the tools chooser is its own component.** `ToolsDialog.svelte` now
  owns the checklist's markup, styles, search field, folds and the unsaved draft,
  so `App.svelte` keeps only the open flag and the two persisted sets it reports
  back (`tools`, `tools_off`). Closing discards the draft, opening reseeds it —
  verified live: tick → Close → reopen keeps the previous tick; tick → Save writes
  `webrain-chat-tools`; search narrows 32 boxes to 1; folding `builtin` leaves 25.
  Costs ~2.8 KB gzipped (chat.js 78.0 vs 75.2 KB, css 13.9 vs 13.1) for the
  boundary — the child has to redeclare the dialog shell (`#tools-modal`, `.card`,
  the footer buttons) because scoped CSS cannot cross a component — still inside
  the 80 KB budget, but this is the slice that shows the ceiling approaching.
- `chat`: **the composer's palette is its own component.** `Palette.svelte` now
  owns the menu's markup, its styles and the scroll-into-view for the selected
  row, so the field no longer holds a DOM handle into a child (the `tick()`
  scroll dance in the keydown handler is gone). It is the first slice of the
  7.9k-line `App.svelte`: the piece the page redraws on every keystroke gets its
  own reactive scope and its CSS leaves the shared bucket. Costs ~0.8 KB gzipped
  (75.0 vs 74.2 KB) for the component boundary — inside the 80 KB budget.
- `chat`: **the transcript skips what is off screen.** Tool cards, runtime rows,
  notes and step strips now carry `content-visibility: auto` with
  `contain-intrinsic-size: auto 3rem`, so a 120-row thread lays out only the rows
  in view. Messages are excluded on purpose — their height is what a reader
  scrolls by. Verified in a 40-message thread (88 such rows): `cv: auto`,
  pinned-to-bottom still reports 0 and the jump button still appears away from it.
- `chat`: **a bundle size budget.** `bun run check` now ends with
  `check-budget.mjs`, which fails the chain when a gzipped asset crosses its
  ceiling (chat.js 80 KB, chat.css 15 KB, markdown chunk 29 KB; measured 74.2 /
  13.0 / 27.3 KB, 114.5 KB total). The page is one 7.9k-line component and
  nothing else noticed when it grew.

- `chat`: migrated to **`copilot-sdk` 2.0.1** (the successor to the now-deprecated
  `github-copilot-sdk`). `connect()` builds the grouped `CreateSessionOptions`
  instead of the flat 99-field `SessionConfig`, and `ClientOptions` is constructed
  around an `OwnedRuntimeOptions` + an explicit `SpawnedStdio` transport. Behaviour
  preserved: the permission predicate, the path fence, the provider token caps,
  skills, MCP timeout and the memory/session-store defaults all survive the move.
- `install`: Copilot runtime pin **1.0.105 → 1.0.114** (what 2.0.1 speaks —
  protocol 4), and the engine-cache lookup now prefers the newest version
  directory instead of the first one the filesystem lists.

- **chat (html replies)**: the vocabulary a reply may build with grew the shapes a
  dashboard actually needs, and the standing instruction now hands the model a
  copyable skeleton instead of a list of adjectives. `span.pill` gained `.ok` /
  `.warn` / `.bad` tones (`--primary` / `--tertiary` / `--error` — no new palette),
  `div.grid.wide` splits a main column from a rail, `th.num` / `td.num` right-align
  monospaced figures, and a proportion inside a table row is a native `<progress>`
  (nothing needs an inline width, which the sanitiser strips). `check-html-vocab.mjs`
  asserts prompt and stylesheet name the same classes in **both** directions — a
  class the CSS lost renders as bare text, so that drift is silent without it.
- **chat (routes)**: `GET /pending` also reports what the *runtime* is holding —
  `runtime.external` (external tool calls awaiting a result) and
  `runtime.permissions` (prompts reconstructed from event history) — beside our
  own `asks`, in a separate key so an unaware renderer cannot break on them, and
  `POST /pending {request_id, result|error}` answers one. `GET /completions`
  answers the host-driven completion probe (`get_trigger_characters`). Both lists
  and the trigger list come back empty on a local session, so these three routes
  are instrumentation rather than new surface: they turn "does this capability
  exist here" from a reading of the SDK into one call. Verified live:
  `{"asks":[],"runtime":{"external":[],"permissions":[]}}`,
  `{"trigger_characters":[],"supported":false}`, `400 {"error":"request_id"}`,
  `{"handled":false}` for an unknown id.
- **chat (session identity)**: `--serve` names its session at creation
  (`SessionConfig.name = webrain-<convo>`), which is what makes the runtime persist
  it from the start instead of only after the first turn. `GET /name` and
  `POST /name` expose the runtime's own name (`session.name.get` / `.set`), and
  `GET /runtime/sessions` returns `ClientRpc.sessions.list` — the runtime's view,
  including threads this machine's store never wrote. Together they are the two
  halves a resume needs that are not the callback set. Verified live:
  `{"name":"webrain-c1795274324668"}`, a rename round-trip, and the runtime's list
  reporting the same name with `clientName sdk` and the cwd.
- **chat (long-running jobs)**: a process the agent starts with its own `terminal`
  tool outlived the turn but nothing could see it, and `read` *drained* the buffer,
  so only one of the two interested readers could ever have the output. The log is
  now a buffer plus a cursor: `terminal read` still returns only what is new, and
  the page reads the same bytes from the other end. `GET /jobs` lists id, command,
  pid, `running`, `exit`, byte count and a 1.5 KB tail; `POST /jobs {id}` kills
  one without eating the model's unread output. Finished jobs stay readable (the
  newest 20) and `terminal read` on one now ends with `exited with code N` instead
  of leaving the model polling a process that will never print. A new
  `terminal op=list` names every job the session still knows, which is what keeps
  one started many turns ago usable once the context that named it is gone, and
  `/jobs` in the composer shows those rows to the user. A job also *announces*
  its end: one thread per job watches it and publishes
  `{"type":"webrain.job","data":{"id","command","exit","running":false}}` on
  `/events`, because nothing polls the registry on its own and "did my build
  finish" is the question a background job exists to answer. Verified live: a
  `cmd.exe` job at `running:true, bytes:151`
  stayed readable after the model's `read` answered `(no new output)`, `where.exe`
  reported `running:false, exit:2`, and `POST /jobs` answered
  `{"stopped":true,"id":1,…}`.

### Fixed
- `chat`: **renaming a conversation moved only one of its two names.** The rail
  saves a title in the store (`PATCH /sessions/:id`) while the runtime keeps its
  own session name, so after a rename `session.list()` and any resume-by-name
  still carried `webrain-<id>` — two views of one fact, disagreeing. The store
  route now also calls `session.name().set`, but **only for the live
  conversation**: an older row is stored text with no session to rename, and
  renaming it must not rename the session that is running.
  Found by diffing the server's route literals against the page's `fetch`
  literals: `/name` was the one route the page never called, which is what made
  the drift visible. Verified both branches: `PATCH` of the live id answered
  `{"renamed":true,"runtime":{"saved":true,"name":"budget review"}}` and the
  runtime's own list then read `"name": "budget review"`; `PATCH` of a stored
  row answered `{"renamed":true,"runtime":null}`.
- `chat`: **`/agents/select` reported `selected: true` for a deselect.** The reply
  echoed the request's name, so `{"name":"default"}` — which *clears* the
  selection — answered the opposite of what had happened. It reads `current` back
  from the session now; found by running the route, not by the type check.
- `mcp`: **table headers no longer carry `&nbsp;` into the JSON keys.**
  `webrain_extract mode=table` used `th.textContent.trim()`, and `trim()` only
  strips the *ends*, so a header padded with `&nbsp;` for layout became the key
  `"First\u00a0appeared"` — a key that looks right and is not (`row["First
  appeared"]` is `undefined`). Header cells are keys, so their whitespace is now
  collapsed to single spaces; cell values stay verbatim, because a `<br>` inside a
  cell is real structure. Verified on a Wikipedia infobox: the key measures
  `U+0020`. (The `┬á` I reported earlier as mojibake was my terminal rendering
  `C2 A0` in CP437 — the bytes were correct all along; the real defect was the
  interior NBSP, not the encoding.)
- `chat`: **the settings checkboxes have their box back.** Moving the tools
  chooser out of `App.svelte` took the `.tcheck`/`.box` rules with it, and the
  five settings checkboxes (Runtime tab) kept rendering as bare native inputs —
  nothing warned, because Svelte only reports *unused* selectors, never a
  selector that another part of the same file still needed. Verified live:
  `.box` is 16.8 px with a 6 px radius, the input is hidden but still in the tab
  order, and the tick paints `--primary`.
- `chat`: **a bad port in a URL no longer kills the server.** `ureq::get()` panics
  inside its URL parser on `https://host:abc/`, so one link preview — or a provider
  `base_url` with a typo — took the whole `chat --serve` process down with
  `parsed url: InvalidPort`. Both call sites (`/preview`, the model-list probe) now
  pass through a scheme + host + port guard first and answer with an error instead.
  Verified live: three malformed ports answer `{"error":"not an http(s) url"}` and
  the process stays up.


- **mcp**: `webrain_session(op=open|close|list)` over **stdio** answered
  `Unknown tool: webrain_open_session`, so a stdio client could not point its
  backend at another endpoint. The fold from the intent surface to the executor
  name happens in `handle_rpc`, which both transports share, but only
  `handle_http_conn` answered the three session names — stdio passed the folded
  name to `tools::call_tool`, which has no arm for it. stdio now treats `open` as
  "point this connection's backend at `cdp_url`" (all one connection can offer),
  `close` drops it and `list` names it. Also: a payload shaped
  `{"error": "…"}` was reported `isError: false`, because only
  `{"status":"error"}` was inspected.
- **cli**: `webrain help env` and `docs/reference/environment.mdx` had drifted
  apart by seven names, and the table's own comment says they are one list.
  Advertised now (were documented but undiscoverable from a terminal):
  `CAPSOLVER_API_KEY` and `WEBRAIN_2CAPTCHA_KEY` / `TWOCAPTCHA_API_KEY` in a new
  **Captcha** group, `WEBRAIN_CHAT_UI`, `WEBRAIN_RESPONSE_BUDGET`. Documented now
  (were advertised but on no page): `WEBRAIN_ASR_BIN` / `WEBRAIN_ASR_MODEL`, the
  chat-dictation pair. `every_env_var_the_terminal_advertises_is_documented`
  reads the page with `include_str!` and fails on the next gap — a name may still
  appear in two groups on purpose (`OPENAI_API_KEY` is a vision hop *and* a chat
  row, with a different hint in each), so that test enforces coverage, not
  uniqueness.
- **docs**: the tool count said 17 or 18 in five live places while
  `list_tools()` serves 19 — both landing hero SVGs (`18 tools loaded`),
  `VEOPROMPT.md` (`17`), `docs/ARCHITECTURE.md` (`tools.rs # 18 tools`), and
  `is_guide_header`'s doc comment quoting `"17 TOOLS — …"`. The ADR-0003 sentence
  no longer carries a number at all ("fewer tools than the surface advertises"),
  since a count in a decision record only drifts again. Two mentions are left on
  purpose: the 0.19.0 changelog entry states what was true at that release, and
  `ISSUES_OCR.md` quotes a bug report from before `webrain_eval_in_frame` was
  wired into `list_tools()`.
- **docs**: `CHANGELOG.md` had duplicate `###` headings in four releases —
  `[Unreleased]` with three `### Added`, two `### Changed` and two `### Fixed`,
  plus one repeat each in 0.13.0, 0.9.0 and 0.6.0. Each release now has one
  heading per type in Keep a Changelog order, with the entries regrouped under it.
  The rewrite was machine-checked: 780 bullets before and after, 772 em dashes
  before and after, zero duplicate headings, no BOM added.

## [0.19.0] - 2026-11-21

> A chat page you can read tables in, browser-engine fixes, and a recorded README demo.

### Added

- **chat (rendering)**: Settings → Chat has a **reply rendering** switch, `markdown`
  (default) or `html`. Most models write markdown; some — Gemini, several OpenRouter
  endpoints — write HTML, and a parser mangles that (`<div>` on one line becomes
  paragraph text around a block). The HTML path is the same module with the parser
  removed: same DOMPurify list, same table scroller, same forced
  `target=_blank rel=noopener` on links. Verified by calling it on a hostile string —
  `<script>`, `onclick=`, `style=` and a `javascript:` href all come back dropped —
  and by flipping the switch on a real transcript: 13 rendered blocks in markdown
  mode, 0 in html mode (the source is text), 13 again on the way back.
- **chat (generative layout)**: in `html` mode the turn carries a short paragraph of
  instructions naming the class vocabulary the stylesheet already owns —
  `section.card`, `div.grid`, `div.stat` with `<b>`/`<small>`, `span.pill`,
  `progress`, `table`, `details`/`summary`, `figure`/`figcaption`, `kbd`, `mark`,
  `hr` — **and which shape to reach for unasked**: a short answer is `<p>` (plus
  `<h3>` once there is more than one block), comparable items are
  `div.grid > section.card`, a number is `div.stat`, sequential work is an `<ol>` in
  a card, a comparison is a `<table>`, an aside is `details`. Design is no longer
  something the prompt has to ask for: *"what does CDP stand for?"* answers as a
  paragraph with inline `<code>`. Cost is fixed at 877 characters (~220 tokens) per
  turn. The vocabulary is scoped to `.md` rather than to the switch, so an HTML
  answer still looks designed with the switch off: verified live, `html` mode
  asked for three stats and answered `section.card` > `div.grid` > 3×`div.stat` +
  3×`span.pill` + a `progress` bar, and after turning the switch back to `markdown`
  that same stored reply still measured a 20,28,24 card at 12 px radius on a
  3-column grid with 21 px stat numerals. Nothing new is allowed by it: `<script>`,
  `<style>` and every `style` attribute are still dropped by name.
- **chat (next steps)**: the follow-up chips under a turn now work for any kind of
  chat, not only a scrape. Evidence first — the tool that failed, two sources to
  compare, a host to pull tables from, a capture, files that were written, an answer
  with code or length — then a floor that is true of any finished answer
  (`give me a concrete example`, `what did you leave out?`, `go deeper on the first
  point`), so a plain question still ends with three things to press instead of none.
  A chip that would repeat your own prompt is dropped, and none is offered while the
  turn is still running. Fourteen assertions in `check-next-steps.mjs`, which lifts
  the pure `suggestNext()` out of the component and runs it with no DOM.
- **chat (fixed)**: reasoning is escaped before it is rendered. A model thinking
  *about* HTML writes `<p>` in its trace, and the reply renderer turned that into an
  empty paragraph — the word vanished from the thinking panel. Markdown still parses
  after `esc`; only the tags stop being tags.
- **chat (session summary)**: the right rail now totals the conversation above the
  per-turn ledger — turns, tokens in/out, steps, sources and cost — summed from the
  same rows the ledger lists. Money is summed from the numeric `usd` each turn
  stored rather than parsed out of a `"$0.00135"` string, and a turn whose provider
  publishes no price marks the total partial (`$0.00452+`) instead of quietly
  counting it as free. Six assertions in the numbers gate (empty ledger, sums,
  unpriced rows, string inputs).
- **docs (SDK gaps)**: third pass on `docs/CHAT_SDK_GAPS.md` — the counts in "The
  totals" hid a namespace whenever a call chain was line-broken (`.rpc()` then
  `.tools()`, which is why `tools` read as unmeasured). Re-counted: **28 of 47**
  session namespaces have no call site, and **all 34 `ClientRpc` namespaces** are
  uncalled. The one new capability found is `session.completions`
  (`get_trigger_characters`, `request`) — inline completion inside a session, which
  nothing in the page does.
- **chat (render mode)**: the HTML vocabulary and the `<suggest>` contract moved
  from per-turn `instructions` to the session's `organization_custom_instructions`.
  Per-turn instructions are folded into the *user
  message* by the server, so the two hints were ~1.2 kB of prompt text on every
  answer; the runtime applies standing instructions to every turn without re-sending
  them, so they now cost nothing. Flipping the render switch is one `POST /settings`
  — verified live: `instructions` 1174 chars in `html`, 295 in `markdown`, answered
  with no restart, and a turn sent with an empty per-turn `instructions` still came
  back as `<p>` with the model's own three chips. The page appends the hints on the
  way out and strips them on the way back, so the Runtime tab's field keeps showing
  only what the operator typed, and saving that tab re-appends them rather than
  wiping them. 9 assertions on the round trip (`withHints`/`stripHints`, both modes,
  idempotent).
- **chat (next steps, model-written)**: the three follow-up chips are now written by
  the model that just answered, not derived from rules. The turn carries one short
  contract — end the reply with `<suggest>a | b | c</suggest>` — and the page lifts
  that line out of the answer and renders it as buttons: the text stored on disk
  stays the answer a reader would copy, and the chips survive a reload because they
  are a field on the row. Verified live on a one-word question: the chips came back
  as *"Did CDP ship with Chrome 1.0 in 2008?"*, *"When was the CDP
  JSON-over-WebSocket protocol formalised?"* and *"Explain how CDP is used to drive
  non-Chrome engines like lightpanda and obscura"* — impossible to derive, exactly
  the point. The rule list is kept as the fallback for a model that ignores the tail
  or a transcript saved before it existed. 19 assertions in `check-next-steps.mjs`
  (`suggestNext` + `parseSuggest` lifted out and run with no DOM).
- **chat (turn footer)**: the usage line under an answer now ends with the turn's
  **step count** and **duration** — `… · $0.00036 · 0 steps · 7.1s` — and the
  duration scales: `240ms`, `7.1s`, `3m 00s`, `1h 05m`, `2d 3h`, `1mo 15d`,
  `1y 1mo`. One formatter (`ms`) serves a tool row, a reasoning block, the turn and
  the ledger's `api` column, so a three-minute crawl stops reading `180.0s`.
  23 assertions in `check-duration.mjs`, including `null`/`NaN`/`"x"` inputs.
- **chat (streaming)**: a reply is now cut at its last safe block boundary — the
  part above the cut is parsed once, and only the tail is re-rendered per frame, so
  each new word is a node that was just created and fades in (140 ms) without
  flickering the paragraph above it. The cut never lands inside a code fence
  (an even number of markers must precede it, or the reply is parsed whole), and
  html mode is never split. Verified live on a two-paragraph answer: the streaming
  row held 2 children while writing, then 69 `span.w` nodes in the tail, each with
  the `fade` animation.
- **chat (scroll)**: follow eases the scroll when a whole row lands and sets a token
  or two directly, instead of jumping the viewport on every delta.
- **chat (images)**: a picture's box carries a container tone before its pixels
  arrive, so a slow thumbnail reads as "not yet" instead of a hole in the row.

- **chat (steps)**: a tool row is labelled the way a person would say it —
  `Searched the web for “tickets to Mytilini”`, `Ran curl -s -m 5 …`,
  `Read el.aegeanair.com`, `Edited src/App.svelte`, `Loaded the webrain skill` —
  built on the page from the tool's name and arguments, which is the trade VS
  Code's transcript already makes (the runtime sends `webrain_serp` + `{q:…}`,
  never a title). The wire name stays beside it in small print because that is
  what **edit & re-run** sends back, the live line uses the same sentence so a
  step is never named two ways, and a turn that failed says so once at the end
  (`1 tool call failed, 3 other steps`) instead of leaving the reader to count
  red ticks. Covered by `bun run check` in `webrain-cli/ui`: 20 assertions over a
  function it extracts from `App.svelte`, which caught two real defects while
  being written (a multi-line command collapsed to one line before it was split).

- **batch (memory contract)**: a batch now sizes itself from the machine and says so
  in `stats`. `tabs_allowed` is the real budget (free RAM ÷ ~56 MB per tab, capped by
  cores ×2), `cost_multiplier` is `3` for `screenshot`/`pixel`/`pdf` so a bitmap tab
  buys a third of the tabs, `mem_total_mb` sits beside `mem_available_mb`, and
  `throttled_by_memory` reports that workers were halved mid-run. Verified live:
  `concurrency: 16` with `WEBRAIN_MAX_TABS=4` → `tabs_allowed: 4`, every row done;
  `op: screenshot` → `cost_multiplier: 3`.
- **batch (pressure valve)**: free memory below 12% of total retires the workers past
  the halfway mark — checked before they claim a URL, so no row is lost — and they stay
  retired for the batch. Below one tab's cost at admission the batch refuses with a
  named error per URL instead of starting and dying halfway; `WEBRAIN_MAX_TABS` skips
  the refusal. The threshold is a pure `under_pressure()` and is unit tested.
- **mcp (retry)**: a read-only call that finds a latched dead socket now reconnects and
  runs once, so a browser restart no longer costs the caller the whole turn. Mutating
  tools (click, type, interact, upload, download, setcookies, eval) are deliberately NOT
  retried — a click that landed with its reply lost must not run twice. Counter:
  `mcp.retries` in `webrain_stats`. Verified live: killed Chrome, restarted it, called
  `webrain_page_info` → reply succeeded with `retries: 1, errors: 0`.
- **traces**: `handle_rpc` and `tools::call_tool` are instrumented (`RUST_LOG=debug`),
  the second with the FOLDED tool name, so `webrain_observe{what:screenshot}` shows up
  as `webrain_screenshot` in the trace.
- **screenshot (`b64`)**: `b64: false` returns the file path only. The base64 stays the
  default because it is what the MCP `image` block is built from.
- **extraction (autoschema)**: an empty candidate list now says why. The HTTP path
  returns `diagnosis: {reason, min_occurrences, best_repeat, containers}`, where the
  reason is `no_candidate_containers`, `too_few_repeats` or `no_fields`, so `[]` is
  distinguishable from a selector miss. Tested: a one-card page reports
  `too_few_repeats` with `best_repeat: 1`.
- **stats (latency)**: `webrain_stats` reports `cdp_latency` per command
  (`n`, `avg_ms`, `max_ms`) for navigate, evaluate, screenshot, printToPDF, quads,
  createTarget, the a11y tree and cookies, with an `other` bucket for the rest. That
  is the metric any future CDP-path change has to justify itself against. Verified
  live: `Page.navigate 723ms/1`, `Runtime.evaluate 6ms/10`.
- **capabilities**: every `navigate` reply and the batch `stats` block now carry a
  `capabilities` object (`transport`, `parallel_tabs`, `single_target`, `stealth`)
  filled from the probe the batch path already runs. `null` means "not probed yet",
  which is not the same as `false`, so an agent can route on evidence instead of
  assuming every CDP peer behaves like Chrome. Verified live: `null` before the first
  batch, `parallel_tabs: 2, single_target: false` after it.
- **stats**: `webrain_stats` reports `mcp.calls` and `mcp.errors` for the process, so
  an operator can tell a healthy instance from one failing every call without reading
  stderr. Verified live: 4 calls / 1 error after a refused URL.
- **chat (rewind)**: `/rewind` walks the conversation back to an earlier turn —
  and, when the runtime captured them, the files those turns changed. `undo` only
  puts back the last file and `fork` only copies the transcript; `session.history.
  listRewindPoints` / `previewRewind` / `rewind` is the real one. `GET /rewind`
  lists the points, `POST /rewind {"event":…, "preview":true}` returns the files a
  rewind would restore, and nothing is written until that list has been shown.
  `enable_file_change_tracking` is now set for `--serve`, which is what makes file
  restore possible at all. Verified live: `/rewind` answers `{"files":true,
  "unavailable":"session-busy","points":[]}` while a turn runs — the SDK's
  documented transient state — where before the session had nothing to offer.
- **chat (runtime)**: the session mode is a runtime switch, not a sentence on the
  front of the prompt. `GET/POST /mode` (`interactive`/`plan`/`autopilot`) talks
  to `session.mode.get/set`, and every turn posts the composer's mode, so `plan`
  is now the mode the agent operates in. Verified live: `POST /mode {"mode":
  "plan"}` → `GET /mode` → `"plan"` → back to `"interactive"`.
- **chat (commands)**: `/instructions` lists the instruction files the model was
  given, in merge order (`session.instructions.getSources`), and `/quota` reports
  account credits (`session.quota.get` + `session.limitPrediction.predict`), which
  answers null on a key of your own rather than showing an empty meter. A tool row
  with a result also grows **summarise**, which asks a question about it through
  `session.ui.ephemeralQuery`: no tools, no history, and the exchange never joins
  the transcript.
- **chat (queue)**: a queued prompt can now be corrected or dropped, not just
  promoted — `session.queue.updateText` / `removeAt`. A prompt you can send but
  not edit is one you retype in the composer, which starts a second turn.
- **chat (turn)**: three events the page was throwing away. `user.message` draws a
  bubble for a message that did not come from this composer (an autopilot
  continuation, a steering note from another client) — it used to vanish, leaving
  an answer to a question nobody could see. The page's own sends are recognised by
  the first 80 characters it drew, compared as a substring because the prompt
  reaches the runtime with a mode sentence in front of it and controls behind it;
  verified on a live turn, which produced one bubble rather than two.
  `pending_messages.modified` refreshes the queue rail. `session.shutdown` now
  prints the session's bill — tokens, cost per model, files changed — instead of
  one "the runtime shut down" line.
- **chat (truth)**: the busy badge reads `session.metadata.isProcessing` rather
  than our own flag, which a page reload could leave stuck on and a background
  continuation never set.

- **chat (mcp)**: a tool server that is not connected now says so. The runtime's
  `session.mcp_server_status_changed` / `_tools_loaded` / `_needs_reconnect` /
  `_removed` events used to collapse into the one collapsed `runtime` row, so a
  server that had died looked like a model that had forgotten how to scrape. They
  now feed a per-server map, and any status that is not `connected`/`pending`
  raises a banner naming the server, its error and its tool count, with a
  **reconnect** button that posts `/mcp` and waits for the status event to clear
  it. Verified live: `POST /mcp {"enabled":false}` produced "tool server webrain
  · disabled", and clicking reconnect cleared it.
- **chat (memory)**: a fact the agent wants to keep across sessions is now its own
  approval card — the fact quoted, its subject and citations underneath, with
  Deny / Remember / Always remember. It used to arrive through the generic tool
  branch as a tool called `tool` with no arguments: memory writes are permission
  requests of `kind: "memory"`, and they were the one card a reader could not
  judge. `permission_card` is unit-tested for both shapes.
- **chat (composer)**: an attachment is a chip, not a line in the field. A long
  paste used to drop `[pasted text #7 · 79 lines · 7 KB → C:\\…\\pasted-7.md]`
  into the prompt, so the first thing you read after pasting was your own temp
  path. The receipt is now composed at send time from the chip list — the agent
  is still told the name, size and path, `filesOf`/`withoutLines` still rebuild
  the chips from a stored message — and the field holds only what you typed.
  Chips are also remembered across a reload, which the field text used to do by
  accident.
- **chat (rail)**: the settings and about rows use a filled Material cog and a
  filled info circle, one line each; the hint moved into the tooltip, because a
  second line in a 200 px rail truncates to a letter.
- **chat (tabs)**: a turn can no longer leak between conversations. There is one
  live session and every open tab is a viewer of it, so a turn still running in
  the previous conversation used to paint its rows into a tab that had just
  started a new chat. Every frame now carries the conversation it belongs to and
  a tab drops the ones that are not its own — except the end of a turn, because
  `busy` is one flag and a tab that ignored the idle would sit disabled forever.
  The rail marks the conversation the turn is actually running in (a pulsing dot,
  even when it is not the row this tab shows), and the composer says which
  conversation it is waiting for. A fresh tab also opens on what the live
  conversation already said instead of an empty pane: it is the same conversation,
  so it shows the same transcript.
- **chat (history)**: the whole transcript is saved, not just the words. A new
  `transcript` table holds the rows the page drew — every tool call with its
  arguments and result, the steps strip, the notes — so reopening a scrape shows
  the evidence, not prose that mentions it. `messages` still holds the text and
  remains the fallback for conversations saved before this. The rows are posted
  whole on a debounce (the page owns the row shape; a second copy of it on the
  server would drift) and capped at the last 400.
- **chat (links)**: a source chip now shows the page's own preview — `og:title`,
  `og:image` and the description as its tooltip. `POST /preview` fetches and parses
  the `<head>` server-side because a page cannot read another origin's HTML; only
  `http`/`https` is followed, and a link that fails keeps its url and nothing else.
- **chat (composer)**: `#tool` and `@skill` are tinted where they are typed. A
  layer behind the field repeats the draft in transparent ink and paints only the
  token's background, so a one-pixel disagreement costs a shifted tint rather than
  doubled letters.
- **chat (tools)**: the tools dialog has an approval policy per tool — `ask` or
  `always` — which is the same list the "Always allow" button on a card writes
  into, now persisted instead of dying with the tab.
- **chat (rail)**: settings and about are two-line rows (`model · tools · runtime`,
  `build · routes · storage`) and the open one reads as pressed.
- **chat (steps)**: the turn's route strip sits **above** the answer it explains
  instead of under the sources, where it read as a footnote to a claim already
  made. It is attached to the answer row rather than pushed as its own, so it
  cannot drift away from the reply it describes.
- **chat (sdk surface)**: five more of the runtime's own controls, so the page can
  change a live session instead of rebuilding it. `POST /tool` runs one tool with
  arguments the page can edit — no model turn, no tokens — and a tool row grew
  **edit & re-run**, which turns its arguments into a textarea and lands the reply
  as a *new* row so the model's original call stays visible. (The wire name is
  `webrain-webrain_navigate`, so a re-run sends that back unmodified; the row keeps
  both names.) `GET/POST /permission-mode` exposes the policy the *runtime*
  enforces — `manual` asks the page, `assisted` attaches a recommendation,
  `allow-all` approves tools, paths and URLs before anyone is asked — as a
  segmented control in the Runtime tab; verified live, the runtime echoed
  `permissions_changed manual → assisted → manual`. `POST /skills` and `POST /mcp`
  turn the `/skills` and `/mcp` notes into **togglable cards**, so a stopped MCP
  server (which is why a turn suddenly has no tools) can be restarted without
  losing the session. `GET/POST /queue` reads the runtime's queue and promotes one
  prompt, with a rail above the composer so a queued message cannot be mistaken for
  a lost one.
- **chat (approvals)**: a page refresh no longer strands an open approval. The
  server keeps the request's card beside its `oneshot` sender, and the page asks
  `GET /pending` on boot and redraws it — before this, the runtime waited for an
  answer the reloaded page had no way to give, until the five-minute timeout
  rejected it.
- **chat (settings)**: saving Runtime settings **no longer restarts the session**
  unless it has to. `session.options.update` is now used for the three fields a
  live session can absorb (`session_store`, `effort`, standing instructions), and
  only `memory`, `allow_agents`, `max_output_tokens` and `compact_at` still trigger
  a reseed — a reseed throws away the prompt cache, which was a heavy price for
  rewording an instruction. Verified live: instructions answer
  `{"restart":false,"patched":{"ok":true}}`, `max_output_tokens` still answers
  `{"restart":true}`.
- **chat (ui)**: a conversation is now **addressable and disposable**. A `new
  chat` button above the thread list mints an id on the server (`POST /sessions`)
  and puts it in the address bar, so `/<id>` is the conversation: a reload opens
  that thread instead of a 404, and the id survives a reload, a bookmark or a
  pasted link. Only a real id serves the shell — `/catalog`, `/chat.js` and
  `/context` all start with `c`, so the tail must be digits (test:
  `only_a_conversation_id_is_a_page`). Opening a conversation id that is *not*
  the live one reads it as history; the live one stays live, because the boot
  path waits for `/sessions` before deciding.
- **chat (ui)**: a **reloaded page now knows a turn is still running**. `GET
  /sessions` carries `busy`, and the page only ever raises it from there —
  `assistant.idle` still lowers it — so a refresh re-attaches to work in progress
  instead of showing an idle composer over a turn that never stopped.
- **chat (ui)**: the transcript renders a **window of 120 rows** with a "show
  earlier" button that grows it back 200 at a time. Every tool row keeps its
  result, so an unbounded transcript is what makes a long turn heavy in the tab;
  the items are all still in memory, they are just not painted. Tool results stay
  capped at 20 000 characters per row, as before.
- **chat (markdown)**: a fenced block's language is **normalised** — `rs`/`rust`,
  `py`/`python`, `sh`/`bash`/`ps1`, `json`/`jsonc`, `xml`/`html`, `ts`, `go`,
  `sql`, and the rest — so a code card says the same thing whoever wrote the
  fence, and no longer says `code` for a language it did not recognise. Code
  blocks also gained leading (1.55) and `tab-size: 2`, which is what makes
  indentation line up across languages without shipping a highlighter.
- **chat (ui)**: source chips de-duplicate `https://x/a`, `https://x/a/` and a
  `#fragment` of the same page — the key is normalised, the link keeps the url
  the tool actually returned.
- **chat (sdk surface)**: four things the runtime already offered and we did not
  take. A tool result over 50 KB is now spilled to `<cwd>/.webrain/tool-output`
  instead of the OS temp dir — the default spill lived somewhere our own path
  fence refuses, so the model was handed a preview plus a path it could not open
  and re-scraped instead. The self-attached MCP server gets an explicit
  `timeout` of 600 s, because a real `webrain_crawl` outlives the runtime's
  default and was being reported as a failed tool. `organization_custom_instructions`
  is wired to a new **standing instructions** box in the Runtime tab, so an
  operator preference is applied by the runtime rather than pasted onto every
  prompt. And six events that were reaching the page and being dropped are now
  handled: `assistant.intent` (the agent's own one-line plan replaces "working"
  in the live step), `assistant.tool_call_delta` ("asking for <tool>" while the
  arguments stream), `assistant.turn_retry`, `agent.interrupted` (what was
  running, and for how long), `session.title_changed` (the rail stops keeping a
  stale title) and `session.context_cleared` / `session.context_changed` (a reset
  context meter, and the directory the agent believes it is in). The dead
  `tool.execution_end` arm is deleted — it is not a runtime event.
- **chat (ui)**: an approval is a **row in the transcript**, not a modal over it.
  The card sits under the call that asked for it and shows the tool, its server,
  whether it only reads, and the exact arguments — the same rows the dialog had,
  in the place you were already looking. It says which tool *Always allow*
  covers (`Always allow scrape`), and that button now auto-answers **that tool
  from that server only**: it was keyed on the runtime's `kind` (`tool`), so one
  click silently granted every tool there was. Verified live: after one *Always
  allow*, the next `webrain_scrape` ran with no card at all. The row keeps its
  verdict (`approved once` / `denied`), and Escape no longer denies anything —
  a keystroke that refuses a tool is not a shortcut.
- **chat (ui)**: the **thinking panel opens itself** the moment reasoning
  arrives and stays open for the whole turn, across every tool call and the next
  step, instead of coming back collapsed after each one — a closed panel during
  the model's reasoning is the one moment you cannot see what the agent is doing.
  Reasoning is now kept for the whole turn and split into steps with a rule, so a
  three-call turn reads as three thoughts rather than three restarts of the same
  text. Your own collapse wins: once you close it, no chunk re-opens it until the
  next turn.
- **chat (effort + sub-agent stream)**: the session itself now carries a
  reasoning effort, so a **delegated worker** reasons at the level the page chose
  instead of the runtime's default — the composer's effort chip only binds a
  turn, and a spawned sub-agent has no turn of its own to inherit from. Stored as
  `effort` in `settings.json` and exposed as a segmented control in the Runtime
  tab (unset = the runtime's own default, which is what every turn used before).
  Verified: a session created with `effort: "high"` answers `/context` with no
  error, and saving it reports `{"restart":true}` because effort is read at
  session create. `include_sub_agent_streaming_events` is on as well, so a
  worker's intermediate steps reach the page instead of the row staying silent
  until the worker finishes.
- **chat (inspect)**: three read-only routes that answer "what does this session
  actually have", each with a `/` command that prints it. `GET /context` asks the
  runtime for its own accounting — `10875/1000000 tokens · system 479 ·
  conversation 0`, plus the per-category attribution (`mcpTools 8389`,
  `systemTools 2007`, `buffer 50000`, `freeSpace 939125`) and the compaction
  threshold, which is the only honest answer to "why did cost change?". `GET /mcp`
  proves the server the session attached to itself is *answering*, not merely
  listed — name, `status: connected`, and the tool schemas it really serves.
  `GET /skills` lists installed skills beside `get_invoked`, because an unused
  skill is a prompt problem rather than a missing file. `/context` also carries the
  five **heaviest messages** (`label · role · tokens`): the attribution says which
  category is expensive, this says which message. A failed call is named in
  `heaviestError` rather than collapsing into an empty list.
- **chat (events)**: eleven runtime signals the page was dropping now reach it.
  `session.warning` / `session.info` / `system.notification` say when the runtime
  is unhappy — some failures only ever appeared there, inside a collapsed row
  nobody opens. `tool.execution_progress` puts what a running tool is doing on its
  own row, so a two-minute scrape stops looking like a hang.
  `session.compaction_start` / `_complete` and `session.truncation` say history was
  rewritten or cut, with the counts, instead of the start of the chat vanishing
  silently. `session.plan_changed` refreshes the plan chip without waiting for a
  turn; `session.model_change` / `session.mode_changed` report a switch the runtime
  made itself; `abort` says why a turn stopped; `permission.completed` puts the
  verdict on the tool row; `tool_search.activated` shows the deferred tool surface
  loading a schema on demand. Sub-agent rows now carry `durationMs`,
  `totalTokens` and `totalToolCalls` rather than just the agent's name.
- **chat (cache)**: the prompt cache is now visible instead of implied. The CLI's
  usage block gained a `cached` share (`tokens 3186 in / 2 out · 84% cached`), the
  page's topbar gained the same meter, and the runtime's `prompt_cache_break` event
  prints how many prefix tokens were lost and what fraction survived — that event
  is the only thing that says *why* a turn suddenly costs full price, and a
  conversation switch or a saved Runtime setting both land in it. Measured on
  deepseek with the 3 186-token prefix: **84% cached**, stable across separate
  processes, which is why the per-turn cost was already the cached price.
- **chat (perf)**: a turn now carries **3 186** input tokens instead of **19 753**
  (−84%), measured on the same one-word prompt against deepseek. Two causes, each
  measured separately: the runtime's built-ins were allowlisted with `builtin:*`,
  which sends a schema for every one of them (6 972 tokens) where `chat_tools`
  already provides the file and shell ones behind the path fence — the filter now
  names only the four built-ins we use; and the 18 `webrain_*` MCP schemas
  (9 820 tokens) are now deferred behind the SDK's `tool_search`
  (`ToolSearchConfig`, threshold 1 — the runtime default is 30, which our 18 tools
  sit below, so enabling it alone changed nothing). Verified live: with deferral
  on, a tool turn calls `tool_search_tool`, then loads and calls `webrain_scrape`,
  and still returns the page title.
- **chat (settings)**: the runtime switches a page cannot express as prompt text
  are now settings, and they survive a restart. `GET/POST /settings` reads and
  writes `settings.json` beside the chat database (so `WEBRAIN_CHAT_DB` moves
  both), and a new **Runtime** tab in the dialog drives them: remember across
  conversations, keep a session store, allow sub-agents, completion budget, turn
  timeout. Defaults are exactly the constants `connect` used before, so a chat
  that never opens the dialog behaves identically; the server reports
  `{"restart":true}` when a save needs a rebuilt session instead of pretending a
  checkbox reached a live one. Test: `only_a_session_setting_asks_for_a_restart`.
- **chat (todos)**: `GET /todos` returns the agent's todo rows and dependency
  edges out of the session SQL database (`session.plan.readSqlTodosWithDependencies`),
  and the composer's `/` menu gains a `todos` command that prints them as
  `status · title`. The plan file says what the work is; these say how far it
  got. Empty is a normal answer — the runtime treats the table as best-effort.
- **chat (fleet)**: `POST /fleet {"prompt":"…"}` hands the runtime an objective
  and lets it dispatch sub-agents (`session.fleet.start`), refusing with 409 when
  the Runtime tab has delegating switched off — the same switch that hides the
  `task`/`read_agent`/`write_agent`/`list_agents` built-ins from the session.
- **chat (settings)**: `compact_at` sets where history starts being rewritten
  (30-80% of the context window; the blocking threshold follows 15 points later,
  so the default 80 reproduces the runtime's own 0.80/0.95 pair exactly). Also
  fixes two clamps that accepted values which cannot work: a 1-token completion
  budget and a 1-second turn timeout now floor at 64 and 30. Test:
  `only_a_session_setting_asks_for_a_restart`.
- **chat (sub-agents)**: the workspace's `AGENTS.md` now reaches a delegated
  sub-agent. `on_session_start` fires for the parent only, so a child started with
  an empty prompt and knew less than the turn that spawned it; `on_subagent_start`
  prepends the same notes. The tool fence already held — `preToolUse` fires for
  sub-agent calls too.
- **chat (todos)**: `session.todos_changed` now prints the list as it changes. The
  runtime signals that its todo table was written and leaves the rows to a separate
  read; the page refetches on that signal and announces only a *changed* list, so a
  chatty agent cannot turn one step into three identical notes.
- **chat (agents)**: `GET /tasks` lists the agents a session is running and
  `POST /agents {"id","text"}` sends one of them a message mid-flight
  (`session.tasks.list` / `session.tasks.sendMessage`) — the parent-to-child half
  of delegation that `POST /fleet` only started. The task list is experimental and
  untyped on the wire, so it is passed through as the runtime sent it rather than
  reshaped into a schema this build would have to invent. Both share the
  `allow_agents` gate.
- **chat (fleet)**: `POST /fleet` with no prompt now runs the last thing you asked,
  so the composer's `fleet` command works from an empty draft instead of demanding
  the objective twice. `agents` and `fleet` join `todos` in the `/` menu.
- **chat (agents)**: a chip in the topbar shows how many sub-agents are running and
  lists each one's display name, type and execution mode on click. It is driven by
  the documented `subagent.started` / `completed` / `failed` lifecycle events, so a
  delegated worker is visible while it works — the transcript only ever showed the
  parent's tool row. The chip exists only when agents do, and sits beside the plan
  chip using the same markup. It cannot address one: the payload carries no task
  id, so `POST /agents` stays a script/API surface for now.
- **chat (tools)**: `edit_file`/`write_file` record the file's previous state, and
  `POST /undo` (the `/undo` command in the composer) puts it back — restoring the
  old bytes, or removing a file the write created. The tool row already showed
  `- old / + new`; this is the half a diff cannot do. The stack holds 20 changes
  and is process-scoped: it is an undo for what this chat just did, not a
  checkpoint system. Test: `a_change_can_be_put_back`.
- **chat (serve)**: a conversation opened from the menu is now continued, not
  just replayed. `GET /sessions/<id>` moves the live conversation to it, the next
  turn replaces the runtime session (a fresh one, seeded with the stored
  transcript as `[earlier in this conversation]`, capped at 6 KB of whole
  messages) and both the prompt and the reply are stored in the conversation the
  page is showing. Before this, a continued chat landed in a brand-new hidden
  conversation the page never displayed and the model never saw. Restarting the
  runtime failing keeps the running session and reports on the bus — a chat that
  cannot reseed still answers. Verified live: opening a fork moves `current`,
  the new turn appears in that fork and not in the boot conversation, and the
  runtime session id changes (proved by the plan file path); test:
  `a_reopened_conversation_carries_its_tail`.
- **chat (serve)**: plan mode now leaves a plan behind. The runtime's plan file
  (`session.plan.read` / `session.plan.update`, which lands under the isolated
  `WEBRAIN_CHAT_HOME/session-state/<id>/plan.md`) is written with the answer to a
  plan-mode turn and read back into every later prompt as `[the plan on file]`,
  so "do it" after a plan no longer needs the plan pasted in again. Both halves
  are exposed as `GET /plan` and `POST /plan {"content"}` for the page and for
  scripts; a turn that fails to save says so on the event bus rather than
  silently losing the plan. The page shows a plan chip beside the theme toggle
  (a glyph from the mode picker, a scrollable panel) whenever a plan exists, so
  the text `do it` will be given is visible. Verified live: `exists:false` →
  `POST` → `saved:true` → `GET` returns the text, and the chip renders and
  expands in the browser; test: `a_saved_plan_rides_along_with_the_next_turn`.
- **chat (cli)**: a `preToolUse` fence over the runtime's OWN tools. `chat_tools`
  already resolves every path against the working directory, but the built-ins
  the allowlist admits through `builtin:*` had only a permission prompt in front
  of them — an approval, not a boundary. `chat_hooks::Fence` now denies
  `bash`/`shell` outright (naming `run_shell`/`terminal`, which are fenced) and
  refuses `str_replace_editor`/`edit`/`write`/`view` on a path outside the
  directory, so clicking "allow" cannot move the boundary. Installed in
  `chat_session::connect`, so one-shot `webrain chat "<prompt>"` is fenced like
  `--serve`. Tests: `the_builtin_shell_is_refused_and_the_fenced_one_named`,
  `a_builtin_path_tool_outside_the_directory_is_refused`,
  `our_own_tools_and_the_scraping_server_pass_through`.
- **chat (cli)**: the workspace's own instructions now reach the model.
  `SessionStart` injects `AGENTS.md` (else `.github/copilot-instructions.md`)
  from the directory the chat was started in, capped at 4 KiB because every
  byte is off a per-turn prompt that already spends ~8.4k on tool schemas.
  Test: `workspace_notes_carry_the_first_file_and_stop_at_the_budget`.
- **chat (tools)**: `edit_file` returns the change it made (`- old` / `+ new`,
  twelve lines a side) alongside the line number. The model wrote both strings;
  the person reading the turn did not, and this row was the only place the edit
  was invisible.
- **core (captcha)**: CapSolver alongside 2captcha. `solve_recaptcha2_capsolver`
  posts a `ReCaptchaV2Task` (or `…ProxyLess` when no exit is given) as JSON,
  polls `getTaskResult` every 5 s for ~2.5 min, and surfaces the vendor's
  `errorCode: errorDescription` instead of a generic failure. `CAPSOLVER_API_KEY`
  selects it; `solve_recaptcha2_auto` falls back to `WEBRAIN_2CAPTCHA_KEY`, and
  with neither set it names the variable to set instead of failing silently. A
  proxy is mapped from `scheme://user:pass@host:port` to CapSolver's
  `scheme:user:pass@host:port`; SOCKS4 (unsupported there) or a missing port is
  an error, because a dropped proxy yields a token bound to the solver's IP —
  a paid solve wasted. Tests: `capsolver_task_body_and_proxy`,
  `capsolver_error_surfaces_vendor_text`.

- **captcha (tools, cli)**: the paid reCAPTCHA-v2 solver is now reachable from
  both surfaces — `webrain_session {op:"captcha", sitekey, page_url, data_s}`
  (folds to a `webrain_captcha` executor, `spawn_blocking` so the ~2.5 min poll
  cannot stall the JSON-RPC loop) and `webrain captcha --sitekey <sk> --url
  <page> [--data-s … --proxy … --json]` for scripts. Both pick the provider
  through `configured_provider()` (CapSolver first, then 2captcha) and return
  `{provider, token}`; with no key set they name **both** variables instead of
  failing generically. They buy and return a token — neither reads the sitekey
  off the page nor injects the result, so that half stays with `eval`, and
  hCaptcha / Turnstile / drag challenges remain on the vision flow
  (`skills/webrain/workflows/captcha-solve.md`). Test:
  `folds_session_captcha_op`.

- **crawl (tools)**: `dedupe_pages` on `webrain_crawl mode=spider` keeps the
  first page per visible-text hash and reports `duplicates`. A paginated or
  faceted listing renders one template forty times, and the caller paid a token
  for every copy. **Off by default** — it removes rows, so a caller that wants
  every facet row must leave it off. An error page is never dropped.

### Changed

- **chat (thinking)**: reasoning is filed with the step it produced instead of
  pooling into one panel at the end of the turn. Each time the model finishes
  thinking and either calls a tool or writes an answer, that block becomes its own
  folded row *above* the call it explains — which is also the order it happened
  in, and it survives into a saved conversation. The live panel at the bottom now
  only shows the step that is running, so a five-call turn reads as five thoughts
  rather than one block with `---` separators. Verified on a saved transcript:
  `user → thinking 1.4s → webrain_navigate → thinking 900ms → assistant`.
- **chat (fix)**: the keyed transcript could throw `each_key_duplicate` on a
  direct reload, because seeded rows keep the ids they were saved with while
  `push` counts from zero — the first new row re-used id 1. `seedLive` now lifts
  the counter past the highest seeded id.
- **chat (perf)**: opening a saved conversation now paints the same 120-row window
  the live transcript does, with "show earlier" to grow it. It used to paint the
  whole thing at once — one markdown parse, one `shape()` of its result and one
  link preview per row — so a 300-row scrape meant 300 rows, ~100 markdown parses
  and ~3900 DOM nodes before the page could be read. Measured on a 300-row thread:
  120 rows / 40 parses / 1714 nodes on open, and the full 300 on request. The row
  loop is also keyed by row id instead of list index, so growing the window moves
  the existing blocks instead of re-creating every painted row.
- **build**: `webrain-cli` now inherits the workspace `rust-version` (1.94) like
  `webrain-core`/`webrain-mcp` already did. It is the crate that carries the
  `chat` feature, so it was the one package whose declared MSRV did not say what
  the SDK forces; `cargo metadata` reported `rust_version = null` for it.
- **serp (serpapi)**: `SERPAPI_API_KEY` now covers **every engine serpapi serves**
  — google, bing, duckduckgo, yahoo, baidu and yandex — instead of google only.
  With a key, a `limit > 10` request is answered by serpapi first for whatever
  `--engine` was asked for (`--engine yahoo --limit 12` → serpapi yahoo, not
  google's rows mislabelled), a small limit keeps the free path primary with
  serpapi as its fallback, and **`auto` now fills from every serpapi engine**
  instead of google alone — google's set is only ~9 rows on a normal query, so a
  40-result request could never be satisfied from it. The fill walks
  google → bing → duckduckgo → baidu → yandex → yahoo and stops the moment the
  limit is met, so the cost is bounded by what the free path left missing
  (measured: a nonsense query at `--limit 40` walked four of them and merged 37
  unique rows). Brave is
  untouched: serpapi has no brave engine, so `BRAVE_API_KEY` stays that path.
  Parameters come from serpapi's own docs (fetched 2026-11-06) and are exercised
  per engine, because the query name and the localization knobs are not shared:
  google `q`/`hl`/`gl`/`num`/`start`, bing `q`/`cc`/`mkt`/`first`, duckduckgo
  `q`/`kl`/`m`/`start`, yahoo `p`/`vc`/`vl`/`b`, baidu `q`/`rn`/`pn`, yandex
  `text`/`lang`/`p`. Sending google's `hl`/`gl` to all six was silently ignored
  by the others, so `--region` did nothing outside google; `--safe` now maps to
  each engine's own spelling (`safe` / `safeSearch` / `safe=1` / `vm=r` /
  `family_mode=2`). yandex `p` is a 0-based page number — the earlier "no offset"
  conclusion came from probing `page=`, so paged yandex uses serpapi again.
  Test: `serpapi_serves_every_engine_with_its_own_query_parameter`.
- **captcha (core)**: the 2captcha key answers to two spellings —
  `WEBRAIN_2CAPTCHA_KEY` (what shipped in v0.7.3) and `TWOCAPTCHA_API_KEY`
  (what everyone guesses, since the vendor writes the name as "2captcha").
  `CAPSOLVER_API_KEY` still wins when both vendors are configured — it is
  cheaper and faster per solve — and the reply's `provider` names the one that
  ran. `2CAPTCHA_API_KEY` is deliberately **not** read: an env name starting
  with a digit cannot be exported in a POSIX shell, so accepting it would ship
  a variable that only works on Windows.
- **crawl (engines)**: the spider dedupes its frontier on path + sorted query
  params and ignores the anchor fragment, so `?b=2&a=1#top` and `?a=1&b=2` are
  fetched once instead of twice (a `#/` hash route is kept — it is a real page,
  not an anchor). On a faceted site (`?color=…&page=…`) that removes most of the
  duplicate page loads without changing a single row of output — the visited set
  was exact-string, so each facet permutation counted as a new page.
- **crawl (engines)**: the politeness gate is keyed per host instead of one
  global slot. `delay_ms` is the minimum gap between request **starts**, so
  `500` means 2 req/s — one global slot made two domains split those 2 between
  them, and now each domain gets its own 2. Matches how `autothrottle` already
  learns its delay per domain.
- **serp**: bing is fetched as HTML at every offset; `format=rss` is gone. The
  RSS feed was a second document shape (XML `<item>`, its own parser, its own
  entity decoding) that also ignores `count`/`first` and empties when a market is
  pinned — one parser and one set of failure modes is worth more than the flat
  feed. `parse_bing_rss` and its `tag_text`/`xml_unescape` helpers are deleted;
  `--limit 10` measures 10 rows, `source: bing`, 3/3 live runs.
- **docs**: the README's Chat section now shows the page instead of describing it —
  a 13-frame recording of one turn (`docs/images/chat-turn.gif`: the prompt, the
  answer streaming, the closing `… · 0 steps · 6.2s` line, the three follow-up chips)
  and a still of an `html`-mode answer. Documentation only.

### Fixed

- **chat (transcript)**: a tab could write the **wrong conversation's rows** over a
  thread. The save is a whole-array replace, and `current` moves under a tab that
  did not reload its rows when another tab claims a thread and `loadSessions`
  follows — so a tab adopted a thread and then saved `items`, which belonged to the
  previous one. Observed damage: a 68-row thread came back as a single
  `tool.execution_complete`. `rowsFor` now ties `items` to the conversation they
  came from, and the save is skipped when they disagree. A transcript whose rows are
  not a transcript (no `user`/`assistant`/`tool`/`think` row at all) falls back to
  its saved words — which recovered all 37 messages of the damaged thread — and
  those rows carry an index id so the keyed list has keys.
- **docs (drift)**: a test now fails when a tool in `list_tools()` is absent from
  `docs/reference/tools.mdx`. Generating the prose would mean inventing it; failing
  on drift buys the same protection for fifteen lines.
- **stats (memory)**: `webrain_stats` reported `memory: null` off Linux, because it
  parsed `/proc/meminfo` and nothing else. It now falls back to the same `sysinfo`
  read the tab budget uses, so Windows and macOS get real numbers and the `reason`
  line names only what is genuinely Linux-only (load average, process counts).
- **batch (memory)**: the tab budget is memory-derived instead of core-derived, and
  `open_tab` refuses past it. 56 MB per tab is measured (`PERF_AUDIT.md` phase 1:
  32 tabs on a 32 GB box used 1.8 GB and ran *slower* than 16 tabs at 1.0 GB), so
  the ceiling is `min(cores * 2, free_mb / 2 / 56)` with `WEBRAIN_MAX_TABS` still
  overriding. Verified live: `WEBRAIN_MAX_TABS=4` with `concurrency: 16` reported
  `tabs_allowed: 4, effective_concurrency: 4` and still completed every row.
- **batch (response)**: replies are capped at 8 MiB of row text
  (`WEBRAIN_RESPONSE_BUDGET` overrides). Rows past the cap keep url/title/error and
  lose `text`/`data`; `stats` now carries `bytes_returned`, `rows_truncated`,
  `budget_bytes`, `tabs_allowed` and `mem_available_mb`. A 1,000 row reply used to be
  assembled whole whatever its size, and MCP has no streaming response in this build,
  so the ceiling is the only backpressure the transport can deliver.
- **download (ytdlp)**: `args[]` is now an allowlist of the flags the tool
  advertises. It was a passthrough, which made `webrain_download` a command runner:
  yt-dlp's `--exec` runs a shell command on the downloaded file. Verified live:
  `--exec` is refused by name, `--max-filesize 2M` still passes.
- **guard (URLs)**: navigate, `fetch_http` and download refuse non-web schemes and
  link-local / cloud-metadata hosts (`169.254.169.254`, `metadata.google.internal`).
  Loopback stays allowed on purpose, since a local single-user binary's own dev
  server, self-hosted CDP endpoint and soak fixture live there.
- **chat (history)**: switching threads no longer re-downloads a conversation.
  Three separate costs, measured in the browser before and after: a tab fetched
  the live conversation **twice** on mount (the ledger and the pane asked for the
  same URL — 354 KB of JSON apiece), every thread pick was a `GET` followed by a
  `POST`, and revisiting a thread paid the whole payload again. Now `POST
  /sessions/<id>` answers with the transcript so a pick is one request, the page
  keeps what it has read (a revisit is a `?light=1` claim, 28 bytes), and the two
  boot callers share one in-flight request. Conversation payloads over 2 KB are
  gzipped when the browser accepts it: the 663 KB example arrives as
  **201 KB** — `Content-Encoding: gzip`, `Content-Length` of the compressed body.
  The cache is dropped for the live conversation on every send and every
  transcript save, which is the only way a stored conversation can change.
- **chat (loading)**: one motion for "work is happening", shared by the three
  places that had none. An indeterminate bar rides the app bar's own border while
  a turn runs **or a thread is being fetched** (absolutely positioned, so nothing
  reflows), a running tool row draws a 1 px sweep along its summary line, and a
  source chip whose card is still being fetched shows a sheen instead of sitting
  there looking dead. All three are one keyframe over a solid block;
  `prefers-reduced-motion` keeps the bar and drops the two that only say "still
  going". Verified through the CSSOM after a real render: `glide` at 1.5 s / 1.6 s,
  mint on the bar and the row, and the bar flush with the header's bottom edge; the
  bar appears for a delayed open and is gone when the rows land.
- **chat (streaming)**: the streaming caret breathes with a soft glow instead of
  hard-blinking on a `steps(2)` timer, and the live step label (`webrain_eval
  returned · writing`) is keyed on its words so a new step fades in rather than
  swapping under the cursor. The caret is the one thing that can be animated
  per-token: `{@html}` replaces the body's nodes on every chunk, so anything
  attached to the children would restart each frame and flicker.
- **chat (history)**: link previews are fetched when a row is opened, not when a
  thread is. Opening a 32-message search thread used to fire one `POST /preview`
  per source chip on screen — 68 requests, each a server-side page fetch, and 212
  across the whole thread — for cards sitting inside collapsed rows. A row from
  disk now primes its links on `ontoggle`; a row that just streamed still does it
  as it appears. Verified live: thread open **0** requests, one expanded row **8**
  (its own links), sending a turn in that thread **0** more.
- **chat (history)**: claiming a thread now makes it the page's live
  conversation too. `current` was only ever set by the thread list, so after
  opening an old thread the page still named the previous one — and every frame
  the turn streamed was dropped as "another conversation's" while the transcript
  save landed on the wrong id. Verified live: a turn sent after clicking a
  thread lands in that thread (`messages` 30 → 32, rows 333 → 338 in it).
- **console (`webrain_console` / `observe what=console`)**: the collector was
  installed lazily, on the first call, so everything a page logged or threw while
  it was *loading* was already gone — exactly the case worth asking about ("why is
  this app blank?"). It now runs at document start
  (`Page.addScriptToEvaluateOnNewDocument`) and patches `console.error`/`warn` on
  top of the existing uncaught-error and rejection listeners. Live: a page that
  calls `console.error("boom-1")` and throws in a timer now answers `count: 2`
  (`boom-1`, `Uncaught Error: boom-2`), then `0` on the next read, on both Chrome
  and Moli. Still no `Runtime.enable`, which is the automation leak we avoid, so
  the capture happens in the page rather than in CDP.
- **elements (`visible`)**: the interactive-element flag used `offsetParent`, which
  is `null` for `position:fixed` — a real, clickable button read as hidden — and
  for every element on an engine that ships compatibility geometry instead of real
  layout. `getClientRects().length > 0` is the test `wait_selector` already used;
  the OTP-field probes in `login.rs` and `vault.rs` got the same fix. Measured on
  Moli's default `LayoutPolicy::Mock`: httpbin's form went from 0/13 visible and
  `crippled: true` to 13/13 and `crippled: false`, Hacker News 60/60.
- **chat (rail)**: the thread you click is the thread the rail marks. The row used
  `class:on={!past && c.id === current}`, and opening a past conversation sets
  `past` — so **no** row was marked while you were reading one, and `class:reading`
  (`!!past && c.id !== current`) applied to every *other* row. Pressing a thread
  looked like it had not taken, and only a reload (which clears `past`) showed what
  you were in. The marker now follows the row on screen, `viewing || current`.
  Verified: before a click exactly one row is `on`; after clicking a past thread
  exactly one row is `on` + `reading`, the one clicked.
- **chat (rail)**: the live conversation has a row before its first message. An id
  with nothing in it is not in the store, so the rail listed only old threads and
  marked none of them — which reads the same as a click that did not register.
  `GET /sessions` prepends `{"id": current, "title": "(new conversation)", "n": 0}`
  when the live id is missing, and the meta line says "empty" instead of
  " · 0 msg".
- **chat (composer)**: the field no longer goes dead during a turn. It was
  `disabled={busy}`, so you could not type — which meant `draft` stayed empty, and
  **add to queue** and **steer with message** are both gated on there being text.
  Those two buttons could never be pressed, which read as "the buttons do not
  work". Typing is allowed now; Enter steers and Alt+Enter queues, as the titles
  already said.
- **chat (palette)**: ↑/↓ scroll the selected row into view. The list is capped at
  17rem with 14 rows in it, so arrowing past the fold selected a row nobody could
  see. Verified: 14 rows in a 272 px box, twelve ArrowDowns → `scrollTop` 184 and
  the selected row inside the box.
- **chat (composer)**: an attached image is a 70 px tile you can look at, with its
  own remove button (visible on hover, and always on touch), instead of a chip
  with a 24 px thumbnail beside a truncated filename. Non-images stay chips.
- **chat (composer)**: the agent's todo rows are a rail above the field — above the
  attachments — while it works, because a list three screens up in the transcript
  has already scrolled past. The status marker reads the words the model wrote
  (`done`/`completed`/`in progress`); the runtime hands the status through as free
  text, not an enum.
- **chat (theme)**: `#app` is sized in `dvh` as well as `vh` and carries the
  theme's own surface. `100vh` on a phone is the *largest* viewport, so the
  composer and the last transcript line sat under the URL bar and the strip below
  painted the page background rather than the chosen theme's. Verified at 700 px:
  all four themes paint body, `#app` and the composer from their own palette, and
  `#app` height equals `innerHeight` exactly.
- **chat (rail)**: the session rail's open/inert state is derived from the
  stylesheet's own breakpoint instead of `innerWidth` read once at load. An editor
  tab switch is enough to resize the window across 860px, and the flag then
  disagreed with the CSS: above the breakpoint the rail stayed hidden because
  `panelOpen` was still false from a narrow layout, below it the rail was visible
  while `inert` said it was not — so every row, tab and button in the left menu
  ignored clicks until a reload. Verified by resizing 1090 → 700 → 1280: the rail
  goes inert-and-closed, then open and clickable again, with no reload.
- **chat (history)**: reading a conversation no longer makes it the live one.
  `GET /sessions/<id>` mutated the server's current id, and the page reads that
  route on every load (`seedLive`) — so a second tab, or a reload racing a slow
  list, stole the live conversation from the tab that owned it and two pages
  ping-ponged `current` between them. Claiming is now `POST /sessions/<id>`, sent
  when you pick a thread. Verified: reading `c1794774810531` leaves `current`
  untouched, the POST moves it.
- **chat (new chat)**: pressing "new chat" on a conversation nobody has written to
  reuses it instead of minting another id. It used to leave an empty row in the
  menu on every press and make the browser store a per-conversation setup key for
  each one; three presses now produce one conversation. Stale
  `webrain-chat-setup-*` keys are dropped whenever the thread list loads, so the
  per-conversation setup cannot accumulate one key per thread that ever existed.
- **chat (serve)**: a browser closing a socket is no longer printed as a server
  error. Every reload — and every tab switch, since the `EventSource` is dropped
  and reopened — buried the real errors under a wall of `· http · An established
  connection was aborted … (os error 10053)`. Connection-reset, abort, broken-pipe
  and unexpected-EOF errors are now silent. Verified: three page loads, a viewport
  resize and a dozen route probes produced no `· http ·` line at all.
- **chat (settings)**: the settings drawer remembers which tab you last used
  instead of jumping back to Connection on every open, which reads as "the tab I
  pressed did not take". The stored value is validated against the tab list so a
  stale one cannot open an empty panel.
- **chat (skills)**: `enable_skills` was never set, and `ClientMode::Empty` defaults
  it to `false` (`session.rs:2189`), so `with_skill_directories` was inert while the
  `@` menu kept offering skills the runtime could not resolve. Now set beside the
  directories it enables. Verified live on deepseek: the agent calls `skill` and
  loads `webrain`, and the first request grows 3 186 → 3 600 tokens because the
  skill index is finally being sent.
- **chat (tools)**: the tools dialog now lists every tool the session allows. Two
  mistakes in `/catalog` hid part of the surface: this binary's own seven tools
  were labelled `builtin` (they are `custom:` in the allowlist), and `task` and
  `task_complete` were missing entirely — so delegation had no checkbox and the
  Runtime tab was the only place to reach it. The page now shows 25 tools plus 4
  built-ins, exactly the 29 the allowlist admits.
- **core (launch)**: the ephemeral SERP/CAPTCHA browser is launched with
  `--incognito` instead of `--guest`. Browse-as-Guest builds a window with no
  Browser in Chrome's BrowserList, so `Target.createTarget` answered
  `-32000 "Failed to open new tab - no browser is open"` — which is why every doc
  and skill said that browser was single-tab. Measured 2026-11-07, Chrome 151 and
  156, identical launch otherwise: `--guest` refuses both `createTarget` variants,
  `--incognito` accepts `Target.createTarget` **and**
  `Target.createBrowserContext`. Incognito is the same ephemerality (cookies and
  history dropped when the window closes) with a real Browser. The routing rule is
  unchanged: this browser has two callers (`webrain_serp`'s google/brave flow and
  the CAPTCHA solve) and bulk work still belongs on a real profile — a queue in the
  clearance profile is how the clearance gets burned. Docs, skills and the
  `webrain_guide` text carried the old limitation and are corrected.
- **serp (serpapi)**: a refused key is reported instead of swallowed. serpapi
  answers `401 {"error": "Invalid API key. Your API key should be here: …"}`,
  but ureq treats a non-2xx as an error and drops the body, so a keyed search
  with a truncated key came back as a short result list with
  `skipped: ["google (serpapi)"]` — indistinguishable from "this engine has
  nothing". `skipped` now reads `google (serpapi: HTTP 401: Invalid API key.
  Your API key should be here: https://serpapi.com/manage-api-key)`, and
  `auto`'s fill walk stops after the first refusal instead of spending six
  requests to learn the same thing. New helper:
  `engines::serp_http_get_allow_error` (no httpcache — a refused reply must
  never be replayed).
- **serp (serpapi)**: a google reply where Google served encrypted
  click-tracking links reported `domain: "google.com"` on **7 of 9** rows and
  handed the caller `google.com/goto?url=CAES…` as the result URL — a dead end
  that reads like a result. The token is genuinely opaque (base64-decoded: 114
  bytes, no URL in them) and serpapi repeats it inside `redirect_link`, so the
  provider cannot resolve it either. The row is now reported at its **site
  origin**, taken from Google's own `displayed_link` breadcrumb
  (`https://tokio.rs › tokio › glossary` → `https://tokio.rs`); a redirect row
  whose breadcrumb is not a hostname — a view count (`1.8K+ views`), a comment
  count, or a version string (`0.0.0.4`, which parses as a valid URL host) — has
  no destination at all and is dropped rather than dressed up. Direct links are
  never rewritten. Test:
  `serpapi_encrypted_google_redirects_become_the_site_origin`.
- **core (batch)**: `wait_selector_state: "visible"` is now satisfied by **any**
  match instead of only the first one in DOM order. An SPA list page usually
  renders the same cards twice — a hidden mobile container first, the visible
  desktop copy second — so the poll locked onto the hidden copy and `visible`
  never arrived, burning the whole `wait_timeout_secs` on a page that was ready
  in under a second. Measured on a large supermarket SPA, 27 search URLs, `concurrency: 6`:
  `visible` + 30 s = **159.4 s** (`ms_total` 858 s, of which 27 × 30 s = **810 s,
  94 %,** was pure wait); `attached` + 6 s = **10.1 s** with identical rows. The
  box test is `getClientRects()`, so `position: fixed` counts as visible and
  `display: none` does not. Regression test:
  `the_wait_looks_at_every_match_not_only_the_first`. Docs, the shipped skill and
  `webrain_guide` now carry the rule (`attached` + 6 s on the repeated card, never
  on a shell element that exists before the cards).

## [0.17.1] - 2026-11-06

> `chat --serve` accepts the bundled UI on Windows.

### Fixed

- **cli**: `chat --serve` refused the UI that shipped beside it on Windows. The
  digest is computed from `webrain-cli/assets/*` at build time, and the same blob
  reaches disk with different line endings — git converts on a Windows checkout,
  while `webrain-chat-ui.tar.gz` is packed by the Linux job from an LF checkout.
  So the Windows binary hashed CRLF (`chat.html` 408 bytes) and every install
  failed with `chat.html: 394 bytes, expected 408 … nothing was installed`, on the
  very version that was supposed to match. The digest and the served text are now
  taken over CRLF→LF-normalized bytes, in both `build.rs` and `chat_ui.rs`, so an
  LF archive, a CRLF checkout and a `WEBRAIN_CHAT_UI` directory all verify; a
  tampered file is still refused. Regression test:
  `a_crlf_copy_of_the_archive_still_verifies` (and `one_changed_byte_is_refused`
  still passes).

## [0.17.0] - 2026-11-06

> `webrain chat` + `chat --serve`, 16 BYOK providers, dictation, and an honest batch report.

### Added

- **chat (ui)**: a turn now ends with a **steps** strip — every tool that ran
  since the prompt, in order, with its duration and its outcome (mint returned,
  rose failed, gold `answer`) — so the *route* a turn took is readable in one
  line, the way VS Code's chat shows it. Derived from the rows already on screen
  (sliced at the last `user` message), not from a second event model.
- **chat (ui)**: a picture in a reply renders as a figure — the image is the
  click-through link and the alt text becomes the caption — a standalone URL
  becomes a destination card (host in the accent, path muted), and a reply table
  is wrapped in a capped scroller (24rem) instead of pushing the answer off
  screen. Markdown tables had no scroll box of their own before this.


- **chat (ui)**: the settings dialog is a real settings surface, not three
  read-only fact sheets. **Instructions** (critical): standing instructions and a
  reply language, persisted in the browser and sent with every turn as an
  `[instructions]` / `[language]` preamble — the same lever as the effort hint,
  capped at 8 KiB, and byte-identical to the old prompt when both are empty.
  **Chat** (medium): default agent mode, thinking effort, palette, and whether a
  turn ends with suggested next steps. **Connection** / **Storage** carry live
  numbers (tools preferred, conversations) instead of a static line. **About**
  (low) gains the keyboard shortcuts and a *reset every setting* that sweeps the
  `webrain-chat-*` keys and reloads.
- **chat (ui)**: the header and dock round buttons carry the same 18px glyph as
  Send and Dictate — at 15px they read as a second, smaller icon set beside them.
- **chat (ui)**: a thinking block is now rendered by the answer's own markdown
  renderer instead of a `<pre>`, so a numbered plan arrives as a numbered list
  and nested bullets indent themselves, dimmed and clamped to 18 rem with a left
  rule: reasoning is context, not the answer, and must never push the answer off
  the screen. JSON tool output is token-coloured in the same pass (keys
  `--primary`, strings `--on-surface-variant`, numbers `--tertiary`, literals
  `--error`), one regex over the escaped text, so a 200-line payload has a shape
  to scan. Nested lists inside markdown also stopped floating: `li > ul/ol` gets
  its own top margin.
- **chat**: the page `chat --serve` serves is no longer `include_str!`'d into the
  binary. `build.rs` hashes the four files (`chat.html`, `chat.css`, `chat.js`,
  `chunk-markdown.js`) into a manifest, the server reads them from a directory at
  startup and verifies every one against that manifest before serving a byte, and
  a mismatch is refused by name with both digests — the page can approve a shell
  command, so a `chat.js` edited after the build must fail closed rather than be
  served. The directory is found at `WEBRAIN_CHAT_UI`, then the engine cache
  (`webrain install chat-ui`), then `webrain-chat-ui/` beside the binary, then
  `webrain-cli/assets/` in a checkout, so `cargo run -- chat --serve` still needs
  no install. New: `webrain install chat-ui [--from <url|file>]` (unpacks to a
  staging dir, verifies, then swaps — a bad archive leaves the working install
  alone) and the release now carries `webrain-chat-ui.tar.gz` next to the
  binaries. Sizes, measured: release binary 47 211 008 → **46 932 480** bytes
  (−272 KB, −0.6 %); the four files are 285 015 raw and 87 677 as the archive.
  See `docs/adr/0005-chat-ui-as-a-verified-asset.md` for why the mechanism
  changed and why the security property is not weaker for it.
- **chat**: eight more provider rows — `grok` (xAI), `kimi` (Moonshot), `zhipu`
  (Z.ai GLM), `minimax`, `hunyuan` (Tencent), `doubao` (Volcengine Ark),
  `qianfan` (Baidu ERNIE) and `siliconflow` — each with its real brand mark in
  the provider strip (Simple Icons where it has one, LobeHub otherwise) and its
  own env variables. The row's id is the friendly name and the vendor's own
  variable is an alias (`GROK_API_KEY` / `XAI_API_KEY`, `KIMI_API_KEY` /
  `MOONSHOT_API_KEY`, `GLM_API_KEY`, `ARK_API_KEY`, `VOLCENGINE_API_KEY`,
  `BAIDU_API_KEY`, `TENCENT_API_KEY`, `SILICONCLOUD_API_KEY`). Rows are appended,
  never reordered, because the order **is** the ambient key chain. `/switch` and
  `--provider` now accept any alias of a row, not just its first, so `xai`,
  `moonshot`, `glm`, `ark` and `baidu` all resolve. Three hard-coded copies of
  the provider list (chat's no-key hint, `webrain help` and `doctor`) now read the
  table, which is why they had been missing `DEEPSEEK`.
- **chat**: the `dashscope` row is now `qwen` — same endpoint, named after the
  model family people ask for, with `DASHSCOPE_API_KEY` still an alias and the
  vault still reading a key saved under the old id, so an upgrade does not drop
  it.
- **chat (ui)**: four colour palettes — `webrain` (the mint scheme, still the
  default because it is the identity), `dark` (VS Code Dark+ greys and blue),
  `monokai` (charcoal, lime, pink) and `light` (VS Code Light+). A palette is one
  override of the M3 role map, so no component knows a theme exists; the button
  sits at the right of the header, the choice is remembered
  (`webrain-chat-theme`) and applied to `<html>` before the first paint, so a
  saved light theme does not flash dark on load. Measured in all four: body text
  ≥11.2:1, primary-on-surface ≥6.4:1, on-primary-on-primary ≥6.4:1, and zero
  leaves under 3:1 anywhere on the page with a conversation, the tool cards and
  the tools dialog open. The scrollbar thumb became a token — it was hardcoded
  dark, which a light theme cannot inherit — and the dead `--scroll-thumb`
  variable is now the one that paints it.
- **chat**: `/` is now the whole surface, not two hand-written commands. The
  menu is one flat list from `GET /catalog` (37 rows here) where every row carries
  its own `kind` and `hint`: the two page commands, all 8 skills with their own
  `description:` line, all 18 MCP tools with the first sentence of their own
  description, and the 9 runtime tools. `@` stays skills-only and `#` tools-only,
  but `/` no longer makes you know which sigil something lives behind — `/pdf`
  finds `@pdf-extraction` **and** `#webrain_pdf`, which is the pair the old menu
  could not tell apart. The header counts what matched and says how many are
  shown (`27 · 14 shown`) rather than presenting the slice as the list, and the
  arrow keys wrap over the visible rows.
- **chat (cli)**: `@name` in a prompt now means something. When `name` is an
  installed skill, that skill's text is attached to the turn inside a
  `<skill name="…">` block (32 KiB per turn, named-first wins). Before this a
  mention was inert: the model read the literal `@pdf-extraction` and had to go
  fetch the skill itself — which it cannot do in ask mode, where the tools are
  off — so it described the tools from their contracts and said plainly that it
  had never opened the skill. A mention that is not a skill leaves the prompt
  untouched.
- **chat (ui)**: the tools dialog now has drawn checkboxes instead of the OS
  widget, the preferred count lives beside Save instead of over the list, the
  search field grows out of its icon, results animate in as you type, `agent` /
  `plan` / `ask` carry a bolt / a written plan / a question instead of three
  fills of one diamond, and the mode menu dismisses on a press outside it. Small
  screens get one column of boxes and a stacked dock.
- **chat (ui)**: both rails resize. A handle sits on the seam either side of the
  transcript — drag it, or focus it and use ←/→ — and the width is remembered
  (`webrain-chat-rail-w` / `webrain-chat-inst-w`, clamped to 160–480 px). The
  number lives in a CSS var on `:root` so the grid, the composer's own
  `padding-left`/`right` and the handle read the same one: measured, dragging the
  rail to 336 px moved the composer's padding to 336 px in the same frame. The
  handles disappear wherever the panel does — instruments ≤1100 px, the drawer
  ≤860 px, and the rail while it is closed.
- **chat (ui)**: the built-in tools are a choice now, not a locked row. They are
  ticked by default and unticking one sends `tools_off` with the turn, which the
  server renders as `[tools: avoid] Do not call these unless the user asks for
  them by name` — the same soft lever the preferred-tools list already uses,
  because the runtime's tool set is fixed when the session starts. The selection
  is remembered (`webrain-chat-tools-builtin-off`) and stored as the *off* names,
  so a tool added to the binary later arrives available instead of hidden.
- **chat (ui)**: the provider row in the model dialog scrolls sideways with no
  scrollbar: drag it, or use the two edge buttons, each of which only exists
  while there is something that way, over a gradient shadow of the dialog's own
  fill. The tab for the provider this session runs carries a filled check circle
  instead of a second key dot — "has a key" and "is running now" are different
  facts.

- **cli**: a tool the runtime owns is marked in the turn log. `· bash (builtin)`
  instead of a bare name that looks like one of ours — a built-in has no path
  fence, so the row says so. `webrain-webrain_serp` still prints as
  `webrain_serp` and the local tools stay bare.

- **chat**: the runtime's whole built-in tool namespace is back in the session.
  The allowlist only ever carried `mcp:` and `custom:` entries, so `builtin:` was
  filtered out wholesale — which left the `WebInput` handler that `--serve`
  installs with nothing able to call it, registered skill directories with no
  tool to read one, and none of the `bash` / `str_replace_editor` / `grep` surface
  a coding agent expects. Now a single `builtin:*` covers them: naming tools one
  by one is how `ask_user` and `skill` went missing, and would go stale the first
  time the runtime adds another. `ask_user` is excluded only for a one-shot turn,
  where no handler exists to answer it and the question would stall until
  timeout. The permission handler is still the gate — `not_destructive` refuses a
  shell or a file write without `--yes`, and `--serve` asks the page — but the
  path fence `chat_tools` builds is now advisory: a built-in `bash` runs anywhere
  the process can, so the prompt tells the model to prefer the fenced tools.

- **chat**: `ask_user` and `skill` are reachable again. The session allowlist
  carried only `mcp:` and `custom:` entries, so the runtime's own built-ins were
  filtered out — which left the `WebInput` handler that `--serve` installs with
  nothing able to call it, and a registered skills directory with no tool to
  open a skill. Both are in the SDK's `BUILTIN_TOOLS_ISOLATED` (no host state,
  no network), so they are safe under `ClientMode::Empty`. `ask_user` is offered
  only when a handler exists: a one-shot `webrain chat` has nobody to answer.
  The host-facing built-ins (`bash`, `str_replace_editor`, `grep`, `glob`,
  `web_fetch`) stay excluded on purpose — they work outside the path fence.

- **chat**: a terminal that stays alive, like the one a coding assistant has.
  `terminal` takes `op: start | send | read | stop`: `start` spawns the platform
  shell (or a given program) with its pipes read into one buffer, `send` types a
  line and answers with what it printed, `read` returns only new output, `stop`
  kills it. `run_shell` stays the one-shot form — it returns when the command
  does, so it can never answer a `Continue? (y/n)` or read a dev server's log.
  State is process-wide and keyed by id; omitting `id` means the newest
  terminal. Twenty-five lines of `webrain_scrape` already cover `fetch_webpage`,
  so no second HTTP fetch was added.

- **chat**: two more built-in tools, and all of them listed in the page. `edit_file`
  replaces one exact string in a file and refuses a pattern that matches nothing
  or more than one place, so a blind replace cannot hit the wrong line;
  `search_files` walks the working directory with a regex and answers
  `path:line: text`, skipping `.git`, `target` and `node_modules`. The page's
  tools dialog gains a **builtin** group with every entry ticked and locked —
  they are installed on the session by the binary, so a box that could be
  unticked would promise a switch the page does not have.

- **cli**: `webrain install copilot` — the runtime `webrain chat` drives, now that
  it is no longer embedded in the binary. Downloads the official
  `github/copilot-cli` asset for this platform (zip on Windows, tar.gz elsewhere),
  checks it against the SHA-256 that `github-copilot-sdk`'s own build script pins,
  and unpacks it into the engine cache (`copilot/<version>/`). That artifact is a
  single self-contained executable (`copilot.exe`, ~165 MB unpacked), not the
  `copilot-runtime` + `runtime.node` pair — the SDK derives that pair from this
  binary, and spawns this one directly when given its path. `webrain chat` points
  the SDK at it with `CliProgram::Path`, so no environment variable is needed;
  `COPILOT_CLI_PATH` still overrides. The version is pinned (`1.0.105`) because
  the runtime's JSON-RPC surface is coupled to the SDK, so `latest` is not
  interchangeable.

- **mcp**: `WEBRAIN_MCP_TOOLS=serp,scrape` advertises only the named tools. The
  full set is ~8,080 tokens of schema before any prompt — over Groq's free
  7,000 tokens/minute cap — so a small tier could not run the agent at all until
  the surface was trimmed (`available_tools` cannot help: the schemas come from
  the server's `tools/list`). Names are accepted with or without the
  `webrain_` prefix, and an unmatched list falls back to the full surface rather
  than leaving the agent with no tools. Listed in `webrain help env`, the
  environment reference, the README, the agent decision guide and the shipped
  skill.

- **chat**: the agent has a disk and a shell. `webrain chat` installs four
  client-side tools on the session — `read_file`, `write_file`, `list_dir`,
  `run_shell` — so it can work on the directory it was started in, which is what
  a coding assistant needs and a scraper does not. They are deliberately *not*
  MCP tools: `webrain mcp` stays a browser server any LLM can drive, and only
  this mode can touch files. Three fences, because a file tool that writes
  anywhere is a prompt-injection target with a filesystem: every path resolves
  against the starting directory and is refused if it escapes it (lexically
  first, then through symlinks), `run_shell` is killed after 120 s, and all four
  ship with `skip_permission: false` so the page's approval modal — the same one
  an MCP call that changes state gets — is the gate before anything runs.
  `available_tools` carries them as `custom:` entries; without that, the
  allowlist that keeps the agent off the runtime's built-in tools would hide
  them as surely as never registering them.

- **chat**: dictation. The record button beside Send transcribes instead of
  attaching: `MediaRecorder` → `POST /transcribe` → **NVIDIA Nemotron 3.5 ASR**
  (`nemotron-3.5-asr-streaming-0.6b`; 0.6B cache-aware FastConformer-RNNT,
  40 language-locales, punctuation built in) through the `nemo-speech` CLI, with
  ffmpeg turning the browser's webm/ogg into the 16 kHz mono WAV it reads.
  `webrain install nemotron` puts three things in the webrain cache — the runtime
  (~8 MB, prebuilt per platform, CPU), the 742 MB q8_0 GGUF, and ffmpeg — so the
  whole path is offline: no Python, no ONNX Runtime, no sidecar process. The take
  is converted, transcribed and its temp directory deleted; the language comes
  from `navigator.language` (`auto` accepted). Without the install,
  `POST /transcribe` answers `503` with the command and the page falls back to
  attaching the recording — what the control did before, still useful.

- **chat**: the composer answers a running turn instead of going dead. Send
  becomes **Stop** (`POST /stop`, the runtime's own abort) and two icon buttons
  appear beside it for the runtime's two delivery modes: queue (`Alt+Enter`,
  `DeliveryMode::Enqueue`) and steer (`Enter`, `DeliveryMode::Immediate`).
  `POST /turn` now takes `delivery`; only a plain new turn is refused with `409`
  while one runs, because two answers interleaving in one transcript is what a
  single composer cannot show.

- **core**: the `asr` module and `install nemotron`, plus `video::extract_audio`
  made public so dictation and `watch` share one ffmpeg conversion. The recognizer
  is `WEBRAIN_ASR_BIN` or the bundled `tools/nemo-speech/`, and the model is
  `WEBRAIN_ASR_MODEL` or the largest GGUF in the cache.

- **chat**: the approval dialog is built from the runtime's structured request
  instead of `format!("{data:?}")`, which is why it read as one grey paragraph.
  `webrain.permission` now carries `server`, `tool`, `title`, `args`, `read_only`
  and `kind`; the dialog titles itself with the tool (`webrain-webrain_pdf` →
  `pdf`), adds a read-only / changes-state pill, lays the arguments out as a
  key/value panel, and says in one sentence what approving means.

- **chat**: real cost. `GET /price?provider=…&model=…` returns the provider's own
  published per-token price for that model — carried through from the catalogue
  (`pricing` on OpenRouter's `/models`) and cached with it — and the page turns it
  into money for the live call and for each row of the turn ledger. A provider
  that publishes no price still shows `n/a`, because the SDK's `nano_aiu` is 0 on
  BYOK turns where the key pays the vendor. Measured against OpenRouter:
  `anthropic/claude-sonnet-4.5` → `0.000003` in / `0.000015` out per token.

- **chat**: a context meter in the instruments rail, fed by the
  `session.usage_info` event the runtime already emits (`currentTokens` /
  `tokenLimit`) — the one number that says a conversation is about to be
  compacted.

- **chat**: `ask_user` is answered instead of timing out. `--serve` installs a
  `UserInputHandler`, which also switches the runtime's `requestUserInput` flag on;
  the question, its choices and whether free text is allowed arrive as
  `webrain.ask`, and `POST /answer` returns the reply (300 s, because a person has
  to read it). The page renders a prompt with one button per choice plus a text
  field. The skills directory the `@` menu reads is now passed as
  `skillDirectories`, so a skill named in the composer can actually be loaded
  rather than just mentioned.

- **chat**: the page grew the controls the session needs. A mode chip row above
  the composer (`agent` / `plan` / `ask` — prompt-level instructions, since the
  runtime's tool set is fixed at session creation), a model button that opens a
  provider-tab modal fed by `GET /providers` with a `+` tab for adding one
  (`POST /providers` keeps a base url, a model and the *name* of the key's env
  var — never the key), rename and delete on every session row
  (`PATCH`/`DELETE /sessions/<id>`, backed by a `titles` table so a renamed
  conversation survives a restart), a settings modal with left tabs, and a ripple
  on every rounded button.

- **chat**: every capability the runtime can express now has a place. Tool cards
  carry the **result** the tool returned alongside its arguments, with each
  `http(s)` url in that result lifted into a source strip; a reasoning/thinking
  stream collects into a collapsed `thinking` block; `◉` dictates through the
  browser's speech recognition; `↻ retry` re-sends the last prompt.

- **chat**: a dropped event stream no longer pins the page to `error`. The
  `EventSource` reconnects by itself, so the badge now clears on `open` instead of
  staying wrong until the next turn ends. The permission modal also takes focus,
  keeps Tab inside itself, and hands focus back to whatever opened it.

- **chat**: `POST /fork` and a `fork` action on every user message. It copies the
  thread up to that message into a new conversation (`Store::fork`, one
  `INSERT … SELECT`, covered by a test). A fork is a *transcript* operation: the
  runtime keeps one linear context, so the tooltip says it is a clean place to
  carry on from rather than a rewind of what the model remembers.

- **chat**: the model dialog shows every provider the binary can talk to — the
  eight `CHAT_PROVIDERS` rows plus the running session and any saved row — with a
  real `key_present` per row and `active` derived from the base url the session
  was started against. Opening a tab fetches that provider's **live** catalogue
  through the new `GET /models?provider=…` (`{base}/models`; Anthropic via
  `x-api-key`), cached per base url for five minutes, capped at 400, filterable,
  and reporting the vendor's error rather than an empty list. Measured against
  OpenRouter: 400 models, second call 8 ms from cache. Thinking effort is now
  `off · low · medium · high · max`, still a prompt directive because the runtime
  fixes effort when the session is created.

- **chat**: the approval dialog gained *always allow this kind*, remembered by the
  page rather than the runtime — the same request is then answered without a modal
  for the rest of the tab. Recording shows an elapsed timer and a stop square.


- **chat**: `--serve` now ships a real client — Svelte 5 built by bun from
  `webrain-cli/ui`, emitted as two committed assets (`chat.js`, `chat.css`) that
  `cargo build` embeds with `include_str!`, so building the binary still needs no
  JavaScript toolchain. Replies render as sanitised markdown, tool calls become
  expandable cards keyed by `toolCallId`, runtime events the page does not model
  (`session.usage_info`, `session.compaction_*`, reasoning, progress) land in
  collapsed activity rows instead of being dropped, and streaming no longer
  re-renders the transcript per token.

- **chat**: conversation history in SQLite (`%APPDATA%\webrain\chat.db`, override
  with `WEBRAIN_CHAT_DB`), served as `GET /sessions` and `GET /sessions/<id>` and
  browsable from the page's session menu. History is optional at runtime: no
  store, no menu, the chat still runs.

- **chat**: the composer completes what this build actually has — `/` for the
  commands the page runs, `@` for the shipped skills, `#` for the MCP tools, and
  a `+` button for the same list without a trigger. Both lists come from the new
  `GET /catalog` (skills from `webrain_core::skills`, tools from
  `webrain_mcp::tool_names`), so a menu can never name a tool the runtime does
  not expose.

- **chat**: history search. `GET /search?q=` scans every stored message (escaping
  `%` and `_`, so they stay literal) and `Ctrl-K` opens a modal that queries it as
  you type, then jumps to the conversation a hit belongs to. Search is a `LIKE`
  scan, not embeddings — the FTS5/vector step is noted as the upgrade once that
  becomes measurable.

- **chat**: the page works on a phone. The session panel is a column on a desktop
  and an overlay drawer under 760 px (with a `«`/`»` toggle in the header), the
  token/cost rail hides under 900 px, and the composer, palette and modals scale
  their padding instead of overflowing.

- **chat**: `+` attaches a file and a long paste becomes one. `POST /attach`
  takes raw bytes, accepts only images and plain text up to 8 MB, renames what it
  receives (one basename, 48 characters, no path components) and writes it under
  `%TEMP%\webrain-chat\<conversation>\`; the prompt gets the resulting path, never
  the contents. A paste over 600 characters or 8 lines is stored the same way and
  leaves a single `[pasted text #n · N lines → path]` line.

- **chat**: transcript polish. Fenced code becomes a card with its language and
  its own copy button (one delegated listener), model-written links open in a new
  tab with `rel="noopener noreferrer"`, and a `↓ latest` pill appears when you
  scroll away from the bottom.

- **chat**: the page now reads the runtime's real event catalogue. `assistant.usage`
  drives the header rail while a call is in flight (exact input/output tokens,
  cache reads, duration → tok/s) instead of only the 900 ms sample;
  `assistant.turn_end` clears it; `session.shutdown` says the runtime is gone
  instead of looking hung; and a tool name loses its `webrain-` server prefix so
  cards read `webrain_serp`, not `webrain-webrain_serp`.

- **chat**: permission requests queue instead of overwriting each other. Two asks
  arriving before the first modal is answered used to leave the second unanswered,
  which the server then denied after its 120 s timeout; the modal now shows one at
  a time with a "N more queued" count.

- **chat**: history search ranks a hit in a conversation's opening message (the
  text the menu shows as its title) above one buried mid-thread, with recency
  breaking the tie.

- **docs**: ADR-004, the GUI decision for `webrain chat`. The runtime already
  emits streamed deltas, tool calls, permission requests and context/cost meters;
  the CLI flattens them into stderr lines, which is right for a pipe and wrong
  for a conversation window. The ADR maps every event to the element it should
  become, names the three SDK handler slots a UI must fill (`PermissionHandler`,
  `UserInputHandler`, `ElicitationHandler` — today they are policy, not a person),
  and picks `webrain chat --serve` (raw TCP like `run_http`, one `include_str!`'d
  page, SSE events) over a TUI, an OpenAI-compatible proxy, or a desktop app.

- **cli**: `webrain chat --search` — live web results in front of the turn,
  whichever provider is in use. On `openrouter` it rewrites the model to its
  `:online` slug (native search for Anthropic, Google, OpenAI, Perplexity and xAI
  models, Exa otherwise). On `deepseek` webrain calls the Search API itself
  (`POST /v1/tools/search`) and prepends the top 5 titles, urls and snippets. On
  `openai` it calls the Responses API with `tools: [{"type":"web_search"}]`, on
  `anthropic` the Messages API with the `web_search_20250305` server tool, and on
  `gemini` the Interactions API with `tools: [{"type":"google_search"}]` — each
  with the same key, each prepending the vendor's grounded, cited answer. Groq,
  Fireworks, DashScope and local servers get the same citation block built from
  webrain's own engines (duckduckgo + bing over pooled HTTP, no browser), because
  the Copilot SDK forwards a fixed provider config and cannot inject a vendor
  search field into the turn. A vendor call that fails prints why and falls back
  to webrain's engines rather than failing the turn. One line on stderr names the
  source and what it found.
- **cli**: `webrain chat --serve [--port N]` — the same session in a browser. The
  binary serves its own page (`include_str!`, no build step, nothing fetched from
  a CDN) plus four loopback routes: `GET /`, `GET /events` (SSE), `POST /turn`,
  `POST /permission`. Each runtime event becomes one element — a delta appends to
  the assistant bubble, `tool.execution_*` opens and closes a card,
  `session.usage_info` drives the token meter, `model.call_failure` is an error
  card carrying the provider's own message — and the composer re-enables on
  `assistant.idle`, the only signal that a turn is over. Event names stay the
  runtime's own rather than a translated dialect; the one addition is
  `webrain.permission`, which carries the id the modal answers.
- **cli**: the browser UI answers permission prompts itself, so `--serve` does
  **not** imply `--yes`: the modal shows the exact request, approving there is
  the same authority as `--yes`, and no answer within 120 s is a deny (the turn
  reports it instead of hanging). The listener is `127.0.0.1` only — a port that
  can approve a shell command must not be on the LAN.
- **cli**: `deepseek` chat provider row (`DEEPSEEK_API_KEY`,
  `https://api.deepseek.com`, `deepseek-flash`; `--model deepseek-v4-pro` for the
  larger catalog entry). Its search endpoint is what `--search` calls.
- **cli**: `webrain chat` reports what the turn cost. Every model call prints
  `· model · N in / M out` as it happens, and the turn ends with a stderr block
  giving totals, `tok/s` (output tokens over real API time, not wall clock),
  request count and cost. The numbers come from the runtime's own accounting
  (`session.usage.getMetrics`: `lastCallInputTokens`, per-model `usage` and
  `requests`, `totalApiDurationMs`, `totalNanoAiu`), so `--json` gains a `usage`
  object with the same fields. Cost is `n/a` on BYOK turns — `nano_aiu` is
  GitHub's billing unit and is 0 when your own key pays the provider.
- **cli**: `webrain diff <a> <b> [--max N] [--json]` — what changed between two
  pages, or a page and a saved baseline. Either side is an http(s) URL (plain
  HTTP, no browser) or a local file; lines are whitespace-normalised and blanks
  dropped so re-indentation is not reported as drift, and the exit code is 1 when
  they differ so a cron job can act on it. The comparison is a multiset line
  difference (O(n) on a 10k-line page) rather than an LCS — a monitor needs the
  added and removed lines, not hunk alignment.
- **cli**: `webrain chat "<prompt>"` — one Copilot agent turn on your own model
  key, with webrain's own MCP tools attached (the session spawns `webrain mcp`
  over stdio, so the model gets the 18 `webrain_*` tools as `webrain-webrain_*`).
  BYOK resolution is a 7-row table in `webrain-core::byok`, first match wins:
  flags → `WEBRAIN_CHAT_*` → ambient `OPENROUTER` / `OPENAI` / `ANTHROPIC`
  (`CLAUDE`) / `GEMINI` (`GOOGLE`) / `FIREWORKS` / `DASHSCOPE` (`QWEN`) / `GROQ`,
  the same variable names the vision chain already uses. `--print-config`
  resolves and prints the chain with the key redacted, offline, in builds without
  the feature. `WEBRAIN_CHAT_BASE_URL` alone reaches a keyless local server.
  Exit 0 completed, 1 turn failed, 2 could not start.
- **cli**: `webrain doctor` reports chat as a third state alongside engines and
  vault: `ready (provider/model)`, `no key (and which variables would work)`, or
  `resolved but this build has no runtime`.
- **build**: the release matrix builds `--features pdfium,chat` for every target
  (linux gnu x64/arm64, linux musl x64/arm64, macOS x64/arm64, Windows
  x64/arm64); CI runs one cached `--features pdfium,chat` clippy job so the
  feature cannot rot between releases.
- **docs**: new [chat guide](/guides/chat) plus the provider table and the
  `WEBRAIN_CHAT_*` / `COPILOT_*` variables in the environment reference.
- **ci**: a `chat-build` matrix job builds `--features pdfium,chat` on
  `ubuntu-latest`, `macos-latest` and `windows-latest` on every push to `main`
  (Linux stays on every PR through the existing clippy step). The feature embeds
  a per-platform runtime — a Linux-only compile says nothing about the TLS
  backend macOS (Security.framework) or Windows (schannel) has to link.
- **build**: the container image takes `--build-arg FEATURES=…` (default
  `pdfium`), so `FEATURES=pdfium,chat` builds a chat-capable image, and installs
  `libssl-dev` for the OpenSSL 3 the runtime links.

### Changed

- **docs**: guest-mode Chrome is documented for what it is — a **purpose tool**, not
  a scraping engine. It exists for the JS-gated SERP engines (`webrain_serp`
  google/brave) and for solving an interactive CAPTCHA/Turnstile, and its profile
  (`serp/<profile>`, persisted unless `--fresh`) is what carries the clearance to the
  next call. It refuses new targets (`PUT /json/new` → 500 vs 200 on a normal Chrome;
  `Target.createTarget` → `-32000 "Failed to open a new tab"`), so a batch there runs
  one serial tab: measured 8 URLs in 5.65 s on guest Chrome vs 1.46 s on 9222 with
  `concurrency: 4`. Corrected in `AGENTS.md`, `docs/AGENT_DECISION_GUIDE.md`,
  `skills/webrain/SKILL.md`, `skills/webrain/references/browser-selection.md` and the
  `webrain_guide` text shipped in the binary.
- **chat (ui)**: a tool card's two halves are labelled `input` and `output` (was
  `result`) and are told apart by colour as well as by label — the request's
  label and left edge in the tertiary hue, the return's in the primary one, rose
  when the call failed. A long card can now be read by its edges alone.

- **chat (ui)**: Send and Dictate are now one pair — both a 46px circle with an
  18px glyph and both centred on the field (`align-items: center` on the footer)
  instead of a 46×70 pill and a 40px circle sitting on its bottom edge.
- **chat (ui)**: the tools dialog's `builtin` group behaves like every server
  group — it folds (caret, `aria-expanded`, remembered in the same
  `toolsClosed` list under the key `builtin`) and has `all` / `none` — and the
  footer count adds the builtins in: `9 of 27 preferred` where it used to say
  `0 of 18` while nine boxes below it were ticked. The search field opens the
  full width of the header instead of a 15rem stub.
- **chat (ui)**: a session in the rail is a title and **one** round button now,
  not two hover targets eating a third of the line. That button opens a small
  menu underneath with the same two choices, icon and label each: `rename` and
  `delete`. It opens downward and right-aligned to the trigger (152px, inside a
  235px rail), flips above the trigger when the row sits closer than the menu's
  height to the rail's bottom edge — the rail scrolls, so a downward menu there
  was clipped by 114px on a 360px-tall window — and closes on a press anywhere
  outside, on Escape, or on the trigger again. Role is `menu`/`menuitem` with
  `aria-expanded` on the trigger.


- **build**: `--features chat` no longer embeds the Copilot runtime. The SDK's
  default `bundled-cli` feature `include_bytes!`d two gzipped archives into the
  release binary — `copilot_cli.archive` (107.4 MB) and
  `copilot_runtime.archive` (58.8 MB) — which is why every target shipped at
  ~211 MB instead of ~35 MB. `github-copilot-sdk` now builds with
  `default-features = false, features = ["runtime", "network-forwarding"]`, and
  the runtime is resolved at run time (the SDK's build-time cache, or
  `COPILOT_CLI_PATH`). `webrain doctor`
  reports a missing runtime, and a failed start says how to supply one. A new
  opt-in `chat-bundled` feature restores the single self-contained binary for
  anyone who wants it. Measured on `x86_64-pc-windows-msvc`: 34.7 MB without the
  runtime, 211.7 MB with it embedded.
- **chat**: the model dialog stages its pick and saves on purpose, and answers the
  one question that needed asking — does this provider have a key? Choosing a
  model used to switch the session on click, so browsing a catalogue was the same
  as committing to it; the row now marks the staged model and a footer applies it,
  stating what Save will do first: the model, its context window, its in/out price
  per million tokens, and whether it keeps this session's context or starts a new
  one. The key row reads its own state instead of a placeholder — `key saved in
  the vault` / `key saved in $VAR` with a glyph, and a warning when there is none,
  with the action relabelled `replace` once a key exists. The tab strip says
  `key in the environment` / `key in the vault` / `no key yet` per provider.

- **chat**: every row in a transcript now carries the glyph of what it did, not a
  dot that only said "something happened": a terminal for a shell command, a page
  for `navigate`, a table for `extract`, a stack for `batch`, a spark for guidance
  and thinking, a pulse for the collapsed runtime row, coloured by outcome, and a
  slowly turning spark beside `webrain working…` while a turn runs. The composer
  rule is now uniform: everything the page sets (mode, effort, tools, model) and
  the half-written **draft** survive a reload; the conversation is the server's to
  keep, and the runtime's own context is not restorable by anything, so the page
  does not pretend it is.

- **chat**: every icon in the page is a real SVG and every provider tab carries
  its vendor's mark. The controls were font characters (`⚙`, `ⓘ`, `✎`, `✕`,
  `▸`, `⛁`, `◍`), which is not a style choice but a bug: glyph coverage differs
  per OS, and where a font lacks one the control renders as tofu with no clue
  what it does — a chevron that is missing is indistinguishable from a button
  that is broken. `.gi` is now the one icon box every control wraps its
  `{@html ICON.*}` in, the three `<details>` chevrons are a CSS `mask` on one
  data-URI path (`--chev`, rotated 90° when open) so the fold arrows survive a
  font that has no triangles, and `src/logos/<provider>.svg` holds a single-path
  `currentColor` mark per provider, imported raw through `import.meta.glob` and
  inlined — one colour per state, no extra request, and nothing to transcribe by
  hand (the files came from Simple Icons, CC0, and LobeHub, MIT; the marks
  themselves remain the vendors' trademarks). Providers with no mark of their own
  (`env`, an unendorsed `base_url`) fall back to a neutral glyph.

- **chat**: the composer remembers what you last chose and the choosers got the
  room they needed. Agent / plan / ask was three buttons eating a third of the
  dock for one decision — it is now one control that opens a menu where each mode
  says what it permits. Tools became a dialog instead of a strip of chips: a fold
  per MCP server with `all` / `none`, a search field that opens from its button
  (and closes with its clear icon), a live `Save · n` and a `Close` that drops the
  drafts — staged, so a stray click cannot rewrite the turn's instruction. Mode,
  effort, preferred tools and the model are written to `localStorage` as you set
  them; on the next load the three cheap ones come back immediately and the model
  — the one thing the runtime does not keep — is restored with a real `/switch`,
  read before the persist effect can overwrite it with the boot default. `/`
  commands, `@` skills and `#` tools each colour their sigil, and an attachment
  chip carries a coloured edge by kind (image, audio, data, code, document) so
  you can see what you are about to hand the agent.

- **chat**: the reply sanitizer says what it forbids instead of relying on
  DOMPurify's defaults. `<style>`, `<script>`, `<iframe>`, `<object>`, `<embed>`,
  `<form>`, `<base>`, `<link>` and `<meta>` are dropped already — naming them is
  what stops a dependency bump from quietly widening the page — and the `style`
  *attribute*, which is **not** dropped by default, is now forbidden too: this
  page can approve shell commands, and `position:fixed;inset:0;z-index:9999` in a
  reply is enough to paint a fake approval dialog over the real one. Measured on
  the shipped bundle before and after: style-tag text, `<script>`, `onerror`,
  `javascript:` hrefs and `<iframe>` were already removed; the overlay attribute
  was not, and now is. `<style>` going with its CSS is also why a reply needs no
  shadow root: allow styled markdown and the scoping becomes mandatory.

- **chat**: cost now covers the vendors that publish their rates in their docs
  rather than in their catalogue, and it is summed the way the invoice is.
  DeepSeek sells no `pricing` field in `/models`, so `GET /price` falls back to
  the figures on the page its own off-peak block already cites — $0.30 / $1.20
  per 1M for `deepseek-flash`, $1.32 / $3.96 for `deepseek-v4-pro` — and sends an
  `as_of` with them, which the modal prints beside the figure, because a price
  nobody re-reads is a price nobody should trust. The sum uses three rates now:
  cached input at the vendor's cache-hit price, fresh input, and output. The
  runtime reports `cacheReadTokens`; it is forwarded as `cached` in
  `webrain.usage`, priced at $0.006/1M against $0.30/1M fresh, and a turn's cost
  says in its tooltip how many of its input tokens hit — which is why a long
  conversation costs a fraction of its first turn instead of reading as if every
  token were fresh. A vendor whose list price is its peak rate is charged half
  outside its window, using the `off_peak` rule the page already has. The model
  list shows the same figures per row, so `deepseek-flash` reads
  `1.0M tokens · $0.30/$1.20 per 1M` before you pick it: `list_models` now
  price-joins every row that has no price of its own through `doc_price` and then
  OpenRouter's catalogue, matched on the model name after the last `/`. Rows keep
  `price_from`, so the dialog can say which of the three the number came from.

- **chat**: the rail says which context budget you are actually on. The meter is
  the runtime's, not the model's — a 1M-token model behind a 128k session budget
  compacts at 128k — so the figure now carries `1.0M tokens model · 128k tokens
  session` underneath the percentage, with the reason in its tooltip, instead of
  leaving the two numbers to be confused for each other. Provider tabs answer the
  question you ask before choosing one: a dot when a key is already stored
  (filled for the environment or the vault, hollow for none — and the same words
  in the tab's tooltip), and the model row this session runs is tagged `running`,
  so a pick is confirmed where it was made rather than in a note behind the
  dialog. Agent mode and thinking effort now survive a reload through
  `localStorage`; the transcript was never at risk (the server keeps its threads)
  and the runtime's own context is not restorable, so nothing pretends it is.

- **chat**: providers are configurable from the page, and the session follows.
  `POST /keys` writes a pasted key to the encrypted vault
  (`webrain-chat-provider/<id>`), never to the chat database and never back to the
  browser; `provider_target` reads the environment first, `WEBRAIN_CHAT_API_KEY`
  second, the vault last, so an export still wins. `POST /switch` is the one
  action behind both pickers: a model on the endpoint the session already talks to
  is `Session::set_model` (context kept, `reasoning_effort` sent for real instead
  of a prompt hint), and a model on another provider's tab rebuilds the session —
  the transcript survives, the model's context does not, and the page says so.
  Both are refused with `409` while a turn runs. Provider tabs carry a mark each,
  a dot on the row that is live, and a description, a published per-million price
  and the model's context window; DeepSeek's tab and the effort dialog also state
  its off-peak window (peak 01:00–04:00 and 06:00–10:00 UTC, Mon–Fri; half price
  otherwise) with the current UTC clock, which is the one thing a user choosing
  DeepSeek at 02:00 most needs to know.

- **chat**: the page is drawn one size larger. The spacing ramp moved from
  `4/8/12/16/22/28` to `5/10/14/20/26/32` px, body text from 14 px to 15 px on a
  1.65 line, prose to 16 px, buttons and fields to a ≥2.1 rem hit target, and the
  send control to 2.9 rem — so the deck reads as a document instead of a form. The
  transcript column keeps its width: `.dock` wraps and the field carries
  `min-width: 0`, which fixes a latent min-content overflow that made the composer
  1340 px wide inside a 1148 px window and clipped the instruments rail.

- **chat**: search is a field at the top of the rail instead of a modal on top of
  the page. Typing replaces the thread list in place, picking a match opens that
  conversation and restores the list, and `Ctrl-K` opens the rail and focuses the
  field — one place a query can go. The send action carries the paper-plane icon
  in `currentColor`, so it keeps the button's dark-on-mint ink rather than a fixed
  light grey.

- **chat**: two CSS collisions that made the page render wrong are fixed. The
  drawer's open state used the class `rail`, which matched the rail's own `.rail`
  rules — the whole deck inherited `display: flex; order: -1` and the layout
  collapsed. The dialog action row used an unscoped `.row button`, which painted
  every thread in the rail with the primary fill. Both are renamed/scoped now.

- **chat**: the composer now shrinks with the transcript column when the rail is
  open instead of staying full width and sliding out of alignment, and the phone
  drawer runs the full height of the page rather than stopping above the field.
  The ripple also fires on disclosure rows and source chips, which are not
  buttons and were the only dead targets left.

- **chat**: the page is rebuilt around a three-column deck instead of a header
  full of numbers. `.topbar` is one 44 px strip (wordmark, state pill, two live
  meters); the left rail is threads with `settings`/`about` pinned to its foot;
  the new right rail is instrumentation — model, tokens, tok/s, cost, tool and
  source counts, and the per-turn ledger — so the meters no longer reflow the
  transcript when they change. The transcript hangs off a single hairline **spine**
  and every row puts a tick on it (role colour for a message, state colour for a
  tool, grey for reasoning), which is the element that identifies the page with
  the wordmark covered. Type is three roles with no webfonts — serif wordmark and
  empty state, the OS UI face for prose, monospace for every label, number and
  tool name — because the page still makes zero network requests. Two motion
  families and the ripple, and nothing else moves.

- **chat**: tool results render by **shape**, not by tool name. An array of
  objects becomes a table (six columns, fifty rows), a flat object a
  label/value grid, anything else stays preformatted — an unfamiliar payload
  degrades instead of breaking, and no renderer knows any specific tool. Under
  each turn a **sources** list collects every `http(s)` url the tools returned,
  deduplicated with the tool that found it, and **next** offers up to three
  prompts derived from what the turn actually did (the host that came back, the
  tool that failed, the capture that was taken) — derived, never model-generated.

- **chat**: the composer's controls moved into a dock under the field they shape,
  in the order a turn is built — attach, record, mode, thinking effort, preferred
  tools — with the model pushed to the right because it is the environment rather
  than the turn. `settings` and a new `about` entry are pinned to the foot of the
  session rail instead of riding the end of a scrolling list, and on a phone the
  drawer now stops just above the composer so it can never cover the field you are
  about to type into. `POST /turn` accepts `{effort, tools}`; both become prompt
  instructions through the same lever as a mode, because the runtime's reasoning
  effort and tool set are fixed when the session is created — the panel says so
  instead of implying a switch. `◉` (speech recognition) is gone: the record
  control captures through `MediaRecorder` and attaches the bytes as
  `voice-<ts>.webm`, which is a file the agent can read; cancelling drops the
  in-memory blob, so no temp file is ever written, and `webm/wav/mp3/ogg/m4a`
  joined the upload allowlist.

- **chat**: the page is themed as a Material 3 dark scheme seeded from webrain's
  mint rather than M3's default violet. Surfaces are tonal roles
  (`surface-container-low` … `-highest`) instead of grey boxes, elevation is a
  tone, interaction is a state layer, shapes come from one scale
  (4/8/12/16/24/full) and motion from two durations. Tabs, settings rails, list
  items and text fields follow their M3 components; every component rule now reads
  a token, so no hex value survives outside `:root`.

- **chat**: the transcript is a ledger now, not a thread of bubbles. Each message
  sits on a hairline rule with a monospace index in its own gutter, the role label
  is tracked caps, the wordmark is set in spaced caps with the meters beneath it,
  and the composer is a bare command line under a single rule rather than a boxed
  input. Corners dropped from 6/10 px to 2/3 px across the board; a second,
  quieter `--rule` colour carries structure so borders can recede. No webfonts and
  no images — the page still makes zero network requests beyond its own bundle.


- **build**: the two static **musl** targets carry `chat` too, so no published
  binary is without it. The claim that this was impossible was wrong on both
  counts: the SDK is not hostile to musl — its build script fetches
  `copilot-linuxmusl-x64` / `-arm64` — and a vendored OpenSSL 3 links fine, it
  just has to be asked for. `webrain-cli` now declares `openssl` with the
  `vendored` feature for `target_env = "musl"` only, so the musl rows compile
  OpenSSL from source with `musl-gcc` and stay static (`file` says
  `static-pie linked`). Verified by building
  `--features pdfium,chat --target x86_64-unknown-linux-musl` in a Debian
  container; a `chat-build-musl` CI job now guards it on every push so a release
  tag is not the first to try. `libssl-dev` on those rows is for the build-host
  copy of `openssl-sys`, and the SDK crate wants ~8 GB to compile.
- **build**: workspace MSRV 1.88 → **1.94**, forced by `github-copilot-sdk`
  (declared `rust-version = "1.94.0"`, and resolver 3 is MSRV-aware, so the floor
  applies even with the feature off). Released binaries are unaffected; only
  from-source builds on 1.88–1.93 are. The container builder moves to
  `rust:1.94-slim-bookworm` with it — cargo refuses a package below its declared
  `rust-version`, so the old 1.88 base could no longer build the workspace at all.
- **cli**: `chat` sends its own system prompt instead of inheriting the
  runtime's coding-agent one: 8048 → **272** static tokens per turn (measured via
  `session.usage_info`), and the agent is told it drives a browser rather than
  that it is editing repositories.
- **cli**: `chat` asks for **4096** output tokens by default rather than the
  runtime's 64k. Some providers reserve the requested maximum against your
  balance and refuse the whole request when it does not fit.
- **docs**: the landing page and overview now state what the binary actually
  ships. Three claims were wrong: **18** intent-based tools (said 17), **seven**
  SERP engines (said five; `yahoo`, `baidu` and `yandex` were missing from a
  surface that has shipped for releases), and "~22 MB, 0 runtime dependencies"
  now says the default build, because a `chat` build embeds a ~135 MB runtime.
  New landing section for `webrain chat` — one command, your key, the same 18
  tools and nothing else — plus the same count fixes in `overview.mdx` and
  `guides/agent-decision-guide.mdx`. The FAQ's "no API key needed" answer now
  admits that a chat turn does need one (or a keyless local server), and gains
  an entry for what `webrain chat` does and does not read from your own Copilot
  setup.

### Fixed

- **core (batch)**: `effective_concurrency` was an intention, not a measurement —
  a batch of 3 URLs asked for 4 workers, all four `Target.createTarget` calls
  failed on a Chrome that refused new tabs, and the report still claimed
  `requested_concurrency: 4` while the tabs did not exist. `batch_map` now counts
  the tabs it actually obtained (`CdpBackend::set_batch_tabs`) and the report
  reads that number, so parallelism is what happened, not what was asked for.
  `single_target` is likewise reported from the connection instead of staying
  `null` when `cdp_urls` is set, and the recycle step no longer opens and closes
  a tab for a worker whose queue is already drained. A batch that dies as a
  whole now answers **once per URL** instead of a single row (three URLs used to
  come back as `total: 1`), and `effective_concurrency` is `0` when every row
  failed — it used to report the requested number next to `ok: 0`. With
  `cdp_urls` the tab counts are **summed** across backends — `requested_concurrency`
  is `per_backend_concurrency × backends`, so the old `max` compared two different
  quantities (measured 4 requested, 2 reported, for two backends each holding
  two tabs) — and the per-backend connects now run **concurrently** instead of
  paying one WebSocket handshake after another before the first URL is queued.
- **core (cdp)**: a browser that answers `-32000 "Failed to open a new tab"`
  (measured on Chrome 156: version/list/attach all fine, only target creation
  refused) is now classified as single-target — the same meaning as lightpanda's
  `TargetAlreadyLoaded` — so the batch reuses the one tab instead of fanning out
  workers that cannot run. Any other createTarget failure surfaces as an error
  instead of being cached as "multi-target" for the life of the connection, and
  a successful `open_tab` clears the cached answer, so a browser that recovers
  is not stuck serial. A fan-out that obtains **no** tab at all now reruns the
  queue on the one tab that exists (`batch_serial`) instead of reporting every
  URL as failed — the case where the probe's answer changed under it — so a
  reconnect is no longer needed. `existing_tab()` (and with it `tab_or_existing`)
  now falls back to attaching the browser's **own first page** via
  `Target.getTargets`, which is what every page command already did: on a
  cold connection to a tab-refusing Chrome (guest mode) the batch used to answer
  `ok: 0, errors: 3` and now runs all three URLs on that page, reporting
  `effective_concurrency: 1, single_target: true`. `tab(action:"new")` falls back
  to the existing tab and reports `reused: true` rather than failing.
- **core (serp)**: the `brave` engine never fell back — the arm was matched
  before `specific_engine`, so an empty or blocked Brave result set returned
  empty. It now falls through the provider chain like the HTTP engines, with the
  backend withheld so the chain cannot re-render Brave at the end (22.7 s of
  the same wall it just failed on). Brave's snippet selector is a class name
  that changes between builds; when it is absent the snippet is the container's
  text minus the title, instead of an empty field.
- **core (engines)**: async-path cleanups. `webrain_fetch_http` now runs its
  blocking `ureq` fetch and DOM parse on `spawn_blocking` — a 30 s URL used to
  park a Tokio worker and stall every other tool call. `save_checkpoint` no
  longer writes to disk while holding the crawl lock (the JSON is built under
  the lock, the write happens after it and off the executor) and serializes the
  seen-set directly instead of cloning it. The final crawl result, the per-worker
  URL list, and each accepted link are no longer cloned.
- **core (cdp)**: `send_cmd_with` releases the connection lock after allocating
  the command id instead of holding it across the bounded writer `send().await`
  (64 slots). A backpressured socket used to park every other tab's command
  behind it, which is the stall the reader task exists to prevent.
- **chat (ui)**: "back to live" left the composer armed for the thread you had
  been reading — `viewing` was never cleared, so the live conversation's own mode,
  effort and tool picks were neither restored on screen nor re-saved, and the
  next prompt ran in the other thread's mode. Leaving history (and `/clear`) now
  restores the live conversation's setup and re-keys the saved record on it.
- **chat (ui)**: the `[attached: …]` receipt was matched only as a whole line, so
  an attachment whose receipt the caret ran into ("…spider.png]what is in this
  image?") kept its raw `C:\…\Temp\…` path on screen next to the picture. The
  matcher is no longer anchored — a receipt is a receipt wherever it sits — and
  "remove all" uses the same one instead of a `startsWith` line test.
- **chat**: the instruments panel was live-only. `assistant.usage` fed a page-side
  ledger, nothing wrote it down, so opening any saved conversation showed
  `— / —` tok, `—` tok/s, `tools 0`, `sources 0` and "no turns yet" — a full
  column of blanks where the numbers had actually been measured. Each finished
  turn is now POSTed to `/ledger` (`{n, turn}`), stored in a `turns(convo, n,
  body)` table upserted by turn number, and replayed by `GET /sessions/id` next
  to the transcript. `DELETE /sessions/id` drops the ledger with the messages.
  The live ledger is also re-seeded on load, so a reload no longer restarts the
  numbering at 1 and overwrites a row already on disk. `tools` and `sources` ride
  along as running totals in the turn row, which is what lets a saved
  conversation still report them with no tool rows to count.
- **chat (ui)**: with nothing measured, the header printed `— / — tok — tok/s`
  and the panel printed six em-dashes, which reads as "these numbers are zero"
  when the truth is "nothing has run". Both are now one muted line — "nothing
  measured yet — the numbers land with the first answer" — and the panel heading
  says `last turn` rather than `this turn` when you are reading history.
- **chat (ui)**: the rename and delete buttons in the session rail were two
  38 px filled circles that were invisible until hover and still took their width
  out of every row. `.mini` was defined twice — once for the rail's 1.6 rem ghost
  icon, once for the composer's mid-turn circle — and the later rule won both
  lives, so each thread title lost 77 px to controls nobody could see (measured:
  title 154 px in a 235 px row). The rail rule is now scoped to `.row` and the
  composer's to `#composer`, the buttons are 25.6 px ghost icons that take a
  `--surface-container-high` circle on hover, and the title measures 180 px. A
  `@media (hover: none)` block keeps them visible where there is no hover to
  reveal them.
- **chat (ui)**: an MCP tool result arrived as `{ content, detailedContent }` and
  the page printed the envelope, so the same payload appeared twice in the
  disclosure. The inner text is the result now; the wrapper is unwrapped before
  it is shown or scanned for links.
- **chat (ui)**: the rails stopped short of the bottom of the window and the
  composer was only kept in the middle column by two `:has()` padding hacks that
  had to be repeated at every breakpoint. `#app` reserved a third grid row for the
  field, so the deck — and both rails with it — ended where the composer started.
  The field is now absolutely placed against the transcript column (`left`/`right`
  follow `--rail-w` and `--inst-w`, the same two numbers the grid uses) and the
  deck takes the whole remaining height: at 1400×820 the rail and the instruments
  both measure 44→820 px, and the field measures 672→820 px. The transcript is
  padded by the field's *measured* height (`--composer-h`, published by a
  `ResizeObserver`, not a guessed constant), so at full scroll the last message
  ends 14 px above the field instead of behind it. On a phone the drawer stops
  above the field for the same reason.
- **chat (ui)**: clicking a provider tab stopped working the moment the row was
  made draggable. `setPointerCapture` on the container retargets the `pointerup`
  — and the `click` derived from it — to the capturing element, so the tab button
  under the cursor never received a click at all. The drag now listens on
  `window` for the move and the release instead, which leaves the click where it
  belongs; a press that travelled more than 4 px still swallows its click, so
  dragging the row never selects a provider.
- **chat (ui)**: a dialog taller than the window lost its bottom actions.
  `#modal` centred with `place-items: center`, which clips an over-tall child at
  both ends and leaves nothing to scroll — measured on a 700 px window, the card
  was 880 px with the Close/apply row at 829–906 px and `overflow: visible`. The
  backdrop is now a flex scroller and the card centres with `margin: auto`: it
  stays centred while it fits and the dialog scrolls when it does not (checked at
  380 px, where the scroll is 425 px and the actions land at 277–315 px).
- **chat (ui)**: the streaming reply re-parsed its whole markdown on every token.

- **chat (ui)**: collapsing the session rail squashed the transcript instead of
  widening it. The `≤1100px` breakpoint reserved `16rem` for the rail column
  unconditionally, but `.deck:not(.open)` hides the rail — so `main` landed in the
  sidebar's column and the `1fr` sat empty. Measured at 1000px: 256px wide before,
  full width after. The column is now reserved only while the rail is shown.
- **chat (ui)**: the ripple never animated. The rule lived in the component's
  scoped `<style>`, so `.rip` compiled to `.rip.svelte-<hash>` and a span created
  at run time could never match it — every press drew an invisible, unpainted
  element. The span and its motion are now built in `ripple()` and driven by
  `Element.animate`, ported from deepscrape's `RippleDirective`: radius to the
  furthest corner, 500 ms linear, `scale(0) → scale(1.5)` with the fill fading.
- **chat (ui)**: the tools dialog sat at the left edge with no scrim, because
  `#tools-modal` was missing from the one dialog rule `#modal` had — which also
  meant its click-outside handler could never fire (the container was not
  full-bleed, so a stray click landed on the page behind it).
- **chat (ui)**: the tools search field rendered as the browser's white input (no
  colour or fill was set) and popped in with no transition.
- **chat**: the menu offered `evals`, `prompts`, `references` and `workflows` as
  skills. They are folder names — `skills::list` names every `.md` after the
  folder holding it, and those folders hold reference chapters, so picking one
  resolved to an arbitrary file. A row now has to carry the frontmatter `name:`
  that already separates a skill from a reference chapter.


- **chat**: the context meter measured the wrong window. A session was created
  without `max_prompt_tokens`, so the runtime applied its own Copilot-sized 128k —
  measured on DeepSeek, a 1.0M-token model read `7% · 8.4k of 128k`, and infinite
  sessions would have compacted at an eighth of the size the model actually
  accepts. `spawn_live` now sets the budget from the model's own catalogue row,
  falling back to the figure the provider's docs publish, and leaves
  `--max-prompt-tokens` as the override for anything nobody publishes a window
  for. The rail still prints both numbers when they disagree, so the page never
  claims a window the session does not have.

- **chat**: `reasoning_effort` was only ever sent on a model switch, so the effort
  chosen in the dock did nothing until you happened to open the model dialog: a
  fresh session is created before the page can switch anything. The turn handler
  now applies it before the first turn (and whenever it changes), skipped while a
  turn runs so a queued message cannot retune the model mid-answer. `off` still
  sends nothing — the field's absence is the only way to ask for the model's own
  default.

- **chat**: the transcript drowned in its own telemetry. A turn emits a dozen
  lifecycle events (`pending_messages.modified`, `session.mcp_server_status_changed`,
  `model.call_start`, …) before the first token, and the page gave each one a row —
  thirteen disclosures between the question and the answer. They now collapse into
  a single `runtime · N events` row that keeps the last 200 lines in one
  disclosure, so nothing is dropped and nothing shouts.

- **chat**: long unbreakable tokens (a scraped tool name, a url) pushed the whole
  transcript into horizontal scroll. `overflow-wrap: anywhere` on prose, list items
  and inline code; verified on a real six-message thread, which also confirms the
  lazy markdown chunk renders real content.

- **chat**: your own turn is now a block with a tonal fill, the answer stays on the
  page — VS Code's own changelog records readers being unable to tell the two apart,
  and the same was true here. The negative margin keeps both on one left edge so the
  spine still lines up.

- **chat**: `--stream` never streamed. The delta handler looked for a `delta`
  field, but the runtime sends `deltaContent`, so every token was dropped and the
  answer appeared in one piece at the end. Verified against a live turn: 52
  `assistant.message_delta` events, each carrying `deltaContent`.
  `--serve` now turns streaming on by itself — the page paints deltas, so a server
  session without them shows nothing until the turn is over.

- **cli**: the `--serve` page is a harness, not a chat window: evidence column
  plus a **turn ledger** rail that keeps each turn's input/output tokens, tok/s,
  API seconds and cost after the transcript has scrolled them away.
- **cli**: the `--serve` page printed the assistant reply twice: the streamed
  bubble and the final `assistant.message` are one message, so the final one now
  replaces the bubble text instead of opening a second bubble.
- **cli**: `--serve` reports tokens the way the CLI does - a per-model-call line
  plus a closing block with input/output totals, request count, API seconds,
  tok/s and cost (n/a on BYOK turns). The page shows the same numbers in a
  stats rail, so what a turn cost is visible without scrolling.

- **cli**: `webrain chat --serve` on a port that is already taken said
  `Only one usage of each socket address … (oserror 10048)`, which names neither
  the port nor the cause. It now says `127.0.0.1:8787 is already in use — is
  another \`webrain chat --serve\` running? Stop it, or pick another port with
  \`--port N\``. The usual cause is a previous `--serve` whose terminal was
  closed without stopping the process.
- **cli**: `webrain help chat` now lists `--search` and `DEEPSEEK_API_KEY`. The
  flag worked but appeared in no help text, so the only provider search a user
  could discover was the one the chat guide mentioned.
- **install**: the POSIX installer claimed "add ~/.local/bin to your PATH" on
  Debian/Ubuntu, where `~/.profile` already does exactly that — it was reading
  the invoking shell's `PATH`, and `curl | bash` is not a login shell, so the
  directory it had just created was invisible. It now asks the login shell what
  `PATH` it gets and prints the accurate "already on PATH — run `webrain version`
  in a fresh shell" line, reserving the `export` command for directories that
  really are missing (naming the actual path, trailing-slash tolerant).
- **build**: `.gitattributes` pins `*.sh` to `text eol=lf`. A CRLF checkout
  committed from Windows would ship an installer that dies with
  `syntax error near unexpected token 'in'` the moment it is piped into `bash`.
- **cli**: `chat` no longer inherits this machine's Copilot install. The client
  starts in the SDK's `ClientMode::Empty` — the mode documented for "CLI-like
  ambient behaviour is unsafe" — which *requires* an explicit state directory
  (`WEBRAIN_CHAT_HOME`, default a scratch dir) instead of the implicit
  `~/.copilot`, keeps the OS keychain out of the runtime, and turns off optional
  features unless asked for. Before, a real turn loaded ~20 unrelated MCP servers
  (`toolDefinitionsTokens: 137019` against `tokenLimit: 128000`) and died with
  `compaction_static_context_blocked` before reaching the provider;
  `enable_config_discovery = false` alone did not stop it.
- **cli**: `chat` builds its `available_tools` filter with the SDK's `ToolSet`
  (`mcp:webrain-<tool>`), validates each name at construction, and disables the
  runtime's memory feature and session telemetry for a one-shot turn.
- **cli**: `chat` explains a rejected prompt instead of echoing the SDK's
  catch-all. Both real causes are quotas, not the context window — a ~8.4k
  tool-schema prompt against a per-minute input cap, or a reserved output budget
  above the account balance — and the message now says which knob to turn and to
  re-run with `WEBRAIN_CHAT_DEBUG=1`.
- **cli**: the `chat` permission gate also denies permission categories the SDK
  does not model instead of approving them by omission.

### Performance

- **chat**: `--serve` now turns on the SDK's infinite sessions. A one-shot command
  should not leave session state behind, but a long browser conversation hitting
  the context limit mid-answer is exactly the failure that switch exists to
  prevent; compaction arrives as `session.compaction_*`, which the page already
  reports in its `runtime` row.

- **chat**: `marked` + DOMPurify moved out of the entry bundle into a lazy chunk
  (`chunk-markdown.js`, imported on idle and awaited before the first render,
  with plain-text fallback). `chat.js` drops from 166 KB to 88 KB, so first paint
  parses half the script; the server does not compress (loopback, one client), so
  the raw number is the honest one and Vite's gzip figure (57 → 31 KB) only
  applies if a proxy is in front. The new `GET /chunk-markdown.js`
  serves the chunk from the binary; names are deterministic because every asset is
  embedded by name. CSS stays one file deliberately: 37 KB raw, 6 KB gzipped if
  compressed, and splitting it would cost an extra request per chunk from
  localhost.

## [0.16.2] - 2026-11-03

> OCI image labels and container metadata in release builds.

### Added

- **build**: OCI image labels (`org.opencontainers.image.title/description/source/
  licenses/version`). ghcr renders `…description` as the package description, so
  every published version read "No description provided" (0.11.0 → 0.15.3).
  `engine-image.yml` passes the release tag as `VERSION` for the `version` label.
- **mcp**: `observe what="assets"` — one pass over the page returning every link
  (`internal` / `external` grouped by hostname, plus `other_schemes` counts for
  `mailto:`/`tel:`/`ftp:`, each with file kind), every image (`<img>`, `srcset`,
  lazy `data-src`, `<picture>`, icons/`og:image`, **and CSS `background-image`**),
  and every video source (`<video>`/`<source>`/`poster`, known embeds, direct
  `.mp4`/`.m3u8` links, HLS/DASH requests). `only=links|images|videos` narrows it;
  `max` caps each array. Companion `webrain_batch op:"assets"` does the same across
  `urls[]` (per-array cap defaults to 20, counts plus a sample).
- **skills**: new `monitoring` skill — the self-contained `webrain_eval` tick
  (≤25 s, samples + distinct count), the agent-driven repeat-and-diff loop,
  external cron for slower intervals, re-pinning the target every tick, and the
  gaps it must not paper over (no scheduler, no history, `watch` is video-only,
  eval answers on the wrong target, `batch` can report `ok` with `ok:0`).
  Measured on 20 live sites: 20/20 pages, 35.9 s at concurrency 4.

- **mcp**: `webrain_pdf op=extract` now reports, per document, which pages the
  text layer cannot deliver: `layout.pages_with_captions`,
  `layout.pages_with_raster_images` and `layout.pages_needing_vision`. Figures
  drawn as **vector art** appear in no raster and in no caption-free text, so the
  caller previously had to guess which pages to render; measured on a 9-page
  report, 6 pages flagged (1 has the only raster, page 7 has 0 chars of text and
  its appendix/Figure 2 caption exist only as pixels).
- **mcp**: `webrain_pdf op=render` takes `dir` and writes the page PNGs there
  (`p001.png`, or `p001_t0x0.png` with `tile_size`), returning `path` instead of
  `image_b64`. A 9-page 150-dpi render was **15 MB of base64** in the reply — the
  whole context budget for one document; with `dir` the same render answers in
  ~500 bytes and the paths feed `webrain_vision{op:"ask", images:[...]}` directly.
- **mcp**: `observe{what:pixel}` takes `tiles_dir` and writes the PNGs there,
  returning paths instead of `png_b64`; `webrain_vision{op:"ask"}` takes
  `images:[paths]` and reads them from disk. A 2-tile page reply drops from
  ~1.87 MB of base64 to 226 bytes with no accuracy change (measured on HN), and
  vision needs no second capture. Tiles are cropped from **one** page raster
  instead of one `Page.captureScreenshot` per tile.
- **core**: the vision `ask` chain is now a **table**, not four hardcoded
  `if let` blocks: `VISION_PROVIDERS` lists every OpenAI-compatible hop in
  priority order — OpenRouter → OpenAI → **Anthropic/Claude** → **Gemini** →
  Fireworks → **DashScope/Qwen** → Groq → bundled local Qwen3-VL-2B. Anthropic
  and Gemini are reached through their OpenAI-compatibility endpoints, so they
  need no second request builder, and the vendor spellings (`CLAUDE_API_KEY`,
  `GOOGLE_API_KEY`, `QWEN_API_KEY`) are accepted as aliases. Adding a provider is
  one row; `vision_targets()` reads the env, `vision_targets_from()` stays pure
  for tests. Endpoints live-checked without a key (anthropic 401, gemini 400,
  dashscope 401 — they exist and reject the request, not 404).
- **build**: every release target now builds with `--features pdfium`, and the CLI
  fetches the library it binds at runtime: `webrain install pdfium` downloads the
  bblanchon/pdfium-binaries build for this OS/arch into the webrain engine cache
  (`pdfium-linux-x64`, `-linux-arm64`, `-mac-x64`, `-mac-arm64`, `-win-x64`,
  `-win-arm64`), and `op=render` looks there first, then beside the executable,
  before falling back to the system loader. So `op=render` works on a released
  binary with no `PATH` edit and no source build. musl is the documented
  exception: the published library is glibc-linked, so Alpine keeps
  `op=extract` / `op=images`. CI lints the workspace *with* the feature so it
  cannot rot out of the release matrix again.
- **skills**: new `page-tiles` skill — text-before-pixels decision rule, the
  `navigate` → `observe{what:pixel, tiles_dir}` → `vision{images}` recipe, tile
  geometry, and the prompt shapes a small VLM needs.

### Fixed
- **cli**: `webrain upgrade` on a build newer than the last tag **silently
  downgraded** it — `self_update` downloaded `releases/latest` with no version
  comparison, so a 0.16.2 build was replaced by the 0.15.3 release. It now reads
  the newest tag off the `/releases/latest` redirect and refuses when the running
  build is equal or newer ("already up to date"), with `--force` to reinstall on
  purpose. Homebrew/Scoop installs still delegate to the package manager, which
  is what always happened on those.
- **core**: `webrain_pdf op=extract` returned a **16.8 MB** reply for a 4 MB paper.
  Fixing the image walker made `extract` inline every figure as base64, so a
  nine-page report with 29 figures carried all of them in the tool result. The
  extract now keeps only the inventory (`page`, `index`, `width`, `height`) —
  the bytes belong to `op=images dir:…`. Reply back to 100 KB.
- **core**: `webrain_pdf op=images` reported **0 images** for any PDF whose figures are
  embedded *pages*. An included page arrives as a `/Subtype /Form` XObject and keeps its
  images in its own `/Resources`; the walker only visited the page's direct XObjects.
  arXiv 2206.01062: 0 → **29** images (8 of them Figure 4's panels, 6 Figure 6's, both
  1025×1025), with a depth-capped stack so a nested form cannot loop. `op=images` also
  takes `dir` and writes `img_pNNN_III.png` at native size — 29 figures inline were
  ~20 MB of base64.
- **core**: the vision failover reported only the **last** provider error, so a run whose
  real faults were "OpenRouter out of credits" **and** "Groq never had that model" **and**
  "no local model installed" surfaced as one misleading `model 404`. Every failure is
  now listed with its endpoint, and an empty target list says which key or installer is
  missing. Groq's hop also pointed at `qwen/qwen3.6-27b`, which Groq does not host — its
  catalog has `qwen/qwen3.8-27b`, so that hop was dead on every call.
- **mcp**: `webrain_stats` on Windows/macOS returned five `null`s behind
  `available:false`, which reads like a broken tool. It now says why (no `/proc`, host
  stats are Linux-only) and names the platform.
- **core**: `layout.pages_with_captions` / `pages_needing_vision` were **0-based**
  while their siblings `pages_with_tables` / `pages_with_columns` and
  `pages_with_raster_images` are 1-based. Mixed origins also un-filtered the
  caption test: a captioned page that *does* carry a raster was still reported as
  needing vision, because the two lists were compared across different numbering.
  All five per-page lists are now 1-based.
- **core**: `webrain_pdf op=extract` returned **zero embedded images** for every
  real PDF. `/Resources` and `/XObject` are indirect references (`/Resources 100
  0 R`), and the unresolved lookup matched nothing on any page; a single-element
  `/Filter [ /FlateDecode ]` array was also unreadable by `as_name()`. Raw samples
  are now decoded by their count instead of by a `/ColorSpace` name, which is
  normally an `/ICCBased` reference. Verified on arXiv 1706.03762: 0 → 3 images.
  The other four test papers hold no raster images at all (vector-only `Form`
  figures), so they correctly stay at 0 — use `op=render` for those.
- **docs**: the tool count said 17 everywhere; the server advertises **18**
  (`webrain_stats` was never documented). Corrected in the README, ARCHITECTURE,
  `webrain-guide`/`webrain-mcp` headers, the whole docs site (incl. the terminal
  mocks and hero SVGs), the `webrain_guide` tool text, and the GitHub repo
  description. Batch ops now also list `markdown`, `pdf` and `assets`.
- **mcp**: `observe what="images"` runs the asset scanner, so it now returns
  `srcset`/lazy/picture sources and CSS background art — the images a page is
  mostly made of — instead of only `document.images`.
- **mcp**: asset link counts are deduped before the array cap. Counting inside the
  cap guard made every page report exactly the limit (measured: 14 of 20 sites
  "had" exactly 6 internal links).
- **mcp**: asset embed detection compares **hostname suffixes**. A substring test
  matched Google's signin URL (`…continue=…youtube.com…`), so a logged-out YouTube
  watch page reported an embed that was a login redirect.
- **ci**: the image workflow pushes `…:latest` when — and only when — the built
  version is the newest release. ghcr previously carried bare versions only
  (`0.11.0`, `0.12.1`), so `docker pull webrain:latest` had no defined meaning.
- **build**: `webrain-cli` forwards the `pdfium` feature to `webrain-mcp`.
  `webrain-mcp/src/lib.rs` gates the `pdf_render` arm on *its own* feature, so
  `cargo build -p webrain-cli --features pdfium` used to fail with "package
  `webrain-cli` does not contain this feature" — `op:"render"` (PNG tiles for
  vision) was unreachable in every shipped binary. Verified: 5 arXiv PDFs
  rendered at 110 dpi with `pdfium.dll` on `PATH`.

## [0.15.3] - 2026-11-03

> `webrain_pdf` accepts http(s) URLs plus PDF extraction fixes.

### Added

- **core**: `webrain_pdf` accepts an `http(s)` URL anywhere it took a file path
  (`path`, `paths[]`, `images`, `render`). The link is fetched once into a temp
  `.pdf` that is removed on every exit path, so "extract this PDF" no longer
  needs a manual `webrain_download` (plus rename) first.
- **mcp**: `webrain_batch` gained `op: "pdf"` — the same browserless
  download+extract engine as `webrain_pdf op=extract`, concurrent across
  `urls[]` and preserving input order. PDF extraction needs no CDP tab, so this
  path serves before any browser connect; previously every batch op drove a tab
  and a PDF URL returned empty text (Chrome's viewer has no DOM).
- **skills**: new `pdf-extraction` skill — single/batch/URL extraction, table and
  figure handling, when to escalate from text to `render` + vision.

- **mcp**: `interact` `action=click` accepts a `selector`. It resolves through
  CDP (`DOM.getDocument({pierce: true})` → per-shadow-root query) instead of page
  JS, so it is the one path that can click a widget inside a **closed** shadow
  root — a node page JS cannot even see, and therefore one no `index` can name.
- **core**: `CdpBackend::click_css` — trusted click (pierced resolve →
  `getContentQuads` → trusted click at the element centre).

### Fixed
- **core**: `observe what=a11y` now prints a css path for nodes inside shadow
  roots (open and closed). Their path is root-scoped (`button:nth-of-type(2)`)
  because an absolute path cannot cross a shadow boundary; light-DOM paths are
  unchanged.
- **core**: selector → nodeId resolution (`click`, upload, serp consent) falls
  back to the pierced tree, so a selector that only matches inside a shadow root
  resolves instead of returning "not found". One shared resolver replaced three
  copies of `getDocument(depth 0)` + `querySelector`.
- **cli**: `serp` attaches the browser for the HTTP-first engines
  (duckduckgo/yandex/yahoo/baidu) when `--http` is not set. Previously only
  google/brave/bing ever built a backend, so `--engine yandex` printed "pure
  HTTP — no browser launched" and the SmartCaptcha retry in `serp_search` could
  never fire from the CLI — the call fell straight through to bing's results.
  `--http` still means no browser at all, and no engine is guest-launched here.
- **build**: the container image has been failing to build since `skills/`
  became `include_str!`-embedded (`webrain-core/src/skills.rs`), so no `ghcr`
  image was published for 0.14.0 or 0.14.5 — `0.12.1` was the last one that
  ever existed. The build stage now copies `skills`, and `.dockerignore` no
  longer excludes it; `0.15.3` is the first tag whose tree builds an image.
- **cli**: `webrain mcp` no longer aborts with `thread 'main' has overflowed its
  stack` on the first `navigate` / `tab new` on Windows. The server (stdio and
  HTTP) now runs on a thread with a 16 MB stack instead of the 1 MB the OS gives
  the main thread, which could not hold an attach + full DOM JSON round trip.

## [0.14.5] - 2026-11-02

> Timezone/locale coherence and browser fixes.

### Added

- **core**: `WEBRAIN_TZ` / `WEBRAIN_LOCALE` are applied as CDP
  `Emulation.setTimezoneOverride` / `setLocaleOverride` on every attached tab,
  before page scripts run. Chrome otherwise reports the **host's** timezone and
  locale, so a foreign proxy exit had the page telling two conflicting stories —
  the incoherence camoufox's `coherence.py` rejects (its `geoip=True` equivalent).
  Geolocation stays unset: without coordinates it would be a third lie.
- **core**: the trusted-pointer path is seeded per call instead of fixed —
  randomised start offset, 12–22 steps, quadratic/cubic easing, ±3–6px jitter and
  6–18ms cadence. The previous constant trace (start −180/−70, 16 steps, 10ms
  cadence) was identical in every profile, and camoufox treats a repeating cursor
  path as a behavioural fingerprint in its own right. The final move now lands
  exactly on the target, so the following `mousePressed` has no 2–3px jump.

### Fixed
- **ci**: the Scoop manifest bumped by the release workflow now declares `bin`
  per architecture (`webrain-windows-x86_64.exe` / `-aarch64.exe`). One
  top-level entry naming `webrain-windows.exe` shimmed nothing on either arch —
  `scoop install` ended with *Can't shim 'webrain-windows.exe': File doesn't
  exist*, and `autoupdate` pointed at the same non-existent name.
- **mcp**: `webrain_pdf` no longer advertises `op=render` as always available —
  the tool description caveats it as `--features pdfium`, and the default build's
  error now names what a release-binary user *can* do (`op=extract`, or
  `observe what=screenshot` in Chrome) instead of telling them to rebuild. One
  pdfium download URL across the repo (the crate comment disagreed with the
  error text).
- **docs**: troubleshooting gains the three install-time symptoms that cost real
  time — *Hash check failed* from a verified-good download, the pdfium-gated
  `op=render` with its working alternatives, and an older manual binary
  shadowing a package-managed one. Installation marks pdfium as source-build
  only, the tool reference states it in the `op=render` entry, and the 0.14.0
  bucket hash typo is corrected in place.

## [0.14.0] - 2026-11-02

> Per-platform and per-architecture release binaries plus installers.

### Added

- **dist**: a release binary per platform **and architecture**, and installers that
  pick it. The matrix was three native builds named `webrain-linux` /
  `webrain-macos` / `webrain-windows.exe`, so `webrain-macos` was whatever
  `macos-latest` happened to be — arm64 — while `install.sh` **refused arm64 and
  accepted x86_64**, i.e. it took the one architecture that binary cannot run on
  and rejected the one it can. Assets are now
  `webrain-{linux,macos}-{x86_64,aarch64}`, `webrain-linux-{x86_64,aarch64}-musl`
  (static: Alpine and any glibc older than the runner's) and
  `webrain-windows-{x86_64,aarch64}.exe`, built from a target-triple matrix.
  arm64 Linux and arm64 musl run **natively on GitHub's arm64 runner** — the
  cross build needed `libc6-dev-arm64-cross` on top of `gcc-aarch64-linux-gnu`
  (ring compiles C and otherwise fell through to the host headers) and musl-gcc
  has no aarch64 variant at all. musl x86_64 links with `musl-tools`, and the
  Intel macOS build is cross-built from the arm64 runner, which Apple's linker
  supports and which stops depending on the retiring Intel runner image.
  `install.sh` maps `uname -s`/`uname -m`
  (with `getconf GNU_LIBC_VERSION` deciding musl), `install.ps1` maps
  `PROCESSOR_ARCHITECTURE` (falling back to `PROCESSOR_ARCHITEW6432` under 32-bit
  PowerShell), and `webrain self-update` uses the same names via a new
  `release_asset(os, arch, musl)` with a unit test pinning all eight. An
  unpublished combination now fails with "build from source" instead of
  downloading a binary for a different architecture.
- **dist**: `checksums.txt` is generated with `sha256sum *` instead of three
  hardcoded filenames, so adding a target to the matrix cannot ship a binary with
  no checksum — which every installer treats as "skip verification".
- **dist**: the Scoop manifest bump now also writes the `arm64` architecture entry
  (it only had `64bit`), pointing at `webrain-windows-aarch64.exe`.
- **docs**: a `Skills` section in the README: `webrain install skills` (offline
  bundle), `skills` / `skills add` / `skills rm`, where files land
  (`WEBRAIN_SKILLS_DIR`, default `<engine cache>/skills`), how the agent reads
  them (`webrain_guide` topics `skills` and `skill:<name>`), and the third-party
  route (`npx skills add` writes `.agents/skills/`, which webrain reads only when
  pointed at it). The `WEBRAIN_SKILLS_DIR` env row said `unset (off)`, though the
  directory has a default and is filled on install.
- **skills**: the shipped umbrella skill named extractors that no longer exist
  (`extract_json`, `table`, `spider`) in the frontmatter the agent reads first, and
  two live tools — `webrain_pdf` (PDF → text + tables, no browser) and
  `webrain_stats` (is the page heavy, or is the machine out of memory?) — were not
  named by *any* file in the bundle. It also wrote `extract(...)` / `crawl(...)` as
  if those were tool names; the shorthand is now declared once and the guide is the
  stated fallback. `webrain install skills` still reports zero unknown `webrain_*`
  names, and now there is a documented path for both tools.

### Changed

- **build**: workspace `rust-version` 1.85 → **1.88**, forced by the fix above —
  every `zip` release that closes the critical advisory declares 1.88. The
  `clippy::collapsible_if` sites stay nested and are allowed once per crate
  root: collapsing 65 of them into let-chains is a mechanical cleanup, not part
  of a security fix. README badge, CONTRIBUTING and `docs/contributing.mdx`
  follow.
- **deps**: `tokio-tungstenite` 0.24 → **0.30** (the CDP WebSocket transport),
  `scraper` 0.24 → **0.27**, `pdf-inspector` 1.14.1 → **1.25.2**, `ureq` 3.3.0 →
  **3.4.2**, `aes-gcm` 0.11.0 → **0.11.1**. One line of code changed:
  `tungstenite` ≥ 0.26 stores text frames as `Utf8Bytes`, so
  `Message::Text(text)` became `Message::Text(text.into())`. The 114 workspace
  lib tests are unchanged.
- **ci**: `Swatinem/rust-cache` 2.9.3, `softprops/action-gh-release` 3.0.3 and
  Docker's `build-push-action` 7.4.0 / `login-action` 4.7.0 /
  `setup-buildx-action` 4.4.1 — the five outstanding Dependabot PRs, applied on
  top of the release-workflow rewrite so they would not have to rebase over it.
- **docs**: `ARCHITECTURE.md` was a scaffold from August kept as "superseded
  history", so the file GitHub shows first described 11 MCP tools, two *planned*
  backends, a `webrain-python` crate, and `session.rs` / `stealth.rs` modules that
  do not exist — and claimed the tool "bypasses Cloudflare and bot detection",
  which `AGENTS.md` forbids documenting. Replaced with the map: three crates and
  what each owns, the real `webrain-core/src` file table, the tool groups with
  `map_surface` in between, the per-call flow, engine selection and the skills
  layout — delegating rationale to `docs/ARCHITECTURE.md`.
- **skills**: `.github/skills/` carried copies of four product skills, so a rename
  had to be made twice. One copy had already drifted: `credentials` still named
  `webrain_profiles` and `webrain_login`, folded into `webrain_session` releases
  ago, which sends an agent to tools that do not exist. Removed the four copies and
  documented the split in `.github/skills/README.md`: `skills/webrain/**` is the
  only place a product skill is edited, because it is what `include_str!` compiles
  and `webrain install skills` ships; `.github/skills/` is for skills that serve
  this repository.

- **docs**: `AGENTS.md` and `ARCHITECTURE.md` named `map_surface` routing targets as
  if they were MCP tools — `webrain_a11y`, `webrain_spider`, `webrain_extract_json`,
  `webrain_autoschema`, `webrain_cookies`, `webrain_setcookies`. None of them is in
  `list_tools()`, so an agent following the file asks for a tool that does not exist.
  Both now name the real entry points and selectors (`observe(what=a11y)`,
  `crawl(mode=spider)`, `extract(mode=json|autoschema)`, `session(op=cookies|setcookies)`).

### Fixed
- **skills**: `WEBRAIN_SKILLS_DIR` was printed by `webrain install skills` as "pin the
  dir" and listed in `--help`, but `skills::dir()` never read it — only
  `WEBRAIN_BROWSERS_DIR` moved the tree, so following the printed instruction changed
  nothing and a skill tree shared with another tool (`.agents/skills`, a container
  mount) could not be pointed at. `dir()` now honours it (an empty value means unset),
  with a unit test.
- **dist**: `install.sh` sent Windows users to a `scoop bucket add` command that
  needs a manual step; it now points at `install.ps1`.

### Security

- **deps**: `zip` 7.2.0 → **9.2.2**, closing five advisories against the engine
  archive extractor in `install.rs` (Chrome for Testing, whisper, llama-server):
  critical GHSA-m665-v7pm-7grj (parser differential / security-control bypass),
  high GHSA-hjqx-j4rw-g7xv (**arbitrary file write outside the extraction
  directory**), high GHSA-q7v9-x93c-xqv3 (unbounded symlink target), high
  GHSA-9hj8-73fh-9963 (legacy Shrink/Reduce/Implode decoder DoS) and medium
  GHSA-8hxf-qr8p-62x4 (AES-entry HMAC bypass). Only `by_index` / `name()` /
  `is_dir()` / `unix_mode()` are used; `name()` now returns a `Result`, so the
  zip-slip guard takes `?`. The guard itself — absolute paths, `..`, drive
  prefixes — is unchanged and stays the last line of defence.
- **deps**: `rustls` 0.23.43 → 0.23.46 (reached through `tokio-tungstenite`'s
  `rustls-tls-webpki-roots`), closing GHSA-2mjx-qc3c-rqvc (TLS 1.3 handshake
  messages incorrectly accepted), GHSA-h2v8-394m-p7vv (brotli certificate
  decompression allocation), GHSA-c8m5-c952-6cm4 (session `Debug` formatting
  exposes the TLS master secret) and GHSA-w44r-93j7-qv28 (an unauthenticated
  `ServerHello` poisons the per-connection).

## [0.13.0] - 2026-11-02

> Bundled operator skills install via `webrain install skills`.

### Added

- **cli**: `webrain install skills` writes the bundled operator skills
  (`skills/webrain/**`: the umbrella skill, `web-research`,
  `product-market-research`, `auth-media-vision`, `credentials`, plus their
  `references/` and `workflows/` chapters) into `<engine cache>/skills` — offline,
  because the files are compiled into the binary with `include_str!`, so an
  install cannot drift from the tool surface that serves it. No `--force` keeps
  any skill you edited.
- **cli**: `webrain skills add <https://…/SKILL.md | path/to/SKILL.md>` installs a
  single skill from anywhere, and `webrain skills rm <name>` removes one. The
  frontmatter `name:` is authoritative and required: it is the key
  `webrain_guide(topic="skill:<name>")` looks up, so a file without one is
  refused at install instead of sitting there looking installed, and anything
  over 64 KiB is refused because the reader caps at 64 KiB and would truncate it.
  `webrain skills` lists what is installed.
- **cli**: install warns when a skill names a `webrain_*` tool this build does
  not expose — a skill naming a removed tool reads correct and sends every agent
  to a tool that is not there.

- **mcp**: `webrain_session{op:"open", proxy}` routes a session through a proxy by
  creating a Chrome **browser context** carrying `proxyServer`, then attaching its
  first tab as the session's only tab. That is the only way to change a *live*
  browser's egress: `--proxy-server` is fixed for the Chrome process, so
  re-opening the same `session_id` with a different `proxy` disposes the old
  context and builds a new one — the tab is replaced, the process is not. Every
  browser tool routed to that session inherits the exit. Real Chrome only:
  obscura and lightpanda have no per-context proxy (lightpanda allows a single
  browser context), and `open` now fails with `engine has no per-context proxy`
  instead of reporting egress it does not have. `keep_identity:true` copies the
  previous session's **cookies** into the new context first (best-effort:
  localStorage, IndexedDB and service workers do not follow, so an SPA that keeps
  its token in storage still looks logged out). `webrain_session{op:"list"}` now
  reports `proxied`.
- **mcp**: `proxy` on `webrain_download`, for both engines — the HTTP path uses the
  pooled per-proxy agent (a malformed proxy fails that file rather than falling
  back to a direct download) and `yt-dlp` gets `--proxy`. Caller-supplied
  `args:["--proxy",…]` still wins, because ours is pushed first.
- **mcp**: `proxy` on `webrain_crawl{mode:"sitemap"|"validate"}` — both are pure
  HTTP (`sitemap_urls`, `validate_urls`), so the exit applies per request and the
  whole sitemap walk reuses one per-proxy agent. `spider` and `scan` drive a
  browser and keep their exit at launch or on the session context; the schema
  says so, so the argument is not offered where it cannot apply. A malformed
  proxy on `validate` now reports `error` per URL instead of marking every URL
  dead, which is the difference between "bad proxy" and "site is down".
- **mcp**: `webrain_batch{op:"autoschema"}` — selector discovery **across** URLs.
  `op=extract` needs a `base_selector`, so this is the step that produces one; it
  was previously one call per URL (`webrain_extract{mode:"autoschema"}`). The
  in-page expression is now one shared `autoschema_js(min)` used by both, so the
  batch answer cannot drift from the single-page one. `min_occurrences` defaults
  to 3 and the work runs through the existing `batch_eval` tab pool.
- **mcp**: `proxy` on `webrain_scrape`, covering all three of its HTTP forms — the
  plain fetch, the `base_selector` full-body extract, and `autoschema`. It is the
  no-browser fetch path, so a per-request exit applies to every branch; the
  shared-helpers `http_get_full` / `http_fetch_extract` / `http_fetch_autoschema`
  now take the exit through the same per-proxy agent pool as serp.
- **mcp**: `proxy` on `webrain_search`, which returns before any CDP connect and
  fetches over HTTP, so a per-request exit genuinely applies. Unset falls back to
  `WEBRAIN_PROXIES`, the same rule `webrain_serp` follows.
- **core**: `launch_chrome` takes an optional proxy and forwards it to the flag
  builder that already baked `--proxy-server`, and `download_files` /
  `download_ytdlp` take one too. The launch-time exit covers **every** browser
  tool on that endpoint, and — because the identity lives in the profile
  directory on disk — relaunching with the same `<service>/<profile>` and a new
  proxy keeps the session signed in. That is the recommended reproxy path.
- **cli**: `webrain launch <service> <profile> [url] --proxy URL` exposes the same
  launch-time exit without the MCP surface.

### Changed

- **mcp**: `webrain_guide` skill lookup now walks the skills directory
  recursively and keys on the frontmatter `name:` (falling back to the parent
  folder of a `SKILL.md`, then to the stem at the top level), so a nested bundle
  is addressable. `WEBRAIN_SKILLS_DIR` still overrides; unset now means
  `<engine cache>/skills` rather than "feature off", which serves nothing until
  something is installed.


- **mcp**: the embedded `AGENT_GUIDE` (served by `webrain_guide`) and
  `skills/webrain` now document the two facts an operator previously had to read
  the Rust source to learn: (1) cookie transfer moves **login state, not bot
  clearance** — `cf_clearance`/DataDome/`_abck` are TLS-fingerprint-bound, so
  lightpanda and obscura stay on the challenge page even with a byte-identical UA
  and the full jar (verified on a large marketplace: 46 s wait, 12/12 pages only in the
  Chrome that minted the cookie); (2) **engine identity** — obscura
  `--storage-dir` is a real profile (persists cookies across restarts, lifts
  per-connection jar isolation), obscura `--user-agent`, lightpanda
  `--cookie`/`--cookie-jar`, and that `webrain obscura` passes only `--stealth`,
  so the binary must be launched directly for those flags.

### Fixed
- **mcp**: `filter_extension` on `webrain_download` was **ignored on the MCP path**.
  The `handle_rpc` no-browser short-circuit returns before the dispatcher, and only
  the dispatcher narrowed the URL list, so a caller asking for `.pdf` got every type
  downloaded. The short-circuit now filters first and errors with the same
  "no URLs match extension" message the dispatcher uses — the same shape as the
  earlier `engine:"ytdlp"` bug in that same block.
- **mcp**: `session_id` is now declared on all eleven page/browser tools
  (`navigate`, `observe`, `interact`, `eval`, `eval_in_frame`, `extract`,
  `vision`, `pdf`, `crawl`, `search`, `serp`). The router always honoured it, but
  an undeclared parameter is one no client ever sends, so
  `webrain_session{op:"open", cdp_url}` was write-only for everything except
  `batch` and `session` itself. HTTP-only tools still do not advertise it.
- **mcp**: `webrain_serp` guest-launched its fallback Chrome on a hardcoded
  `9222` no matter which endpoint the call named — so a session or `cdp_url`
  pointing anywhere else failed with `port 9222 already has a CDP endpoint`. It
  now launches on the caller's port, and refuses to guest-launch at all for a
  non-loopback endpoint it cannot start.
- **mcp**: consecutive `webrain_serp` calls on two different endpoints shared one
  guest profile, and Chrome hands a second launch off to the running instance and
  exits 0 without opening CDP. Non-default endpoints now get their own profile
  (`serp/google-9227`); `9222` keeps `serp/google` so warm sessions stay warm.
- **engines**: a batch worker that cannot get a tab reported "no tab available"
  for every URL, which reads like a dead browser. The real error is now carried
  into the per-URL message — a guest-mode Chrome attaches fine and then refuses
  `Target.createTarget` (`-32000 Failed to open a new tab`), which is the
  difference between "start a browser" and "point this at a browser that allows
  tabs".
- **media**: `webrain watch` reported `transcript_source: "none"` for every video
  after a non-default `install whisper --model X`. `default_whisper_model()` was
  hardcoded to `ggml-small.en.bin` while the installer writes `ggml-<model>.bin`,
  so the lookup pointed at a file that did not exist and the failure was swallowed
  as "no transcript". It now prefers `small.en` when present and otherwise uses
  whichever `ggml-*.bin` is on disk, multilingual before English-only (`.en`
  models cannot transcribe non-English audio at all).

## [0.12.1] - 2026-10-29

> Vision model install allowlist and related fixes.

### Added

- **vision**: `install vision --model <id>` is now an allowlist, not a free-form
  name — `qwen3-vl-2b` (legacy default), `qwen3-vl-2b-q6k`, and the four
  `qwen35-9b-q{4km,5km,6k,q8}` quants of
  `Jackrong/Qwen3.5-9B-DeepSeek-V4-Flash-GGUF`. Each entry carries its own
  mmproj (`mmproj-F16.gguf` / `mmproj.gguf` — the 922 MB vision file), and an
  unknown id prints the choices with download size + RAM/VRAM instead of
  fetching an arbitrary repo. Models live in `vision/<id>/`; `vision_local()`
  resolves `WEBRAIN_VISION_MODEL` → default id → any installed → the legacy flat
  layout, so an existing single-model install keeps working untouched.
  `--model-update` re-checks the files against Hugging Face (`download_to_file`
  now re-downloads when the upstream size changed, instead of trusting a stale
  `.ok`). New `webrain uninstall vision --model <id>` / `--all`.
- **vision**: GPU offload for the local Qwen3-VL. `llama-server` was spawned with
  no `-ngl`, so it ran CPU-only even on a machine with a GPU. It now passes
  `-ngl 99` when a GPU backend library (`ggml-cuda` / `-vulkan` / `-hip` /
  `-sycl` / `-metal`) sits **beside the llama-server binary** — a capability
  check on the build, not a probe of the machine, because `-ngl` on a CPU-only
  build is silently ignored and a machine probe would promise an offload that
  never happens. `WEBRAIN_VISION_GPU=0` forces CPU, `=1` forces the flag;
  `WEBRAIN_LLAMA_SERVER` points at a different binary (e.g. a CUDA build).
  GPU buys speed on the 2B, not accuracy.
- **observe/screenshot**: the capture now comes back as a real MCP **`image`
  content block** beside the JSON, not a base64 string inside a text block. An
  MCP client can only *display* a picture that arrives as `{type:"image"}`; the
  old reply made the caller decode a megabyte of base64, write a file and view
  it, and billed all of it as text tokens. `webrain_screenshot` keeps
  `screenshot_b64` for clients that want the raw bytes, but it is lifted out of
  the text at the serialization choke point (`hoist_screenshot`), so the JSON
  half stays readable and the token count stops counting pixels.
- **observe/screenshot**: `format` (`png` | `jpeg` | `webp` | `avif`) and
  `quality` (1-100). Chrome's `Page.captureScreenshot` encodes png/jpeg/webp
  itself — a parameter, not a dependency or a second pass — and each file's
  magic bytes confirm the container (`89 50 4E 47`, `FF D8 FF E0 …JFIF`,
  `RIFF….WEBP`). **avif** is the exception: CDP has no AVIF encoder, so it is
  captured as png and converted in-process by `ravif`/rav1e (pure Rust, no
  system libavif; `default-features = false` drops `asm`, which would otherwise
  require NASM on the build machine). Verified end-to-end:
  `00 00 00 18 66 74 79 70 61 76 69 66` = `ftypavif`.
  Measured, same viewport, two very different pages:

  | page | webp q80 | jpeg q80 | avif q80 | png |
  |---|---|---|---|---|
  | example.com (flat text) | **34,618** | 53,458 | — | 45,900 |
  | Wikipedia Dog (text + photos) | **137,930** | 185,196 | 198,206 | 256,716 |

  Two things that table teaches: **jpeg is bigger than png on a flat page**
  (DCT pays a per-8x8-block floor even for solid white, while deflate sees runs
  of identical pixels), and **avif at speed 6 is not smaller than webp** — its
  advantage needs speed 2-4, i.e. seconds per frame. The extension, `mime` and
  written path follow the bytes actually returned, and `requested_format`
  exposes an ignored request.
- **interact**: `hold` action — a trusted press-and-hold at `(x, y)` for `ms`
  milliseconds, then release, for "Press & Hold to confirm you are a human"
  widgets (PerimeterX/HUMAN, `captcha.px-cdn.net`). A click or a drag never
  registered: those widgets only fire after a multi-second mousedown. Default
  hold is 6 s; the caller sets any duration (`ms`).
- **interact drag**: `ms` sets how long the handle is held **before** the
  movement starts, so a slider can be grabbed and a press-and-hold can be
  satisfied by a zero-length drag (`x1==x2`, `y1==y2`).
- **interact press**: keyboard shortcuts. `key` accepts a combo
  (`ctrl+a`, `shift+Tab`, `meta+v`, `alt+ArrowLeft`) and the modifier bitmask is
  sent on both keyDown and keyUp, with a real `code` (`KeyA`) so accelerators
  bind. More keys: ArrowLeft/Right, Delete, Home, End, PageUp/PageDown, Insert.
  Verified live: `ctrl+a` arrives as `keydown key=a ctrlKey=true`.
- **interact type**: `ms` types through real per-key `Input.dispatchKeyEvent`
  (`type_text_delayed` already existed in the backend but was unreachable from
  the tool). Verified: 6 chars → 6 keydowns, where `Input.insertText` produced 0.
- **interact scroll**: optional `x`, `y`, `delta` wheel the element **under that
  point** instead of the window — the only way to move a captcha modal or an
  inner panel. Verified: wheel at (100,100) scrolled the div there to 300 and
  left `window.scrollY` at 0.

### Changed

- **interact drag**: replaced the 10-step straight-line teleport with an
  eased-in-out, slightly-arced path (28 steps) plus a settle on the handle and
  on the drop target — even steps read as synthetic to slider captchas.
- **cli help**: `webrain --help` printed 12 of the ~40 environment variables the
  binary reads, so anything documented only in
  `docs/reference/environment.mdx` — including the new `WEBRAIN_VISION_MODEL`,
  `WEBRAIN_LLAMA_SERVER` and `WEBRAIN_VISION_GPU` — could not be discovered from
  the terminal. The env block is now a grouped table built from one `ENV`
  constant covering every variable the code reads (attach/engines, stealth,
  network, MCP transport, vault, SERP tiers, agent, local AI, logging), and
  `webrain help env` prints just that section. `WEBRAIN_MAX_TABS` was missing
  from the docs table as well and is now listed there.

### Fixed
- **install vision**: a failed model download was reported as
  `"model": "skip: probe https://…"` and the command still exited 0, so a 404 or
  an offline link looked like a deliberate no-op instead of a broken install. The
  model step is now fatal (`vision model \`<id>\` not installed: …`) — that is what
  makes a wrong or renamed upstream filename visible.
- **vision ask**: `op=ask` clipped the **wrong band** on any scrolled page. CDP's
  `clip` rect is DOCUMENT-space while every caller speaks VIEWPORT-space
  (`click_coords`, `getBoundingClientRect`, the tool's own "clip region" schema),
  so with `scrollY=307` a clip at viewport y=440 captured document y=440 —
  `scrollY` too high — and the model answered confidently about nav text. The
  offset (`scrollX`/`scrollY`, read once) is now added to the clip *and* to every
  `tiles[]` entry, and the no-clip default (`0,0,innerWidth,innerHeight`) follows
  the same path, so it means "what is on screen" instead of "the top of the
  document". Proven A/B on a scrolled GeeTest demo: fixed crop → `9` monsters;
  the old band → the "Demo Here - Geetest" heading and "2 … cut off".
- **cdp**: input is no longer silently dropped on a background or occluded tab.
  Measured on a PerimeterX challenge: 12 `mouseMoved` landed but **0**
  `mousePressed`, with `document.visibilityState === "hidden"` — the page looked
  like it had a dead click handler. `Page.bringToFront` +
  `Emulation.setFocusEmulationEnabled` are now sent at attach.

## [0.11.0] - 2026-10-26

> Yahoo, Baidu and Yandex SERP engines on HTTP and browser paths.

### Added

- **serp**: three more engines — `yahoo`, `baidu`, `yandex` — on **both** paths
  (plain HTTP and browser render), plus their parsers, `--safe`/`--region`
  mapping and pagination. Each was derived from a real captured SERP
  (`output/serp_probe/*.html`), not from an assumed layout:
  - **yahoo** — server-rendered HTML, but only once the client keeps cookies: a
    first request answers `307`, and replaying it without a jar gets
    `500 INKApi Error` (verified: `curl -L` alone 500 / 0 bytes, `curl -L` with a
    jar 200 / 58 KB). ureq is now built with its `cookies` feature, so the
    shared agent keeps a jar. The href is Yahoo's own redirect and the host is
    NOT constant — the HTTP SERP wraps with `r.search.yahoo.com` and the RENDERED
    page with `rd.search.yahoo.com`; both are decoded to the real target (this
    was a real bug: matching only `r.search` reported every browser-path result
    as domain `rd.search.yahoo.com`). 25 results over HTTP in 3.1 s, 25 through
    the browser in 2.8 s.
  - **baidu** — the real target lives in the container's `mu` attribute (the
    `<a href>` is always a `baidu.com/link?url=…` redirect, so using it would
    make baidu.com every result's domain), and the abstract is not a text node:
    it ships in a `<!--s-data:{…}-->` JSON island that the browser renders
    client-side. 7 organic rows in 5.8 s on a fresh IP.
  - **yandex** — `li.serp-item` with a real href and `.OrganicText` abstracts;
    parser pinned by unit test because a live SERP is unavailable from here.
- **serp**: `engine=auto` now **fills to the requested limit** instead of
  stopping at what duckduckgo + bing happened to deliver. After the ddg+bing
  merge it tops up from baidu, yandex and then yahoo, in that order — yahoo
  LAST because it is the only one of the three that pages reliably
  (`b=11,21,…`), and it is asked for the FULL limit rather than the shortfall,
  because the merge dedupes across engines afterwards. Measured on
  `"rust github proxies system scaler"` with `--http`: before 25 results, after
  **50** (ddg 17 + bing 9 + yahoo 50 fetched → 50 unique), 15 s; a default
  `--limit 10` still answers in 1.8 s and never pays for the top-up. baidu and
  yandex are reported as `skipped (challenged)` when their IP wall
  (always zero-cost when they answer).
- **serp**: a **challenge page is now reported as a challenge, never as an empty
  result set**. Measured 2026-10-26: baidu answers ~7 organic rows and then 302s
  to `wappass.baidu.com/static/captcha/tuxing_v2.html` (百度安全验证) with a 1.5 KB
  body and zero `div.result`; yandex answers a 14 KB SmartCaptcha page on the
  first request from a datacenter IP. Both used to parse to 0 and be reported as
  `empty` ("this engine has nothing for your query"); they now return
  `baidu served a challenge page instead of results: … image captcha` and the
  caller's fallback chain reports the engine as `skipped` with that reason.

### Fixed
- **mcp**: `webrain_batch` now exposes **`op=markdown`**. `batch_markdown` has
existed in core (htmd HTML→Markdown, full page, optional `query`+`top_k` bm25
prune) but the tool's `op` enum stopped at `screenshot` and the dispatcher's
catch-all sent every unknown op to `batch_fetch` — so `op=markdown` silently
returned the 3000-char innerText text instead of Markdown, and no agent could
reach the capability. Measured on 50 SERP URLs at concurrency 8: 50/50 ok,
14 s wall, 1.4 MB of Markdown (median 18 KB, max 292 KB per page).
- **docs**: `--guest` Chrome cannot create tabs over CDP
  (`Target.createTarget` → `Failed to open a new tab`, measured 2026-10-26), so
  `webrain_batch` / any multi-tab flow fails there with "batch worker exited
  without a result (no tab available)" while `navigate`/`eval` on the existing
  tab keep working. Use a normal profile for batch work; guest mode is for the
  single-tab google flow.
- **serp**: `--limit` above ten returned one page in the browser path for the
  new engines. The paged loop was gated to `google | brave | bing`, so
  yahoo/baidu/yandex silently fell through to the single-page tail (~10 rows)
  however high the limit was.
- **serp**: `browser_pages` used integer division, so `--limit 25` budgeted TWO
  pages (2×10 = 20) and stalled ~5 rows short. Ceiling division now budgets the
  pages the limit actually needs (this also corrected the same arithmetic on the
  pre-existing bing branch).
- **serp**: an engine that WALLED and had no fallback available returned an
  empty result list, which reads as "no results" — the wall error is now
  propagated, so `--no-fallback` surfaces the challenge instead of a silent 0.

## [0.10.0] - 2026-10-26

> Progressive `webrain_guide` and tool-surface improvements.

### Added

- **mcp**: `webrain_guide` answers **progressively**. With no `topic` it returns
  the tool list plus an index of every section; `topic=<section>` (case-insensitive
  substring) returns just that one, and `topic="all"` returns the whole guide.
  Measured on this build: 827 tokens for the index, 763 for one section, 2745 for
  everything — the call an agent makes when it is *least* sure what to do no longer
  costs the full briefing. Topic selection stays the model's job on purpose:
  matching a user prompt to a section in Rust would be the intent detection this
  server exists to avoid. The logic lives in `tools::guide_from_args`, called by
  both the stdio and HTTP transports, so the two can no longer diverge (they did:
  `lib.rs` served the raw `AGENT_GUIDE` and ignored arguments entirely).
- **mcp**: operator **skills** via `WEBRAIN_SKILLS_DIR` — `webrain_guide`
  `topic="skills"` lists `*.md` files in that directory and `topic="skill:<name>"`
  returns one, so house rules can reach the agent without recompiling. Opt-in:
  unset means the feature is off, so a shared instance never serves files by
  default. Names are validated to `a-z A-Z 0-9 _ -` (max 64) *before* the join and
  both sides are canonicalized, because the argument would otherwise be an
  arbitrary file read on behalf of a remote model.
- **cli**: `webrain --help`, `webrain <command> --help` and `webrain help <command>`
  are now real pages, driven by one `HELP` table that also prints the overview, so
  a new subcommand is described in one place instead of a usage `println!` per arm.
  `webrain serp` with no query prints its page (with the `--fresh` / `--pipe` /
  `--hold` notes) instead of an 800-character usage blob.
- **mcp**: the agent guide now documents **environment variables**, so a binary on
  a machine with no repo checkout can explain its own knobs — new
  `webrain_guide(topic="env")` section covering `CDP_URL`,
  `WEBRAIN_STEALTH_NOISE`, `WEBRAIN_NO_STEALTH`, `WEBRAIN_NO_STATE`, HTTP auth,
  `WEBRAIN_PROXIES`, profiles/vault, engine paths, provider keys and transport
  limits. It also states the fact that decides most failures: these are read **at
  process start / CDP attach**, so no tool call can change one — the agent must
  name the `VAR=value`, the server must restart, and anything injected needs a
  fresh tab.
- **cli**: `webrain --help` prints that same environment block instead of naming
  four variables, so the CLI path carries the knowledge the MCP path does.
- **docs**: `README.md`, `docs/reference/environment.mdx`,
  `docs/AGENT_DECISION_GUIDE.md` (§8) and `skills/webrain/SKILL.md` now describe
  each variable's *agent-visible* effect. `WEBRAIN_STEALTH_NOISE` carries the
  verified hydration cause (Next.js aborting on the spoofed
  `Object.defineProperty`/canvas hooks, measured on a large e-commerce store locator) instead
  of the earlier guess "sites that distrust the spoofed profile".

### Fixed
- **mcp**: `wait_selectors` is honoured on the `cdp_urls` path. The grouping that
  turns per-URL wait lists into batches was built **inside** the
  `if cdp_urls.is_empty()` branch, so with `cdp_urls` set the plural argument was
  silently dropped and no wait was applied — a site that hydrates after
  `readyState: complete` (a large supermarket SPA: cards render ~1 s later) came back as
  shells with an empty title. Probed against the live server with a
  never-matching selector and a 5 s cap: plural returned in 492 ms (ignored),
  singular took 12 604 ms. The grouping now runs before the branch, and the
  per-group batches fan out per backend inside one `fan_out()`, so a
  multi-backend call applies its waits too. Re-probed: 13 019 ms, and the supermarket SPA
  then honoured `h1.item-title` and returned names + prices on the `cdp_urls`
  path.
- **core**: `wss://` CDP endpoints now connect at all. `tokio-tungstenite` was
  built with `features = ["connect"]` and **no TLS connector**, so every hosted
  CDP endpoint — Lightpanda Cloud included — failed with "CDP WebSocket
  connection failed" even though `resolve_ws` happily passed `wss://` through.
  Added `rustls-tls-webpki-roots` (roots ship in the binary; no OpenSSL or
  system-cert dependency). Verified against
  `wss://euwest.cloud.lightpanda.io/ws?…&browser=lightpanda`: 6/6 URLs, titles
  extracted, and it behaves exactly like a local container — one page per
  connection, `effective_concurrency: 1`.
- **mcp**: a call that names its own browsers in `cdp_urls` no longer **fails
  before the fan-out runs** when nothing listens on the shared `CDP_URL`. The
  shared backend was connected up-front and its failure aborted the whole arm,
  so the recipe the guide recommends — a box running only lightpanda containers,
  listed in `cdp_urls` — died with "CDP endpoint not reachable" on the default
  9222. It now falls back to `cdp_urls[0]` as the shared backend.
- **mcp**: `webrain_batch` results from `cdp_urls` come back in **input order**.
  Rows were appended per backend, so `results[i].url` did not match `urls[i]`
  (a 25-URL, 10-backend run returned url 0, 10, 20, 1, 11, …). Round-robin
  placement makes the original order exactly reconstructable; a backend that
  returns nothing for a URL now shows as an error on that URL instead of a
  silently shorter list.
- **mcp**: the tab budget now counts **backends**, not just one pool. `cdp_urls`
  multiplies `per_backend_concurrency`, so 10 backends at the default 4 was 40
  tabs against a 32-tab budget with nothing reported; `per_backend_concurrency`
  is clamped to `tab_budget / backends`. `effective_concurrency` also stops
  claiming more workers than there are URLs.
- **docs**: corrected the lightpanda parallelism rule. The limit is per CDP
  **connection**, not per process: `serve` builds `Worker.Pool.init(allocator,
  config.maxConnections())` and spawns a worker (own browser context + page) per
  WebSocket, capped by `--cdp-max-connections` (default 16). Measured against ONE
  container: 1 connection 8 URLs 6.15 s, 4 connections 1.17 s, 8 connections
  16 URLs 4.19 s. So repeating the endpoint in `cdp_urls` is a real lever, not
  "spin up containers". But workers in one process share its HTTP pool
  (`--http-max-concurrent` 40, `--http-max-host-open` **6 per host**): on 25 URLs
  hitting the same hosts, 8 connections to one container took 9.6 s (Σ page
  times 60.9 s) against 3.5 s across 10 separate containers, which each get their
  own pool. The guide now says which to pick (connections for many hosts,
  processes for one host or per-IP isolation) and that CPU is the ceiling.
- **docs**: the browser guide documents **Lightpanda Cloud** — a raw `wss://`
  endpoint accepted directly as `CDP_URL` / `cdp_urls` (passed through, no
  `/json/version` probe).
- **mcp**: `webrain_batch` with `cdp_urls` now runs the per-backend batches
  **concurrently**. The loop awaited each backend in turn, so `cdp_urls` paid N
  connects and bought zero extra throughput — while the guide advertised it as a
  parallel lever. That made it useless for the one engine that cannot parallelize
  any other way: **lightpanda holds ONE page per process** (`Target.createTarget`
  → `TargetAlreadyLoaded`; a 2nd `Target.createBrowserContext` is refused with
  "Cannot have more than one browser context at a time", lightpanda
  `src/server/cdp/domains/target.zig`), so `concurrency` is inert there and N
  containers is the only lever. Measured on 4 URLs with `per_backend_concurrency:
  1`: one container 1721 ms wall (`effective_concurrency: 1`, wall ≈ sum of page
  times), two containers 1060 ms = **0.62×**; two Chrome backends 0.66×. Result
  order stays grouped by backend, so completion order cannot reshuffle the rows.
  Also corrected `stats.effective_concurrency` for the `cdp_urls` path, which
  reported `1` whenever the engine was single-target even with a tab per backend.
- **docs**: the decision guide now states parallelism **per engine** as a rule
  rather than a footnote — Chrome/obscura: `concurrency` is the lever; lightpanda:
  one page per process, so N containers in `cdp_urls`, and the batch reply says
  `single_target: true, effective_concurrency: 1` rather than leaving the caller
  to tune a knob the engine ignores.
- **core**: `webrain_batch` now runs a **fixed tab pool** instead of opening and
  closing a target per URL. The old path paid an attach + init per URL, so peak
  live documents scaled with the URL list; workers now hold one tab each and drain
  a shared queue (the shape `SpiderEngine`'s worker already used), so live tabs are
  bounded by `concurrency` no matter how long the list is. A failed URL recycles
  its tab so one bad navigation cannot poison the rest of that worker's queue, and
  results are sorted back into input order. Measured on 9 mixed URLs at
  `concurrency: 3`: 9/9 returned, order preserved, `ms_wall` 3.9 s against
  `ms_total` 8.7 s (2.2× real parallelism).
- **core**: `single_target_probe` is **cached per connection**. The answer is a
  property of the engine binary (lightpanda refuses a 2nd `createTarget`), yet the
  probe opened and closed two scratch targets on *every* batch call. Transient
  errors are still not cached, so a flaky first probe can be retried.
- **mcp**: batch `stats` now reports what the engine actually did —
  `requested_concurrency`, `effective_concurrency`, `single_target` and `ms_wall`.
  lightpanda serve silently collapses to one tab, so a caller asking for
  `concurrency: 3` got one tab and no way to know; it now reports
  `single_target: true, effective_concurrency: 1` (`ms_wall` 793 ms vs `ms_total`
  780 ms) against Chrome's `single_target: false, effective_concurrency: 3`
  (`ms_wall` 330 ms vs `ms_total` 391 ms). `ms_wall` also makes the real
  parallelism visible: `ms_total` alone sums per-URL times and cannot show it.
- **mcp**: `clamp_concurrency` is bounded by a **tab budget** (`available_parallelism`
  × 2, override with `WEBRAIN_MAX_TABS`) instead of only capping shared instances.
  A local caller could ask for a thousand tabs and reach 4.4 GB on a 100-page run;
  the budget is a property of the box, not of the tenant model. Verified:
  `WEBRAIN_MAX_TABS=2` with `concurrency: 6` reports `requested_concurrency: 2`.
- **mcp**: a killed browser no longer **wedges the server for good**.
  `is_connection_error` is what drops the cached `CdpBackend` so the next call
  reconnects; it matched socket phrases (`connection closed`, `broken pipe`,
  `stream closed`, `eof`). But after a browser kill the error does not come from
  the socket — `CdpBackend::send_cmd_with` bails with **`CDP write failed: channel
  closed`** when its writer task has died, and `channel closed` shares no phrase
  with `connection closed`, so the guard never fired and every later tool call
  replayed the dead-socket error. Observed this session: `webrain_navigate` and
  `webrain_observe` were unusable until the MCP process itself was restarted,
  while `webrain_batch` with an explicit `cdp_urls` worked because it bypasses the
  cached backend. The matcher now covers `channel closed`, `cdp write failed`,
  `cdp connection closed` and `cdp command` (the half-open-socket
  `Target.getTargets timed out after 30s` case), pinned by `dead_socket_detection`.
- **docs**: corrected the claim that **obscura has no paint engine**. Obscura's
  own docs and a direct test disagree: release archives ship the renderer, and
  `obscura.exe fetch https://example.com -s out.png` wrote a 63 KB PNG on v0.2.5.
  What actually fails on a data-driven SPA is **boot, not paint** —
  a heavy e-commerce search page returns a ~1 MB shell with an empty Apollo cache (~518 B),
  0 product links and 0 prices, both at the default 30 s
  `OBSCURA_SCRIPT_DEADLINE_MS` and at 120 s, through `webrain_batch` and through
  the bare binary with no webrain injection. `AGENTS.md`,
  `docs/AGENT_DECISION_GUIDE.md`, `docs/index.mdx` and both `web-research` skills
  now say that instead of the wrong reason.
- **docs**: the MCP **relaunch recipe** is now written down, including the trap
  that cost a debug cycle: `webrain serp` sets `WEBRAIN_NO_STEALTH=1` on itself
  (`webrain-cli/src/main.rs:207`), so a server started from that shell boots with
  **all** stealth off — silently, and every later measurement is against a
  different browser identity. The recipe is "CDP_URL + `WEBRAIN_STEALTH_NOISE=0`
  if the page needs it + `WEBRAIN_NO_STEALTH` **deleted**", and it now appears in
  `AGENT_GUIDE` (so the binary explains it), `docs/AGENT_DECISION_GUIDE.md` §8,
  `docs/reference/environment.mdx`, `skills/webrain/SKILL.md` and `AGENTS.md`.
- **docs**: obscura's e-commerce SPA failure now has a named cause instead of a guess. It
  is not the renderer and not our injection: obscura gives **every** element one
  shared `Element` prototype (`HTMLTemplateElement.prototype === Element.prototype`),
  so an app that feature-detects and polyfills `HTMLTemplateElement.firstChild`
  patches `firstChild` **for all elements**, and `this.content.firstChild` throws
  on plain nodes. Verified: `sameProto: true` → `TypeError`; Chrome `sameProto:
  false` → no throw. React then never hydrates and the app's data query never
  fires. Obscura's own manual (`llms-full.txt`) documents per-interface prototype
  ancestry for **SVG only** — "supports interface checks in page scripts" — and
  never mentions `HTMLElement`, `customElements` or `tagName`, so this is an
  undocumented engine limitation, not a misconfiguration. Probe before trusting
  any engine on an SPA: `HTMLTemplateElement.prototype === Element.prototype` must
  be `false`.
- **mcp**: `webrain_scrape` can finally **parse instead of probe**. The
  browserless fetch capped every HTML body at 3000 chars, so 3 KB of `<head>`
  was all a caller ever saw and the only way to read a real listing was to
  upgrade to a browser. `max_chars` (and `full: true` for no cap) lift it, and
  the reply now reports the **true** `bytes` plus `truncated`, so a cut body is
  visible instead of silently empty. Measured: Sklavenitis search page is 427 KB
  in **266 ms**, My Market 830 KB in **415 ms**, and
  `webrain_scrape(base_selector="div.product", fields=[...])` returns all 24
  rows of a results page in one HTTP request — 3–8× faster than the same page in
  a browser tab and with no tab pool to exhaust.
- **mcp**: `webrain_batch` accepts **`wait_selectors`**, index-parallel to
  `urls`, so ONE call can span hosts that render differently. `NavOpts` is
  per-call, so instead of threading a `Vec<NavOpts>` through every `batch_*`
  signature the dispatcher groups URLs by their effective options, reuses the
  single-opt path per group, and restores input order. Verified with Sklavenitis
  (`div.product`) + My Market (`article.product--teaser`) in one call: 2.0 s and
  1.3 s, both populated. `wait_timeout_secs` stays one value — size it for the
  slowest host.
- **core**: `webrain_batch(op="interact")` **discarded the interaction's return
  value**. It ran the JS and then re-read `document.body.innerText` (or the
  schema), so an interaction that returned `JSON.stringify(rows)` — the normal way
  to "act then read" on an SPA — came back with `data: null` and the agent had to
  issue a second `eval` per tab. The interaction's own result is now the payload
  (JSON → `data`, text → `text`); a side-effects-only interaction that returns
  nothing still falls back to innerText, so existing callers are unchanged.
- **skills**: new `web-research` and `product-market-research` skills under
  `.github/skills/` — the discover → batch → persist → verify loop, plus the
  per-unit/spec traps (per-serving vs per-100 g columns, pack-size normalisation,
  cross-shop SKU matching) that a grocery price comparison hits on every run.
- **core**: **bing returned zero results on every query** — and had for a while,
  silently, since `auto` just merged duckduckgo and moved on. Bing's HTML SERP is
  now JS-rendered for programmatic clients: measured 2026-10-23 the body was 3 KB
  with 19 visible chars and no `li.b_algo`, so `parse_bing` had nothing to read.
  Page 0 now uses the RSS form Bing advertises in its own `<link rel="alternate">`
  and parses `<item>` (new `parse_bing_rss`, entity-decoded then markup-stripped);
  deeper offsets keep the HTML form and its older parser. The RSS form
  deliberately omits `mkt`/`cc` — both empty the feed (10 items → 0), which is why
  the first attempt at this still returned nothing — and `count`/`first` are
  ignored there, so bing is a one-page provider by measurement, not by choice.
  Verified live: `serp --limit 20` now reports `bing ok(10)` where it used to
  report `bing empty(0)`.
- **mcp**: `webrain_scrape` / `webrain_fetch_http` ignored `base_selector` and
  `autoschema` whenever the call was served by lib.rs's no-browser short-circuit,
  which called `http_fetch` directly and returned 3 KB of truncated HTML instead
  of extracted rows. The whole path now lives in one sync helper
  (`tools::fetch_http_from_args`) called by both layers, and the `visible_chars` /
  `needs_js` enrichment is no longer applied on only one of them. Verified live:
  `webrain_scrape` with a schema returns `data: [{title: …}]` from a 34 KB page.
- **core**: **google returned zero results from a perfectly good page.** Google no
  longer puts the target in the result anchor: it ships an opaque token
  (`/goto?url=CAES…`, and the same token in `ping`), so `google_href` resolved
  every row to `https://www.google.com/...` and `parse_google` discarded it as an
  internal link. Measured live 2026-10-23: the results page had 9 `#search a h3`
  and 57 containers — the page was fine, the parser was blind. The URL is now
  recovered from the `<cite>` line (`https://github.com › user › repo` → the same
  path joined with slashes), which carried a usable URL for 9 of 10 organic rows;
  a cite holding metadata instead ("10+ comments · 2 years ago") still yields
  nothing rather than a fabricated link. `--engine google` now returns 10 results
  in ~9.6 s where it reported `empty(0)` before. Truncated cites give an
  approximate path (`oneuptime.com/Blog`), which the code comment states.
- **core**: `auto` asked the browser engines for the **full** limit, so a deep
  request became 8 google pages — and the fixed 20 s browser cap then threw the
  whole render away. Measured 2026-10-23: `auto --limit 50` reported google and
  brave `skipped` after 45 s (n=26), while `--engine google --limit 50` returned
  all 50 in 296 s. The browser stage in `auto` is a diversity top-up, not a bulk
  provider, so it now asks for exactly one page (`SERP_AUTO_PAGE`, shared
  `browser_pages` budget). Verified live: `auto --limit 50` → n=42/45 in ~12.6 s
  with `google ok(7)` and `brave ok(7)`. Deep paging stays on `--engine google`.
- **core**: **Chrome's own throttling, not the SERP code, made browser searches
  slow by 5-30×.** An automated window sits behind the editor, and Chrome marks it
  occluded: measured 2026-10-23, `document.visibilityState` read `hidden` on a
  browser behind VS Code, and one google page took 16-22 s there against 3.4 s
  with the window visible. `webrain launch` and pipe mode now pass
  `--disable-features=CalculateNativeWinOcclusion` plus the backgrounding/timer
  flags; the same A/B under identical conditions reads `visible` for a
  webrain-launched browser versus `hidden` for one started by hand. A
  hand-started Chrome keeps the throttle until it is relaunched via `webrain
  launch` (or brought to the front).
- **core**: `consent_button` clicked **the last button inside any dialog** when no
  accept/reject label matched. Google's own "About this result" panel is a
  dialog, so every SERP run logged `consent=clicked:About this result` and opened
  a side panel over a good results page — the same shape as the earlier
  "clicked a result link → 0 results → retries" incident. The blind fallback is
  deleted; pattern matching already covers the real consent buttons in every
  language the list knows, and guessing is worse than not dismissing.
- **cli/core**: new `serp --http` (MCP: `"http": true`) — never touch a browser:
  no render, no guest launch, whatever is attached. `--engine bing --limit 50`
  used to guest-launch Chrome for **26 s** and return 10 results; with `--http`
  it returns the same 10 in **0.3 s**, and `auto --limit 50 --http` answers
  ddg+bing in ~7 s with `google (http only) | brave (http only)` in `skipped`.
- **core**: HTTP paging advanced its offset by the **post-relevance-filter** page
  size, which drifts off the engine's own 10-result grid (`s=16` re-serves page 1
  and the pager then sees two "dry" pages). It now advances by the raw page size.
- **core**: bing's paged URL dropped `mkt`/`cc` (either one empties the RSS feed)
  and, measured 2026-10-23, bing is a **hard 10 regardless of paging**: its HTML
  SERP is *not* a JS shell for a Chrome-headered client (126 KB, 10 `b_algo` at
  `first=1|11|21`), but every offset returns the *same* ten titles, and a
  cookie-bearing session does not change that. duckduckgo likewise serves exactly
  two distinct pages (`s=10` differs, `s=20|30` repeat it). So the no-browser
  ceiling is ~30 total and `--limit 50` cannot be met without a browser or a
  keyed API — now stated in `webrain serp --help` instead of looking like a bug.

## [0.9.0] - 2026-10-23

> Optional Brave Search API provider.

### Added

- **core**: optional **Brave Search API** provider — `BRAVE_API_KEY` routes
  `brave` through `api.search.brave.com` (typed JSON, `count` ≤ 20, page-indexed
  `offset`, no browser needed) via a new header-capable
  `engines::serp_http_get_auth` (Brave authenticates with
  `X-Subscription-Token`, not a query param, so the existing
  `serp_http_get` could not carry it). `--engine brave` now works headless with
  a key instead of demanding a CDP browser, and the MCP/CLI layers share
  `serp::brave_api_ready()` so they stop short-circuiting brave into the browser
  path as well (both previously answered "requires a connected browser"). `auto`
  engages it for `limit > 20` while still short, BEFORE any browser render. `<strong>` highlights in
  `description` are stripped, so tool output stays markup-free. Inert without
  the key (`serpapi_google`-style policy), so unkeyed installs are unchanged.
- **docs**: `reference/cli.mdx` gained the missing `webrain serp` command row
  and `reference/environment.mdx` gained the six env vars that existed in code
  but nowhere in the reference: `WEBRAIN_PROXIES` (proxy rotation pool,
  120 s cooldown on a walled exit), `WEBRAIN_HTTP_CACHE`,
  `WEBRAIN_HTTP_CACHE_DIR`, `WEBRAIN_DOWNLOAD_MAX_BYTES`,
  `WEBRAIN_FETCH_TIMEOUT_SECS`, and `EMBED_FALLBACK_*`.
- **mcp**: `webrain_cookies` / `webrain_setcookies` also take an optional
  `cdp_url`, resolved per call instead of from the session's backend. This is not
  symmetry with the ops below -- it is what makes the argument MEAN something. The
  deepscrape gateway treats "this caller brought their own browser" as verified
  before clearing its own-worker guard, and while these arms ignored the argument
  that guard would have been cleared on a value the worker never read, then
  answered from whatever Chrome the session happened to hold -- a cross-tenant
  cookie read. `caller_cdp` decides what counts as an endpoint for both the vault
  ops and this pair, and a blank string is NOT one, so "present" cannot be
  satisfied by whitespace.
- **mcp**: `webrain_save_state`, `webrain_restore_state` and the vault `login` path
  now take an optional `cdp_url` and use it INSTEAD of the loopback `port`. All
  three built `http://127.0.0.1:{port}` unconditionally, so a caller who brought
  their own browser -- a hosted CDP provider, or their own machine -- got
  "cannot connect to http://127.0.0.1:9222" and had no way to address the
  endpoint they were handed. `vault_cdp_target` prefers a non-blank `cdp_url`
  (trimmed) and otherwise keeps the historical `http://127.0.0.1:{port}`, which
  remains the only correct target when this worker launched its own Chrome.
  Still NOT tenant-safe on a shared instance: the `state.json` FILE is written
  under `profiles_dir()`, which is PROCESS-GLOBAL, so a deployment serving BYO
  callers must point `WEBRAIN_PROFILES_DIR` at a per-tenant path, or keep these
  ops refused through the gateway. The cookie pair (`cookies` / `setcookies`) is
  unaffected by that caveat because it is payload-only: it acts on the session
  backend and stores nothing.
- **core**: `webrain_scrape` can now PROPOSE a schema: `autoschema: true` returns
  candidate CSS base selectors with occurrence counts, browserlessly. It is
  `webrain_autoschema`'s job done on fetched HTML with `scraper` instead of in a
  browser, and that matters because autoschema is the step that spares a caller
  from inventing a selector -- requiring a browser put it out of reach of the
  shared pool, i.e. of the callers who need it most. Same answer shape
  (`{selector, count}`), except ties are ordered by selector so one page cannot
  propose two different schemas on two runs.
- **core**: the browserless autoschema reply now carries `sample`: the inner HTML
  of ONE matched container, truncated to 6000 chars. It is the missing half of
  "compile a schema from a sentence" -- a model cannot write FIELD selectors from
  a whole page (wasteful prompt) or from visible text (no tags), and one record
  is exactly the context a selector needs. Absent when no container is found,
  never an empty string.
- **core**: `webrain_scrape` (the `webrain_fetch_http` tool) takes an optional
  `base_selector` + `fields` CSS schema. With it the FULL page is fetched and
  parsed browserlessly with `scraper`, using the same field vocabulary as
  `webrain_extract mode=schema` (`text` / `attr` / `html` / `list` /
  `nested_list`), so one schema means the same thing on both paths. This is what
  lets the SHARED pool serve structured extraction at all: no browser and no
  "current page", so there is nothing to attribute to another tenant. The
  full-body path is a separate function rather than a flag on `http_fetch`,
  because that one caps HTML at 3000 chars by design and a schema parsed from a
  3000-char prefix would return zero rows on nearly every real page -- silently,
  since an empty result is a valid answer.
- **core**: `serp` with `engine: auto` now reaches the deep provider. `auto`
  merged `duckduckgo + bing` only, and `serpapi_google` was gated on
  `engine == "google"`, so the one deep-capable provider in the file was
  unreachable from the default engine — `limit: 50` on `auto` could never return
  50. When the merged free results fall short of `limit` and
  `SERPAPI_API_KEY` is set, `auto` tops up from serpapi (`num` returns up to 100
  in a single browserless call). Gated on `limit > 10` to match the existing
  `serpapi_first` policy, so a default small search is unaffected and an unkeyed
  install is unchanged.
- **core**: `http_search` paging is now driven by results obtained rather than
  an assumed 10-per-page density. These engines serve far fewer than ten
  (measured 2026-10-10: 11 for duckduckgo, 10 for bing at `limit=50`), so the old
  `limit / 10` page budget could never fill a deep request. The page budget now
  assumes as few as 5 results per page (20-page ceiling), and pagination stops
  after **two** consecutive dry pages instead of the first — bing intermittently
  returns a single result, and a GeoIP-locked IP can repeat page 0 once before
  serving page 1.
- **mcp**: `webrain_serp` takes a new `browser` flag (default **false**). A browser
  is no longer launched for `bing` unless the caller asks for one — only
  `google`/`brave` require it, since they are JS-gated and parse to zero without
  one. Measured 2026-10-10: `limit=50` returned 11 results for `duckduckgo` and 10
  for `bing` with no browser, so the cheap path is now the default and depth is
  opt-in with `browser: true`. A failed guest launch still falls back to the
  pure-HTTP path for `bing` rather than erroring.
- **mcp**: HTTP transport is now deployable behind a gateway. `GET /health`
  liveness route (unauthenticated, handled before the MCP parser); optional bearer
  auth via `WEBRAIN_HTTP_TOKEN` (constant-time compare, unset = unchanged);
  graceful shutdown on SIGTERM/Ctrl-C with a bounded 20s drain so scale-in no
  longer severs a batch mid-scrape; and `WEBRAIN_NO_STATE` for shared instances.
- **mcp**: `WEBRAIN_NO_STATE=1` refuses the tools that touch **process-global**
  state (vault, profiles, launch, login) with one guard placed after
  `map_surface`, so `webrain_session(op=login)` is covered by the same check as a
  direct `webrain_login`. The vault and browser profiles are per-process, not
  per-session, so without this one tenant's login hands the next tenant a working
  profile. See `docs/PLATFORM_EXPOSURE_PLAN.md`.
- **mcp**: `clamp_concurrency` caps tab fan-out at 6 for `webrain_batch` and
  `webrain_crawl` when `WEBRAIN_NO_STATE` is set — otherwise one tenant can
  request a thousand tabs and starve every other tenant on the box.
- **docs**: `docs/PLATFORM_EXPOSURE_PLAN.md` — how webrain is served as a shared
  MCP tool for free users and a leased tool for entitled users, across webrain,
  deepscrape and arachnefly. Plus three diagrams in `docs/diagrams/`.
- **docs**: `docs/DEEPSCRAPE_FRONTEND_HANDOFF.md` — audit of the deepscrape crawl path
  (it reaches crawl4ai, not webrain) with cited findings: the caller's bearer token is
  handed to crawl4ai, the SSRF guard covers one of two doors and is pre-redirect only,
  the BFF buffers instead of streaming (the fix is written and commented out), JSON
  travels as `application/octet-stream`, and there is no `challenge` concept so a
  blocked crawl is indistinguishable from an empty one. Companion
  `docs/prompts/deepscrape-frontend-improve.prompt.md` is the handoff prompt.
- **core**: **proxy rotation pool** — `WEBRAIN_PROXIES` (comma/newline-separated)
  enables round-robin rotation for the no-browser HTTP path. A walled exit
  (403/429/503, or a transport reset) is marked dead for a 120s cooldown and the
  retry leaves through a different IP. An explicit per-call `proxy` always wins
  and never rotates, so single-proxy setups behave exactly as before. New
  `webrain_core::proxy`.
- **core**: **revalidation-only HTTP cache** (`webrain_core::httpcache`) — stores
  ETag/Last-Modified per (proxy, url) and revalidates with `If-None-Match` /
  `If-Modified-Since`; a 304 is answered from the stored body as a synthetic 200,
  so unvalidated content is never served. Bounded (256 entries), in-memory, and
  disabled with `WEBRAIN_HTTP_CACHE=0`.
- **core**: the HTTP cache now **survives a process restart**, which is what scheduled
  recurring monitoring needed: after a restart every check used to re-download the whole
  page because the validator was gone. A disk layer stores **metadata only** — the
  validator pair, a sha256 of the body (so a change is detectable even from an origin that
  sends no validator), and the check time — keyed by a hash of `(proxy, url)` so a signed
  URL's token is not written to disk and two exits still keep separate validators. Page
  bodies are **never** persisted: an authenticated page would otherwise land on a shared
  worker's disk, and a body is orders of magnitude larger than what a monitor needs. Bounded
  at 1024 entries / 7 days, one atomic whole-file rewrite per 200 (tmp + rename), refreshed
  at most once a minute per 304. Location `WEBRAIN_HTTP_CACHE_DIR`, else the platform cache
  dir. Every I/O and parse failure degrades to a cache miss — never a failed fetch. New
  `webrain_core::httpcache::fingerprint`. `WEBRAIN_HTTP_CACHE=0` disables both layers.
- **core/mcp**: `webrain_crawl` (mode=spider) now crawls with **concurrent
  tabs** in real mode — new `concurrency` param (default 4) fans N workers
  across N tabs on multi-target backends (real Chrome/obscura, batch's
  per-session routing); single-target backends (lightpanda) and
  `concurrency: 1` keep the exact sequential path. New
  `SpiderEngine::with_concurrency(n)`.
- **core**: spider **checkpoint/resume is now crash-serious** — `crawldir`
  persists `{queue, seen, results}` atomically (tmp+rename) every
  `checkpoint_every` new pages, so a resumed crawl (same `crawldir`) returns
  prior + new results, never re-fetches a seen URL, and honors the combined
  `max_pages` budget (raise `max_pages` on resume to fetch more). Works for
  both the serial and the new parallel path.
- **cli**: `webrain spider` gains `--concurrency N` — parallel multi-tab crawl
  on real Chrome/obscura, matching `webrain_crawl` (1 / single-target lightpanda
  = sequential, unchanged default).

### Changed

- **core**: `auto` no longer renders google/brave unconditionally — the browser
  tier is skipped once the merge already reached `limit`. The join ran
  regardless, so a default `limit=10` search that duckduckgo had already filled
  still paid up to `SERP_BROWSER_CAP` × 2 (~40 s) rendering google and brave for
  results it was about to discard. Browser engines are also skipped when the
  Brave API already supplied `brave` for the same reply.
- **docs**: MCP surface count corrected 16 → **17** across landing, README,
  tools reference, decision guide, and the embedded `AGENT_GUIDE` —
  `webrain_eval_in_frame` is a separately-registered tool in `list_tools()`
  (was mislabeled "hidden executor — not in tools/list").
- **deps**: bump `base64` 0.22 → 0.23 (workspace dependency).
- **deps**: bump `lopdf` 0.41.0 → 0.42.0 — unifies with `pdf-inspector`'s
  transitive lopdf (drops the duplicate 0.41/0.42 PDF stack).
- **deps**: bump `zip` 2.4.2 → 7.2.0 (engine archive extraction only).
- **deps**: bump `futures-util` 0.3.33 → 0.3.34.
- **deps**: bump `async-trait` 0.1.91 → 0.1.92.

### Fixed
- **core**: SERP pagination advanced by a **guessed** page size, so deep requests
  truncated silently. duckduckgo stepped `s` by 30 while the HTML endpoint serves
  ~10 per page — offsets 30/60 landed past the results, returned nothing, and the
  two-dry-page guard stopped the loop, which is exactly why `--limit 50` measured
  **11** results. bing had the same class of bug (`first = page*10+1` while page 0
  sends `count=limit`, so a successful `count` was rewound into on page 1).
  `engine_url` now takes a **result offset** (`ddg s=offset`, `bing first=offset+1`,
  `google start=offset`) and `http_search` advances it by what each page actually
  delivered — self-correcting for the 10-30/page spread; `--page N` maps to
  `N * 10`. Brave keeps its page-indexed `offset` (the browser path passes it).
- **core**: `detect_crippled` counted ALL indexed elements, so a stripped anti-bot
  shell was reported as a healthy page. YouTube's results page exposes 15 anchors --
  every one `visible: false` (About / Press / Copyright / ... footer links) -- and
  `elements.len() == 15` cleared the `< 5` threshold, so `crippled` stayed `false` on
  exactly the page the heuristic exists to catch. It now counts **visible** elements
  only, which turns that page into `crippled: true`. The flag is still a soft hint
  (nothing branches on it), and the documented false positive -- a real page with
  fewer than five visible controls, e.g. a login form -- is unchanged. Covered by four
  unit tests in `webrain-core/src/browser.rs`.
- **mcp**: **`WEBRAIN_NO_STATE` did not cover the session family — a real cross-tenant
  leak on a shared worker.** The guard matched three executor names
  (`profiles`/`launch`/`login`), but `webrain_session` folds into *eight* executors and
  the other six were served. Worse, three of them (`open`/`close`/`list`) are answered by
  the outer HTTP layer and never reached `handle_rpc` at all, so no guard placed there
  could have covered them: `webrain_session(op=list)` returned every tenant's sessions,
  and `op=cookies` / `op=save_state` handed over cookies and auth state. The guard now
  matches the **umbrella** name — so a ninth op fails closed the day it ships — and is
  applied in both dispatch layers. Found and independently reproduced by the deepscrape
  integration, which had to rebuild the boundary in front of webrain because this one
  did not hold (`functions/src/domain/webrain-tools.domain.ts`). Verified in both
  directions by `scripts/probe_http_transport.ps1` (10 probes): guards on → every
  session op refused while `webrain_eval` still reaches CDP; guards off → `op=list`
  works again, so the change is additive.
- **mcp**: `webrain_batch` accepted a negative `concurrency`. `as usize` on a
  negative `i64` wraps to a colossal value, handing the tab semaphore an
  effectively unbounded permit count — a client could ask for `concurrency: -1`
  and get unrestricted fan-out. Now clamped with `.max(1)` before the cast.
- **core**: proxied HTTP requests no longer build a fresh `ureq::Agent` per call.
  Each one was paying a new TCP+TLS handshake — the exact cost the shared pooled
  agent exists to avoid — and rotation would have multiplied it by the number of
  exits. Agents are now cached per proxy URL.
- **skill**: `build-skill.sh` could never produce a bundle. `git archive
  HEAD:skills/webrain` was invoked with the cwd already inside `skills/webrain`,
  which silently yields an archive holding only the `webrain/` directory entry
  and no files at all — surfaced as a misleading "SKILL.md missing from bundle".
  The identical command from the repo root packages all 21 entries. The script
  now resolves the repo root and archives from there. It also drops a layout
  allowlist that had drifted (it permitted only `SKILL.md` + `scripts/` while
  the skill also ships `references/`, `workflows/`, `prompts/`, `evals/` and
  `credentials/`) and checks for `unzip` up front instead of failing obscurely.
- **docs**: `.github/copilot-instructions.md` described a different project.
  It named Pixelbrain and crawl4ai project keys, referenced three files that do
  not exist (`ARCHITECTURE_DEEP_DIVE.md`, `ROADMAP.md`, `docs/architecture.mmd`),
  claimed no ADRs exist, documented a `manage_adr` mode that does not exist, and
  carried Playwright/crawl4ai session warnings for a repo with no Playwright.
  It now documents webrain, including the codebase-memory-mcp 0.11.x path-guard
  workaround this repo requires to be indexed at all.

- **cli**: `webrain vault user` no longer echoes the username back to the
  terminal (CodeQL cleartext-log — a username is half a credential).

### Performance

- **core**: the CDP connection is no longer a per-browser bottleneck.
  `send_cmd_with` held the shared-connection lock for the entire reply wait
  (30 s, 120 s for screenshot/PDF), so `webrain_batch(concurrency: 8)` issued its
  eight tabs' commands strictly one at a time and a single slow
  `Page.captureScreenshot` stalled every other tab. Replies are now routed by one
  reader task through `HashMap<u64, oneshot::Sender<Value>>`; the lock is held
  only long enough to allocate an id and write. No API change — `CdpBackend`
  still clones.
- **core**: `capture_media` no longer fakes traffic with a 200 ms `eval_js("1")`
  pump. The shared reader drains events whether or not a command is in flight, so
  the dwell is a plain sleep, and capture is armed per page session
  (`net_capture` is now `Option<String>`, not `bool`) so browser-level events can
  no longer land in a page's buffer.
- **core**: the network-capture buffer is capped at 2048 URLs and consumed with
  `std::mem::take`. A video page emits thousands of segment requests; the old
  uncapped push plus a full clone doubled peak memory for a list that is trimmed
  to 100 entries when reported.
- **core**: `VectorStore` normalizes on `add`/`load` instead of on every
  candidate of every `search` — one `sqrt` per query instead of one per indexed
  tile. `load` also normalizes, so indexes written before this change stay
  correct.
- **core**: `vision index_current_page` copies each tile's base64 PNG once per
  call instead of once for the embedder and again for
  `describe_tiles`/`caption_tiles` — the largest transient allocation in the
  vision path.
- **mcp**: `tokens.est_tokens` reports the `chars/4` estimate above a 32 KiB
  reply instead of running exact BPE over it. Screenshot, vision and PDF replies
  carry megabytes of base64, and cl100k emits roughly one `u32` per four
  characters — about 1M tokens, hundreds of ms of CPU and a multi-megabyte
  transient, for a cosmetic number.
- **mcp**: session eviction at the 64-session cap is now **LRU**
  (`SessionMeta.used` + `min_by_key`) instead of `map.keys().next()`. HashMap
  order is hash order, so the old code could drop the caller's own live session
  while idle ones survived.
- **core**: one `serp::renumber` helper replaces five hand-written position
  loops, and the `auto` merge no longer re-runs `filter_relevant` on results every
  provider had already relevance-filtered (each URL was parsed twice for an
  identical list).

## [0.8.0] - 2026-08-27

> Batch `op=markdown` and page-markdown extraction.

### Added

- **core/mcp**: `webrain_batch` gains `op=markdown` — full page HTML →
  Markdown via pure-Rust `htmd` (turndown.js-equivalent, skips script/style/
  noscript), surpassing `fetch`'s 3000-char `innerText` cap. Optional `query` +
  `top_k` bm25-prune the markdown to query-relevant chunks (crawl4ai
  fit_markdown style, reuses existing `bm25_filter`, zero LLM).
- **core/mcp/cli**: `webrain_serp` / `webrain serp` reply includes a
  `per_engine` breakdown — `[{engine, status: ok|empty|skipped, count}]` —
  showing which engines contributed results and which were skipped (CLI prints
  `engines: duckduckgo=ok(5), bing=empty(0), ...`).

### Changed

- **core/mcp/cli**: clippy `--workspace --all-targets` is clean (zero warnings)
  — doc-comment list/continuation fixes, `sort_by_key` for engine discovery,
  explicit `.truncate(false)` on the pre-allocated `.part`, `VectorStore::is_empty`,
  `#[allow(clippy::too_many_arguments)]` on the two 8-arg public APIs, and the
  `surface_tests` module moved to the end of `tools.rs` (items-after-test-module).
- **docker**: base images pinned to concrete minors (`rust:1.85-alpine`,
  `alpine:3.21`), the build copies only the workspace manifests + crate
  sources instead of the whole repo, and BuildKit cache mounts reuse the
  cargo registry + target dirs across builds. (Running as non-root is
  deferred — Alpine Chromium needs `--no-sandbox`, which `launch.rs` doesn't
  pass yet.)
- **cargo**: workspace tokio narrowed from `features = ["full"]` to the
  feature set the crates actually use (rt, net, time, io-util, sync, macros,
  process, signal, fs), and the direct `lopdf` pinned `0.44` → `0.41` to match
  `pdf-inspector`'s transitive version — one PDF stack instead of two (the
  extraction code already targeted 0.41's API).
- **ci**: PR-lint runs on `pull_request_target` (fork PRs get a read-only
  `GITHUB_TOKEN` under `pull_request`, so the commit-status + sticky-comment
  steps failed with 403 — safe here, no PR head code is executed); the release
  workflow gains a concurrency group + job timeouts; `ci.yml` gains a docs
  orphan check (`.github/scripts/check_docs_orphans.py`) that enforces the
  `.mintignore` promise — every `docs/` `.md`/`.mdx` must be in `docs.json`
  navigation or listed in `.mintignore`.
- **cli**: `webrain upgrade` is one careful cross-platform flow — Homebrew /
  Scoop delegate to the package manager detached (this process exits so it
  never holds the binary); raw installs self-update in place. Running
  instances handled per-OS: Windows stops only same-exe siblings (never an
  unrelated `webrain*` process or a second install), Unix swaps atomically
  and warns that a still-running server keeps the old version until restart.

### Fixed
- **core**: `bm25_filter` document-frequency now counts distinct documents per
  term, not raw occurrences — a term repeated inside one doc could inflate
  `df` past `n/2` and flip IDF negative, penalizing the very chunks that
  matched the query (hurt `op=markdown` pruning and `extract` bm25 mode).
- **core**: `build_clean_js` selector list uses a leading comma — the default
  (`exclude_social=false`) previously emitted a trailing comma that made
  `querySelectorAll` throw a SyntaxError, breaking the clean-text path.
- **core**: `batch_map`/`pdf_extract_batch` return early on empty input instead
  of panicking (`urls[0]` index-out-of-bounds / `chunks(0)`).
- **core**: CDP backend — consistent `active → tabs` lock order (removes a
  deadlock inversion between `register_tab` and `active_session`/`close_tab`),
  and a 30s response timeout so one unanswered command can't hold the
  connection mutex forever.
- **core**: `launch` reaps the killed child (`wait()` in `Drop`) so long-lived
  parents no longer accumulate zombies, and `install_chrome` finds the macOS
  "Google Chrome for Testing" executable name.
- **core**: `install` `.ok` markers are only trusted when the destination file
  still exists, the download progress loop terminates when all workers finish
  (a permanently-failing chunk no longer spins forever), and `last_pct` is
  actually updated.
- **mcp**: the guest Chrome launch guard is only `mem::forget`-ed after a
  successful CDP attach — a failed attach now kills the guest instead of
  leaking an orphan.
- **cli**: `webrain fetch` truncates text on a UTF-8 char boundary
  (`floor_char_boundary`) instead of panicking on non-ASCII pages.
- **core**: `video` — `Detail::Transcript`/`max_frames:0` now produce zero
  frames (the `.clamp(1, …)` made them impossible), the uniform-fps fallback
  honors `start`/`end` (`-ss`/`-to`), ffmpeg exit status is checked, the WAV
  payload is labeled `audio/wav` (not `audio/mpeg`), and `watch_batch` gives
  each worker a distinct work dir (concurrent runs clobbered the same
  `watch_<pid>` dir) and recovers from a poisoned mutex.
- **core**: `serp` — `brave` removed from `HTTP_ENGINES` (it's a browser-only
  SPA that plain-HTTP always parsed to zero), `serpapi_google` sends the
  `start` offset for pagination, protocol-relative `//host` links resolve
  correctly (not `google.com//host`), and the post-browser serpapi fallback
  honors `opts.fallback`.
- **core**: `serp` — **auto is relevance-filtered**: results sharing no
  significant query token with the query are dropped at the source (per-page in
  `http_search`/`browser_search` and at the merge), so a junk page from a
  flagged/GeoIP'd IP (bing's unrelated "results" for "tokio rust") can no
  longer fill `limit` ahead of duckduckgo's real results; `auto` merges
  `duckduckgo → bing` (ddg first) and HTTP-fetches only those two — google/
  brave join the merge via the browser **only when a CDP engine is attached**
  (sequential — one browser, one active tab, and Google walls simultaneous
  /search requests; 20s-capped each; never HTTP-polled pointlessly) and are
  reported `skipped` otherwise; a failed/empty single engine now reports the
  fallback winner as its source.
- **core**: `serp` — **google's URL is now a real-browser URL**: `num` and `lr`
  (language-restrict) are gone — google answers those with an empty "did not
  match any documents. Reset search tools" page on automated/flagged sessions —
  and `start` is omitted on page 0 (canonical). That soft-block is now detected
  as a wall so the retry loop fails fast instead of burning 4 attempts on an
  empty page. Results are honest about provider: a fallback reply carries
  `source` (actual provider, e.g. `engine: google, source: duckduckgo`) in the
  JSON, CLI, and MCP envelope, so substituted results can never be mislabeled.
- **core**: **consent dismissal can no longer click a search result** — Google's
  app shell `#yDmH0d` (present on every google page) was in the consent-gate
  selector, and the AX last-button fallback then clicked an arbitrary result
  link on dialog-less pages ("consent=clicked:Tokyo provides an asynch" — the
  tab navigated to YouTube mid-search → parse 0). The gate now requires a real
  dialog/banner container, and the blind last-button fallback fires only when a
  strict overlay (role=dialog / aria-modal / consent form / onetrust) matched.
- **core**: `serp` HTTP engines retry a 2xx page that parses to zero results —
  engines under rate-limit pressure (bing intermittently) serve an empty /
  JS-shell page with HTTP 200, which used to short-circuit straight to
  "0 results → provider fallback" on the first try. The shared
  `http_search_page` now retries within the existing budget before giving up,
  so a transient empty page doesn't immediately mislabel the engine as broken.
- **core**: `serp` google pagination budgets pages on ~7 results/page instead
  of 10 — google serves ~6-7 organic results per page once video carousels /
  AI overviews / featured snippets crowd the SERP, so `--limit 20` used to
  stall at ~13 (2 pages × 6.5). Ceiling division now fetches enough pages to
  reach the limit (20 → ~19, 50 → ~50).
- **core/mcp/cli**: `serp` bing is now browser-backed like google/brave —
  bing's plain-HTTP endpoint caps at ~10 results/page and ignores `first` on
  rate-limited/GeoIP'd IPs (anomaly page or same-page repeat), so bing now
  routes through the real-browser backend (`first=1,11,21…` pagination) and
  auto-launches/attaches Chrome like the other browser engines. On an
  unblocked IP bing paginates; on a locked IP it still returns the real page-1
  results and falls back cleanly.
- **core/mcp/cli**: `serp` bing falls back to pure HTTP when no Chrome can be
  launched (verified on WSL Linux — `failed to spawn Chrome` no longer a hard
  error for bing; google/brave still require a browser). The Linux-only
  dead-code warning on `cmd_exists` is gone (cfg-gated to its macOS/Windows
  callers).
- **core**: `serp` bing's browser path makes ONE attempt (not 4) — an empty
  bing page usually means "no results for this query/IP" rather than a
  transient wall (the HTTP fallback retries those), so a no-result bing query
  now falls back to the chain in ~6s instead of burning ~30s in the
  google/brave wall-clearing loop.
- **core/mcp/cli**: OCR-review findings — (1) MCP `webrain_serp` bing now runs
  the pure-HTTP path directly when no Chrome can be attached/launched (the
  shared dispatch previously re-attempted the browser and hard-errored);
  (2) the google/auto no-stealth flag is scoped to the serp call and cleared
  after, so it no longer silently disables stealth_js for later browse/batch/
  scrape calls in the same MCP session; (3) CLI sets `WEBRAIN_NO_STEALTH` for
  the default `serp` invocation and case-variant/`--engine=` spellings, not
  just literal `--engine google|auto`; (4) the guest-Chrome launch message is
  `json_out`-gated (pure-JSON contract); (5) zip extraction rejects Windows
  drive-prefixed absolute paths (`C:/…`) that `Path::join` treats as absolute;
  (6) launch readiness falls back to a port-open probe for non-Chrome engines
  (obscura/lightpanda have no HTTP `/json/version`).
- **docker**: the release build no longer loses the binary — the cargo `target`
  cache mount is ephemeral (its contents never reach the image layer), so the
  binary is now copied out within the same `RUN`, and the target cache is keyed
  by `$TARGETARCH` so multi-arch builds don't mix amd64/arm64 artifacts.
- **core/cli**: the three `if let … && let …` chains (introduced by the clippy
  auto-fix) are rewritten as nested `if let` — let-chains need Rust 1.88 but
  the workspace MSRV is 1.85; the collapsible-if lint is allowed at the one
  retained site with an explanatory comment.
- **core/scripts/ci/docs**: second OCR-review batch — (1) `vault` retries the
  loser-side key read (transient 0-byte/partial file on create-race no longer
  hard-errors); (2) robots.txt `Disallow` matches path+query (RFC 9309); (3)
  2captcha poll is POSTed (key never in a query string); (4) `cdp` close_tab
  holds both locks for the active reassignment (no race), Enter on a form
  dispatches a submit event first (SPA `onSubmit` runs, native submit only if
  not canceled), and print/screenshot get a 120s budget instead of the flat
  30s; (5) `watch` workers get per-worker `out_dir` subdirs even under an
  explicit base, and the ffmpeg fallback uses `-t` (duration) instead of
  `-to` before `-i`; (6) engine-cache version ordering parses the full dotted
  version (`0.9.0` < `0.10.0`) and mac CfT search depth is 6; (7) CLI serp
  error returns `Err` (drops the `--fresh` Chrome) instead of `exit(1)`;
  (8) `check_docs_orphans.py` actually validates `.mdx` files; (9) `release.yml`
  keeps the changelog H1 at the top and tolerates a rejected changelog push;
  (10) `build-skill.sh` pipefail-safe grep, correct pathspec, SKILL.md presence
  check, dist exclusion, and repo-guard ordering; (11) `install.sh`/`install.ps1`
  reject non-executable (HTML-200) downloads (ELF/Mach-O + MZ magic) and clean
  up temp files on any exit; (12) docs landing JS honors keyboard tab selection,
  stops the parallax rAF/listeners when the view is gone, and bails stale
  streamLines runs via the generation token.
- **core/mcp/cli**: `serp` `limit` raised **1..=50 → 1..=100** (pagination
  budget 5 → 10 pages; serpapi already honored 100).
- **core**: `login` — placeholder substitution is single-pass (a username
  containing "PASS" no longer gets corrupted), a missing captcha token bails
  with `waiting_for_human` instead of submitting a guaranteed-403 empty token,
  and the 2FA response reports `totp_filled`.
- **core**: `launch` — the CDP wait loop surfaces an early child exit via
  `try_wait()` (no more misleading 20s timeout), and `service`/`profile` names
  are validated so `/` or `..` can't escape the profiles root.
- **core**: `install` — DLL/backend copy errors propagate (silent broken
  installs are gone), cached engines sort by numeric version (`chrome-99` <
  `chrome-100`), and each download chunk has a 60s timeout.
- **core**: `vision` — embedding responses validate count/values (no more
  panic on `vecs[i]` or silent `0.0` garbage), an empty embed result errors,
  and the vector/caption store is mutually exclusive per id with atomic saves.
- **core**: `crawl` robots.txt now matches the URL path (absolute links were
  silently exempt from `Disallow`), and `reload_hard` drops the non-standard
  `location.reload(true)` boolean.
- **cdp**: the JS Enter fallback submits the form natively (`el.form.submit()`),
  and consent-button quads use `backendNodeId` (the old `nodeId` call always
  failed, so consent dialogs were never clicked).
- **mcp**: `webrain_eval_in_frame`, the batch `op=eval` `js` param, and the
  `drag` x1/y1/x2/y2 params are now in `list_tools` (previously
  undiscoverable to schema-driven clients).
- **core**: `throttle_tick` computes the plain average (the min/max/floor
  clamp chain could produce non-monotonic delays).
- **core**: `visible_text_len` skips `<script>/<style>/<noscript>` bodies
  (their raw JS/CSS no longer inflate the visible-text budget).
- **core**: engine downloads use a per-call unique temp name (concurrent
  installs can't clobber each other's `.part` files) and clean up sidecars.
- **core**: `detect_chrome_error` requires a corroborating interstitial phrase
  for body-only error codes (a title that merely contains e.g. `ERR` is no
  longer misread as a Chrome error page).
- **mcp**: `webrain_watch` runs off the executor thread (`spawn_blocking`) — a
  long watch no longer stalls other MCP requests, and the in-flight session
  table is capped at 64 sessions (evicts the oldest instead of leaking).
- **cli**: `webrain setcookies` accepts both the bare cookie array and the
  wrapped `{"count": N, "cookies": [...]}` shape.
- **core/cdp**: the captcha widget-claim JS returns the result object directly
  — it ended with `JSON.stringify(...)`, so `eval_js` (returnByValue) yielded a
  String and the cross-origin CDP click on the claimed captcha iframe was dead
  code (only the in-page `#cf-turnstile` fallback ran). The trusted iframe
  checkbox click now actually fires.
- **core/cdp**: `ELEMENTS_JS` emits a unique selector per element — id/class
  are CSS-escaped, and id/class-less elements get a body-relative
  `nth-of-type` chain instead of a bare tag name (a bare `input` resolved via
  `DOM.querySelector` to the FIRST match, so `set_file_inputs` could set files
  on the wrong node).
- **core/cdp**: the network block list is re-applied on every navigation —
  `Network.setBlockedURLs` replaces the session list, so a page navigated with
  `disable_resources`/`block_trackers` previously left those patterns sticky
  for every later default navigation.
- **core**: `detect_antibot` now requires TWO corroborating markers for generic
  phrases (`forbidden`, `access denied`, `just a moment`) — a support article
  that merely mentions one is no longer misread as a blocked/challenge page;
  and `crippled` is gated on element-extraction success (an empty `elements`
  from a failed eval can't mislabel a healthy page as a bot-limited shell).
- **core**: the 2captcha proxy is validated up-front (an unparseable URL, a
  missing port, or an unknown scheme fails loudly instead of silently dropping
  the proxy and wasting a paid solve), credentials are percent-decoded, and
  `socks4`/`socks4a` map to SOCKS4 (were mislabeled SOCKS5).
- **core**: `vault::set`/`set_username`/`remove` serialize the read-modify-write
  cycle with an in-process mutex — two concurrent mutations can no longer read
  the same snapshot and have the last `save_entries` drop the other's entry.
- **core**: `launch` waits for the CDP signature (`GET /json/version` →
  `webSocketDebuggerUrl`), not just an open TCP port — a foreign listener that
  grabs the port between check and bind can no longer be mistaken for the
  spawned engine.
- **core/cdp**: the first-attach path is serialized (two concurrent
  `ensure_page_attached` calls could each attach a separate page target,
  creating a duplicate tab and repointing `active`), and `click`/`type_text`/
  `hover` surface a stale-element error instead of a silent no-op.
- **core**: `crawl` fetches robots.txt off the executor with the 30s-timed
  pooled agent — a hung robots server can no longer stall the async worker
  indefinitely (a bare `ureq::get` had no timeout).
- **mcp**: `http_fetch` (fetch/search), `pdf_images`, and `vault::list` run off
  the executor (`spawn_blocking`); serp's `http_search`/`serpapi` and vision's
  `ask_viewport` provider chain are likewise off-executor (up-to-120s blocking
  HTTP no longer ties up a tokio worker).
- **mcp**: serp google's stealth-off is now a per-backend `no_stealth` flag on
  `CdpBackend` — the old `std::env::set_var("WEBRAIN_NO_STEALTH")` from a
  concurrent handler was an edition-2024 data race and permanently disabled
  stealth for every session in the process.
- **core/cdp**: `ELEMENTS_JS`/`LINKS_JS` now live on the `BrowserBackend`
  trait (`browser.rs`) instead of inside the CDP backend — the shared
  `snapshot` path no longer reaches into `backends::cdp`, so any backend can
  supply its own extraction script and the crippled gate sees the trait's
  contract (#38).
- **core**: `login` gate/captcha probe failures are observable — the evaluate
  result is matched and the error is logged (`tracing::debug!(error=…)`)
  instead of being silently dropped behind an `unwrap_or(false)` (#46).
- **core**: `vision::index_current_page` runs the blocking embed/store off the
  executor (`spawn_blocking`) — a large page no longer stalls other MCP
  requests on the tokio worker (#99).

### Security

- **core**: engine archives are extracted with a zip-slip guard — absolute
  paths and `..` traversal entries are rejected, and Unix exec bits from the
  archive are preserved (`chrome`/`whisper-cli` stay executable on Linux).
- **core**: `lightpanda`/`obscura` CDP servers now bind to `127.0.0.1`
  (previously `0.0.0.0` exposed unauthenticated browser control on the LAN);
  Chrome already bound loopback.
- **core**: the 2captcha submit is now a form POST — the API key and proxy
  credentials no longer travel in the URL query string (access-log exposure).
- **core**: vault hardening — `vault.key` is created exclusively with `0600`
  (no world-readable window, no concurrent-run clobber), unreadable keys/index
  errors are propagated instead of treated as "empty" (no silent data loss),
  and `vault.json` writes are atomic (temp + rename).
- **cli**: `webrain upgrade`/`self-update` now verify the downloaded binary's
  SHA-256 against the release's `checksums.txt` and fail closed on mismatch.
- **mcp**: HTTP transport caps the request body (16 MiB) — a huge client
  `Content-Length` can no longer exhaust memory — and `port` args are validated
  with `u16::try_from` instead of silently truncating.
- **installers**: `install.sh`/`install.ps1` download to a temp file, reject
  empty downloads, and atomically move into place (an interrupted download
  can no longer destroy a working install).
- **mcp**: search queries are percent-encoded (space→`+` let `&`/`#`/`%`
  inject parameters or truncate the query), and the `webrain_download`
  `isError` flag reflects the result instead of being hardcoded `false`.
- **cli**: `webrain serp` errors go to stderr with a non-zero exit (scripts
  can detect failures; `--json` stdout stays pure JSON), launch diagnostics
  are suppressed under `--json`, the screenshot filename gets sub-second
  precision, and the PowerShell stop-command escapes `'` in the exe path.
- **installer/port script**: `port_blocklist.ps1` validates hostnames per RFC
  1123, guards against clobbering the blocklist on a truncated response
  (<1000 domains → abort), writes BOM-less UTF-8 (PowerShell 5.1's BOM broke
  `include_str!` exact matches), and retries with TLS 1.2.
- **core**: the TOTP base32 decoder rejects seeds with non-zero trailing bits
  (a malformed key is an error instead of a silently wrong code), and the
  template filler uses two-phase sentinel replacement so a literal `SEL`/`VAL`
  in real values can't corrupt the fill.
- **ci**: third-party GitHub Actions are pinned to full commit SHAs (the
  mutable `stable`/`v2`/`v3`/`v6` refs could be force-moved); Dependabot keeps
  the SHAs updated. `dependabot.yml` no longer references the nonexistent
  `dependencies` label (Dependabot won't create it — the PRs were silently
  skipped or unlabeled).
- **installers**: `install.sh`/`install.ps1` verify the downloaded binary
  against the release's published `checksums.txt` before installing — a
  tampered release/mirror/MITM fails the check instead of silently installing
  arbitrary code (release.yml already publishes the checksums).

### Docs

- **docs/landing**: coverflow cards render in the correct order (`--card`
  indices were inverted), hovering the coverflow pauses the transcript groups
  too (not just the cards), the no-JS fallback shows the benchmark comparison
  via a `--fill` custom property, and `bar-fill` reads `var(--fill, 0)`.
- **docs/landing**: `runPlayground`'s async continuations are generation-
  guarded (a stale run can no longer reveal a card after reset), the
  IntersectionObserver callback is idempotent (no double-reveal flash), the
  no-IO fallback no longer flashes content hidden→shown, and the install-tab
  demo stops auto-cycling once the user clicks.
- **docs/landing**: `h1 .w` `will-change` is scoped to `prefers-reduced-
  motion: no-preference`, and `.try-input` gets a `:focus-visible` ring.
- **docs/logo-nav**: the injected script appends to `document.head` (with a
  `documentElement` fallback), the nav bindings react to keyboard (`Tab`
  counts as a user click so the poll doesn't steal focus), and the loader
  bails out early once the block is settled.
- **docs/config**: commitlint's type/scope overlap is documented as deliberate
  (the `.md`-scope templates and the `docs` type intentionally overlap) so a
  future reader doesn't "fix" it (#7).
- **docs/script**: `port_blocklist.ps1` documents its alphabetical crop to the
  3500-slot blocklist cap (#27).

### Docs (landing + README + guides)

- **docs**: landing gains a cosmic starfield background (galaxy, re-tuned from
  a stars.js concept to the electric-cyan/OLED palette) — twinkling white +
  cyan stars, three slow orbit "node" dots, a rare shooting star, masked to
  fade below the fold. Pure CSS motion (opacity/rotate) gated behind
  `prefers-reduced-motion: no-preference`; built from DOM spans so the
  Mintlify custom-page sanitizer keeps it (a `<canvas>` gets stripped); never
  runs on phones; self-healing like the rest of the motion layer.
- **docs**: the SERP showcase is now capability-honest (per the SERP claims
  review): the demo runs `engine=duckduckgo` (which genuinely reproduces the
  shown results over plain HTTP) instead of claiming `auto` fetches google in
  parallel; the "3 engines, no browser at all" stat is now "2 browserless by
  default (duckduckgo · bing)"; the copy notes `auto` is duckduckgo + bing in
  practice.
- **docs**: `AGENT_DECISION_GUIDE` SERP row fixed — `engine=auto` fires the
  HTTP engines (ddg · bing · google · brave) concurrently; google/brave only
  use the browser path when requested explicitly (`engine=google`/
  `engine=brave`), matching the code (was: "google joins via the browser
  path" for auto, which is not implemented).
- **docs**: README tool table now lists all **16** tools (added `webrain_serp`),
  plus a structured-search feature bullet, `webrain serp` CLI entry, and a
  duplicate Docker-prereq line removed; landing "fifteen" → "sixteen".
- **mcp**: the embedded `AGENT_GUIDE` (served by `webrain_guide`) now says
  **16 TOOLS** and drops `webrain_eval_in_frame` from the numbered list —
  it's a legacy dispatch-only executor that was never registered in
  `list_tools()`, so the guide now matches the actual `tools/list` surface.
- **docs**: landing gains a "skills & recipes" section (the in-repo
  `skills/webrain/` playbook: router skill, workflows, prompts, references)
  and a 6th real-run playground preset ("Real run · drone build" — a 1m43s
  DeepSeek session: `webrain_serp` discovery → `webrain_batch` 6-source fetch
  → synthesized build guide); the capabilities-bento stat "15 MCP tools" is
  now "16" (the last stale count).
- **docs**: P0 marketing-honesty pass — the "16 intent-based tools" cell now
  shows all 16 chips (added the missing `serp`); the "63 legacy one-action
  aliases" claim (the code has 53 dispatch arms / 16 registered) is now
  number-free and truthful; hero lede "beat captchas" → "clear bot gates"
  (native path clears non-interactive gates; interactive ones need a human);
  playground demos labeled illustrative (drone = the real 1m43s run).
  Art-directed design references for Hero / Proven on real jobs / the
  capabilities grid saved under `design/landing/` (not yet wired into the
  page — they match the live tokens).
- **docs**: the "Proven on real jobs" section gains a "Real operations, end
  to end" block — two full agent jobs as bento cards: the live marketplace
  hardware-buy (16 tool calls · 0 challenges · 100% price match · ~$0.04,
  verdict Acer Helios 16 AI @ 3.699 €) and the multi-source drone-build
  research (2× serp · 6 sources · 1m43s · 12-part plan). Reuses the existing
  `.shell` scroll-reveal, so they animate with the same anime.js motion as
  the rest of the page.
- **docs**: landing "massive powerful" pass (v4.3) — hero gains a living
  neural-web spider network behind the terminal coverflow (sanitizer-safe
  `<path>`/`<rect>` rings + spokes + glowing nodes, two packets travel the
  rings via `anime.path`, reduced-motion keeps a static hairline
  constellation); each hero workflow terminal now carries the brand-identity
  TOOLS rail (`navigate`…`vision`, lit per transcript, JS-injected,
  self-healing); the skills section moves from a fourth bento to an
  asymmetric "router hub" layout (prompt → decide → browser/extractor
  route-map with traveling packets, three cells stacked beside it); the CTA
  band gains a converging particle stream (pure CSS, reduced-motion-safe).
  Copy pre-flight: zero visible em/en dashes (Mintlify smartypants turns
  `--op` into `—op` — the CLI command is now rendered as a JSX string), and
  metadata lines rationed to ≤1 middle-dot.
- **docs**: docs-accuracy audit against the 16-tool surface — `quickstart`,
  `mcp/cursor`, `guides/agent-decision-guide`, and `concepts/runtime-flow`
  stale "15"/"63-tool" counts → 16 (added the missing `webrain_serp` row to
  the agent-guide table); `reference/cli` drops the non-existent
  `webrain snapshot` example and the false click-with-`selector` claim
  (click is index-based; selectors live on `observe what=html` / `extract
  mode=schema` / `interact action=wait`); `reference/environment` adds
  `SERPAPI_API_KEY`, `WEBRAIN_2CAPTCHA_KEY`, `OPENROUTER_API_KEY`,
  `WEBRAIN_NO_STEALTH`, `WEBRAIN_STEALTH_NOISE`, and `EMBED_MODEL` /
  `EMBED_API_KEY`; `AGENT_DECISION_GUIDE` tool dialect modernized to the
  consolidated names (legacy one-action names still dispatch); unreferenced
  `benchmark-art.png` + `mcp-browser-demo.gif` removed; `.mintignore`
  completed with `IMPROVE_PLAN.md` + `SERP_CLAIMS_REVIEW.md`.

## [0.7.3] - 2026-08-15

> Google guest SERP flow via direct search URL and pagination.

### Added

- **core**: serp **google guest flow = direct search URL + pagination** — the
  browser path navigates straight to `engine_url`'s `/search?q=..&start=..&num=..`
  (no homepage→type→submit) and merges `start=(page*10)` pages exactly like
  `http_search`, so `--limit 20` / `--page 2` return more than one 10-result
  page (dedupe + renumber + truncate). Walled `/sorry` pages add nothing → stop
  early → the existing retry/fallback chain takes over.
- **core**: SERP **consent-dismissal latency fix** — `consent_button` now runs a
  cheap DOM `querySelector` gate (known consent containers) before the expensive
  `Accessibility.getFullAXTree` walk, and `dismiss_google_consent` fast-polls
  (150ms, ≤1.2s) firing the TRUSTED click the instant the overlay renders.
  Previously a no-consent page paid 12 × getFullAXTree ≈ **42s**; now ~1.2s max.
  Also cut the google results wait beat to 1.2s (navigate already waits for
  interactive). Verified: `serp --engine google --limit 10` ≈ **6s / 10 results**
  (was ~45.5s).
- **core**: serp **google/brave pagination = sequential page turns** (direct
  `/search?q=..&start=..` / `offset=..` URLs, merged like `http_search`). Page
  turns are paced (~0.5-0.9s) rather than fired in parallel tabs: Google walls
  simultaneous `/search` requests from one browser, so multi-tab pagination
  returned FEWER results (measured 12 vs 30 sequential) — sequential pacing
  wins on results. Keeps the fast consent gate + trusted flow. Bounded by
  `max_pages` (≤4 pages). Verified: `--limit 30` ≈ 30 results / 13.5s on a
  clean IP.
- **core**: **brave guest-browser flow parity with google** — brave now runs
  the same multi-tab trusted flow (consent dismiss incl. OneTrust gate, humanize,
  walled-IP retry loop, `offset` pagination for limit > 10). Previously brave
  rendered a single page with no consent handling → 0 results on a consent /
  PoW-CAPTCHA wall. Note: brave PoW-captchas flagged IPs ("Verify you're not a
  bot") — same class as google `/sorry`; the retry/fallback chain handles it.
- **core**: fix **brave SERP parse** — Brave's current title link is the first
  `a[href]` in `.snippet` with the title text in a nested `.title`/`h2`/`h3`;
  the old `a.title, h2 a` matched nothing → 0 results on every brave page even
  when results rendered. Added `brave_parse_typed_results` regression test.
  `wait_for_results` also dropped its `innerText>500` shortcut (a captcha/consent
  wall has >500 chars of body text → it bailed before real results rendered) and
  the selector-poll budget is now 21s so Brave's PoW captcha has time to
  auto-resolve in the browser. Verified: `serp --engine brave --limit 5` ≈
  **5 results / 10.6s**.
- **cli, mcp**: **brave guest auto-launch** — brave now auto-launches guest
  Chrome on 9222 like google (ddg/bing stay pure HTTP, no browser). MCP
  `webrain_serp` routes google|brave through the guest-browser backend
  (auto-launch on connect failure; google sets `WEBRAIN_NO_STEALTH=1` like the
  CLI), while ddg|bing|auto stay HTTP; tool descriptions + browser-required
  guards updated.

- **cli**: `webrain launch` with no args opens Chrome in **GUEST MODE**
  (`--guest`) at google.com — a clean, ephemeral session with no profile state
  (no bookmarks/sign-in/history, nothing persisted). The **serp google
  auto-launch** (fresh + warm 9222) also uses guest mode now
  (`launch_chrome_guest`) — a fresh ephemeral session every run, consent modal
  always renders; the warm guest stays alive on 9222 for its in-memory session.
  `--stealth` is a no-op (the launch-flag stealth was removed — detectable
  fingerprint). Bare `webrain` (no args) keeps the MCP stdio default (Docker's
  `ENTRYPOINT ["webrain"]`); explicit `webrain launch <service> <profile>`
  keeps the persistent-profile CDP launch (the `webrain login` flow). All MCP
  configs/docs/Docker pass `mcp` explicitly, so they're unaffected.
- **core**: **trusted-commands-only google browser flow** — the serp google
  path no longer injects stealth JS (`WEBRAIN_NO_STEALTH=1` skips
  `stealth_js`) and runs **zero `Runtime.evaluate`**: page-JS polls (readyState,
  wall/consent state, on_results, organic count) are gone (fixed beats /
  `Page.getFrameTree` / the parse itself), the in-page 2captcha solve is
  removed, and element discovery now uses the **DOM + Accessibility domains**
  (`DOM.querySelectorAll`→`getContentQuads`, `Accessibility.getFullAXTree`→
  `backendDOMNodeId`→`getContentQuads`) while all interaction stays **trusted
  `Input.*`** (mouse moves, clicks, `mouseWheel`, per-key `dispatchKeyEvent`
  typing). New trait primitives with defaults: `element_center`, `consent_button`,
  `current_url`, `type_focused`. Guest launch remains google-only. Verified:
  `serp --engine google` returns real results over the trusted flow.
- **core**: SERP market defaulting — `engine_url` pins an **en-US market**
  when no `region` is given instead of letting the engine GeoIP the request (a
  localized IP turned `tokio rust` into Czech/Italian/Greek travel or banking
  pages). Per-engine locale params now always sent: ddg `kl`, bing
  `mkt`/`setlang`/`cc`, google/brave `hl`/`gl`/`lr`. Note: engines that
  GeoIP-lock a flagged/rotating IP still localize regardless of params — route
  through `--proxy <clean-IP>` for deterministic markets (the open-serp model).
- **core**: SERP limit respected per engine — `engine_url` takes `limit` and
  requests it (bing `count`, google `num`) instead of hard-capping at 10. Bing
  `first` is sent only past page 0 (open-serp rule: bing ignores a custom
  `count` while `first` is present). `http_search` now merges consecutive pages
  (bounded, with a no-progress stop guard) so `limit` > ~10 is honored where
  engines paginate. Note: bing/ddg cap anonymous requests at ~10 and ignore
  `count`/`first`/`s` on a GeoIP-locked IP — route `--proxy <clean-IP>` for
  larger limits and deterministic markets.
- **cli**: `webrain serp` **default = warm persistent profile + session** (the
  skill's real google-bypass path) — the auto-launched Chrome now stays alive on
  `9222` between runs (`std::mem::forget` the launch handle so `Drop::kill()`
  never runs), warming consent/session cookies into a trusted Google profile.
  `--fresh` becomes the explicit opt-out for deterministic consent every run.
- **cli**: `webrain serp --fresh` (google) — always launches a **brand-new
  profile + cookies** on a free port (never attaches a warm browser), so the
  consent modal always renders and is always dismissed before the humanized
  flow (deterministic anti-bot; a stale profile's cookies are never trusted).
- **core**: google browser path — browsemind-parity anti-bot hardening:
  - **Consent dismissed by a TRUSTED CDP click**, language-independent
    (browsemind `ConsentManager` recipe): phase 1 matches accept/reject buttons
    by a broad multilingual list (never "Sign in"/"Σύνδεση"), phase 2 falls back
    to the last button in `[role=dialog]` (Google's accept is last). Verified
    live: clicks "Tout refuser" / "Απόρριψη όλων" in any locale.
  - **Human-like behavior = browsemind's**: trusted CDP `Input.dispatchKeyEvent`
    per-key typing (NOT `Input.insertText` — a paste/IME insert with no
    keydown/keyup, flagged as non-human), trusted `Input.dispatchMouseEvent`
    moves before/during/after consent + into the search box, and randomized
    delays (`jitter()`, 40-120ms keystrokes / 1-2s reads) instead of fixed ones
    (fixed timing is a fingerprint).
  - **Plain Chrome launch** for google (no `--disable-blink-features=
    AutomationControlled` suppression flags — detectable; CDP-level masking
    covers webdriver). No hard-reload after navigate (bot pattern + doubled
    requests). Retries run in a FRESH TAB.
  - **False-success guard**: a walled `/search` (0 organic `#rso h3`) is no
    longer reported as results (the old fake "Gmail" artifact); it tries one
    direct `/search?q=` then falls back honestly.
  - **`--hold`** keeps the launched Chrome open after the search so you can
    watch it (press Enter to close).
  - **`--stealth`** is now a NO-OP — the `--disable-blink-features=
    AutomationControlled` launch flags were removed (Chrome shows an
    "unsupported command-line flag" warning banner for them, a visible
    fingerprint). All automation masking is CDP-level
    (`attach_and_init`'s stealth_js).
  - **Trusted scroll**: `CdpBackend::scroll` now dispatches a real CDP
    `Input.dispatchMouseEvent mouseWheel` (isTrusted=true) instead of JS
    `window.scrollBy` — every google human-like action is now trusted CDP input,
    no JS-driven actions remain in the flow.
  - **Auto-generated UA**: the HTTP engine headers derive `User-Agent` +
    `sec-ch-ua` from the REAL installed Chrome version (`chrome --version`,
    timeout-safe, cached) instead of a stale hardcoded `Chrome/145` — no
    forged-version fingerprint tell. The browser path already auto-generates
    its UA (no `Network.setUserAgentOverride`).
- **core, cli**: `--remote-debugging-pipe` support (`--fresh --pipe`) — launch
  google via CDP-over-stdin/stdout with NO listening debugging port (the open
  port is the automation fingerprint Google walls on `/sorry`). `connect_pipe`
  shares the WS payload-channel abstraction. NOTE: Chrome's pipe CDP is broken
  on Windows ("Remote debugging pipe file descriptors are not open") — works on
  Linux/macOS; on Windows the flow falls back to the other engines.
- **core**: `connect_default` treats an empty `CDP_URL` as unset (falls back to
  `9222`) so a warm persistent session is actually re-attached instead of the
  caller wrongly re-launching into a busy port.
- **core, cli**: optional 2captcha CAPTCHA solving (open-serp recipe) — new
  `webrain_core::captcha` module (ureq only, no new dep): extract `data-sitekey`
  + `data-s` from a Google `/sorry` wall, solve via `2captcha.com` with the same
  proxy, inject the token + `submitCallback()`. Gated by the `WEBRAIN_2CAPTCHA_KEY`
  env var; a failed solve falls through to the existing retry/fallback.
- **core**: serpapi.com Google provider — the standard `SERPAPI_API_KEY` env var
  routes google through the paid serpapi API (`/search.json`, engine=google),
  honoring `num` up to 100. **Tried first when `limit > 10`** (the free engines
  cap at ~10/page, so a high limit is best served by serpapi); a fallback for
  `limit <= 10` and in `auto`/fallback chains. Unset key / quota / 4xx degrades
  to fallback. Pure JSON parser is unit-tested.
- **core, cli, mcp**: per-request proxy for the SERP API — `webrain serp ... --proxy URL` and `webrain_serp`'s `proxy` param route traffic through an HTTP(S)/SOCKS proxy (e.g. `http://user:pass@host:port`). HTTP engines (duckduckgo/bing/google/auto) get a proxied `ureq` agent; the google browser auto-launch bakes `--proxy-server` into the launched Chrome so the humanized flow egresses through the proxy (IP rotation on walled IPs). An attached CDP engine keeps whatever proxy it was started with.
- **docs**: landing page (`docs/index.mdx`) bug fix + marketing sharpening:
  - **First-load flash fix** — the hero entrance now runs exactly once. When
    Mintlify's React shell re-renders after hydration and wipes the
    DOM-injected word spans, the animation layer silently re-wraps and restores
    the visible state instead of re-hiding and re-animating (the "page reloads
    2-3 times" flash). Scroll reveals also never re-hide nodes already in the
    viewport after a re-render.
  - **Verified proof band** — "Proven on real jobs." stats with real, auditable
    numbers: 407 unique products in ~17 tool calls (~46K tokens), 132 products
    in one parallel batch call, 3 browser engines, 0 runtime deps (one ~22 MB
    Rust binary).
  - **Game-changer copy** — hero lede now leads with the one-binary story
    ("Scrape, beat captchas, and transcribe videos, all on your machine"),
    eyebrow rationed to one separator, and the capabilities bento carries
    verified specifics (reCAPTCHA + no Python sidecar, offline whisper + local
    vision, Lightpanda ~2-4 s/page).
  - **Watch video preset** — the "Try the agent" playground gained a 4th demo
    (`webrain_watch`): bundled ffmpeg/yt-dlp/whisper → timestamped transcript
    → 12 frames + local Qwen3-VL-2B visual summary, all offline.
- **mcp**: `webrain_interact` `action` now advertises `drag` (trusted
  slider/drag CAPTCHA solving, `webrain_drag`) in the schema enum — the 0.6.2
  capability was implemented in `map_surface`/`call_tool` but never exposed to
  MCP clients, so no agent could discover it.
- **docs**: `reference/tools.mdx` table now shows the real selector enums
  (`what`/`action`/`op`/`mode`/`engine`) instead of legacy executor names
  (e.g. `extract_json`, `pdf_page`, `list_session`, which are not valid
  selector values and errored as `Unknown tool`), and gains a
  `webrain_drag` accordion.
- **core, mcp, cli**: structured SERP API — `webrain_serp` returns **typed**
  results (`{position,title,url,domain,snippet}`) instead of a raw results
  page. Engines: `duckduckgo` (default) · `bing` (plain HTML over the pooled
  no-browser HTTP agent) · `google` (JS-gated — browser path, see below) ·
  `brave` (JS SPA — renders in the
  connected CDP engine, works on Chrome/obscura/lightpanda) · `auto` (fetches
  all HTTP engines concurrently, merges + dedupes). Built-in recommended
  features: provider fallback (`fallback`), URL dedupe, pagination (`page`),
  safe search (`safe`) + region (`region`, e.g. `us-en`/`gr-el`), `request_id`
  + `ms` in the reply, retry with backoff (`retries`). New CLI:
  `webrain serp "query" [--engine …] [--limit N] [--page N] [--safe]
  [--region R] [--json] [--headless]`. MCP surface: `webrain_serp` (guide + tools
  reference updated). Reference/inspiration: the standalone `rust-serp-api`
  reference app, folded into webrain's single transport instead of a second
  HTTP server.
- **core, cli**: Google SERP over the browser path returns real results.
  `google` is JS-gated over plain HTTP (Google serves a CAPTCHA "unusual
  traffic" wall → `skipped: google`), so `webrain serp --engine google`
  auto-launches a **persistent-profile** Chrome (AppData `profiles/serp/google`,
  `--headless` for headless) when none is attached, then drives the homepage →
  hard-refresh → type → submit flow like a real user:
  - **Hard refresh first** (`Page.reload ignoreCache`, Ctrl+Shift+R) — drops
    the anti-bot state the `/sorry` wall sets, so even a fresh profile can get
    real results.
  - **Humanized event order**: navigate → wait `readyState==="complete"` →
    synthetic mousemove/down/up + hesitant scroll → consent dismiss (localized
    Reject-all/I-agree) — human events fire *after* load, never during it.
  - **Per-keystroke typing** (`type_text_delayed`, ~70 ms/char; Google flags a
    whole-string `insertText`) and an **eased/jittered mouse travel**
    (`mouse_move_human`) before the trusted click of the language-independent
    submit button.
  - **Stability wait** — `#rso h3` count flat across 3 polls, so the parse
    never captures a half-streamed 1-result page; click-until-navigation +
    dead-end guard bound the failure path (51s → ~20s).
  - In-parse href dedupe (nested `div[data-hveid]` previously collapsed the
    result set down to 1); 4× retry absorbs Google's intermittent IP CAPTCHA.

### Fixed
- **core**: SERP results decode as UTF-8 — `serp_http_get` now reads raw bytes +
  `String::from_utf8_lossy` instead of ureq's charset-header-driven
  `read_to_string`, which mis-decoded (latin-1) every non-ASCII char into
  mojibake (`–` → `ΓÇô`). All engines serve UTF-8, so the lossy decode is
  always correct; API/JSON consumers now get clean text (a legacy console/pipe
  may still render UTF-8 as glyph soup — use `chcp 65001` or a UTF-8 terminal).
- **core**: no more transient Chrome on HTTP serp runs — removed the
  `chrome --version` UA probe (`chrome_ua_version` + `parse_chrome_ver`) that
  spawned a visible Chrome window (with crashpad children) on every
  duckduckgo/bing/auto invocation. UA/sec-ch-ua now use a static, internally
  consistent `CHROME_UA_VER` constant: the probe's "real" version never matched
  webrain's engine (Chrome for Testing, not system Chrome), and the HTTP path's
  rustls TLS is identifiable regardless of UA. Also speeds up every no-browser
  SERP call (no spawn + 5s watchdog).
- **core**: serp **brave pagination fixed** — Brave's `offset` is page-indexed
  (0, 1, 2, ...), not result-indexed: its own Next link is `offset=1` from
  `offset=0`. The old `offset=page*10` (e.g. `offset=10` for page 1) landed on a
  nonexistent page that Brave answers with a "no results" page, so `fresh==0`
  stopped the loop at one page (21 results). Now `offset=page`; verified:
  `--engine brave --limit 50` returns 50 results across 3 pages (fresh 21+20+15).
- **core**: serp debug logs name the real engine and brave skips the consent
  poll — the shared google/brave `browser_search` path hardcoded "google" in
  the `consent dismiss` / `serp page` trace labels (misleading under
  `--engine brave`), and it ran `dismiss_google_consent` (≤1.2s poll) on a
  path that never shows a consent modal. Logs now emit `engine=brave` /
  `engine=google`, and consent dismissal runs for google only.
- **mcp**: removed dead `legacy_tool_schemas()` — ~748 lines of
  `#[allow(dead_code)]` JSON schema data superseded by the consolidated
  16-tool surface (`tools/list` already returns `list_tools()`; legacy names
  still dispatch via `map_surface()` → executor arms, which are untouched).
  Tool surface and dispatch are byte-identical.
- **core**: serp/engines comments trimmed to `ponytail:`-style one-liners
  (CHROME_UA_VER, brave offset, consent gate, brave-offset test).

## [0.6.2] - 2026-08-12

> Rebuilt documentation landing page.

### Added

- **docs**: landing page (now `docs/index.mdx`, served at `/`) rebuilt with a
  massive motion + sections upgrade:
  - **Try the agent** playground — a live scraper-LLM demo: preset workflows
    (Scrape prices / Auth + Turnstile / Batch interact) or a custom
    plain-language prompt; the agent loop streams (`webrain_navigate` →
    `observe` → `extract autoschema` → `extract schema`) into a JSON result
    card, powered by anime.js.
  - **You say / webrain does** — prompt→tool dispatch rows (grounded in the
    agent decision guide) linking to `/guides/agent-decision-guide`.
  - **Benchmark** section — animated counters (42 products in 1.4s, 3 engines,
    16 tools, up to 100× faster) + the extraction benchmark art.
  - Hero choreography — word-split headline reveal, staggered entrance
    timeline, typed install command (per-OS), all via
    `docs/styles/landing-anim.js` (self-healing against React rebuilds;
    additive/SEO-safe; `prefers-reduced-motion` respected).
  - Headings now render in Geist (Mintlify forces Inter on `h1`-`h6`; overridden
    scoped under `.landing`).
  - Landing moved `landing.mdx` → `index.mdx` and nav points to `index` so the
    landing serves at `/`.

- **docs**: capabilities bento ("Everything an agent needs to read the web.")
  upgraded with richer content and per-cell motion:
  - Seven asymmetric cells (span-2 + 1, 1+1+1, 1 + span-2) covering the 15
    intent-based tools, structured extraction, stealth login, challenge bypass,
    crawl-at-scale, read-anything, and local-AI engines.
  - Per-cell anime.js entrance layered inside each card: icon pop
    (`chip-ico`, scale 0.4→1 + rotate −90°→0, `easeOutBack`), then a staggered
    cascade of capability tags (`cap-tags` / `tool-chip`) and the
    `agent → navigate → observe → extract → JSON` agent-flow mini-line, then the
    crawl spiderweb SVG stroke-draws itself (path-based, dasharray/dashoffset).
  - Art + gradient cells: `core-art` dims the flow-art texture behind
    Read-anything; `core-grad` adds an animated drifting radial gradient to the
    two span-2 cells; hairline `shell` spotlight border on hover.
  - Capability tags per cell (autoschema/regex/table/jsonld/bm25, AES-256-GCM/
    TOTP/cookie transfer, cloudflare_challenge/blocked/captcha, batch/spider/
    sitemap/scan, PDF/video/downloads/JSON-LD/HTTP, whisper-cli/Qwen3-VL-2B)
    linking to `/reference/tools`.
  - Spiderweb rendered with `<path>` elements only (Mintlify's sanitizer strips
    `<circle>`/`<line>`; `<path>` survives — proven by the existing checkmarks).

- **docs**: new "One loop, every site." section — a living SVG circuit of the
  agent core loop (ask → navigate → observe → decide → extract), animated with
  anime.js:
  - Five arc segments draw themselves in sequence on scroll into view
    (`strokeDashoffset`), then the hub rings and inner ring join the draw.
  - A particle travels the closed ring continuously via `anime.path()`
    (motion-path following: `translateX`/`translateY`/`rotate`), with a
    slower counter-rotating particle on the inner ring.
  - The arriving tool node lights up as the particle passes (anime
    `onUpdate` progress → segment → node `.lit` highlight).
  - Conic `loop-radar` CSS sweep behind the circuit; reduced-motion keeps the
    circuit fully drawn and static (additive/SEO-safe, like every section).
  - All geometry is `<path>` only (sanitizer-safe); node chips are HTML
    absolutely-positioned over the SVG so labels stay crisp at any width.
- **docs**: setup-steps connector — a dashed hairline across Install →
  Connect → Ask draws on scroll and runs one glowing packet across it
  (`anime.path`), tying the three step cards into a single flow.
- **core**: trusted `drag` (slider/drag CAPTCHAs — press → move with the button
  held → release; crosses cross-origin iframes) and `eval_in_frame` (CDP
  isolated world inside a src-matched iframe — reads reCAPTCHA/hCaptcha/Turnstile
  puzzle geometry parent JS can't reach). Exposed as `webrain_drag` /
  `webrain_eval_in_frame`.
- **core**: reCAPTCHA v2/enterprise anchor fix — the checkbox sits at the
  anchor's top-left (~27,37), not the center; a `mouseMoved` now precedes every
  CDP click so modern widgets accept it as trusted.
- **core**: `webrain_vision` op=ask — screenshot the viewport or a clip region,
  ask the bundled local Qwen3-VL (or the cloud chain), return the answer; batch
  tiles in ONE request (numbered 1..N); `scale` upscales small captcha tiles the
  2B model misreads. Offline caption index (keyword top-k, no embedding model)
  added.
- **core**: warm llama-server singleton — no ~90s cold load per vision call;
  provider failover OpenRouter → OpenAI → Fireworks → Groq → local at a shared
  choke point with one retry (surfaces the API's own error body).

### Changed

- **core**: `screenshot_clip` gained a `scale` param (high-res crop pass); vision
  callers route through the shared provider-failover/retry post.
- **skill**: `skills/webrain/` restructured into a progressive-disclosure router —
  `SKILL.md` (identity, mandatory rules, routing table) + new `references/`
  (`core-rules`, `browser-selection`, `challenges`, `profiles`, `extraction`,
  `anti-patterns`), `workflows/protected-site.md`, and `evals/README.md`.
- **docs**: Mintlify nav reorganized around intent — new **Agent** group
  (`agent/protected-sites`, `agent/session-strategy`, decision guide) and new
  Concepts pages (`concepts/profiles`, `concepts/sessions`). Agent decision
  guide, browsers/challenges/runtime-flow concepts, troubleshooting, README,
  AGENTS.md, and the binary `AGENT_GUIDE` all re-centered on the
  persistent-profile + real-Chrome + session model (browser identity, profile,
  and session are execution state).
- **docs**: Obscura v0.2.0 rendering reflected everywhere — render builds
  screenshot + PDF (raster-backed) natively; no-render builds and lightpanda
  still have no paint engine; interactive Material and interactive challenges
  still need real Chrome.
- **cli**: `webrain doctor` no longer probes for a Python sidecar (removed the
  `python -c "import playwright, undetected_playwright"` check and its
  `stealth_solve` line).
- **mcp**: `webrain_guide` (AGENT_GUIDE) challenge section rewritten — native
  `webrain_session(op=login)` profile/login flow replaces the Python sidecar as
  the documented challenge fix; interactive CAPTCHAs need a human in the headed
  browser.

### Removed

- **scripts**: `scripts/stealth_solve.py`, `skills/webrain/scripts/stealth_solve.py`,
  and `skills/webrain/scripts/preflight.py` deleted — the Python stealth sidecar
  architecture is gone (no Python in the repo). Challenge handling is native
  (vault + TOTP; `wait_out_challenge` poll+reload in `login.rs`/`launch.rs`).

## [0.6.1] - 2026-08-09

> RustCrypto dependency stack upgrade.

### Changed

- **deps**: RustCrypto stack upgraded together (sha1 0.10→0.11, sha2 0.10→0.11,
  hmac 0.12→0.13, aes-gcm 0.10→0.11, getrandom 0.2→0.4) — they share the `digest`
  trait and must move as one. `getrandom::fill` replaces `getrandom()`.
- **deps**: lopdf 0.41→0.44; GitHub Actions bumped (checkout 7, upload-artifact 7,
  download-artifact 8, sticky-comment 3).
- **deps**: Dependabot enabled — weekly version-update PRs for cargo + GitHub
  Actions; security alerts + automated security fixes on.
- **ci**: changelog gate no longer blocks dependabot PRs (skipped when the actor
  is `dependabot[bot]`).
- **chore**: repo security hardening — branch protection on `main` (required PR +
  CI checks, linear history, no force-push), squash-only merging, auto-merge +
  delete-branch-on-merge, CodeQL scanning.

## [0.6.0] - 2026-08-08

> Docs synced to the 16-tool intent-based MCP surface.

### Added

- **docs**: tool surface synced to the **16-tool intent-based surface** — the
  Mintlify site (overview, quickstart, browsers, runtime-flow, scrape-at-scale,
  structured-extraction, troubleshooting, CLI reference) now teaches the
  consolidated `observe` / `interact` / `extract` / `crawl` / `scrape` / `pdf`
  tools, plus a new **`webrain_watch`** guide page
  (`docs/guides/watch-videos.mdx` — transcript + frames + vision fusion,
  `webrain install watch` / `install vision` bundles, STT env vars) and
  `webrain_batch` `op: eval`.
- **docs (SEO/AI discoverability)**: new **Agent Decision Guide**
  (`docs/guides/agent-decision-guide.mdx`), **MCP client guides** (`mcp/server`,
  `mcp/claude`, `mcp/cursor`, `mcp/copilot`), and honest **comparison pages**
  (vs Playwright, Browser Use, Firecrawl, Crawl4AI); canonical **16-tool**
  terminology in overview/quickstart; stronger page descriptions; `llms-full`
  enabled in `docs.json`; `.mintignore` hygiene (audit file + `arch_diagram.mmd`).
- **docs (landing page)**: custom **landing page** for the docs site
  (`docs/landing.mdx` — `mode: custom`, dark-tech taste design, asymmetric
  hero, 16-tool bento, engines, terminal + pipeline visuals as SVG in
  `docs/images/landing/`; styles in `docs/styles/global.css` scoped under
  `.landing`). Served at `/` by making it the first page in navigation — the
  hosted build ignores the `landingPage` config key because the Mintlify
  dashboard re-serializes `docs.json` and drops unknown keys.

### Changed

- **style**: cargo fmt — line-wraps long `surface_tests` assert calls and
  collapses a double blank line in `call_tool` (no logic change).
- **style**: cargo fmt on the watch batch — collapses the
  `llama_vision_endpoint` signature, wraps `whisper_thread.join()`, and expands
  the `whisper_source` if-chain (CI `cargo fmt --check` gate).
- **PixelRAG vision model migration** (`webrain_core::vision` + `webrain_vision_index`):
  the vision-embedding fallback (`Qwen3-VL-Embedding-2B` @ local vLLM:8000, GPU-only)
  is replaced by the **bundled local vision model** (`Qwen3-VL-2B` via llama-server,
  `webrain install vision`). `index_current_page` now captions the captured tiles in
  one batched chat call (`vision::describe_tiles`, reusing the watch llama-server
  spawn) and returns the page description as `vision`. Embeddings still power cosine
  retrieval; the local vision model supplies the real understanding.
- **watch resilience** (`webrain_core::video`): frame vision now falls back
  from a configured cloud provider to the bundled local Qwen3-VL when the cloud
  API errors (429/5xx) instead of failing the whole watch — the fallback was
  previously key-presence-only, so a rate limit killed vision even with the
  local model installed. Cloud whisper STT likewise tries every configured
  provider in order (Groq → OpenAI → Fireworks) on error, not just the first
  key set (`stt_providers`; `stt_provider` narrowed to a `#[cfg(test)]` helper).
- **captcha solve loop** (`webrain_solve_captcha` tool + `video::solve_captcha`):
  screenshots the exact viewport at scale 1 (so vision pixels == click pixels),
  uses the bundled local Qwen3-VL-2B to locate a reCAPTCHA checkbox, and clicks
  it via trusted CDP `click_coords`, looping until solved/puzzle/timeout.
  `--image-min-tokens 1024` added to the llama-server spawn for coordinate
  grounding. Verified live: clicked Google's `/sorry` checkbox and advanced it
  to the image puzzle (checkbox stage solved; image grids return `puzzle`).
- **offline tile vision** (`webrain_vision` + `vision::index_current_page`):
  the tile index no longer hard-fails when no embedding backend is configured
  (was `401` without an `EMBED_URL` key). It now falls back to **per-tile
  captions** from the bundled local Qwen3-VL (`VectorStore` gains a text store +
  keyword `retrieve`), so `webrain_vision` works fully offline. Captions are
  fetched in **batched groups** like `watch` batches frames (numbered per-tile
  answers, `parse_numbered`) — one llama-server spawn for all tiles.
- **captcha solver hardened + generalized** (`webrain_core::video`,
  `webrain_core::backends::cdp`, `webrain_vision`):
  - **trusted clicks register now** — `dispatch_click` sends a `mouseMoved`
    before press+release (reCAPTCHA v2/enterprise silently ignored a
    press+release with no prior pointer position — the cause of every "fake"
    click); `wait_turnstile_token` clicks the checkbox **top-left offset**
    (27,37), not the iframe center (center is the label text).
  - **empty captions root-caused** — `--image-min-tokens 1024` made every image
    ≥1024 tokens, so a 4-tile batch overflowed the `-c 4096` context and
    llama-server rejected every request; context is now `-c 16384` and vision
    errors surface instead of returning `" |  |  | "`.
  - **generic solver** — `solve_puzzle` is provider-agnostic: isolated-world
    grid discovery (any visible `img` grid, prompt from first `strong`/heading,
    verify by button text) + **one-shot classification** (screenshot the whole
    puzzle frame → 1 llama call → matching tile numbers; no tile cropping).
    Ground truth = the `*-response` token; vision "DONE" is never trusted
    without it.
  - **`webrain_interact drag`** — new trusted drag action (CDP press → move
    with button held → release) for drag-and-drop / slider CAPTCHAs; crosses
    cross-origin iframes like clicks.
  - **`webrain_vision op=ask`** — new workflow tool: screenshot a viewport/clip
    region → bundled Qwen3-VL answers an arbitrary prompt (captchas/visual QA).
    New `scale` param upscales the clip (crop+upscale precision pass for small
    captcha tiles; `screenshot_clip` gained a `scale` param, all other callers
    pass 1.0).
- **captcha-solve skill** (`skills/webrain/workflows/captcha-solve.md`): step-by-step
  algorithm any LLM follows to solve ANY captcha (reCAPTCHA/hCaptcha/Turnstile/
  2captcha xcaptcha) with webrain vision — token ground truth, checkbox claim,
  scaled `op=ask`, exact `webrain_eval_in_frame` geometry, parallel clicks,
  expiry loop, anti-patterns. Added the **TEXT/ASSEMBLE-CODE** flow: extract
  the shared data-URL sprite from the same-origin iframe (deterministic,
  expiry-immune), crop tiles, OCR each single-image (Qwen3 multi-image reads
  truncate + hallucinate), click the 2 matching tiles **in order**, Confirm →
  token.
- **cloud-first vision chain + failover** (`webrain_core::video`,
  `webrain_core::vision`): every vision path now routes through one
  `vision_targets` provider list in priority order — **OpenRouter (Qwen3.6-27B)
  → OpenAI → Fireworks → Groq → bundled local Qwen3-VL-2B**. `ask_viewport`
  captures pixels ONCE and tries each provider in order, so a flaky provider
  falls through to the next instead of killing the op (live hit: OpenRouter
  returned empty, Groq was fine). `post_vision` (the shared choke point) now
  retries ONCE on transient failures (429/5xx/network/empty output) for every
  caller — no more per-caller retry loops — and parses content as string OR
  content-block array OR `message.reasoning` (Qwen3/OpenRouter put the answer
  there when `content` is empty). One unit test pins the failover order.
- **monolithic captcha solver removed** (`webrain_core::video`,
  `webrain-mcp`): `webrain_solve_captcha` + `solve_captcha`/`solve_puzzle`/
  `captcha_token`/`BFRAME_JS`/`PUZZLE_JS` deleted. The generic tool flow
  (checkbox claim → scaled `op=ask` tiles → exact geometry → parallel clicks →
  verify → token) — live-verified to solve a reCAPTCHA grid end-to-end — is now
  the ONLY path, and its exact-geometry capability moved into a new generic
  tool **`webrain_eval_in_frame`** (run JS inside a cross-origin iframe via a
  CDP isolated world: grid tile rects + verify button for any challenge frame,
  which `webrain_eval` cannot reach).
- **watch perf** (`webrain_core::video`): frames + whisper now run in parallel;
  local vision gets **10 frames** (was 3); the bundled llama-server stays alive
  across calls on Unix (static keepalive), saving ~3s of model load per watch;
  `webrain_watch` carries per-step `ms` timing. Compiler warnings fixed.
- **install progress** (`webrain install ...`): every package download now
  prints a live `\r` progress line (`X / Y bytes (N%)` when the server sends
  Content-Length, else MiB) — no more silent "Downloading …" hang. Both
  `download_bytes` (in-memory) and `download_to_file` (to-disk, vision model)
  stream through one shared `download_stream`; also lifts the old 10 MiB
  `read_to_vec` cap. Verified live: `install watch` fetched yt-dlp with
  percentage progress and completed.
- **build(deps)**: `Cargo.lock` synced to the 0.5.0 workspace crate versions
  (`webrain-core`/`webrain-mcp`) — the v0.5.0 release commit bumped `Cargo.toml`
  but dropped the lock update.
- **tools**: compressed the MCP surface from **63 → 16 intent-based tools**
  (firecrawl-style): `navigate / observe / interact / extract / scrape /
  batch / crawl / search / pdf / download / watch / session / vision / eval /
  guide`. Every capability is preserved as a `what` / `action` / `op` / `mode`
  selector routed to the existing executor via `map_surface()`. Legacy tool
  names still dispatch (backward compatible); legacy schemas kept as
  `legacy_tool_schemas()` reference. AGENT_GUIDE + README rewritten for the
  new surface.
- **login** + **stealth**: bypass-first login — `webrain_login` keeps the
  simple poll loop (fill+submit → session cookie, or 2FA/approval →
  `waiting_for_human`), because the browser is built to **not trigger**
  challenges in the first place: CDP-direct (no chromedriver `cdc_` marker),
  `--disable-blink-features=AutomationControlled` with no automation flag,
  per-profile `user-data-dir` so `cf_clearance` persists across logins.
  `Function.prototype.toString` native-code spoof (uc pattern). NO forged
  UA / userAgentMetadata / `Emulation.setAutomationOverride` (patchright parity).
- **stealth** (patchright parity): fingerprint noise is now **ON by default**
  (`WEBRAIN_STEALTH_NOISE=0` opts out) — the canvas/audio/WebGL spoofs +
  `hardwareConcurrency`/`deviceMemory`/`connection` lies are exactly what the
  managed Cloudflare challenge measures (real values leave it stuck on "Just a
  moment…", verified vs scrapingcourse cf-antibot). New puppeteer-extra
  evasions: `window.outerdimensions`, cross-origin `iframe.contentWindow`
  proxy (HEADCHR_IFRAME), `media.codecs` canPlayType ('probably' for
  avc1/mp4). Core stealth (webdriver→false, real plugins, `window.chrome`,
  Function.toString spoof) stays always-on.
- **core**: native Cloudflare/anti-bot + captcha solving — `wait_out_challenge`
  (the Python sidecar's poll+reload loop, now in Rust) + captcha widget
  claiming (Turnstile/reCAPTCHA/hCaptcha iframe-claim + CDP center click) +
  `wait_turnstile_token` (never submit an empty token). `webrain_login` and
  `webrain open` auto-wait challenges before form-fill.
- **core**: real Chrome is preferred for launch (patchright #1 — CfT/Chromium
  is more fingerprintable); the CfT cache is the fallback only.
- **login**: `has_session` now catches site-specific `*session*` cookie names
  (PHPSESSID, laravel_session, connect.sid, …), not just the exact list.
- **scripts**: `stealth_solve.py` prefers the patched **patchright** Playwright
  driver (falls back to playwright + undetected_playwright), real-Chrome-first
  binary detection, and interactive **Turnstile** checkbox click + token wait.


- **spider** (`webrain_core::engines::SpiderEngine`): added
  `with_nav_opts`/`nav_opts` — every page fetch now goes through
  `navigate_opts` so `NavOpts` (blocked resources, wait, timeout) apply to the
  crawl path too, matching the single-tool navigate path (the `NavOpts`
  `wait_timeout_secs` now also caps the Queen-Reader wait loops in `cdp.rs`,
  with `Debug` derived for the struct).
- **obscura** (`webrain_core::launch`): `launch_obscura` now passes
  `--stealth` by default (BoringSSL stealth build) so the spawned obscura CDP
  server is the anti-bot posture, not the vanilla build.
- **obscura install** (`webrain install --engine obscura`): explicit v0.2.0
  package selection — `--stealth` and `--no-render` map to the exact asset
  suffix (`-stealth` / `-no-render` / `-no-render-stealth` / plain render)
  instead of a length-sort heuristic, so the install pulls the build you ask
  for (e.g. `render+stealth` = screenshots + anti-bot, verified live).
- **docs**: obscura v0.2.0 renderer notes (README + `AGENT_DECISION_GUIDE`)
  — v0.1.11 vs v0.2.0 split in the anti-bot/screenshot table, auto asset
  selection called out.

### Fixed
- **tools** (`webrain_download` http + ytdlp engines): the http
  engine derived the output filename from the URL *including its query string*,
  which is an invalid Windows filename (`os error 123`) on signed CDN URLs
  (`...jpg?stp=...&sig=...`) — it now strips `?`/`#` before saving. The ytdlp
  engine resolves its binary via `install::find_tool("yt-dlp")`, so the bundled
  yt-dlp (`webrain install watch`) is used before PATH — no more
  `yt-dlp: command not found` on systems without it installed.
- **install downloads** (`webrain install vision/watch`): downloads were
  **faking completion** — `download_to_file` pre-allocated the `.part` to full
  size (`set_len`) before any bytes arrived, so a killed run left a full-size
  empty `.part` and the next run's length check "resumed" a file of zeros. Now
  **completion is tracked per-chunk**: each of 8 parallel Range chunks writes
  its index to a `<dest>.part.done` sidecar only after fully finishing, the
  file is renamed ONLY when every chunk is marked, and a `<dest>.ok` marker
  (not size) proves a dest is genuinely complete. A killed run resumes the
  missing chunks instead of faking success. Progress is now an animated
  single-line bar (`█░`, %, human MB/GB, live MiB/s) instead of scrolled raw
  bytes; `install_vision_model` re-validates every file against the server each
  run (probe Content-Range) and prints explicit `[1/2]`/`[2/2]` + status lines.
- **install (all engines)**: `download_bytes` (used by obscura, chrome,
  ffmpeg, whisper, yt-dlp, lightpanda) now routes through the same parallel
  chunked `download_to_file` — every install gets the animated progress bar +
  honest per-chunk completion, not just the vision model. Servers that ignore
  `Range` (GitHub API JSON etc.) fall back to a plain single-stream copy via
  `download_plain`, so release-metadata fetches keep working.
- **watch** (`webrain_watch`): accepts `url` as a fallback when `source` is
  absent — one less argument to get right for a single-video watch.
- **screenshot** (`webrain_core::backends::cdp`): `Page.captureScreenshot`
  now sends `captureBeyondViewport` (the real CDP param) instead of `fullPage`
  (a Playwright abstraction CDP silently ignored) — full-page screenshots on
  obscura v0.2.0's native renderer finally capture the whole page, not just
  the viewport.
- **install** (`webrain install --engine obscura`): falls back to the
  **v0.1.11** asset when `/latest` has no matching platform/stealth package,
  instead of failing the whole install on a brand-new release that's still
  uploading binaries.
- **install** (`install::find_tool`): finds the bundled yt-dlp even though it
  installs as `yt-dlp_linux` / `yt-dlp_macos` / `yt-dlp_linux_aarch64` (not
  the bare name) — fixes `watch`/`download engine:ytdlp` on Linux/macOS with
  `No such file or directory (os error 2)`.

## [0.5.0] - 2026-08-06

> Local video watch/transcription (`webrain_watch` / `webrain watch`).

### Added

- **watch videos** (`webrain_core::video` + `webrain_watch` + `webrain watch`):
  transcript + frames for ANY video (URL or local file), no browser needed.
  Pipeline: yt-dlp captions → Whisper STT fallback (provider keys env-only,
  first set wins: GROQ_API_KEY → OPENAI_API_KEY → FIREWORKS_API_KEY; model
  override WEBRAIN_STT_MODEL) → ffmpeg frames (keyframe / scene-aware /
  none). `detail`: `transcript` (captions only), `efficient` (keyframe pass,
  cap 50), `balanced` (scene-aware, cap 100, default). Batch: `sources[]` →
  one parallel call, bounded worker pool, one result per video in input order.
  Single impl shared by the MCP dispatch + the lib.rs no-browser short-circuit
  (`tools::watch_from_args`), so it works on a fresh install before any browser.
  VTT parser + frame-budget unit tests.
- **watch mono bundle** (`webrain install watch`): one command downloads the
  whole self-contained `webrain watch` stack as mono packages into the webrain
  cache — ffmpeg+ffprobe (BtbN builds), yt-dlp (single binary), whisper-cli
  (whisper.cpp prebuilt), + a GGUF model. `watch` auto-resolves bundled → env →
  PATH (`install::find_tool`), so it works on any OS with no system installs
  (macOS: whisper-cli via PATH/brew, no prebuilt).
- **local whisper backend** (`webrain_core::video` + `webrain install whisper`):
  `watch` now transcribes **locally/offline** via whisper.cpp's `whisper-cli`
  when it's installed (binary on PATH or `WEBRAIN_WHISPER_BIN`, GGUF model via
  `WEBRAIN_WHISPER_MODEL`), falling back to the cloud Whisper API only when no
  local binary/model is present. `webrain install whisper [--model small.en]`
  downloads the GGUF model into the engine cache dir (reuses install.rs; model
  whitelist, no arbitrary paths). Audio extracted as 16kHz mono s16le WAV (one
  file, both backends). whisper-cli JSON parser unit-tested.
- **watch vision fallback** (`webrain_watch vision:true` / `webrain watch --vision`):
  after frames are extracted, up to 3 evenly-sampled frames are sent to a vision
  LLM (Groq `qwen/qwen3.6-27b` → OpenAI `gpt-4o-mini` → **local Qwen3-VL-2B**
  via bundled llama-server when no key is set; cloud env keys same as STT)
  and the response is returned as `vision` — text captions + a fused
  visual summary. Use when the client can't render frame images (text-only
  model / MCP client). DeepSeek's hosted API is text-only — live-verified
  2026-08-06 (`deepseek-v4-flash`/`deepseek-v4-pro` reject `image_url` content:
  `unknown variant 'image_url', expected 'text'`), so it's excluded from the
  chain despite a blog claiming vision support. Opt-in (API cost); failure
  surfaces as `vision_error`, never fails the watch.
- **local vision hero** (`webrain install vision` + `webrain_watch vision:true`
  with NO key): when no GROQ/OPENAI key is set, `watch --vision` falls back to
  a **local Qwen3-VL-2B** served by a bundled llama.cpp `llama-server` — the
  whisper analog, cache-contained (no system installs, all OS). `webrain
  install vision` downloads llama-server (CPU build, ~10-18MB, always the
  latest release via the GitHub API) + the unsloth `Qwen3-VL-2B-Instruct-
  Q4_K_M.gguf` + `mmproj-F16.gguf` (streamed to disk, ~1.8 GiB) into the
  cache; `install watch` bundles the stack too. `watch` auto-resolves it
  (`install::vision_local`), spawns llama-server on a free port, POSTs the 3
  frames to its OpenAI-compatible `/v1/chat/completions`, and kills it after.
  Model name comes from the gguf basename. Verified chain selection via unit
  test; the 1.8 GiB model download + live local run is opt-in (run `webrain
  install vision` once).
- **install warnings** (`webrain install watch`): returns a `warnings` block
  when the watch stack is unusable after install — no local whisper (binary +
  model) AND no cloud STT key (GROQ/OPENAI/FIREWORKS) → caption-less videos
  yield an empty transcript; no vision key (GROQ/OPENAI) → `watch --vision`
  returns `vision_error`. One chokepoint covers the whole watch tool.
- **batch eval** (`webrain_core::engines::batch_eval` + `webrain_batch`): new
  `op=eval` — run arbitrary JS in every tab, return the JSON per URL. The
  "custom extractor" op for hashed/SPA DOMs; no CSS schema needed. This is what
  the 20-post Instagram extraction should have used.
- **cookies --netscape** (`webrain-cli`): `webrain cookies --out f --netscape`
  writes Netscape HTTP Cookie File — the format yt-dlp/curl `--cookie` want
  (yt-dlp rejects the JSON shape).
- **doctor hints** (`webrain-cli`): `webrain doctor` now (a) prints the start
  command when the MCP server (9223) is down, and (b) reads `/json/version` per
  CDP port to flag **relay/tunnel** (websocket URL points at a different port —
  the wslrelay/Docker case that looked like local Chrome) and **headless**
  (`HeadlessChrome` in UA — cannot pass login challenges).
- **screenshot path** (`webrain_screenshot`): still returns `screenshot_b64`,
  but now ALSO writes the PNG to `dir` (default `screenshots/`) and returns
  `path` so any client can view the file instead of decoding base64.

### Changed

- **style**: cargo fmt on the agent-browser batch (CI `cargo fmt --check` gate).
- **media guidance** (`AGENT_GUIDE` + `webrain_extract_json`): extract media
  URLs from `meta[property='og:image'|'og:video']` — not `video.src`, which is a
  blob: URL for streamed media (reels/DASH) and can't be downloaded.
- **config**: smart commit scope list — new `commitlint.config.js` (canonical),
  enforced on PR titles by `pr-lint.yml`, and mirrored in CONTRIBUTING.md /
  contributing.mdx / README / copilot-instructions. Scopes now reflect the
  real crates + subsystems (drops the borrowed plugin/handlers/pipeline/serp
  scopes).

### Fixed
- **login truth** (`webrain-core/src/login.rs` + `webrain-mcp`): `webrain_login`
  stopped lying. `SESSION_COOKIES` no longer includes `datr`/`dpr`/`mid`/`ig_did`
  — those are set on the login page while logged OUT, so `has_session()` reported
  `logged_in:true` falsely; added `ds_user_id`. `run_login` now detects a
  reCAPTCHA/anti-bot challenge (`challenge:"captcha"` + `waiting_for_human:true`
  instead of a misleading "no session cookie — check creds") and early-outs on a
  tablet/app interstitial when no login form is found. `webrain_login` MCP
  dispatch wired to the native `login::run_login` (matching the schema + CLI)
  instead of the stale selector path that always errored. Regression test:
  `login::tests::session_cookies_exclude_login_page_only`.
- **download collision** (`engines::download_ytdlp`): output template now
  `%(title)s_%(id)s.%(ext)s` — two posts from the same uploader share yt-dlp's
  `Video by <user>` title and silently overwrote each other; the media id makes
  names unique.
- **antibot false positive** (`browser::detect_antibot`): dropped the bare
  `("captcha", "captcha")` marker — it flagged any page whose text merely
  mentions "captcha" (every Instagram page). Kept the real widget markers
  `h-captcha`/`g-recaptcha`.

## [0.4.0] - 2026-08-06

> Init-script tooling (`webrain_add_init_script`) and browser parity.

### Added

- **tools** (`webrain_add_init_script`, agent-browser `--init-script`/
  `addinitscript` borrow): register a JS init script that runs via
  `Page.addScriptToEvaluateOnNewDocument` before EVERY future navigation (new
  documents only — already-loaded pages aren't rewritten). `CdpBackend` keeps a
  shared script list replayed in `attach_and_init` for every new tab, plus a
  live register on the active session. Unblocks the `webrain_flatten` ceiling:
  closed-shadow-root piercing via an `attachShadow` patch injected as an init
  script. `ponytail:` no remove tool — scripts accumulate per session; add
  `webrain_remove_init_script` when a real case needs it. Verified live: a
  `window.__WBR` stub did NOT appear on the loaded page, but DID on the fresh
  document after the next navigate.
- **signal** (`PageState.chrome_error`, spider-rs `is_chrome_error_page`/
  `extract_chrome_error_code` borrow): Chrome renders dead-domain/cert/5xx URLs
  as an error page that LOOKS like content — the LLM scraped garbage silently.
  New `detect_chrome_error(title,text)` returns the `ERR_*`/`DNS_*` code (e.g.
  `DNS_PROBE_FINISHED_NXDOMAIN`) or `CHROME_ERROR` for a generic interstitial.
  Computed in both `PageState` builders (navigate + snapshot), surfaced on
  `webrain_navigate`/`webrain_snapshot`/`webrain_search`. Verified live: dead
  domain → `DNS_PROBE_FINISHED_NXDOMAIN`, example.com → null.
- **signal** (`webrain_fetch_http` → `needs_js` + `visible_chars`, spider-rs
  `smart` mode lazy slice): the no-browser HTTP probe now reports whether the
  raw HTML is a JS shell (`needs_js: true` when it says JS is required, or the
  visible text is <100 chars of an HTML shell) so the LLM can upgrade to the
  browser instead of scraping an empty page. Wired into the live no-browser
  dispatch in lib.rs (the tools.rs arm is dead code for this tool). Verified:
  example.com `needs_js:false` (285 visible chars), notion.so `needs_js:true`
  (45 visible chars).
- **tools** (`webrain_select`/`webrain_hover`/`webrain_check`/`webrain_dialog`/
  `webrain_wait`/`webrain_upload`, agent-browser borrows): 6 form/interaction
  primitives on the ELEMENTS_JS index model.
  - `webrain_select {index, value}` — native `<select>` option by value OR
    visible text, fires a real `change`; **no-match errors listing available
    options** so the LLM self-corrects.
  - `webrain_hover {index}` — trusted `Input.dispatchMouseEvent mouseMoved`
    (JS mouseover fallback) — triggers :hover menus / hover-reveal content.
  - `webrain_check {index, checked?}` — click + verify via agent-browser
    `is_element_checked` (native .checked → aria-checked → label.control →
    nested input); JS label-retarget fallback; returns ACTUAL state.
  - `webrain_dialog {action, prompt_text?}` — `Page.handleJavaScriptDialog`;
    unblocks a session paused by a sync `alert()`/`confirm()`/`prompt()`.
  - `webrain_wait {ms | selector | text, timeout_ms?}` — standalone post-action
    wait (click→AJAX→render); navigate already waits internally.
  - `webrain_upload {index, files[]}` — `DOM.setFileInputFiles` via resolved
    node id.
  All verified live on real Chrome (scripts/test_agentbrowser_steals.ps1):
  select sets value + change, no-match lists options; check toggles + reports;
  upload lands the file; dialog resolves a paused alert and the page continues;
  wait satisfied for selector/text and false for absent.
- **fix** (click-hang on sync dialog): `dispatch_click` now bounds the CDP
  input ack wait (agent-browser `dispatch_mouse_or_dialog` borrow). A sync
  `alert()` in a click handler pauses the renderer so the ack never arrives —
  previously `webrain_click` (and every later eval) hung forever. On timeout
  the click is treated as dispatched and `webrain_dialog` resolves the dialog.
  Engine errors (no `Input.*`) still propagate → JS fallback preserved.
- **tools** (`webrain_flatten`): full
  composed page text including **Shadow DOM**. Web-Component sites
  (Lit/Stencil/Shoelace) render content in shadow roots invisible to
  `querySelectorAll`/`innerText` — this walks light DOM + open shadow roots
  (recursing nested roots, resolving `<slot>` projections) and returns the
  dense composed text (`{status, chars, words, text}`). Verified live:
  `document.body.innerText` returned `""` on a shadow-DOM test page while
  `webrain_flatten` returned the shadow content. `ponytail:` open roots only —
  closed roots need an `attachShadow` patch injected before component creation.
- **tools** (`webrain_annotate`):
  numbered red boxes overlaid on interactive elements at viewport coords +
  a legend `[{n, index, tag, text}]` where `index` maps directly to
  `webrain_click`/`webrain_type` indices. Returns `{status, screenshot_b64,
  legend}` and removes the overlay after capture. Built for vision models —
  read the labels, then click by index. Verified live on example.com: legend
  `[{"index":0,"n":1,"tag":"A","text":"Learn more"}]`, red pixels confirmed
  in the PNG, overlay removed afterward. Viewport screenshot only.
- **tools** (`webrain_fit`): no-query
  dense-content extractor. Walks the DOM, scores leaf blocks (`P`, `H*`, `LI`,
  `TD`, `BLOCKQUOTE`, `PRE`) by text-vs-link density + tag importance, prunes
  nav/footer/aside/form/header chrome, and returns the "fit" text — the meat of
  the page for the LLM instead of raw `innerText`. Containers (`MAIN`/`ARTICLE`/
  `SECTION`) always descend so a page wrapper can't dump everything (Wikipedia
  `<main>` case). Verified live: pruned the Wikipedia toolbar + Categories,
  returned the dense article.
- **tools** (`cdp_session_*`): `click`,
  `type_text` and `press` now use trusted CDP `Input.*` events
  (`Input.dispatchMouseEvent` / `Input.insertText` / `Input.dispatchKeyEvent`)
  with a JS fallback for engines without `Input.*` support (lightpanda).
  New `webrain_click_coords` tool — trusted click at raw viewport coords for
  cross-origin iframe content / reCAPTCHA. Verified live on real Chrome
  (click fires handlers, Tab moves focus) and against the docker obscura
  engine (runs clean, no regression).
- **fix** (double-fire): `dispatch_click` no longer appends a JS
  pointer/click dispatch after the CDP `Input.dispatchMouseEvent` — CDP already
  fires the click, so the JS fallback double-fired handlers on every engine.
  `webrain_click` / `webrain_click_coords` now fire exactly once (verified via a
  click counter on both real Chrome and docker obscura).
- **tools** (backend-node click, browsemind `cdp_session_click_backend`):
  `webrain_click` now prefers a stable backend-node click —
  `DOM.getDocument` → `DOM.querySelector` (webrain's own per-element selector)
  → `DOM.getContentQuads` → trusted `Input.dispatchMouseEvent` at the quad
  center. `backend_node_id` survives incremental DOM mutations that stale
  viewport coords don't. Chrome/Chromium (incl. Playwright chromium on Linux)
  engage it; obscura/lightpanda (no layout/quads) fall back to the viewport-
  coord path then element-based `el.click()`. Verified: real quads returned on
  Chrome (`getContentQuads` probe), single-fire on both real Chrome and docker
  obscura.
- **tools**: crippled-page detection — `webrain_navigate` / `webrain_snapshot`
  return a `crippled` field (loaded page with <5 interactive elements and no
  challenge → likely a bot-limited shell, e.g. YouTube/Twitter/X stripped
  pages). Soft hint, not a block.
- **docs**: obscura interaction notes — obscura implements
  `Input.dispatchMouseEvent`/`dispatchKeyEvent` but NOT `Input.insertText`
  (falls back to JS fill), has no layout engine so coordinate clicks rely on
  its internal `elementFromPoint`, and does NOT parse inline `onclick=`
  attributes (use addEventListener). Lightpanda lacks `Input.*` entirely
  (JS fallback).

### Fixed
- **cli**: `webrain upgrade` on Windows/Scoop now closes other running webrain
  instances before `scoop update` — the MCP server kept the exe locked, so
  Scoop refused to replace the binary and the upgrade never landed. It now
  stops the siblings (self exits right after spawning scoop) and the update
  completes.

### Docs

- **multi-agent delegation doctrine** (enriched from browsemind
  EXTRACTION_GUIDE + DYNAMIC_DATA_EXTRACTION_GUIDE): the in-binary
  `AGENT_GUIDE` (returned by `webrain_guide`) and
  `docs/AGENT_DECISION_GUIDE.md` now teach the LLM a first-class delegation
  pattern — when to spawn parallel subagents, the subagent contract (one
  browser/CDP_URL, one task, compact JSON only, report challenges), and how the
  orchestrator aggregates (dedupe sliding windows, BM25, count). New §4c in the
  doc + delegation rows in the extraction matrix. Second pass adds the browsemind
  patterns: **delegation as the LAST parallel lever** (in-browser
  `webrain_batch concurrency`/`cdp_urls` first — don't spawn subagents for what
  one batch handles), a **delegate-by-pattern table** (catalog/specific-pages/
  infinite-scroll/whole-site/discovery-vs-extraction → default vs delegate vs
  shard), **subagent self-heal fallback chains** (extraction fit→flatten→
  extract_json→eval→annotate; pagination construct→click→scroll→scan; anti-bot
  stop+report), the **pagination type decision tree** (§4: A numbered links →
  validate→batch, B Next-only → click loop, C Load More, D infinite scroll, E
  /page/N → construct+batch, F unknown → spider), and an **SPA hydration wait**
  tip (poll DOM growth with webrain_wait before extracting a JS shell).

## [0.3.3] - 2026-08-05

> Runtime-flow documentation.

### Added

- **docs**: new `concepts/runtime-flow.mdx` — source-grounded runtime flow and
  architecture walkthrough (CLI entrypoint → MCP dispatcher → tool dispatch →
  CDP backend → engines/login/vault), with a request-flow diagram and a
  symptom→layer failure table.
- **docs**: `reference/tools.mdx` gains a tool-to-code map (each tool family →
  implementation file, browser vs no-browser, shared vs engine-specific).
- **docs**: `concepts/browsers.mdx` gains an engine capability matrix
  (Chrome / Obscura / Lightpanda / `fetch_http` across paint, screenshots,
  SPA interaction, challenges, a11y, batch, static-HTML speed).
- **docs**: light/dark logo variants (`webrain-logo-rounded` / `-nobg`) for the
  Mintlify theme + a GitHub icon in the navbar.

### Fixed
- **cli**: `webrain upgrade` now spawns the package-manager update (brew /
  scoop) detached and exits, so Scoop no longer sees the upgrade command
  itself as a running instance of webrain and refuses to replace the binary.

## [0.3.2] - 2026-08-05

> Mintlify documentation site in `docs/`.

### Added

- **docs**: new Mintlify docs site in `docs/` — overview, quickstart,
  installation, browsers/challenges concepts, structured-extraction /
  scrape-at-scale / auth-and-login guides, full 51-tool reference, CLI + env
  reference, deployment, troubleshooting, contributing. Built with the Mintlify
  CLI (`docs/docs.json`); existing `docs/*.md` files left in place, untouched.
- **docs**: changelog-map page (`docs/changelog.mdx`) — version-anchored
  history, linked in the Project nav.

### Changed

- **docs**: `quickstart.mdx` and README now show the full MCP client setup
  (stdio + HTTP transports, VS Code / Claude Desktop / Cursor configs,
  `webrain_guide` verification).
- **skills**: `skills/webrain/SKILL.md` upgraded to a full agent-skill contract -
  richer frontmatter, `When to use`, `Recommended limits & token discipline`,
  and a 7-step end-to-end `How to invoke` flow.
- **docs**: new `Prerequisites` section in `README.md` and the docs site.
- **docs**: ADR-001 graph note refreshed to 2026-08-05 state — 875 nodes /
  2287 edges, 3 entry points, new hotspots (`vault.get` fan-in 26,
  `ensure_page_attached`, `send_cmd_with`), 51 MCP tools (up from 34).
- **style**: `cargo fmt` on the mcp session-routing match indent.

## [0.3.1] - 2026-08-05

> Lightpanda engine install.

### Added

- **cli**: `webrain install --engine lightpanda` now downloads the lightpanda
  binary from the `lightpanda-io/browser` GitHub release (raw asset, no
  archive) into the engine cache, mirroring `--engine obscura`.
  `find_lightpanda()` also discovers the cached build, so `webrain lightpanda`
  just works after install. Lightpanda publishes no Windows binary — on Windows
  the install bails with the Docker fallback (`lightpanda/browser:nightly`)
  instead of silently installing Chrome.

### Changed

- **cli**: `webrain install --engine <unknown>` now errors with a clear message
  (`try chrome, obscura, or lightpanda`) instead of silently installing Chrome.

### Fixed
- **mcp**: `webrain_open_session(cdp_url=…)` now actually routes tools to that
  session — every browser tool accepts an optional `session_id` argument.
  Previously routing only worked via the `Mcp-Session-Id` HTTP header, so
  `open_session(cdp_url=obscura)` never switched navigate/batch/setcookies and
  everything kept hitting the default Chrome backend.
- **mcp**: a browser kill/restart no longer wedges the cached backend forever —
  dead-socket errors (`os error 10054` / connection reset / stream closed) now
  drop the backend so the next call reconnects fresh.
- **core**: the CDP WebSocket connect retries once with a longer budget (20s)
  after the initial 5s fail-fast, tolerating obscura's slow cold-start
  handshake.

## [0.3.0] - 2026-08-05

> `webrain_page_info` page metadata tool.

### Added

- **tools** `webrain_page_info` —
  just-in-time page context (viewport/page size, scroll position,
  pixels/pages above & below, position %) so the LLM knows when to scroll.
- **tools** `--state`/`--restore`:
  `webrain_save_state` / `webrain_restore_state` — export/import a profile's
  auth state (cookies + localStorage) to `state.json` so logins follow you
  across machines.
- **cli**: `webrain -v` / `--version` / `version` prints the version.

### Changed

- **docs**: rewrote README — removed the table of contents and made it
  install-first with a "Why webrain?" comparison and a use-case section;
  added the Scoop **extras** install option.
- **build**: moved the `Dockerfile` into `docker/` and added
  `docker/docker-compose.yml` (webrain MCP server + persistent
  vault/profile/cache volumes).
- **tools**: deduped the repeated JS→JSON parse chain in `tools.rs` into
  `parse_json_str` / `arr_len` helpers — no behavior change.

### Fixed
- **core**: `webrain install` failed with "the response body is larger than
  request limit" — ureq's `read_to_vec()` caps bodies at 10 MB, too small for
  the Chrome/Obscura engine zips. Now reads via the unlimited
  `into_with_config()` reader.

## [0.2.0] - 2026-08-05

> `webrain upgrade` self-update command.

### Added
- **cli**: `webrain upgrade` — updates to the latest release. Delegates to
  Homebrew/Scoop when installed through one (`brew upgrade webrain` /
  `scoop update webrain`), otherwise self-updates the running binary in place
  from the latest GitHub release.
- **install**: one-line installers — `scripts/install.sh` (Linux/macOS) and
  `scripts/install.ps1` (Windows) fetch the latest release binary per OS and
  put `webrain` on PATH:
  `curl -fsSL https://raw.githubusercontent.com/prokopis3/webrain/main/scripts/install.sh | bash`.
- **dist**: submitted to the official Scoop `extras` bucket (PR
  ScoopInstaller/Extras#18455) and published a Homebrew tap
  (`prokopis3/homebrew-webrain`; `brew tap prokopis3/webrain && brew install
  webrain`).
- **docs**: `CONTRIBUTING.md` (conventional commits + changelog-enforced PR
  policy), README badges (release/license/platforms/last-commit/stars),
  Quick Start + Traditional Selectors + Commands + Updating sections.

## [0.1.1] - 2026-08-04

> Real all-OS install one-liners.

### Added
- **docs**: real all-OS install one-liners (PowerShell + curl against release
  binaries) and the working scoop bucket (`prokopis3/scoop-webrain`).

### Fixed
  the previous `ubuntu-latest` build required glibc 2.39, so `webrain-linux`
  failed with "GLIBC_2.39 not found" on Ubuntu 22.04 / Debian 12 and older.

## [0.1.0] - 2026-08-04

> Initial Cargo workspace and MCP scraping core.

### Added
- **workspace**: Cargo workspace (`resolver 3`, `edition 2024`, Rust 1.85) with
  `webrain-core` / `webrain-mcp` / `webrain-cli`; MIT license; docs/
  `ARCHITECTURE.md`; Keep-a-Changelog `CHANGELOG.md`; CI + release +
  changelog-enforce workflows.
- **core**: Rust CDP browser-automation agent. `webrain-core` defines one
  `BrowserBackend` trait over CDP WebSocket (`CdpBackend`) that drives Chrome,
  Edge, Lightpanda, or Obscura with the same code; `SessionPool` per-session
  isolation; `STEALTH_JS` anti-bot injection; default-execution-context tracking.
- **mcp**: `webrain-mcp` stdio JSON-RPC server owning the CDP connection, with a
  25-tool dispatch table (`webrain_eval`, `webrain_navigate`, `webrain_click`,
  `webrain_media`, `webrain_console`, …).
- **cli**: `webrain-cli` single `webrain` binary, `match`-based subcommands
  (no clap) mirroring the MCP tool surface.
- **core**: page interaction — `navigate`, `evaluate` (arbitrary JS → JSON),
  `click`/`type`/`press`/`scroll`, `snapshot`, `get_html`, `get_images`,
  multi-tab (`open_tab`/`close_tab`), accessibility tree, overlay dismissal.
- **core**: capture — single + full-page `screenshot` (`webrain_screenshot`),
  PDF export, PixelRAG vision tiles (`webrain_pixel`), and a vision index with
  cosine `VectorStore` + embed `Endpoint` (`webrain_vision_index` / `retrieve`).
- **core**: extraction — `webrain_extract_json` (CSS-schema, zero-LLM),
  `webrain_extract_regex` (built-in patterns + custom `{label, re}`), and
  `webrain_eval` (JS → JSON).
- **core**: spider/crawl — BFS `SpiderEngine` (`webrain_spider`) and web search
  (`webrain_search`).
- **core**: batch + download — `webrain_batch` (fetch/extract/screenshot),
  `webrain_download` (streaming `Body::into_reader`, extension filter).
- **cli**: `webrain doctor` — full install diagnosis: version, MCP server, CDP
  ports (9222/9224/9225), engine discovery (chrome/lightpanda/obscura),
  encrypted vault, Python stealth sidecar, and a `recommend` line. Exit 0 when a
  browser is reachable. `--doctor` kept as an alias.
- **core/cli**: agent-browser-style engine install — `webrain install` downloads
  Chrome for Testing into a cache dir (`WEBRAIN_BROWSERS_DIR`) and that build
  wins discovery over system Chrome; `webrain install --engine obscura` downloads
  the latest Obscura release (`--stealth` picks the BoringSSL build).
  `webrain lightpanda` / `webrain obscura` spawn the CDP servers
  (`launch_lightpanda`/`launch_obscura`; binary from PATH / `~/.lightpanda` /
  `~/.obscura` / `~/.local/bin` / `WEBRAIN_LIGHTPANDA` / `WEBRAIN_OBSCURA`).
  Windows `.zip` via the `zip` crate; linux/macOS `.tar.gz` via system `tar`.
- **docs**: `README.md` with all-OS install (cargo / homebrew / scoop /
  from-source), engine + MCP tool guides, marketplace/MCP-client setup, and repo
  logo (`assets/webrain-logo.png`).
- **core/mcp**: secure `webrain_login` — fully-automatic login from a local
  encrypted vault. The server decrypts the secret in-process and injects it into
  the browser via CDP; the value never passes through the model, chat, or logs.
  `webrain_profiles` lists vault entries (names only). Optional TOTP (RFC 6238)
  auto-injection when a site gates with 2FA.
- **core/cli**: `webrain vault set|list|rm` — enroll credentials with hidden
  prompts (never argv/chat). AES-256-GCM vault at `%APPDATA%/webrain` or
  `~/.config/webrain` (`vault.json` index + 0600 `vault.key`), portable to any
  OS, no daemon. Optional TOTP seed at enroll.
- **core**: stealth hardening — `PluginArray`/`MimeTypeArray` rebuilt on the real
  prototype (a plain array is the classic detectable leak) with the standard PDF
  plugin names, `navigator.connection` (4g) stub, full `window.chrome`
  (app/csi/loadTimes) stub, `permissions.query` notifications reflection, plus
  CDP-level `Network.setUserAgentOverride` (real Windows Chrome 151 UA + Win32
  platform) and `Emulation.setAutomationOverride` on attach. Element snapshot
  redacts `input[type=password]` values.
- **core/mcp**: `webrain_download engine="ytdlp"` now works in the no-browser
  path too — it was silently forced onto the HTTP engine, so the advertised
  yt-dlp engine was dead over HTTP. One shared `engines::download_ytdlp`
  implementation serves both the stdio and HTTP transports.
- **core/mcp**: `webrain_spider` gains `AutoThrottle` — adaptive
  per-domain delay tuned from observed latency (speeds up on fast servers,
  doubles on a blocked/error page, capped at `autothrottle_max_ms`, floored at
  `delay_ms`). Never guess a delay again.
- **core/mcp**: `webrain_spider` gains `crawldir` checkpoint/resume —
  persists `{queue, seen}` every N pages; a later crawl with the same `crawldir`
  resumes from where it stopped. Checkpoint deleted on a clean (queue-drained)
  finish, kept when the crawl is capped/timed-out so resume continues.
- **core/mcp**: `webrain_spider` returns a `stats` block `{elapsed_ms,
  pages_ok, pages_err, page_ms_total}` — consistent with the batch stats block.
- **core/mcp**: `webrain_sitemap` tool — discover crawlable URLs from a site's
  sitemap (spider-rs `crawl_sitemap` / `SitemapSpider`). Follows
  robots.txt `Sitemap:` → sitemap_index.xml → leaf sitemaps → every `<loc>`.
  Pure HTTP via the pooled agent, zero new deps (regex `<loc>` parse). Feed the
  returned URLs into `webrain_batch`/`webrain_spider` for a full crawl.
- **core/mcp**: `webrain_spider` gains spider-rs features:
  `allow`/`deny` URL regex filters (LinkExtractor `allow`/`deny`,
  spider-rs whitelist/blacklist), `retry` (re-fetch failed pages, 200ms backoff),
  `delay_ms` (polite crawl), and `crawl_timeout_secs` (hard wall-clock cap).
  Filters applied in the shared crawl loop — one spot covers every strategy.
- **mcp**: every tool response now carries `ms` (wall-clock elapsed) next to the
  existing `tokens` — per-tool-run latency + token cost at the one choke point
  (`with_token_cost`), both stdio and HTTP transports.
- **core/mcp**: batch results gain per-URL `ms` (tab-open→result wall-clock) and
  `webrain_batch` responses gain a `stats` block
  `{total, ok, errors, ms_total}` — the LLM sees at a glance which URL was slow
  and the whole run's cost, instead of counting result rows.

- **core**: `webrain_navigate`/`snapshot` now return a `links` field — deduped
  same-origin hrefs (≤200) via new `LINKS_JS`. One-call crawl/internal-link
  discovery (was: separate eval for hrefs).
- **core**: `webrain_batch(op=extract|interact)` results now carry a parsed
  `data` array (single-page `extract_json` shape) instead of a JSON string
  inside `text` (`text` kept for backward compat). Kills the data/text
  confusion an agent hits when tallying batch results.
- **docs**: agent guide + decision guide gain task-derived lessons — `/ajax`
  offset shortcut for load-more/infinite pages (fastest path, dedupe sliding
  windows), the async-eval-on-obscura null caveat (use `op=interact`), and the
  obscura Docker `--host 0.0.0.0` requirement.
- **core**: adaptive selectors ( `adaptive=True`) — `webrain_extract_json`
  gains `adaptive: bool`. When the base selector matches 0 items (site redesigned / class
  renamed), the extractor auto-relocates to elements that still contain ≥2 of the field
  selectors, keeping only the deepest (row-level) candidates. Zero-LLM structural
  re-anchoring, all in-page via one `evaluate()`.
- **core**: 3500-domain tracker blocklist — `webrain_navigate`/`webrain_batch` gain
  `block_trackers: bool`. Ported from anudeepND/blacklist via
  `scripts/port_blocklist.ps1` into `webrain-core/data/tracker_domains.txt`, embedded at
  compile time (`include_str!`), lazy-parsed once. Applied to CDP only when opted in
  (~35KB over CDP per navigate) — the default fast path stays at the 28 wildcards.
- **core**: batch consolidation — 4 near-identical batch fns (fetch/extract/interact/
  screenshot, ~685–892 lines) collapsed into one generic `batch_map<F, Fut>` helper + 4
  thin wrappers (-74 net lines). One tab lifecycle (open → session → navigate → op →
  close) shared by every op, so a fix covers all callers.
- **api**: `webrain_batch` gains `per_backend_concurrency` — bounds tabs per CDP backend
  when `cdp_urls` is set (memory cap: total tabs = this × backends; default = concurrency).
- **perf**: `bm25_filter` now precomputes per-term doc-frequency once
  (O(docs·terms)) instead of re-scanning all docs per (doc, term) inside the
  score loop (O(docs²·terms)). Kills the flagged linear-scan-in-loop hot path.
- **perf**: hand-rolled `base64_encode` (24 ln, per-chunk allocations) replaced
  with `base64::engine::general_purpose::STANDARD.encode` — SIMD-accelerated
  stdlib, already a dep. Real speedup on the `webrain_pixel` tile path.
- **docs**: `docs/adr/0001-webrain-architecture.md` — Architecture Decision Record
  for the layered Cargo workspace (webrain-core engine + CDP backend, webrain-mcp
  transport with 34 tools, webrain-cli thin binary).
- **mcp**: session management tools — `webrain_open_session`, `webrain_close_session`,
  `webrain_list_sessions`. The LLM can now create named browser session pools
  (each with optional `cdp_url` for per-session browser routing), list active
  pools, and destroy them. This is the architectural unlock for auto-subagent
  orchestration: the LLM opens N sessions across different CDP_URLs, then farms
  MCP requests with different `Mcp-Session-Id` headers across parallel subagents.
  The existing `Mcp-Session-Id` routing + `HttpState` map already had the
  infrastructure — ~50 lines of MCP tool wrappers were added.
  `CdpBackend::connect_with_url()` added for per-session CDP routing.
- **pdf**: `webrain_pdf_extract` now uses the **Firecrawl `pdf-inspector`** engine
  (pure Rust, built on lopdf) instead of hand-rolled `extract_text_chunks`.
  Proper ToUnicode CMap decoding fixes the LaTeX/CID-font bug that previously
  failed all 9 pages of the Docling paper. New output: full `markdown`
  (headings/lists/tables/bold-italic), `pdf_type` (TextBased/Scanned/Mixed),
  `confidence`, `has_encoding_issues`, and `layout` (`is_complex`,
  `pages_with_tables`, `pages_with_columns`) + per-page `texts` with
  `needs_ocr`. Same engine with or without `--features pdfium`. Verified on 2
  arXiv papers: Docling 9p/41.9K markdown chars (tables on pages 3,5), RAG
  Survey 21p/111.9K markdown chars (tables on 1,6,13,14), 0 encoding errors.
- **pdf**: `webrain_pdf_extract` batch mode is now **concurrent** — PDF parsing
  is CPU-bound, so `pdf_extract_batch` runs a fixed worker pool (stdlib
  `thread::scope`, capped at `available_parallelism()`) and the MCP handler
  calls it via `spawn_blocking` so a huge batch never stalls a tokio worker.
  Verified: 5 arXiv PDFs / 142 pages / 561,896 markdown chars in ~14.4s with
  tables detected across every file.
- **pdf**: `webrain_pdf_images` is now **zero-dependency** — uses lopdf + `image`
  crate + `flate2` (all pure Rust) to extract embedded images as base64 PNGs.
  Handles DCTDecode (JPEG) and FlateDecode (zlib-compressed raw pixels, 8bpp
  DeviceRGB/DeviceGray). Works in the default build, no `--features pdfium`
  needed. Skips JPEG2000/CCITT/JBIG2 — use `webrain_pdf_render` (pdfium) for
  those. Also integrated into `webrain_pdf_extract` output as `images[]`.
  Previously required `--features pdfium` + `pdfium.dll` (~80MB system dep).
- **pdf**: `webrain_pdf_images` (feature `pdfium`) — extract embedded
  images/figures from PDF pages as base64 PNGs (Docling `generate_picture_images`
  / MarkItDown `page.images` pattern). **Now superseded by the zero-dep path;
  the pdfium feature only adds JPEG2000/CCITT fallback + `pdf_render`.**
- **pdf**: `webrain_pdf_render` (feature `pdfium`) — render PDF pages as base64
  PNGs for vision-model reading. Optional `tile_size` (e.g. 800) splits each
  page into square tiles for efficient multi-page vision processing
  (PixelRAG-style). Bypasses font-encoding issues entirely.
- **pdf**: `webrain_download` now works without a browser backend (same
  no-browser bypass as `webrain_fetch_http`). Uses `ureq` internally.
- **clean**: `webrain_clean` — in-page JS text cleaning (strip nav/footer/social,
  word threshold). Zero-LLM, zero deps.
- **mcp**: `with_token_cost()` now uses **real BPE tokenization** via `tiktoken-rs`
  (cl100k_base vocab compiled in with `include_bytes!` — zero runtime download,
  zero infrastructure, matches OpenAI-style billing) instead of the chars/4
  heuristic. Every tool response carries `tokens: {chars, est_tokens}` computed
  at the serialization choke point (stdio + HTTP). Lazy `OnceLock` builds the
  tokenizer once and reuses it.
- **batch**: `webrain_batch` gains `op=interact` — runs an async JS interaction
  (click "Load More" loop, infinite-scroll, form fill) in PARALLEL tabs (one per
  URL, semaphore-bounded), then optionally extracts a CSS schema. One call
  replaces N serial agent loops for N independent interactive sites. Verified
  live: button-click → 132 products, infinite-scrolling → products in a single
  parallel call. Also: optional `output` path persists the full batch payload to
  disk (survives temp-file GC between turns).
- **batch**: `webrain_batch` gains optional `cdp_urls` — round-robins URLs across
  N CDP backends (each browser = own proxy/cookies/fingerprint). The per-proxy
  isolation game-changer: one call fans out across N exit IPs, no subagents
  needed. All ops (fetch/extract/interact/screenshot) share one per-backend
  runner, so a fix covers every caller. `batch_screenshot` now honors `NavOpts`
  (network_idle/disable_resources/wait_selector). Benchmarked (4 URLs): single
  backend 2.0s warm, multi-backend (2 Chrome) 2.3s — same throughput expected
  (single-backend already parallelizes tabs); multi-backend's win is isolation,
  not raw speed.
- **navigate/batch**: request-quality params () — `disable_resources`
  (block font/image/media/stylesheet), `network_idle`, `wait_selector` +
  `wait_selector_state` (attached|visible|hidden|detached), `css_selector`
  narrowing. Threaded through ONE shared root (`navigate_opts` +
  `navigate_session_opts`), exposed on `webrain_navigate` and `webrain_batch`.
- **deploy**: multi-stage `Dockerfile` (rust:alpine builder → alpine + chromium
  runtime). `docker build -t webrain . && docker run -p 9223:9223 webrain`.
- **mcp**: `webrain_fetch_http` now works WITHOUT a browser backend
  (special-cased in `handle_rpc` alongside `webrain_guide`). Pure `ureq` HTTP
  GET → `{status, url, text}`. 10-100× faster for static pages, zero memory.
- **mcp**: AGENT_GUIDE now documents tab management (`webrain_tab`) and the
  parallel/multi-browser subagent pattern (per-session CDP isolation).
- **skill**: self-contained `skills/webrain/` marketplace skill (claude-video
  `watch` pattern) — SKILL.md contract + bundled `scripts/`: `preflight.py`
  (MCP/CDP status, `--check` silent exit), `stealth_solve.py` (real-Chrome
  Cloudflare/CAPTCHA bypass + login + cookie export, self-contained copy),
  `build-skill.sh` (`dist/webrain.skill`). Installable across hosts via
  `npx skills add <repo> -g`; `scripts/stealth_solve.py` restored at repo root
  so the guide/AGENTS.md references resolve.
- **mcp**: `webrain_guide` tool — the agent decision guide (browser selection,
  challenge bypass via `scripts/stealth_solve.py`, extraction matrix) embedded
  in the binary, so ANY LLM connected over MCP can fetch it via `tools/list`
  without repo files. `webrain_navigate` description now documents the
  `challenge` field contract.
- **guide**: `docs/AGENT_DECISION_GUIDE.md` — agent-facing decision guide for
  the MCP tools: browser selection (real Chrome vs obscura vs lightpanda vs
  `fetch_http`), the challenge/anti-bot decision tree (via the `challenge`
  field + `scripts/stealth_solve.py` chrome-way), extraction tool matrix, and
  the from-scratch discovery workflow. Wired into
  `.github/copilot-instructions.md` and root `AGENTS.md` (cross-agent).
- **antibot**: challenge/block detector — `PageState` gains `challenge`
  (`cloudflare_challenge` | `blocked` | `captcha`) and `webrain_navigate` /
  `webrain_snapshot` / `webrain_search` surface it, so a CF challenge or
  forbidden page is flagged instead of returned as an empty page (crawl4ai
  `antibot_detector` pattern; title+visible-text markers, no HTML/network).
  Verified: `nowsecure.nl` → `cloudflare_challenge`; normal pages → null.
- **stealth**: tracker blocklist — `Network.setBlockedURLs` (28 patterns:
  google-analytics, googletagmanager, doubleclick, facebook.net, hotjar,
  newrelic, mixpanel, segment, amplitude, fullstory, mouseflow, criteo,
  taboola, outbrain, …) applied once in the shared `attach_and_init`, so
  every tab blocks analytics/ad/fingerprinting hosts before they load
  (obscura / camofox-browser pattern). CDP-native, zero JS, no
  page-function impact.
- **stealth**: canvas + audio fingerprint noise in STEALTH_JS —
  deterministic per-context seed perturbs `getImageData` pixels and
  `getChannelData` samples, so the canvas/audio hash differs across
  contexts but is stable within one (camoufox seed pattern, JS-level
  approximation). Verified live: prototype methods are wrapped, page loads
  normally.
- **extraction**: `webrain_extract_json` full crawl4ai schema — `base_fields`
  (attributes from the container), field types `regex`/`nested`/`nested_list`/
  `list`, and `source` (sibling-element targeting via `+ tr`). All in-page JS
  via `evaluate()`, zero deps, zero serialisation overhead.
- **regex**: 15 new built-in patterns (`currency`, `percentage`, `number`,
  `date_iso`, `date_us`, `time24h`, `ipv6`, `hex_color`, `postal_us`,
  `postal_uk`, `credit_card`, `iban`, `mac_addr`, `twitter_handle`,
  `hashtag`). Total now 23 patterns, matching crawl4ai's full
  `RegexExtractionStrategy` surface.
- **core**: `SpiderEngine` DFS + domain filter + URL seeding.
  `CrawlStrategy::{Bfs,Dfs}` (pop-front for BFS, pop-back for DFS),
  `with_same_domain` / `with_allowed_domains` builder, 400ms post-navigate
  settle for JS-rendered nav links.
- **core**: link-only prefetch — new `BrowserBackend::discover_links` fast
  path (`no_content` spider mode) skips innerText + full-load fallback
  (crawl4ai `prefetch=True`). 100-page DFS crawl in ~8s.
- **core**: `respect_robots` spider mode — fetches `robots.txt` once for the
  seed origin, honors `Disallow:` prefixes (crawl4ai `check_robots_txt`).
- **mcp**: `webrain_semantic_tree` — AX-tree text snapshot for the LLM
  (lightpanda `LP.getSemanticTree` style), plus raw JSON.
- **mcp**: HTTP transport — `webrain mcp --http <port>` serves MCP over POST
  with **`Mcp-Session-Id` session persistence** (lightpanda `mcp --port` style):
  one CdpBackend per session, so a client's navigate→extract sequence survives
  separate HTTP requests. Required for VS Code/Copilot HTTP MCP clients.
- **filter**: `webrain_bm25` (browsemind BM25 filter / crawl4ai
  `ContentRelevanceFilter`) — rank text items by query relevance, keep top_k.
  Zero LLM, stdlib-only BM25 (k1=1.5, b=0.75).
- **core**: concurrent multi-tab batch — `webrain_batch` gains `concurrency`
  (default 4). `CdpBackend` is now `Clone` with per-session ops
  (`navigate_session`/`eval_session`/`screenshot_session` via
  `send_cmd_with(session)`), so each URL drives its OWN tab and pages load in
  PARALLEL in the browser (crawl4ai `arun_many` + `MemoryAdaptiveDispatcher`).
  A tokio semaphore bounds in-flight tabs. 16-page ecommerce batch: 14.1s @ 5.
- **validation**: `webrain_validate_urls` (browsemind `seed(from_links,
  validate=True)`) — HEAD-then-GET probe, marks alive vs dead (404/5xx/errors).
- **extraction**: `webrain_get_jsonld` (browsemind `extract_identity`) — parse
  `<script type=application/ld+json>` schema.org blocks, zero LLM.
- **extraction**: `webrain_table` (browsemind `extract_table`) — HTML tables to
  JSON row objects, zero LLM.
- **extraction**: `webrain_autoschema` — detect repeated container patterns,
  returns candidate base-selectors for the LLM to build a schema (browsemind
  auto-detect CSS schema, zero LLM).
- **fetch**: `webrain_fetch_http` (browsemind `http_crawl`) — no-browser ureq
  GET, 10-100x faster than navigation, zero memory; static pages only.
- **interaction**: `webrain_scan` (browsemind `scan_full_page`) — auto-scroll
  to trigger infinite-scroll / load-more before extraction.
- **core**: `CrawlStrategy::BestFirst` (crawl4ai `BestFirstCrawlingStrategy`) —
  keyword-relevance scored frontier (URL substring hits), insertion-sorted.
  `webrain_spider` + `webrain spider` take `keywords`/`--keywords`.
- **core**: STEALTH_JS upgraded — self-destructing IIFE (no `window.setXxx`
  survivors), more surfaces: `hardwareConcurrency`, `deviceMemory`,
  `platform`, `oscpu`, `vendor`, WebGL vendor/renderer hook
  (camoufox addInitScript pattern).
- **cli**: `webrain spider` gains `--dfs`, `--depth N`, `--pages N`,
  `--no-same-domain`, `--discover-only`, `--respect-robots`, `--json-urls`.
- **core**: CDP network capture — `Network.requestWillBeSent` URLs are buffered
  while a capture window is open and exposed via `capture_media(url, wait_ms)`.
  Catches JS-loaded media/player-API requests (e.g. the antenna Phaistos player's
  `PlayerDataGraphQL_v2`) that are invisible to the page's resource-timing buffer.
- **tools**: `webrain_media` — discover media URLs with two tiers (browsemind
  `find_media_urls` pattern): with a `url` it captures the full network load via
  CDP (reliable); without, it scans the Performance API plus
  `<video>`/`<audio>`/`<source>` elements. Optional `wait_ms` lets the player fire.
- **tools**: `webrain_extract_regex` — in-page zero-LLM regex extraction with 8
  built-in patterns (`email`/`url`/`phone`/`price`/`date`/`time`/`ip`/`uuid`)
  and custom `{label, re}` overrides.
- **tools**: `webrain_download` gains `engine=ytdlp` — downloads video/audio via
  the installed yt-dlp binary (HLS/DASH/.m3u8, playlists, age/cookie-bound
  media), with `audio_only`, `format`, and a full `args` passthrough
  (`--write-subs`, `--embed-thumbnail`, `--cookies`, `--proxy`, …). Single URL
  or batch (`urls[]`) on one tool.

### Changed
- **agent guidance**: `webrain_get_html` is now LAST RESORT. Tool description +
  AGENT_GUIDE rules + decision guide all instruct: never return raw HTML when
  `webrain_snapshot`/`clean`/`eval`/`extract_json`/`table`/`regex` give page
  text/structure cheaper. Only call `get_html` when the task explicitly asks
  for HTML markup, and remind the user why.
- **core**: pooled HTTP agent — `webrain_fetch_http`, `webrain_validate_urls`,
  `webrain_download` now share ONE `ureq::Agent` (static `OnceLock`) instead of
  building a fresh agent (new TCP+TLS handshake) per call. Keep-alive across
  calls makes offset/pagination probing ~0.3-1s faster each.
- **core**: `webrain_fetch_http` returns `content_type` + `bytes` and no longer
  truncates JSON responses (HTML still capped at 3000 chars), so a single probe
  can reveal a JSON `total`. Captures pagination headers (`x-total-count`,
  `link`, `content-range`, `x-next-page`) into `headers` when the server sends
  them — one-call count discovery instead of boundary-probing.
- **core/mcp**: `webrain_batch(op=extract|interact)` no longer mirrors the parsed
  `data` array into `text` as the same JSON string. Every extract batch previously
  carried the products TWICE (response bytes + LLM output tokens ~2×). `data` is
  the payload now; `text` stays empty for schema extract (interact keeps raw
  innerText in `text` only when no schema is set). Halves batch extract payloads.
- **core**: `apply_blocking` is a no-op for default `NavOpts` — the base
  `BLOCKED_URLS` is already set once at tab attach, so per-navigation re-sending
  the same 28 patterns was a redundant CDP round-trip per page.
- **mcp**: `webrain_a11y` filter is forgiving — `role` is a substring match
  (`button` finds `pushbutton`/`radiobutton`) and `filter` matches node name OR
  value OR css_path, so Material/Google controls whose label lives in a
  descendant are found. Description carries the ARIA role cheat-sheet
  (combobox/option/tab/radio…). Now emits `{role, name, value, css_path,
  xpath}` for each node (single `DOM.getDocument` walk); interactive elements
  are index-only; precise selectors come from the a11y tree.
- **agent**: decision guides (`AGENTS.md` + `docs/AGENT_DECISION_GUIDE.md`)
  codify the verified rules: Material/SPA interaction → real Chrome via
  `cdp_urls` (never obscura/lightpanda — no layout/paint engine); lightpanda
  `captureScreenshot` returns a fake placeholder PNG; extract from
  container/card-level DOM, not bare `$` text nodes.
- **core**: `launch_chrome`/`launch_lightpanda`/`launch_obscura` share one
  `spawn_and_wait` helper (port-open bail + 20s CDP wait + kill-on-drop).
- **tools**: `webrain_download` is browsemind `download_many` — `urls[]` plus
  optional `filter_extension` (`.mp4`, `.pdf`, `.js`, …) to narrow a batch to
  one file type; returns a clear error when nothing matches. Now a combined
  download surface: `engine` defaults to `http` (streaming, backward-compatible)
  and switches to `ytdlp` for video/audio; the standalone `webrain_ytdlp` tool
  was folded in (removed).
- **core**: `webrain_media` network capture now also flags downloadable
  docs/archives (`.pdf` `.zip` `.doc(x)` `.xls(x)` `.ppt(x)` `.csv` …) so
  `download_many(urls=[...], filter_extension=...)` covers "download any file
  from network captures".
- **core**: `download_files` now streams responses to file via
  `Body::into_reader()` instead of `read_to_vec()`. The default 10 MiB body cap
  silently failed on multi-hundred-MB video files; large mp4s now download
  correctly and without buffering the whole file in memory.
- **core**: page-state responses made compact — `ELEMENTS_JS` capped at 60
  elements and visible text at ~3 KB (`PAGE_TEXT_CAP`), cutting
  `webrain_navigate` responses from ~40 KB to ~9 KB.

### Removed
- **core**: dead SHA-256 crawl disk cache (`cache_read`/`cache_write`) — zero
  callers (ponytail-audit).
- **core**: unused `PageResult.screenshot_b64` field and dead `lib.rs` re-exports
  (`EmbedInput`, `VectorStore`).
- **core**: unused in-process `obscura` git dependency + `obscura` feature —
  replaced by the `webrain install --engine obscura` binary path.
- **tools**: standalone `webrain_ytdlp` tool — folded into `webrain_download`
  (`engine=ytdlp`).
- **scripts**: one-off `scripts/merge_task2.ps1` data migration.

### Fixed
  `0` when the arg was absent → `Some(0)` → deadline = now → every spider crawl
  stopped before the first page (returned 0 pages). One guard in the shared
  builder fixed all callers.
- **core**: `Network.setBlockedURLs` now adapts to the backend's param shape —
  Chrome/obscura take `urls: [string]`, lightpanda takes
  `urlPatterns: [{urlPattern, block}]` (custom; lightpanda src/cdp/domains/network.zig).
  Tries standard first, retries with lightpanda's shape on `MissingField`, so
  tracker/resource blocking works on both engines.
- **core**: dropped the `exec_ctx` contextId tracking on `Runtime.evaluate`.
  Lightpanda fires a SECOND `Runtime.executionContextCreated` marked
  `isDefault=true` when a Turbo-style page re-renders into a new frame (FID-2),
  and that context is empty — the reader cached it and every later eval hit a
  blank page. Callers already wait for interactive/complete before extracting,
  so the browser default context is live; no-contextId eval works on both
  engines (verified live on obscura + lightpanda).
- **core**: `webrain_batch` now detects single-target backends and falls back to
  sequential single-tab reuse. Lightpanda `serve` holds ONE browser context and
  its 2nd `Target.createTarget` errors `TargetAlreadyLoaded`
  (src/cdp/domains/target.zig) — parallel tabs are impossible by design. A raw
  CDP probe (`single_target_probe`) distinguishes it from obscura/Chrome
  (multi-tab parallel), which keeps its parallel path untouched. Also handles
  the "a target is already open from a prior navigate" case by reusing it.
- **core**: `webrain_type` index mismatch — the index now uses the SAME selector
  as `ELEMENTS_JS`/`click` (`a, button, input, select, textarea, [role=button]`),
  so snapshot/navigate indices map 1:1 to `type_text`. Before, `type_text`
  enumerated only `input/textarea/select`, so on pages with a leading link/button
  (e.g. the scrapingcourse CSRF login: `#logo-link` first), the index pointed at
  the wrong field (typed into password instead of email). Guard also rejects
  non-input targets.
- **mcp**: `tools/call` responses were MCP-nonconforming — the raw tool payload
  (`{"status":...}`) was returned directly as `result`, so `result.content` was
  missing and clients threw "r.content is not iterable" on every tool call.
  Results are now wrapped in `{content:[{type:"text",text}]}` with `isError`
  derived from `status`.
- **core**: `Runtime.evaluate` landed in a stale pre-navigation execution context
  after `Page.navigate` (empty `document.body`, stub `performance`). The WS
  reader now tracks the default execution context from
  `Runtime.executionContextCreated` and passes `contextId` to evaluate.
- **core**: `solve_turnstile` used the ureq 2.x `.set()` API — renamed to
  `.header()` for ureq 3 (unblocked the workspace build).
- **core**: regex `url` pattern unterminated-char-literal build error.
- **core**: open-tab double-load (tab opened blank, then navigated once).

[Unreleased]: https://github.com/prokopis3/webrain/compare/v0.25.0...HEAD
[0.25.0]: https://github.com/prokopis3/webrain/compare/v0.24.3...v0.25.0
[0.24.3]: https://github.com/prokopis3/webrain/compare/v0.24.0...v0.24.3
[0.24.0]: https://github.com/prokopis3/webrain/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/prokopis3/webrain/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/prokopis3/webrain/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/prokopis3/webrain/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/prokopis3/webrain/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/prokopis3/webrain/compare/v0.17.1...v0.19.0
[0.17.1]: https://github.com/prokopis3/webrain/compare/v0.17.0...v0.17.1
[0.17.0]: https://github.com/prokopis3/webrain/compare/v0.16.2...v0.17.0
[0.16.2]: https://github.com/prokopis3/webrain/compare/v0.15.3...v0.16.2
[0.15.3]: https://github.com/prokopis3/webrain/compare/v0.14.5...v0.15.3
[0.14.5]: https://github.com/prokopis3/webrain/compare/v0.14.0...v0.14.5
[0.14.0]: https://github.com/prokopis3/webrain/compare/a4387fc2588ca0de12f6c40862e78fd81b680ab6...v0.14.0
[0.13.0]: https://github.com/prokopis3/webrain/compare/v0.12.1...a4387fc2588ca0de12f6c40862e78fd81b680ab6
[0.12.1]: https://github.com/prokopis3/webrain/compare/v0.11.0...v0.12.1
[0.11.0]: https://github.com/prokopis3/webrain/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/prokopis3/webrain/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/prokopis3/webrain/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/prokopis3/webrain/compare/v0.7.3...v0.8.0
[0.7.3]: https://github.com/prokopis3/webrain/compare/v0.6.2...v0.7.3
[0.6.2]: https://github.com/prokopis3/webrain/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/prokopis3/webrain/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/prokopis3/webrain/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/prokopis3/webrain/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/prokopis3/webrain/compare/v0.3.3...v0.4.0
[0.3.3]: https://github.com/prokopis3/webrain/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/prokopis3/webrain/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/prokopis3/webrain/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/prokopis3/webrain/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/prokopis3/webrain/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/prokopis3/webrain/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/prokopis3/webrain/releases/tag/v0.1.0
