// webrain-cli: Single binary — `webrain mcp` | `webrain fetch` | `webrain screenshot` | `webrain spider`
//
// ponytail: one binary, subcommands via match, no clap dependency.

// See webrain-core/src/lib.rs: nested ifs deliberate, let-chains available at
// MSRV 1.88 but collapsing the sites is a separate cleanup.
#![allow(clippy::collapsible_if)]

use serde_json::json;
use std::env;
use webrain_core::CdpBackend;
use webrain_core::browser::BrowserBackend;

mod chat;
// The browser page `chat --serve` serves: found on disk and digest-verified, so
// it is not embedded. Not behind `chat` — `webrain install chat-ui` must work in
// a build that has no chat feature at all.
mod chat_ui;
// Only exists with `--features chat`: without it, `webrain chat` still resolves
// and prints its config, then says how to build the runtime.
#[cfg(feature = "chat")]
mod chat_hooks;
#[cfg(feature = "chat")]
mod chat_server;
#[cfg(feature = "chat")]
mod chat_session;
#[cfg(feature = "chat")]
mod chat_store;
#[cfg(feature = "chat")]
mod chat_tools;

/// One row per subcommand: (name, usage, one-line about, extra notes).
///
/// Help lives in ONE table used by both the overview and the per-command page, so
/// a new subcommand is described in one place instead of a usage `println!` per
/// arm — and `webrain <cmd> --help` can never drift from `webrain --help`.
const HELP: &[(&str, &str, &str, &str)] = &[
    (
        "mcp",
        "webrain mcp [--http <port>]",
        "MCP server over stdio (default), or HTTP on 127.0.0.1:<port> for networked clients.",
        "",
    ),
    (
        "install",
        "webrain install [--engine chrome|obscura|lightpanda] [--stealth] [--force]\n    webrain install watch|whisper [--model NAME]\n    webrain install nemotron\n    webrain install vision [--model ID] [--model-update]\n    webrain install copilot\n    webrain install chat-ui [--from <url|file>]\n    webrain install skills [--force]",
        "Download a browser engine, the local AI stack (ffmpeg, yt-dlp, whisper, Nemotron 3.5 ASR dictation, Qwen3-VL), the Copilot runtime `webrain chat` drives, the browser UI `chat --serve` serves, or the bundled operator skills.",
        "--model ID picks one of the local vision models (an unknown id prints the\n  choices); --model-update re-checks the model files against Hugging Face.\n  The four `install chat-ui` files are verified against digests compiled into\n  this binary, so a page from a different version is refused, never served.\n  `install skills` is offline — the bundle is compiled into the binary — and\n  keeps any skill file you already edited unless --force is passed.\n  Every subcommand below has its own page, with its own flags.",
    ),
    (
        "install chrome",
        "webrain install chrome [--force]",
        "Chrome for Testing into the engine cache — what a bare `webrain install` does.",
        "The CfT build wins discovery over system Chrome, and every engine speaks CDP,\n  so anything attached by port keeps working.",
    ),
    (
        "install obscura",
        "webrain install obscura [--stealth] [--no-render] [--force]",
        "Obscura, the fast engine for pages that are not challenged, in one of its four published packages.",
        "Default is the render build — screenshots and PDF paint for real. --stealth picks\n  the BoringSSL build, --no-render drops the paint engine (screenshot/PDF then\n  unavailable). Material-style SPAs do not mount in it: use real Chrome there.\n  Start it with `webrain obscura`.",
    ),
    (
        "install lightpanda",
        "webrain install lightpanda [--force]",
        "Lightpanda: a real accessibility tree; layout paints from v1.0.6.",
        "No Windows build is published — on Windows put a lightpanda binary on PATH, or\n  use the Docker image (pin a version tag, not :nightly). v1.0.6+ draws\n  screenshots from the layout engine, so images are real there; before that it\n  returned a placeholder PNG. Start it with `webrain lightpanda`.",
    ),
    (
        "install pdfium",
        "webrain install pdfium [--force]",
        "The pdfium shared library `pdf op=render` binds at runtime.",
        "A released binary without it has only the pdfium error path; the render op finds\n  the library through the engine cache, so no environment variable is involved.",
    ),
    (
        "install copilot",
        "webrain install copilot [--force]",
        "The Copilot CLI runtime `webrain chat` drives — 166 MB, not embedded in the release binary.",
        "One self-contained GitHub asset, SHA-256 verified against the digest the SDK pins\n  before it is ever spawned, unpacked to `copilot/<version>/`. Keyed on THIS build's\n  pin, so a runtime from another version is replaced instead of reused — that is why\n  `--force` is no longer needed after an upgrade, and `webrain upgrade` runs this for\n  you. A `COPILOT_CLI_PATH` runtime of your own is left alone.",
    ),
    (
        "install chat-ui",
        "webrain install chat-ui [--from <url|file>] [--force]",
        "The four page files `webrain chat --serve` serves, verified against digests compiled into this binary.",
        "The default archive is the release of THIS version, not `latest`: an archive from\n  another version fails the digest check, so a page is never served unless it is\n  byte-for-byte the one this build shipped. --from takes a local file or a URL (an\n  air-gapped or mirrored machine). `webrain upgrade` runs this for you.",
    ),
    (
        "install whisper",
        "webrain install whisper [--model NAME] [--force]",
        "The GGUF speech model for the LOCAL `webrain watch` backend (default small.en).",
        "The model only — whisper-cli comes from PATH, WEBRAIN_WHISPER_BIN, or\n  `webrain install watch`. `webrain watch` picks the model up automatically.",
    ),
    (
        "install watch",
        "webrain install watch [--model NAME] [--force]",
        "Everything `webrain watch` needs offline: ffmpeg+ffprobe, yt-dlp, whisper-cli and a model.",
        "One self-contained bundle in the engine cache — no PATH installs, no Python — so\n  a transcript works on a machine with nothing else on it. Prints its status as JSON.\n  --model picks the GGUF (default small.en).",
    ),
    (
        "install nemotron",
        "webrain install nemotron [--force]",
        "Dictation for `webrain chat --serve`: nemo-speech, NVIDIA's Nemotron 3.5 ASR GGUF, ffmpeg.",
        "Fully local — a dictated take never leaves the machine. The record button appears\n  beside Send in the page once this is installed. Prints its status as JSON.",
    ),
    (
        "install vision",
        "webrain install vision [--model ID] [--model-update] [--force]",
        "The local vision backend `webrain watch --vision` uses: llama-server plus one catalog model.",
        "Offline and keyless — the whisper analog. Only catalog ids are accepted; an\n  unknown one prints the choices instead of fetching an arbitrary repo, and\n  `--help` lists them with download size and RAM/VRAM target. A bare id is\n  positional too (`webrain install vision qwen3-vl-2b-q6k`), and --model-update\n  re-checks the model files against Hugging Face. Remove one with\n  `webrain uninstall vision --model ID`.",
    ),
    (
        "install skills",
        "webrain install skills [--force]",
        "Write the bundled operator skills — compiled into the binary — to disk.",
        "Offline by design: the bundle cannot drift from the binary that serves it. Files\n  you edited are kept unless --force is passed. Read one with\n  `guide(topic=\"skill:<name>\")`; WEBRAIN_SKILLS_DIR pins the directory.",
    ),
    (
        "uninstall vision",
        "webrain uninstall vision [--model ID | --all]",
        "Remove an installed local vision model.",
        "Without --model or --all it prints the catalog instead of guessing. --model ID\n  removes that model's directory (and the legacy flat copy of the default); --all\n  removes the whole `vision/` cache, llama-server included.",
    ),
    (
        "skills",
        "webrain skills [list]\n    webrain skills add <https://…/SKILL.md | path/to/SKILL.md>\n    webrain skills rm <name>",
        "Operator skills `guide` serves as topic=\"skill:<name>\". Install one from any URL or file.",
        "A skill is an .md whose frontmatter carries `name:` — that is what the\n  reader looks up, so a file without one is refused instead of installing\n  invisibly. Files over 64 KiB are refused for the same reason.",
    ),
    (
        "skills list",
        "webrain skills [list]",
        "What is installed, and where — the directory `guide` reads.",
        "",
    ),
    (
        "skills add",
        "webrain skills add <https://…/SKILL.md | path/to/SKILL.md>",
        "Install ONE skill from a URL or a file.",
        "The frontmatter `name:` is the identity and the file is stored under its slug —\n  `House-Rules` lands as `house-rules` and is read back by that name. A file with\n  no name, or over 64 KiB, is refused. Names a `webrain_*` tool this build does not\n  expose are warned about on the spot.",
    ),
    (
        "skills rm",
        "webrain skills rm <name>",
        "Remove every copy of one skill.",
        "Every copy, not the first: a leftover second copy would silently become the skill\n  again. `remove` is the same action.",
    ),
    (
        "captcha",
        "webrain captcha --sitekey <key> --url <page> [--data-s <s>] [--proxy <url>] [--json]",
        "Buy a reCAPTCHA-v2 token from the configured paid solver and print it. Nothing injects it — put it in the page yourself.",
        "Needs CAPSOLVER_API_KEY (preferred: cheaper + faster) or WEBRAIN_2CAPTCHA_KEY\n  (alias TWOCAPTCHA_API_KEY — same vendor, other spelling). `2CAPTCHA_API_KEY`\n  is NOT read: a name starting with a digit cannot be exported in a POSIX shell.\n  The token is bound to --url and, when --proxy is given, to that exit — use the\n  SAME proxy the browser egresses through, or the token is rejected. Reading the\n  sitekey and injecting the token are the caller's steps: `eval` on the live page\n  (document.querySelector('[data-sitekey]'), then set #g-recaptcha-response\n  and fire the callback).",
    ),
    (
        "uninstall",
        "webrain uninstall vision [--model ID | --all]",
        "Remove an installed local vision model, or all of them.",
        "",
    ),
    (
        "doctor",
        "webrain doctor",
        "Diagnose the install: engines, CDP ports, MCP server, vault. Exit 0 healthy, 2 broken.",
        "",
    ),
    (
        "diff",
        "webrain diff <a> <b> [--max N] [--json]",
        "What changed between two pages, or a page and a saved baseline. Exit 1 when they differ.",
        "Each side takes an http(s) URL or a local file. Lines are whitespace-normalised and blank\n  lines dropped, so re-indentation or re-minification is not reported as a change. Needs no\n  browser: both sides are fetched over plain HTTP.",
    ),
    (
        "chat",
        "webrain chat \"<prompt>\" [--provider P] [--model ID] [--key-from VAR] [--base-url URL]\n    [--search] [--max-output-tokens N] [--timeout SECS] [--yes] [--json] [--no-stream]\n    [--print-config]",
        "Run one Copilot agent turn on your own model key, with webrain's own MCP tools attached.",
        "The agent's tools ARE this binary (`webrain mcp` over stdio), so it can navigate, extract\n  and screenshot. The key comes from --key-from, WEBRAIN_CHAT_API_KEY, or the ambient\n  keys of any row in `webrain help env` (Chat) — first hit wins, in table order.\n  --print-config resolves the chain, prints it with the key redacted and\n  exits, which is the offline way to see what would be used. --search grounds the turn on live\n  web results first, using the vendor's own search where it sells one (openrouter `:online`,\n  deepseek /v1/tools/search, openai `web_search`, anthropic `web_search_20250305`, gemini\n  `google_search`) and webrain's own engines otherwise. Every model call prints its tokens and\n  the turn ends with totals, tok/s and cost. Tool calls that write or click need --yes; the\n  default approves reads and navigation only. Needs a build made with --features chat (the\n  release binaries have it; musl builds do not).",
    ),
    (
        "upgrade",
        "webrain upgrade [--force]",
        "Update webrain, detected per install method (brew, scoop, or self-update).",
        "Also refreshes what lives outside the binary and is version-checked against it —\n  the chat page (`install chat-ui`) and the Copilot runtime (`install copilot`) — but\n  only the ones already on disk, and only when the new build wants a different one.\n  --force re-downloads both.",
    ),
    (
        "launch",
        "webrain launch <service> <profile> [url] [--headless] [--port N]",
        "Stealth Chrome with a persistent per-account profile.",
        "",
    ),
    (
        "proxy-lanes",
        "webrain proxy-lanes [--engine chrome|obscura|lightpanda] [--start-port N] [--json]",
        "Plan one browser lane per WEBRAIN_PROXIES exit (no browsers launched).",
        "Prints the launch command, port, profile, and cdp_url for each proxy, plus a\n  ready batch payload with per_backend_concurrency: 1. The command is\n  read-only: run each printed lane yourself, then pass the printed cdp_urls.",
    ),
    (
        "login",
        "webrain login <service> <profile> [url] [--port N]",
        "Attach for an interactive login; credentials come from the vault (optional TOTP).",
        "",
    ),
    (
        "vault",
        "webrain vault set|list|user|rm",
        "Encrypted credential vault (AES-256-GCM). Secrets are prompted, never echoed.",
        "",
    ),
    (
        "vault set",
        "webrain vault set <service> <profile> [--username <user>]",
        "Store the password (and an optional TOTP secret) for one profile.",
        "Both secrets come from hidden prompts — never argv, never a chat message, never a\n  log. AES-256-GCM under a key file, so it works headless with no OS keyring daemon.\n  `webrain login <service> <profile>` replays it, TOTP included.",
    ),
    (
        "vault list",
        "webrain vault list",
        "Every stored profile: service, profile, username, creation time.",
        "Prints no password and no TOTP secret, by construction.",
    ),
    (
        "vault user",
        "webrain vault user <service> <profile> <username>",
        "Change the username on a stored profile, leaving its password alone.",
        "The username is not echoed back — it is half a credential.",
    ),
    (
        "vault rm",
        "webrain vault rm <service> <profile>",
        "Delete one stored profile.",
        "",
    ),
    (
        "cookies",
        "webrain cookies [--port N] [--out FILE]",
        "Export every cookie, including HttpOnly ones document.cookie cannot see.",
        "",
    ),
    (
        "setcookies",
        "webrain setcookies <FILE> [--port N]",
        "Import cookies into the CDP backend — cross-engine session migration.",
        "",
    ),
    (
        "fetch",
        "webrain fetch <url>",
        "Attach to CDP_URL and print the page text plus interactive elements.",
        "",
    ),
    (
        "screenshot",
        "webrain screenshot <url>",
        "Full-page screenshot written to disk.",
        "",
    ),
    (
        "spider",
        "webrain spider <url> [--depth N] [--pages N] [--respect-robots] [--concurrency N]",
        "Crawl a site from a seed URL.",
        "",
    ),
    (
        "click",
        "webrain click <index>",
        "Click an element by its index from fetch.",
        "",
    ),
    (
        "type",
        "webrain type <index> <text>",
        "Type into an element by index.",
        "",
    ),
    (
        "eval",
        "webrain eval <js>",
        "Evaluate JS in the current page and print the result.",
        "",
    ),
    (
        "tool",
        "webrain tool [<name>] ['<json args>'] [--url URL] [--raw]",
        "Run any MCP tool from the shell — no model, no client. Bare `webrain tool` lists them.",
        "This is the whole 19-tool surface, offline: args and reply are the tool's own JSON,\n  so it cannot drift from `webrain_mcp::list_tools()`. Tool names carry no `webrain_`\n  prefix (`webrain tool navigate`); the old `webrain_navigate` spelling is still\n  accepted. `webrain tool <name> --help` prints that tool's arguments from its\n  schema and copyable examples. `--url` navigates first, or supplies a required\n  `url` argument (`webrain tool scrape --url https://x`); `@file.json` passes args\n  from a file; a reply's base64 images are replaced by their size unless --raw is\n  given. Exit 0 ok, 1 the tool reported an error, 2 a bad invocation (unknown\n  tool, missing or malformed argument). Examples:\n    webrain tool navigate '{\"url\":\"https://example.com\"}'\n    webrain tool scrape --url https://example.com\n    webrain tool extract '{\"mode\":\"table\"}' --url https://example.com\n    webrain tool navigate --help\n  Needs a reachable browser (CDP_URL) **except** `pdf`'s browserless sub-ops\n  (`op=render|extract|images`), and the `diff`, `pdf`, `serp --http` and `watch` verbs.",
    ),
    (
        "serp",
        "webrain serp \"query\" [--engine duckduckgo|bing|google|brave|yahoo|baidu|yandex|auto|all]\n    [--engines a,b,c|all] [--limit N] [--page N] [--safe] [--region R] [--http]\n    [--no-fallback] [--json] [--proxy URL] [--headless] [--fresh] [--pipe] [--hold]",
        "Structured SERP JSON: one query per call, pages fetched sequentially.",
        "duckduckgo|bing|yahoo|auto need no browser (auto joins an attached browser).\n  brave uses its keyed API when BRAVE_API_KEY is set, else a browser. google and\n  unkeyed brave attach to CDP_URL (default http://127.0.0.1:9222); when no usable CDP\n  endpoint is there, the CLI launches normal Chrome on CDP_URL's loopback port (or\n  9222 / a free 9230+ port if 9222 is busy) with a per-endpoint profile. Single-engine\n  google stays alive as a warm session; brave, engine sets and baidu/yandex wall\n  fallbacks are one-shot. baidu and yandex try plain HTTP first; if the reply is\n  empty or a captcha wall, and --http was not used, they launch one normal Chrome\n  and retry (matching google's auto-launch). Each endpoint/profile pair is distinct,\n  so multiple CDP_URL Chromes never share a profile. --fresh starts a new profile on\n  a free port every run; --pipe makes that launch use --remote-debugging-pipe (no\n  open debugging port); --hold keeps a one-shot launch open afterwards. --http never\n  touches a browser at all: no render, no launch, whatever is attached — the\n  plain-HTML engines answer in under a second each that way. --engine all or\n  --engines all runs every concrete engine in one fused RRF result; --engines a,b,c\n  runs a custom parallel set (HTTP engines on the pooled agent, browser engines in\n  their own tabs) and retries walled baidu/yandex in the browser before fallback.",
    ),
    (
        "watch",
        "webrain watch <video-url-or-file> [--vision] [--detail D] [--start S] [--end S]",
        "Timestamped transcript plus frames, no browser needed.",
        "",
    ),
    (
        "read",
        "webrain read <url> [--outline] [--filter TEXT] [--max N] [--json] [--proxy URL] [--browser]",
        "A page as markdown — plain HTTP by default, or `--browser` when the host refuses an HTTP client.",
        "No model. The request asks for text/markdown first, so a docs site that\n  already publishes markdown sends it and nothing is converted; otherwise the page is asked\n  for as `.md` (and `<path>/index.md`), also HTTP only. When neither exists the HTML is\n  converted by the same converter `batch op=markdown` uses, and `source` in the\n  stderr line says which of the three happened. **`--browser` renders the page in the\n  attached Chrome instead** (same tail, `source: browser`) — the answer for a host that\n  answers 403 to every plain HTTP client, which the error now names. --outline prints the\n  heading tree instead of the body (20 lines instead of 40 000 chars) and --filter returns\n  one section, stopping at the next heading of the same or a higher level; a heading that\n  does not exist lists the page's own instead of answering an empty section. The nearest\n  non-empty llms.txt above the page is reported, and `webrain read <that url>` reads it —\n  it is plain text. Relative links stay as the page wrote them: resolve them against\n  `fetched_url`.",
    ),
    (
        "pdf",
        "webrain pdf <file.pdf | url> [--json]",
        "Extract a PDF's text as markdown — no browser, no model.",
        "--json prints the whole payload: per-page text with `needs_ocr`, embedded images\n  (inventory), layout flags, and `pages_needing_vision` — the pages whose figures the\n  text layer cannot deliver. Needs no Chrome and no key.",
    ),
    (
        "obscura",
        "webrain obscura [--port N]",
        "Spawn the Obscura CDP server (default 9224).",
        "",
    ),
    (
        "lightpanda",
        "webrain lightpanda [--port N]",
        "Spawn the Lightpanda CDP server (default 9225).",
        "",
    ),
];

