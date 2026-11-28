# webrain — OpenClaw bundle plugin

Browser scraping, crawling and anti-bot navigation for OpenClaw, backed by the
`webrain` MCP server (19 tools: `navigate`, `observe`, `extract`, `interact`,
`network`, `batch`, `crawl`, `scrape`, `search`, `serp`, `session`, `vision`,
`pdf`, `download`, `watch`, `eval`, `stats`, `guide`).

The bundle ships both surfaces:

- `skills/webrain/` — the agent-facing skill that routes a task to the right
  browser engine, wait strategy and extractor (with `references/` and
  `workflows/`).
- `.mcp.json` — the `webrain mcp` stdio server, so OpenClaw exposes the tools
  as `webrain__<tool>`.

## Requirements

- `webrain` on `PATH` (`cargo install --path .` from the repo, or a release
  binary). Verify with `webrain --version`.
- Browser engines: `webrain install` (Chrome for Testing) and, optionally,
  `webrain install --engine obscura` / `webrain lightpanda` for the fast CDP
  engines. Real Chrome is required for challenged or authenticated sites.
- A CDP endpoint for browser work: `CDP_URL` (default `http://127.0.0.1:9222`)
  or `cdp_urls` per call.

## Configuration

Environment (read when the MCP server starts; a tool call cannot change it):

| Variable | Purpose |
|---|---|
| `CDP_URL` | default CDP endpoint for browser tools |
| `WEBRAIN_PROXIES` | proxy rotation pool for HTTP tools and launches |
| `WEBRAIN_STEALTH_NOISE` | `0` disables the injected stealth shim (fixes hydration-sensitive SPAs) |
| `WEBRAIN_TZ` / `WEBRAIN_LOCALE` | match emulated timezone/locale to the proxy exit |

This bundle sets `WEBRAIN_STEALTH_NOISE=0` for the MCP child process.

## First run

```bash
webrain install                 # Chrome for Testing
webrain mcp --help              # confirm the MCP server entry point
openclaw plugins install @prokopis3/webrain   # or the ClawHub package name
```

Then ask for a scrape; the skill routes to `webrain_navigate` first and reads
the `challenge` field before extracting anything.

## Notes

- Challenge page ≠ successful navigation. Read `challenge` on every navigate.
- Protected flows use real Chrome + a persistent profile + a session; never the
  anonymous → blocked → fresh browser loop.
- Whole-site work belongs in `webrain_crawl` (per-origin robots, per-domain
  pacing, retry with `Retry-After`, replay cache); many-URL work in
  `webrain_batch`.

MIT licensed. Source: https://github.com/prokopis3/webrain
