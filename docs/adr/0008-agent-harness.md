# ADR-008: an agent-harness path for the 19-tool surface

- **Status:** Proposed (draft PR, no code in this change)
- **Project:** webrain
- **Date:** 2026-12-11
- **Related:** ADR-002 (intent tool surface and central dispatch), ADR-003
  (Copilot SDK + BYOK chat), `webrain-mcp/src/tools.rs` (`list_tools`,
  `map_surface`, `call_tool`), `webrain-cli/src/chat_session.rs` (`system_prompt`,
  tool allowlist), `skills/webrain/SKILL.md`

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
| F. Embedded JS runtime + editable helpers | Closest to Browser Harness; true code mode; no Python | New dependency (`rquickjs`/`boa`), sandbox, async CDP bindings, long tail | 4–6 weeks / high | **Only if E/D metrics justify** |
| G. Replace MCP with CLI-only | Simplest harness story | Breaks MCP clients; loses webrain's main distribution | Large / high | Reject |

**Decision:** pursue **C → D → E → (F if measured)**. Do not remove or rename the
19 tools. Additions are opt-in (`WEBRAIN_MCP_MODE=exec` or a preset) and share the
same dispatcher. Nothing in this ADR ships code; each step is its own PR.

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

**Acceptance:** 20-task experiment (below) shows ≥30 % prompt-token reduction and
non-inferior success with no more tool calls per task; the 19-tool mode still
passes the workspace tests. **Risk:** a DSL that only batches calls can become a
worse menu; measure before investing further.

### Step 4 — `webrain_cdp`: one raw CDP method call (3–5 days)

`{ method, params, session_id? }` exposed via MCP and `webrain cdp`, default-off,
allowlist/denylist, redaction of secrets, approval + audit log. This is the
long-tail escape hatch for cross-origin iframes, shadow DOM, network
interception, and `Emulation.*` without adding tools per feature.

**Acceptance:** a documented real task that the 19 tools cannot do (e.g.
cross-origin iframe click, `Network.setBlockedURLs`) works; dangerous methods are
denied with a clear error; a security review signs off. **Risk:** raw CDP can
exfiltrate page state; treat it like `run_shell`, not like `navigate`.

### Step 5 — Full code harness (4–6 weeks, conditional)

An embedded JS runtime (evaluate `rquickjs` vs `boa`) with async bindings
(`cdp`, `page`, `tabs`, `waitFor`), a writable `agent_helpers.js`, a skill, and
one tool. This is the real Browser Harness analogue without Python. It only
starts if steps 3–4 show the same token/composition benefit on webrain tasks.

**Acceptance:** the Browser-Harness-style task set (upload, iframe, shadow DOM,
network interception) passes with persisted helpers; sandbox/timeouts and a
security review are in place; no Python dependency. **Risk:** highest
maintenance and attack surface in this list.

### Step 6 — Measure and decide (3–5 days, gates 3–6)

Experiment, not vibes:

- **Tasks:** 20 representative webrain tasks (static extract, paginated batch,
  authenticated flow, JS SPA, challenge, file download, multi-tab).
- **Arms:** (a) current 19 tools, (b) `webrain_exec`, (c) CLI + `webrain-harness`
  skill. 3 repetitions per task, paired by task.
- **Metrics:** input tokens per solved task, tool calls, success, wall time, cost.
- **Decision rule:** adopt D by default if tokens drop ≥30 % and success is
  non-inferior (paired CI); proceed to E if the long-tail tasks still fail; stop
  at C if neither holds.

Publish the raw JSON under `docs/benchmarks/` and link it from the PR, the way the
harness-bakeoff JSON is published.

## Success metrics

| Metric | Baseline | Target |
|---|---|---|
| Prompt tokens per request | 9 820 schema tokens | ≤ 3 000 for the exec mode |
| Tool calls per multi-step task | measured in step 6 | −30 % |
| Task success | current 19 tools | non-inferior (paired CI) |
| p95 wall time | measured | no worse than +10 % |
| Security findings | — | none unresolved before step 4/5 merge |

## Consequences

**Positive:** a measured, reversible route to composition; no big-bang MCP
rewrite; the 19 tools remain for existing clients; the skill layer ships
immediately; the prompt drift is fixed regardless.

**Negative / risks:** `webrain_exec` may not beat the menu on token cost; raw CDP
and embedded code are security-sensitive; two surfaces (classic + exec) must be
documented and tested; effort estimates are engineering estimates, not
commitments; the agent loop remains external (Copilot SDK), so loop-level gains
like Browser Harness's +4.6 cannot be claimed without replacing the loop — out of
scope.

## Non-goals

- Removing the 19 tools or changing their semantics.
- Python in the codebase (AGENTS.md rule 3).
- Cloud browser provisioning, recordings/video, or tab ownership in this plan.
- Custom-model fine-tuning or a Browser Use-style cloud benchmark.
- Replacing `webrain chat`'s Copilot runtime.

## Open questions

1. Should `webrain_exec` steps share one browser session by default, and what is
   the isolation story for parallel agents?
2. Is `webrain_cdp` acceptable as a default-off tool, or does it require a
   separate install flag?
3. For step 5, is an embedded JS engine worth the binary size versus a
   JSON-step DSL plus `webrain_cdp`?
4. Which benchmark tasks are allowed to hit real third-party sites in CI?

## References

- [Browser Harness (markdown)](https://browser-use.com/browser-harness.md) and
  [repo](https://github.com/browser-use/browser-harness) — README, `SKILL.md`,
  `install.md`, `docs/MCP.md`, `run.py`
- [The Bitter Lesson of Agent Harnesses](https://browser-use.com/posts/bitter-lesson-agent-harnesses.md)
- [Hermes case study](https://browser-use.com/case-studies/hermes.md) and
  [BU Bench bake-off JSON](https://browser-use.com/benchmarks/harness-bakeoff-2026-11.json)
- [CodeAct: Executable Code Actions Elicit Better LLM Agents](https://arxiv.org/abs/2402.01030)
- [Microsoft Agent Framework — Agent Harness](https://learn.microsoft.com/en-us/agent-framework/concepts/harness)