/// Every env var the binary reads, grouped like `docs/reference/environment.mdx`.
///
/// `webrain --help` is the offline copy of that page, so a variable that only
/// exists in the docs is a variable nobody can discover from the terminal.
/// Keep the two lists equal — the defaults and the long explanations stay in
/// the docs, the NAME and a one-phrase hint live here.
const ENV: &[(&str, &[(&str, &str)])] = &[
    (
        "Attach & engines",
        &[
            ("CDP_URL", "CDP endpoint to attach (default 127.0.0.1:9222)"),
            ("WEBRAIN_CHROME", "explicit Chrome binary path"),
            ("WEBRAIN_LIGHTPANDA", "explicit lightpanda binary path"),
            ("WEBRAIN_OBSCURA", "explicit obscura binary path"),
            (
                "WEBRAIN_BROWSERS_DIR",
                "engine cache (Chrome for Testing, obscura)",
            ),
            (
                "WEBRAIN_PROFILES_DIR",
                "persistent profile root (keeps auth/challenges)",
            ),
            ("WEBRAIN_MAX_TABS", "cap on concurrent tabs per engine"),
        ],
    ),
    (
        "Stealth",
        &[
            (
                "WEBRAIN_NO_STEALTH=1",
                "drop all injected stealth JS (diagnostic only)",
            ),
            (
                "WEBRAIN_STEALTH_NOISE=0",
                "drop fingerprint noise — the fix when a page renders but never mounts",
            ),
        ],
    ),
    (
        "Network & fetch",
        &[
            (
                "WEBRAIN_PROXIES",
                "proxy rotation pool for the HTTP engines",
            ),
            (
                "WEBRAIN_HTTP_CACHE=0",
                "disable the HTTP revalidation cache",
            ),
            (
                "WEBRAIN_HTTP_CACHE_DIR",
                "dir holding the HTTP cache metadata",
            ),
            (
                "WEBRAIN_FETCH_TIMEOUT_SECS",
                "per-attempt HTTP timeout for installs (300)",
            ),
            (
                "WEBRAIN_DOWNLOAD_MAX_BYTES",
                "per-file cap for `download` http (512 MiB)",
            ),
            (
                "WEBRAIN_RESPONSE_BUDGET",
                "row-text bytes a batch reply may carry before later rows truncate (8 MiB)",
            ),
        ],
    ),
    (
        "MCP HTTP transport",
        &[
            ("WEBRAIN_HTTP_ADDR", "bind address for `mcp --http`"),
            ("WEBRAIN_HTTP_TOKEN", "bearer token for `mcp --http`"),
            (
                "WEBRAIN_ALLOW_UNAUTHENTICATED=1",
                "allow a non-loopback bind with no token",
            ),
            (
                "WEBRAIN_NO_STATE=1",
                "shared-instance mode (no vault/session tools)",
            ),
        ],
    ),
    (
        "Vault & credentials",
        &[
            ("WEBRAIN_VAULT_DIR", "encrypted credential vault dir"),
            (
                "WEBRAIN_USER / WEBRAIN_PASS",
                "login fallback credentials (env channel)",
            ),
        ],
    ),
    (
        "SERP tiers",
        &[
            ("BRAVE_API_KEY", "Brave Search API — brave with no browser"),
            ("SERPAPI_API_KEY", "serpapi.com paid Google tier"),
        ],
    ),
    (
        "Agent",
        &[
            (
                "WEBRAIN_SKILLS_DIR",
                "skills read by guide (default: <engine cache>/skills, filled by `webrain install skills`)",
            ),
            (
                "WEBRAIN_MCP_TOOLS",
                "advertise only these MCP tools (`serp,scrape`) — the full schema set is ~8k tokens, over a small tier's tokens-per-minute cap",
            ),
        ],
    ),
    (
        "Local AI (watch & vision)",
        &[
            (
                "WEBRAIN_LLAMA_SERVER",
                "another llama-server binary (a CUDA/Vulkan build enables GPU offload)",
            ),
            (
                "WEBRAIN_VISION_MODEL",
                "which installed vision model to load (default qwen3-vl-2b)",
            ),
            (
                "WEBRAIN_VISION_GPU",
                "1 forces -ngl 99, 0 forces CPU, unset detects the build",
            ),
            ("WEBRAIN_WHISPER_BIN", "local whisper-cli binary path"),
            ("WEBRAIN_WHISPER_MODEL", "local whisper GGUF model path"),
            (
                "WEBRAIN_ASR_BIN",
                "local transcribe-cli binary for chat dictation (`install nemotron`)",
            ),
            (
                "WEBRAIN_ASR_MODEL",
                "Nemotron 3.5 ASR GGUF path (else the largest installed)",
            ),
            (
                "WEBRAIN_STT_MODEL",
                "cloud STT model override (e.g. whisper-large-v3)",
            ),
            (
                "GROQ_API_KEY",
                "cloud STT key (tried first) + last cloud vision hop",
            ),
            (
                "OPENAI_API_KEY / FIREWORKS_API_KEY",
                "cloud STT keys 2nd/3rd; OpenAI is also a vision hop",
            ),
            ("OPENROUTER_API_KEY", "vision ask chain — first hop"),
            (
                "ANTHROPIC_API_KEY / CLAUDE_API_KEY",
                "vision hop (Claude) — either name",
            ),
            (
                "GEMINI_API_KEY / GOOGLE_API_KEY",
                "vision hop (Gemini) — either name",
            ),
            (
                "DASHSCOPE_API_KEY / QWEN_API_KEY",
                "vision hop (Qwen / DashScope) — either name",
            ),
            (
                "EMBED_URL / EMBED_MODEL / EMBED_API_KEY",
                "embeddings endpoint/model/token for vision index+retrieve",
            ),
            (
                "EMBED_FALLBACK_URL / _MODEL / _API_KEY",
                "secondary embeddings endpoint",
            ),
        ],
    ),
    // Defined in webrain-core so the variables the resolver reads and the ones
    // `help env` advertises cannot drift apart.
    webrain_core::byok::CHAT_ENV_GROUP,
    (
        "Logging",
        &[("RUST_LOG", "log verbosity (webrain=info,tungstenite=warn)")],
    ),
    (
        "Captcha",
        &[
            (
                "CAPSOLVER_API_KEY",
                "paid reCAPTCHA-v2 solver (preferred: cheaper + faster per solve)",
            ),
            (
                "WEBRAIN_2CAPTCHA_KEY / TWOCAPTCHA_API_KEY",
                "the older reCAPTCHA solver — used only when CapSolver is unset; 2CAPTCHA_API_KEY is NOT read",
            ),
        ],
    ),
    (
        "Chat runtime",
        &[
            (
                "WEBRAIN_CHAT_DEBUG",
                "mirror every raw session event to stderr (the provider's own error)",
            ),
            (
                "WEBRAIN_CHAT_UI",
                "a directory holding the four `chat --serve` files, digest-checked against the build",
            ),
            (
                "WEBRAIN_CHAT_HOME",
                "COPILOT_HOME for chat; ~/.copilot is deliberately not used",
            ),
        ],
    ),
];
/// Render the grouped environment listing (overview tail and `help env`).
fn env_section() -> String {
    let mut s = String::new();
    for (group, vars) in ENV {
        s.push_str(&format!("\n{group}\n"));
        for (name, hint) in *vars {
            s.push_str(&format!("  {name:<40} {hint}\n"));
        }
    }
    s
}

/// Positional arguments after a subcommand, skipping every `--flag` AND the
/// value of the flags in `value_flags`. `webrain diff a b --max 5` used to treat
/// `5` as a third page because only `--`-prefixed tokens were filtered.
fn positionals_after<'a>(args: &'a [String], skip: usize, value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = skip;
    while i < args.len() {
        let a = args[i].as_str();
        if a.starts_with("--") {
            i += if value_flags.contains(&a) { 2 } else { 1 };
            continue;
        }
        out.push(a);
        i += 1;
    }
    out
}

/// A required numeric element index. `.parse().unwrap_or(0)` silently clicked
/// element 0 when the caller typed a selector or a typo.
fn index_arg(args: &[String], at: usize, cmd: &str) -> Result<usize, String> {
    match args.get(at) {
        Some(raw) => raw
            .parse()
            .map_err(|_| format!("{cmd}: expected a numeric element index, got {raw:?}")),
        None => Err(format!(
            "{cmd}: expected an element index (run `webrain fetch <url>` first)"
        )),
    }
}

/// `webrain diff <a> <b>` — a page against another page, or against a saved
/// baseline file. Each side is an http(s) URL (plain HTTP, no browser) or a local
/// file.
///
/// A line *set* difference, not an LCS: a monitor needs the added and the removed
/// lines, and a multiset keeps it O(n) on a 10k-line page where a full diff would
/// allocate a matrix. Order is preserved inside each side.
fn cmd_diff(args: &[String]) -> anyhow::Result<()> {
    let sides = positionals_after(args, 2, &["--max"]);
    if sides.len() != 2 {
        print!("{}", help_page("diff"));
        std::process::exit(2);
    }
    let json_out = args.contains(&"--json".to_string());
    let max: usize = args
        .iter()
        .position(|a| a == "--max")
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(40);
    let a = diff_lines(sides[0])?;
    let b = diff_lines(sides[1])?;
    let (removed, added) = line_diff(&a, &b);
    let same = removed.is_empty() && added.is_empty();
    if json_out {
        println!(
            "{}",
            serde_json::json!({
                "a": sides[0],
                "b": sides[1],
                "identical": same,
                "lines_a": a.len(),
                "lines_b": b.len(),
                "removed": removed.iter().take(max).collect::<Vec<_>>(),
                "added": added.iter().take(max).collect::<Vec<_>>(),
                "removed_total": removed.len(),
                "added_total": added.len(),
            })
        );
    } else {
        println!(
            "{} -> {}\n  -{} line(s)   +{} line(s){}",
            sides[0],
            sides[1],
            removed.len(),
            added.len(),
            if same { "   (identical)" } else { "" }
        );
        for line in removed.iter().take(max) {
            println!("- {line}");
        }
        if removed.len() > max {
            println!("- ... {} more removed", removed.len() - max);
        }
        for line in added.iter().take(max) {
            println!("+ {line}");
        }
        if added.len() > max {
            println!("+ ... {} more added", added.len() - max);
        }
    }
    // Exit 1 on a difference so a cron job or `webrain batch` can act on it.
    if !same {
        std::process::exit(1);
    }
    Ok(())
}

/// One normalised line per entry. Whitespace is collapsed and blank lines dropped
/// so re-indentation, re-minification or a changed newline style is not reported
/// as content drift.
fn diff_lines(src: &str) -> anyhow::Result<Vec<String>> {
    let text = if src.starts_with("http://") || src.starts_with("https://") {
        // 0 = no cap. The 3000-char default is a probe budget: a diff truncated
        // there reports the tail of every page as "removed".
        let v = webrain_core::engines::http_fetch_capped(src, 0)?;
        v.get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string()
    } else {
        std::fs::read_to_string(src)?
    };
    Ok(text
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect())
}

/// Multiset difference in both directions: `(removed from a, added in b)`.
fn line_diff(a: &[String], b: &[String]) -> (Vec<String>, Vec<String>) {
    fn surplus(from: &[String], against: &[String]) -> Vec<String> {
        let mut left: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for line in against {
            *left.entry(line.as_str()).or_default() += 1;
        }
        let mut out = Vec::new();
        for line in from {
            match left.get_mut(line.as_str()) {
                Some(n) if *n > 0 => *n -= 1,
                _ => out.push(line.clone()),
            }
        }
        out
    }
    (surplus(a, b), surplus(b, a))
}

#[cfg(test)]
mod diff_tests {
    use super::{diff_lines, index_arg, line_diff, positionals_after};

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    /// Old name kept for the pre-existing diff assertions below.
    fn v(lines: &[&str]) -> Vec<String> {
        argv(lines)
    }

    /// `--max 5` used to contribute "5" as a third diff side.
    #[test]
    fn flags_and_their_values_are_not_positionals() {
        let args = argv(&["webrain", "diff", "a.txt", "b.txt", "--max", "5", "--json"]);
        assert_eq!(
            positionals_after(&args, 2, &["--max"]),
            vec!["a.txt", "b.txt"]
        );
        let launch = argv(&[
            "webrain",
            "launch",
            "svc",
            "prof",
            "--headless",
            "--port",
            "9333",
        ]);
        assert_eq!(
            positionals_after(&launch, 2, &["--proxy", "--port"]),
            vec!["svc", "prof"]
        );
    }

    /// A typo'd index must not silently click element 0.
    #[test]
    fn a_bad_click_index_is_an_error_not_element_zero() {
        assert!(index_arg(&argv(&["click", "foo"]), 1, "click").is_err());
        assert!(index_arg(&argv(&["click"]), 1, "click").is_err());
        assert_eq!(index_arg(&argv(&["click", "3"]), 1, "click").unwrap(), 3);
    }

    #[test]
    fn reports_added_and_removed_lines_by_multiset() {
        let (removed, added) = line_diff(&v(&["x", "y", "y"]), &v(&["y", "z"]));
        assert_eq!(removed, v(&["x", "y"]), "one duplicate is a removal");
        assert_eq!(added, v(&["z"]));
        let (r, a) = line_diff(&v(&["same"]), &v(&["same"]));
        assert!(
            r.is_empty() && a.is_empty(),
            "identical pages report nothing"
        );
    }

    #[test]
    fn normalisation_ignores_layout_not_content() {
        let a = diff_lines(std::env::current_exe().unwrap().to_str().unwrap());
        assert!(a.is_err(), "a binary is not UTF-8 text");
        let path = std::env::temp_dir().join("webrain_diff_norm.txt");
        std::fs::write(&path, "  alpha   beta\n\n\tgamma\n").unwrap();
        let got = diff_lines(path.to_str().unwrap()).unwrap();
        assert_eq!(got, v(&["alpha beta", "gamma"]));
        let _ = std::fs::remove_file(path);
    }
}

/// `webrain install watch --help` → `"install watch"`: the words after the
/// command up to the first flag. `webrain help install watch` reads them after
/// `help` instead, so both spellings land on the same page, and `webrain --help`
/// yields "" (the overview).
fn help_path(args: &[String]) -> String {
    let skip = if args.get(1).map(String::as_str) == Some("help") {
        2
    } else {
        1
    };
    args.iter()
        .skip(skip)
        .take_while(|a| !a.starts_with('-'))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What `path` is under `key`, when it names `key` or something below it.
/// Word-boundary exact, so `installx` is not `install`.
fn under<'a>(path: &'a str, key: &str) -> Option<&'a str> {
    if path == key {
        return Some("");
    }
    path.strip_prefix(key)
        .filter(|rest| rest.starts_with(' '))
        .map(|rest| rest.trim_start())
}

