//! The `--features chat` half of `webrain chat`: a real Copilot session whose
//! model traffic goes to the user's key (`ProviderConfig`, BYOK) and whose tools
//! are *this binary* spawned as an MCP server (`webrain mcp`, stdio).
//!
//! Why self-attach instead of shipping tools: the 18 `webrain_*` tools already
//! exist and are maintained; the agent gets them as `webrain-webrain_*` with no
//! second implementation to drift. The child inherits this process's env, so
//! `CDP_URL`, the vault and the engine cache apply unchanged.
//!
//! ponytail: no REPL, no session resume — one prompt, one turn, an exit code.
//! Everything below is the smallest path through the SDK.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use copilot_sdk::rpc::UsageGetMetricsResult;
use copilot_sdk::session_events::ReasoningSummary;
use copilot_sdk::types::{
    CreateSessionFilesystemOptions, CreateSessionInstructionOptions, CreateSessionOptions,
    InfiniteSessionConfig, LargeToolOutputConfig, McpServerConfig, McpStdioServerConfig,
    MemoryConfiguration, NamedProviderConfig, PermissionRequestData, PermissionRequestKind,
    ProviderModelConfig, ResumeSessionOptions, SessionEventOptions, SessionInferenceOptions,
    SessionInteractionOptions, SessionPermissionOptions, SessionSkillOptions, SessionStateOptions,
    SessionToolOptions, SystemMessageConfig, ToolSearchConfig,
};
use copilot_sdk::{Client, ClientMode, ClientOptions, IndexMap, MessageOptions, ToolSet};

use copilot_sdk::handler::{
    AutoModeSwitchHandler, AutoModeSwitchResponse, ExitPlanModeHandler, ExitPlanModeResult,
    McpAuthHandler, McpAuthRequest, McpAuthResult, PermissionHandler, UserInputHandler,
};
use copilot_sdk::session::Session;
use copilot_sdk::types::{ExitPlanModeData, RequestId, SessionId};

use super::chat::Args;
use super::chat_tools;
use webrain_core::backends::cdp::CdpBackend;
use webrain_core::byok::{ChatProvider, SearchMode};

/// A missing runtime is a setup step, not a crash: this build embeds one only
/// with `--features chat-bundled`. The SDK's own error names the artifact it
/// looked for, so append the two ways to supply it.
fn runtime_hint() -> &'static str {
    if copilot_sdk::HAS_BUNDLED_CLI {
        ""
    } else {
        "\n\nthis build does not embed the Copilot runtime. Run `webrain install copilot` \
         to fetch it (or set COPILOT_CLI_PATH to a bundle you already have)."
    }
}

/// The session's system prompt, replacing the runtime's coding-agent default.
///
/// Two reasons to replace rather than append: the default is ~8k tokens about
/// writing code and editing repositories, which is both wrong for a scraping
/// agent and, measured on a real turn, half the per-turn prompt budget
/// (`systemTokens: 8048` against `toolDefinitionsTokens: 8080`) — enough to
/// exceed a small provider's per-minute quota before the question is asked.
fn system_prompt() -> String {
    let mut names: Vec<String> = webrain_mcp::tool_names();
    names.sort_unstable();
    // Spelled from `NAMES`, so a tool added to the list is described here too.
    let local = chat_tools::NAMES
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "You are webrain, a browser-automation and web-scraping agent. You answer \
         questions by driving a real browser through one tool server, `webrain`, \
         which exposes: {}.\n\n\
         How to work:\n\
         - Static HTML: `webrain_http` (no browser). Rendered/JS pages: `webrain_navigate`.\n\
         - Current facts: `web_search` then `web_fetch` on the urls it returns — on a\n\
         DeepSeek session both call DeepSeek's own Search and Fetch APIs, elsewhere they\n\
         use webrain's engines. Cite the url you read anything from.\n\
         - After every navigate, read the `challenge` field. A non-null challenge means \
         the page is gated, not loaded: say so instead of extracting it as content.\n\
         - Discover selectors with `webrain_observe`/`webrain_autoschema`; never guess them.\n\
         - Report only what a tool actually returned, and name the URL you read it from. \
         If a tool failed, say what failed. Never invent page content or prices.\n\
         - You also have local tools on this machine — {local} — rooted at the \
         directory `webrain chat` was started in. Use them when the user asks about \
         their own files or asks you to run something; a path outside that directory \
         is refused, and each one asks for permission before it runs. `run_shell` \
         is one-shot; `terminal` keeps a shell alive, so use it for anything \
         interactive or long-running.\n\
         - If the request is genuinely ambiguous and guessing would waste the turn, \
         ask one short question with `ask_user` (when that tool is available) \
         instead of guessing.\n\
         - The runtime's own tools (`bash`, `str_replace_editor`, `grep`, …) are \
         enabled too. Prefer the `webrain_*` and local tools above where they \
         apply: they carry the fences, a shell does not, and a built-in fetch \
         skips the proxy and the HTTP cache.\n\
         - Do not write files or edit the user's code unless they ask for it.\n\
         - Answer in prose, briefly, with the numbers and titles you found.",
        names.join(", ")
    )
}

/// Text and tool names gathered off the event stream, because `send_and_wait`
/// only returns the terminal event.
#[derive(Default)]
struct Collected {
    deltas: String,
    final_text: Option<String>,
    tools: Vec<String>,
}

/// What the runtime counted for the turn. Tokens and duration come from
/// `session.usage.getMetrics`; `nano_aiu` is GitHub's billing unit and is 0 on
/// a BYOK turn, where the provider bills the key directly.
#[derive(Default, Clone, Copy, PartialEq)]
pub(crate) struct Totals {
    pub(crate) input: i64,
    pub(crate) output: i64,
    pub(crate) requests: i64,
    pub(crate) api_ms: i64,
    pub(crate) nano_aiu: f64,
    /// The part of `input` that came from the prompt cache. Vendors bill it at a
    /// fraction of a fresh token, so a page that prices every input token at the
    /// cache-miss rate would overstate the cost of a long conversation badly.
    pub(crate) cached: i64,
}

impl Totals {
    pub(crate) fn tokens_per_sec(self) -> f64 {
        if self.api_ms <= 0 {
            return 0.0;
        }
        self.output as f64 / (self.api_ms as f64 / 1000.0)
    }
}

/// Sum every model the session used. One model per turn in practice, but a
/// tool that switches models would otherwise be under-reported.
pub(crate) fn totals_of(m: &UsageGetMetricsResult) -> Totals {
    let mut t = Totals {
        api_ms: m.total_api_duration_ms,
        nano_aiu: m.total_nano_aiu.unwrap_or(0.0),
        ..Default::default()
    };
    for metric in m.model_metrics.values() {
        t.input += metric.usage.input_tokens;
        t.output += metric.usage.output_tokens;
        t.cached += metric.usage.cache_read_tokens;
        t.requests += metric.requests.count;
    }
    t
}

