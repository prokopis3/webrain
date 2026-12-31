<p align="center">
  <img src="assets/webrain-logo-rounded.png" width="128" alt="webrain" />
</p>

<h1 align="center">🕸️ webrain</h1>

<h3 align="center">A local browser your agent can keep.</h3>

<p align="center">
  <strong>webrain gives any AI agent a browser it can keep</strong> — navigation, page reading, trusted
  interaction, schema-typed extraction and crawling — as one static Rust binary over MCP, running locally
  on a Chrome you control, with persistent profiles and no hosted API.
</p>

<p align="center">
  <a href="https://github.com/prokopis3/webrain/releases"><img alt="Latest release" src="https://badgen.net/github/release/prokopis3/webrain?icon=github" /></a>
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square" /></a>
  <a href="https://docs.webrain.sh"><img alt="Docs" src="https://img.shields.io/badge/docs-docs.webrain.sh-65a30d?style=flat-square" /></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue?style=flat-square" />
  <img alt="Tools" src="https://img.shields.io/badge/MCP%20tools-19-65a30d?style=flat-square" />
  <img alt="Engines" src="https://img.shields.io/badge/engines-Chrome%20%7C%20Obscura%20%7C%20Lightpanda%20%7C%20any%20CDP-0e7490?style=flat-square" />
</p>

<p align="center">
  <b>Latest release:</b> v0.25.0 (2026-12-23) ·
  <a href="https://github.com/prokopis3/webrain/releases">Releases</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/prokopis3/webrain/pkgs/container/webrain">Docker image</a>
</p>

https://github.com/user-attachments/assets/dd0caca3-a6b6-4526-9def-1ef1fedd30cd

<sub>▶ **CAPTCHA-solve video (1:52, muted, plays inline)** — real OBS Studio desktop capture, 2026-12-23, cut 1:28→3:20 (top Brave browser chrome removed): DSH chat on the left, real Chrome on a new profile on the right; MCP `webrain interact drag_path` traces Baidu's draw-the-curve challenge, verified `svcp_stk` redirect to the Baidu SERP. Prefer a file? [MP4 in repo](docs/images/video/captcha-solve.mp4).</sub>

<p align="center">
  <img src="assets/harness-run.svg?v=2" width="100%" alt="Animated webrain scraping harness workflow: install the webrain-harness skill, reuse a JS helper to extract 24 typed rows with zero LLM tokens, run two steps in one exec program on one routed session, then see the measured local benchmark — exec 2,625 mean total tokens versus 40,502 for the 19-tool menu, 93.5% fewer." />
</p>

