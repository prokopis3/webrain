// webrain-mcp: Model Context Protocol server for AI model browser automation.
//
// 19 tools. The authoritative list is `tools::list_tools()`; the agent-facing map
// is `tools::AGENT_GUIDE`. This header used to enumerate every tool and drifted two
// rewrites behind both — one line pointing at the source of truth instead.
//
// webrain_navigate returns {url,title,text,elements}; elements are index-only.
// Precise selectors come from observe(what=a11y). No HTML→Markdown converter: text
// via navigate, layout via observe(what=pixel).
//
// ponytail: one shared handle_rpc for stdio AND HTTP; HTTP gives per-connection
// session isolation (lightpanda Mcp-Session-Id pattern, one backend per conn).

// See webrain-core/src/lib.rs: nested ifs deliberate, let-chains available at
// MSRV 1.88 but collapsing the sites is a separate cleanup.
#![allow(clippy::collapsible_if)]
// `list_tools` is one nested `json!` map for the whole surface; adding a few
// input-schema fields pushes the default macro recursion limit over the edge.
#![recursion_limit = "256"]

mod tools;

/// Names of every tool this build exposes. `webrain skills` uses it to warn when
/// an installed skill names a tool that no longer exists — a skill naming a
/// removed tool reads correct and sends every agent to a 404.
pub fn tool_names() -> Vec<String> {
    tools::list_tools()
        .iter()
        .filter_map(|t| t.get("name")?.as_str().map(str::to_string))
        .collect()
}

/// The MCP dispatcher, for a caller that is not a transport: `webrain tool`
/// reuses it so the CLI surface cannot drift from the MCP one.
pub use tools::{
    batch_http_from_args, browserless_tool, call_tool, crawl_without_browser, fetch_http_from_args,
    is_known_tool, missing_required, normalize_name, search_from_args, serp_from_args,
    tool_examples, tool_help, watch_from_args,
};

/// `(name, hint)` per tool, for a menu that has to fit on one row. The hint is
/// the first sentence of the description — `webrain_pdf` and `webrain_vision`
/// read alike as names and nothing alike as sentences. A first sentence too
/// short to say anything ("PDF work.") is not a hint, so the cut skips it.
pub fn tool_briefs() -> Vec<(String, String)> {
    tools::list_tools()
        .iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?;
            let d = t.get("description").and_then(|v| v.as_str()).unwrap_or("");
            let cut = d
                .find(". ")
                .map(|i| i + 1)
                .filter(|&i| i >= 40)
                .unwrap_or(d.len());
            Some((name.to_string(), d[..cut].chars().take(96).collect()))
        })
        .collect()
}

/// The text of one installed skill, for `@name` mention expansion and for the
/// composer's skill hints. `None` when this binary cannot find that skill.
pub fn skill_text(name: &str) -> Option<String> {
    tools::skill_text(name)
}

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::sync::Arc;
use webrain_core::backends::cdp::CdpBackend;
use webrain_core::browser::BrowserBackend;

/// Serialize SERP browser launch across HTTP sessions in this process: two
/// agents cold-starting at once must attach the second connection to the first
/// Chrome instead of racing two launches onto the same profile/port.
static SERP_LAUNCH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Compact error envelope for no-browser tool short-circuits.
/// Current-origin localStorage dump (agent-browser --state borrow).
const SAVE_LS_JS: &str = r#"(() => { const o = {}; for (let i=0;i<localStorage.length;i++){ const k=localStorage.key(i); o[k]=localStorage.getItem(k); } return o; })()"#;

/// Build JS to restore a saved localStorage object on the current origin.
fn restore_ls_js(ls: &Value) -> String {
    let obj = serde_json::to_string(ls).unwrap_or_else(|_| "{}".into());
    format!(
        r#"(() => {{ let n = 0; for (const [k,v] of Object.entries({obj})) {{ try {{ localStorage.setItem(k,v); n++; }} catch(e) {{}} }} return n; }})()"#
    )
}

fn tool_error(id: Option<Value>, msg: &str) -> Value {
    let text = serde_json::to_string(&json!({ "status": "error", "message": msg }))
        .unwrap_or_else(|_| "{}".into());
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {"content": [{"type": "text", "text": text}], "isError": true}
    })
}

fn tool_result(id: Option<Value>, result: Value) -> Value {
    let is_err = result.get("status").and_then(|v| v.as_str()) == Some("error");
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
            "isError": is_err
        }
    })
}

/// MCP SERP browser pre-flight: `(browser_required, needs_browser)`.
///
/// `browser_required` is true when some requested engine cannot answer over
/// plain HTTP at all (so a failed launch must error). `needs_browser` is the
/// launch/attach decision and always false for `http: true`, the hard opt-out;
/// `bing` is only browser-required when the caller explicitly opts in.
fn serp_browser_preflight(
    engine: &str,
    set_engines: &[String],
    http_only: bool,
    wants_browser: bool,
) -> (bool, bool) {
    let set_empty = set_engines.is_empty();
    let browser_required = (set_empty
        && (engine == "all" || webrain_core::serp::engine_needs_browser(engine)))
        || webrain_core::serp::engine_set_needs_browser(set_engines);
    let needs_browser =
        !http_only && (browser_required || (set_empty && engine == "bing" && wants_browser));
    (browser_required, needs_browser)
}

/// Shared-instance mode. A container serving many anonymous users must not offer
/// tools that write PROCESS-GLOBAL state: the credential vault and browser
/// profiles are per-process, not per-session, so one caller's login would hand
/// the next caller a working profile. This is the shared-instance boundary.
///
/// `WEBRAIN_NO_STATE=1|on|true|yes` refuses them. Off by default, so local and
/// stdio users keep full behaviour.
pub fn no_state() -> bool {
    match std::env::var("WEBRAIN_NO_STATE") {
        Ok(v) => matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "on" | "true" | "yes"
        ),
        Err(_) => false,
    }
}

/// Names that read or write state a shared instance must not expose: the vault,
/// the browser profiles, and everything session-scoped.
///
/// `webrain_session` is listed as the UMBRELLA, not merely as its folded
/// executors. It folds into eight of them — open, close, list, cookies,
/// setcookies, save_state, restore_state, close_launch — and an earlier version
/// of this list named only `profiles` and `login`, so the other six were served
/// on a shared worker: one tenant could enumerate another tenant's sessions and
/// read or write its cookies and auth state. Verified against a running worker by
/// the deepscrape integration, which then had to rebuild the boundary in front of
/// webrain (`functions/src/domain/webrain-tools.domain.ts`) because this guard
/// did not hold.
///
/// Matching the umbrella rather than enumerating the eight is deliberate: it
/// fails closed. A ninth `webrain_session` op is guarded the day it ships, whereas
/// a longer literal list would silently not be.
const STATEFUL_TOOLS: &[&str] = &[
    "webrain_session",
    "webrain_profiles",
    "webrain_launch",
    "webrain_login",
    // Composed/raw escape hatches can reach any state executor inside one call;
    // a shared instance must refuse them rather than inspect their steps.
    "webrain_exec",
    "webrain_cdp",
    // The state executors spelled directly. Going through the umbrella is
    // covered above, but a raw MCP client (or `webrain tool`) can name the
    // folded executor, and `save_state`/`restore_state` have no arm in
    // `tools::family_of`, so the family check below cannot see them.
    "webrain_save_state",
    "webrain_restore_state",
    "webrain_close_launch",
];

fn is_stateful(tool: &str) -> bool {
    // The family check is the fail-closed half: a session executor added to
    // `family_of` is guarded the day it ships, even if nobody spells it here.
    let tool = tools::normalize_name(tool);
    STATEFUL_TOOLS.contains(&tool.as_str()) || tools::family_of(&tool) == Some("session")
}

/// Length-independent byte comparison. A plain `==` on a secret short-circuits at
/// the first differing byte, which leaks the shared prefix through response
/// timing; this touches every byte regardless.
fn token_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Pulls the credential out of an `Authorization` header value. Only the scheme
/// is case-folded (RFC 7235); the token itself is opaque and must stay
/// byte-exact, so the value is never lowercased on the way in.
fn bearer_token(authorization: &str) -> Option<&str> {
    authorization
        .split_once(' ')
        .and_then(|(scheme, tok)| scheme.eq_ignore_ascii_case("bearer").then_some(tok.trim()))
}

/// Optional shared-secret gate for the HTTP transport. `expected` is the RAW
/// `WEBRAIN_HTTP_TOKEN` value — unset, empty or whitespace-only means "no token
/// configured", which has to stay a no-op or every loopback/stdio user needs
/// configuration they never needed.
///
/// Takes the expected token as a parameter instead of reading the env itself:
/// `std::env::set_var` races across threads and the test harness is one process,
/// so an env-reading gate could only be tested by serialising the whole binary.
/// The call site does the env read and passes the result here.
///
/// ponytail: a shared secret is the whole of the auth here — no rotation, no
/// per-caller identity, no replay window. That is adequate for a worker behind
/// a caller that owns the tier allowlist; the upgrade path is real tenancy
/// (mTLS / signed requests) if this port is ever exposed without that caller.
fn bearer_allows(expected: Option<&str>, authorization: Option<&str>) -> bool {
    let Some(expected) = expected.map(str::trim).filter(|t| !t.is_empty()) else {
        return true;
    };
    authorization
        .and_then(bearer_token)
        .is_some_and(|presented| token_eq(presented.as_bytes(), expected.as_bytes()))
}

/// Most tabs a single caller may fan out to on a shared instance. Without a cap
/// one tenant can request a thousand tabs and starve every other tenant on the
/// box. Only enforced under `WEBRAIN_NO_STATE` — a local user owns the machine.
const MAX_SHARED_CONCURRENCY: usize = 6;

/// Tool calls served and how many came back `status: "error"`, for
/// `webrain_stats`. Two atomics and no framework: an operator asks "is this
/// instance healthy", not "graph my latency". Traces and histograms are a
/// separate, later step.
pub(crate) static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub(crate) static CALL_ERRORS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Calls that a read-only retry rescued after the browser socket died. Without
/// this the recovery is invisible: the caller cannot tell a clean run from one
/// that only looked clean because we re-dialled.
pub(crate) static RETRIES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Tab budget for THIS box. Memory comes first because the browser is what
/// costs: ~56 MB per tab measured, and 32 tabs on a
/// 32 GB machine reached 1.8 GB while 16 tabs with the same throughput used 1.0
/// GB. Cores then bound the top (two per logical core absorbs network wait, not
/// render work), and `WEBRAIN_MAX_TABS` overrides both for boxes that must stay
/// small or deliberately over-subscribe.
/// Tab budget for an op that costs `cost_mult` tab-equivalents of memory. A
/// screenshot / tile / pdf row holds a full-frame bitmap, so the same box buys
/// fewer of them than text rows. `WEBRAIN_MAX_TABS` still wins: an explicit
/// number from the operator is a decision, not an estimate.
pub(crate) fn tab_budget_for(cost_mult: usize) -> usize {
    if let Ok(v) = std::env::var("WEBRAIN_MAX_TABS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            if n > 0 {
                return n;
            }
        }
    }
    let by_core = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .saturating_mul(2)
        .max(1);
    match webrain_core::backends::cdp::memory_tab_budget(cost_mult.max(1) as u64) {
        0 => by_core,
        by_mem => by_core.min(by_mem).max(1),
    }
}

pub fn clamp_concurrency(n: usize) -> usize {
    clamp_concurrency_for(n, 1)
}

/// `clamp_concurrency` with the op's per-tab cost applied — the batch arm calls
/// this so a screenshot batch is bounded by what its bitmaps really cost.
pub fn clamp_concurrency_for(n: usize, cost_mult: usize) -> usize {
    let n = n.max(1).min(tab_budget_for(cost_mult));
    if no_state() {
        n.min(MAX_SHARED_CONCURRENCY)
    } else {
        n
    }
}

/// The endpoint the stdio transport is pointed at, so `webrain_session(op=list)`
/// can name it. stdio has exactly one connection and no session map, and
/// `CdpBackend` keeps its URL to itself, so the target is remembered here.
static STDIO_TARGET: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Shared JSON-RPC dispatch: stdio and HTTP both route through here.
/// The span names the tool, so `RUST_LOG=debug` shows which call spent the time
/// — the latency histogram says WHICH CDP command is slow, this says for whom.
#[tracing::instrument(
    skip_all,
    fields(tool = %msg.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or(""))
)]
async fn handle_rpc(msg: Value, backend: &mut Option<CdpBackend>, cdp_url: Option<&str>) -> Value {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");

    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {
                    "name": "webrain-mcp",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
        "tools/list" => {
            let tools = tools::list_tools();
            json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools}})
        }
        "tools/call" => handle_tools_call(&msg, backend, cdp_url).await,
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("Unknown method: {method}")}
        }),
    }
}