/// Render the overview (no command), one command's page, or — when the path is
/// deeper — the deepest page it names. `SUBCOMMANDS` is derived from the same
/// table, so a page cannot advertise a subcommand that has no page.
fn help_page(cmd: &str) -> String {
    let cmd = cmd.trim_start_matches('-').trim();
    let cmd = if cmd == "h" { "help" } else { cmd };
    if cmd.is_empty() || cmd == "help" {
        let mut s = String::from(
            "webrain — portable MCP browser-automation & scraping server\n\nUSAGE\n  webrain <command> [args]\n  webrain <command> [<sub>] --help\n\nCOMMANDS\n",
        );
        // Top level only — subcommands are listed on their parent's page.
        for (name, _, about, _) in HELP.iter().filter(|(n, ..)| !n.contains(' ')) {
            s.push_str(&format!("  {name:<12} {about}\n"));
        }
        s.push_str("\nA command with subcommands lists them on its own page:\n");
        s.push_str("  webrain install --help     webrain vault --help     webrain skills --help\n");
        s.push_str("\nENVIRONMENT — every variable the binary reads.\n");
        s.push_str("Read at process start, restart to apply; defaults per platform are\n");
        s.push_str("in docs/reference/environment.mdx (`webrain help env` shows this list).\n");
        s.push_str(&env_section());
        return s;
    }
    if cmd == "env" {
        return env_section();
    }
    // Longest key the path starts with: `install watch --help` finds that row, and
    // a typo (`install nope`) falls back to the nearest parent, whose page lists
    // what it does have — which is the answer a typo was asking for anyway.
    match HELP
        .iter()
        .filter(|(name, ..)| under(cmd, name).is_some())
        .max_by_key(|(name, ..)| name.len())
    {
        Some((name, usage, about, notes)) => {
            let (name, usage, about, notes) = (*name, *usage, *about, *notes);
            let kids: Vec<(&str, &str)> = HELP
                .iter()
                .filter_map(|(child, _, about, _)| {
                    // Direct children only: a grandchild belongs to its own page.
                    let leaf = under(child, name)?;
                    (!leaf.is_empty() && !leaf.contains(' ')).then_some((leaf, *about))
                })
                .collect();
            // A path that went deeper than any page: say so rather than silently
            // answering with the parent — that is what a typo needs to hear.
            let miss = under(cmd, name).unwrap_or("");
            let mut s = format!("webrain {name} — {about}\n\nUSAGE\n  {usage}\n");
            if !notes.is_empty() {
                s.push_str(&format!("\nNOTES\n  {notes}\n"));
            }
            if !miss.is_empty() {
                s.push_str(&format!("\nNo page for `{cmd}` — `{miss}` is not "));
                if kids.is_empty() {
                    s.push_str(&format!("part of `{name}`.\n"));
                } else {
                    s.push_str(&format!("a subcommand of `{name}`; see SUBCOMMANDS.\n"));
                }
            }
            if !kids.is_empty() {
                s.push_str(&format!("\nSUBCOMMANDS — `webrain {name} <sub> --help`\n"));
                for (leaf, about) in kids {
                    s.push_str(&format!("  {leaf:<14} {about}\n"));
                }
            }
            // The catalog is runtime data (one row per quants x family), so it
            // cannot live in the const HELP table — this is where a user looks
            // for "which ids can I download?".
            if name == "install vision" {
                s.push_str("\nMODELS — `webrain install vision --model <id>`\n");
                s.push_str(
                    "  Each id is one GGUF plus its own mmproj, pulled from Hugging Face.\n",
                );
                s.push_str(&webrain_core::install::vision_model_choices());
                s.push_str(
                    "\nDefaults to `qwen3-vl-2b` when --model is omitted. Load one of several\n",
                );
                s.push_str("installed ids with WEBRAIN_VISION_MODEL; remove one with\n");
                s.push_str("`webrain uninstall vision --model <id>`.\n");
            }
            s
        }
        None => format!("unknown command: {cmd}\n\n{}", help_page("")),
    }
}

#[cfg(test)]
mod help_tests {
    use super::{help_page, help_path};
    fn path(words: &[&str]) -> String {
        let mut argv = vec!["webrain".to_string()];
        argv.extend(words.iter().map(|w| w.to_string()));
        help_path(&argv)
    }

    #[test]
    fn a_path_is_the_words_before_the_flag() {
        assert_eq!(path(&["--help"]), "");
        assert_eq!(path(&["install", "--help"]), "install");
        assert_eq!(path(&["install", "watch", "--help"]), "install watch");
        // `webrain help <cmd> [<sub>]` — the words after `help`.
        assert_eq!(path(&["help", "vault", "rm"]), "vault rm");
    }

    /// Every row must answer its own path with its own usage line — the check
    /// that a new subcommand is filed under a key its parent actually lists, and
    /// that no key is shadowed by a shorter one.
    #[test]
    fn every_row_resolves_to_its_own_page() {
        for (name, usage, _, _) in super::HELP {
            let page = help_page(name);
            assert!(
                page.starts_with(&format!("webrain {name} —")),
                "{name} answered with:\n{page}"
            );
            assert!(page.contains(usage), "{name}: its usage line is missing");
        }
    }

    #[test]
    fn a_deeper_path_reaches_its_own_page() {
        let p = help_page("install watch");
        assert!(p.starts_with("webrain install watch —"), "{p}");
        assert!(p.contains("ffmpeg"), "the leaf carries its own facts: {p}");
        assert!(!p.contains("SUBCOMMANDS"), "a leaf lists none: {p}");
    }

    #[test]
    fn a_parent_lists_its_children_and_the_overview_does_not() {
        let install = help_page("install");
        assert!(install.contains("SUBCOMMANDS"), "{install}");
        for leaf in ["chrome", "obscura", "watch", "copilot", "chat-ui"] {
            assert!(install.contains(&format!("  {leaf}")), "{leaf} missing");
        }
        let top = help_page("");
        assert!(top.contains("  install "), "install is still a command row");
        assert!(
            !top.contains("  install watch"),
            "a child must not leak into the command list"
        );
    }

    #[test]
    fn proxy_lanes_plan_is_one_lane_per_proxy() {
        let proxies = vec!["http://a:8080".to_string(), "socks5://b:1080".to_string()];
        let plan = super::proxy_lanes_plan(&proxies, "chrome", 9300).unwrap();
        assert_eq!(plan["lanes"].as_array().unwrap().len(), 2);
        assert_eq!(plan["lanes"][1]["port"], 9301);
        assert_eq!(plan["lanes"][1]["profile"], "proxy-lane-1");
        assert!(
            plan["lanes"][1]["launch"]
                .as_str()
                .unwrap()
                .contains("--proxy socks5://b:1080")
        );
        assert_eq!(plan["batch"]["per_backend_concurrency"], 1);
        assert_eq!(plan["cdp_urls"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn proxy_lanes_plan_supports_lightpanda_and_rejects_bad_input() {
        let plan =
            super::proxy_lanes_plan(&["http://a:8080".to_string()], "lightpanda", 9300).unwrap();
        assert!(
            plan["lanes"][0]["launch"]
                .as_str()
                .unwrap()
                .contains("WEBRAIN_LIGHTPANDA_PROXY=")
        );
        assert!(super::proxy_lanes_plan(&[], "chrome", 9300).is_err());
        assert!(super::proxy_lanes_plan(&["http://a:8080".to_string()], "firefox", 9300).is_err());
    }

    #[test]
    fn a_typo_answers_with_the_parent_and_names_the_miss() {
        let p = help_page("install chat");
        assert!(p.starts_with("webrain install —"), "{p}");
        assert!(p.contains("No page for `install chat`"), "{p}");
        assert!(p.contains("`chat` is not a subcommand"), "{p}");
        // A leaf has no list to point at, so it says only what it knows.
        let q = help_page("install watch extra");
        assert!(q.contains("`extra` is not part of `install watch`"), "{q}");
        // Word boundary: a prefix is not a match.
        assert!(help_page("installx").starts_with("unknown command: installx"));
    }
}

/// Warn — never block — when an installed skill names a `webrain_*` tool this
/// build does not expose. A stale name is how a skill rots: it reads correct and
/// every agent then calls a tool that is not there. Warnings only, because a
/// skill may legitimately describe a tool from a newer build.
fn check_skill_tools(dir: &std::path::Path) {
    // Crate names, not tools — `webrain_core` is code, not something an agent calls.
    const NOT_TOOLS: &[&str] = &["webrain_core", "webrain_cli", "webrain_mcp"];
    // Tool names are advertised bare (`navigate`); skills written before the
    // rename still say `webrain_navigate`, and both spellings dispatch — so
    // both are known and neither warns.
    let known: std::collections::HashSet<String> = webrain_mcp::tool_names()
        .into_iter()
        .flat_map(|n| [n.clone(), format!("webrain_{n}")])
        .collect();
    let mut stale: std::collections::BTreeSet<String> = Default::default();
    for (_, path) in webrain_core::skills::list(dir) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            let Some(tail) = token.strip_prefix("webrain_") else {
                continue;
            };
            if tail.is_empty() || NOT_TOOLS.contains(&token) || known.contains(token) {
                continue;
            }
            stale.insert(token.to_string());
        }
    }
    if stale.is_empty() {
        return;
    }
    println!(
        "\nwarning: {} `webrain_*` name(s) in these skills are not tools in this build:",
        stale.len()
    );
    for name in stale {
        println!("  {name}");
    }
    println!("  (a skill naming a removed tool sends every agent to a tool that is not there)");
}

/// Terminate immediately, skipping DLL-detach/teardown. The pdfium DLL can block
/// inside ExitProcess's detach in an optimized build *after* a `webrain tool
/// webrain_pdf` reply is already printed (debug exits fine). TerminateProcess
/// ends all threads without running that detach, so the one-shot command returns
/// as soon as its JSON is written.
fn exit_now(code: i32) -> ! {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> *mut core::ffi::c_void;
            fn TerminateProcess(process: *mut core::ffi::c_void, exit_code: u32) -> i32;
        }
        unsafe {
            TerminateProcess(GetCurrentProcess(), code as u32);
        }
    }
    std::process::exit(code);
}