/// One row of the CLI tool log. The runtime names an MCP tool
/// `webrain-webrain_serp` (the server prefix is noise in a log that is already
/// ours), our own tools arrive bare, and anything else bare is a built-in the
/// runtime ships — worth saying, because a built-in has no path fence.
fn tool_label(name: &str) -> String {
    let bare = name.trim_start_matches("webrain-");
    if bare.starts_with("webrain_") || chat_tools::NAMES.contains(&bare) {
        bare.to_string()
    } else {
        format!("{bare} (builtin)")
    }
}

/// The closing block: what it cost, how fast it ran. Written to stderr so the
/// answer on stdout stays pipeable.
fn render_usage(t: Totals, base: &str, model: &str) -> String {
    let cost = if t.nano_aiu > 0.0 {
        format!("{:.6} AIU", t.nano_aiu / 1e9)
    } else if let Some(usd) =
        super::chat_server::turn_cost(base, model, t.input, t.output, t.cached)
    {
        // The same table `/price` serves the page, so a turn reads one number in
        // both places instead of the page having money and the CLI saying n/a.
        if usd < 0.01 {
            format!("${usd:.5}")
        } else {
            format!("${usd:.3}")
        }
    } else {
        "n/a (BYOK: your provider bills the key)".to_string()
    };
    // The cache share belongs on this line: a long conversation is cheap or
    // expensive almost entirely by how much of `in` the provider served from its
    // prompt cache, and the number was already computed for the cost estimate.
    let hit = if t.input > 0 {
        format!("{}%", t.cached * 100 / t.input)
    } else {
        "—".to_string()
    };
    format!(
        "tokens  {} in / {} out · {} cached · {:.1} tok/s\nmodel   {} · {} request{} · {:.1} s API\ncost    {}",
        t.input,
        t.output,
        hit,
        t.tokens_per_sec(),
        model,
        t.requests,
        if t.requests == 1 { "" } else { "s" },
        t.api_ms as f64 / 1000.0,
        cost
    )
}

/// Reads the first string present among several key spellings: event payloads
/// are untyped JSON and the exact key differs between event kinds (and has
/// moved between SDK releases before).
fn first_str<'a>(data: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| data.get(*k).and_then(|v| v.as_str()))
}

/// Without `--yes`: reads, navigation and MCP calls run; a shell command, a
/// file write, or a permission category we do not recognise is the agent
/// reaching outside the web, and a human should see it. `Unknown` is denied on
/// purpose — the SDK only says "the CLI sent a `kind` we do not model", and
/// blanket-allowing a category nobody has defined is how a gate stops gating.
/// An absent `kind` stays allowed: the CLI omits it for ordinary tool calls,
/// so denying it would block every `webrain_*` call.
fn not_destructive(d: &PermissionRequestData) -> bool {
    if d.managed_approval_required == Some(true) {
        return false;
    }
    !matches!(
        d.kind,
        Some(PermissionRequestKind::Shell)
            | Some(PermissionRequestKind::Write)
            | Some(PermissionRequestKind::Unknown)
    )
}

/// `a, b ,,c` → `["a", "b", "c"]`: the list a person types into one box.
fn allowlist(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Leaving plan mode is a question with the plan's own actions as its answers.
///
/// 2.0.1 documents the unset behaviour as `requestExitPlanMode: false` — the
/// runtime never asks — so without this the agent cannot ask to leave and the
/// human's `/mode` is the only way out.
struct PlanAsk(Arc<crate::chat_server::WebInput>);

#[async_trait::async_trait]
impl ExitPlanModeHandler for PlanAsk {
    async fn handle(
        &self,
        _session: SessionId,
        _request: Option<RequestId>,
        data: ExitPlanModeData,
    ) -> ExitPlanModeResult {
        let mut actions = data.actions.clone();
        if actions.is_empty() {
            actions.push(if data.recommended_action.trim().is_empty() {
                "leave plan mode".to_string()
            } else {
                data.recommended_action.clone()
            });
        }
        let summary = data.summary.trim();
        let question = if summary.is_empty() {
            "leave plan mode?".to_string()
        } else {
            format!("leave plan mode?\n\n{summary}")
        };
        match self.0.ask(question, Some(actions)).await {
            Some((answer, _)) if !answer.trim().is_empty() => ExitPlanModeResult {
                approved: true,
                selected_action: Some(answer),
                feedback: None,
            },
            // No answer, or the runtime's own escape hatch: leave it in plan mode.
            _ => ExitPlanModeResult::default(),
        }
    }
}

/// A rate limit can drop the turn or fall back to the auto model. Without a
/// handler the SDK sends `requestAutoModeSwitch: false`, so the fallback never
/// happens and the turn just fails.
struct AutoAsk(Arc<crate::chat_server::WebInput>);

#[async_trait::async_trait]
impl AutoModeSwitchHandler for AutoAsk {
    async fn handle(
        &self,
        _session: SessionId,
        error_code: Option<String>,
        retry_after_seconds: Option<f64>,
    ) -> AutoModeSwitchResponse {
        let mut why = error_code.unwrap_or_else(|| "rate limited".to_string());
        if let Some(s) = retry_after_seconds {
            why.push_str(&format!(" · resets in {s:.0}s"));
        }
        let question = format!("{why} — retry with the auto model?");
        match self
            .0
            .ask(
                question,
                Some(vec!["auto model".to_string(), "no".to_string()]),
            )
            .await
        {
            Some((answer, _)) if answer.eq_ignore_ascii_case("auto model") => {
                AutoModeSwitchResponse::Yes
            }
            _ => AutoModeSwitchResponse::No,
        }
    }
}

/// MCP OAuth with no token to hand over: the page's own sign-in card and
/// `POST /mcp/oauth` are what obtain credentials, not this handler.
///
/// Installing it at all is the point — the runtime gates OAuth delegation on
/// registered interest and the SDK registers `mcp.oauth_required` only for a
/// session that carries an [`McpAuthHandler`]. Declining here lets the runtime
/// fall through to its `needs-auth` path while the event still reaches the
/// reader and the page. One-shot `webrain chat` does not install it, so a CLI
/// turn keeps the runtime's non-interactive reconnect behaviour untouched.
struct NoMcpAuth;

#[async_trait::async_trait]
impl McpAuthHandler for NoMcpAuth {
    async fn handle(
        &self,
        _session: SessionId,
        _request_id: RequestId,
        _request: McpAuthRequest,
    ) -> McpAuthResult {
        McpAuthResult::Cancelled
    }
}

/// The create config, re-expressed as a resume config.
///
/// Copying from the one we just built is deliberate: a resume that re-derives its
/// groups is a resume that can quietly differ from the session it restores.
fn resume_options(id: SessionId, c: &CreateSessionOptions) -> ResumeSessionOptions {
    let mut r = ResumeSessionOptions::new(id);
    r.model = c.model.clone();
    r.system_message = c.system_message.clone();
    r.working_directory = c.working_directory.clone();
    r.enable_config_discovery = c.enable_config_discovery;
    r.inference = c.inference.clone();
    r.events = c.events.clone();
    r.state = c.state.clone();
    r.tools = c.tools.clone();
    r.skills = c.skills.clone();
    r.mcp = c.mcp.clone();
    // These two have resume-specific twins rather than a shared type, so each
    // field we set on the create side is copied across by name.
    let mut fs = copilot_sdk::types::SessionFilesystemOptions::new();
    if let Some(t) = c.filesystem.track_file_changes {
        fs = fs.with_track_file_changes(t);
    }
    r.filesystem = fs;
    let mut ins = copilot_sdk::types::SessionInstructionOptions::new();
    if let Some(t) = c.instructions.organization_text.clone() {
        ins = ins.with_organization_text(t);
    }
    r.instructions = ins;
    r.hooks = c.hooks.clone();
    r.permissions = c.permissions.clone();
    r.interaction = c.interaction.clone();
    r.github = c.github.clone();
    r
}

/// Ground `prompt` with webrain's own engines and return the prompt to send.
/// `http_only`: no browser needed for auto (duckduckgo + bing over pooled
/// HTTP), and a chat turn should not pay a Chrome launch.
async fn serp_grounding(prompt: &str) -> anyhow::Result<String> {
    let opts = webrain_core::serp::SerpOpts {
        query: prompt.to_string(),
        limit: 5,
        http_only: true,
        ..Default::default()
    };
    let resp: webrain_core::serp::SerpResponse =
        webrain_core::serp::serp_search(&opts, None::<&CdpBackend>).await?;
    let block = webrain_core::serp::grounding_block("webrain serp", prompt, &resp.results);
    if !block.is_empty() {
        eprintln!(
            "· search · {} results ({})",
            resp.results.len(),
            resp.engine
        );
    }
    Ok(format!("{block}\nQuestion: {prompt}"))
}

/// Name of the search mechanism, for the `· search ·` line.
fn mode_label(mode: SearchMode) -> &'static str {
    match mode {
        SearchMode::OpenAiResponses => "openai web_search",
        SearchMode::AnthropicTool => "anthropic web_search",
        SearchMode::GeminiGrounding => "gemini google_search",
        SearchMode::DeepSeekApi => "deepseek search",
        SearchMode::ModelVariant => "openrouter :online",
        SearchMode::WebrainSerp => "webrain serp",
        SearchMode::Off => "off",
    }
}

