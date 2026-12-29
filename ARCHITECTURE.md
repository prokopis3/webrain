# webrain — Architecture

> The current map: what the pieces are, where they live, and how a request flows.
> Source of truth for the tool list is `webrain-mcp/src/tools.rs::list_tools()`;
> for the workspace layout it is the Cargo manifests.

webrain is a **portable, LLM-agnostic browser-automation and scraping server** in
Rust. One binary is a CLI, an MCP stdio server, and an MCP HTTP server. The model
decides what to do from the user's prompt; there is **no intent detection in the
code** and **no model in the extraction path** — extraction is JSON / regex /
JSON-LD / table / autoschema / BM25, so replies are typed JSON rather than HTML.

## Workspace

```text
webrain (bin) ─────────► webrain-mcp ─────────► webrain-core ─────────► CDP
CLI subcommands         stdio + HTTP JSON-RPC   BrowserBackend + engines  Chrome / Obscura / Lightpanda
```

| Crate / tree | Kind | Owns |
|---|---|---|
| `webrain-core` | library | `BrowserBackend` + `CdpBackend`, engines, extraction, vault, proxy, SERP, local media/vision, install/launch, operator skills |
| `webrain-mcp` | library | stdio and HTTP JSON-RPC transports; `tools.rs` owns the tool surface and one `call_tool` dispatcher |
| `webrain-cli` | binary | subcommand routing; the optional `chat` feature adds the chat runtime and browser UI |
| `integrations/dsh-webrain` | bundle | DeepSeek Harness profile bundle wrapping the same MCP server |
| `clawhub/` | publish tree | OpenClaw/ClawHub bundle sources and its skill copy |
| `skills/webrain/` | shipped assets | operator skill compiled into the binary with `include_str!` |

The workspace is three Cargo members (`webrain-core`, `webrain-mcp`,
`webrain-cli`), edition 2024. The CLI deliberately does not use `clap`; it is a
small `match`-based subcommand router.

## `webrain-core/src`

| Module | Responsibility |
|---|---|
| `browser.rs` | `BrowserBackend` trait; `PageState`, `PageResult`, `InteractiveElement` |
| `backends/cdp.rs` | `CdpBackend` — the only backend. Chrome, Obscura and Lightpanda all speak CDP |
| `engines.rs` | spider (BFS/DFS/best-first + AutoThrottle), vision tiles, batch results, extraction, BM25 |
| `read.rs` | `webrain read`: page as Markdown over HTTP, no browser and no model |
| `install.rs` | engine/model downloads and discovery, with one portable progress bar for every installer |
| `launch.rs` | spawn an engine and wait for its CDP endpoint |
| `vault.rs` | encrypted credentials (AES-256-GCM) and RFC 6238 TOTP |
| `login.rs` | fill a login form over CDP; status-only reply |
| `proxy.rs` | rotation pool (`WEBRAIN_PROXIES`) and per-call override |
| `serp.rs` | SERP providers: DuckDuckGo, Bing, Google, Brave, Yahoo, Baidu, Yandex, auto |
| `httpcache.rs` | revalidation-only HTTP cache (`If-None-Match` / `If-Modified-Since`) |
| `injection.rs` | heuristic prompt-injection detection/annotation for page-derived text |
| `captcha.rs` | image/grid CAPTCHA helpers |
| `video.rs`, `vision.rs` | media frames, screenshot-tile vectors, local vision model |
| `asr.rs` | local speech-to-text (Nemotron ASR) for dictation |
| `byok.rs` | bring-your-own-key provider resolution for `webrain chat` |
| `vendor_search.rs` | vendor-side web search for `webrain chat --search` |
| `skills.rs` | bundled operator skills: list, resolve, install, remove |

## CLI and chat

`webrain-cli/src/main.rs` routes CLI subcommands. The CLI is a first-class surface beside MCP:
one-verb commands (`read`, `pdf`, `serp`, `spider`, `diff`, `watch`, `screenshot`,
`launch`/`login`/`cookies`/`vault`) plus `webrain tool <name> '<json>'`, which delegates to the
same dispatcher as the MCP server. None of them needs a model or an MCP client — see
`docs/reference/cli.mdx`. Container builds use `docker/Dockerfile`; the published image is
`ghcr.io/prokopis3/webrain` (`latest`, version tags; linux/amd64) with `docker/docker-compose.yml`
for loopback HTTP + persistent volumes.