/// Print a `webrain tool` reply and exit with its status. Shared by the
/// no-browser pre-dispatch (scrape/read/serp/crawl/sitemap) so those do not
/// need a CDP endpoint, which the CLI used to require for every tool.
fn finish_tool_reply(mut reply: serde_json::Value, raw: bool) -> ! {
    if !raw {
        strip_inline_images(&mut reply);
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&reply).unwrap_or_default()
    );
    let failed = reply.get("status").and_then(|s| s.as_str()) == Some("error")
        || reply.get("error").is_some();
    if failed {
        eprintln!(
            "hint: `webrain tool <name> --help` prints the arguments and examples of a tool."
        );
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    exit_now(if failed { 1 } else { 0 });
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "webrain=info,tungstenite=warn".into()),
        )
        // MCP speaks pure JSON on stdout — logs must never pollute it.
        .with_writer(std::io::stderr)
        .init();

    let args: Vec<String> = env::args().collect();
    // Help before anything else: `webrain --help`, `webrain <cmd> --help`,
    // `webrain <cmd> <sub> --help`, `webrain help <cmd> [<sub>]`. No side
    // effects, so it works before engines exist.
    if args.iter().skip(1).any(|a| a == "--help" || a == "-h")
        || args.get(1).map(|s| s.as_str()) == Some("help")
    {
        let path = help_path(&args);
        // `webrain tool <name> --help` (and `webrain help tool <name>`) is the
        // tool's own page: description, schema arguments and copyable examples.
        if let Some(tool) = path
            .strip_prefix("tool ")
            .and_then(|t| t.split_whitespace().next())
        {
            match webrain_mcp::tool_help(tool) {
                Some(page) => {
                    print!("{page}");
                    return Ok(());
                }
                None => {
                    eprintln!(
                        "webrain tool: no tool named `{tool}`\n  run: webrain tool --help    (lists the 19 tools)"
                    );
                    std::process::exit(2);
                }
            }
        }
        print!("{}", help_page(&path));
        return Ok(());
    }
    // google serp runs with no injected stealth JS. edition-2024 set_var is
    // unsafe because concurrent env reads (in tokio's worker pool) are a data
    // race — set it HERE, before Runtime::new() spawns any threads.
    //
    // Resolve the engine the same way the serp arm does (default = auto), so
    // the DEFAULT `webrain serp "q"` invocation — which can join google via the
    // browser path when one is attached — also gets no-stealth, and so do
    // case-variant / `--engine=google` spellings.
    let is_serp = args.get(1).map(|s| s.as_str()) == Some("serp");
    let engine_flag = args
        .windows(2)
        .find(|w| w[0] == "--engine")
        .map(|w| w[1].to_ascii_lowercase());
    let engine_eq = args
        .iter()
        .find_map(|a| a.strip_prefix("--engine="))
        .map(|v| v.to_ascii_lowercase());
    let no_stealth_engine = engine_flag
        .or(engine_eq)
        .map(|e| matches!(e.as_str(), "google" | "auto" | "all"))
        .unwrap_or(true) // no --engine → defaults to auto
        || args
            .iter()
            .position(|a| a == "--engines")
            .and_then(|i| args.get(i + 1))
            .map(|s| {
                s.split(',').any(|e| {
                    matches!(
                        e.trim().to_ascii_lowercase().as_str(),
                        "google" | "brave" | "all"
                    )
                })
            })
            .unwrap_or(false);
    if is_serp && no_stealth_engine {
        unsafe { std::env::set_var("WEBRAIN_NO_STEALTH", "1") };
    }
    // `chat --serve` drives pages through a child `webrain mcp` (env inherited,
    // see chat_session.rs), and the fingerprint-noise shim is the one thing
    // measured to make a page render without ever mounting. Default it OFF for
    // the served UI, and only for it: an explicit value always wins, and every
    // other command keeps the shim. Set before the runtime spawns threads, for
    // the reason above.
    let chat_serve = args.get(1).map(|s| s.as_str()) == Some("chat")
        && args.iter().skip(2).any(|a| a == "--serve");
    if chat_serve && std::env::var_os("WEBRAIN_STEALTH_NOISE").is_none() {
        unsafe { std::env::set_var("WEBRAIN_STEALTH_NOISE", "0") };
    }
    let rt = tokio::runtime::Runtime::new()?;

    // `webrain doctor` / `--doctor`: diagnose install — MCP, CDP ports, engines,
    // vault. Exit 0 healthy / 2 broken.
    if args.contains(&"--doctor".to_string()) || args.get(1).map(|s| s.as_str()) == Some("doctor") {
        std::process::exit(run_doctor(&rt));
    }

    match args.get(1).map(|s| s.as_str()) {
        Some("mcp") | None => {
            // `webrain mcp` = stdio (also the no-arg default: Docker's
            // `ENTRYPOINT ["webrain"]`); `webrain mcp --http <port>` = HTTP
            // transport with per-connection sessions (lightpanda mcp --port style).
            let http_port: Option<String> = args
                .iter()
                .position(|a| a == "--http")
                .and_then(|i| args.get(i + 1))
                .cloned();
            match http_port {
                Some(port) => {
                    // Default to loopback only. Override with WEBRAIN_HTTP_ADDR
                    // (e.g. "0.0.0.0:9223" inside Docker, where the host publishes
                    // 127.0.0.1:9223 → container). Never bind the unauthenticated
                    // MCP endpoint to a LAN by default.
                    let addr = std::env::var("WEBRAIN_HTTP_ADDR")
                        .unwrap_or_else(|_| format!("127.0.0.1:{port}"));
                    tracing::info!("Starting webrain MCP server over HTTP on {addr}...");
                    big_stack(move || {
                        let rt = tokio::runtime::Runtime::new()?;
                        rt.block_on(webrain_mcp::run_http(&addr))
                    })?;
                }
                None => {
                    tracing::info!("Starting webrain MCP server on stdio...");
                    big_stack(|| {
                        let rt = tokio::runtime::Runtime::new()?;
                        rt.block_on(webrain_mcp::run_stdio())
                    })?;
                }
            }
        }
        Some("fetch") => {
            let url = args.get(2).map(|s| s.as_str()).unwrap_or("about:blank");
            let backend = rt.block_on(CdpBackend::connect_default())?;
            tracing::info!("Fetching: {url}");
            let state = rt.block_on(backend.navigate(url))?;
            println!("Title: {}", state.title);
            // Slicing at an arbitrary byte offset panics if the cut lands mid
            // multi-byte UTF-8 (any non-ASCII page > 2000 B), so walk back to the
            // nearest char boundary. `str::floor_char_boundary` is the direct
            // call, but it is still unstable — rustc 1.88 rejects it with E0658,
            // and a `--release` build treats that as a hard error — so this is
            // the stable equivalent. 0 is always a boundary, hence unwrap_or(0).
            let cap = state.text.len().min(2000);
            let end = (0..=cap)
                .rev()
                .find(|&i| state.text.is_char_boundary(i))
                .unwrap_or(0);
            println!("Text:  {}", &state.text[..end]);
            println!("Elements: {} interactive", state.elements.len());
        }
        Some("screenshot") => {
            let url = args.get(2).map(|s| s.as_str()).unwrap_or("about:blank");
            let backend = rt.block_on(CdpBackend::connect_default())?;
            rt.block_on(backend.navigate(url))?;
            let png = rt.block_on(backend.screenshot(true))?;
            // Sub-second precision so two runs in the same second don't
            // silently overwrite each other's screenshot.
            let out = format!(
                "screenshot_{}_{}.png",
                chrono_now(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.subsec_millis())
                    .unwrap_or(0)
            );
            std::fs::write(&out, &png)?;
            println!("Saved: {out} ({} bytes)", png.len());
        }
        Some("captcha") => {
            // `webrain captcha --sitekey K --url U [--data-s S] [--proxy P] [--json]`
            // Prints the token; injecting it into the page stays the caller's job.
            let flag = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };
            let sitekey = flag("--sitekey").unwrap_or_default();
            let page_url = flag("--url").unwrap_or_default();
            if sitekey.is_empty() || page_url.is_empty() {
                eprintln!(
                    "usage: webrain captcha --sitekey <key> --url <page> [--data-s <s>] [--proxy <url>] [--json]"
                );
                std::process::exit(2);
            }
            let provider = webrain_core::captcha::configured_provider()
                .map(|(p, _)| p)
                .unwrap_or("none");
            let token = webrain_core::captcha::solve_recaptcha2_auto(
                &sitekey,
                &page_url,
                &flag("--data-s").unwrap_or_default(),
                flag("--proxy").as_deref(),
            )?;
            if args.contains(&"--json".to_string()) {
                println!("{}", json!({"provider": provider, "token": token}));
            } else {
                eprintln!("provider: {provider}");
                println!("{token}");
            }
        }
        Some("spider") => {
            let seed = args.get(2).map(|s| s.as_str()).unwrap_or("about:blank");
            // lazy CLI flags: --dfs, --depth N, --pages N, --concurrency N,
            // --no-same-domain, --json-urls
            let json_urls = args.contains(&"--json-urls".to_string());
            let dfs = args.contains(&"--dfs".to_string());
            // Parallel multi-tab crawl (matches webrain_crawl's concurrency): N
            // workers on multi-target backends (Chrome/obscura); 1/single-target
            // (lightpanda) = sequential, the legacy default.
            let concurrency: usize = args
                .iter()
                .position(|a| a == "--concurrency")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let depth: usize = args
                .iter()
                .position(|a| a == "--depth")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(2);
            let pages: usize = args
                .iter()
                .position(|a| a == "--pages")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(10);
            let same_domain = !args.contains(&"--no-same-domain".to_string());
            let discover_only = args.contains(&"--discover-only".to_string());
            let respect_robots = args.contains(&"--respect-robots".to_string());
            let bestfirst = args.contains(&"--bestfirst".to_string());
            let keywords: Vec<String> = args
                .iter()
                .position(|a| a == "--keywords")
                .and_then(|i| args.get(i + 1))
                .map(|s| s.split(',').map(String::from).collect())
                .unwrap_or_default();
            let backend = rt.block_on(CdpBackend::connect_default())?;
            let spider = webrain_core::SpiderEngine::new(depth, pages)
                .with_strategy(if bestfirst {
                    webrain_core::CrawlStrategy::BestFirst
                } else if dfs {
                    webrain_core::CrawlStrategy::Dfs
                } else {
                    webrain_core::CrawlStrategy::Bfs
                })
                .with_same_domain(same_domain)
                .with_discover_only(discover_only)
                .with_respect_robots(respect_robots)
                .with_keywords(keywords)
                .with_concurrency(concurrency);
            let results = rt.block_on(spider.crawl(&backend, seed));
            if json_urls {
                let all_urls: Vec<&String> = results.iter().flat_map(|r| r.links.iter()).collect();
                let unique: std::collections::BTreeSet<&&String> = all_urls.iter().collect();
                let urls: Vec<&String> = unique.into_iter().copied().collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({"count": urls.len(), "urls": urls}))?
                );
            } else {
                for r in &results {
                    println!(
                        "[depth={}] {} — {} links",
                        r.depth,
                        r.page.url,
                        r.links.len()
                    );
                }
            }
        }
        Some("click") => {
            let index = match index_arg(&args, 2, "click") {
                Ok(i) => i,
                Err(m) => {
                    eprintln!("{m}");
                    std::process::exit(2);
                }
            };
            let backend = rt.block_on(CdpBackend::connect_default())?;
            rt.block_on(backend.click(index))?;
            println!("Clicked element {index}");
        }
        Some("type") => {
            let index = match index_arg(&args, 2, "type") {
                Ok(i) => i,
                Err(m) => {
                    eprintln!("{m}");
                    std::process::exit(2);
                }
            };
            let text = args.get(3).map(|s| s.as_str()).unwrap_or("");
            let backend = rt.block_on(CdpBackend::connect_default())?;
            rt.block_on(backend.type_text(index, text))?;
            println!("Typed into element {index}");
        }
        Some("eval") => {
            let js = args.get(2).map(|s| s.as_str()).unwrap_or("document.title");
            let backend = rt.block_on(CdpBackend::connect_default())?;
            let result = rt.block_on(backend.evaluate(js))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Some("tool") => {
            // The whole MCP surface from a shell, with no model in the loop.
            // Args and reply are the tool's own JSON, so this cannot drift from
            // `list_tools()` — and a tool added tomorrow is reachable today.
            let raw_name = args.get(2).map(|s| s.as_str()).unwrap_or("");
            if raw_name.is_empty() || raw_name.starts_with("--") {
                for n in webrain_mcp::tool_names() {
                    println!("{n}");
                }
                eprintln!(
                    "\nrun `webrain tool <name> --help` for the arguments and examples of a tool (e.g. `webrain tool navigate --help`)."
                );
                return Ok(());
            }
            // The advertised name is bare (`navigate`); the old prefixed spelling
            // (`webrain_navigate`) is the same tool.
            let canonical = webrain_mcp::normalize_name(raw_name);
            let name = canonical.as_str();
            if !webrain_mcp::is_known_tool(name) {
                eprintln!(
                    "webrain tool: unknown tool `{raw_name}`\n  run: webrain tool --help    (lists the 19 tools)"
                );
                std::process::exit(2);
            }
            // One pass over the tail: `--flag value` pairs and the single JSON
            // argument, which may sit anywhere.
            let (mut tool_args, mut nav_to, raw) = match parse_tool_argv(&args[3.min(args.len())..])
            {
                Ok(v) => v,
                Err(e) => {
                    eprintln!(
                        "webrain tool {raw_name}: {e}\n  run: webrain tool {raw_name} --help"
                    );
                    std::process::exit(2);
                }
            };
            // `--url` supplies a REQUIRED `url` argument when the schema has one
            // (`webrain tool navigate --url https://x`, `webrain tool scrape
            // --url https://x`); otherwise it navigates first and the tool reads
            // the current page, as before.
            if let Some(u) = nav_to.take() {
                if webrain_mcp::missing_required(name, &tool_args)
                    .iter()
                    .any(|k| k == "url")
                {
                    if let Some(o) = tool_args.as_object_mut() {
                        o.insert("url".to_string(), serde_json::Value::String(u));
                    }
                } else {
                    nav_to = Some(u);
                }
            }
            // Name what is missing before touching a browser, and point at the
            // tool's own page. Exit 2 is a bad invocation; 1 is a tool error.
            let missing = webrain_mcp::missing_required(name, &tool_args);
            if !missing.is_empty() {
                eprintln!(
                    "webrain tool {raw_name}: missing required argument{}: {}\n  run: webrain tool {raw_name} --help",
                    if missing.len() == 1 { "" } else { "s" },
                    missing.join(", ")
                );
                std::process::exit(2);
            }
            // Browserless pdf sub-ops must not need a browser. The MCP handler
            // intercepts them before the CDP connect; `webrain tool` is the same
            // surface, so serve them here too — otherwise `webrain tool
            // pdf '{"op":"render",…}'` attaches (or hangs on) a browser it
            // never uses.
            if let Some(reply) = rt.block_on(webrain_mcp::browserless_tool(name, &tool_args)) {
                finish_tool_reply(reply, raw);
            }
            // The rest of the no-CDP surface lib.rs serves before connecting:
            // scrape/watch/serp and the browserless crawl. Without this the CLI
            // demanded a Chrome endpoint for tools that never touch one.
            let pre = match name {
                "webrain_scrape" | "webrain_fetch_http" => {
                    Some(webrain_mcp::fetch_http_from_args(&tool_args))
                }
                "webrain_search" => Some(rt.block_on(webrain_mcp::search_from_args(&tool_args))),
                "webrain_batch" => rt.block_on(webrain_mcp::batch_http_from_args(&tool_args)),
                "webrain_watch" => Some(webrain_mcp::watch_from_args(&tool_args)),
                "webrain_serp" => Some(rt.block_on(webrain_mcp::serp_from_args(&tool_args, None))),
                // Auth state manages its own CDP target (cdp_url/port), so it
                // must not demand the caller's default browser connection.
                "webrain_save_state" | "webrain_restore_state" => {
                    Some(rt.block_on(webrain_mcp::state_tool(name, &tool_args)))
                }
                _ => None,
            };
            if let Some(reply) = pre {
                finish_tool_reply(reply, raw);
            }
            if let Some(reply) = rt.block_on(webrain_mcp::crawl_without_browser(name, &tool_args)) {
                finish_tool_reply(reply, raw);
            }
            let backend = match rt.block_on(CdpBackend::connect_default()) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!(
                        "webrain tool {raw_name}: no browser to talk to ({e})\n  \
                         set CDP_URL (e.g. http://127.0.0.1:9222) or start Chrome with --remote-debugging-port=9222\n  \
                         no-browser tools: guide, stats, scrape, search, serp, pdf, download, watch\n  \
                         run: webrain tool {raw_name} --help"
                    );
                    std::process::exit(2);
                }
            };
            if let Some(u) = nav_to {
                rt.block_on(backend.navigate(&u))?;
            }
            let mut reply = rt.block_on(webrain_mcp::call_tool(&backend, name, &tool_args));
            if !raw {
                strip_inline_images(&mut reply);
            }
            println!("{}", serde_json::to_string_pretty(&reply)?);
            if reply.get("status").and_then(|s| s.as_str()) == Some("error")
                || reply.get("error").is_some()
            {
                eprintln!(
                    "webrain tool {raw_name}: the tool reported an error — `webrain tool {raw_name} --help` lists its arguments and examples."
                );
                std::process::exit(1);
            }
        }
        Some("read") => {
            // Browserless by default, model-free always: markdown negotiation, a
            // `.md` retry, and the nearest llms.txt — all HTTP. `--browser` swaps
            // the transport for the attached Chrome and keeps the same tail.
            let target = args.get(2).cloned().unwrap_or_default();
            if target.is_empty() || target.starts_with("--") {
                print!("{}", help_page("read"));
                std::process::exit(2);
            }
            let flag = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };
            let opts = webrain_core::read::ReadOpts {
                outline_only: args.contains(&"--outline".to_string()),
                filter: flag("--filter"),
                max_chars: flag("--max").and_then(|v| v.parse().ok()).unwrap_or(0),
                proxy: flag("--proxy"),
            };
            let v = if args.contains(&"--browser".to_string()) {
                // A host that refuses a plain HTTP client (a shop host, a challenge,
                // anything that only answers a real browser) still answers Chrome:
                // navigate, hand over the rendered document, run the SAME tail.
                let backend = rt.block_on(CdpBackend::connect_default())?;
                // Heavy JS pages can take longer than the default 30s under a
                // lightweight CDP engine such as Obscura; give read --browser
                // the same 60s cap as a slow human-facing page load.
                let nav_opts = webrain_core::backends::cdp::NavOpts {
                    navigate_timeout_ms: Some(60_000),
                    ..Default::default()
                };
                rt.block_on(backend.navigate_opts(&target, &nav_opts))?;
                let html = rt.block_on(backend.evaluate(
                    "document.documentElement ? document.documentElement.outerHTML : ''",
                ))?;
                let href = rt.block_on(backend.evaluate("location.href"))?;
                webrain_core::read::read_url_browser(
                    &target,
                    html.as_str().unwrap_or(""),
                    href.as_str().unwrap_or(&target),
                    &opts,
                )?
            } else {
                match webrain_core::read::read_url(&target, &opts) {
                    Ok(v) => v,
                    // The one failure the caller can fix with a flag: a plain HTTP
                    // client is refused, not the page missing.
                    Err(e) if e.to_string().contains("http status: 40") => anyhow::bail!(
                        "{e}\n  That host refuses a plain HTTP client - retry with --browser (needs Chrome on CDP_URL)."
                    ),
                    Err(e) => return Err(e),
                }
            };
            if args.contains(&"--json".to_string()) {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            if opts.outline_only {
                for h in v
                    .get("outline")
                    .and_then(|o| o.as_array())
                    .cloned()
                    .unwrap_or_default()
                {
                    let level = h.get("level").and_then(|l| l.as_u64()).unwrap_or(1) as usize;
                    println!(
                        "{}{}",
                        "  ".repeat(level.saturating_sub(1)),
                        h.get("title").and_then(|t| t.as_str()).unwrap_or("")
                    );
                }
            } else {
                println!("{}", v.get("text").and_then(|t| t.as_str()).unwrap_or(""));
            }
            // How the body arrived is the number that explains the token count:
            // negotiated markdown was never converted, and the `.md` fallback is
            // one request the caller did not have to write.
            eprintln!(
                "-- {} ({}), {} chars{}{}",
                v.get("source").and_then(|s| s.as_str()).unwrap_or("?"),
                v.get("fetched_url")
                    .and_then(|u| u.as_str())
                    .unwrap_or(&target),
                v.get("chars").and_then(|c| c.as_u64()).unwrap_or(0),
                // An outline that printed nothing has to say why: no headings is
                // a fact about the page, not a failure of the command.
                if opts.outline_only {
                    format!(
                        ", {} heading(s)",
                        v.get("headings").and_then(|h| h.as_u64()).unwrap_or(0)
                    )
                } else {
                    String::new()
                },
                v.get("llms_txt")
                    .and_then(|l| l.get("url"))
                    .and_then(|u| u.as_str())
                    .map(|u| format!(", llms.txt: {u}"))
                    .unwrap_or_default()
            );
        }
        Some("pdf") => {
            // Browserless, like `diff`: the extractor opens the file or fetches
            // the URL itself, so this needs neither a model nor a Chrome.
            let src = args.get(2).map(|s| s.as_str()).unwrap_or("");
            if src.is_empty() {
                eprintln!("usage: webrain pdf <file.pdf | https://…/file.pdf> [--json]");
                std::process::exit(2);
            }
            let v = webrain_core::engines::pdf_extract(src)?;
            if args.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let md = v.get("markdown").and_then(|m| m.as_str()).unwrap_or("");
            println!("{md}");
            // Where the text layer fails is the one thing a reader must know
            // before trusting the output — the vision list is why it exists.
            let need = v
                .pointer("/layout/pages_needing_vision")
                .and_then(|p| p.as_array())
                .cloned()
                .unwrap_or_default();
            eprintln!(
                "-- {} pages, {} image(s), vision needed on {}",
                v.get("pages").and_then(|p| p.as_u64()).unwrap_or(0),
                v.get("images")
                    .and_then(|i| i.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0),
                if need.is_empty() {
                    "no page".to_string()
                } else {
                    need.iter()
                        .filter_map(|p| p.as_u64())
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                }
            );
        }
        Some("watch") => {
            // webrain watch <video-url-or-path> [--detail transcript|efficient|balanced]
            //   [--max-frames N] [--resolution W] [--start S] [--end E]
            //   [--out-dir D] [--no-whisper] [--stt whisper|gemini] [--vision]
            // No browser needed: yt-dlp captions -> Whisper fallback + ffmpeg frames.
            let source = args.get(2).cloned().unwrap_or_default();
            if source.is_empty() {
                println!(
                    "usage: webrain watch <video-url-or-path> [--detail transcript|efficient|balanced] [--max-frames N] [--resolution W] [--start S] [--end E] [--out-dir D] [--no-whisper] [--stt whisper|gemini] [--vision]"
                );
                println!(
                    "  STT: local whisper-cli (whisper.cpp) when installed + model (`webrain install whisper`); cloud: GROQ_API_KEY | OPENAI_API_KEY | FIREWORKS_API_KEY (model: WEBRAIN_STT_MODEL)"
                );
                println!(
                    "  Vision: [--vision] sends sampled frames to a vision LLM (GROQ_API_KEY | OPENAI_API_KEY) and prints text captions + visual summary"
                );
                return Ok(());
            }
            let flag = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };
            use webrain_core::video::{Detail, SttBackend, WatchOpts};
            let opts = WatchOpts {
                detail: Detail::parse(flag("--detail").as_deref().unwrap_or("balanced")),
                max_frames: flag("--max-frames").and_then(|v| v.parse().ok()),
                resolution: flag("--resolution")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(512),
                start: flag("--start").and_then(|v| v.parse().ok()),
                end: flag("--end").and_then(|v| v.parse().ok()),
                out_dir: flag("--out-dir"),
                no_whisper: args.contains(&"--no-whisper".to_string()),
                stt_backend: SttBackend::parse(flag("--stt").as_deref().unwrap_or("whisper")),
                vision: args.contains(&"--vision".to_string()),
            };
            let t0 = std::time::Instant::now();
            let result = webrain_core::video::watch(&source, &opts)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            eprintln!("watch done in {} ms", t0.elapsed().as_millis());
        }
        Some("serp") => {
            // webrain serp "query"
            //   [--engine duckduckgo|bing|google|brave|yahoo|baidu|yandex|auto]
            //   [--limit N] [--page N] [--safe] [--region R] [--no-fallback] [--json]
            // Structured SERP JSON. duckduckgo/bing/yahoo/auto work over plain
            // HTTP (auto joins an attached browser); google and unkeyed brave
            // are browser-first. baidu/yandex are HTTP-first and launch a
            // one-shot normal Chrome on a wall/empty reply unless --http.
            let query = args.get(2).cloned().unwrap_or_default();
            if query.trim().is_empty() {
                print!("{}", help_page("serp"));
                return Ok(());
            }
            let flag = |name: &str| -> Option<String> {
                args.iter()
                    .position(|a| a == name)
                    .and_then(|i| args.get(i + 1))
                    .cloned()
            };
            let engine = flag("--engine")
                .unwrap_or_else(|| "auto".to_string())
                .trim()
                .to_ascii_lowercase();
            // --engines google,brave,yahoo — the caller's own set, run at the same
            // time and fused (RRF). Overrides --engine when non-empty.
            let raw_engine_set: Vec<String> = flag("--engines")
                .map(|s| {
                    s.split(',')
                        .map(|e| e.trim().to_ascii_lowercase())
                        .filter(|e| !e.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let mut engine_set = webrain_core::serp::normalize_engine_set(&raw_engine_set);
            if engine == "all" && engine_set.is_empty() {
                engine_set = webrain_core::serp::normalize_engine_set(&["all".to_string()]);
            }
            let limit: usize = flag("--limit")
                .and_then(|v| v.parse().ok())
                .unwrap_or(10)
                .clamp(1, 100);
            let page: usize = flag("--page").and_then(|v| v.parse().ok()).unwrap_or(0);
            let safe = args.contains(&"--safe".to_string());
            let region = flag("--region");
            let fallback = !args.contains(&"--no-fallback".to_string());
            let json_out = args.contains(&"--json".to_string());
            let headless = args.contains(&"--headless".to_string());
            let proxy = flag("--proxy");
            // --http: never touch a browser. duckduckgo/bing answer over plain
            // HTTP (0.5-0.7s each), so a caller asking only for them must not
            // pay a Chrome launch — and `--engine bing --http` stays HTTP even
            // though bing otherwise counts as a browser engine here.
            let http_only = args.contains(&"--http".to_string());
            // --fresh: always start a brand-new google profile + cookies (never
            // attach a warm browser) so the consent modal ALWAYS appears and is
            // always dismissed — the deterministic anti-bot recipe.
            let fresh = args.contains(&"--fresh".to_string());
            // --pipe: launch the fresh google Chrome via `--remote-debugging-pipe`
            // (stdin/stdout, NO open debugging port) — an open debugging port is
            // the automation fingerprint Google walls on /sorry; a pipe-launched
            // Chrome has none. Only meaningful with --fresh.
            let pipe = args.contains(&"--pipe".to_string());
            // --stealth is accepted for CLI compat but is a no-op (the launch-flag
            // stealth was removed — it's a detectable fingerprint). google
            // auto-launches Chrome with a persistent per-endpoint profile.
            let _stealth = args.contains(&"--stealth".to_string());
            let opts = webrain_core::serp::SerpOpts {
                query: query.trim().to_string(),
                engine,
                limit,
                page,
                safe,
                region,
                retries: 2,
                fallback,
                proxy: proxy.clone(),
                http_only,
            };
            // google: trusted-commands-only flow — no injected stealth JS
            // (WEBRAIN_NO_STEALTH, set before the runtime at the top of main)
            // and no Runtime.evaluate in the page. Other engines are untouched.
            // google and unkeyed brave are JS-gated; baidu/yandex only launch a
            // one-shot browser after their HTTP attempt walls. --hold keeps a
            // one-shot launch alive past the search so you can inspect it.
            let hold = args.contains(&"--hold".to_string());
            let mut _launched: Option<webrain_core::launch::Launched> = None;
            let brave_key = webrain_core::serp::brave_api_ready();
            let single_engine_only = engine_set.is_empty();
            let single_browser_engine =
                single_engine_only && webrain_core::serp::engine_needs_browser(&opts.engine);
            let set_wants_browser =
                !single_engine_only && webrain_core::serp::engine_set_needs_browser(&engine_set);
            let needs_browser = !http_only && (single_browser_engine || set_wants_browser);
            let base = if opts.engine == "google" || engine_set.iter().any(|e| e == "google") {
                "google"
            } else if engine_set.iter().any(|e| e == "yandex")
                || (single_engine_only && opts.engine == "yandex")
            {
                "yandex"
            } else if engine_set.iter().any(|e| e == "baidu")
                || (single_engine_only && opts.engine == "baidu")
            {
                "baidu"
            } else {
                "brave"
            };
            // One place for attach-or-launch so the browser-first engines and the
            // lazy Baidu/Yandex wall fallback cannot drift into different Chrome
            // profiles, ports, or flag handling.
            let launch_backend = |attach_first: bool,
                                  warm: bool|
             -> anyhow::Result<(
                CdpBackend,
                Option<webrain_core::launch::Launched>,
            )> {
                if fresh {
                    // --fresh: a brand-new profile dir + unique port every run —
                    // zero cookies, so the consent modal always renders. Never
                    // touches a running 9222 chrome.
                    if pipe {
                        if proxy.is_some() {
                            anyhow::bail!(
                                "--fresh --pipe does not support --proxy (pipe Chrome can't bake --proxy-server here)"
                            );
                        }
                        let prof_name =
                            format!("{base}_fresh_{}_{}", chrono_now(), std::process::id());
                        let child = rt.block_on(webrain_core::launch::launch_chrome_pipe(
                            "serp", &prof_name, !headless,
                        ))?;
                        if !json_out {
                            println!(
                                "launched FRESH chrome via --remote-debugging-pipe (no debugging port -> no open-debugger fingerprint): profile serp/{}",
                                prof_name
                            );
                        }
                        let b = rt.block_on(CdpBackend::connect_pipe(child))?;
                        return Ok((b, None));
                    }
                    let prof_name = format!("{base}_fresh_{}_{}", chrono_now(), std::process::id());
                    let port = webrain_core::launch::pick_free_port(9230);
                    let launched = webrain_core::launch::launch_chrome(
                        "serp",
                        &prof_name,
                        port,
                        !headless,
                        proxy.as_deref(),
                    )?;
                    if !json_out {
                        println!(
                            "launched FRESH chrome (no cookies -> consent modal handled): {} (CDP_URL={})",
                            launched.profile_dir.display(),
                            launched.cdp_url
                        );
                    }
                    let url = launched.cdp_url.clone();
                    let b = rt.block_on(CdpBackend::connect_with_url(&url))?;
                    // Hold it for the whole run (+ --hold) so the headed window
                    // stays visible; dropping `Launched` kills Chrome.
                    return Ok((b, Some(launched)));
                }
                let mut attach_err: Option<anyhow::Error> = None;
                if attach_first {
                    match rt.block_on(CdpBackend::connect_default()) {
                        Ok(b) => return Ok((b, None)),
                        Err(e) => attach_err = Some(e),
                    }
                }
                let explicit = std::env::var("CDP_URL")
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let port = if let Some(url) = explicit {
                    match webrain_core::launch::loopback_cdp_port(&url) {
                        Some(p) => {
                            if std::net::TcpStream::connect(("127.0.0.1", p)).is_ok() {
                                let detail = attach_err
                                    .as_ref()
                                    .map(|e| format!(": {e}"))
                                    .unwrap_or_default();
                                anyhow::bail!(
                                    "cannot attach to CDP_URL {url}{detail} (port {p} is already in use)"
                                );
                            }
                            p
                        }
                        None => {
                            let detail = attach_err
                                .as_ref()
                                .map(|e| format!(": {e}"))
                                .unwrap_or_default();
                            anyhow::bail!(
                                "cannot connect to CDP_URL {url}{detail}; refusing to launch a local Chrome for a non-loopback endpoint"
                            );
                        }
                    }
                } else if std::net::TcpStream::connect(("127.0.0.1", 9222)).is_ok() {
                    webrain_core::launch::pick_free_port(9230)
                } else {
                    9222
                };
                // One profile per endpoint: Chrome hands a second launch
                // off to the process owning the same user-data-dir.
                let prof = if port == 9222 {
                    base.to_string()
                } else {
                    format!("{base}-{port}")
                };
                let launched = webrain_core::launch::launch_chrome(
                    "serp",
                    &prof,
                    port,
                    !headless,
                    proxy.as_deref(),
                )?;
                if !json_out {
                    println!(
                        "launched chrome: {} (CDP_URL={})",
                        launched.profile_dir.display(),
                        launched.cdp_url
                    );
                }
                let url = launched.cdp_url.clone();
                let b = rt.block_on(CdpBackend::connect_with_url(&url))?;
                if warm {
                    // WARM SESSION — google's Chrome stays alive on its endpoint
                    // between runs (its session carries the consent clearance).
                    std::mem::forget(launched);
                    Ok((b, None))
                } else {
                    // One-shot engines/sets/fallbacks are held so Drop::kill
                    // runs at the end (and `--hold` can inspect).
                    Ok((b, Some(launched)))
                }
            };
            let mut backend: Option<CdpBackend> = None;
            if needs_browser {
                match launch_backend(true, opts.engine == "google" && engine_set.is_empty()) {
                    Ok((b, launched)) => {
                        backend = Some(b);
                        _launched = launched;
                    }
                    Err(e) if opts.engine == "brave" && engine_set.is_empty() => {
                        if !json_out {
                            eprintln!(
                                "no Chrome for the brave render ({e}); falling back to the HTTP chain"
                            );
                        }
                    }
                    Err(e) => return Err(e),
                }
            } else if http_only {
                // --http: pure ureq HTTP — NEVER launch/connect a browser.
                if !json_out {
                    println!("engine {}: pure HTTP — no browser launched", opts.engine);
                }
            } else if opts.engine == "auto" || !engine_set.is_empty() {
                // auto / --engines: the HTTP engines need no browser, but when one
                // is already attached (CDP_URL / 9222) the browser engines in the
                // list join it. Fast probe — connection refused is instant.
                if !json_out {
                    if engine_set.is_empty() {
                        println!(
                            "engine auto: HTTP (ddg+bing, then baidu/yandex/yahoo top-up) — browser join if one is attached"
                        );
                    } else {
                        println!(
                            "engines {}: run at once — browser engines use the attached CDP engine",
                            engine_set.join(",")
                        );
                    }
                }
                backend = rt.block_on(CdpBackend::connect_default()).ok();
            } else if opts.engine == "brave" && brave_key {
                // Keyed brave is one HTTPS call: no attach, no launch, no CDP
                // URL opened for a search the API answers headless.
            } else {
                // HTTP-first engines still join an ATTACHED browser (CDP_URL).
                // A walled yandex/baidu gets its one-shot launch below, after
                // the cheap HTTP attempt, so a working HTTP reply never pays for
                // Chrome. `--http` is the hard opt-out.
                match rt.block_on(CdpBackend::connect_default()) {
                    Ok(b) => {
                        if !json_out {
                            println!("engine {}: attached to the CDP_URL browser", opts.engine);
                        }
                        backend = Some(b);
                    }
                    Err(e) => {
                        if !json_out {
                            println!(
                                "engine {}: no browser attached ({e}) — pure HTTP",
                                opts.engine
                            );
                        }
                    }
                }
            }
            let wall_retry_possible = !http_only
                && if engine_set.is_empty() {
                    webrain_core::serp::engine_has_captcha_wall(&opts.engine)
                } else {
                    engine_set
                        .iter()
                        .any(|e| webrain_core::serp::engine_has_captcha_wall(e))
                };
            // With no browser yet, the first wall-prone single-engine attempt
            // must not consume the fallback before the browser retry gets its
            // chance; an attached browser lets the core run its full chain.
            let mut first_opts = opts.clone();
            if wall_retry_possible && engine_set.is_empty() && backend.is_none() {
                first_opts.fallback = false;
            }
            let run_search =
                |backend: Option<&CdpBackend>, search_opts: &webrain_core::serp::SerpOpts| {
                    if engine_set.is_empty() {
                        rt.block_on(webrain_core::serp::serp_search(search_opts, backend))
                    } else {
                        rt.block_on(webrain_core::serp::serp_search_set(
                            search_opts,
                            backend,
                            &engine_set,
                        ))
                    }
                };
            let mut outcome = run_search(backend.as_ref(), &first_opts);
            if wall_retry_possible
                && backend.is_none()
                && webrain_core::serp::serp_needs_wall_fallback(
                    &opts.engine,
                    &engine_set,
                    outcome.as_ref().ok(),
                )
            {
                if !json_out {
                    println!(
                        "{}: HTTP SERP was empty or refused; retrying in Chrome",
                        opts.engine
                    );
                }
                match launch_backend(true, false) {
                    Ok((b, launched)) => {
                        backend = Some(b);
                        _launched = launched;
                        outcome = run_search(backend.as_ref(), &opts);
                    }
                    Err(e) => {
                        if !json_out {
                            eprintln!(
                                "no Chrome for the {} browser fallback ({e}); keeping the HTTP result",
                                opts.engine
                            );
                        }
                        if first_opts.fallback != opts.fallback {
                            outcome = run_search(None, &opts);
                        }
                    }
                }
            }
            match outcome {
                Ok(r) => {
                    if json_out {
                        println!("{}", serde_json::to_string_pretty(&r)?);
                    } else {
                        let mut head = format!(
                            "query: {} | engine: {} | {} results ({}ms)",
                            r.query,
                            r.engine,
                            r.results.len(),
                            r.ms
                        );
                        if !r.skipped.is_empty() {
                            head.push_str(&format!(" | skipped: {}", r.skipped.join(", ")));
                        }
                        if !r.source.is_empty() && r.source != r.engine {
                            head.push_str(&format!(" | source: {} (fallback)", r.source));
                        }
                        println!("{head}");
                        if !r.per_engine.is_empty() {
                            let pe = r
                                .per_engine
                                .iter()
                                .map(|p| format!("{}={}({})", p.engine, p.status, p.count))
                                .collect::<Vec<_>>()
                                .join(", ");
                            println!("engines: {pe}");
                        }
                        for x in &r.results {
                            // plain ASCII separator — Windows consoles mangle the em-dash
                            println!("{}. {} - {}", x.position, x.title, x.url);
                            if !x.snippet.is_empty() {
                                println!("   {}", x.snippet);
                            }
                        }
                    }
                }
                Err(e) => {
                    // stderr + non-zero exit: scripts must be able to detect a
                    // failed search, and --json stdout must stay pure JSON.
                    // return Err (not exit(1)) so _launched drops cleanly and
                    // a --fresh Chrome isn't orphaned with an open debug port.
                    eprintln!("serp failed: {e}");
                    return Err(anyhow::anyhow!("serp failed: {e}"));
                }
            }
            // --hold: keep the fresh browser up so you can inspect it; close on
            // Enter (dropping `_launched` kills Chrome).
            if hold && _launched.is_some() {
                println!(
                    "[--hold] browser open — inspect the Chrome window, then press Enter to close it"
                );
                let mut line = String::new();
                let _ = std::io::stdin().read_line(&mut line);
            }
        }
        Some("install") => {
            // webrain install [--force] [--engine chrome|obscura] [--stealth] [--no-render]
            // agent-browser-style: download the engine into a cache dir.
            // Obscura v0.2.0 ships 4 packages/OS: render | -stealth | -no-render |
            // -no-render-stealth. --stealth = stealth build, --no-render = drop the
            // native render engine (screenshots/PDF unavailable). Default: render.
            let force = args.contains(&"--force".to_string());
            let stealth = args.contains(&"--stealth".to_string());
            let render = !args.contains(&"--no-render".to_string());
            let engine = args
                .iter()
                .position(|a| a == "--engine")
                .and_then(|i| args.get(i + 1))
                .cloned()
                // `webrain install whisper` → positional; bare `webrain install` → chrome
                .unwrap_or_else(|| args.get(2).cloned().unwrap_or_else(|| "chrome".to_string()));
            match engine.as_str() {
                "obscura" => {
                    let bin = webrain_core::install::install_obscura(force, stealth, render)?;
                    println!("engine ready: obscura at {}", bin.display());
                    println!(
                        "  package: {}{}",
                        if render { "render" } else { "no-render" },
                        if stealth { "+stealth" } else { "" }
                    );
                    println!("  start it: `webrain obscura`");
                }
                "lightpanda" => {
                    let bin = webrain_core::install::install_lightpanda(force)?;
                    println!("engine ready: lightpanda at {}", bin.display());
                    println!("  start it: `webrain lightpanda`");
                }
                "pdfium" => {
                    // webrain install pdfium [--force]
                    // op=render binds this library at runtime; without it only the
                    // pdfium error path is available on a released binary.
                    let lib = webrain_core::install::install_pdfium(force)?;
                    println!("render ready: pdfium at {}", lib.display());
                }
                "copilot" => {
                    // webrain install copilot [--force]
                    // The runtime `webrain chat` drives. Not embedded in the
                    // released binary (that was 166 MB of archives per
                    // platform), so this is the step that makes chat work.
                    webrain_core::install::install_copilot(force)?;
                    println!("  try it: `webrain chat \"hello\"`");
                }
                "chat-ui" => {
                    // webrain install chat-ui [--from <url|file>] [--force]
                    // The browser page `chat --serve` serves. Verified against
                    // the digests compiled into this binary, so an archive from
                    // a different version is refused instead of served.
                    let from = args
                        .iter()
                        .position(|a| a == "--from")
                        .and_then(|i| args.get(i + 1))
                        .map(String::as_str);
                    let dir = chat_ui::install(force, from)?;
                    println!("chat UI ready: {}", dir.display());
                    println!("  it is verified against this build every time");
                    println!("  `chat --serve` starts");
                }
                "chrome" => {
                    let bin = webrain_core::install::install_chrome(force)?;
                    println!("engine ready: chrome (default) at {}", bin.display());
                }
                "whisper" => {
                    // webrain install whisper [--model small.en] [--force]
                    // Downloads the GGUF model for the LOCAL webrain watch
                    // backend (the whisper-cli binary can come from
                    // `webrain install watch` or PATH/WEBRAIN_WHISPER_BIN).
                    let model = args
                        .iter()
                        .position(|a| a == "--model")
                        .and_then(|i| args.get(i + 1))
                        .cloned()
                        .unwrap_or_else(|| "small.en".to_string());
                    let dest = webrain_core::install::install_whisper_model(&model, force)?;
                    println!(
                        "whisper model ready: {} — whisper-cli via PATH, WEBRAIN_WHISPER_BIN, or `webrain install watch`.",
                        dest.display()
                    );
                }
                "watch" => {
                    // webrain install watch [--model small.en] [--force]
                    // Mono packages: bundles ffmpeg+ffprobe, yt-dlp, whisper-cli
                    // and a GGUF model into the webrain cache so `webrain watch`
                    // works offline, self-contained, on any OS (no PATH installs).
                    let model = args
                        .iter()
                        .position(|a| a == "--model")
                        .and_then(|i| args.get(i + 1))
                        .cloned()
                        .unwrap_or_else(|| "small.en".to_string());
                    let status = webrain_core::install::install_watch(force, &model)?;
                    println!("{}", serde_json::to_string_pretty(&status)?);
                }
                "nemotron" => {
                    // webrain install nemotron [--force]
                    // Dictation for `webrain chat --serve`: NeMo-Speech.cpp's
                    // nemo-speech CLI, NVIDIA's Nemotron 3.5 ASR GGUF, and
                    // ffmpeg. Fully local — a dictated take never leaves the
                    // machine.
                    let status = webrain_core::install::install_nemotron(force)?;
                    println!("{}", serde_json::to_string_pretty(&status)?);
                    println!(
                        "\n  dictate: the record button beside Send in `webrain chat --serve`"
                    );
                }
                "vision" => {
                    // webrain install vision [--model ID] [--model-update]
                    // Local "hero" vision backend, the whisper analog: bundles
                    // llama-server + one catalog model (GGUF + its own mmproj)
                    // so `watch --vision` works with NO cloud key, offline.
                    // Only the catalog ids are accepted — anything else prints
                    // the choices instead of fetching an arbitrary repo.
                    let model = args
                        .iter()
                        .position(|a| a == "--model")
                        .and_then(|i| args.get(i + 1))
                        .cloned()
                        // `install vision qwen3-vl-2b-q6k` — positional id, the way
                        // `--engine` accepts one. Without this a bare id silently
                        // installed the DEFAULT model.
                        .or_else(|| args.get(3).filter(|a| !a.starts_with("--")).cloned())
                        .unwrap_or_else(|| webrain_core::install::DEFAULT_VISION_ID.to_string());
                    let update = args.contains(&"--model-update".to_string());
                    let status = webrain_core::install::install_vision(&model, update)?;
                    println!("{}", serde_json::to_string_pretty(&status)?);
                }
                "skills" => {
                    // webrain install skills [--force]
                    // Offline by design: the bundle is compiled in, so this needs
                    // no network and cannot drift from the binary that serves it.
                    let dir = webrain_core::skills::dir();
                    let (written, skipped) = webrain_core::skills::install_bundled(&dir, force)?;
                    println!(
                        "skills ready: {written} written, {skipped} kept in {}",
                        dir.display()
                    );
                    if skipped > 0 {
                        println!("  (existing files kept — `--force` overwrites them)");
                    }
                    let names: Vec<String> = webrain_core::skills::list(&dir)
                        .into_iter()
                        .map(|(n, _)| n)
                        .collect();
                    println!("  skills: {}", names.join(", "));
                    println!("\n  read one:  guide(topic=\"skill:<name>\")");
                    println!("  pin the dir: WEBRAIN_SKILLS_DIR={}", dir.display());
                    check_skill_tools(&dir);
                }
                other => {
                    anyhow::bail!(
                        "unknown engine `{other}` — try chrome, obscura, lightpanda, whisper, nemotron, vision, watch, or skills"
                    )
                }
            }
        }
        Some("uninstall") => {
            // webrain uninstall vision [--model ID | --all]
            let target = args.get(2).cloned().unwrap_or_default();
            if target != "vision" {
                anyhow::bail!(
                    "unknown uninstall target `{target}` — try: webrain uninstall vision [--model ID | --all]"
                );
            }
            let model = args
                .iter()
                .position(|a| a == "--model")
                .and_then(|i| args.get(i + 1))
                .cloned();
            let all = args.contains(&"--all".to_string());
            if model.is_none() && !all {
                anyhow::bail!(
                    "pick what to remove: --model <id> or --all\n{}",
                    webrain_core::install::vision_model_choices()
                );
            }
            let status =
                webrain_core::install::uninstall_vision(if all { None } else { model.as_deref() })?;
            println!("{}", serde_json::to_string_pretty(&status)?);
        }
        Some("obscura") => {
            // webrain obscura [--port N] — spawn the Obscura CDP server
            let port: u16 = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9224);
            let launched = webrain_core::launch::launch_obscura(port)?;
            println!("CDP_URL={}", launched.cdp_url);
            println!("engine: obscura — keeping alive; Ctrl-C to stop");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        Some("lightpanda") => {
            // webrain lightpanda [--port N] — spawn the lightpanda CDP server
            let port: u16 = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9225);
            let launched = webrain_core::launch::launch_lightpanda(port)?;
            println!("CDP_URL={}", launched.cdp_url);
            println!("engine: lightpanda — keeping alive; Ctrl-C to stop");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        Some("launch") => {
            // webrain launch <service> <profile> [url] [--headless] [--port N]
            // `webrain launch` with no args opens Chrome in GUEST MODE at url —
            // a clean, ephemeral session with no profile state (no bookmarks,
            // no sign-in, nothing persisted). Explicit service/profile = persistent-
            // profile CDP launch (the Channel A login flow used by `webrain login`).
            // Positional args, so `launch svc prof --headless` does not read the
            // flag as the URL (and flags before the URL work at all).
            let pos = positionals_after(&args, 2, &["--proxy", "--port"]);
            let service = pos.first().copied().unwrap_or("").to_string();
            let profile = pos.get(1).copied().unwrap_or("").to_string();
            let url = pos.get(2).copied().unwrap_or("https://www.google.com");
            if service.is_empty() && profile.is_empty() {
                webrain_core::launch::launch_chrome_default(url)?;
                println!("opened: {url} in Chrome GUEST mode");
                return Ok(());
            }
            let headless = args.contains(&"--headless".to_string());
            // `--proxy URL` bakes `--proxy-server` into THIS browser, so every
            // later tool call against its CDP endpoint inherits the exit.
            let proxy = args
                .iter()
                .position(|a| a == "--proxy")
                .and_then(|i| args.get(i + 1))
                .cloned();
            let explicit_port = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse::<u16>().ok());
            // Just launch & keep: without an explicit --port, pick the next free
            // port from 9222 instead of failing when a warm/leftover Chrome is
            // holding 9222.
            let port = explicit_port.unwrap_or_else(|| webrain_core::launch::pick_free_port(9222));
            let service = if service.is_empty() { "web" } else { &service };
            let profile = if profile.is_empty() {
                "default"
            } else {
                &profile
            };
            let launched = webrain_core::launch::launch_chrome(
                service,
                profile,
                port,
                !headless,
                proxy.as_deref(),
            )?;
            println!("profile: {}", launched.profile_dir.display());
            println!("CDP_URL={}", launched.cdp_url);
            // Attach + navigate: applies STEALTH_JS + UA override, opens the site.
            let backend = rt.block_on(CdpBackend::connect_with_url(&launched.cdp_url))?;
            rt.block_on(backend.navigate(url))?;
            // Wait out a Cloudflare/anti-bot interstitial (native poll+reload
            // loop). 90s budget; `webrain login` then fills the form with vault creds.
            let cleared = rt.block_on(backend.wait_out_challenge(90));
            println!("opened: {url} challenge_cleared={cleared} — keeping alive; Ctrl-C to stop");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        Some("proxy-lanes") => {
            // Read-only planner: one browser process per WEBRAIN_PROXIES exit.
            // It does not launch anything, so a printing plan cannot orphan a
            // Chrome when the shell exits. Run each printed lane yourself.
            let engine = args
                .iter()
                .position(|a| a == "--engine")
                .and_then(|i| args.get(i + 1))
                .cloned()
                .unwrap_or_else(|| "chrome".to_string());
            let start_port: u16 = args
                .iter()
                .position(|a| a == "--start-port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9300);
            let raw = env::var(webrain_core::proxy::ENV).unwrap_or_default();
            let proxies = webrain_core::proxy::ProxyPool::parse(&raw);
            let plan = proxy_lanes_plan(&proxies, &engine, start_port)?;
            if args.contains(&"--json".to_string()) {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                println!(
                    "engine: {} — {} lane(s); no browsers launched",
                    plan["engine"].as_str().unwrap_or("chrome"),
                    plan["lanes"].as_array().map_or(0, Vec::len)
                );
                for lane in plan["lanes"].as_array().into_iter().flatten() {
                    println!(
                        "\n  lane {}: port {} · profile {}",
                        lane["lane"], lane["port"], lane["profile"]
                    );
                    println!("    {}", lane["launch"].as_str().unwrap_or(""));
                }
                println!("\nbatch payload:");
                println!("{}", serde_json::to_string_pretty(&plan["batch"])?);
                println!(
                    "\nRun one lane per terminal (each `webrain launch` stays alive), then pass the cdp_urls above."
                );
            }
        }
        Some("login") => {
            // webrain login <service> <profile> [url] [--port N]
            // Native login: creds from the vault (in-process decrypt) or
            // $env:WEBRAIN_USER / $env:WEBRAIN_PASS. Secrets never in argv.
            let pos = positionals_after(&args, 2, &["--port"]);
            let service = pos.first().copied().unwrap_or("").to_string();
            let profile = pos.get(1).copied().unwrap_or("").to_string();
            let url = pos.get(2).map(|s| s.to_string());
            let port: u16 = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9222);
            if service.is_empty() || profile.is_empty() {
                eprintln!("usage: webrain login <service> <profile> [url] [--port N]");
                std::process::exit(2);
            }
            // Creds: vault first, else env vars (both referenced by name, never printed).
            let (user, pass, totp) = match webrain_core::vault::get(&service, &profile) {
                Ok(c) => (c.username, c.password, c.totp),
                Err(_) => (
                    std::env::var("WEBRAIN_USER").unwrap_or_default(),
                    std::env::var("WEBRAIN_PASS").unwrap_or_default(),
                    None,
                ),
            };
            if user.is_empty() || pass.is_empty() {
                eprintln!(
                    "no credentials: run `webrain vault set {service} {profile}` or set WEBRAIN_USER/WEBRAIN_PASS"
                );
                std::process::exit(1);
            }
            let cdp = format!("http://127.0.0.1:{port}");
            let backend = rt.block_on(CdpBackend::connect_with_url(&cdp))?;
            let result = rt.block_on(webrain_core::login::run_login(
                &backend,
                &user,
                &pass,
                totp.as_deref(),
                url.as_deref(),
            ))?;
            println!("{}", serde_json::to_string_pretty(&result)?);
            if result.get("waiting_for_human").and_then(|v| v.as_bool()) == Some(true) {
                println!(
                    "2fa: human must approve/enter the code in the browser, then re-run: webrain login {service} {profile}"
                );
            }
        }
        Some("skills") => {
            // webrain skills                    list what is installed
            // webrain skills add <url|file.md>  install ONE skill from anywhere
            // webrain skills rm <name>          remove one
            let dir = webrain_core::skills::dir();
            match args.get(2).map(String::as_str) {
                None | Some("list") => {
                    let found = webrain_core::skills::list(&dir);
                    if found.is_empty() {
                        println!(
                            "no skills in {} — `webrain install skills` adds the bundled set",
                            dir.display()
                        );
                    } else {
                        println!("{} skill(s) in {}:", found.len(), dir.display());
                        for (name, path) in &found {
                            println!("  {:<28} {}", name, path.display());
                        }
                    }
                    println!("\n  read one: guide(topic=\"skill:<name>\")");
                    println!("  MCP env:  WEBRAIN_SKILLS_DIR={}", dir.display());
                }
                Some("add") => {
                    let Some(src) = args.get(3).filter(|s| !s.starts_with("--")) else {
                        anyhow::bail!(
                            "usage: webrain skills add <https://…/SKILL.md | path/to/SKILL.md>"
                        );
                    };
                    let path = webrain_core::skills::install_one(&dir, src)?;
                    // Address by the slug we wrote, not the declared spelling:
                    // `House-Rules` installs as `house-rules` and must be read
                    // back by that name.
                    let name = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string();
                    println!("installed skill `{name}` -> {}", path.display());
                    println!("  read it: guide(topic=\"skill:{name}\")");
                    check_skill_tools(&dir);
                }
                Some("rm") | Some("remove") => {
                    let Some(name) = args.get(3) else {
                        anyhow::bail!("usage: webrain skills rm <name>");
                    };
                    // Every copy, not one of them — a leftover second copy would
                    // silently become the skill again.
                    for path in webrain_core::skills::remove(&dir, name)? {
                        println!("removed skill `{name}` ({})", path.display());
                    }
                }
                Some(other) => anyhow::bail!(
                    "unknown skills action `{other}` — try list, add <url|file>, or rm <name>\n\
                     the bundled set is `webrain install skills` (note the word order)"
                ),
            }
        }
        Some("cookies") => {
            // webrain cookies [--port N] [--out file] [--netscape] — export cookies
            // (incl. HttpOnly) for cross-browser session migration.
            let port: u16 = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9222);
            let out = args
                .iter()
                .position(|a| a == "--out")
                .and_then(|i| args.get(i + 1))
                .cloned();
            let netscape = args.contains(&"--netscape".to_string());
            let backend = rt.block_on(CdpBackend::connect_with_url(&format!(
                "http://127.0.0.1:{port}"
            )))?;
            // Network.getCookies needs a page-level session (Chrome rejects it at the
            // browser endpoint). Open a blank tab to guarantee one exists.
            let _ = rt.block_on(backend.open_tab("about:blank"));
            let cookies = rt.block_on(backend.cookies())?;
            match out {
                Some(path) => {
                    if netscape {
                        // Netscape HTTP Cookie File — the format yt-dlp/curl --cookie
                        // want, not the MCP JSON shape. (yt-dlp --cookies rejects JSON.)
                        let mut lines = vec!["# Netscape HTTP Cookie File".to_string()];
                        for c in &cookies {
                            let dom = c.get("domain").and_then(|v| v.as_str()).unwrap_or("");
                            if dom.is_empty() {
                                continue;
                            }
                            let inc = if dom.starts_with('.') {
                                "TRUE"
                            } else {
                                "FALSE"
                            };
                            let path_ = c.get("path").and_then(|v| v.as_str()).unwrap_or("/");
                            let sec = if c.get("secure").and_then(|v| v.as_bool()).unwrap_or(false)
                            {
                                "TRUE"
                            } else {
                                "FALSE"
                            };
                            let exp = c
                                .get("expires")
                                .and_then(|v| v.as_f64())
                                .map(|e| e as i64)
                                .unwrap_or(0);
                            let name = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
                            let val = c.get("value").and_then(|v| v.as_str()).unwrap_or("");
                            lines.push(format!(
                                "{dom}\t{inc}\t{path_}\t{sec}\t{exp}\t{name}\t{val}"
                            ));
                        }
                        std::fs::write(&path, lines.join("\n"))?;
                    } else {
                        std::fs::write(&path, serde_json::to_string_pretty(&cookies)?)?;
                    }
                    println!("wrote {} cookies to {path}", cookies.len());
                }
                None => println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &json!({"count": cookies.len(), "cookies": cookies})
                    )?
                ),
            }
        }
        Some("setcookies") => {
            // webrain setcookies <file> [--port N] — import cookies into a browser
            // (obscura/lightpanda) for cross-browser session migration.
            let file = positionals_after(&args, 2, &["--port"])
                .first()
                .copied()
                .unwrap_or("")
                .to_string();
            if file.is_empty() {
                eprintln!("usage: webrain setcookies <cookies.json> [--port N]");
                std::process::exit(2);
            }
            let port: u16 = args
                .iter()
                .position(|a| a == "--port")
                .and_then(|i| args.get(i + 1))
                .and_then(|s| s.parse().ok())
                .unwrap_or(9222);
            let data: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
            // Accept both the bare array AND the `webrain cookies` stdout shape
            // ({"count": N, "cookies": [...]}) so piping cookies → setcookies
            // round-trips instead of silently setting 0 cookies.
            let cookies: Vec<serde_json::Value> = data
                .as_array()
                .cloned()
                .or_else(|| data.get("cookies").and_then(|c| c.as_array()).cloned())
                .unwrap_or_default();
            if cookies.is_empty() {
                eprintln!("no cookies in {file}: expected a JSON array or {{\"cookies\": [...]}}");
                std::process::exit(1);
            }
            let backend = rt.block_on(CdpBackend::connect_with_url(&format!(
                "http://127.0.0.1:{port}"
            )))?;
            rt.block_on(backend.set_cookies(&cookies))?;
            // Same-connection readback: a fresh connection/tab may land in a
            // different browser context, so 0 here means the set itself failed
            // (vs. context isolation across connections).
            let back = rt.block_on(backend.cookies())?;
            // Second tab, same connection — tells per-connection vs per-tab
            // context isolation (obscura-style stealth browsers).
            let tab2 = rt.block_on(backend.open_tab("about:blank"));
            if let Ok(t2) = tab2 {
                let _ = rt.block_on(backend.activate_tab(&t2));
                let back2 = rt.block_on(backend.cookies())?;
                println!(
                    "set {} cookies on :{port} (readback: {}, tab2: {})",
                    cookies.len(),
                    back.len(),
                    back2.len()
                );
            } else {
                println!(
                    "set {} cookies on :{port} (readback: {})",
                    cookies.len(),
                    back.len()
                );
            }
        }
        Some("vault") => {
            match args.get(2).map(|s| s.as_str()).unwrap_or("") {
                "set" => {
                    let service = args.get(3).cloned().unwrap_or_default();
                    let profile = args.get(4).cloned().unwrap_or_default();
                    let username = args
                        .iter()
                        .position(|a| a == "--username")
                        .and_then(|i| args.get(i + 1))
                        .cloned()
                        .unwrap_or_default();
                    if service.is_empty() || profile.is_empty() {
                        println!(
                            "usage: webrain vault set <service> <profile> [--username <user>]"
                        );
                        return Ok(());
                    }
                    // secrets come from hidden prompts — never argv, never chat, never logs
                    let password = rpassword::prompt_password("Password: ")?;
                    let totp_raw = rpassword::prompt_password(
                        "TOTP secret (base32, optional; Enter to skip): ",
                    )?;
                    let totp = if totp_raw.trim().is_empty() {
                        None
                    } else {
                        Some(totp_raw.trim().to_string())
                    };
                    webrain_core::vault::set(&service, &profile, &username, &password, totp)?;
                    println!("vault: {service}/{profile} stored");
                }
                "list" => {
                    for m in webrain_core::vault::list()? {
                        println!(
                            "{:<12} {:<20} {:<24} {}",
                            m.service, m.profile, m.username, m.created_at
                        );
                    }
                }
                "rm" => {
                    let service = args.get(3).cloned().unwrap_or_default();
                    let profile = args.get(4).cloned().unwrap_or_default();
                    webrain_core::vault::remove(&service, &profile)?;
                    println!("vault: {service}/{profile} removed");
                }
                "user" => {
                    let service = args.get(3).cloned().unwrap_or_default();
                    let profile = args.get(4).cloned().unwrap_or_default();
                    let username = args.get(5).cloned().unwrap_or_default();
                    if service.is_empty() || profile.is_empty() || username.is_empty() {
                        println!("usage: webrain vault user <service> <profile> <username>");
                        return Ok(());
                    }
                    webrain_core::vault::set_username(&service, &profile, &username)?;
                    // ponytail: don't echo the username back — it's half a credential.
                    println!("vault: {service}/{profile} username set");
                }
                other => println!("unknown vault subcommand: {other} (use: set|list|user|rm)"),
            }
        }
        Some("upgrade") => {
            upgrade()?;
        }
        Some("diff") => {
            cmd_diff(&args)?;
        }
        Some("chat") => {
            chat::run(&args, &rt)?;
        }
        Some("-v" | "--version" | "version") => {
            println!("webrain {}", env!("CARGO_PKG_VERSION"));
        }
        Some(cmd) => {
            // Was a hand-written usage line that had drifted (no serp/watch/help)
            // and left out the CDP hint only some commands need. Exit 2: a shell
            // can tell a typo from a successful run.
            println!("unknown command: {cmd}\n");
            print!("{}", help_page(""));
            println!("\nSet CDP_URL to point to your browser:");
            println!("  Chrome:  --remote-debugging-port=9222");
            println!("  Obscura: obscura serve --stealth");
            std::process::exit(2);
        }
    }

    Ok(())
}