/// The allowlist the session is created with, in the runtime's wire form
/// (`builtin:` / `mcp:` / `custom:`). Pure, so its shape is testable without
/// starting a runtime.
///
/// `builtin:*` is the whole point. The namespace existed all along and was never
/// referenced, so the runtime's own tools were filtered out of every session:
/// `ask_user` (nothing could reach the `WebInput` handler `--serve` installs),
/// `skill` (the registered skill directories had no reader), and the host-side
/// tools a coding agent expects — `bash`, `str_replace_editor`, `grep`, and the
/// rest of `BUILTIN_TOOLS_ISOLATED`. Naming them one by one would go stale the
/// first time the runtime adds a tool, which is exactly how `ask_user` and
/// `skill` went missing; the wildcard cannot.
///
/// The safety gate is not this list. Every built-in still raises a permission
/// request: `not_destructive` refuses a shell or a file write unless `--yes`,
/// and `--serve` asks the page. What the wildcard does cost is the path fence
/// `chat_tools` builds — a built-in `bash` runs anywhere the process can — so
/// the prompt tells the model to prefer the fenced tools.
///
/// `allow_agents` gates the three agent-definition built-ins. They were already
/// named in the hide list below but never added here, so delegation could spawn
/// (`task`) and could not look at what it spawned: `list_agents` was excluded
/// whether the switch was on or off. `validate_name` only checks the shape of a
/// name, so a runtime that lacks one ignores it rather than failing the session.
pub(crate) fn tool_filter(allow_agents: bool) -> Vec<String> {
    let mut allowed = webrain_mcp::tool_names()
        .iter()
        .fold(ToolSet::new(), |set, n| {
            set.add_mcp(&format!("webrain-{n}"))
                .expect("tool_names() are runtime-valid names")
        });
    // The agent's own tools are not MCP tools: without their names here the
    // allowlist hides them from the model as surely as never registering them.
    for name in chat_tools::NAMES {
        allowed = allowed
            .add_custom(name)
            .expect("chat_tools::NAMES are runtime-valid names");
    }
    // Every other server the runtime has attached — `filesystem`, whatever the
    // user added from the MCP tab. Naming `webrain` alone made "connected" a lie:
    // the runtime listed the server, then reported every one of its tools as
    // `Disabled tools: filesystem-…`, so no model could ever call one. The
    // wildcard is the only form that survives a server the user adds later, and
    // the schemas stay deferred by `with_search` below, so the cost is per call
    // rather than per request. Write-capable tools are still gated: every call
    // raises a permission request the page answers.
    allowed = allowed
        .add_mcp("*")
        .expect("the runtime accepts a wildcard server name");
    // The four built-ins we actually use, not `builtin:*`.
    //
    // Measured 2026-11-07 against the same one-word prompt: the wildcard costs
    // 6 972 input tokens, because it sends a schema for every runtime built-in —
    // `bash`, `view`, `edit`, `write`, `glob`, `grep`, `sql`, the agent tools and
    // more — and `chat_tools` already provides the file and shell ones behind
    // `chat_hooks::Fence`. `add_builtin` validates the name's shape, so a typo
    // here is an error rather than a silently missing tool.
    let mut builtins = vec!["task", "task_complete", "ask_user", "skill"];
    // The runtime serves these itself — the page already renders their output
    // (the todo rail, the inbox, the plan board) and none of them has an
    // equivalent among the `chat_tools` set. Withholding them was the reason the
    // todo list the assistant is told to keep never appeared: `task_complete`
    // reports a step, `update_todo` is what writes the table it reads.
    builtins.extend([
        "update_todo",
        "context_board",
        "read_inbox",
        "send_inbox",
        "manage_schedule",
        "session_store_sql",
        "fetch_copilot_cli_documentation",
    ]);
    // Delegation is only half a feature without these: `task` spawns a worker,
    // and nothing could list the definitions it picks from, read one, or write
    // one. The hide list in `connect` already names them for the off case.
    if allow_agents {
        builtins.extend(["read_agent", "write_agent", "list_agents"]);
    }
    for name in builtins {
        allowed = allowed
            .add_builtin(name)
            .expect("these built-ins exist in the runtime");
    }
    allowed.into_vec()
}