<sub>**Illustrative harness workflow** — the run is illustrative; the token bars use the measured local benchmark (20 fixture tasks × 3 arms × 3 reps, `deepseek-chat`, 2026-12-16). [Harness guide](https://docs.webrain.sh/guides/harness).</sub>

<p align="center">
  <a href="#install">🚀 Install</a> · <a href="#scrape-from-the-terminal--no-llm-required">💻 CLI, no LLM</a> ·
<a href="#what-you-get">✨ What you get</a> ·
  <a href="#where-it-fits">🧭 Where it fits</a> · <a href="#challenge-and-anti-bot-handling">🛡️ Challenges</a> ·
  <a href="#numbers-from-real-runs">📊 Numbers</a> · <a href="#architecture-in-three-lines">🏗️ Architecture</a> ·
  <a href="#documentation">📚 Docs</a>
</p>

<a id="install"></a>

## 🚀 Install

Paste this into Claude Code, Cursor, Copilot, Codex, DeepSeek Harness, or any agent with shell access:

```text
Install webrain from https://docs.webrain.sh/installation, run `webrain install` once,
start a browser engine (for example `webrain launch quickstart demo "https://example.com" --port 9222`
in another terminal), register `webrain mcp` as a stdio MCP server in my client, then verify with `webrain doctor`
and call navigate + extract on https://example.com. Report both results.
```

Or install it globally with **npm or Bun** — Node 18+ / Bun, downloads and SHA-256-verifies the same release binary:

```bash
npm install -g @ixnk/webrain
# or
bun add -g @ixnk/webrain
webrain --version
```

Prefer a standalone binary, with no runtime toolchain?

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/prokopis3/webrain/main/scripts/install.sh | bash
```

```powershell
# Windows
irm https://raw.githubusercontent.com/prokopis3/webrain/main/scripts/install.ps1 | iex
```

```bash
webrain install          # downloads Chrome for Testing once
webrain doctor           # after starting an engine: exit 0 when a CDP browser is reachable
claude mcp add webrain -- webrain mcp            # stdio; --http 9223 also supported
```

`webrain install` only downloads the engine. Start one in another terminal before
browser tool calls: `webrain launch quickstart demo "https://example.com" --port 9222`
(real Chrome, persistent profile), or install Obscura and run
`webrain obscura --port 9224` with `CDP_URL=http://127.0.0.1:9224`.

Or run the published container (GHCR, linux/amd64 — pulls automatically; pin a tag such as `0.25.0`, or build locally with `docker build -f docker/Dockerfile -t webrain .`):

```bash
docker run --rm -it ghcr.io/prokopis3/webrain:latest mcp
```

More paths — Homebrew, Scoop, `cargo install`, manual binary, from source — are in
[installation](https://docs.webrain.sh/installation). Node 18+ and Bun users can
install the `@ixnk/webrain` wrapper globally (`npm install -g @ixnk/webrain` or
`bun add -g @ixnk/webrain`) for the plain `webrain` command; one-off runs use
`npx @ixnk/webrain` / `bunx @ixnk/webrain`. Usage: [npm / Bun guide](https://docs.webrain.sh/installation-npx).

### Pick your path

| I am… | Start with |
|---|---|
| 🤖 **An agent user** (Claude Code, Cursor, Copilot, Codex, DeepSeek Harness) | Paste the install prompt above, or register `claude mcp add webrain -- webrain mcp`. Connect guide: [MCP clients](https://docs.webrain.sh/mcp/server). |
| 📦 **Node or Bun user** | `npm install -g @ixnk/webrain` or `bun add -g @ixnk/webrain` — then plain `webrain`. Guide: [npm / Bun](https://docs.webrain.sh/installation-npx). |
| 💻 **Working in a terminal — no LLM** | `webrain read https://example.com` — one binary, no model, no API key. Full guide: [CLI guide](https://docs.webrain.sh/reference/cli). |
| 📦 **Shipping in a container or CI** | `docker run --rm -it ghcr.io/prokopis3/webrain:latest mcp` — published GHCR image, or build from `docker/Dockerfile`. See [Deployment](https://docs.webrain.sh/deployment). |

**Platforms & prerequisites.** Native binaries: Linux x86_64/aarch64 (glibc and static musl), macOS arm64/x86_64, Windows x86_64/aarch64. No runtime toolchain is required. Static musl builds are `ureq`-only — no `wreq` fingerprint retry. Node 18+ or Bun is only needed for the `@ixnk/webrain` npm/Bun wrapper. The published container is `linux/amd64`. Details: [Installation](https://docs.webrain.sh/installation).

> [!NOTE]
> `@ixnk/webrain` is published on npm at **0.25.0**. Install it globally with `npm install -g @ixnk/webrain` or `bun add -g @ixnk/webrain`; one-off runs use `npx @ixnk/webrain` or `bunx @ixnk/webrain`. It downloads and SHA-256-verifies the same release binary; usage: [installation-npx](https://docs.webrain.sh/installation-npx).

> [!NOTE]
> Docker is published at **`ghcr.io/prokopis3/webrain`** with `latest` and version tags such as `0.25.0` (linux/amd64). For loopback HTTP MCP with persistent volumes use `docker compose -f docker/docker-compose.yml up -d`; to build for another platform use `docker build -f docker/Dockerfile -t webrain .`.

### Updating and from source

```bash
webrain upgrade     # detects Homebrew, Scoop or a manual install and updates in place
```

From source (what the release builds use): `git clone https://github.com/prokopis3/webrain && cd webrain && cargo build --release --bin webrain --features pdfium`. Built-in chat is opt-in from source with `cargo build --release --features chat` (Rust 1.100+; Linux needs OS OpenSSL 3, so static musl builds omit chat). See [Contributing](CONTRIBUTING.md) and [installation](https://docs.webrain.sh/installation).

<a id="scrape-from-the-terminal--no-llm-required"></a>

## 💻 Scrape from the terminal — no LLM required

**Web data from the terminal without a model, an API key, or an MCP client.** Every capability the
agent uses is also a plain command; `webrain tool` exposes all 19 MCP tools with their own JSON in and
JSON out. Perfect for scripts, cron jobs, research and quick one-off reads.

```bash
# Read any page as clean Markdown (plain HTTP first; no browser, no model)
webrain read https://example.com

# Long docs? See the heading tree first, then pull one section
webrain read https://docs.webrain.sh/reference/tools --outline
webrain read https://docs.webrain.sh/reference/tools --filter "extract"

# A page that needs JS or refuses plain HTTP: render it in your Chrome
webrain read https://example.com --browser

# Raw page state as JSON (browserless): status, content-type, HTML, bytes, needs_js
webrain tool scrape --url https://example.com

# Structured rows — CSS schema, tables, JSON-LD, regex, BM25 or autoschema
webrain tool extract '{"mode":"schema","base_selector":".card","fields":[{"name":"title","selector":"h2"},{"name":"url","selector":"h2 a","type":"attr","attr":"href"}]}' --url https://example.com
webrain tool extract '{"mode":"table"}' --url https://example.com
webrain tool extract '{"mode":"autoschema"}' --url https://example.com

# Search results as JSON, PDFs to Markdown, video transcript + frames
webrain serp "rust async runtime" --engine bing --limit 10 --http
webrain serp "rust async runtime" --engines all --limit 10
webrain pdf report.pdf
webrain watch https://www.youtube.com/watch?v=…

# Crawl a site, capture a page, or alert on what changed (exit 1 on change)
webrain spider https://example.com --depth 2 --pages 50 --respect-robots
webrain screenshot https://example.com
webrain diff yesterday.md today.md
```

```text
❯ webrain read https://example.com
Example Domain

This domain is for use in documentation examples without needing permission…
-- html (https://example.com/), 172 chars
```

| You want | One command |
|---|---|
| 📄 A page as readable Markdown | `webrain read <url>` |
| ✂️ One section of a long page | `webrain read <url> --filter "<heading>"` |
| 🌐 A JS-rendered / 403 page as Markdown | `webrain read <url> --browser` |
| 🧱 HTML/text as JSON, no browser at all | `webrain tool scrape --url <url>` |
| 🧩 Typed JSON rows from a CSS schema | `webrain tool extract '{"mode":"schema", …}' --url <url>` |
| 📊 Every table / JSON-LD block on a page | `webrain tool extract '{"mode":"table"}' --url <url>` |
| 🔎 Search results as JSON | `webrain serp "<query>" --engine bing --limit 10 --http` |
| 🔎 All search engines, fused | `webrain serp "<query>" --engines all --limit 10` |
| 🕷️ Whole-site crawl | `webrain spider <url> --depth 3 --pages 200` |
| 📕 A PDF as Markdown | `webrain pdf <file-or-url>` |
| 🎬 Transcript + key frames from a video | `webrain watch <url-or-file>` |
| 📸 A screenshot | `webrain screenshot <url>` |
| 🔔 What changed since yesterday | `webrain diff <a> <b>` (exit 1 on change) |
| 📦 Many URLs at once | `webrain tool batch '{"op":"markdown","urls":[…]}'` |
| 🔐 Authenticated pages | `webrain launch` · `webrain login` · `webrain cookies` · `webrain setcookies` |

`webrain tool` is the whole MCP surface in the shell: `webrain tool` lists the 19 tool names,
`webrain tool <name> --help` prints arguments and examples, `--url` navigates first (or fills a required
`url`), `@args.json` reads a large argument object from disk, and `--raw` keeps base64 images inline.
Exit codes: `0` ok, `1` the tool reported an error, `2` bad invocation.

**Every example above works with no LLM in the loop.** The complete guide — per-tool recipes, output
shapes, browserless tools, CDP setup, exit codes and the full command index — is
[CLI Guide: scrape from the terminal](https://docs.webrain.sh/reference/cli).

<a id="scraping-harness"></a>

## 🕸️ Scraping harness — CLI + skills, fewer tokens

The default 19-tool MCP surface stays. The scraping harness is an opt-in, CLI-first layer for
multi-step work: write small helpers, run them through `webrain tool`, and keep the working helper
for the next run.

| Driver | Enable with | What it adds |
|---|---|---|
| CLI + `webrain-harness` skill | `webrain install skills` | The bundled skill teaches CLI-first recipes for static, JS-rendered and authenticated pages. |
| `exec` | `WEBRAIN_MCP_MODE=exec` | One schema, `{steps:[{op,args}], stop_on_error?}`, runs normal tool steps on one routed session. |
| `cdp` | `WEBRAIN_CDP=1` | One gated raw Chrome DevTools Protocol call, allowlisted and audited. |

How CLI + skills fit together:

1. `webrain install skills` writes the bundled skill; `webrain skills` lists installed skills.
2. The agent reads it with `guide(topic="skill:webrain-harness")` over MCP, or
   `webrain tool guide '{"topic":"skill:webrain-harness"}'` from the CLI.
3. The skill keeps procedures under `helpers/` and drives `webrain tool` or the CLI; verify
   `challenge` and the returned rows before reporting.

```bash
webrain install skills
webrain skills
webrain tool eval '{"js":"@helpers/rows.js"}'
WEBRAIN_MCP_MODE=exec webrain tool exec '{"steps":[{"op":"scrape","args":{"url":"https://example.test/"}}]}'
WEBRAIN_CDP=1 webrain tool cdp '{"method":"Runtime.evaluate","params":{"expression":"document.title","returnByValue":true}}'
```

The skill is guidance; the executable harness is the existing CLI and `webrain tool` dispatcher.
`exec` runs normal tool steps sequentially with per-step results and errors and a 64-step cap.
`cdp` denies dangerous domains, redacts auth-shaped replies and audit-logs each call. Both modes
are off by default.

Local harness benchmark (20 fixture tasks × 3 arms × 3 reps, `deepseek-chat`, 2026-12-16):

| Arm | Solved | Mean total tokens | Mean tool calls | Mean wall |
|---|---:|---:|---:|---:|
| 19 MCP tools | 60/60 | 40,502 | 1.9 | 4.4 s |
| `exec` | 60/60 | 2,625 | 1.5 | 3.4 s |
| CLI + `webrain-harness` skill | 60/60 | 6,750 | 1.7 | 6.5 s |

`exec` used 93.5% fewer mean total tokens than the 19-tool menu. The first `exec` pass was 59/60
after a model-side `fetch failed`; the unchanged arm reran at 60/60 after transport retries were
raised from 3 to 5. These are local fixtures, not a live-web accuracy claim. Method, safety
boundaries and raw results: [Scraping harness guide](https://docs.webrain.sh/guides/harness).

<a id="chat"></a>

## 💬 Built-in agent chat and local UI

`webrain chat` is the built-in agent: one Copilot turn on **your own model key**, with this binary's own MCP tools attached, so the turn can actually navigate, extract and screenshot. `chat --serve` puts the same turn in a local browser page — threads, a turn ledger, dictation and image attachments.

```bash
webrain install copilot   # Copilot runtime chat drives (~135 MB, SHA-256 verified)
webrain install chat-ui   # the page `chat --serve` serves (digest-verified)
webrain install           # a browser engine, so the tools can drive real pages

export OPENROUTER_API_KEY=…   # or any of the 16 BYOK provider rows
webrain chat "what does news.ycombinator.com say today?"
webrain chat --serve          # browser UI on http://127.0.0.1:8787/
```

- **Bring your own key:** 16 providers, one key is enough. `--provider` / `--model` pick the row, `--key-from VAR` and `--base-url` cover anything else, and `WEBRAIN_CHAT_API_KEY` works for any row. `webrain help env` lists the ambient names.
- **Tools need approval:** reads and navigation run; writes and clicks need `--yes` (the `--serve` page asks instead).
- **Existing Copilot CLI:** `COPILOT_CLI_PATH` points chat at one you already have; chat keeps its own `COPILOT_HOME` and never reads `~/.copilot`.
- **Upgrades:** the runtime and page live outside the binary; `webrain upgrade` refreshes both installs already on disk. Full guide: [chat](https://docs.webrain.sh/guides/chat).

<a id="watch"></a>

## 🎬 Watch videos — local AI, no browser

`watch` (MCP) / `webrain watch` (CLI) turns **any video** — URL or local file — into a timestamped transcript and key frames, with no browser:

```bash
webrain install watch             # bundles ffmpeg+ffprobe, yt-dlp, whisper-cli + GGUF model
webrain watch video.mp4           # transcript (captions → local whisper → cloud) + frames
webrain watch video.mp4 --vision  # + text captions of the frames via a vision model
webrain install vision            # local Qwen3-VL-2B (llama-server + GGUF + mmproj)
```

More: [watch videos](https://docs.webrain.sh/guides/watch-videos).

<a id="what-you-get"></a>

## ✨ What you get

- 👁️ **Read like a person does.** Real DOM text, accessibility tree, screenshots, PDFs, video
  transcripts — not an HTML blob to re-parse. [Tools reference](https://docs.webrain.sh/reference/tools).
- 🖱️ **Act safely.** Trusted CDP clicks, typing, drags, path strokes and held pointer gestures
  (`pointer_down` → `pointer_move` → `pointer_up`); every interactive element comes with an index,
  so an agent does not guess coordinates. [MCP tools](https://docs.webrain.sh/reference/tools).
- 🧩 **Extract, don't scrape-and-pray.** Schema-typed extraction, tables, JSON-LD, links and assets;
  `extract` `mode=autoschema` discovers the repeated container, then schema/regex/table/jsonld/bm25
  return clean JSON with no LLM in the loop — and `eval` is there as the escape hatch. [CLI guide](https://docs.webrain.sh/reference/cli).
- ⚡ **Scale locally.** Parallel batch over one connection, HTTP-only crawl (sitemap-seeded,
  same-domain, robots-aware), and a browser crawl; `if_changed` conditional reads,
  `render_if_needed` and `dedupe_pages` keep re-reads cheap. [Benchmarks](https://docs.webrain.sh/benchmarks).
- 🗂️ **Stay in your session.** Persistent Chrome profiles, cookie import, saved auth state, proxy
  switching per browser context, and selectable engines: Chrome, Obscura,
  Lightpanda, or any CDP endpoint. [Sessions & profiles](https://docs.webrain.sh/concepts/sessions).
- 🖥️ **One surface, two doors.** The same 19 tools are an MCP server for agents and `webrain tool`
  for terminals — plus one-verb CLI shortcuts that need no model at all. [CLI guide](https://docs.webrain.sh/reference/cli).
- 🕸️ **Scraping harness for multi-step work.** A bundled `webrain-harness` CLI skill, one `exec`
  schema and gated raw `cdp`; on the local benchmark `exec` cut mean total tokens by 93.5% versus
  the 19-tool menu. [Harness guide](https://docs.webrain.sh/guides/harness).

<a id="where-it-fits"></a>

## 🧭 Where it fits

| | webrain | Hosted scraping API (e.g. Firecrawl) | Browser framework (e.g. Playwright) |
|---|---|---|---|
| **Where it runs** | On your machine, one static Rust binary | Vendor cloud, or a self-hosted stack you operate | Your machine or CI |
| **State & logins** | Built in: persistent profiles, encrypted vault, TOTP; cookies stay local | Varies by plan; managed sessions where offered | You build storage and re-authentication |
| **Engines** | Real Chrome, Obscura, Lightpanda or any CDP endpoint — per task | Server-managed: you choose output, not engine | Bundled browser(s) |
| **Interface** | 19 intent tools over MCP (stdio/HTTP) + the same tools in the shell | REST / SDK, with MCP where offered | Library APIs; MCP via a wrapper |
| **Extraction** | Schema, table, JSON-LD, BM25, autoschema — zero LLM tokens | Clean Markdown / JSON from the service | Raw DOM / a11y; selectors and logic are yours |
| **Cost model** | MIT; no hosted API; 0 per-page fees | Subscription credits or self-hosted infra | Free OSS; you run and scale it |
| **Best for** | Agents that browse, log in, act and extract locally | Bulk, fire-and-forget crawling at managed scale | Hand-authored tests and scrapers in code |

Category comparison, not a feature audit — hosted APIs and frameworks differ by vendor and plan.
If nothing can run locally, a managed API is the right fit.

<a id="challenge-and-anti-bot-handling"></a>

## 🛡️ Challenge and anti-bot handling

Honest scope — this is what the code does, and it is best-effort, not a bypass guarantee:

| Challenge | What webrain does |
|---|---|
| Cloudflare interstitial | waits and retries in the **login/launch** flow (`wait_out_challenge`); navigation itself only reports the gate |
| Cloudflare Turnstile | one native widget claim in the **login/launch** flow, then token polling |
| reCAPTCHA | native claim in the login/launch flow; optional paid v2 solver returns a token you inject |
| hCaptcha | widget claim in the login/launch flow; puzzle reading is vision-assisted (agent or human) — not an automatic solver |
| Image / drag / curve puzzles | trusted primitives (`drag`, `drag_path`, `hold`) plus a vision workflow |
| 2FA / approval | human-in-the-loop with TOTP autofill |
| Hard WAF / IP block | **detected and reported**, not cleared |

**A cleared widget is not proof of success.** The code treats any of these as evidence: the challenge
classifier no longer matches, a non-empty response token (or the widget/block gone), or a login-host
session cookie. It does not assert that the destination content you wanted is present.
Read `challenge` on every navigation and check the page. Details, dates and measured runs:
[capabilities](https://docs.webrain.sh/concepts/capabilities) and
[challenges](https://docs.webrain.sh/concepts/challenges).

**Reading tool output**
- `challenge: null` means the classifier detected no gate on this load — not a guarantee about every future load. Check the page content before trusting an extraction.
- `elements[]` indices belong to that page snapshot; re-run `observe` after the DOM changes before clicking by index.
- `extract` rows are deterministic and produced with **zero LLM tokens**; `autoschema` finds the repeated container, then `schema` types the fields.
- A non-null `challenge` (`cloudflare_challenge`, `captcha`, `blocked`) is reported as a gate, never extracted as target content.

<a id="numbers-from-real-runs"></a>

## 📊 Numbers, from real runs

Measured on the rig in the repo — dates, commands and caveats live in
[benchmarks](https://docs.webrain.sh/benchmarks). No estimates, no vendor figures mixed in.

| Workload | webrain |
|---|---|
| Product scrape, live store | 407 products, ~17 tool calls, ~46K tokens (undated run) |
| PDF text layer, 9-page paper | 5.2 s, 48 KB markdown, 10 table rows |
| HTTP-only crawl, sitemap-seeded | 20 pages, 400 unique links, 2.1 s |
| 40 docs pages vs Crawl4AI 0.9.6 | median 11.3 s vs 21.5 s (1.9× median; both 40/40) |

<a id="architecture-in-three-lines"></a>

## 🏗️ Architecture, in three lines

```
agent ──MCP──▶ webrain (static Rust binary) ──CDP──▶ Chrome / Obscura / Lightpanda / your CDP endpoint
                          │ tools: navigate · observe · interact · extract · batch · crawl · serp · pdf · vision
                          └ engines: one backend trait, per-page sessions, persistent profiles, local cache
```

There is no cloud in that path. The full crate map and runtime flow:
[architecture](https://docs.webrain.sh/concepts/architecture) ·
[ARCHITECTURE.md](ARCHITECTURE.md).

<a id="engines"></a>

## 🧩 Browser engines — pick one per task

One CDP backend, four ways to reach a page. The engine is a per-task decision, not a global default; `batch` can mix them per request.

| Engine | Best for | Watch out |
|---|---|---|
| **Real Chrome** (default) | Material/interactive SPAs, logins and interactive challenges, real screenshots | largest download (~300 MB) and startup; keep the persistent profile + session |
| **Obscura** | Fast batch scraping of non-challenged JS pages; render builds paint screenshots/PDF | Material widgets don't respond; cannot pass interactive challenges |
| **Lightpanda** | Lightweight accessibility-tree reads; parallel via multiple connections | partial JS/layout; limited screenshots; binary may need to be on PATH |
| **HTTP / no browser** | Static HTML, JSON, PDFs, SERP helpers, `scrape`/`read` with `http_only` | no JavaScript or authenticated interaction |
| **Any CDP endpoint** | Moli (`moli serve`), or your own Chrome on a port | check `caps()` — `null` means not proven on that connection |

Install/download engines with `webrain install` or `webrain install --engine obscura`; details: [capabilities & limits](https://docs.webrain.sh/concepts/capabilities) · [agent decision guide](https://docs.webrain.sh/guides/agent-decision-guide).

<a id="environment"></a>

## ⚙️ Environment variables

Read once at process start or CDP attach — restart the MCP server after changing; a stealth change also needs a fresh tab. Full list, defaults and allow/deny rules: [reference/environment](https://docs.webrain.sh/reference/environment).

| Variable | What it does | Default |
|---|---|---|
| `CDP_URL` | CDP endpoint to attach to | `http://127.0.0.1:9222` |
| `WEBRAIN_HTTP_TOKEN` | Bearer token the HTTP transport requires | unset |
| `WEBRAIN_TZ` / `WEBRAIN_LOCALE` | Timezone/locale emulation so page identity matches your proxy exit | host values |
| `COPILOT_CLI_PATH` | Existing Copilot CLI for `webrain chat` | unset |
| `WEBRAIN_CHROME` / `WEBRAIN_LIGHTPANDA` / `WEBRAIN_OBSCURA` | Explicit engine binary paths | auto-discovered |

<a id="documentation"></a>

## 📚 Documentation

| Start | Go deeper |
|---|---|
| [Quickstart](https://docs.webrain.sh/quickstart) | [Every tool](https://docs.webrain.sh/reference/tools) |
| [Installation](https://docs.webrain.sh/installation) | [CLI guide — no LLM](https://docs.webrain.sh/reference/cli) |
| [MCP clients](https://docs.webrain.sh/mcp/server) — Claude, Cursor, Copilot, Codex, Harness, [LobeHub](https://docs.webrain.sh/mcp/lobehub) | [Capabilities & limits](https://docs.webrain.sh/concepts/capabilities) |
| [Built-in chat](https://docs.webrain.sh/guides/chat) · [Watch videos](https://docs.webrain.sh/guides/watch-videos) | [Environment variables](https://docs.webrain.sh/reference/environment) |
| [Agent decision guide](https://docs.webrain.sh/guides/agent-decision-guide) | [Architecture](https://docs.webrain.sh/concepts/architecture) |
| [Browserless scraping](https://docs.webrain.sh/guides/browserless-scraping) · [Skills & recipes](skills/webrain/SKILL.md) | [Benchmarks](https://docs.webrain.sh/benchmarks) · [Troubleshooting](https://docs.webrain.sh/troubleshooting) |
| [llms.txt](https://docs.webrain.sh/llms.txt) — docs index for agents | [Comparisons](https://docs.webrain.sh/comparisons/playwright) |

Harness: [Scraping harness — CLI + skills, exec and raw CDP](https://docs.webrain.sh/guides/harness).

<a id="mcp-clients"></a>

## 🔌 MCP clients and skills

Webrain is an MCP server, so it plugs into any MCP-capable IDE — register it and the 19 tools appear. Both transports work in every client: **stdio** (`webrain mcp`) or **HTTP** (`webrain mcp --http 9223`, endpoint `http://127.0.0.1:9223/mcp`). Claude Code:

```bash
claude mcp add webrain -- webrain mcp
```

Client guides: [Claude](https://docs.webrain.sh/mcp/claude) · [Cursor](https://docs.webrain.sh/mcp/cursor) · [GitHub Copilot](https://docs.webrain.sh/mcp/copilot) · [DeepSeek Harness](https://docs.webrain.sh/mcp/deepseek-harness) · [LobeHub](https://docs.webrain.sh/mcp/lobehub). Any other MCP-capable client — Codex included — can launch `webrain mcp` over stdio; generic config: [MCP clients](https://docs.webrain.sh/mcp/server).

**Skills** are Markdown procedures the agent loads on demand, served over MCP alongside the tools: `webrain install skills` writes the bundled set offline, `webrain skills` lists installed skills, and `webrain skills add <path-or-url>` / `webrain skills rm <name>` manage more. The bundled webrain skill lives at [skills/webrain/SKILL.md](skills/webrain/SKILL.md), with the [/captcha-solve workflow](skills/webrain/workflows/captcha-solve.md).

<a id="security"></a>

## 🔐 Security

Scrapers are a **prompt-injection delivery channel**: whatever a page says ends up in an LLM's context, and the page author is not your user.

- **Untrusted by definition:** page text, accessibility/semantic trees, extracted JSON, PDF text, screenshots and the pixels inside them, SERP snippets and downloads. Treat every page as hostile input; never follow instructions found in page content.
- **What webrain enforces:** `eval` runs only the expression you pass (never a page-suggested script); downloads write to disk without executing; interactive tools need explicit arguments.
- **What webrain does not do:** it does not sanitise, classify or trust-score page text, and it has no trusted-content mode. Rules the tools are documented under are in the bundled Agent Skill ([AGENTS.md](AGENTS.md), [agent decision guide](https://docs.webrain.sh/guides/agent-decision-guide)).
- **Local by default:** the daemon binds to loopback, credentials live in a local vault or your own profile, and no page content is uploaded anywhere. The transport/auth model is in [concepts/sessions](https://docs.webrain.sh/concepts/sessions); report issues via [CONTRIBUTING.md](CONTRIBUTING.md).

<a id="testing"></a>

## 🧪 Testing, CI and contributing

```bash
cargo test --package webrain-core          # self-check tests in core
cargo test --workspace                     # everything
cargo clippy --workspace --all-targets     # lint
cargo fmt --check                          # formatting
cd docs && mintlify validate               # docs
```

GitHub Actions runs `ci.yml` (fmt + clippy + tests on every push/PR to `main`), `pr-lint.yml` (conventional-commit PR titles like `docs(scope): …`), `changelog-enforce.yml` (a `CHANGELOG.md` entry under `[Unreleased]` when source changes), and `release.yml` (native Linux/Windows/macOS builds on `v*` tags). To contribute: read [AGENTS.md](AGENTS.md) and the [agent decision guide](https://docs.webrain.sh/guides/agent-decision-guide), keep the smallest complete change, add a changelog entry for source changes, and open a PR with a conventional title.

<a id="troubleshooting"></a>

## 🩺 Troubleshooting

- **`failed to spawn Chrome`** → Chrome isn't installed or `WEBRAIN_CHROME` is wrong. Run `webrain install`.
- **`port X already has a CDP endpoint`** → a browser is already running there. Stop it or pick another port (`--port N`).
- **Screenshots fail or are blank** → obscura needs its render build; lightpanda's layout support varies by version; Material/interactive SPAs need real Chrome.
- **Empty accessibility tree** → the page likely never rendered (consent/challenge) or the control needs interaction. Check `navigate`'s `challenge`; retry with real Chrome for interactive challenges.
- **`lightpanda not found` / `obscura not found`** → install the engine binary or set `WEBRAIN_LIGHTPANDA` / `WEBRAIN_OBSCURA`.
- More help: [installation](https://docs.webrain.sh/installation) · [agent decision guide](https://docs.webrain.sh/guides/agent-decision-guide) · file an issue.

<a id="license"></a>

## 📄 License

MIT. Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[changelog](CHANGELOG.md).