// ── webrain upgrade ──────────────────────────────────────────────
// Delegates to the package manager when installed through one (Homebrew /
// Scoop), otherwise self-updates the running binary in place.
// ── webrain upgrade ──────────────────────────────────────────────
// ONE command for every install method. Homebrew / Scoop delegate to the
// package manager (spawned detached, then this process exits so it never
// holds the binary); a raw install self-updates in place. Careful when
// webrain is genuinely running on any OS:
//   • Windows: a running exe is locked — only OTHER instances of THIS exact
//     binary are stopped (never an unrelated `webrain*` process or a second
//     install), and this process exits right after spawning the update.
//   • Unix: the swap is atomic (rename) and a running server keeps the old
//     inode, so nothing is killed — we only warn it's stale until restarted.
fn upgrade() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    if cmd_exists("brew") {
        println!("webrain: installed via Homebrew \u{2014} running `brew upgrade webrain`");
        // The page and the Copilot runtime live outside the binary and are
        // checked against it, so an update that skips them lands "working" and
        // then refuses the page it shipped with. Chain both `install` steps onto
        // the manager's own update: they run after it, as the NEW binary. The
        // `webrain` on PATH is the right one here — brew replaces the Cellar dir
        // `current_exe` points into, so that path is gone by then.
        std::process::Command::new("sh")
            .arg("-c")
            .arg(refresh_chain("brew upgrade webrain", upgrade_forced()))
            .spawn()?;
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    if cmd_exists("scoop") && scoop_installed() {
        println!("webrain: installed via Scoop \u{2014} running `scoop update webrain`");
        // Windows locks a running exe, so Scoop refuses to replace webrain
        // while ANY instance of this binary is up. Stop only same-path
        // siblings and WAIT for them to exit (the lock must be gone before
        // scoop touches the file); child engines (Chrome/lightpanda/obscura)
        // are never touched — they stay warm for the new binary to re-attach.
        let killed = stop_same_exe_webrain();
        if !killed.is_empty() {
            println!(
                "webrain: stopped {} running instance(s) (PID {}) \u{2014} they held the old exe",
                killed.len(),
                killed
                    .iter()
                    .take(3)
                    .map(|p| p.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        // A cached scoop bucket silently reports the old version as "latest":
        // pull the hosting bucket so `scoop update webrain` sees the newest.
        refresh_scoop_bucket();
        let line = refresh_chain("scoop update webrain", upgrade_forced());
        std::process::Command::new("cmd")
            .args(["/c", &line])
            .spawn()?;
        return Ok(());
    }
    // Read BEFORE the swap: on unix `/proc/self/exe` names the inode this process
    // was started from, and `self_update` renames that inode away — so asking
    // afterwards can answer with a path that no longer points at the new binary.
    let exe = std::env::current_exe().ok();
    self_update()?;
    refresh_sidecars(exe);
    warn_stale_running();
    Ok(())
}

/// `<manager update> && webrain install chat-ui && webrain install copilot` —
/// the side-cars the user already has, appended to the package-manager update
/// (which is spawned detached, so the chained commands must live in the same
/// shell: this process exits before the update touches the binary).
///
/// Presence-gated, not digest-gated: the page on disk still matches the OLD
/// build at this point, so only the new binary can judge it — and `install` is
/// a no-op when it does match. Only the two package-manager paths use it.
///
/// `force` has to travel inside the line, not be inherited: the update runs
/// detached in another shell, long after this process is gone.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn refresh_chain(update: &str, force: bool) -> String {
    let force = if force { " --force" } else { "" };
    let mut line = update.to_string();
    if chat_ui::installed() {
        line.push_str(&format!(" && webrain install chat-ui{force}"));
    }
    if webrain_core::install::copilot_present() {
        line.push_str(&format!(" && webrain install copilot{force}"));
    }
    line
}

/// Refresh what `self_update` just orphaned — for a raw install, where the path
/// of the running exe is stable across the swap.
///
/// This process is still the OLD build, so it cannot verify the new digests or
/// know the new Copilot pin itself. The freshly written exe can, so it is
/// spawned with a plain `install`, which is why no `--force` is needed any more:
/// `install chat-ui` refuses (and so replaces) another version's page, and
/// `install copilot` now keys on the pin instead of "a runtime exists".
fn refresh_sidecars(exe: Option<std::path::PathBuf>) {
    let Some(exe) = exe else {
        return;
    };
    let force: &[&str] = if upgrade_forced() { &["--force"] } else { &[] };
    for (present, sub) in [
        (chat_ui::installed(), "chat-ui"),
        (webrain_core::install::copilot_present(), "copilot"),
    ] {
        // Only what was already opted into: the runtime is 166 MB and the page
        // is only reachable through `chat --serve`.
        if present {
            let _ = std::process::Command::new(&exe)
                .args(["install", sub])
                .args(force)
                .status();
        }
    }
}

#[cfg(target_os = "windows")]
fn scoop_installed() -> bool {
    std::path::Path::new(&std::env::var("USERPROFILE").unwrap_or_default())
        .join("scoop/apps/webrain")
        .exists()
}

/// Stop sibling webrain processes that point at THIS exact binary, wait for
/// them to fully exit (the exe lock must be released before scoop replaces
/// it), and return the PIDs stopped. Same-path-only means a different webrain
/// install or an unrelated process named `webrain*` is left alone; child
/// engines (Chrome/lightpanda/obscura) are never touched — they stay warm for
/// the new binary to re-attach. This process exits right after (it's never a
/// sibling to kill).
#[cfg(target_os = "windows")]
fn stop_same_exe_webrain() -> Vec<u32> {
    let self_pid = std::process::id();
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    // Escape single quotes in the exe path so a path containing `'` can't
    // terminate the PowerShell string and inject arbitrary commands.
    let exe_esc = exe.replace('\'', "''");
    // Kill then Wait-Process — Stop-Process can return before full teardown,
    // and the single synchronous PowerShell call means .output() returns only
    // after the wait completes.
    let ps = format!(
        "$p = Get-Process 'webrain*' -ErrorAction SilentlyContinue | Where-Object {{ $_.Id -ne {self_pid} -and $_.Path -eq '{exe_esc}' }}; $p | ForEach-Object {{ $_.Id }}; $p | Stop-Process -Force -ErrorAction SilentlyContinue; $p | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue"
    );
    let mut killed = Vec::new();
    if let Ok(o) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
        .output()
    {
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            if let Ok(pid) = line.trim().parse::<u32>() {
                killed.push(pid);
            }
        }
    }
    killed
}

/// Find the scoop bucket that hosts webrain (`USERPROFILE/scoop/buckets/*/
/// bucket/webrain.json`) and `git pull` it, so `scoop update webrain` sees the
/// newest manifest instead of a cached one that reports the old version as
/// "latest". Best-effort — any failure is ignored (scoop update still runs).
#[cfg(target_os = "windows")]
fn refresh_scoop_bucket() {
    let buckets = std::env::var("USERPROFILE")
        .map(|u| std::path::PathBuf::from(u).join("scoop/buckets"))
        .unwrap_or_default();
    let Ok(rd) = std::fs::read_dir(&buckets) else {
        return;
    };
    for entry in rd.flatten() {
        if entry.path().join("bucket/webrain.json").exists() {
            let _ = std::process::Command::new("git")
                .arg("-C")
                .arg(entry.path())
                .arg("pull")
                .output();
            return;
        }
    }
}

/// Best-effort list of OTHER running webrain processes (self excluded).
/// On Unix this is a warning-only signal: an in-place rename doesn't disturb
/// a running server, it just leaves it on the old inode until a restart.
fn other_webrain_pids() -> Vec<u32> {
    let self_pid = std::process::id();
    let mut out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let ps = format!(
            "Get-Process 'webrain*' -ErrorAction SilentlyContinue | Where-Object {{ $_.Id -ne {self_pid} }} | Select-Object -ExpandProperty Id"
        );
        if let Ok(o) = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps])
            .output()
        {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    out.push(pid);
                }
            }
        }
    }
    #[cfg(unix)]
    {
        // pgrep -x matches the exact process name; fails silently if absent.
        if let Ok(o) = std::process::Command::new("pgrep")
            .args(["-x", "webrain"])
            .output()
        {
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    if pid != self_pid {
                        out.push(pid);
                    }
                }
            }
        }
    }
    out
}