/// When the runtime rewrites history instead of letting the window fill.
///
/// Unset leaves the runtime's own numbers (documented as 0.80 background /
/// 0.95 blocking) alone. A value moves both together, 15 points apart, because
/// they are one decision: if the blocking threshold is not above the background
/// one, the background pass never gets to finish and every turn blocks.
fn infinite_sessions(args: &Args) -> InfiniteSessionConfig {
    let mut cfg = InfiniteSessionConfig::new().with_enabled(args.serve);
    if let Some(pct) = args.compact_at {
        let start = f64::from(pct.min(80)) / 100.0;
        cfg = cfg
            .with_background_compaction_threshold(start)
            .with_buffer_exhaustion_threshold((f64::from(pct) + 15.0).min(95.0) / 100.0);
    }
    cfg
}

/// Build the runtime client and the session in one place, so the one-shot turn
/// (`run`) and `--serve` cannot drift apart: same provider config, same tool
/// allowlist, same isolation. `permission` overrides the policy handler — the
/// web UI answers prompts instead of the CLI's `not_destructive` policy.
pub(crate) async fn connect(
    args: &Args,
    provider: &ChatProvider,
    permission: Option<Arc<dyn PermissionHandler>>,
    // `ask_user`: without a handler the runtime puts `requestUserInput: false`
    // on the wire and a turn that asks a question just blocks until its timeout.
    // The concrete type, not the trait object: plan mode and auto mode are the
    // same card, so they need the same `ask`.
    web: Option<Arc<crate::chat_server::WebInput>>,
    // A name is what makes the runtime persist the session from creation, so it
    // can be listed and resumed before its first turn. `None` for the one-shot
    // command, which must leave no state behind.
    name: Option<String>,
    // `Some(id)`: resume that runtime session instead of creating one. Everything
    // else is built exactly as for a create, which is the point.
    resume: Option<SessionId>,
) -> anyhow::Result<(Client, Session)> {
    let exe = std::env::current_exe()?;

    // Self-attach: server key `webrain`, so tools surface as
    // `webrain-webrain_navigate` etc. Env is inherited (no `env` entries), which
    // is what makes CDP_URL / the vault / the engine cache agree with the CLI.
    let mut servers: IndexMap<String, McpServerConfig> = IndexMap::new();
    servers.insert(
        "webrain".to_string(),
        McpServerConfig::Stdio(McpStdioServerConfig {
            command: exe.to_string_lossy().into_owned(),
            args: vec!["mcp".to_string()],
            // Ten minutes, not the runtime's default: `webrain_crawl` and
            // `webrain_batch` legitimately run for minutes, and a call killed at
            // the default reports as a failed tool with no result.
            timeout: Some(600_000),
            ..Default::default()
        }),
    );

    // 2.0.1 splits the old `ProviderConfig`: the endpoint is a
    // `NamedProviderConfig` and the model's caps moved to `ProviderModelConfig`
    // — including the two token limits this block exists for.
    let mut endpoint = NamedProviderConfig::new("webrain", provider.base_url.clone())
        .with_provider_type(provider.provider_type);
    if let Some(k) = provider.bearer_token() {
        endpoint = endpoint.with_api_key(k);
    }
    // The runtime's default asks the provider for a 64k-token completion. That
    // is a *reservation* in some billing models: measured on a real turn,
    // OpenRouter refused a request outright ("you requested up to 64000 tokens,
    // but can only afford 171"). A chat answer does not need 64k.
    let model_cfg = ProviderModelConfig::new(&provider.model, "webrain")
        .with_model_id(provider.model.clone())
        .with_max_output_tokens(i64::from(args.max_output_tokens.unwrap_or(4096)));
    // Whether the model can be shown a picture, when its own catalogue says so.
    // Without this the runtime has no declaration to check, and a `view_image`
    // result goes to a model that was never told images are allowed. Declared
    // only on a vendor answer: inventing `true` would break a text-only model's
    // every request, and inventing `false` hides the one feature this is for.
    //
    // Through the wire shape rather than `with_capabilities`: the SDK's override
    // types live in a `pub(crate)` module, so an external crate cannot name them
    // — but the field is public and `Serialize`/`Deserialize` is derived, so the
    // documented JSON is the one path that works.
    let model_cfg = match super::chat_server::model_vision(&provider.base_url, &provider.model) {
        Some(v) => {
            let mut wire = serde_json::to_value(&model_cfg).unwrap_or_default();
            wire["capabilities"] = serde_json::json!({ "supports": { "vision": v } });
            serde_json::from_value(wire).unwrap_or(model_cfg)
        }
        None => model_cfg,
    };
    // Only when the user asked: the runtime already knows the model's real
    // limit, and overriding it upward makes a small-context model reject the
    // prompt as too long.
    let model_cfg = match args.max_prompt_tokens {
        Some(n) => model_cfg.with_max_prompt_tokens(n),
        None => model_cfg,
    };
    let mut inference = SessionInferenceOptions::new()
        .with_providers(vec![endpoint])
        .with_default_provider("webrain")
        .with_models(vec![model_cfg])
        // A turn that reads three files stops being three round-trips. On by
        // default: it only ever shortens the turn, and 2.0.1 is where the
        // option exists at all.
        .with_allow_multiple_tool_calls(args.parallel_tools.unwrap_or(true));
    // Citations are opt-in and creation-time only — the live `options.update`
    // shape has no such field — so flipping the switch rebuilds the session, the
    // way `parallel_tools` does. The payload rides on `assistant.message` as a
    // typed `citations` object (`CitationSpan { startIndex, endIndex,
    // references[] }`), which the server already forwards untouched.
    if args.citations.unwrap_or(false) {
        inference = inference.with_enable_citations(true);
    }
    // A one-shot command must not leave session state behind, but `--serve` is
    // the opposite: a long conversation, where hitting the context limit
    // mid-answer is the failure this switch exists to prevent. Compaction is
    // reported as `session.compaction_*` and already lands in the page.
    let state = SessionStateOptions::new().with_infinite_sessions(infinite_sessions(args));
    let events = SessionEventOptions::new();
    let tools = SessionToolOptions::new();
    let skills_cfg = SessionSkillOptions::new();
    let session_name = name;
    // The name is the field that makes `session.list` able to see this session
    // at all; without it a thread exists only in our own store until its first
    // turn, which is why resume had nothing to resume.
    let session_name = session_name.filter(|n| !n.trim().is_empty());
    let permissions = if let Some(handler) = permission {
        SessionPermissionOptions::new().with_on_request(handler)
    } else if args.yes {
        SessionPermissionOptions::new().approve_all_permissions()
    } else {
        SessionPermissionOptions::new().approve_permissions_if(not_destructive)
    };
    // Read before the handler is moved into the config: whether a question can
    // be answered decides whether the tool is offered at all.
    let ask = web.is_some();
    // Plan mode and auto mode are questions too, so they reuse the same card
    // `ask_user` uses instead of needing three renderers on the page.
    let interaction = web.map(|w| {
        let plan = w.clone();
        let auto = w.clone();
        SessionInteractionOptions::new()
            .with_on_user_input_request(w as Arc<dyn UserInputHandler>)
            .with_on_exit_plan_mode_request(Arc::new(PlanAsk(plan)))
            .with_on_auto_mode_switch_request(Arc::new(AutoAsk(auto)))
    });
    // The boundary the runtime's own tools do not have, plus the workspace's
    // own instruction files at session start. Installed here rather than on the
    // page so `webrain chat "<prompt>"` (one turn, no UI) is fenced identically.
    let fence = std::sync::Arc::new(crate::chat_hooks::Fence::new(
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    ));
    // The same directory the page's `@` menu lists, so a skill named there can
    // actually be loaded. Discovery-only: the runtime reads a skill when the
    // model asks for it, it is not inlined into every prompt.
    let skills = webrain_core::skills::dir();
    // empty mode forces this off when unset, so the directories below stay inert.
    let skills_cfg = skills_cfg.with_enabled(true);
    let skills_cfg = if skills.is_dir() {
        skills_cfg.with_directories(vec![skills])
    } else {
        skills_cfg
    };
    // `--serve` always streams: the page paints deltas, and without them a turn
    // shows nothing until it is over. The CLI keeps `--stream` opt-in because
    // there stdout *is* the answer, not a progress bar.
    let events = events.with_streaming(args.stream || args.serve);
    // on the session, so turn one reasons as asked instead of at the runtime's default.
    if let Some(e) = args.effort.as_deref()
        && !e.is_empty()
        && e != "off"
    {
        // The summary is explicit because the page has a thinking panel: what a
        // model emits is otherwise the runtime's call, and a provider that
        // supports summaries stays silent without this.
        inference = inference
            .with_reasoning_effort(e)
            .with_reasoning_summary(ReasoningSummary::Concise);
    }
    // without this a delegated worker stays silent until it finishes.
    let events = events.with_include_sub_agent_streaming_events(true);
    // Captures what each turn changed on disk, which is the half of "undo" the
    // conversation cannot give back — `session.history.listRewindPoints` answers
    // `fileChangeTrackingEnabled: false` for a session that never opted in.
    let filesystem = CreateSessionFilesystemOptions::new().with_track_file_changes(args.serve);
    // The runtime's cross-session store: off unless the page switched it on,
    // because writing session state is not something a scraping command should
    // do behind the user's back, and the `todos` table the plan view reads lives
    // in that database.
    // One turn, no memory writes: the runtime's memory feature is on by default
    // in CLI mode and would accumulate state a one-shot command never reads.
    // `--serve` may turn it on, which is the only path to remembering anything
    // across conversations.
    let state = state
        .with_enable_cross_session_store(args.session_store.unwrap_or(false))
        .with_memory(if args.memory.unwrap_or(false) {
            MemoryConfiguration::enabled()
        } else {
            MemoryConfiguration::disabled()
        });
    // Keep the agent's reachable surface to our own tools. Note what this does
    // NOT do: measured 2026-11-07 on a one-word prompt (`webrain chat`, deepseek,
    // the printed `tokens N in`) the turn still carries ~19.8k input tokens before
    // the user's words, and the model request that follows one tool call carries
    // as much again — so the allowlist is a behavioural guard (the model cannot
    // call the runtime's built-in tools), not a way to shrink the prompt. The bulk
    // is the schemas of the `webrain_*` tools; cutting it means offering fewer
    // tools, which is a product call.
    //
    // `ToolSet` rather than raw strings: it validates each name at build time
    // and emits the runtime's documented `mcp:<server>-<tool>` form.
    let tools = tools.with_available_tools(tool_filter(args.allow_agents.unwrap_or(true)));
    // Defer the tool schemas. Measured 2026-11-07: the 18 `webrain_*` schemas are
    // 9 820 input tokens on every request, and a turn usually wants one of them.
    // Above `defer_threshold` the runtime offers `tool_search_tool` and the model
    // loads a schema when it asks for it. The runtime default is 30, which our 18
    // MCP tools sit below — hence the explicit 1.
    let tools = tools.with_search(
        ToolSearchConfig::new()
            .with_enabled(true)
            .with_defer_threshold(1),
    );
    // `ask_user` is in the wildcard, but a one-shot turn has no handler to answer
    // it: the runtime would send the question nowhere and the turn would sit
    // until it timed out, so it is the one built-in worth hiding there.
    //
    // The agent-spawning built-ins are the sub-agent surface: hiding them is how
    // the page's "delegate" switch is enforced, since the runtime gives a
    // sub-agent whatever the session allows. `task_complete` stays either way —
    // it reports a plan step, it does not spawn an agent.
    let mut hidden: Vec<String> = Vec::new();
    if !ask {
        hidden.push("builtin:ask_user".to_string());
    }
    if !args.allow_agents.unwrap_or(true) {
        for tool in ["task", "read_agent", "write_agent", "list_agents"] {
            hidden.push(format!("builtin:{tool}"));
        }
    }
    let tools = if hidden.is_empty() {
        tools
    } else {
        tools.with_excluded_tools(hidden)
    };
    // A tool result over 50 KB is spilled to a file and the model is handed a
    // preview. The CLI's default directory is the OS temp dir, which our own path
    // fence (`chat_hooks::Fence`) refuses — so the preview named a file the agent
    // could not open, and it re-scraped instead. Keep the spill in the workspace.
    let workdir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let spill = workdir.join(".webrain").join("tool-output");
    let _ = std::fs::create_dir_all(&spill);
    let tools = tools.with_large_output(LargeToolOutputConfig::new().with_output_directory(spill));
    // The page's standing instructions, applied by the runtime rather than pasted
    // onto every prompt: this survives a restart and costs no tokens per turn.
    let instructions = match args.instructions.as_deref().map(str::trim) {
        Some(text) if !text.is_empty() => {
            CreateSessionInstructionOptions::new().with_organization_text(text)
        }
        _ => CreateSessionInstructionOptions::new(),
    };
    let mut config = CreateSessionOptions::default()
        .with_model(provider.model.clone())
        .with_working_directory(workdir.clone())
        .with_system_message(
            SystemMessageConfig::new()
                .with_mode("replace")
                .with_content(system_prompt()),
        )
        // `ask` is whether a host is listening (the page, in `--serve`). With it,
        // an MCP auth request needs a handler for the SDK to register interest in
        // `mcp.oauth_required` at all — see `NoMcpAuth`.
        .with_mcp(|m| {
            let m = m.with_servers(servers);
            if ask {
                m.with_on_auth_request(Arc::new(NoMcpAuth))
            } else {
                m
            }
        })
        // BYOK: `inference.default_provider` is rejected unless the Copilot API
        // path is switched off ("requires github.capi.enabled to be false"), and
        // our key is the only inference path this session has.
        .with_github(|g| {
            g.with_capi(copilot_sdk::types::CapiSessionOptions::new().with_enabled(false))
        })
        .with_inference(|_| inference)
        .with_events(|_| events)
        .with_state(|_| state)
        .with_tools(|_| tools)
        .with_skills(|_| skills_cfg)
        .with_filesystem(|_| filesystem)
        .with_instructions(|_| instructions)
        .with_permissions(|_| permissions)
        .with_hooks(|h| h.with_handlers(fence))
        // `sessions.list` reports this instead of the generic `sdk`, so a thread
        // the runtime holds is attributable to the surface that opened it.
        .with_client_name("webrain")
        .with_enable_config_discovery(false);
    if let Some(n) = session_name {
        config = config.with_name(n);
    }
    let allowed = allowlist(args.allowed_models.as_deref().unwrap_or_default());
    if !allowed.is_empty() {
        config = config.with_policy(|p| p.with_allowed_models(allowed));
    }
    if let Some(interaction) = interaction {
        config = config.with_interaction(|_| interaction);
    }

    // A process that exits must not leave the runtime holding a session: reap
    // it server-side instead of relying on the disconnect being enough.
    //
    // `ClientMode::Empty` is the SDK's own answer to "do not behave like an
    // installed CLI": optional features are off unless asked for, and it
    // *requires* an explicit `base_directory` (no implicit `~/.copilot`
    // fallback) — which is exactly the isolation this command needs. Before
    // both, every turn merged this machine's ~20 MCP servers (~480 tools,
    // `toolDefinitionsTokens: 137019` against `tokenLimit: 128000`) and died
    // with `compaction_static_context_blocked`; `enable_config_discovery =
    // false` alone did not stop it.
    let home = std::env::var_os("WEBRAIN_CHAT_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            // Durable, beside the chat database: this directory IS the model's
            // context (session state, rewind points, plan, tool history). It used to
            // be `temp_dir()`, which any cleanup or reboot wipes — the transcript on
            // screen then outlived the context behind it, and `/resume` had nothing
            // to resume. A legacy temp home is moved once so existing threads keep
            // their resume key.
            let durable = webrain_core::vault::vault_dir().join("copilot-home");
            let legacy = std::env::temp_dir().join("webrain-copilot-home");
            if !durable.exists() && legacy.exists() {
                let _ = std::fs::rename(&legacy, &durable);
            }
            durable
        });
    let mut options = ClientOptions::new(ClientMode::Empty);
    let owned = copilot_sdk::OwnedRuntimeOptions::new().with_base_directory(home);
    // One-shot: the process is about to exit, so a runtime left holding a session
    // is a leak and 60 s of grace is plenty. `--serve` is the opposite — measured,
    // a minute of reading the answer and the runtime cleans the session up, which
    // reads as "the runtime shut down" on a page nobody closed. It lives until the
    // process does.
    let owned = if args.serve {
        owned
    } else {
        owned.with_session_idle_timeout_seconds(60)
    };
    // Spawned stdio, not `RuntimeConnection::for_default`: the default follows
    // the deployment's own build, which here is `Transport::InProcess` — and
    // this build has no `in-process` feature. It also fails *quietly* first:
    // `child_process_options_mut()` returns `None` for a non-spawned runtime, so
    // a program set through it is simply never set.
    let mut spawn = copilot_sdk::SpawnedProcessOptions::new();
    spawn.owned = owned;
    // The released binary does not embed a runtime, so point the SDK at the one
    // `webrain install copilot` put in the engine cache (or COPILOT_CLI_PATH).
    // Without this the SDK falls back to its own build-machine cache, which a
    // user who only downloaded the binary does not have.
    if let Some(bin) = webrain_core::install::find_copilot() {
        spawn.program = copilot_sdk::CliProgram::Path(bin);
    }
    options = options.with_runtime(copilot_sdk::RuntimeConnection::SpawnedStdio(spawn));
    let client = Client::start(options).await.map_err(|e| {
        anyhow::anyhow!("could not start the Copilot runtime: {e}{}", runtime_hint())
    })?;
    // `Some(id)` restores the runtime's own session instead of starting a blank
    // one — the same groups, applied through `ResumeSessionOptions`, so a resumed
    // session cannot silently differ from a created one.
    let session = match resume {
        Some(id) => client
            .resume_session(resume_options(id, &config))
            .await
            .map_err(|e| anyhow::anyhow!("could not resume the session: {e}"))?,
        None => client
            .create_session(config)
            .await
            .map_err(|e| anyhow::anyhow!("could not create the session: {e}"))?,
    };
    // The disk and a shell, for the one mode that should have them. Installed on
    // the session rather than only configured, so a resumed one gets them too.
    // The provider comes along so `web_search`/`web_fetch` can use its own API
    // (DeepSeek sells both) instead of a generic engine.
    let web = provider.bearer_token().map(|k| chat_tools::Web {
        base: provider.base_url.clone(),
        key: k.to_string(),
    });
    session
        .set_tools(chat_tools::workspace_tools(web))
        .await
        .map_err(|e| anyhow::anyhow!("could not install the local tools: {e}"))?;
    Ok((client, session))
}

