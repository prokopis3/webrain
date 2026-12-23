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
  <a href="https://docs.webrayn.dev"><img alt="Docs" src="https://img.shields.io/badge/docs-docs.webrayn.dev-65a30d?style=flat-square" /></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue?style=flat-square" />
  <img alt="Tools" src="https://img.shields.io/badge/MCP%20tools-19-65a30d?style=flat-square" />
  <img alt="Engines" src="https://img.shields.io/badge/engines-Chrome%20%7C%20Obscura%20%7C%20Lightpanda%20%7C%20any%20CDP-0e7490?style=flat-square" />
</p>

<p align="center">
  <b>Latest release:</b> v0.24.3 (2026-12-18) ·
  <a href="https://github.com/prokopis3/webrain/releases">Releases</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/prokopis3/webrain/pkgs/container/webrain">Docker image</a>
</p>

<p align="center">
  <a href="#install">🚀 Install</a> · <a href="#scrape-from-the-terminal--no-llm-required">💻 CLI, no LLM</a> ·
  <a href="#one-real-run-input--output">🎬 Real run</a> · <a href="#what-you-get">✨ What you get</a> ·
  <a href="#where-it-fits">🧭 Where it fits</a> · <a href="#challenge-and-anti-bot-handling">🛡️ Challenges</a> ·
  <a href="#numbers-from-real-runs">📊 Numbers</a> · <a href="#architecture-in-three-lines">🏗️ Architecture</a> ·
  <a href="#documentation">📚 Docs</a>
</p>

![A recorded webrain run: navigate on Hacker News, then extract returning 30 typed rows](docs/images/demo-run.gif)

<sub>One recorded run, 2026-12-11, Chrome 158 on a laptop: `webrain tool navigate` then
`webrain tool extract`. Real output, trimmed. No API key, no hosted service.</sub>

<a id="install"></a>

## 🚀 Install

Paste this into Claude Code, Cursor, Copilot, Codex, DeepSeek Harness, or any agent with shell access:

```text
Install webrain from https://docs.webrayn.dev/installation, run `webrain install` once,
register `webrain mcp` as a stdio MCP server in my client, then verify with `webrain doctor`
and call navigate + extract on https://example.com. Report both results.
```