fn warn_stale_running() {
    let pids = other_webrain_pids();
    if !pids.is_empty() {
        let head = pids
            .iter()
            .take(3)
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "webrain: {} other instance(s) running (PID {head}\u{2026}) \u{2014} they keep the old version until restarted.",
            pids.len()
        );
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn cmd_exists(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p)
            .any(|d| d.join(name).exists() || d.join(format!("{name}.exe")).exists())
    })
}

/// Fetch the release `checksums.txt` and return the expected SHA-256 (lower hex)
/// for `asset`, or `None` if the file/entry is missing on this release.
fn fetch_expected_sha256(sums_url: &str, asset: &str) -> anyhow::Result<Option<String>> {
    let out = std::process::Command::new("curl")
        .arg("-fsSL")
        .arg(sums_url)
        .output()?;
    if !out.status.success() {
        return Ok(None); // no checksums.txt published for this release
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        // sha256sum format: "<hex>  <name>"
        let mut it = line.split_whitespace();
        let (Some(sum), Some(name)) = (it.next(), it.next()) else {
            continue;
        };
        if name == asset {
            return Ok(Some(sum.to_ascii_lowercase()));
        }
    }
    Ok(None)
}

/// SHA-256 (lower hex) of a file.
fn sha256_hex(path: &std::path::Path) -> anyhow::Result<String> {
    use sha2::Digest;
    use std::io::Read;
    let mut h = sha2::Sha256::new();
    let mut f = std::fs::File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Release asset for an (os, arch, musl) triple, e.g. `webrain-linux-x86_64`.
/// One binary is published per target, so this must name exactly what
/// `scripts/install.sh` / `install.ps1` download and what `release.yml` builds
/// — three places, one name.
fn release_asset(os: &str, arch: &str, musl: bool) -> anyhow::Result<String> {
    let asset = match (os, arch) {
        ("linux", "x86_64") => "webrain-linux-x86_64".to_string(),
        ("linux", "aarch64") => "webrain-linux-aarch64".to_string(),
        ("macos", "x86_64" | "aarch64") => format!("webrain-macos-{arch}"),
        ("windows", "x86_64" | "aarch64") => format!("webrain-windows-{arch}.exe"),
        _ => anyhow::bail!(
            "no published binary for {os}/{arch} — build from source: cargo build --release"
        ),
    };
    // The static musl build is published for both Linux arches.
    match (musl, os, arch) {
        (false, ..) => Ok(asset),
        (true, "linux", "x86_64" | "aarch64") => Ok(format!("{asset}-musl")),
        (true, ..) => {
            anyhow::bail!(
                "no musl build for {os}/{arch} — build from source: cargo build --release"
            )
        }
    }
}

fn self_update() -> anyhow::Result<()> {
    let exe = std::env::current_exe()?;
    let asset = release_asset(
        std::env::consts::OS,
        std::env::consts::ARCH,
        cfg!(target_env = "musl"),
    )?;
    let asset = asset.as_str();
    // Never replace a newer build with an older release. Without this check
    // `upgrade` on a build ahead of the last tag silently DOWNGRADED it, since
    // `releases/latest` answers with whatever was tagged last.
    if !upgrade_forced() {
        if let Some(latest) = latest_release_version() {
            let current = env!("CARGO_PKG_VERSION");
            if version_cmp(current, &latest) >= std::cmp::Ordering::Equal {
                println!(
                    "webrain: already up to date ({} >= release v{latest}). Re-run with --force to reinstall anyway.",
                    current
                );
                return Ok(());
            }
            println!("webrain: {current} -> v{latest}");
        }
    }
    let url = format!("https://github.com/prokopis3/webrain/releases/latest/download/{asset}");
    let sums_url =
        "https://github.com/prokopis3/webrain/releases/latest/download/checksums.txt".to_string();
    let dir = exe
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no parent directory for current binary"))?;
    let tmp = dir.join(format!("webrain.new.{}", std::process::id()));
    println!("webrain: downloading {url}");
    let st = std::process::Command::new("curl")
        .arg("-fsSL")
        .arg("-o")
        .arg(&tmp)
        .arg(&url)
        .status()?;
    if !st.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow::anyhow!("download failed (curl exit {st})"));
    }
    // Supply-chain guard: verify the SHA-256 of the downloaded binary against
    // the release's checksums.txt BEFORE replacing the running executable.
    // Fail closed — a missing/mismatched checksum aborts the self-update.
    let expected = fetch_expected_sha256(&sums_url, asset)?;
    let actual = sha256_hex(&tmp)?;
    match expected {
        Some(e) if e.eq_ignore_ascii_case(&actual) => {}
        _ => {
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!(
                "checksum verification failed for {asset}: got {actual}, expected {expected:?} — aborting self-update"
            );
        }
    }
    #[cfg(unix)]
    {
        std::fs::rename(&tmp, &exe)?;
    }
    #[cfg(windows)]
    {
        // A running .exe can be renamed but not overwritten: move the old
        // one aside, put the new one in place, then drop the old.
        let old = dir.join("webrain.old.exe");
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&exe, &old)?;
        if std::fs::rename(&tmp, &exe).is_err() {
            let _ = std::fs::rename(&old, &exe);
            return Err(anyhow::anyhow!("could not replace webrain.exe"));
        }
        let _ = std::fs::remove_file(&old);
    }
    println!("webrain: updated to the latest release.");
    Ok(())
}