pub async fn run(args: &Args, provider: &ChatProvider, prompt: &str) -> anyhow::Result<()> {
    let (client, session) = connect(args, provider, None, None, None, None).await?;

    // Subscribe before sending: a create-time turn can emit deltas before a
    // late subscriber exists.
    let mut events = session.subscribe();
    let sink = Arc::new(Mutex::new(Collected::default()));
    let reader_sink = sink.clone();
    let streaming = args.stream;
    // WEBRAIN_CHAT_DEBUG=1 mirrors every raw event to stderr. It is the only
    // way to see what the runtime actually emitted when a turn fails with no
    // assistant message (the SDK's own error text does not say which provider
    // rejected what).
    let debug = std::env::var_os("WEBRAIN_CHAT_DEBUG").is_some();
    let reader = tokio::spawn(async move {
        while let Ok(ev) = events.recv().await {
            if debug {
                eprintln!("[event] {} {}", ev.event_type, ev.data);
            }
            match ev.event_type.as_str() {
                "assistant.message_delta" => {
                    // `deltaContent` is the field the SDK documents; `delta` and
                    // `text` are what other builds have sent.
                    if let Some(d) = first_str(&ev.data, &["deltaContent", "delta", "text"]) {
                        if streaming {
                            print!("{d}");
                            use std::io::Write;
                            let _ = std::io::stdout().flush();
                        }
                        if let Ok(mut c) = reader_sink.lock() {
                            c.deltas.push_str(d);
                        }
                    }
                }
                "assistant.message" => {
                    if let Some(t) = first_str(&ev.data, &["content", "message", "text"]) {
                        if let Ok(mut c) = reader_sink.lock() {
                            c.final_text = Some(t.to_string());
                        }
                    }
                }
                "tool.execution_start" => {
                    if let Some(n) = first_str(&ev.data, &["toolName", "tool_name", "name"]) {
                        // stderr: the answer owns stdout, so `| jq` and `> file`
                        // stay clean even while tools are running.
                        eprintln!("· {}", tool_label(n));
                        if let Ok(mut c) = reader_sink.lock() {
                            c.tools.push(n.to_string());
                        }
                    }
                }
                _ => {}
            }
        }
    });

    // `--search`, per provider. OpenRouter already searched (the `:online` slug
    // did it). The four vendors that sell a web-search tool expose it on a
    // request of their own, which the SDK cannot put inside the turn, so it runs
    // here first and its answer rides in the prompt. Everyone else — and any
    // vendor call that fails — is grounded by webrain's own engines, so the flag
    // always means "ground this turn on live web results".
    let prompt = match provider.search_mode() {
        SearchMode::DeepSeekApi if args.search => {
            let key = provider.bearer_token().unwrap_or_default().to_string();
            let base = provider.base_url.clone();
            let q = prompt.to_string();
            let hits = tokio::task::spawn_blocking(move || {
                webrain_core::serp::deepseek_search(&base, &key, &q, 5)
            })
            .await
            .unwrap_or_else(|e| Err(anyhow::anyhow!("search task failed: {e}")))?;
            let block = webrain_core::serp::grounding_block("DeepSeek Search", prompt, &hits);
            if !block.is_empty() {
                eprintln!("· search · {} results (deepseek)", hits.len());
            }
            format!("{block}\nQuestion: {prompt}")
        }
        mode @ (SearchMode::OpenAiResponses
        | SearchMode::AnthropicTool
        | SearchMode::GeminiGrounding)
            if args.search =>
        {
            let key = provider.bearer_token().unwrap_or_default().to_string();
            let base = provider.base_url.clone();
            let model = provider.model.clone();
            let q = prompt.to_string();
            let call = tokio::task::spawn_blocking(move || match mode {
                SearchMode::OpenAiResponses => {
                    webrain_core::vendor_search::openai_web_search(&base, &key, &model, &q)
                }
                SearchMode::AnthropicTool => {
                    webrain_core::vendor_search::anthropic_web_search(&base, &key, &model, &q)
                }
                _ => webrain_core::vendor_search::gemini_grounded(&base, &key, &model, &q),
            })
            .await
            .unwrap_or_else(|e| Err(anyhow::anyhow!("search task failed: {e}")));
            let label = mode_label(mode);
            match call {
                Ok(answer) if !answer.trim().is_empty() => {
                    eprintln!("· search · {} chars ({label})", answer.chars().count());
                    format!(
                        "Live web answer for the question below, from {label}. \
Use it and cite the urls it names.\n\n{answer}\n\nQuestion: {prompt}"
                    )
                }
                Ok(_) => {
                    eprintln!("· search · {label} answered nothing; using webrain serp");
                    serp_grounding(prompt).await.unwrap_or_else(|e| {
                        eprintln!("· search · serp failed: {e}");
                        prompt.to_string()
                    })
                }
                Err(e) => {
                    eprintln!("· search · {label} failed: {e}; using webrain serp");
                    serp_grounding(prompt).await.unwrap_or_else(|e| {
                        eprintln!("· search · serp failed: {e}");
                        prompt.to_string()
                    })
                }
            }
        }
        SearchMode::WebrainSerp if args.search => serp_grounding(prompt).await?,
        _ => prompt.to_string(),
    };

    let wait = MessageOptions::new(prompt.as_str())
        .with_wait_timeout(Duration::from_secs(args.timeout_secs));
    let turn = session.send_and_wait(wait);
    tokio::pin!(turn);
    // The runtime reports tokens per *model call*, not per tool call, and only
    // through `session.usage.getMetrics` (`lastCallInputTokens` /
    // `lastCallOutputTokens`). Sample it while the turn runs so each agent step
    // can be costed as it happens, not just summed at the end.
    let mut ticker = tokio::time::interval(Duration::from_millis(900));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut seen = (0i64, 0i64);
    let result = loop {
        tokio::select! {
            r = &mut turn => break r,
            _ = ticker.tick() => {
                if let Ok(m) = session.rpc().usage().get_metrics().await {
                    let call = (m.last_call_input_tokens, m.last_call_output_tokens);
                    if call != seen && call.1 > 0 {
                        eprintln!("· model · {} in / {} out", call.0, call.1);
                        seen = call;
                    }
                }
            }
        }
    };
    let usage = session.rpc().usage().get_metrics().await.ok();
    let totals = usage.as_ref().map(totals_of).unwrap_or_default();

    // disconnect() closes the subscription so the reader task ends on its own;
    // stop() flushes runtime telemetry.
    let _ = session.disconnect().await;
    let _ = client.stop().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), reader).await;

    let collected = sink.lock().map(|mut c| std::mem::take(&mut *c)).ok();
    let answer = collected
        .as_ref()
        .and_then(|c| c.final_text.clone())
        .or_else(|| {
            collected
                .as_ref()
                .map(|c| c.deltas.clone())
                .filter(|d| !d.is_empty())
        })
        .unwrap_or_default();
    let tools = collected.map(|c| c.tools).unwrap_or_default();

    if streaming && !answer.is_empty() {
        println!();
    }
    // Nothing to report if no request ever reached the model (bad key, refused
    // prompt): zeros would read as "it was free" instead of "it did not run".
    if !args.json && totals.requests > 0 {
        eprintln!(
            "{}",
            render_usage(totals, &provider.base_url, &provider.model)
        );
    }
    if !args.stream && !answer.is_empty() {
        println!("{answer}");
    }

    if let Err(e) = result {
        if args.json {
            println!(
                "{}",
                serde_json::json!({
                    "provider": provider.provider_type,
                    "model": provider.model,
                    "base_url": provider.base_url,
                    "answer": answer,
                    "tools": tools,
                    "usage": usage_json(totals),
                    "error": e.to_string(),
                    "exit_code": 1,
                })
            );
        }
        anyhow::bail!("{e}");
    }

    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "provider": provider.provider_type,
                "model": provider.model,
                "base_url": provider.base_url,
                "answer": answer,
                "tools": tools,
                "usage": usage_json(totals),
                "exit_code": 0,
            })
        );
    }
    Ok(())
}