With the `chat` feature, the chat runtime is split across:

| File | Responsibility |
|---|---|
| `chat.rs` | chat command entry / lifecycle |
| `chat_server.rs` | local HTTP server for the browser UI and turns |
| `chat_session.rs` | conversation/session state and turn execution |
| `chat_store.rs` | persisted conversations, settings, ledger |
| `chat_tools.rs` | MCP tool bridge available to a chat turn |
| `chat_hooks.rs` | workspace notes/context carried into a turn |
| `chat_ui.rs` | serves the verified browser UI asset |

`webrain-cli/build.rs` builds the embedded UI assets; `webrain-cli/ui/` is the
Svelte front end. The chat runtime is optional: static/musl builds can omit it.

## MCP tool surface

`list_tools()` in `webrain-mcp/src/tools.rs` is the source of truth. There are
**19 bare-named tools** today (legacy `webrain_*` names remain accepted aliases at dispatch):

| Group | Tools |
|---|---|
| Guidance / state | `guide`, `stats` |
| Navigate & read | `navigate`, `observe`, `network`, `eval`, `eval_in_frame` |
| Interact | `interact` |
| Extract (zero-LLM) | `extract`, `scrape`, `pdf`, `download` |
| Scale out | `batch`, `crawl` |
| Search | `search`, `serp` |
| Media / vision | `vision`, `watch` |
| State / identity | `session` |

`webrain tool <name>` calls the same dispatcher from the shell with the tool's own JSON args/reply (`--help` per tool, `--url`, `@file.json`, `--raw`; exit 0/1/2). `call_tool` is one dispatcher; `map_surface` folds legacy one-action names onto the
consolidated arms, so old callers keep working without duplicated logic. A
capability folded into a selector is not a separate entry: an agent reaches it as
`observe(what=a11y)`, `crawl(mode=spider)`, `extract(mode=schema)` or
`session(op=cookies)`.

## Per-call flow

```text
1. RESOLVE   args -> intent (map_surface) -> handler
2. CONNECT   CdpBackend attaches to real Chrome, Obscura or Lightpanda (all CDP)
3. ACT       navigate | eval | interact | extract | batch | crawl | ...
4. REPORT    typed JSON over MCP - never raw HTML
```

## Browser identity is state

A profile, a session and a solved challenge are runtime state, not disposable
resources. The answer to a protected page is real Chrome + a persistent profile +
a session (`webrain launch` / `webrain login`), never an anonymous retry loop.

| Need | Engine |
|---|---|
| Interactive SPA (dropdowns, calendars, segmented controls) | real Chrome |
| Protected/authenticated, Cloudflare/CAPTCHA/Turnstile, real screenshots | real Chrome + persistent profile + session |
| Fast scraping of non-challenged JS pages | obscura |
| Minimal footprint, real accessibility tree, no rendering | lightpanda |
| Static HTML, no JS/auth | HTTP read / scrape path (no browser) |

Read the `challenge` field on every navigate. A challenge, login or consent page is
**not** successful navigation and must not be extracted as target content.

## Skills

`skills/webrain/` is the shipped operator bundle compiled into the binary;
`webrain install skills` writes it to the engine cache. `.github/skills/` holds
contributor-only skills and is never shipped. The two trees are not copies of one
another.

## Where the depth lives

| Doc | Contents |
|---|---|
| [`docs/adr/`](docs/adr/) | Architecture Decision Records — the decision log |
| [`docs/ENGINEERING_NOTES.md`](docs/ENGINEERING_NOTES.md) | measured memory/tab, tile/PDF, shared-instance and SERP constraints |
| [`AGENTS.md`](AGENTS.md) | hard rules: identity is state, no Python, capability-driven claims |
| [`docs/guides/agent-decision-guide.mdx`](docs/guides/agent-decision-guide.mdx) | browser / tool / challenge decision tree |
| [`docs/reference/tools.mdx`](docs/reference/tools.mdx) | every tool and argument |
| [`docs/installation.mdx`](docs/installation.mdx) | install paths, engines, Linux libraries |
| [`skills/webrain/SKILL.md`](skills/webrain/SKILL.md) | the shipped operator skill |
| [`README.md`](README.md) | user-facing setup and examples |

Verify a change against the code, not this map: `cargo test --workspace`,
`webrain doctor`, and `list_tools()` are the executable checks. The
codebase-memory graph (6k+ nodes, 21k+ edges) indexes the same tree for navigation.