fn chrono_now() -> String {
    use std::time::SystemTime;
    let t = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", t.as_secs())
}

/// Split the tail of `webrain tool <name> …` into (json args, --url, --raw).
///
/// Pure except for `@file` reads, and separate from the arm because of the one
/// bug this had: taking the first non-flag argument as JSON picked up `--url`'s
/// value and tried to parse a URL as JSON.
fn parse_tool_argv(tail: &[String]) -> anyhow::Result<(serde_json::Value, Option<String>, bool)> {
    let mut args = json!({});
    let mut url = None;
    let mut raw = false;
    let mut i = 0;
    while i < tail.len() {
        match tail[i].as_str() {
            "--raw" => {
                raw = true;
                i += 1;
            }
            "--url" => {
                url = tail.get(i + 1).cloned();
                i += 2;
            }
            // An unknown flag is a pair too: skipping only the flag would make
            // its value the JSON argument, which is the same bug again.
            a if a.starts_with("--") => i += 2,
            a => {
                let text = match a.strip_prefix('@') {
                    Some(path) => std::fs::read_to_string(path)?,
                    None => a.to_string(),
                };
                args = serde_json::from_str(&text)
                    .map_err(|e| anyhow::anyhow!("args must be JSON (or @file.json): {e}"))?;
                i += 1;
            }
        }
    }
    Ok((args, url, raw))
}

