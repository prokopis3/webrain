# webrain — OpenClaw bundle plugin

Browser scraping, crawling and anti-bot navigation for OpenClaw, backed by the
`webrain` MCP server (19 tools: `navigate`, `observe`, `extract`, `interact`,
`network`, `batch`, `crawl`, `scrape`, `search`, `serp`, `session`, `vision`,
`pdf`, `download`, `watch`, `eval`, `eval_in_frame`, `stats`, `guide`).

The bundle ships both surfaces:

- `skills/webrain/` — the bundled operator skills: the `webrain` router, the
  CLI-first `webrain-harness` skill, the sibling research/extraction/monitoring
  skills, plus `references/` and `workflows/`.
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
| `WEBRAIN_SKILLS_DIR` | directory `guide` reads operator skills from (the bundle ships the skill files; `webrain install skills` fills a CLI/other-client directory) |
| `WEBRAIN_MCP_MODE` | `exec` opts into the single `exec` schema: a sequential program of normal tool steps on one routed session (no nested exec/session management, 64-step cap). Off by default; the 19-tool menu is unchanged |
| `WEBRAIN_CDP` | `1` opts into the gated `cdp` raw DevTools Protocol call: allowlisted domains, denied Browser/process methods, redacted cookie/auth replies, audit-logged. `cdp` runs on the routed page (from the CLI pair it with `navigate` in one `exec` program). Off by default |

This bundle sets `WEBRAIN_STEALTH_NOISE=0` for the MCP child process.
It does **not** set `WEBRAIN_MCP_MODE` or `WEBRAIN_CDP`; enable them per
deployment when you want `exec` or raw `cdp`.

## First run

```bash
webrain install                 # Chrome for Testing
webrain install skills          # bundled skills for CLI/other clients (bundle already ships them)
webrain mcp --help              # confirm the MCP server entry point
openclaw plugins install @prokopis3/webrain   # or the ClawHub package name
```

Then ask for a scrape; the skill routes to `navigate` first and reads
the `challenge` field before extracting anything.

## Notes

- Challenge page ≠ successful navigation. Read `challenge` on every navigate.
- Protected flows use real Chrome + a persistent profile + a session; never the
  anonymous → blocked → fresh browser loop.
- Whole-site work belongs in `crawl` (per-origin robots, per-domain
  pacing, retry with `Retry-After`, replay cache); many-URL work in
  `batch`.
- The `webrain-harness` skill uses the CLI + `webrain tool` bridge and reuses
  helper JS files; it needs neither opt-in flag. `exec` and `cdp` sequence or
  expose existing tools — neither is a CAPTCHA/Cloudflare bypass; a human still
  handles an interactive gate the native path cannot claim.

MIT licensed. Source: https://github.com/prokopis3/webrain