/// The `tools/call` path: the one method that connects a browser, folds the surface,
/// applies the no-state guard and reports token cost. Split out of `handle_rpc` so the
/// protocol methods above read as protocol and this reads as tool execution.
async fn handle_tools_call(
    msg: &Value,
    backend: &mut Option<CdpBackend>,
    cdp_url: Option<&str>,
) -> Value {
    let id = msg.get("id").cloned();
    let params = msg.get("params").cloned().unwrap_or_default();
    // Kept separately: the guard below must see the umbrella the caller
    // spelled (`session`), not only what it folded into.
    //
    // `list_tools()` advertises bare names (`navigate`, `batch`, …); the
    // internal executors spell them `webrain_navigate`. Normalise once so every
    // check below sees one spelling, and the old prefixed name still works.
    let requested = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let requested = tools::normalize_name(requested);
    let requested = requested.as_str();
    let mut arguments = params.get("arguments").cloned().unwrap_or(json!({}));
    // Fold the consolidated intent-based surface (webrain_observe{what},
    // webrain_interact{action}, webrain_session{op}, …) into the legacy
    // executor name up front, so the no-browser short-circuits below
    // (keyed on legacy names) and call_tool dispatch see the executor.
    let tool_name: String = tools::map_surface(requested, &arguments)
        .map(|(n, a)| {
            arguments = a;
            n.to_string()
        })
        .unwrap_or_else(|| requested.to_string());

    // Shared-instance guard. Checks the folded executor AND the umbrella the
    // caller actually used, because folding is lossy in the direction that
    // matters: `webrain_session(op=list)` becomes `webrain_list_sessions`,
    // a name no list of stateful executors would contain.
    if no_state() && (is_stateful(&tool_name) || is_stateful(requested)) {
        return tool_error(
            id,
            &format!("{tool_name} is disabled on this instance: WEBRAIN_NO_STATE is set"),
        );
    }

    // No-browser tools: serve without a CDP backend, so they work
    // on a fresh install before any browser is up (any-LLM portability).
    if tool_name == "webrain_guide" {
        // One implementation, both transports: the topic/skills logic lives
        // in tools::guide_from_args, so stdio and HTTP can never diverge.
        let out = tools::guide_from_args(&arguments);
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&out).unwrap_or_else(|_| "{}".into())}],
                "isError": false
            }
        });
    }
    // No-browser, no-page tool: the machine's own /proc. Registered beside
    // `webrain_guide` because both answer before a CDP backend exists — which
    // is exactly when "why is this box unresponsive" gets asked.
    if tool_name == "webrain_stats" {
        return tool_result(id, tools::stats_value());
    }
    // ponytail: fetch_http uses ureq (no browser), so skip CDP connect too.
    if tool_name == "webrain_fetch_http" {
        // ureq is blocking — run off the executor so a slow fetch can't
        // stall other sessions. The work itself lives in
        // `tools::fetch_http_from_args` so this layer and the dispatcher
        // cannot drift (this short-circuit used to drop `base_selector`).
        let args = arguments.clone();
        let result = tokio::task::spawn_blocking(move || crate::tools::fetch_http_from_args(&args))
            .await
            .unwrap_or_else(
                |e| json!({"status": "error", "message": format!("fetch task failed: {e}")}),
            );
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }
    // ponytail: download_files uses ureq (no browser), so skip CDP connect too.
    if tool_name == "webrain_download" {
        let urls: Vec<String> = arguments
            .get("urls")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if urls.is_empty() {
            return json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "content": [{"type": "text", "text": serde_json::to_string(&json!({"status": "error", "message": "urls required"})).unwrap_or_else(|_| "{}".into())}],
                    "isError": true
                }
            });
        }
        let dir = arguments
            .get("dir")
            .and_then(|v| v.as_str())
            .unwrap_or("downloads")
            .to_string();
        // ponytail: honor engine — ytdlp shells out to the installed binary.
        // (This short-circuit used to ALWAYS force the HTTP path, silently
        // ignoring engine:"ytdlp", so the advertised ytdlp engine was dead.)
        // http keeps the no-browser streaming path.
        let result = if arguments.get("engine").and_then(|v| v.as_str()) == Some("ytdlp") {
            let audio_only = arguments
                .get("audio_only")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let format = arguments
                .get("format")
                .and_then(|v| v.as_str())
                .map(String::from);
            let extra: Vec<String> = arguments
                .get("args")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let proxy = arguments
                .get("proxy")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(webrain_core::proxy::next_proxy);
            webrain_core::engines::download_ytdlp(
                &urls,
                &dir,
                audio_only,
                format.as_deref(),
                &extra,
                proxy.as_deref(),
            )
        } else {
            // `filter_extension` narrows the list BEFORE any request. This
            // short-circuit returns first, so without it here the caller's
            // exclusion was silently ignored while the dispatcher honoured
            // it -- the same "advertised but dead" shape as engine:ytdlp had.
            let mut urls = urls;
            if let Some(ext) = arguments
                .get("filter_extension")
                .and_then(|v| v.as_str())
                .map(|s| s.trim_start_matches('.').to_lowercase())
                .filter(|e| !e.is_empty())
            {
                urls.retain(|u| {
                    let path = u.split('?').next().unwrap_or(u);
                    path.to_lowercase().ends_with(&format!(".{ext}"))
                });
                if urls.is_empty() {
                    return json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "content": [{"type": "text", "text": serde_json::to_string(&json!({"status": "error", "message": format!("no URLs match extension '.{ext}'")})).unwrap_or_else(|_| "{}".into())}],
                            "isError": true
                        }
                    });
                }
            }
            let proxy = arguments
                .get("proxy")
                .and_then(|v| v.as_str())
                .map(String::from)
                .or_else(webrain_core::proxy::next_proxy);
            let results = webrain_core::engines::download_files(&urls, &dir, proxy.as_deref());
            json!({"status": "ok", "count": results.len(), "results": results})
        };
        let is_err = result.get("status").and_then(|v| v.as_str()) == Some("error");
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": is_err
            }
        });
    }
    // ponytail: webrain_watch shells out to yt-dlp/ffmpeg/ffprobe (no
    // browser), so skip CDP connect too — same shared helper as the tool
    // dispatch (tools::watch_from_args), one implementation, two callers.
    // It can run for minutes, so keep it OFF the executor.
    if tool_name == "webrain_watch" {
        let args = arguments.clone();
        let result =
            match tokio::task::spawn_blocking(move || crate::tools::watch_from_args(&args)).await {
                Ok(v) => v,
                Err(e) => {
                    json!({"status": "error", "message": format!("watch task failed: {e}")})
                }
            };
        let is_err = result.get("status").and_then(|v| v.as_str()) == Some("error");
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": is_err
            }
        });
    }
    // ponytail: webrain_search uses ureq (no browser), so skip CDP connect too.
    if tool_name == "webrain_search" {
        let result = crate::tools::search_from_args(&arguments).await;
        return tool_result(id, result);
    }
    // `webrain_batch` op=scrape|read is pure HTTP and has no need for a CDP
    // connection; serve it before the browser attach. Browser ops still fall
    // through to the normal attached-batch path below.
    if tool_name == "webrain_batch" {
        if let Some(result) = crate::tools::batch_http_from_args(&arguments).await {
            return tool_result(id, result);
        }
    }
    // ponytail: serp HTTP engines (duckduckgo/bing/auto) use ureq — no
    // browser, so skip CDP connect too. `google`/`brave` are JS-gated →
    // they need a connected CDP engine (Chrome/obscura/lightpanda) and
    // fall through to the backend connect + call_tool dispatch below.
    // `auto` is HTTP-only by default, but joins google/brave when a
    // backend is already attached (passed through below).
    let mut serp_no_stealth = false;
    if tool_name == "webrain_serp" {
        let engine = arguments
            .get("engine")
            .and_then(|v| v.as_str())
            .unwrap_or("duckduckgo")
            .trim()
            .to_ascii_lowercase();
        // Only google|brave REQUIRE a browser (JS-gated → they parse to
        // zero without one). bing CAN drive one for deeper paging, but the
        // browserless path is the DEFAULT: measured 2026-10-10, `limit=50`
        // returned 11 results for duckduckgo and 10 for bing without a
        // browser, so a caller who wants depth opts IN with
        // `browser: true` rather than paying for an auto-launched Chrome by default.
        // Absent/unparseable `browser` means false — the cheap path.
        let wants_browser = arguments
            .get("browser")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let http_only = arguments
            .get("http")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        // brave stops being browser-only once BRAVE_API_KEY is set (its
        // keyed API needs no CDP engine).
        // `engines: [...]` (the parallel set) needs the same launch decision:
        // google in the list is as browser-bound as `engine: "google"`.
        let raw_set_engines: Vec<String> = arguments
            .get("engines")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase()))
                    .collect::<Vec<String>>()
            })
            .unwrap_or_default();
        let set_engines = webrain_core::serp::normalize_engine_set(&raw_set_engines);
        let set_empty = set_engines.is_empty();
        // Engines that cannot answer over plain HTTP (Google, unkeyed Brave,
        // `all`, or a set containing either) need a browser even before the
        // first attempt. `http: true` is the hard opt-out: never attach or
        // launch for it, and let the core report browser engines as skipped.
        let (browser_required, needs_browser) =
            serp_browser_preflight(&engine, &set_engines, http_only, wants_browser);
        let google_needs_no_stealth = (set_empty && (engine == "google" || engine == "all"))
            || set_engines.iter().any(|e| e == "google");
        if !needs_browser {
            // `auto` also runs HTTP-only, but when a backend is already
            // attached it joins google/brave into the merge (the core's
            // browser-join path) — pass it through and mark it trusted
            // (no stealth injection for the google render).
            let backend_ref = if engine == "auto" && !http_only {
                backend.as_ref()
            } else {
                None
            };
            if let Some(b) = backend_ref {
                b.set_no_stealth(true);
            }
            // yandex/baidu: the first attempt must NOT consume the fallback, or
            // `fallback_chain` quietly answers from duckduckgo (measured: a
            // `engine=yandex` call came back `source: duckduckgo` in 1.4 s, so the
            // browser retry below never fired). Force `fallback: false` for THIS
            // attempt only; the browser retry re-reads the caller's own arguments.
            let mut first_args = arguments.clone();
            if !http_only && webrain_core::serp::engine_has_captcha_wall(&engine) {
                if let Some(o) = first_args.as_object_mut() {
                    o.insert("fallback".into(), serde_json::json!(false));
                }
            }
            let result = crate::tools::serp_from_args(&first_args, backend_ref).await;
            // Scoped no-stealth: clear the flag after the serp call so a
            // later navigate/batch/scrape in this session isn't silently
            // run without stealth_js (the google/auto serp arms set it).
            if let Some(b) = backend_ref {
                b.set_no_stealth(false);
            }
            let is_err = result.get("status").and_then(|v| v.as_str()) == Some("error");
            // yandex/baidu are HTTP-first — but on a flagged IP their SERP is a
            // JS wall (SmartCaptcha / "security verification") that only a real
            // browser can clear, and they used to be reported `skipped` with a
            // browser sitting right there. Cheap attempt first, then fall through
            // to the browser path below, exactly like google.
            let empty = result
                .get("results")
                .and_then(|v| v.as_array())
                .map(|a| a.is_empty())
                .unwrap_or(true);
            // A set `["yandex", …]` is the same story one level up: the core
            // retries a walled engine in a tab, but it needs a backend to do it,
            // so without one the whole set must fall through to the launch/attach
            // path rather than report the engine skipped.
            let walled_in_set = set_engines
                .iter()
                .any(|e| webrain_core::serp::engine_has_captcha_wall(e))
                && result
                    .get("skipped")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter().filter_map(|x| x.as_str()).any(|s| {
                            set_engines.iter().any(|e| {
                                webrain_core::serp::engine_has_captcha_wall(e)
                                    && (s == e || s.starts_with(&format!("{e} (")))
                            })
                        })
                    })
                    .unwrap_or(false);
            let needs_wall_retry = !http_only
                && ((webrain_core::serp::engine_has_captcha_wall(&engine) && (is_err || empty))
                    || walled_in_set);
            if !needs_wall_retry {
                return json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                        "isError": is_err
                    }
                });
            }
            tracing::debug!(
                engine,
                "HTTP SERP was empty or refused; retrying in a browser"
            );
        }
        // google|brave → normal-Chrome flow (mirrors the CLI). google
        // disables the stealth_js injection on ITS backend
        // (trusted-commands-only) — per-backend, not a process-global
        // set_var (that's an edition-2024 data race from a concurrent
        // handler and leaks to every session). Then ensure a backend:
        // attach to CDP_URL/9222 if one is up, else launch normal Chrome
        // (warm session kept alive between calls).
        if backend.is_none() {
            let _launch_guard = SERP_LAUNCH_LOCK.lock().await;
            let env_url = std::env::var("CDP_URL")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let target_url = cdp_url
                .map(str::to_string)
                .or_else(|| env_url.clone())
                .unwrap_or_else(|| "http://127.0.0.1:9222".to_string());
            let res = CdpBackend::connect_with_url(&target_url).await;
            match res {
                Ok(b) => *backend = Some(b),
                Err(connect_err) => {
                    // Launch on the port the CALLER's endpoint is on.
                    // Hardcoding 9222 made every routed session that points
                    // anywhere else die with "port 9222 already has a CDP
                    // endpoint" — a Chrome the caller never asked for,
                    // squatting a port they never named.
                    let explicit = cdp_url.is_some() || env_url.is_some();
                    let port = match parse_loopback_port(&target_url) {
                        Some(p) => p,
                        None => {
                            return tool_error(
                                id,
                                &format!(
                                    "cannot connect to {target_url}; not auto-launching Chrome for a non-loopback endpoint"
                                ),
                            );
                        }
                    };
                    let port = if !explicit
                        && port == 9222
                        && std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
                    {
                        webrain_core::launch::pick_free_port(9230)
                    } else {
                        port
                    };
                    if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                        return tool_error(
                            id,
                            &format!(
                                "cannot connect to {target_url}: {connect_err}; port {port} is already in use"
                            ),
                        );
                    }
                    let base = if engine == "google"
                        || engine == "all"
                        || set_engines.iter().any(|e| e == "google")
                    {
                        "google"
                    } else if engine == "bing" {
                        "bing"
                    } else if engine == "yandex" || set_engines.iter().any(|e| e == "yandex") {
                        "yandex"
                    } else if engine == "baidu" || set_engines.iter().any(|e| e == "baidu") {
                        "baidu"
                    } else {
                        "brave"
                    };
                    // Chrome hands a second launch off to whichever
                    // instance already owns the user-data-dir and exits 0,
                    // so a non-default endpoint reusing the default
                    // profile would get a Chrome that never opens CDP on
                    // `port`. One profile per endpoint; 9222 keeps the
                    // existing dir so warm sessions stay warm.
                    let prof = if port == 9222 {
                        base.to_string()
                    } else {
                        format!("{base}-{port}")
                    };
                    let proxy = arguments
                        .get("proxy")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    match webrain_core::launch::launch_chrome(
                        "serp",
                        &prof,
                        port,
                        true,
                        proxy.as_deref(),
                    ) {
                        Ok(l) => {
                            let url = l.cdp_url.clone();
                            match CdpBackend::connect_with_url(&url).await {
                                Ok(b) => {
                                    // Attach succeeded — keep the browser alive
                                    // between calls (warm session). Only forget
                                    // AFTER attach, so a failed attach drops the
                                    // guard and the launched Chrome is killed
                                    // (no orphan process).
                                    std::mem::forget(l);
                                    *backend = Some(b);
                                }
                                Err(e) => {
                                    return tool_error(
                                        id,
                                        &format!("launched Chrome at {url} but attach failed: {e}"),
                                    );
                                }
                            }
                        }
                        // No Chrome: run the shared no-browser path HERE for
                        // engines that have a working HTTP fallback (or the
                        // single-engine brave HTTP chain). Google and a set
                        // whose browser-bound engines cannot answer without a
                        // page still error below.
                        Err(e) if !browser_required || (set_empty && engine == "brave") => {
                            tracing::debug!(
                                "no Chrome for {engine} browser path ({e}); running pure HTTP"
                            );
                            let result = crate::tools::serp_from_args(&arguments, None).await;
                            let is_err =
                                result.get("status").and_then(|v| v.as_str()) == Some("error");
                            return json!({
                                "jsonrpc": "2.0", "id": id,
                                "result": {
                                    "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                                    "isError": is_err
                                }
                            });
                        }
                        Err(e) => {
                            return tool_error(
                                id,
                                &format!(
                                    "cannot connect to a browser and Chrome launch failed: {e}. Set CDP_URL or start Chrome with --remote-debugging-port=9222."
                                ),
                            );
                        }
                    }
                }
            }
        }
        // Stealth-off is per-backend: mark the resolved backend so
        // attach_and_init skips the anti-bot injection for this session.
        if google_needs_no_stealth {
            if let Some(b) = backend.as_ref() {
                b.set_no_stealth(true);
                serp_no_stealth = true;
            }
        }
        // google|brave → continue to the shared backend connect + call_tool
        // (webrain_serp dispatches to serp_from_args with the backend).
    }
    // PDF extract/render/images need no browser. Serve them through the same
    // `browserless_tool` -> `pdf_surface` path as the CLI, so fields such as
    // `ocr_needed` and render options stay identical on both transports.
    if matches!(
        tool_name.as_str(),
        "webrain_pdf" | "webrain_pdf_render" | "webrain_pdf_images" | "webrain_pdf_extract"
    ) {
        if let Some(result) = tools::browserless_tool(&tool_name, &arguments).await {
            return tool_result(id, result);
        }
    }
    // A PDF batch needs no browser. `op:"pdf"` is the same engine as
    // webrain_pdf_extract (fetch → pure-Rust parse), so serve it BEFORE
    // the CDP connect. Routing it through batch_map instead drives a tab
    // that renders the PDF in Chrome's viewer plugin — no DOM, so the
    // result was an empty page that read like a failed scrape.
    if tool_name == "webrain_batch" && arguments.get("op").and_then(|v| v.as_str()) == Some("pdf") {
        let targets: Vec<String> = arguments
            .get("urls")
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if targets.is_empty() {
            return tool_error(id, "urls required (op=pdf)");
        }
        let results =
            tokio::task::spawn_blocking(move || webrain_core::engines::pdf_extract_batch(&targets))
                .await
                .unwrap_or_default();
        let result = json!({"status": "ok", "count": results.len(), "results": results});
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": false
            }
        });
    }
    // ponytail: vault listing needs no browser — serve without a CDP backend.
    if tool_name == "webrain_profiles" {
        let result = match tokio::task::spawn_blocking(webrain_core::vault::list).await {
            Ok(Ok(profiles)) => {
                json!({"status": "ok", "count": profiles.len(), "profiles": profiles})
            }
            Ok(Err(e)) => json!({"status": "error", "message": e.to_string()}),
            Err(e) => {
                json!({"status": "error", "message": format!("vault list task failed: {e}")})
            }
        };
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }

    // ponytail: launch/login manage their own Chrome + backend — serve
    // without the session backend (the launched Chrome lives in a registry).
    if tool_name == "webrain_launch" {
        let service = arguments
            .get("service")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let profile = arguments
            .get("profile")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if service.is_empty() || profile.is_empty() {
            return tool_error(id, "service and profile required");
        }
        let url = arguments
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("https://accounts.google.com")
            .to_string();
        let headless = arguments
            .get("headless")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let port: u16 = arguments
            .get("port")
            .and_then(|v| v.as_u64())
            // u16::try_from rejects >65535 instead of silently truncating
            // (e.g. 70000 → 4464) to an unintended local port.
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(9222);
        // A launch-time exit: baked into `--proxy-server`, so every
        // browser tool on this CDP endpoint inherits it. This is the
        // only place a browser-path proxy can take effect.
        let proxy = arguments
            .get("proxy")
            .and_then(|v| v.as_str())
            .map(String::from);
        let result = match webrain_core::launch::launch_chrome(
            service,
            profile,
            port,
            !headless,
            proxy.as_deref(),
        ) {
            Ok(l) => {
                let cdp_url = l.cdp_url.clone();
                let profile_dir = l.profile_dir.clone();
                tools::store_launched(&format!("{service}:{profile}"), l);
                // prime: attach applies stealth, navigate opens the login page
                let prime = async {
                    let b = CdpBackend::connect_with_url(&cdp_url).await?;
                    b.navigate(&url).await?;
                    Ok::<_, anyhow::Error>(())
                }
                .await;
                match prime {
                    Ok(_) => {
                        json!({"status": "ok", "cdp_url": cdp_url, "profile_dir": profile_dir.display().to_string(), "opened": url})
                    }
                    Err(e) => {
                        json!({"status": "ok", "cdp_url": cdp_url, "profile_dir": profile_dir.display().to_string(), "warning": format!("launched but attach failed: {e}")})
                    }
                }
            }
            Err(e) => json!({"status": "error", "message": e.to_string()}),
        };
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_default()}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }
    if tool_name == "webrain_login" {
        let service = arguments
            .get("service")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let profile = arguments
            .get("profile")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if service.is_empty() || profile.is_empty() {
            return tool_error(id, "service and profile required");
        }
        let url = arguments
            .get("url")
            .and_then(|v| v.as_str())
            .map(String::from);
        let port: u16 = arguments
            .get("port")
            .and_then(|v| v.as_u64())
            // u16::try_from rejects >65535 instead of silently truncating.
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(9222);
        // Creds: vault first (in-process decrypt), else env — never argv/logs.
        let (user, pass, totp) = match webrain_core::vault::get(service, profile) {
            Ok(c) => (c.username, c.password, c.totp),
            Err(_) => (
                std::env::var("WEBRAIN_USER").unwrap_or_default(),
                std::env::var("WEBRAIN_PASS").unwrap_or_default(),
                None,
            ),
        };
        if user.is_empty() || pass.is_empty() {
            return tool_error(
                id,
                "no credentials for this profile — run `webrain vault set <service> <profile>`",
            );
        }
        // A caller-supplied `cdp_url` logs in in THEIR browser. See
        // `vault_cdp_target` for the tenant caveat on the state file.
        let cdp = vault_cdp_target(&arguments, port);
        let result = match CdpBackend::connect_with_url(&cdp).await {
            Ok(b) => match webrain_core::login::run_login(
                &b,
                &user,
                &pass,
                totp.as_deref(),
                url.as_deref(),
            )
            .await
            {
                Ok(r) => json!({"status": "ok", "result": r}),
                Err(e) => json!({"status": "error", "message": e.to_string()}),
            },
            Err(e) => {
                json!({"status": "error", "message": format!("cannot connect to {cdp}: {e}")})
            }
        };
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_default()}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }

    if tool_name == "webrain_close_launch" {
        let service = arguments
            .get("service")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let profile = arguments
            .get("profile")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if service.is_empty() || profile.is_empty() {
            return tool_error(id, "service and profile required");
        }
        let closed = tools::close_launched(&format!("{service}:{profile}"));
        let result = json!({"status": "ok", "closed": closed});
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_default()}],
                "isError": false
            }
        });
    }

    // ── Portable auth state (agent-browser --state/--restore borrow) ──
    // state.json per profile: cookies + localStorage, so a login follows
    // you across machines. Restore assumes the page is already on the
    // right origin (localStorage is origin-scoped).
    if tool_name == "webrain_save_state" || tool_name == "webrain_restore_state" {
        let result = state_tool(&tool_name, &arguments).await;
        return json!({
            "jsonrpc": "2.0", "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_default()}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }

    // Session management on stdio. `handle_http_conn` answers these three
    // from a per-session map it owns; stdio has one connection and no map,
    // so the folded name fell through to `tools::call_tool`, which has no
    // executor for it — every `webrain_session(op=open)` answered
    // `Unknown tool: webrain_open_session`. Here "open" means "point this
    // connection's backend at cdp_url", which is the whole of what a single
    // connection can offer.
    match tool_name.as_str() {
        "webrain_open_session" => {
            let url = arguments.get("cdp_url").and_then(|v| v.as_str());
            return match connect_for(url, &arguments).await {
                Ok(b) => {
                    *backend = Some(b);
                    let target = url.map(String::from).or_else(|| {
                        std::env::var("CDP_URL")
                            .ok()
                            .filter(|s| !s.trim().is_empty())
                    });
                    if let Ok(mut t) = STDIO_TARGET.lock() {
                        *t = target.clone();
                    }
                    let sid = arguments
                        .get("session_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("stdio");
                    let text = serde_json::to_string(&json!({
                        "session_id": sid,
                        "cdp_url": target,
                        "proxied": false,
                        // A proxy is a browser context, which one raw stdio
                        // connection cannot carry — so identity never switches.
                        "identity": false,
                        "created": true
                    }))
                    .unwrap_or_default();
                    json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}],"isError":false}})
                }
                Err(e) => tool_error(
                    id,
                    &format!("cannot open a session at {}: {e}", url.unwrap_or("CDP_URL")),
                ),
            };
        }
        "webrain_close_session" => {
            let had = backend.take().is_some();
            if let Ok(mut t) = STDIO_TARGET.lock() {
                *t = None;
            }
            let text = serde_json::to_string(&json!({
                "session_id": "stdio",
                "closed": had
            }))
            .unwrap_or_default();
            return json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}],"isError":false}});
        }
        "webrain_list_sessions" => {
            let target = STDIO_TARGET
                .lock()
                .ok()
                .and_then(|t| t.clone())
                .or_else(|| {
                    std::env::var("CDP_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                });
            let text = serde_json::to_string(&json!({
                "sessions": [{
                    "session_id": "stdio",
                    "cdp_url": target,
                    "connected": backend.is_some()
                }]
            }))
            .unwrap_or_default();
            return json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":text}],"isError":false}});
        }
        _ => {}
    }

    // A crawl that never touches a page (`http_only`, or a sitemap walk) must
    // not demand a CDP endpoint. This is the pre-flight that resolves the
    // backend for every tool, so without this short-circuit the advertised
    // "no browser" crawl answered "Cannot connect to browser" on a machine
    // where Chrome was not running.
    if let Some(result) = tools::crawl_without_browser(&tool_name, &arguments).await {
        return json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "content": [{"type": "text", "text": serde_json::to_string(&result).unwrap_or_else(|_| "{}".into())}],
                "isError": result.get("status").and_then(|v| v.as_str()) == Some("error")
            }
        });
    }

    if backend.is_none() {
        match connect_for(cdp_url, &arguments).await {
            Ok(b) => *backend = Some(b),
            Err(e) => {
                return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": format!("Cannot connect to browser: {e}. Set CDP_URL or start Chrome with --remote-debugging-port=9222.")}});
            }
        }
    }
    let Some(backend_ref) = backend.as_ref() else {
        return json!({
            "jsonrpc": "2.0", "id": id,
            "error": {"code": -32000, "message": "Cannot connect to browser: no backend available."}
        });
    };
    let mut result = tools::call_tool(backend_ref, &tool_name, &arguments).await;
    // Scoped no-stealth: the google serp arm armed set_no_stealth on the
    // shared session backend — clear it now so later browse/batch/scrape
    // calls in this session don't inherit the google-only no-stealth mode.
    if serp_no_stealth {
        if let Some(b) = backend.as_ref() {
            b.set_no_stealth(false);
        }
    }
    // Reconnect: a browser kill/restart wedges the cached backend forever
    // (a dead socket fails every later write). `CdpBackend` now LATCHES the
    // death the moment the transport dies, so ask it directly — that answer
    // cannot go stale the way a message-keyword list does. The substring
    // heuristic stays only as a fallback for failures that never reach the
    // backend at all (a refused dial, an OS-level reset mid-handshake).
    // The rest of the error surface is tool-level and must NOT reset the
    // session.
    let dead = backend.as_ref().is_some_and(|b| b.is_dead()) || is_connection_error(&result);
    if dead {
        *backend = None;
        // The socket died between the call and its reply, so a read-only
        // tool never saw it: reconnect and run it once instead of charging
        // the caller a whole failed turn. A mutating tool returns as-is —
        // a click that landed with its reply lost would run TWICE.
        if retry_after_dead_socket(&tool_name) {
            if let Ok(b) = connect_for(cdp_url, &arguments).await {
                let retried = tools::call_tool(&b, &tool_name, &arguments).await;
                if b.is_dead() || is_connection_error(&retried) {
                    // Still broken: leave `backend` dropped so the next
                    // call pays a fresh dial instead of reusing a corpse.
                } else {
                    result = retried;
                    *backend = Some(b);
                    RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        }
    }
    // MCP spec: tools/call result must be {content: [{type:"text",text}], isError}.
    // ponytail: JSON-encode the tool payload into one text block; mark isError
    // when the tool returned status:"error". Without the content array the
    // client JS throws "r.content is not iterable".
    // `{"error": "Unknown tool: X"}` carries no `status`, so a bare
    // status check reported it as success and the client never saw the
    // failure. Both error shapes count.
    let is_error = result.get("status").and_then(|v| v.as_str()) == Some("error")
        || result.get("error").is_some();
    CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if is_error {
        CALL_ERRORS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    let text = serde_json::to_string(&result).unwrap_or_else(|_| "{}".to_string());
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [{"type": "text", "text": text}],
            "isError": is_error
        }
    })
}

