# ADR-008: an agent-harness path for the 19-tool surface

- **Status:** Accepted (2026-12-16). PR #191 is merged (`98947fb`): steps 1–4 are
  implemented; step 6's local benchmark is recorded in `docs/benchmarks/` (see
  [Step 6 local run](#step-6-local-run-2026-12-16)); step 5 is deferred. Step 1's
  prompt drift was fixed upstream by main's bare-name surface (#199), so this PR
  no longer edits `chat_session.rs`.
- **Revision:** 2026-12-29 — merged main's bare-name MCP surface into the PR;
  `exec`/`cdp` now advertise bare names and keep `webrain_*` as legacy aliases;
  dropped the obsolete chat prompt patch; benchmark re-checked in the docs;
  2026-12-16 — accepted and implementation started (steps 1–4); local step-6
  benchmark run recorded; 2026-12-11 — the four open questions are resolved in
  [Resolved questions](#resolved-questions-2026-12-11); step 5 is deferred.
- **Project:** webrain
- **Date:** 2026-12-11
- **Related:** ADR-002 (intent tool surface and central dispatch), ADR-003
  (Copilot SDK + BYOK chat), `webrain-mcp/src/tools.rs` (`list_tools`,
  `map_surface`, `call_tool`), `webrain-cli/src/chat_session.rs` (`system_prompt`,
  tool allowlist), `skills/webrain/SKILL.md`

> **Naming note (2026-12-29):** this ADR uses the historical `webrain_*` tool
> names (`webrain_exec`, `webrain_cdp`, `webrain_navigate`, …). The current server
> advertises bare names (`exec`, `cdp`, `navigate`, …) and accepts `webrain_*`
> as legacy aliases; operator docs and the skill use the bare spelling.

## Context

webrain currently exposes **19 MCP tools** (`webrain_guide`, `_stats`, `_eval`,
`_eval_in_frame`, `_navigate`, `_observe`, `_network`, `_interact`, `_extract`,
`_scrape`, `_batch`, `_crawl`, `_search`, `_serp`, `_pdf`, `_download`, `_watch`,
`_session`, `_vision`) and roughly **27 CLI verbs**. The tools are genuinely
capability-level, not Chrome micro-actions, and one dispatcher (`call_tool` →
`family_of`) keeps MCP, `webrain tool`, and `webrain chat` from drifting.

The cost is paid in prompt tokens and model choices. The repository already
records the measurements:

- the 18 `webrain_*` schemas are **9 820 input tokens on every request**
  (`webrain-cli/src/chat_session.rs`, around the `tool_search` setup);
- a one-word turn still carries **~19.8k input tokens** before the user's words
  (same file, measured 2026-11-07);
- individual schemas are large (`webrain_batch` alone is ~8.5k characters), and
  the system prompt has already drifted: it names `webrain_http` (does not exist)
  and `webrain_autoschema` (a legacy name) at `webrain-cli/src/chat_session.rs:74,80`.

This is the "tool menu" problem the Browser Use team attacks with **Browser
Harness**: instead of a fixed list of browser verbs, the model writes Python and
gets one editable surface over raw CDP.

### What Browser Harness is (and is not)

- **Definition:** *"The code between a model and the world. Ours: one tool, raw
  Chrome DevTools Protocol."* It is a thin Python adapter any shell-capable agent
  runs as `browser-harness <<'PY' … PY`; helpers are pre-imported. MIT, Python
  ≥3.11, PyPI `browser-harness` 0.1.16 at the time of writing.
- **Mechanism:** one CLI call carries a procedure; the model writes Python,
  missing helpers are added to a writable `agent-workspace/agent_helpers.py`, and
  the core package stays protected. The original harness was ~600 lines
  (`run.py` 13, `helpers.py` 192, `daemon.py` 220, `SKILL.md`).
- **Distribution model:** a skill (install with uv, register `browser-harness`)
  plus a CLI, not an MCP-first design. Its own MCP server exposes **24 helper
  tools**, so "one tool" is specifically the CLI/code mode.
- **Claimed evidence, with caveats:** Hermes replaced 12 browser tools with one
  `browser_exec` and reported 48–66 % fewer task tokens at 18/18 solved; that
  panel is 6 tasks × 3 reps per arm. The BU Bench bake-off reports 75.0 (own loop)
  vs 70.5 (Codex) — a loop-vs-loop comparison, one run per row; in the same table
  Playwright MCP scored 73.5 and Chrome DevTools MCP was cheaper. These are
  vendor-run results, not independent replication.
- **Academic grounding:** CodeAct consolidates agent actions into executable
  Python and reports up to 20 % higher success, specifically because a
  pre-defined tool set cannot compose tools. That is the mechanism worth testing.
- **SVG figures on the page:** the hero shows intent → harness code → Chrome;
  the second shows 32 Chrome DevTools MCP tools vs one harness tool; the other
  two show local logged-in Chrome and cloud scale. The benchmark chart is CSS,
  not SVG. The diagrams are explanatory, not new evidence.

### What webrain already has

| Layer | State |
|---|---|
| Capability | 19 tools, 27 CLI verbs, central dispatch, multi-engine CDP, challenge/vault, batch, crawl checkpoint, extraction ladder, PDF/watch/vision |
| Skills | 23 bundled SKILL.md, install from URL, `name:` frontmatter; **doctrine only** — cannot add executable capability |
| Progressive disclosure | `webrain_guide` index → topic → full; chat defers schemas via `tool_search` (`defer_threshold=1`) |
| Policy | approvals, `preToolUse` fence, cwd-confined local tools, sub-agents, SQLite chat store |
| Escape hatches | `webrain_eval` (JS), `batch op=eval`, `add_init_script`, `@file.js` script arguments — but page-scoped, not named tools |
| Agent loop | **not in-repo**: `webrain chat` drives the Copilot runtime via `copilot-sdk`; the loop cannot be tuned here |
| Missing | one call that executes a model-authored multi-step procedure; persistent editable helpers; raw CDP; trace/recording; tab ownership; cloud tier |

**Conclusion:** webrain is not missing a browser, a dispatcher, or capabilities.
It is missing a **programmable model-facing surface** (code as the action space).
The 19-tool count is a symptom; collapsing the schemas without adding code
composition would only hide the menu. The goal of this ADR is to test that
hypothesis cheaply before committing to a large runtime.

## Decision drivers

1. **Token economy and tool choice** — reduce per-request schema cost and chained
   calls without losing capability.
2. **Composition** — conditional, multi-step browser work should be expressible
   in one authored artifact, not N model round-trips.
3. **Safety by boundary** — code execution and raw CDP are high-risk; approvals,
   audit, and sandboxing are part of the design, not an afterthought.
4. **Backwards compatibility** — existing MCP clients and the 19 tools keep
   working; new modes are opt-in.
5. **No Python in the codebase** (AGENTS.md rule 3) and local-first operation.
6. **Evidence before scope** — every expansion is gated by a measured experiment.
7. **Maintainability** — no new surface that the existing dispatcher and docs
   cannot describe.

## Considered options

| Option | Pros | Cons | Effort / risk | Verdict |
|---|---|---|---|---|
| A. Keep the 19 tools; improve docs only | No risk, no new surface | Prompt tax stays; no composition; the drift bug remains | Days / low | Insufficient |
| B. Merge tools into fewer schemas via `op` | Smaller prompt; familiar MCP | Still a fixed menu; no authored procedures; large refactor | Weeks / medium | Not enough |
| C. Skill-first CLI harness (no new tool) | Reuses the CLI, tools, `@file.js`; zero prompt schemas for CLI agents; fastest | Only helps shell-capable agents; no persistent helper registry; still per-command | 2–3 days / low | **Start here** |
| D. One MCP `webrain_exec` step program | One schema; one call per procedure; reuses `call_tool`; opt-in | JSON steps cannot express loops/conditionals; still a DSL | 1–2 weeks / medium | **Next** |
| E. `webrain_cdp` raw escape hatch | Real CDP freedom; covers the long tail | Security/approval burden; per-call, not code | 3–5 days / medium-high | **After D** |
| F. Embedded JS runtime + editable helpers | Closest to Browser Harness; true code mode; no Python | +1.5 MB (`rquickjs`) or +10.6 MB (`boa`) artifact in measured probes, async CDP bindings, sandbox, cross-target C builds for `rquickjs` | 4–6 weeks / high | **Deferred — see Q3; only a feature-gated `rquickjs` if step 6 demands it** |
| G. Replace MCP with CLI-only | Simplest harness story | Breaks MCP clients; loses webrain's main distribution | Large / high | Reject |

**Decision:** pursue **C → D → E**. F is explicitly deferred until the step-6
evidence shows a long-tail task that CLI + `webrain_exec` + `webrain_cdp` cannot
express. Do not remove or rename the 19 tools. Additions are opt-in
(`WEBRAIN_MCP_MODE=exec` or a preset) and share the same dispatcher. Nothing in
this ADR ships code; each step is its own PR.

## The plan, smallest first

### Step 1 — Fix the prompt drift (0.5 day, bug fix)

Generate the chat prompt's tool list from `webrain_mcp::tool_names()` and remove
`webrain_http` / `webrain_autoschema`. Add a test that every prompt-mentioned
`webrain_*` name exists in the advertised surface.

**Acceptance:** no phantom names remain; the test fails if a tool is renamed; no
behaviour change. **Why first:** any harness built on a prompt with phantom tools
inherits the bug, and it is the cheapest possible improvement.

### Step 2 — Ship a `webrain-harness` skill (2–3 days)

A bundled skill that treats webrain the way Browser Harness treats Chrome:
CLI-first, with a writable helper convention.

- Teach `webrain tool`, `webrain eval @helper.js`, shell loops around the CLI, and
  a `helpers/` workspace (page JS plus JSON args). Document the existing
  `@file.js` behaviour instead of inventing a new tool.
- Add 3 canned recipes: static extraction, JS-rendered page, authenticated
  session; each must be reproducible from a clean shell.
- Link `webrain_guide` and `docs/guides/agent-decision-guide.mdx`; do not
  duplicate the decision guide.

**Acceptance:** a fresh Claude Code/Codex session completes the 3 recipes using
only the skill + CLI, with zero MCP schemas in context. **Why:** it tests the
"skill + shell + code" model at almost no architectural cost.

### Step 3 — Add one `webrain_exec` MCP tool (1–2 weeks)

One schema: `{ steps: [{ op, args }], stop_on_error?: bool }`, where `op` mirrors
the existing tool names and `args` is their normal object. Sequential execution,
one result row per step, existing response budget applied. Reuse
`call_tool_inner`; no new capability, only composition and one schema.

- Opt-in mode: `WEBRAIN_MCP_MODE=exec` (default remains the 19-tool surface).
- Page JS via `{op:"eval", args:{js:"@file.js"}}`; the step program cannot loop or
  branch — that is intentional (D is not F).
- Errors are per-step and never lost; a failed step stops the program by default.
- **Session:** the whole program runs on the call's routed backend — the
  `Mcp-Session-Id` header session, or the top-level `session_id` argument. A
  `session_id` inside a step is rejected (no mid-program backend switch). Steps
  therefore share tabs and cookies by design; isolation is per transport session,
  not per step (Q1).

**Acceptance:** 20-task experiment (below) shows ≥30 % prompt-token reduction and
non-inferior success with no more tool calls per task; the 19-tool mode still
passes the workspace tests. **Risk:** a DSL that only batches calls can become a
worse menu; measure before investing further.

### Step 4 — `webrain_cdp`: one raw CDP method call (3–5 days)

`{ method, params }` exposed via MCP and `webrain cdp` — **default-off and not
advertised** unless `WEBRAIN_CDP=1`. No separate install flag: the binary always
contains the code, so an install-time switch is not a security boundary; the
boundary is whether the tool is reachable and routed. Enforce a method
allowlist/denylist (deny `Browser.close`, `Browser.crash`, process/OS-level and
unknown experimental domains by default), redact secrets in the reply, write an
audit line, and keep the HTTP transport loopback-only. This is the long-tail
escape hatch for cross-origin iframes, shadow DOM, network interception, and
`Emulation.*` without adding a tool per feature.

**Acceptance:** a documented real task that the 19 tools cannot do (e.g.
cross-origin iframe click, `Network.setBlockedURLs`) works; dangerous methods are
denied with a clear error; a security review signs off. **Risk:** raw CDP can
read cookies and execute script — treat it like `run_shell`, not like `navigate`.
The server cannot enforce the host's per-call consent; `WEBRAIN_CDP=1` plus the
hidden tool is the operator's opt-in, and the host agent remains responsible for
approval (Q2).

### Step 5 — Full code harness (deferred; not funded by this ADR)

An embedded JS runtime with async bindings (`cdp`, `page`, `tabs`, `waitFor`),
a writable `agent_helpers.js`, a skill, and one tool is the closest analogue to
Browser Harness without Python. **Decision: do not build it now.** The measured
cost/benefit does not clear the bar:

- The local default-feature release build is **27.9 MB**. Independent probes
  measured
  **`rquickjs` at 1.5 MB artifact / 3.5 MB RSS** and **Boa at 10.6 MB / 10.7 MB**
  (Runx's deterministic-engine ADR). `rquickjs` is the cheaper option, but it is
  a C engine: its build enters the release matrix (Linux/macOS/Windows/musl) and
  needs a C toolchain per target. Boa is pure Rust but adds ~38 % to this binary
  and was slower in the same probe.
- The capability gap over `webrain_exec` + `webrain_cdp` is **loops, branching and
  local state**. Shell-capable agents already get those from the step-2 skill and
  the CLI; MCP-only clients get them only if they adopt the new tool anyway.
- The security surface is the largest in this ADR: an in-process interpreter
  holding a live CDP connection with cookies and sessions.

**Re-open criteria:** step-6 shows a long-tail task that cannot be expressed by
the CLI skill, `webrain_exec` or `webrain_cdp`; the operator accepts a
feature-gated `rquickjs` (never Boa) with a separate `webrain-js` feature,
explicit time/memory limits and a sandbox review. Until then this step is a
non-goal (Q3).

### Step 6 — Measure and decide (3–5 days, gates 3–5)

Experiment, not vibes:

- **Tasks:** 20 representative webrain tasks (static extract, paginated batch,
  authenticated flow, JS SPA, challenge, file download, multi-tab).
- **Arms:** (a) current 19 tools, (b) `webrain_exec`, (c) CLI + `webrain-harness`
  skill. 3 repetitions per task, paired by task.
- **Metrics:** input tokens per solved task, tool calls, success, wall time, cost.
- **Decision rule:** adopt D by default if tokens drop ≥30 % and success is
  non-inferior (paired CI); add E to the default surface if the long-tail tasks
  still fail; stop at C if neither holds. Re-open F only under the criteria above.

**CI policy:** the merge-blocking suite uses a **hermetic subset** (5 tasks) served
by a local fixture server plus committed HTML/HAR snapshots with provenance. No
PR check touches a third-party site. The full 20-task run is manual/nightly, gated
by `WEBRAIN_LIVE_BENCH=1`, restricted to an allowlist of public pages, robots-
respecting and rate-limited, with no login, PII or CAPTCHA. Publish the raw JSON
under `docs/benchmarks/` and link it from the PR (Q4).

### Step 6 local run (2026-12-16)

Implemented the local runner (`bench/harness/run.mjs`, 20 deterministic local
fixture tasks) and ran it with `deepseek-chat`:

- **Full 20 tasks × 3 arms × 3 reps** (`docs/benchmarks/harness-local-3rep.json`;
  arm-B rerun in `docs/benchmarks/harness-local-3rep-arm-b.json`): 19-tool arm
  **60/60**, `webrain_exec` **60/60** (first pass 59/60: one transient DeepSeek
  `fetch failed`; raising the harness retries from 3 to 5 and rerunning the
  unchanged arm passed all 60, including `paged-three` rep 2), CLI + skill
  **60/60**. Mean total tokens: **40 502 / 2 625 / 6 750** — `webrain_exec` is
  **−93.5 %** and CLI + skill **−83.3 %** against the 19-tool baseline. Mean
  tool calls: 1.9 / 1.5 / 1.7; mean wall: 4.4 / 3.4 / 6.5 s.
- **Hermetic 5-task CI subset × 3 reps** (`docs/benchmarks/harness-local-ci-3rep.json`):
  **15/15 each arm**; mean total tokens **27 673 / 1 900 / 4 808**; mean tool
  calls 1 / 1 / 1; mean wall 3.3 / 1.8 / 3.1 s.
- **Finding fixed during the run:** the first `webrain_exec` run had the model
  guessing op names/args (`extract` without `mode`) and looping; the schema now
  lists its available ops and examples. That one change moved the 20-task arm-B
  result from 15/20 to 59/60; the rerun with transport retries raised from 3 to
  5 closed the remaining transient network failure to 60/60.
- The gating decision still stands: adopt the opt-in exec mode; do not build step
  5. The benchmark's remaining limitation is that the 20 non-CI tasks are served
  by local fixtures rather than live sites, so this is a composition/token
  experiment, not a live-web accuracy claim.

### Harness-layer check: R.O.O.T.S. (2026-12-16)

Cross-check against "Agentic Harness Engineering (01)" (Medium; plain HTTP read was
Cloudflare-blocked, but the full article was read with `webrain read <url>
--browser` against real Chrome, a new persistent profile and
`WEBRAIN_STEALTH_NOISE=0`), which frames a harness as **O**rchestration,
**T**ools, **R**AG, **S**kills, **O**bservability:

| Layer | webrain / this PR | Gap |
|---|---|---|
| Orchestration | `webrain chat` (Copilot SDK) has sessions, history, approvals, permission modes, plan/rewind; `webrain_exec` is a sequential step program | No in-repo agent loop, durable workflow state, human-approval pause or checkpoint recovery for the harness; step 5 deferred |
| Tools | 19 MCP tools + `webrain_exec` + `webrain_cdp`; measured here | No persistent editable helpers; raw CDP and exec are opt-in and host-consented, not sandboxed |
| RAG | `webrain_search`/`_serp`/`_crawl`/`_extract` retrieve web content; vision tiles have an `EMBED_*` cosine index | No general corpus index/retrieval/memory layer over collected pages or documents |
| Skills | Bundled `webrain-harness` plus 23 skills; progressive `webrain_guide` disclosure | Doctrine only; no executable helper scripts/capability (step 5), and the first benchmark exposed missing op guidance |
| Observability | `webrain_stats`, `_network`, chat `/events`/`/ledger`/`/context`, CDP audit line, benchmark raw JSON | No unified per-run trace/recording (tool args/results, timings, screenshots/HAR), no trace IDs, no dashboard/alerting; ADR lists trace/recording as missing/non-goal |

Additional gaps from the article's discussion: **permissions/sandboxing** are
host-owned for `webrain_exec`/`webrain_cdp` (chat has approvals and a cwd
fence, but the steps are not sandboxed); **context management** (compaction,
what is dropped) is implemented in chat but not measured by this benchmark; and
the 5-task hermetic CI subset is only a local `--ci-only` flag — it is not yet
wired into `.github/workflows`, and the full run lacks committed HTML/HAR
snapshots with provenance and a live `WEBRAIN_LIVE_BENCH=1` runner. These are
follow-ups, not blockers for the step-6 token/composition decision.

## Success metrics

| Metric | Baseline | Target |
|---|---|---|
| Prompt tokens per request | 9 820 schema tokens | ≤ 3 000 for the exec mode |
| Tool calls per multi-step task | measured in step 6 | −30 % |
| Task success | current 19 tools | non-inferior (paired CI) |
| p95 wall time | measured | no worse than +10 % |
| Security findings | — | none unresolved before step 4 merge |

## Consequences

**Positive:** a measured, reversible route to composition; no big-bang MCP
rewrite; the 19 tools remain for existing clients; the skill layer ships
immediately; the prompt drift is fixed regardless; the session and CDP decisions
are checkable against the current router rather than invented.

**Negative / risks:** `webrain_exec` may not beat the menu on token cost; raw CDP
is shell-equivalent and must stay default-off; two surfaces (classic + exec) must
be documented and tested; **step 5 is deferred, so MCP-only clients get
composition but not an in-process code loop** — shell-capable agents get the loop
from the CLI skill instead; effort estimates are engineering estimates, not
commitments; the agent loop remains external (Copilot SDK), so loop-level gains
like Browser Harness's +4.6 cannot be claimed without replacing the loop — out of
scope.

## Non-goals

- Removing the 19 tools or changing their semantics.
- Python in the codebase (AGENTS.md rule 3).
- An embedded JS engine in this plan (step 5 is deferred; Q3).
- Third-party live sites in merge-blocking CI (Q4).
- Cloud browser provisioning, recordings/video, or tab ownership in this plan.
- Custom-model fine-tuning or a Browser Use-style cloud benchmark.
- Replacing `webrain chat`'s Copilot runtime.


## Resolved questions (2026-12-11)

### Q1 — Should `webrain_exec` steps share one session, and how are parallel agents isolated?

**Decision: one session per exec call, inherited from the transport route;
`session_id` inside a step is rejected. Isolation is per MCP transport session,
not per step.**

Evidence from the current router (`webrain-mcp/src/lib.rs`):

- HTTP sessions are 128-bit random bearer ids (`new_session_id`), and each
  `SessionMeta` owns exactly **one `CdpBackend`** (tabs, cookies, profile). A
  non-management call routes to `arguments.session_id` first, then the
  `Mcp-Session-Id` header, then `default` (`session_key_for`). An unknown id is
  rejected with 404, never minted. `default` is created on demand for header-less
  single-user clients.
- stdio has **one connection and one backend**. `webrain_open_session` only
  re-points that backend at another `cdp_url`; `list_sessions` always reports
  `"stdio"`. Two agents on one stdio server therefore **share** the browser.

Consequences for `webrain_exec`:

| Situation | Isolation |
|---|---|
| HTTP, one `Mcp-Session-Id` per agent | Separate `CdpBackend` per agent (separate cookies/tabs); recommended for parallel agents |
| HTTP, same session id shared by agents | Same browser, same tabs — intentional only for a single cooperating task |
| stdio | One process per agent; otherwise shared. Documented, not enforced |
| Per-step `session_id` | Rejected: a mid-program backend switch would make step order and cleanup ambiguous |

Steps share tabs and cookies **by design** — a procedure often needs a tab it
opened earlier. Tab ownership/handoff is not solved here (it stays a non-goal).
The route is fixed before dispatch, so the implementation cannot accidentally
switch backends mid-program.

### Q2 — Is `webrain_cdp` acceptable as a default-off tool, or does it need a separate install flag?

**Decision: default-off, hidden unless `WEBRAIN_CDP=1`; no install flag.** An
install-time switch is not a security boundary because the code is compiled into
every release; what matters is whether the tool is advertised and reachable. The
operator's env is the opt-in, and the host agent owns per-call consent.

Required controls (part of step 4, not later):

- `list_tools` omits `webrain_cdp` unless `WEBRAIN_CDP=1`; `call_tool` also
  refuses it when the flag is off (defence in depth, not just a hidden schema).
- A method allowlist, not a blocklist alone: browse/read/DOM/network/emulation
  methods are allowed; `Browser.close`, `Browser.crash`, process-level and
  unknown experimental domains are denied by default; the deny rule wins.
- Secret redaction in replies and an audit line (method, target, caller session,
  outcome) on every call.
- The HTTP transport is already loopback-only with Host/Origin checks; raw CDP
  does not change that boundary.
- Threat model: raw CDP is **shell-equivalent** (cookies, `Runtime.evaluate`,
  network interception). Default-off is the safety property; per-call approval
  is the client's responsibility because MCP has no universal consent primitive
  in this deployment ([MCP security best practices](https://modelcontextprotocol.io/docs/2025-11-25/tutorials/security/security_best_practices.md)).

### Q3 — Is an embedded JS engine worth its binary size versus the JSON-step DSL plus `webrain_cdp`?

**Decision: no, not now. Step 5 is deferred; use `webrain_exec` + `webrain_cdp`
and re-open only with the criteria in step 5.** This is a cost/benefit rejection,
not a capability claim.

| Candidate | Artifact | Probe RSS | Build/target cost | Verdict |
|---|---:|---:|---|---|
| `rquickjs` (QuickJS) | **1.5 MB** | **3.5 MB** | C toolchain on every release target (musl/Windows/macOS) | Cheapest engine, but cross-target risk |
| `boa_engine` | **10.6 MB** | **10.7 MB** | pure Rust, no C step | +38 % on the local 27.9 MB release; slower probe |
| No engine: JSON steps + `webrain_cdp` + CLI skill | 0 MB | 0 | none | Covers composition via shell/CLI; no in-process loop |

The probes are from an independent deterministic-engine ADR (not webrain). The
decision math is simple: the marginal capability is loops/branching, which
shell-capable agents already have through the step-2 skill and CLI; an embedded
engine adds a permanent language runtime, sandbox and release-matrix cost on top
of the CDP surface. If step 6 proves the gap is real, use `rquickjs` behind a
separate `webrain-js` Cargo feature — not Boa, and not in the default build.

### Q4 — Which benchmark tasks may hit real third-party sites in CI?

**Decision: none in merge-blocking CI. CI is hermetic; live sites are
manual/nightly and opt-in.**

- The repository already prefers local fixtures: 18 `TcpListener`-based tests and
  only a handful of `#[ignore]` live tests (`live_*`, `needs a real Chrome`).
  `skills/webrain/evals/` is a behavioural checklist, not a runner.
- **CI subset (5 tasks):** served by a local fixture server plus committed
  HTML/HAR snapshots with provenance (source URL, capture date, hash). Covers
  static extract, pagination/batch, JS SPA, iframe/shadow DOM and a simulated
  consent/challenge wall. No network, no auth, no PII.
- **Full 20-task run:** `WEBRAIN_LIVE_BENCH=1`, manual or nightly, allowlisted
  public pages, `robots.txt` respected, rate-limited, no login/PII/CAPTCHA. Each
  result stores the URL + timestamp; drift is expected and reported, not hidden.
- This keeps PR signal deterministic and avoids using third-party sites as an
  unpaid, unstable test harness. The exact task list is frozen in the benchmark
  PR, not in this ADR.

### Residual open questions (non-blocking)

- Tab ownership/handoff for parallel agents is still absent; per-session
  isolation is the current answer, and it is enough for the planned steps.
- Whether `webrain_exec` should ship as an MCP *mode* or a separate server
  binary is an implementation choice for step 3 (mode keeps one dispatcher).
- The step-6 task list is a product decision; the ADR fixes the constraints, not
  the exact URLs.


## References

- [Browser Harness (markdown)](https://browser-use.com/browser-harness.md) and
  [repo](https://github.com/browser-use/browser-harness) — README, `SKILL.md`,
  `install.md`, `docs/MCP.md`, `run.py`
- [The Bitter Lesson of Agent Harnesses](https://browser-use.com/posts/bitter-lesson-agent-harnesses.md)
- [Hermes case study](https://browser-use.com/case-studies/hermes.md) and
  [BU Bench bake-off JSON](https://browser-use.com/benchmarks/harness-bakeoff-2026-11.json)
- [CodeAct: Executable Code Actions Elicit Better LLM Agents](https://arxiv.org/abs/2402.01030)
- [Microsoft Agent Framework — Agent Harness](https://learn.microsoft.com/en-us/agent-framework/concepts/harness)
- [MCP security best practices](https://modelcontextprotocol.io/docs/2025-11-25/tutorials/security/security_best_practices.md)
- [Runx — deterministic module engine ADR](https://github.com/runxhq/runx/blob/bc91888fe1c4689e064214f8c0a464aed6c629c9/docs/architecture/deterministic-module-engine.md)
  — the 1.5 MB `rquickjs` / 10.6 MB Boa probe numbers (independent, not webrain)
- Current router: `webrain-mcp/src/lib.rs` (`SessionMeta`, `new_session_id`,
  `session_key_for`, stdio session management); `webrain-mcp/src/tools.rs`
  (`SESSION_ROUTED_TOOLS`, `keep_tools`, `js_arg`); CI:
  `.github/workflows/ci.yml` and `.github/workflows/changelog-enforce.yml`