/// The same numbers as `render_usage`, for `--json` consumers.
fn usage_json(t: Totals) -> serde_json::Value {
    serde_json::json!({
        "input_tokens": t.input,
        "output_tokens": t.output,
        "requests": t.requests,
        "api_ms": t.api_ms,
        "tokens_per_sec": (t.tokens_per_sec() * 10.0).round() / 10.0,
        "nano_aiu": t.nano_aiu,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_allowlist_ignores_the_commas_and_blanks_people_type() {
        assert!(allowlist("").is_empty());
        assert!(allowlist(" , ").is_empty());
        assert_eq!(allowlist("a"), ["a"]);
        assert_eq!(allowlist(" a ,b, , c "), ["a", "b", "c"]);
    }

    #[test]
    fn tokens_per_sec_is_output_tokens_over_api_seconds() {
        let t = Totals {
            output: 250,
            api_ms: 2000,
            ..Default::default()
        };
        assert!((t.tokens_per_sec() - 125.0).abs() < 0.01);
        // A turn that never reached the model has no duration: no division by
        // zero, no invented speed.
        assert_eq!(Totals::default().tokens_per_sec(), 0.0);
    }

    #[test]
    fn the_closing_block_says_byok_when_no_aiu_is_reported() {
        let t = Totals {
            input: 8412,
            output: 312,
            requests: 1,
            api_ms: 7400,
            nano_aiu: 0.0,
            ..Default::default()
        };
        let out = render_usage(t, "", "deepseek-flash");
        assert!(out.contains("8412 in / 312 out"), "{out}");
        assert!(out.contains("42.2 tok/s"), "{out}");
        assert!(out.contains("1 request ·"), "{out}");
        assert!(out.contains("BYOK"), "{out}");

        // A real AIU figure is rendered in AI units, not nano.
        let paid = Totals {
            nano_aiu: 1_500_000.0,
            ..t
        };
        assert!(render_usage(paid, "", "m").contains("0.001500 AIU"));
    }

    #[test]
    fn a_vendor_with_a_published_rate_reports_money_not_n_a() {
        let t = Totals {
            input: 1_000_000,
            output: 1_000_000,
            requests: 1,
            api_ms: 1000,
            nano_aiu: 0.0,
            cached: 0,
        };
        let out = render_usage(t, "https://api.deepseek.com", "deepseek-flash");
        // 1M in at $0.30 + 1M out at $1.20, halved when the clock is off-peak.
        assert!(out.contains("$1.500") || out.contains("$0.750"), "{out}");
    }

    #[test]
    fn json_usage_rounds_speed_to_one_decimal() {
        let t = Totals {
            input: 10,
            output: 100,
            requests: 2,
            api_ms: 3000,
            nano_aiu: 0.0,
            ..Default::default()
        };
        let v = usage_json(t);
        assert_eq!(v["tokens_per_sec"], 33.3);
        assert_eq!(v["input_tokens"], 10);
        assert_eq!(v["requests"], 2);
    }

    #[test]
    fn the_log_marks_a_runtime_builtin_and_leaves_our_tools_plain() {
        // MCP tool of ours: the server prefix is stripped, nothing else added.
        assert_eq!(tool_label("webrain-webrain_serp"), "webrain_serp");
        assert_eq!(tool_label("terminal"), "terminal");
        assert_eq!(tool_label("bash"), "bash (builtin)");
        assert_eq!(tool_label("ask_user"), "ask_user (builtin)");
    }

    #[test]
    fn the_allowlist_names_the_four_builtins_it_uses() {
        let served = tool_filter(true);
        // Not `builtin:*`: the wildcard cost 6 972 input tokens on every request
        // by sending a schema for every runtime built-in, and `chat_tools` already
        // covers the file and shell ones behind the fence. Measured 2026-11-07.
        assert!(!served.contains(&"builtin:*".to_string()), "{served:?}");
        for name in ["task", "task_complete", "ask_user", "skill"] {
            assert!(
                served.contains(&format!("builtin:{name}")),
                "{name} missing from {served:?}"
            );
        }
        // The runtime side of the features the page already renders: the todo
        // rail, the plan board, the inbox, the schedule. None of them has a
        // `chat_tools` equivalent, and together they cost 94 input tokens.
        for name in [
            "update_todo",
            "context_board",
            "read_inbox",
            "send_inbox",
            "manage_schedule",
            "fetch_copilot_cli_documentation",
        ] {
            assert!(
                served.contains(&format!("builtin:{name}")),
                "{name} missing from {served:?}"
            );
        }
        // Delegation needs the definition surface too, or the model can spawn a
        // worker and never learn what it may pick from.
        for name in ["read_agent", "write_agent", "list_agents"] {
            assert!(
                served.contains(&format!("builtin:{name}")),
                "{name} missing from {served:?}"
            );
        }
        // The ones we removed stay removed — a silent return of `bash` would put
        // an unfenced shell back in the model's reach.
        for name in ["bash", "shell", "view", "edit", "write", "glob"] {
            assert!(
                !served.contains(&format!("builtin:{name}")),
                "{name} is back in {served:?}"
            );
        }
        assert!(
            served.contains(&"custom:terminal".to_string()),
            "{served:?}"
        );
        // The MCP surface is still offered; it is deferred at run time by the
        // `tool_search` threshold, not removed here.
        assert!(
            served.iter().any(|f| f.starts_with("mcp:webrain-")),
            "{served:?}"
        );
        // And every *other* attached server too. `webrain` alone was the bug: the
        // runtime connected `filesystem` and then reported all its tools disabled,
        // so `#directory_tree` could never be called by any model.
        assert!(
            served.iter().any(|f| f == "mcp:*"),
            "no wildcard server in {served:?}"
        );
    }

    /// The delegate switch is only real if the allowlist agrees: hiding a name
    /// that was never served hides nothing. That was the state on 2026-11-21.
    #[test]
    fn delegates_off_serves_no_agent_tool_at_all() {
        let served = tool_filter(false);
        for name in ["read_agent", "write_agent", "list_agents"] {
            assert!(
                !served.contains(&format!("builtin:{name}")),
                "{name} served with delegation off: {served:?}"
            );
        }
        // `task` is the spawn itself; it is hidden by exclusion, not here, so it
        // stays in the allowlist and the two mechanisms do not fight.
        assert!(served.contains(&"builtin:task".to_string()), "{served:?}");
    }
}