Or install it yourself — one binary, no runtime toolchain:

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
webrain doctor           # proves the install end to end
claude mcp add webrain -- webrain mcp            # stdio; --http 9223 also supported
```

Or run the published container (GHCR, linux/amd64 — pulls automatically; pin a tag such as `0.24.3`, or build locally with `docker build -f docker/Dockerfile -t webrain .`):

```bash
docker run --rm -it ghcr.io/prokopis3/webrain:latest mcp
```

More paths — Homebrew, Scoop, `cargo install`, manual binary, from source — are in
[installation](https://docs.webrayn.dev/installation). Node 18+ users will get the same
SHA-256-verified binary through the `@webrain/cli` npx wrapper — **not published yet**;
status and usage are in [installation-npx](https://docs.webrayn.dev/installation-npx).

### Pick your path

| I am… | Start with |
|---|---|
| 🤖 **An agent user** (Claude Code, Cursor, Copilot, Codex, DeepSeek Harness) | Paste the install prompt above, or register `claude mcp add webrain -- webrain mcp`. Connect guide: [MCP clients](https://docs.webrayn.dev/mcp/server). |
| 💻 **Working in a terminal — no LLM** | `webrain read https://example.com` — one binary, no model, no API key. Full guide: [CLI guide](https://docs.webrayn.dev/reference/cli). |
| 📦 **Shipping in a container or CI** | `docker run --rm -it ghcr.io/prokopis3/webrain:latest mcp` — published GHCR image, or build from `docker/Dockerfile`. See [Deployment](https://docs.webrayn.dev/deployment). |

**Platforms & prerequisites.** Native binaries: Linux x86_64/aarch64 (glibc; static musl for x86_64), macOS arm64/x86_64, Windows x86_64/aarch64. No runtime toolchain is required. Node 18+ is only needed for the forthcoming `@webrain/cli` npx wrapper. The published container is `linux/amd64`. Details: [Installation](https://docs.webrayn.dev/installation).

> [!IMPORTANT]
> `@webrain/cli` on npm is **not published yet** (the registry returns 404). Use the installers above or run the shim from a checkout; status and usage: [installation-npx](https://docs.webrayn.dev/installation-npx).

> [!NOTE]
> Docker is published at **`ghcr.io/prokopis3/webrain`** with `latest` and version tags such as `0.24.3` (linux/amd64). For loopback HTTP MCP with persistent volumes use `docker compose -f docker/docker-compose.yml up -d`; to build for another platform use `docker build -f docker/Dockerfile -t webrain .`.

<a id="scrape-from-the-terminal--no-llm-required"></a>

## 💻 Scrape from the terminal — no LLM required

**Web data from the terminal without a model, an API key, or an MCP client.** Every capability the
agent uses is also a plain command; `webrain tool` exposes all 19 MCP tools with their own JSON in and
JSON out. Perfect for scripts, cron jobs, research and quick one-off reads.

```bash
# Read any page as clean Markdown (plain HTTP first; no browser, no model)
webrain read https://example.com

# Long docs? See the heading tree first, then pull one section
webrain read https://docs.webrayn.dev/reference/tools --outline
webrain read https://docs.webrayn.dev/reference/tools --filter "extract"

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
[CLI Guide: scrape from the terminal](https://docs.webrayn.dev/reference/cli).

<a id="one-real-run-input--output"></a>

## 🎬 One real run, input → output

```
❯ webrain tool navigate '{"url":"https://news.ycombinator.com/"}'
{
  "url": "https://news.ycombinator.com/",
  "title": "Hacker News",
  "challenge": null,
  "elements": [ { "index": 0, "tag": "a", … } ],
  "text": "Hacker News new | past | comments | ask | show | jobs | submit …"
}
```

```
❯ webrain tool extract '{"mode":"schema","base_selector":".athing",
    "fields":[{"name":"rank","selector":".rank"},
              {"name":"title","selector":".titleline a"},
              {"name":"url","selector":".titleline a","type":"attr","attr":"href"}]}'
{
  "count": 30,
  "data": [
    { "rank": "1.", "title": "Stop the STOP CSAM Act",
      "url": "https://blog.cryptographyengineering.com/2026/12/11/…" },
    { "rank": "2.", "title": "OpenFace – a permanent archive for open-source AI models",
      "url": "https://openface.co/" },
    … 28 more rows
  ]
}
```

Every MCP tool returns typed JSON, and a page that is gated says so in `challenge` instead of
pretending it loaded. 19 tools in total — [reference](https://docs.webrayn.dev/reference/tools).

**How to read this output**
- `challenge: null` means the classifier detected no gate on this load — not a guarantee about every future load. Check the page content before trusting an extraction.
- `elements[]` indices belong to that page snapshot; re-run `observe` after the DOM changes before clicking by index.
- `extract` rows are deterministic and produced with **zero LLM tokens**; `autoschema` finds the repeated container, then `schema` types the fields.
- A non-null `challenge` (`cloudflare_challenge`, `captcha`, `blocked`) is reported as a gate, never extracted as target content.

<a id="what-you-get"></a>

## ✨ What you get

- 👁️ **Read like a person does.** Real DOM text, accessibility tree, screenshots, PDFs, video
  transcripts — not an HTML blob to re-parse. [Tools reference](https://docs.webrayn.dev/reference/tools).
- 🖱️ **Act safely.** Trusted CDP clicks, typing, drags, path strokes and held pointer gestures
  (`pointer_down` → `pointer_move` → `pointer_up`); every interactive element comes with an index,
  so an agent does not guess coordinates. [MCP tools](https://docs.webrayn.dev/reference/tools).
- 🧩 **Extract, don't scrape-and-pray.** Schema-typed extraction, tables, JSON-LD, links and assets;
  `extract` `mode=autoschema` discovers the repeated container, then schema/regex/table/jsonld/bm25
  return clean JSON with no LLM in the loop — and `eval` is there as the escape hatch. [CLI guide](https://docs.webrayn.dev/reference/cli).
- ⚡ **Scale locally.** Parallel batch over one connection, HTTP-only crawl (sitemap-seeded,
  same-domain, robots-aware), and a browser crawl; `if_changed` conditional reads,
  `render_if_needed` and `dedupe_pages` keep re-reads cheap. [Benchmarks](https://docs.webrayn.dev/benchmarks).
- 🗂️ **Stay in your session.** Persistent Chrome profiles, cookie import, saved auth state, proxy
  switching per browser context, and selectable engines: Chrome, Obscura,
  Lightpanda, or any CDP endpoint. [Sessions & profiles](https://docs.webrayn.dev/concepts/sessions).
- 🖥️ **One surface, two doors.** The same 19 tools are an MCP server for agents and `webrain tool`
  for terminals — plus one-verb CLI shortcuts that need no model at all. [CLI guide](https://docs.webrayn.dev/reference/cli).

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
[capabilities](https://docs.webrayn.dev/concepts/capabilities) and
[challenges](https://docs.webrayn.dev/concepts/challenges).

<a id="numbers-from-real-runs"></a>

## 📊 Numbers, from real runs

Measured on the rig in the repo — dates, commands and caveats live in
[benchmarks](https://docs.webrayn.dev/benchmarks). No estimates, no vendor figures mixed in.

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
[architecture](https://docs.webrayn.dev/concepts/architecture) ·
[ARCHITECTURE.md](ARCHITECTURE.md).

<a id="documentation"></a>

## 📚 Documentation

| Start | Go deeper |
|---|---|
| [Quickstart](https://docs.webrayn.dev/quickstart) | [Every tool](https://docs.webrayn.dev/reference/tools) |
| [Installation](https://docs.webrayn.dev/installation) | [CLI guide — no LLM](https://docs.webrayn.dev/reference/cli) |
| [MCP clients](https://docs.webrayn.dev/mcp/server) — Claude, Cursor, Copilot, Harness | [Capabilities & limits](https://docs.webrayn.dev/concepts/capabilities) |
| [Agent decision guide](https://docs.webrayn.dev/guides/agent-decision-guide) | [Architecture](https://docs.webrayn.dev/concepts/architecture) |
| [Skills & recipes](skills/webrain/SKILL.md) | [Benchmarks](https://docs.webrayn.dev/benchmarks) |
| [llms.txt](https://webrayn.dev/llms.txt) — docs index for agents | [Comparisons](https://docs.webrayn.dev/comparisons/playwright) |

<a id="security"></a>

## 🔐 Security

Page content is untrusted input. The daemon binds to loopback by default, credentials live in a
local vault or your own profile, and no page content is uploaded anywhere. The security model is
documented in [concepts/sessions](https://docs.webrayn.dev/concepts/sessions); report issues and security findings via
[CONTRIBUTING.md](CONTRIBUTING.md).

<a id="license"></a>

## 📄 License

MIT. Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[changelog](CHANGELOG.md).