/// A tool reply can carry megabytes of base64 (a screenshot, pixel tiles, a PDF
/// render) — dumping that at a terminal buries the answer and jams the shell.
/// Replacing it with its size keeps `webrain tool` readable; `--raw` prints the
/// real thing for a caller that redirects to a file.
fn strip_inline_images(v: &mut serde_json::Value) {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            for (k, val) in map.iter_mut() {
                if k.ends_with("_b64") {
                    let n = val.as_str().map(|s| s.len() / 4 * 3).unwrap_or(0);
                    *val = Value::String(format!("<{n} bytes of base64 - pass --raw to print it>"));
                } else {
                    strip_inline_images(val);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip_inline_images),
        _ => {}
    }
}

fn upgrade_forced() -> bool {
    std::env::args().any(|a| a == "--force")
}

/// Version of the newest published release, read off the `/releases/latest`
/// redirect (`curl` ships with every supported OS; no API token, no rate limit).
/// `None` offline or unreadable — self_update then runs exactly as before.
fn latest_release_version() -> Option<String> {
    let sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let out = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "-o",
            sink,
            "-w",
            "%{url_effective}",
            "https://github.com/prokopis3/webrain/releases/latest",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let url = String::from_utf8_lossy(&out.stdout);
    let tag = url.rsplit("/tag/").next()?.trim();
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    (!tag.is_empty() && tag.starts_with(|c: char| c.is_ascii_digit())).then(|| tag.to_string())
}

/// Numeric-triple compare — enough for `0.16.2` vs `0.15.3`. Missing parts count
/// as 0 and a pre-release suffix (`-rc1`) is ignored: the goal is "never install
/// an older release over a newer build", not full semver ordering.
fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| -> Vec<u32> {
        v.trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (
            pa.get(i).copied().unwrap_or(0),
            pb.get(i).copied().unwrap_or(0),
        );
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => {}
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

#[cfg(test)]
mod version_cmp_tests {
    use super::version_cmp;
    use std::cmp::Ordering;

    #[test]
    fn orders_numeric_triples_and_ignores_noise() {
        assert_eq!(version_cmp("0.16.2", "0.15.3"), Ordering::Greater);
        assert_eq!(version_cmp("0.16.2", "0.16.2"), Ordering::Equal);
        assert_eq!(version_cmp("v0.16.2", "0.16.2"), Ordering::Equal);
        assert_eq!(version_cmp("0.9.0", "0.10.0"), Ordering::Less);
        assert_eq!(version_cmp("1.0", "1.0.0"), Ordering::Equal);
        assert_eq!(version_cmp("0.16.2", "0.16.2-rc1"), Ordering::Equal);
    }
}

/// First free TCP port from `start` — used by `--fresh` to never collide with
/// a warm 9222 chrome.
/// Build the read-only proxy-lane plan behind `webrain proxy-lanes`.
///
/// Each lane is a distinct browser process with one proxy; `cdp_urls` therefore
/// rotates batch URLs across exits (`url[i] -> backend[i % n]`). The function is
/// pure so the CLI can be tested without spawning Chrome.
fn proxy_lanes_plan(
    proxies: &[String],
    engine: &str,
    start_port: u16,
) -> anyhow::Result<serde_json::Value> {
    if proxies.is_empty() {
        anyhow::bail!(
            "WEBRAIN_PROXIES is empty — set a comma/newline-separated list of proxy URLs first"
        );
    }
    let engine = engine.trim().to_ascii_lowercase();
    if engine != "chrome" && engine != "obscura" && engine != "lightpanda" {
        anyhow::bail!(
            "proxy-lanes supports --engine chrome|obscura|lightpanda; {engine} has no proxy launch path"
        );
    }
    let mut lanes = Vec::with_capacity(proxies.len());
    let mut cdp_urls = Vec::with_capacity(proxies.len());
    for (i, proxy) in proxies.iter().enumerate() {
        let offset = u16::try_from(i)
            .map_err(|_| anyhow::anyhow!("too many proxies for a u16 port range"))?;
        let port = start_port
            .checked_add(offset)
            .ok_or_else(|| anyhow::anyhow!("port range overflows at --start-port {start_port}"))?;
        let profile = format!("proxy-lane-{i}");
        let cdp_url = format!("http://127.0.0.1:{port}");
        let launch = if engine == "chrome" {
            format!("webrain launch scrape {profile} --port {port} --proxy {proxy}")
        } else if engine == "obscura" {
            format!("WEBRAIN_OBSCURA_PROXY={proxy} webrain obscura --port {port}")
        } else {
            format!("WEBRAIN_LIGHTPANDA_PROXY={proxy} webrain lightpanda --port {port}")
        };
        lanes.push(json!({
            "lane": i,
            "port": port,
            "profile": profile,
            "proxy": proxy,
            "cdp_url": cdp_url,
            "launch": launch,
        }));
        cdp_urls.push(cdp_url);
    }
    Ok(json!({
        "engine": engine,
        "lanes": lanes,
        "cdp_urls": cdp_urls,
        "batch": {
            "op": "eval",
            "cdp_urls": cdp_urls,
            "per_backend_concurrency": 1
        }
    }))
}

// ponytail: TCP connect probe — try opening, return true if port is listening.
async fn check_tcp(host: &str, port: u16) -> bool {
    tokio::net::TcpStream::connect((host, port)).await.is_ok()
}

/// CDP `/json/version` facts: browser name, the `webSocketDebuggerUrl` port,
/// and whether the UA reports `HeadlessChrome`. Zero deps (raw TCP + one GET).
/// ponytail: a relay (wslrelay/docker) answers /json/version but its
/// webSocketDebuggerUrl points at a DIFFERENT port — that mismatch is the relay
/// tell; headless lives in the UA string. Both catch the "9224 looks like a
/// local Chrome" trap that silently cost a login session.
struct CdpInfo {
    name: String,
    ws_port: Option<u16>,
    headless: bool,
}

async fn cdp_info(port: u16) -> CdpInfo {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut info = CdpInfo {
        name: "unknown".into(),
        ws_port: None,
        headless: false,
    };
    if let Ok(mut s) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
        let req = format!("GET /json/version HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n");
        if s.write_all(req.as_bytes()).await.is_ok() {
            let mut buf = vec![0u8; 4096];
            let n = s.read(&mut buf).await.unwrap_or(0);
            let body = String::from_utf8_lossy(&buf[..n]);
            // find \r\n\r\n separator, take JSON after it. Kept as nested
            // if-let for the same reason as webrain-core: the house reads
            // clearer nested than as a let-chain at this width.
            if let Some(pos) = body.find("\r\n\r\n") {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body[pos + 4..]) {
                    info.name = v
                        .get("Browser")
                        .and_then(|b| b.as_str())
                        .unwrap_or("unknown")
                        .to_string();
                    if let Some(ws) = v.get("webSocketDebuggerUrl").and_then(|w| w.as_str()) {
                        // ws://host:PORT/devtools/browser
                        info.ws_port = ws
                            .split(':')
                            .nth(2)
                            .and_then(|s| s.split('/').next())
                            .and_then(|s| s.parse().ok());
                    }
                    let ua = v.get("User-Agent").and_then(|u| u.as_str()).unwrap_or("");
                    info.headless = ua.contains("HeadlessChrome");
                }
            }
        }
    }
    info
}

/// Run `f` on a thread with room to breathe. Windows hands the main thread 1 MB,
/// and attaching to a target + serializing its DOM JSON overflows it — the MCP
/// server died on the first `navigate` there (issue #65). Worker threads get a
/// stack we choose.
fn big_stack<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(f)
        .map_err(|e| anyhow::anyhow!("spawn MCP thread: {e}"))?
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("MCP thread panicked")))
}

/// Can `webrain chat` start a Copilot runtime? Either this build embeds one
/// (`--features chat-bundled`) or the user supplies one via `COPILOT_CLI_PATH`.
/// A plain `chat` build carries no runtime on purpose: it is the ~35 MB default
/// instead of the ~211 MB one.
#[cfg(feature = "chat")]
fn chat_runtime() -> bool {
    copilot_sdk::HAS_BUNDLED_CLI || webrain_core::install::find_copilot().is_some()
}
#[cfg(not(feature = "chat"))]
fn chat_runtime() -> bool {
    false
}

/// `webrain doctor` — diagnose the install: version, MCP server, CDP ports,
/// engines (agent-browser-style discovery), encrypted vault.
/// Exit 0 if a browser is reachable, 2 otherwise.
fn run_doctor(rt: &tokio::runtime::Runtime) -> i32 {
    let cdp_ports = [9222u16, 9224u16, 9225u16];
    let mut any_cdp = false;
    println!("webrain doctor");
    println!("  version          {}", env!("CARGO_PKG_VERSION"));
    println!(
        "  mcp server       {}",
        if rt.block_on(async { check_tcp("127.0.0.1", 9223).await }) {
            "✅ (http://127.0.0.1:9223)".to_string()
        } else {
            "❌ not running — start it: `webrain mcp --http 9223`".into()
        }
    );
    for &port in &cdp_ports {
        let up = rt.block_on(async { check_tcp("127.0.0.1", port).await });
        if up {
            any_cdp = true;
        }
        if !up {
            println!("  cdp port {port}      ❌ (no browser)");
            continue;
        }
        let info = rt.block_on(async { cdp_info(port).await });
        let mut label = format!("✅ ({})", info.name);
        if let Some(ws) = info.ws_port
            && ws != port
        {
            label.push_str(&format!(" ⚠️ relay/tunnel (ws→:{ws})"));
        }
        if info.headless {
            label.push_str(" ⚠️ headless — cannot pass login challenges");
        }
        println!("  cdp port {port}      {label}");
    }
    let ch = webrain_core::install::find_cft_chrome();
    println!(
        "  engine chrome     {}",
        match &ch {
            Some(p) => format!("✅ {}", p.display()),
            None => "❌ — run `webrain install`".into(),
        }
    );
    println!(
        "  engine obscura    {}",
        match webrain_core::install::find_obscura() {
            Some(p) => format!("✅ {}", p.display()),
            None => "⚠️ — `webrain install --engine obscura` or Docker".into(),
        }
    );
    println!(
        "  engine lightpanda {}",
        match webrain_core::install::find_lightpanda() {
            Some(p) => format!("✅ {}{}", p.display(), lightpanda_version(&p)),
            None => "⚠️ — install the binary or set WEBRAIN_LIGHTPANDA".into(),
        }
    );
    println!(
        "  vault             {}",
        if webrain_core::vault::vault_dir().join("vault.json").exists() {
            "✅ present"
        } else {
            "⚠️ empty — `webrain vault set`"
        }
    );
    // chat: provider resolution is pure, so doctor answers it without spawning
    // anything. Both halves are reported — a key with no runtime, and a runtime
    // with no key, are different fixes.
    {
        let owned: Vec<(String, String)> = std::env::vars().collect();
        let env: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let who = match webrain_core::byok::resolve_from(&env, &Default::default()) {
            Ok(Some(p)) => match (&p.key_env, chat_runtime()) {
                (_, true) => format!(
                    "✅ {}/{} ({})",
                    p.provider_type,
                    p.model,
                    p.key_env.as_deref().unwrap_or("keyless")
                ),
                (Some(v), false) => format!(
                    "⚠️ resolved via {v} but no Copilot runtime — run `webrain install copilot` \
                     (or set COPILOT_CLI_PATH)"
                ),
                (None, false) => {
                    "⚠️ keyless endpoint but no Copilot runtime — run `webrain install copilot` \
                     (or set COPILOT_CLI_PATH)"
                        .into()
                }
            },
            Ok(None) => {
                let rows: Vec<&str> = webrain_core::byok::CHAT_PROVIDERS
                    .iter()
                    .map(|r| r.0[0])
                    .collect();
                format!("⚠️ no key — set any of {}", rows.join(", "))
            }
            Err(e) => format!("❌ {e}"),
        };
        println!("  chat              {who}");
    }
    let rec = if rt.block_on(async { check_tcp("127.0.0.1", 9222).await }) {
        "chrome (9222)"
    } else if rt.block_on(async { check_tcp("127.0.0.1", 9224).await }) {
        "obscura (9224)"
    } else if rt.block_on(async { check_tcp("127.0.0.1", 9225).await }) {
        "lightpanda (9225)"
    } else if ch.is_some() {
        "chrome — set CDP_URL or spawn an engine (`webrain lightpanda`/`webrain obscura`)"
    } else {
        "none — run `webrain install`, then start an engine"
    };
    println!("  recommend        {rec}");
    if any_cdp { 0 } else { 2 }
}

/// ` (1.0.7)` when the binary answers `--version`, else empty. The lightpanda
/// build decides what the engine can do (1.0.6 paints screenshots, 1.0.7
/// matches range media queries), so doctor has to name it — and prints nothing
/// rather than guessing when the probe fails.
/// shortcut: no timeout on the probe; a CLI that hangs on --version is a broken
/// build, and doctor runs no async runtime to race it against.
fn lightpanda_version(bin: &std::path::Path) -> String {
    let Ok(out) = std::process::Command::new(bin).arg("--version").output() else {
        return String::new();
    };
    if !out.status.success() {
        return String::new();
    }
    match String::from_utf8_lossy(&out.stdout).lines().next() {
        Some(l) if !l.trim().is_empty() => format!(" ({})", l.trim()),
        _ => String::new(),
    }
}

#[cfg(test)]
mod asset_tests {
    use super::release_asset;

    /// Pins the published asset names. If a name changes in `release.yml`, the
    /// installers and this test must change together — a self-update that names
    /// a nonexistent asset fails closed (checksum), but the message is opaque.
    #[test]
    fn release_asset_matches_published_names() {
        let ok = |os, arch, musl| release_asset(os, arch, musl).unwrap();
        assert_eq!(ok("linux", "x86_64", false), "webrain-linux-x86_64");
        assert_eq!(ok("linux", "x86_64", true), "webrain-linux-x86_64-musl");
        assert_eq!(ok("linux", "aarch64", false), "webrain-linux-aarch64");
        assert_eq!(ok("linux", "aarch64", true), "webrain-linux-aarch64-musl");
        assert_eq!(ok("macos", "aarch64", false), "webrain-macos-aarch64");
        assert_eq!(ok("macos", "x86_64", false), "webrain-macos-x86_64");
        assert_eq!(ok("windows", "x86_64", false), "webrain-windows-x86_64.exe");
        assert_eq!(
            ok("windows", "aarch64", false),
            "webrain-windows-aarch64.exe"
        );
        // Unpublished combinations must fail rather than resolve to the wrong
        // binary for the architecture they are run on.
        assert!(release_asset("macos", "x86_64", true).is_err());
        assert!(release_asset("freebsd", "x86_64", false).is_err());
    }
}

/// `webrain tool` argument split. The regression this covers: the first
/// non-flag argument was taken as the JSON, so `--url <u>` fed a URL to
/// `serde_json` and every call with `--url` and no explicit args failed with
/// "expected value at line 1 column 1".
#[cfg(test)]
mod tool_argv_tests {
    use super::{ENV, parse_tool_argv, strip_inline_images};
    use serde_json::json;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_flag_value_is_never_the_json_argument() {
        let (args, url, raw) = parse_tool_argv(&argv(&[
            "--url",
            "https://example.com/",
            r#"{"mode":"table"}"#,
            "--raw",
        ]))
        .unwrap();
        assert_eq!(url.as_deref(), Some("https://example.com/"));
        assert_eq!(args["mode"], "table");
        assert!(raw);
    }

    #[test]
    fn flags_only_leave_an_empty_object() {
        let (args, url, raw) = parse_tool_argv(&argv(&["--url", "https://x/"])).unwrap();
        assert_eq!(args, json!({}));
        assert_eq!(url.as_deref(), Some("https://x/"));
        assert!(!raw);

        let (args, url, raw) = parse_tool_argv(&[]).unwrap();
        assert_eq!(args, json!({}));
        assert!(url.is_none());
        assert!(!raw);
    }

    #[test]
    fn junk_args_are_an_error_naming_the_shape() {
        let err = parse_tool_argv(&argv(&["not-json"])).unwrap_err();
        assert!(err.to_string().contains("JSON"), "{err}");
    }

    #[test]
    fn inline_images_are_replaced_but_their_size_survives() {
        let mut reply = json!({
            "bytes": 12,
            "screenshot_b64": "AAAAAAAAAAAAAAAA",
            "nested": [{"png_b64": "AAAA"}, {"keep": 1}],
        });
        strip_inline_images(&mut reply);
        let shot = reply["screenshot_b64"].as_str().unwrap();
        assert!(shot.contains("12 bytes"), "{shot}");
        assert!(
            reply["nested"][0]["png_b64"]
                .as_str()
                .unwrap()
                .contains("3 bytes")
        );
        assert_eq!(reply["nested"][1]["keep"], 1);
        assert_eq!(reply["bytes"], 12);
    }

    /// `webrain help env` is the offline copy of `docs/reference/environment.mdx`,
    /// and the table's own comment says the two lists must stay equal. They had
    /// drifted by seven names (four advertised nowhere, three documented but
    /// undiscoverable from a terminal), so this fails instead of drifting again.
    ///
    /// A name may legitimately appear in two groups — `OPENAI_API_KEY` is a vision
    /// hop and a chat row, with a different hint in each — so repeats are allowed
    /// here; only coverage is enforced.
    #[test]
    fn every_env_var_the_terminal_advertises_is_documented() {
        const DOC: &str = include_str!("../../docs/reference/environment.mdx");
        let mut missing = Vec::new();
        for (_, vars) in ENV {
            for (names, _) in *vars {
                for raw in names.split('/') {
                    // "WEBRAIN_HTTP_CACHE=0" and the abbreviated "_MODEL" in a
                    // combined row are not names of their own.
                    let name = raw.trim().split('=').next().unwrap_or("").trim();
                    if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
                        continue;
                    }
                    if !DOC.contains(name) {
                        missing.push(name.to_string());
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "help env and docs/reference/environment.mdx disagree: {missing:?}"
        );
    }
}