/// Port of a LOOPBACK http CDP URL (`http://127.0.0.1:9226` -> Some(9226)).
///
/// `None` means "not an endpoint on this machine" (hosted/remote CDP), and the
/// serp browser launch must then not fire at all rather than start a Chrome the
/// caller's endpoint will never use.
fn parse_loopback_port(u: &str) -> Option<u16> {
    webrain_core::launch::loopback_cdp_port(u)
}

#[test]
fn loopback_port_only_for_local_endpoints() {
    assert_eq!(parse_loopback_port("http://127.0.0.1:9226"), Some(9226));
    assert_eq!(parse_loopback_port("http://localhost:9300/"), Some(9300));
    assert_eq!(
        parse_loopback_port("wss://chrome.browserless.io?token=x"),
        None
    );
}

/// The caller's own CDP endpoint, when the call supplied one.
///
/// One predicate for the vault ops AND the cookie pair, so the two cannot drift
/// on what counts as an endpoint. A blank string is NOT one: a caller who sent
/// `"  "` has not given us a browser, and treating the value as a target would
/// turn a no-op into a destination. That matters beyond these ops -- the deepscrape
/// gateway clears its own-worker guard on exactly this answer, so "present" has
/// to mean "we can actually dial it".
pub(crate) fn caller_cdp(arguments: &Value) -> Option<String> {
    arguments
        .get("cdp_url")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The CDP endpoint a vault op should use.
///
/// A caller-supplied `cdp_url` WINS over `port`: that endpoint is the caller's
/// own browser, so the op acts on it instead of on a Chrome on this host. This
/// is what lets `save_state` / `restore_state` / `login` work against a browser
/// the caller brought -- a hosted CDP provider, or their own machine. Without
/// one, the loopback form built from `port` is used: the historical behaviour,
/// and the only correct target when this worker launched its own Chrome.
///
/// A caller-supplied endpoint does NOT make the surrounding op tenant-safe on a
/// shared instance. `save_state` writes `state.json` under `profiles_dir()`,
/// which is PROCESS-GLOBAL, so the file can outlive the lease that wrote it. A
/// deployment serving BYO callers has to point `WEBRAIN_PROFILES_DIR` at a
/// per-tenant path, or keep these ops refused through the gateway
/// (`WEBRAIN_NO_STATE` covers the shared-instance case).
/// Whether `save_state` should RETURN the state instead of writing it.
///
/// The `state.json` file is process-global (`profiles_dir()`), so a caller that
/// keeps the durable copy itself asks for the payload and leaves nothing here.
fn inline_state_requested(arguments: &Value) -> bool {
    arguments
        .get("inline")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// The state payload a caller supplied inline, when it is an object.
///
/// Only an object is accepted: `restore_state` reads `cookies` and `localStorage`
/// off it, so any other JSON would restore nothing and still answer `ok`.
fn inline_state(arguments: &Value) -> Option<Value> {
    arguments.get("payload").filter(|v| v.is_object()).cloned()
}

fn vault_cdp_target(arguments: &Value, port: u16) -> String {
    caller_cdp(arguments).unwrap_or_else(|| format!("http://127.0.0.1:{port}"))
}

/// Portable auth-state ops (`webrain_save_state` / `webrain_restore_state`).
///
/// Extracted so both `tools::call_tool` and the CLI's `webrain tool`
/// pre-dispatch can serve them: `webrain tool webrain_save_state` used to answer
/// "Unknown tool" while the MCP transport had a full executor. Returns the tool
/// result, never a JSON-RPC envelope.
pub async fn state_tool(tool_name: &str, arguments: &Value) -> Value {
    let tool_name = tools::normalize_name(tool_name);
    let tool_name = tool_name.as_str();
    let service = arguments
        .get("service")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let profile = arguments
        .get("profile")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if service.is_empty() || profile.is_empty() {
        return json!({"status": "error", "message": "service and profile required"});
    }
    for value in [service, profile] {
        if let Err(e) = webrain_core::launch::validate_profile_component(value) {
            return json!({"status": "error", "message": e.to_string()});
        }
    }
    let port: u16 = arguments
        .get("port")
        .and_then(|v| v.as_u64())
        // u16::try_from rejects >65535 instead of silently truncating.
        .and_then(|n| u16::try_from(n).ok())
        .unwrap_or(9222);
    let dir = webrain_core::launch::profiles_dir()
        .join(service)
        .join(profile);
    let path = dir.join("state.json");
    // `cdp_url` when the caller brought a browser, else this host's Chrome on
    // `port`. The state FILE still lands under `profiles_dir()` either way.
    let cdp = vault_cdp_target(arguments, port);
    if tool_name == "webrain_save_state" {
        match CdpBackend::connect_with_url(&cdp).await {
            Ok(b) => {
                // A dead page still answers `connect`, so both reads can fail
                // after a successful attach. Swallowing that reported
                // `{status: ok, cookies: 0}`, and in file mode it overwrote a
                // good state.json with an empty one -- a silent logout that
                // the restore side alone could not detect.
                let cookies = match b.cookies().await {
                    Ok(c) => c,
                    Err(e) => {
                        return json!({"status": "error", "message": format!("cannot read cookies: {e}")});
                    }
                };
                let ls = match b.evaluate(SAVE_LS_JS).await {
                    Ok(v) => v,
                    Err(e) => {
                        return json!({"status": "error", "message": format!("cannot read localStorage: {e}")});
                    }
                };
                let cookie_count = cookies.len();
                let key_count = ls.as_object().map(|o| o.len()).unwrap_or(0);
                let payload = json!({"cookies": cookies, "localStorage": ls});
                // `inline` returns the state to the CALLER and writes no file.
                // The platform's vault is the durable copy, and a file here
                // would leave a credential on a worker the caller does not own.
                if inline_state_requested(arguments) {
                    json!({
                        "status": "ok",
                        "cookies": cookie_count,
                        "localStorage_keys": key_count,
                        "payload": payload
                    })
                } else {
                    match (
                        std::fs::create_dir_all(&dir),
                        std::fs::write(&path, serde_json::to_vec(&payload).unwrap_or_default()),
                    ) {
                        (Ok(_), Ok(_)) => json!({
                            "status": "ok",
                            "state": path.display().to_string(),
                            "cookies": cookie_count,
                            "localStorage_keys": key_count
                        }),
                        (Err(e), _) | (_, Err(e)) => json!({
                            "status": "error",
                            "message": format!("write failed: {e}")
                        }),
                    }
                }
            }
            Err(e) => json!({
                "status": "error",
                "message": format!("cannot connect to {cdp}: {e}")
            }),
        }
    } else {
        // The platform's vault hands the state back inline; the file is only
        // the fallback for a worker that captured it itself. A machine that
        // never logged in has no `state.json` at all, so requiring one would
        // make a vault restore impossible there.
        let payload: Value = match inline_state(arguments) {
            Some(state) => state,
            None => match std::fs::read(&path) {
                Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
                Err(e) => {
                    return json!({
                        "status": "error",
                        "message": format!("no state.json at {} ({e})", path.display())
                    });
                }
            },
        };
        match CdpBackend::connect_with_url(&cdp).await {
            Ok(b) => {
                let cookies = payload
                    .get("cookies")
                    .and_then(|c| c.as_array())
                    .cloned()
                    .unwrap_or_default();
                // Discarding this error reported `cookies_restored: N` for a
                // restore that wrote nothing, so a caller relying on the count
                // would skip a re-login over a dead session.
                if let Err(e) = b.set_cookies(&cookies).await {
                    return json!({
                        "status": "error",
                        "message": format!("cannot restore {} cookies: {e}", cookies.len())
                    });
                }
                let ls = payload.get("localStorage").cloned().unwrap_or_default();
                let keys = b.evaluate(&restore_ls_js(&ls)).await.unwrap_or_default();
                json!({
                    "status": "ok",
                    "cookies_restored": cookies.len(),
                    "localStorage_keys": keys.as_i64().unwrap_or(0)
                })
            }
            Err(e) => json!({
                "status": "error",
                "message": format!("cannot connect to {cdp}: {e}")
            }),
        }
    }
}

/// Connect for a call: the session's endpoint, else the default, else the first
/// listed `cdp_urls`. That last fallback matters — a box running only
/// lightpanda containers has nothing on 9222, and the caller's own list is the
/// only endpoint it named.
async fn connect_for(cdp_url: Option<&str>, arguments: &Value) -> anyhow::Result<CdpBackend> {
    let mut res = if let Some(url) = cdp_url {
        CdpBackend::connect_with_url(url).await
    } else {
        CdpBackend::connect_default().await
    };
    if res.is_err() {
        if let Some(first) = arguments
            .get("cdp_urls")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
        {
            res = CdpBackend::connect_with_url(first).await;
        }
    }
    res
}

/// Tools whose reply cannot be a side effect — safe to run a second time after a
/// transport death, because the lost attempt never changed anything the retry
/// would re-read. Mutating tools are deliberately absent: navigate is here,
/// click/type/interact/upload/download are not.
fn retry_after_dead_socket(tool: &str) -> bool {
    matches!(
        tool,
        "webrain_navigate"
            | "webrain_fetch_http"
            | "webrain_extract"
            | "webrain_extract_json"
            | "webrain_extract_regex"
            | "webrain_table"
            | "webrain_observe"
            | "webrain_network"
            | "webrain_snapshot"
            | "webrain_markdown"
            | "webrain_clean"
            | "webrain_fit"
            | "webrain_flatten"
            | "webrain_autoschema"
            | "webrain_get_html"
            | "webrain_get_images"
            | "webrain_get_jsonld"
            | "webrain_console"
            | "webrain_screenshot"
            | "webrain_a11y"
            | "webrain_semantic_tree"
            | "webrain_page_info"
            | "webrain_stats"
    )
}

/// True when a tool result is a dead-socket error (browser killed/restarted),
/// which warrants dropping the cached backend so the next call reconnects.
/// Tool-level errors (element not found, CDP error, JS exception) are not.
fn is_connection_error(result: &Value) -> bool {
    result.get("status").and_then(|v| v.as_str()) == Some("error")
        && result
            .get("message")
            .and_then(|v| v.as_str())
            .map(|m| {
                let m = m.to_lowercase();
                [
                    "10054",
                    "10053",
                    "10058",
                    "connection reset",
                    "connection closed",
                    "connection aborted",
                    "broken pipe",
                    "stream closed",
                    "eof",
                    "closed before message",
                    // CdpBackend::send_cmd_with bails on the *writer task* dying:
                    // `CDP write failed: {SendError}` renders as "channel closed",
                    // which shares no phrase with "connection closed" above — so a
                    // killed browser used to wedge the cached backend permanently.
                    "channel closed",
                    "cdp write failed",
                    "cdp connection closed",
                    // Unanswered command on a half-open socket
                    // (Target.getTargets timed out after 30s) — same wedge.
                    "cdp command",
                ]
                .iter()
                .any(|k| m.contains(k))
            })
            .unwrap_or(false)
}

/// An MCP client can only *display* a picture if the reply carries an `image`
/// content block. A `screenshot_b64` inside a text block is just a megabyte of
/// base64 the model has to decode by hand (write a file, then view it), and it
/// bills as text tokens. Move it into a real image block and drop it from the
/// JSON, so the text half stays readable.
fn hoist_screenshot(result: &mut Value) {
    let Some(content) = result.get_mut("content").and_then(|c| c.as_array_mut()) else {
        return;
    };
    let mut image: Option<Value> = None;
    for block in content.iter_mut() {
        if block.get("type").and_then(|t| t.as_str()) != Some("text") {
            continue;
        }
        let Some(text) = block
            .get("text")
            .and_then(|t| t.as_str())
            .map(str::to_string)
        else {
            continue;
        };
        let Ok(mut payload) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let Some(obj) = payload.as_object_mut() else {
            continue;
        };
        let Some(b64) = obj.remove("screenshot_b64") else {
            continue;
        };
        let mime = obj
            .remove("mime")
            .and_then(|m| m.as_str().map(str::to_string))
            .unwrap_or_else(|| "image/png".to_string());
        block["text"] = json!(serde_json::to_string(&payload).unwrap_or_default());
        image = Some(json!({"type": "image", "data": b64, "mimeType": mime}));
        break;
    }
    if let Some(img) = image {
        content.push(img);
    }
}

/// Estimate output token cost at the serialization choke point — one place covers
/// every tool (browser-harness tracks usage; here it's computed, no daemon state).
/// Also stamps wall-clock `ms` so the LLM sees per-tool-run cost + latency.
/// ponytail: exact BPE via tiktoken-rs (cl100k_base vocab compiled in, zero infra —
/// no runtime download, matches OpenAI/Anthropic-style billing closely).
fn with_token_cost(mut resp: Value, start: std::time::Instant) -> Value {
    // ponytail: build the BPE once, reuse for every response (~2MB vocab, don't
    // re-parse per call). encode_with_special_tokens handles <|...|> literally.
    static BPE: std::sync::OnceLock<Option<tiktoken_rs::CoreBPE>> = std::sync::OnceLock::new();
    if let Some(result) = resp.get_mut("result") {
        hoist_screenshot(result);
        let mut text = String::new();
        if let Some(content) = result.get("content").and_then(|c| c.as_array()) {
            for block in content {
                if let Some(t) = block.get("text").and_then(|t| t.as_str()) {
                    text.push_str(t);
                }
            }
        }
        let chars = text.chars().count();
        // Big replies (base64 screenshots, vision tiles, PDF pages) cost ~1M u32
        // tokens of CPU and memory to measure exactly, for a number nobody acts
        // on. Above the cap, report the chars/4 estimate the field name already
        // promises. shortcut: 32 KiB, raise it if exact counts for huge payloads
        // ever matter.
        let estimate = chars / 4;
        let est_tokens = if text.len() > 32 * 1024 {
            estimate
        } else {
            BPE.get_or_init(|| tiktoken_rs::cl100k_base().ok())
                .as_ref()
                .map(|bpe| bpe.encode_with_special_tokens(&text).len())
                .unwrap_or(estimate)
        };
        result["tokens"] = json!({"chars": chars, "est_tokens": est_tokens});
        result["ms"] = json!(start.elapsed().as_millis() as u64);
    }
    resp
}

/// stdio transport: newline-delimited JSON-RPC on stdin, one session at a time.
pub async fn run_stdio() -> anyhow::Result<()> {
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut writer = stdout.lock();

    let mut backend: Option<CdpBackend> = None;

    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let t0 = std::time::Instant::now();
        let response = with_token_cost(handle_rpc(msg, &mut backend, None).await, t0);
        writeln!(writer, "{}", serde_json::to_string(&response)?)?;
        writer.flush()?;
    }

    Ok(())
}

/// HTTP transport (lightpanda `mcp --port` style): POST JSON-RPC bodies with
/// `Mcp-Session-Id` header routing. Each session owns one CdpBackend, so a
/// client's navigate→extract sequence persists across separate HTTP requests.
/// ponytail: session = minted on initialize, reused via header, one backend each.
struct SessionMeta {
    /// Session id of the client that created (or was minted) this browser
    /// profile. A caller may route to, replace, close or list only its own.
    owner: String,
    backend: tokio::sync::Mutex<Option<CdpBackend>>,
    /// CDP_URL this session was opened with (None = inherited from env).
    cdp_url: Option<String>,
    /// Proxy this session was opened with. `Some` means its browser context
    /// carries `proxyServer`; re-opening with a different value is the live switch.
    proxy: Option<String>,
    /// The browser context created for `proxy`, so a replacement can dispose it.
    browser_context: tokio::sync::Mutex<Option<String>>,
    /// Last time this session served a request — drives LRU eviction at the cap.
    used: std::sync::Mutex<std::time::Instant>,
}

impl Default for SessionMeta {
    fn default() -> Self {
        Self {
            owner: String::new(),
            backend: tokio::sync::Mutex::new(None),
            cdp_url: None,
            proxy: None,
            browser_context: tokio::sync::Mutex::new(None),
            used: std::sync::Mutex::new(std::time::Instant::now()),
        }
    }
}

type Session = Arc<SessionMeta>;

struct HttpState {
    sessions: tokio::sync::Mutex<std::collections::HashMap<String, Session>>,
    /// Bound loopback-only, so a non-loopback Host/Origin means a browser page
    /// reached the port rather than a local client (see
    /// `request_authority_allowed`).
    loopback: bool,
}

/// 128-bit random session id. An `Mcp-Session-Id` addresses one browser profile
/// (cookies, localStorage), so it is a bearer token: `sess-<n>` was guessable and
/// let any client route into another tenant's session.
fn new_session_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS random source unavailable for a session id");
    let mut out = String::with_capacity(32);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Which session id a request addresses. A management call stays on the header
/// session; any other call may route via `arguments.session_id` (that is how
/// `webrain_open_session(cdp_url=...)` switches navigate/batch). The caller
/// header still owns the profile, so `handle_http_conn` checks ownership before
/// serving it. `"default"` is the header-less single-user session and is created
/// on demand; every other id must already exist.
fn session_key_for(header: Option<&str>, arg: Option<&str>, is_management: bool) -> String {
    if is_management {
        header.unwrap_or("default").to_string()
    } else {
        arg.or(header).unwrap_or("default").to_string()
    }
}

/// Max accepted HTTP request body. MCP tool args are small; anything bigger is
/// a broken/malicious client — reject it instead of buffering until OOM.
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Deadline for one HTTP read (header line or body chunk). A stalled client used
/// to hold a task and its buffer forever; the only old limit was a SIZE cap.
const HTTP_READ_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Cap concurrent HTTP connections so a flood cannot spawn unbounded tasks.
const MAX_HTTP_CONNECTIONS: usize = 512;

/// True when a bind address is reachable only from this machine.
///
/// Loopback is the only protection an unauthenticated listener has, so this decides
/// whether a missing token is survivable. Only an IP literal's own loopback-ness, or
/// the exact name `localhost`, counts: an unresolved name, `0.0.0.0` and `[::]` bind
/// every interface, so they are treated as exposed.
fn bind_is_loopback(addr: &str) -> bool {
    if let Ok(socket_addr) = addr.parse::<std::net::SocketAddr>() {
        return socket_addr.ip().is_loopback();
    }
    let host = addr.rsplit_once(':').map_or(addr, |(h, _)| h);
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .eq_ignore_ascii_case("localhost")
}

/// True when a `Host` header or `Origin` value names this machine: `localhost` or
/// a loopback IP literal. An opaque `null` origin (sandboxed/data: page) is NOT
/// loopback. A domain that merely starts with localhost is not loopback either.
pub fn authority_is_loopback(authority: &str) -> bool {
    let lower = authority.trim().to_ascii_lowercase();
    let authority = lower
        .split_once("://")
        .map_or(lower.as_str(), |(_, rest)| rest)
        .split('/')
        .next()
        .unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => authority.rsplit_once(':').map_or(authority, |(h, _)| h),
    };
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Host/Origin gate for the HTTP transport: on an unauthenticated loopback
/// listener only this machine's callers proceed. Token auth or a deliberately
/// exposed bind is exempt.
fn request_authority_allowed(
    loopback_bind: bool,
    token_set: bool,
    origin: Option<&str>,
    host: Option<&str>,
) -> bool {
    !loopback_bind
        || token_set
        || origin.is_none_or(authority_is_loopback) && host.is_none_or(authority_is_loopback)
}

pub async fn run_http(addr: &str) -> anyhow::Result<()> {
    // Fail CLOSED on an unauthenticated listener that is not loopback-only. The
    // alternative is the failure the exposure plan warns about: an operator forgets
    // WEBRAIN_HTTP_TOKEN and the engine serves every route to anything that can route
    // to the host, silently. Refusing to start turns that into an immediate, explicit
    // error. Container-internal `0.0.0.0` — a published port confined to the host's
    // loopback — opts out with WEBRAIN_ALLOW_UNAUTHENTICATED=1, so the unsafe case has
    // to be *stated* rather than inherited from a default.
    let token_set = std::env::var("WEBRAIN_HTTP_TOKEN")
        .map(|t| !t.trim().is_empty())
        .unwrap_or(false);
    let allow_unauthenticated = std::env::var("WEBRAIN_ALLOW_UNAUTHENTICATED")
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "on" | "true" | "yes"
            )
        })
        .unwrap_or(false);
    if !token_set && !allow_unauthenticated && !bind_is_loopback(addr) {
        anyhow::bail!(
            "refusing to serve HTTP on {addr} without authentication: an unauthenticated \
             listener on a non-loopback address is an open engine. Set WEBRAIN_HTTP_TOKEN, \
             bind 127.0.0.1, or set WEBRAIN_ALLOW_UNAUTHENTICATED=1 if this port is \
             reachable only from inside a container network"
        );
    }

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let state = Arc::new(HttpState {
        sessions: tokio::sync::Mutex::new(Default::default()),
        loopback: bind_is_loopback(addr),
    });
    // In-flight connection count, so shutdown drains instead of severing a batch
    // mid-scrape. Fly sends SIGTERM on scale-in and rolling deploys.
    let inflight = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    // Bound the number of live connection tasks. Acquisitions happen after
    // accept, so excess clients wait in the OS backlog instead of spawning tasks.
    let limit = Arc::new(tokio::sync::Semaphore::new(MAX_HTTP_CONNECTIONS));
    tracing::info!("webrain-mcp HTTP listening on {addr}");

    let mut shutdown = std::pin::pin!(shutdown_signal());
    loop {
        let accepted = tokio::select! {
            r = listener.accept() => r,
            () = &mut shutdown => {
                tracing::info!("shutdown signal received — draining");
                break;
            }
        };
        // ponytail: one flaky accept (conn reset / transient) must NOT kill the
        // whole server — log + keep serving. This `?` was the exit-1 crash.
        let (socket, _) = match accepted {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("accept error: {e} — continuing");
                continue;
            }
        };
        let state = state.clone();
        let inflight = inflight.clone();
        inflight.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let permit = match limit.clone().acquire_owned().await {
            Ok(p) => p,
            Err(_) => break,
        };
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handle_http_conn(socket, state, HTTP_READ_TIMEOUT).await;
            inflight.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        });
    }

    // Drain window. ponytail: poll loop, no new dependency; the ceiling is that
    // one hung request holds the drain until the deadline.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while inflight.load(std::sync::atomic::Ordering::Relaxed) > 0
        && std::time::Instant::now() < deadline
    {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    tracing::info!(
        "drained — {} request(s) still in flight",
        inflight.load(std::sync::atomic::Ordering::Relaxed)
    );
    Ok(())
}

