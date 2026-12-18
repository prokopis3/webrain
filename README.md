<p align="center">
  <img src="assets/webrain-logo-rounded.png" width="132" alt="webrain" />
</p>

<h3 align="center">A local browser your agent can keep.</h3>

<p align="center">
  <strong>WebRain gives any AI agent a browser it can keep</strong> — navigation, page reading, trusted interaction,
  schema-typed extraction and crawling — as one static Rust binary over MCP, running locally on a Chrome
  you control, with persistent sessions and no hosted API.
</p>

<p align="center">
  <a href="https://github.com/prokopis3/webrain/releases"><img alt="Latest release" src="https://badgen.net/github/release/prokopis3/webrain?icon=github" /></a>
  <a href="LICENSE"><img alt="MIT" src="https://img.shields.io/badge/license-MIT-blue?style=flat-square" /></a>
  <a href="https://docs.webrayn.dev"><img alt="Docs" src="https://img.shields.io/badge/docs-docs.webrayn.dev-2563EB?style=flat-square" /></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-Linux%20%7C%20macOS%20%7C%20Windows-blue?style=flat-square" />
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#one-real-run-input--output">Real run</a> ·
  <a href="#what-you-get">What you get</a> · <a href="#challenge-and-anti-bot-handling">Challenges</a> ·
  <a href="#numbers-from-real-runs">Numbers</a> · <a href="#architecture-in-three-lines">Architecture</a> ·
  <a href="#documentation">Docs</a>
</p>

![A recorded webrain run: navigate on Hacker News, then extract returning 30 typed rows](docs/images/demo-run.gif)

<sub>One recorded run, 2026-12-11, Chrome 158 on a laptop: `webrain tool navigate` then
`webrain tool extract`. Real output, trimmed. No API key, no hosted service.</sub>

## Install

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

More paths — Homebrew, Scoop, `cargo install`, manual binary, from source — are in
[installation](https://docs.webrayn.dev/installation). Node 18+ users will get the same
SHA-256-verified binary through the `@webrain/cli` npx wrapper — **not published yet**;
status and usage are in [installation-npx](https://docs.webrayn.dev/installation-npx).

## One real run, input → output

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

## What you get

- **Read like a person does.** Real DOM text, accessibility tree, screenshots, PDFs, video
  transcripts — not an HTML blob to re-parse.
- **Act safely.** Trusted CDP clicks, typing, drags, path strokes and held pointer gestures
  (`pointer_down` → `pointer_move` → `pointer_up`); every interactive element comes with an index,
  so an agent does not guess coordinates.
- **Extract, don't scrape-and-pray.** Schema-typed extraction, tables, JSON-LD, links and assets;
  `extract` `mode=autoschema` discovers the repeated container, then schema/regex/table/jsonld/bm25
  return clean JSON with no LLM in the loop — and `eval` is there as the escape hatch.
- **Scale locally.** Parallel batch over one connection, HTTP-only crawl (sitemap-seeded,
  same-domain, robots-aware), and a browser crawl; `if_changed` conditional reads,
  `render_if_needed` and `dedupe_pages` keep re-reads cheap.
- **Stay in your session.** Persistent Chrome profiles, cookie import, saved auth state, proxy
  switching per browser context, and selectable engines: Chrome, Obscura,
  Lightpanda, or any CDP endpoint.

## Challenge and anti-bot handling

Honest scope — this is what the code does, and it is best-effort, not a bypass guarantee:

| Challenge | What WebRain does |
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

## Numbers, from real runs

Measured on the rig in the repo — dates, commands and caveats live in
[benchmarks](https://docs.webrayn.dev/benchmarks). No estimates, no vendor figures mixed in.

| Workload | WebRain |
|---|---|
| Product scrape, live store | 407 products, ~17 tool calls, ~46K tokens (undated run) |
| PDF text layer, 9-page paper | 5.2 s, 48 KB markdown, 10 table rows |
| HTTP-only crawl, sitemap-seeded | 20 pages, 400 unique links, 2.1 s |
| 40 docs pages vs Crawl4AI 0.9.6 | median 11.3 s vs 21.5 s (1.9× median; both 40/40) |

## Architecture, in three lines

```
agent ──MCP──▶ webrain (static Rust binary) ──CDP──▶ Chrome / Obscura / Lightpanda / your CDP endpoint
                          │ tools: navigate · observe · interact · extract · batch · crawl · serp · pdf · vision
                          └ engines: one backend trait, per-page sessions, persistent profiles, local cache
```

There is no cloud in that path. The full crate map and runtime flow:
[architecture](https://docs.webrayn.dev/concepts/architecture) ·
[ARCHITECTURE.md](ARCHITECTURE.md).

## Documentation

| Start | Go deeper |
|---|---|
| [Quickstart](https://docs.webrayn.dev/quickstart) | [Every tool](https://docs.webrayn.dev/reference/tools) |
| [Installation](https://docs.webrayn.dev/installation) | [Capabilities & limits](https://docs.webrayn.dev/concepts/capabilities) |
| [MCP clients](https://docs.webrayn.dev/mcp/server) — Claude, Cursor, Copilot, Harness | [Architecture](https://docs.webrayn.dev/concepts/architecture) |
| [Agent decision guide](https://docs.webrayn.dev/guides/agent-decision-guide) | [Benchmarks](https://docs.webrayn.dev/benchmarks) |
| [Skills & recipes](skills/webrain/SKILL.md) | [Comparisons](https://docs.webrayn.dev/comparisons/playwright) |

`llms.txt` (https://webrayn.dev/llms.txt) indexes the docs for agents.

## Security

Page content is untrusted input. The daemon binds to loopback by default, credentials live in a
local vault or your own profile, and no page content is uploaded anywhere. The security model is
documented in [concepts/sessions](https://docs.webrayn.dev/concepts/sessions); report issues and security findings via
[CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT. Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md) and the
[changelog](CHANGELOG.md).