/// Resolves on SIGTERM (Unix) or Ctrl-C (any platform). SIGTERM is the one that
/// matters in production: Fly sends it on scale-in and rolling deploys.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// How much data a read produced, or why it stopped. A timed-out read is a
/// normal outcome of a stalled client, not an I/O error.
enum More {
    Data,
    Eof,
    TimedOut,
}

async fn read_more(
    socket: &mut tokio::net::TcpStream,
    buf: &mut Vec<u8>,
    timeout: std::time::Duration,
) -> anyhow::Result<More> {
    use tokio::io::AsyncReadExt;
    let mut tmp = [0u8; 8192];
    match tokio::time::timeout(timeout, socket.read(&mut tmp)).await {
        Err(_) => Ok(More::TimedOut),
        Ok(Ok(0)) => Ok(More::Eof),
        Ok(Ok(n)) => {
            buf.extend_from_slice(&tmp[..n]);
            Ok(More::Data)
        }
        Ok(Err(e)) => Err(e.into()),
    }
}

async fn write_status(socket: &mut tokio::net::TcpStream, status: &str, body: &str) {
    use tokio::io::AsyncWriteExt;
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = socket.write_all(resp.as_bytes()).await;
}

/// One decoded chunked request body.
enum Chunked {
    Done(Vec<u8>),
    /// The buffer ends mid-chunk; read more and call again.
    NeedMore,
    Bad,
    TooLarge,
}

/// Decode RFC 9112 chunked framing from a buffer starting at `start`.
fn decode_chunked(buf: &[u8], start: usize) -> Chunked {
    let mut pos = start;
    let mut out = Vec::new();
    loop {
        let Some(rel) = buf[pos..].windows(2).position(|w| w == b"\r\n") else {
            return Chunked::NeedMore;
        };
        let line_end = pos + rel;
        let line = String::from_utf8_lossy(&buf[pos..line_end]);
        let Ok(size) = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
        else {
            return Chunked::Bad;
        };
        pos = line_end + 2;
        if size == 0 {
            // Trailers end at the first empty line.
            loop {
                let Some(rel) = buf[pos..].windows(2).position(|w| w == b"\r\n") else {
                    return Chunked::NeedMore;
                };
                let empty = rel == 0;
                pos += rel + 2;
                if empty {
                    return Chunked::Done(out);
                }
            }
        }
        if out.len() + size > MAX_BODY_BYTES {
            return Chunked::TooLarge;
        }
        if buf.len() < pos + size + 2 {
            return Chunked::NeedMore;
        }
        out.extend_from_slice(&buf[pos..pos + size]);
        pos += size + 2;
    }
}

async fn handle_http_conn(
    socket: tokio::net::TcpStream,
    state: Arc<HttpState>,
    read_timeout: std::time::Duration,
) -> anyhow::Result<()> {
    use tokio::io::AsyncWriteExt;
    let mut socket = socket;
    let mut buf = Vec::new();
    loop {
        match read_more(&mut socket, &mut buf, read_timeout).await? {
            More::Data => {}
            More::Eof => break,
            More::TimedOut => {
                write_status(&mut socket, "408 Request Timeout", "request timed out\n").await;
                break;
            }
        }
        if let Some(head_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..head_end]);
            // Request line first: /health is answered before any MCP parsing so
            // the autoscaler gets a cheap liveness answer.
            let request_line = head.lines().next().unwrap_or("");
            let mut rl = request_line.split_whitespace();
            let _http_method = rl.next().unwrap_or("POST");
            let http_path = rl.next().unwrap_or("/");
            // Deliberately the ONLY extra route. A /readyz would be a lie here:
            // CDP backends attach per session, so a process that is listening is
            // genuinely ready to serve — there is no separate warm-up to report.
            // Unauthenticated by design, so the probe needs no credential.
            if http_path == "/health" {
                let body = "{\"status\":\"ok\"}";
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                break;
            }
            let mut content_length = 0usize;
            let mut transfer_chunked = false;
            let mut session_id: Option<String> = None;
            let mut authorization: Option<String> = None;
            let mut host: Option<String> = None;
            let mut origin: Option<String> = None;
            for line in head.lines() {
                let lower = line.to_lowercase();
                if let Some(rest) = lower.strip_prefix("content-length:") {
                    content_length = rest.trim().parse().unwrap_or(0);
                } else if let Some(rest) = lower.strip_prefix("transfer-encoding:") {
                    transfer_chunked = rest.split(',').any(|t| t.trim() == "chunked");
                } else if let Some(rest) = lower.strip_prefix("mcp-session-id:") {
                    session_id = Some(rest.trim().to_string());
                } else if let Some(rest) = lower.strip_prefix("host:") {
                    host = Some(rest.trim().to_string());
                } else if let Some(rest) = lower.strip_prefix("origin:") {
                    origin = Some(rest.trim().to_string());
                } else if lower.starts_with("authorization:") {
                    // Take the VALUE from the original line: the token is
                    // case-sensitive and `lower` would destroy it.
                    authorization = line.split_once(':').map(|(_, v)| v.trim().to_string());
                }
            }
            // Optional bearer auth. Unset/empty WEBRAIN_HTTP_TOKEN keeps today's
            // behaviour, so stdio and loopback users are untouched. This is NOT
            // the tenancy boundary — arachnefly is — it only makes a
            // mis-published port survivable. It sits before the body read and
            // before dispatch, so every route below inherits it: the only
            // exemption is /health above, which answers the autoscaler and
            // therefore holds no session state to protect.
            let expected_token = std::env::var("WEBRAIN_HTTP_TOKEN").ok();
            if !bearer_allows(expected_token.as_deref(), authorization.as_deref()) {
                // ONE body for missing and wrong alike: distinguishing them would
                // turn the 401 into an oracle for probing the secret, and an empty
                // body left the caller's log with a bare status and no reason.
                // Never echoes the expected value.
                const DENY_BODY: &str = "401 Unauthorized: missing or invalid bearer token\n";
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{DENY_BODY}",
                    DENY_BODY.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                break;
            }
            let token_set = expected_token
                .as_deref()
                .map(str::trim)
                .is_some_and(|t| !t.is_empty());
            // A page in a browser can POST to a loopback port the network cannot
            // reach (and DNS rebinding can point a domain at it). With no token
            // the only callers that must work are local ones, so the request's
            // own Host/Origin decides: a non-loopback one is a browser page.
            if !request_authority_allowed(
                state.loopback,
                token_set,
                origin.as_deref(),
                host.as_deref(),
            ) {
                const DENY_ORIGIN: &str = "403 Forbidden: cross-origin request refused on an unauthenticated loopback listener\n";
                let resp = format!(
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{DENY_ORIGIN}",
                    DENY_ORIGIN.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                break;
            }
            // Bound the request body: a malicious/broken client can declare a
            // huge Content-Length and stream bytes — without a cap this grows
            // `buf` until memory exhaustion (the 64 KiB guard below only covers
            // the header phase, never the body read).
            if content_length > MAX_BODY_BYTES {
                write_status(
                    &mut socket,
                    "413 Payload Too Large",
                    "request body too large\n",
                )
                .await;
                break;
            }
            // HTTP/1.1 clients may stream with chunked framing. The old code read
            // only Content-Length, so a valid chunked initialize was parsed as an
            // empty body and answered "Parse error".
            let mut body: Vec<u8> = Vec::new();
            let mut aborted = false;
            if transfer_chunked {
                loop {
                    match decode_chunked(&buf, head_end + 4) {
                        Chunked::Done(b) => {
                            body = b;
                            break;
                        }
                        Chunked::Bad => {
                            write_status(
                                &mut socket,
                                "400 Bad Request",
                                "malformed chunked body\n",
                            )
                            .await;
                            aborted = true;
                            break;
                        }
                        Chunked::TooLarge => {
                            write_status(
                                &mut socket,
                                "413 Payload Too Large",
                                "request body too large\n",
                            )
                            .await;
                            aborted = true;
                            break;
                        }
                        Chunked::NeedMore => {
                            match read_more(&mut socket, &mut buf, read_timeout).await? {
                                More::Data => {}
                                More::Eof => {
                                    write_status(
                                        &mut socket,
                                        "400 Bad Request",
                                        "incomplete chunked body\n",
                                    )
                                    .await;
                                    aborted = true;
                                    break;
                                }
                                More::TimedOut => {
                                    write_status(
                                        &mut socket,
                                        "408 Request Timeout",
                                        "request timed out\n",
                                    )
                                    .await;
                                    aborted = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            } else {
                while buf.len() < head_end + 4 + content_length {
                    match read_more(&mut socket, &mut buf, read_timeout).await? {
                        More::Data => {}
                        More::Eof => break,
                        More::TimedOut => {
                            write_status(&mut socket, "408 Request Timeout", "request timed out\n")
                                .await;
                            aborted = true;
                            break;
                        }
                    }
                }
                if !aborted {
                    body =
                        buf[head_end + 4..(head_end + 4 + content_length).min(buf.len())].to_vec();
                }
            }
            if aborted {
                break;
            }
            let msg: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);

            // Session routing: mint on initialize, reuse via Mcp-Session-Id header.
            let is_initialize = msg.get("method").and_then(|v| v.as_str()) == Some("initialize");
            let session_key = if is_initialize {
                // Random, not a counter: the id is a bearer token for one browser.
                let id = new_session_id();
                let mut map = state.sessions.lock().await;
                // Bound the map: a long-lived server must not leak one session
                // (and its CDP backend) per initialize forever. Evict an entry
                // when the cap is hit — cooperative clients use webrain_close_session.
                const MAX_SESSIONS: usize = 64;
                if map.len() >= MAX_SESSIONS {
                    // Evict the least-recently-used session, not an arbitrary key:
                    // HashMap order is hash order, so `keys().next()` could drop the
                    // caller's own live session while idle ones survived.
                    let stale = map
                        .iter()
                        .min_by_key(|(_, s)| {
                            s.used
                                .lock()
                                .map(|t| *t)
                                .unwrap_or_else(|_| std::time::Instant::now())
                        })
                        .map(|(k, _)| k.clone());
                    if let Some(stale) = stale {
                        map.remove(&stale);
                    }
                }
                map.insert(
                    id.clone(),
                    Arc::new(SessionMeta {
                        owner: id.clone(),
                        ..Default::default()
                    }),
                );
                id
            } else {
                // `default` is created on demand below; any other id must exist.
                session_id.clone().unwrap_or_else(|| "default".to_string())
            };
            // The client is the session id it presented (or the legacy
            // header-less "default"). It may only address profiles it owns.
            let caller = session_key.clone();

            // ── session management tools (no CDP connect, operate on HttpState) ──
            let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
            let id = msg.get("id").cloned();
            let t0 = std::time::Instant::now();
            let (tool_name, args) = if method == "tools/call" {
                let name = msg
                    .pointer("/params/name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                // The advertised name is bare (`navigate`); the executors are
                // spelled `webrain_navigate`. Normalise so the fold table and
                // the session-mgmt match below see one spelling.
                let mut name = tools::normalize_name(name);
                let mut a = msg
                    .pointer("/params/arguments")
                    .cloned()
                    .unwrap_or(Value::Null);
                // Fold the consolidated surface so session-mgmt detection below
                // (session{op:open_session} → webrain_open_session, …)
                // and the fall-through to handle_rpc both see the executor name.
                if let Some((n, fa)) = tools::map_surface(&name, &a) {
                    name = n.to_string();
                    a = fa;
                }
                (name, a)
            } else {
                (String::new(), Value::Null)
            };

            // Tool-level session routing: an optional `session_id` in the call's
            // arguments routes the backend to that session's cdp_url — so
            // webrain_open_session(cdp_url=obscura) actually switches navigate/
            // batch/setcookies to obscura, instead of everything hitting the
            // header session's default (Chrome). Management tools operate on
            // HttpState directly and stay on the header session.
            let is_session_mgmt = matches!(
                tool_name.as_str(),
                "webrain_open_session" | "webrain_close_session" | "webrain_list_sessions"
            );
            let route_key = if is_initialize {
                session_key.clone()
            } else {
                session_key_for(
                    session_id.as_deref(),
                    args.get("session_id").and_then(|v| v.as_str()),
                    is_session_mgmt,
                )
            };

            // Grab the (routed) session Arc, drop the map lock, then await on it.
            // An unknown id is REJECTED, never created: `entry().or_insert` used to
            // mint an empty session for any guessed/fabricated id and then serve it.
            let session = {
                let mut map = state.sessions.lock().await;
                match map.get(&route_key).cloned() {
                    Some(s) if s.owner == caller => s,
                    None if route_key == "default" && caller == "default" => map
                        .entry("default".to_string())
                        .or_insert_with(|| {
                            Arc::new(SessionMeta {
                                owner: "default".to_string(),
                                ..Default::default()
                            })
                        })
                        .clone(),
                    _ => {
                        let body = serde_json::to_string(&json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {
                                "code": -32600,
                                "message": format!("unknown session {route_key}; initialize to create one")
                            }
                        }))?;
                        let resp = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        socket.write_all(resp.as_bytes()).await?;
                        socket.flush().await?;
                        break;
                    }
                }
            };
            // Touch the stamp so cap eviction sees this session as in use.
            if let Ok(mut t) = session.used.lock() {
                *t = std::time::Instant::now();
            }
            let mut backend = session.backend.lock().await;

            let resp = match method {
                "tools/call" => match tool_name.as_str() {
                    // Shared-instance guard, repeated here deliberately. These three
                    // are answered in THIS layer and never reach handle_rpc, so the
                    // guard there does not cover them: `webrain_session(op=list)`
                    // folds to `webrain_list_sessions` and was served on a shared
                    // worker, enumerating every tenant's sessions. The arm must stay
                    // ABOVE the identical unguarded arms — Rust takes the first match,
                    // so with no_state() false this falls through to them unchanged.
                    "webrain_open_session" | "webrain_close_session" | "webrain_list_sessions"
                        if no_state() =>
                    {
                        tool_error(
                            id,
                            "webrain_session is disabled on this instance: WEBRAIN_NO_STATE is set",
                        )
                    }
                    "webrain_open_session" => {
                        let sid = args
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .map(String::from)
                            .unwrap_or_else(new_session_id);
                        if state
                            .sessions
                            .lock()
                            .await
                            .get(&sid)
                            .is_some_and(|s| s.owner != caller)
                        {
                            json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":r#"{"status":"error","message":"session id belongs to another caller"}"#}],"isError":true}})
                        } else {
                            let cdp = args
                                .get("cdp_url")
                                .and_then(|v| v.as_str())
                                .map(String::from);
                            let proxy =
                                args.get("proxy").and_then(|v| v.as_str()).map(String::from);
                            let meta = Arc::new(SessionMeta {
                                owner: caller.clone(),
                                backend: tokio::sync::Mutex::new(None),
                                cdp_url: cdp.clone(),
                                proxy: proxy.clone(),
                                browser_context: tokio::sync::Mutex::new(None),
                                used: std::sync::Mutex::new(std::time::Instant::now()),
                            });
                            // A proxy is a CONTEXT, not a flag: `--proxy-server` is fixed
                            // for the Chrome process, so changing egress means a new
                            // context and a new tab. Built here so a failure surfaces at
                            // open rather than on the first page call.
                            let keep_identity = args
                                .get("keep_identity")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            // Read the session we may be replacing BEFORE building the
                            // context: its cookie jar is the identity that has to survive
                            // the switch.
                            let old = state.sessions.lock().await.get(&sid).cloned();
                            let mut open_err: Option<String> = None;
                            if let Some(p) = proxy.as_deref() {
                                let conn = match cdp.as_deref() {
                                    Some(u) => CdpBackend::connect_with_url(u).await,
                                    None => CdpBackend::connect_default().await,
                                };
                                match conn {
                                    Ok(b) => match b.create_proxied_context(p).await {
                                        Ok(ctx) => {
                                            if keep_identity {
                                                if let Some(prev) = old.as_ref() {
                                                    let from =
                                                        prev.browser_context.lock().await.clone();
                                                    let _ = b
                                                        .copy_context_cookies(from.as_deref(), &ctx)
                                                        .await;
                                                }
                                            }
                                            *meta.browser_context.lock().await = Some(ctx);
                                            *meta.backend.lock().await = Some(b);
                                        }
                                        Err(e) => {
                                            open_err = Some(format!(
                                                "session {sid}: proxied context failed: {e}"
                                            ))
                                        }
                                    },
                                    Err(e) => {
                                        open_err =
                                            Some(format!("session {sid}: cannot reach CDP: {e}"))
                                    }
                                }
                            }
                            if let Some(message) = open_err {
                                // Answered, not dropped: this function's tail writes the
                                // reply, so an early `return` here would send nothing.
                                json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":serde_json::to_string(&json!({"status":"error","message":message})).unwrap_or_default()}],"isError":true}})
                            } else {
                                let existed = old.is_some();
                                state.sessions.lock().await.insert(sid.clone(), meta);
                                // Dispose the replaced session's context AFTER the insert, so
                                // a failure here cannot leave the map without an entry. This is
                                // the live switch: same session_id + a new proxy = new context.
                                if let Some(prev) = old {
                                    let prev_ctx = prev.browser_context.lock().await.clone();
                                    let prev_backend = prev.backend.lock().await.take();
                                    if let (Some(c), Some(b)) = (prev_ctx, prev_backend) {
                                        let _ = b.dispose_browser_context(&c).await;
                                    }
                                }
                                json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":serde_json::to_string(&json!({"session_id":sid,"cdp_url":cdp,"proxied":proxy.is_some(),"identity":keep_identity,"created":!existed})).unwrap_or_default()}],"isError":false}})
                            }
                        }
                    }
                    "webrain_close_session" => {
                        let sid = args
                            .get("session_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if sid.is_empty() || sid == "default" {
                            json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":r#"{"error":"cannot close default session"}"#}],"isError":true}})
                        } else {
                            let removed = {
                                let mut map = state.sessions.lock().await;
                                if map.get(sid).is_some_and(|s| s.owner == caller) {
                                    map.remove(sid).is_some()
                                } else {
                                    false
                                }
                            };
                            json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":serde_json::to_string(&json!({"session_id":sid,"closed":removed})).unwrap_or_default()}],"isError":false}})
                        }
                    }
                    "webrain_list_sessions" => {
                        let map = state.sessions.lock().await;
                        let list: Vec<Value> = map
                            .iter()
                            .filter(|(_, v)| v.owner == caller)
                            .map(|(k, v)| json!({"session_id":k,"cdp_url":v.cdp_url,"proxied":v.proxy.is_some()}))
                            .collect();
                        json!({"jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":serde_json::to_string(&json!({"sessions":list})).unwrap_or_default()}],"isError":false}})
                    }
                    _ => {
                        if msg.is_null() {
                            json!({"jsonrpc": "2.0", "id": Value::Null, "error": {"code": -32700, "message": "Parse error"}})
                        } else {
                            handle_rpc(msg, &mut backend, session.cdp_url.as_deref()).await
                        }
                    }
                },
                _ => {
                    if msg.is_null() {
                        json!({"jsonrpc": "2.0", "id": Value::Null, "error": {"code": -32700, "message": "Parse error"}})
                    } else {
                        handle_rpc(msg, &mut backend, session.cdp_url.as_deref()).await
                    }
                }
            };
            let resp = with_token_cost(resp, t0);
            let resp_body = serde_json::to_string(&resp)?;
            let mut response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close",
                resp_body.len()
            );
            if is_initialize {
                response.push_str(&format!("\r\nMcp-Session-Id: {session_key}"));
            }
            response.push_str("\r\n\r\n");
            socket.write_all(response.as_bytes()).await?;
            socket.write_all(resp_body.as_bytes()).await?;
            socket.flush().await?;
            break;
        }
        if buf.len() > 64 * 1024 {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Session ids are bearer tokens for one browser profile; the old counter
    /// (`sess-1`, `sess-2`, …) let one client address another tenant's session.
    #[test]
    fn session_ids_are_128_bit_random_hex() {
        let a = new_session_id();
        let b = new_session_id();
        // Do not interpolate the id into a panic message: CodeQL rightly treats a
        // session id as a credential, and a failing assertion would log it.
        assert_eq!(a.len(), 32, "session id must be 32 hex chars");
        assert!(
            a.chars().all(|c| c.is_ascii_hexdigit()),
            "session id is not hex"
        );
        assert_ne!(a, b);
        assert!(!a.starts_with("sess-"));
    }

    #[test]
    fn session_routing_prefers_the_call_arg_and_management_stays_on_header() {
        // A normal call may route via `arguments.session_id` (open_session's
        // contract); management tools stay on the header session.
        assert_eq!(session_key_for(Some("hdr"), Some("arg"), false), "arg");
        assert_eq!(session_key_for(Some("hdr"), None, false), "hdr");
        assert_eq!(session_key_for(None, None, false), "default");
        assert_eq!(session_key_for(Some("hdr"), Some("other"), true), "hdr");
    }

    /// An unknown id is refused with 404 instead of being minted on the fly.
    #[tokio::test(flavor = "multi_thread")]
    async fn http_unknown_session_id_is_rejected_not_minted() {
        if std::env::var("WEBRAIN_HTTP_TOKEN").is_ok_and(|v| !v.trim().is_empty()) {
            return; // this drives the unauthenticated listener
        }
        let state = std::sync::Arc::new(HttpState {
            sessions: tokio::sync::Mutex::new(Default::default()),
            loopback: true,
        });
        fn request(body: &str, sid: Option<&str>) -> String {
            let mut s = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(sid) = sid {
                s.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
            }
            s.push_str("\r\n");
            s.push_str(body);
            s
        }
        async fn send(state: std::sync::Arc<HttpState>, req: String) -> String {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let st = state.clone();
            let srv = tokio::spawn(async move {
                let (sock, _) = listener.accept().await.unwrap();
                let _ = handle_http_conn(sock, st, std::time::Duration::from_secs(5)).await;
            });
            let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
            c.write_all(req.as_bytes()).await.unwrap();
            let mut out = Vec::new();
            let _ = c.read_to_end(&mut out).await;
            let _ = srv.await;
            String::from_utf8_lossy(&out).to_string()
        }
        let init = send(
            state.clone(),
            request(
                r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
                None,
            ),
        )
        .await;
        assert!(init.starts_with("HTTP/1.1 200"), "{init}");
        assert!(
            init.to_lowercase().contains("mcp-session-id:"),
            "initialize must hand out a session id: {init}"
        );
        let bad = send(
            state.clone(),
            request(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}"#,
                Some("sess-1"),
            ),
        )
        .await;
        assert!(bad.starts_with("HTTP/1.1 404"), "{bad}");
        assert!(bad.contains("unknown session"), "{bad}");
    }

    /// Session ids are per-client bearers: another caller's profile cannot be
    /// listed, addressed via tool args, replaced by open, or closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn http_sessions_are_owned_and_not_enumerable() {
        if std::env::var("WEBRAIN_HTTP_TOKEN").is_ok_and(|v| !v.trim().is_empty()) {
            return;
        }
        let state = std::sync::Arc::new(HttpState {
            sessions: tokio::sync::Mutex::new(Default::default()),
            loopback: true,
        });
        fn request(body: &str, sid: Option<&str>) -> String {
            let mut s = format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(sid) = sid {
                s.push_str(&format!("Mcp-Session-Id: {sid}\r\n"));
            }
            s.push_str("\r\n");
            s.push_str(body);
            s
        }
        fn header(resp: &str) -> String {
            resp.lines()
                .find_map(|l| {
                    l.strip_prefix("Mcp-Session-Id: ")
                        .map(|s| s.trim().to_string())
                })
                .expect("initialize must hand out a session id")
        }
        fn body_of(resp: &str) -> String {
            resp.split_once("\r\n\r\n")
                .map(|(_, b)| b.to_string())
                .unwrap_or_default()
        }
        async fn send(state: std::sync::Arc<HttpState>, body: &str, sid: Option<&str>) -> String {
            http_exchange(state, request(body, sid), std::time::Duration::from_secs(5)).await
        }
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let a = header(&send(state.clone(), init, None).await);
        let b = header(&send(state.clone(), init, None).await);
        assert_ne!(a, b);

        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"session","arguments":{"op":"list"}}}"#;
        let resp = send(state.clone(), list, Some(&a)).await;
        assert!(resp.starts_with("HTTP/1.1 200"), "own list must work");
        let body = body_of(&resp);
        assert!(body.contains(&a), "own session must be listed");
        assert!(
            !body.contains(&b),
            "another caller's session must not be listed"
        );

        let route = format!(
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"extract","arguments":{{"session_id":"{b}"}}}}}}"#
        );
        let resp = send(state.clone(), &route, Some(&a)).await;
        assert!(
            resp.starts_with("HTTP/1.1 404"),
            "cross-session routing must be refused"
        );

        let reopen = format!(
            r#"{{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{{"name":"session","arguments":{{"op":"open","session_id":"{b}","cdp_url":"http://127.0.0.1:1"}}}}}}"#
        );
        let resp = send(state.clone(), &reopen, Some(&a)).await;
        assert!(
            body_of(&resp).contains(r#""isError":true"#),
            "replacing another caller's session must be refused"
        );

        let close = format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"session","arguments":{{"op":"close","session_id":"{b}"}}}}}}"#
        );
        let resp = send(state.clone(), &close, Some(&a)).await;
        let v: Value = serde_json::from_str(&body_of(&resp)).unwrap_or(Value::Null);
        let text = v
            .pointer("/result/content/0/text")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        assert!(
            text.contains(r#""closed":false"#),
            "closing another caller's session must be refused"
        );

        let own_child = r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"session","arguments":{"op":"open","session_id":"owned-child"}}}"#;
        let resp = send(state.clone(), own_child, Some(&a)).await;
        let v: Value = serde_json::from_str(&body_of(&resp)).unwrap_or(Value::Null);
        assert_eq!(
            v.pointer("/result/isError").and_then(|v| v.as_bool()),
            Some(false)
        );
        let resp = send(state.clone(), list, Some(&a)).await;
        assert!(
            body_of(&resp).contains("owned-child"),
            "owned child session must be listed"
        );
        let resp = send(state, list, Some(&b)).await;
        let body = body_of(&resp);
        assert!(
            resp.starts_with("HTTP/1.1 200"),
            "other caller's own session must remain usable"
        );
        assert!(
            body.contains(&b),
            "other caller's session must still belong to it"
        );
        assert!(!body.contains("owned-child"), "child session must not leak");
    }

    /// One raw HTTP exchange against `handle_http_conn`, with a client-side
    /// ceiling so a server that never answers fails the test instead of hanging it.
    async fn http_exchange(
        state: std::sync::Arc<HttpState>,
        req: String,
        read_timeout: std::time::Duration,
    ) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let _ = handle_http_conn(sock, state, read_timeout).await;
        });
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        c.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let got =
            tokio::time::timeout(std::time::Duration::from_secs(3), c.read_to_end(&mut out)).await;
        let _ = srv.await;
        if got.is_err() {
            return "CLIENT_TIMEOUT: server never answered".to_string();
        }
        String::from_utf8_lossy(&out).to_string()
    }

    /// A valid `initialize` sent with chunked framing used to be parsed as an
    /// empty body and answered `-32700 Parse error`.
    #[tokio::test(flavor = "multi_thread")]
    async fn http_reads_a_chunked_request_body() {
        if std::env::var("WEBRAIN_HTTP_TOKEN").is_ok_and(|v| !v.trim().is_empty()) {
            return;
        }
        let state = std::sync::Arc::new(HttpState {
            sessions: tokio::sync::Mutex::new(Default::default()),
            loopback: true,
        });
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{len:x}\r\n{body}\r\n0\r\n\r\n",
            len = body.len(),
            body = body
        );
        let resp = http_exchange(state, req, std::time::Duration::from_secs(5)).await;
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert!(
            resp.to_lowercase().contains("mcp-session-id:"),
            "chunked initialize must hand out a session id: {resp}"
        );
        assert!(!resp.contains("Parse error"), "{resp}");
    }

    /// A client that sends half a request used to hold its task forever.
    #[tokio::test(flavor = "multi_thread")]
    async fn http_stalled_request_is_timed_out() {
        if std::env::var("WEBRAIN_HTTP_TOKEN").is_ok_and(|v| !v.trim().is_empty()) {
            return;
        }
        let state = std::sync::Arc::new(HttpState {
            sessions: tokio::sync::Mutex::new(Default::default()),
            loopback: true,
        });
        let req = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{".to_string();
        let resp = http_exchange(state, req, std::time::Duration::from_millis(200)).await;
        assert!(
            resp.starts_with("HTTP/1.1 408"),
            "stalled request must time out: {resp}"
        );
    }

    #[test]
    fn dead_socket_detection() {
        // Socket death → drop the cached backend so the next call reconnects.
        assert!(is_connection_error(&json!(
            {"status":"error","message":"os error 10054: An existing connection was forcibly closed by the remote host"}
        )));
        assert!(is_connection_error(&json!(
            {"status":"error","message":"connection reset by peer"}
        )));
        assert!(is_connection_error(&json!(
            {"status":"error","message":"the stream closed before message completed"}
        )));
        // The two shapes webrain itself emits after a browser kill. "channel closed"
        // shares no phrase with "connection closed", which is the regression this pins.
        assert!(is_connection_error(&json!(
            {"status":"error","message":"CDP write failed: channel closed"}
        )));
        assert!(is_connection_error(&json!(
            {"status":"error","message":"CDP command Target.getTargets timed out after 30s"}
        )));
        // Tool-level errors / success → keep the session.
        assert!(!is_connection_error(&json!(
            {"status":"error","message":"no element at index 3"}
        )));
        assert!(!is_connection_error(&json!({"status":"ok","result":1})));
    }

    #[test]
    fn retry_never_repeats_a_mutation() {
        // The retry exists for a socket that died between call and reply. A
        // click that LANDED with its reply lost must not run twice, so anything
        // that writes is out — the two lists below are disjoint on purpose.
        for read in [
            "webrain_navigate",
            "webrain_extract",
            "webrain_observe",
            "webrain_fetch_http",
            "webrain_screenshot",
        ] {
            assert!(retry_after_dead_socket(read), "{read} should be retried");
        }
        for write in [
            "webrain_click",
            "webrain_interact",
            "webrain_download",
            "webrain_setcookies",
            "webrain_upload",
            "webrain_eval",
        ] {
            assert!(
                !retry_after_dead_socket(write),
                "{write} must not be retried — it can have a side effect"
            );
        }
    }

    #[test]
    fn every_advertised_tool_is_in_the_reference_page() {
        // `list_tools()` is what an MCP client sees; docs/reference/tools.mdx is
        // the only place a human reads what a tool does. A tool added to one and
        // not the other is invisible — this fails instead of drifting.
        const DOC: &str = include_str!("../../docs/reference/tools.mdx");
        let advertised = tools::list_tools();
        let missing: Vec<String> = advertised
            .iter()
            .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
            .filter(|n| !DOC.contains(n))
            .map(String::from)
            .collect();
        assert!(
            missing.is_empty(),
            "advertised but absent from docs/reference/tools.mdx: {missing:?}"
        );
    }

    // ── vault CDP target ─────────────────────────────────────────────────────
    // The regression this pins: `save_state` / `restore_state` / `login` built
    // `http://127.0.0.1:{port}` unconditionally, so a caller who brought their
    // own browser got "cannot connect to http://127.0.0.1:9222" -- the ops could
    // not address the endpoint they were handed.

    // ── inline state (phase 4: the whole profile, not just the jar) ──────────

    #[test]
    fn inline_state_requested_is_opt_in_and_boolean() {
        // Opt-in: absent or any non-boolean keeps the historical file write, so
        // an existing caller is unchanged.
        assert!(!inline_state_requested(&json!({})));
        assert!(!inline_state_requested(&json!({"inline": "true"})));
        assert!(!inline_state_requested(&json!({"inline": false})));
        assert!(inline_state_requested(&json!({"inline": true})));
    }

    #[test]
    fn inline_state_accepts_only_an_object() {
        // `restore_state` reads `cookies` and `localStorage` off this value, so a
        // scalar or array would restore nothing and still answer `ok`.
        assert_eq!(
            inline_state(&json!({"payload": {"cookies": [], "localStorage": {}}})),
            Some(json!({"cookies": [], "localStorage": {}}))
        );
        assert_eq!(inline_state(&json!({"payload": "junk"})), None);
        assert_eq!(inline_state(&json!({"payload": [1, 2]})), None);
        assert_eq!(inline_state(&json!({})), None);
    }

    /// The shared executor answers a usage error before touching CDP, so it is
    /// testable without a browser (and reachable from `tools::call_tool`).
    #[tokio::test]
    async fn state_tool_requires_service_and_profile() {
        let v = state_tool(
            "webrain_save_state",
            &json!({"service": "", "profile": "p"}),
        )
        .await;
        assert_eq!(v["status"], "error");
        assert!(
            v["message"]
                .as_str()
                .unwrap_or("")
                .contains("service and profile required")
        );
    }

    #[tokio::test]
    async fn state_tool_rejects_path_like_service_and_profile() {
        for (service, profile) in [
            ("../x", "p"),
            ("svc", "../../x"),
            ("C:\\x", "p"),
            ("a/b", "p"),
            ("svc", "a:b"),
            ("svc", "nul\0x"),
        ] {
            let v = state_tool(
                "webrain_save_state",
                &json!({"service": service, "profile": profile}),
            )
            .await;
            assert_eq!(v["status"], "error");
            assert!(
                v["message"]
                    .as_str()
                    .unwrap_or("")
                    .contains("single path component"),
                "unexpected error for {service:?}/{profile:?}: {}",
                v["message"]
            );
        }
    }

    #[test]
    fn vault_cdp_target_prefers_the_callers_endpoint() {
        let args = json!({"cdp_url": "wss://chrome.browserless.io?token=x"});
        assert_eq!(
            vault_cdp_target(&args, 9222),
            "wss://chrome.browserless.io?token=x"
        );
    }

    #[test]
    fn vault_cdp_target_falls_back_to_loopback() {
        // Absent, blank, or a non-string is NOT an endpoint, so the historical
        // loopback form stays -- it is the only correct target when this worker
        // launched its own Chrome.
        assert_eq!(vault_cdp_target(&json!({}), 9222), "http://127.0.0.1:9222");
        assert_eq!(
            vault_cdp_target(&json!({"cdp_url": "   "}), 9222),
            "http://127.0.0.1:9222"
        );
        assert_eq!(
            vault_cdp_target(&json!({"cdp_url": 42}), 9222),
            "http://127.0.0.1:9222"
        );
    }

    #[test]
    fn vault_cdp_target_trims_a_pasted_endpoint() {
        // These arrive pasted from a provider's dashboard, whitespace included.
        assert_eq!(
            vault_cdp_target(&json!({"cdp_url": "  ws://host:9222  "}), 9222),
            "ws://host:9222"
        );
    }

    #[test]
    fn caller_cdp_treats_a_blank_value_as_no_endpoint() {
        // The gateway clears its own-worker guard on this answer, so "present"
        // has to mean "we can dial it" -- a `"  "` that counted as an endpoint
        // would turn a no-op into a destination.
        assert_eq!(caller_cdp(&json!({"cdp_url": "   "})), None);
        assert_eq!(caller_cdp(&json!({"cdp_url": 42})), None);
        assert_eq!(caller_cdp(&json!({})), None);
        assert_eq!(
            caller_cdp(&json!({"cdp_url": " ws://host:9222 "})),
            Some("ws://host:9222".to_string())
        );
    }

    // ── shared-instance guard ────────────────────────────────────────────────
    // Exercises the REAL predicate the dispatcher uses — fold the umbrella, then
    // test both names — rather than asserting on the list. The regression this
    // pins: `webrain_session(op=list)` folds to `webrain_list_sessions`, which no
    // list of stateful executor names contained, so it was served on a shared
    // worker and enumerated every tenant's sessions.

    #[test]
    fn shared_instance_guard_refuses_every_session_op() {
        let guarded = |name: &str, args: Value| {
            let folded = tools::map_surface(name, &args)
                .map(|(n, _)| n.to_string())
                .unwrap_or_else(|| name.to_string());
            is_stateful(&folded) || is_stateful(name)
        };

        // Every op of the umbrella, including the ones whose folded name is in no
        // list. Refusing the umbrella is what makes this fail closed: a ninth op
        // added upstream is guarded the day it ships.
        for op in [
            "open",
            "close",
            "list",
            "cookies",
            "setcookies",
            "save_state",
            "restore_state",
            "profiles",
            "login",
            "close_launch",
        ] {
            assert!(
                guarded("webrain_session", json!({"op": op})),
                "session(op={op}) must be refused on a shared instance"
            );
        }

        // The direct legacy spellings that this predicate covers. `webrain_open_session`
        // / `webrain_close_session` / `webrain_list_sessions` are ALSO answered by
        // the outer HTTP layer's session map and guarded by a match arm there; the
        // family check in `is_stateful` now refuses their names here too, so the
        // two layers agree instead of relying on one.
        for name in ["webrain_profiles", "webrain_launch", "webrain_login"] {
            assert!(guarded(name, json!({})), "{name} must be refused");
        }

        // The direct legacy spellings: a raw MCP client (or `webrain tool`) can
        // name any of these without going through the umbrella, so the guard has
        // to know the executor names too. The session family is covered by
        // `family_of`; save_state/restore_state are listed literally because they
        // have no family arm.
        for name in [
            "webrain_cookies",
            "webrain_setcookies",
            "webrain_open_session",
            "webrain_close_session",
            "webrain_list_sessions",
            "webrain_save_state",
            "webrain_restore_state",
            "webrain_close_launch",
        ] {
            assert!(guarded(name, json!({})), "{name} must be refused");
        }

        // Stateless tools stay reachable, or the shared pool serves nothing.
        for name in [
            "webrain_scrape",
            "webrain_search",
            "webrain_guide",
            "webrain_pdf",
        ] {
            assert!(!guarded(name, json!({})), "{name} must stay available");
        }
    }

    // ── HTTP bind guard ───────────────────────────────────────────────────
    // The predicate decides whether an unauthenticated listener is survivable, so
    // the addresses that look loopback-ish but are not get pinned here.

    #[test]
    fn bind_is_loopback_only_for_loopback_literals() {
        for addr in [
            "127.0.0.1:9223",
            "127.0.0.5:9223",
            "[::1]:9223",
            "localhost:9223",
        ] {
            assert!(bind_is_loopback(addr), "{addr} must count as loopback");
        }

        // `0.0.0.0` and `[::]` bind EVERY interface — the exact mistake this guard
        // exists to catch, and the shape docker-compose has to opt out of explicitly.
        // An unresolved name is not assumed to be loopback for the same reason.
        for addr in [
            "0.0.0.0:9223",
            "[::]:9223",
            "192.168.1.10:9223",
            "webrain.internal:9223",
            "example.com:9223",
            "",
        ] {
            assert!(
                !bind_is_loopback(addr),
                "{addr} must NOT count as loopback (it is exposed or unresolvable)"
            );
        }
    }

    // ── Host/Origin guard (DNS rebinding / cross-origin POST) ─────────────
    // The gate decides whether an unauthenticated loopback listener may serve a
    // request; a local client sends no Origin, a page in a local browser sends a
    // loopback one, and a remote page must not get through at all.

    #[test]
    fn request_authority_keeps_local_clients_and_refuses_cross_origin() {
        assert!(request_authority_allowed(
            true,
            false,
            None,
            Some("127.0.0.1:9223")
        ));
        assert!(request_authority_allowed(
            true,
            false,
            Some("http://localhost:3080"),
            Some("localhost:9223")
        ));
        assert!(!request_authority_allowed(true, false, Some("null"), None));
        assert!(authority_is_loopback("[::1]:9223"));

        // A remote page (or DNS rebinding) that routed its request to loopback is
        // refused — Origin, Host, or both.
        assert!(!request_authority_allowed(
            true,
            false,
            Some("https://evil.example"),
            Some("127.0.0.1:9223")
        ));
        assert!(!request_authority_allowed(
            true,
            false,
            None,
            Some("evil.example:9223")
        ));
        // `localhost.evil.example` is a domain, not localhost.
        assert!(!authority_is_loopback("http://localhost.evil.example"));

        // Authenticated or deliberately exposed listeners keep today's behaviour.
        assert!(request_authority_allowed(
            true,
            true,
            Some("https://evil.example"),
            None
        ));
        assert!(request_authority_allowed(
            false,
            false,
            Some("https://evil.example"),
            Some("api.internal:9223")
        ));
    }

    // ── HTTP bearer auth ──────────────────────────────────────────────────
    // The gate is split so the env read is the only impure part. Every test
    // below passes the expected token in; nothing here calls set_var, because
    // tests share one process and an env mutation would leak into a sibling
    // test (and flake under the parallel harness). Assertions stay on
    // truthiness/shape — a failing assertion must never print a credential.

    #[test]
    fn auth_is_open_when_no_token_is_configured() {
        // The contract this must preserve: no configuration ⇒ no auth. Blank and
        // whitespace-only count as unset, otherwise a stray `WEBRAIN_HTTP_TOKEN=`
        // line in a deploy manifest would lock out every caller.
        assert!(bearer_allows(None, None), "unset + no header must pass");
        assert!(bearer_allows(Some(""), None), "empty must pass");
        assert!(
            bearer_allows(Some("   "), None),
            "whitespace-only must pass"
        );
        // ...and a caller that sends a header anyway is not punished for it.
        assert!(bearer_allows(None, Some("Bearer whatever")));
        assert!(bearer_allows(Some(""), Some("Bearer whatever")));
    }

    #[test]
    fn auth_is_enforced_when_token_is_set() {
        let expected = "unit-test-secret";

        // Correct token, in each shape a real client emits.
        assert!(bearer_allows(
            Some(expected),
            Some("Bearer unit-test-secret")
        ));
        assert!(bearer_allows(
            Some(expected),
            Some("bearer unit-test-secret")
        ));
        assert!(bearer_allows(
            Some(expected),
            Some("BEARER unit-test-secret")
        ));
        assert!(
            bearer_allows(Some(expected), Some("Bearer   unit-test-secret ")),
            "header padding is not part of the secret"
        );
        // Unset vs blank on the CONFIG side, with a real header present.
        assert!(bearer_allows(Some("  "), Some("Bearer unit-test-secret")));

        // Rejections.
        assert!(!bearer_allows(Some(expected), None), "header missing");
        assert!(!bearer_allows(Some(expected), Some("")), "header empty");
        assert!(
            !bearer_allows(Some(expected), Some("Bearer")),
            "scheme, no credential"
        );
        assert!(
            !bearer_allows(Some(expected), Some("Bearer unit-test-secrxt")),
            "same length, one byte differs"
        );
        assert!(
            !bearer_allows(Some(expected), Some("Bearer unit-test-secret-x")),
            "longer"
        );
        assert!(
            !bearer_allows(Some(expected), Some("Bearer unit-test-secre")),
            "shorter"
        );
        assert!(
            !bearer_allows(Some(expected), Some("unit-test-secret")),
            "Bearer scheme required"
        );
        assert!(
            !bearer_allows(Some(expected), Some("Basic unit-test-secret")),
            "wrong scheme"
        );
        assert!(
            !bearer_allows(Some(expected), Some("Bearer Unit-Test-Secret")),
            "token is case-sensitive"
        );
    }

    #[test]
    fn bearer_header_parse_is_scheme_folded_but_value_exact() {
        // Length/shape only — the extracted credential is never asserted on.
        assert_eq!(bearer_token("Bearer abc").map(str::len), Some(3));
        assert_eq!(
            bearer_token("BEARER   abc ").map(str::len),
            Some(3),
            "trimmed"
        );
        assert!(bearer_token("bearer abc").is_some());
        assert!(
            bearer_token("Bearer").is_none(),
            "no credential after the scheme"
        );
        assert!(
            bearer_token("Basic abc").is_none(),
            "only the Bearer scheme"
        );
        assert!(bearer_token("").is_none());
    }

    #[test]
    fn token_compare_is_length_gated_and_byte_exact() {
        // Why this is not `==`: a plain comparison short-circuits at the first
        // differing byte, so a wrong first byte answers faster than a wrong last
        // byte and the response time leaks the shared prefix. That property is
        // structural (`token_eq` never returns early inside the loop) and cannot
        // be asserted reliably by timing in CI — so this pins the OBSERVABLE
        // contract the constant-time loop must still satisfy.
        assert!(token_eq(b"abc", b"abc"));
        assert!(token_eq(b"", b""));
        assert!(!token_eq(b"abc", b"xbc"), "first byte differs");
        assert!(!token_eq(b"abc", b"abx"), "last byte differs");
        // Length gating: a prefix must not be accepted by a truncated compare.
        assert!(
            !token_eq(b"abc", b"abcd"),
            "expected is a prefix of the token"
        );
        assert!(
            !token_eq(b"abc", b"ab"),
            "token is a prefix of the expected"
        );
        assert!(!token_eq(b"", b"a"), "empty vs non-empty");
    }

    fn blank_pdf() -> Vec<u8> {
        let objects = [
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> /Contents 4 0 R >>\nendobj\n",
            "4 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n",
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for object in objects {
            offsets.push(out.len());
            out.extend_from_slice(object.as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[tokio::test]
    async fn mcp_pdf_extract_marks_scanned_pdf_for_ocr() {
        let dir = std::env::temp_dir().join(format!("webrain-mcp-pdf-ocr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("blank.pdf");
        std::fs::write(&path, blank_pdf()).unwrap();
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "pdf",
                "arguments": {"op": "extract", "path": path.to_string_lossy()}
            }
        });
        let mut backend = None;
        let reply = handle_tools_call(&msg, &mut backend, None).await;
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        let out: Value = serde_json::from_str(text).unwrap();
        assert_eq!(out["status"], "ok", "{out}");
        assert_eq!(out["results"][0]["ocr_needed"], true, "{out}");
        assert_eq!(reply["result"]["isError"], json!(false), "{reply}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_pdf_unknown_op_is_still_an_error() {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {"name": "pdf", "arguments": {"op": "extractt"}}
        });
        let mut backend = None;
        let reply = handle_tools_call(&msg, &mut backend, None).await;
        assert_eq!(reply["result"]["isError"], json!(true), "{reply}");
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("unknown pdf op"), "{text}");
    }

    #[test]
    fn serp_preflight_respects_http_opt_out_and_bing_opt_in() {
        // Google and `all` cannot answer over plain HTTP: require a browser.
        assert_eq!(
            serp_browser_preflight("google", &[], false, false),
            (true, true)
        );
        assert_eq!(
            serp_browser_preflight("all", &[], false, false),
            (true, true)
        );
        // `http: true` is the hard opt-out, even for a page-only engine.
        assert_eq!(
            serp_browser_preflight("google", &[], true, false),
            (true, false)
        );
        assert_eq!(
            serp_browser_preflight("all", &[], true, false),
            (true, false)
        );
        // Bing is HTTP unless the caller opts into its browser pager.
        assert_eq!(
            serp_browser_preflight("bing", &[], false, false),
            (false, false)
        );
        assert_eq!(
            serp_browser_preflight("bing", &[], false, true),
            (false, true)
        );
        assert_eq!(
            serp_browser_preflight("bing", &[], true, true),
            (false, false)
        );
        // Wall-prone engines are HTTP-first: no pre-flight launch, but the
        // floor of "browser_required" stays false so a failed launch falls back.
        assert_eq!(
            serp_browser_preflight("yandex", &[], false, false),
            (false, false)
        );
        assert_eq!(
            serp_browser_preflight("baidu", &[], false, false),
            (false, false)
        );
        let google_set = vec!["google".to_string(), "bing".to_string()];
        assert_eq!(
            serp_browser_preflight("duckduckgo", &google_set, false, false),
            (true, true)
        );
        assert_eq!(
            serp_browser_preflight("duckduckgo", &google_set, true, false),
            (true, false)
        );
        let wall_set = vec!["yandex".to_string(), "bing".to_string()];
        assert_eq!(
            serp_browser_preflight("duckduckgo", &wall_set, false, false),
            (false, false)
        );
    }
}
