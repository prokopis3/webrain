// The page now reaches the runtime namespaces it never asked for: the schedule
// registry, the session workspace files, the autopilot objective, and the
// read-only probes (`/runtime?what=`). Each is one call from a `/` command, so
// the wiring is what has to stay: a route in the server, a catalog row, a
// branch in `pick`, and — for the ones that act on a row — a `runPick` arm.
//
//   node check-runtime.mjs        (from webrain-cli/ui)
import { readFileSync } from "node:fs";
import { strict as assert } from "node:assert";

const src = readFileSync(new URL("./src/App.svelte", import.meta.url), "utf8");
const srv = readFileSync(new URL("../src/chat_server.rs", import.meta.url), "utf8");

// The catalog is the only way a `/` command is offered; a handler with no row is
// unreachable, and a row with no handler answers a blank note.
for (const cmd of ["schedules", "workspace", "changes", "objective", "runtime"]) {
  assert.ok(
    srv.includes(`json!({"name": "${cmd}", "kind": "cmd"`),
    `catalog is missing /${cmd}`,
  );
  assert.ok(src.includes(`o.name === "${cmd}"`), `/${cmd} has no handler`);
}

// Server routes the branches call.
for (const route of [
  '("GET", "/schedules")',
  '("POST", "/schedules")',
  '("GET", "/workspace")',
  '("GET", "/changes")',
  '("GET", "/objective")',
  '("GET", "/runtime")',
  '("POST", "/runtime")',
  '("POST", "/tasks")',
]) {
  assert.ok(srv.includes(route), `chat_server is missing ${route}`);
}

// Every probe the pick list offers has a server arm, and vice versa.
for (const what of ["peers", "eventlog", "visibility", "flags", "board", "canvas", "workflows", "plugins", "sandbox", "activity", "accounts", "interests", "remote"]) {
  assert.ok(src.includes(`["${what}",`), `PROBES is missing ${what}`);
  assert.ok(srv.includes(`"${what}" =>`), `/runtime has no arm for ${what}`);
}

// The runtime gates interactive delegation on registered interest: every event
// the reader answers must be in HOST_INTERESTS and registered before the first
// turn, then released when the reader ends. An MCP auth handler is what makes
// the SDK register `mcp.oauth_required` for the page's sign-in card.
for (const kind of ["elicitation.requested", "sampling.requested", "command.queued"])
  assert.ok(srv.includes(`"${kind}"`), `HOST_INTERESTS is missing ${kind}`);
assert.ok(srv.includes("register_interest(p)"), "no event interest is registered");
assert.ok(srv.includes("release_interest(p)"), "event interest is never released");
const sess = readFileSync(new URL("../src/chat_session.rs", import.meta.url), "utf8");
assert.ok(sess.includes("impl McpAuthHandler for NoMcpAuth"), "no MCP auth handler");
assert.ok(sess.includes("with_on_auth_request(Arc::new(NoMcpAuth))"), "MCP auth handler is not installed");

// The schedules panel: a dialog with the list, the picked task and the new-task
// form, opened from the dock and from `/schedules`.
for (const s of [
  "let schedOpen = $state(false)",
  "async function loadSchedules()",
  "async function stopSchedule(id)",
  "async function createSchedule()",
])
  assert.ok(src.includes(s), `schedules panel is missing ${s}`);

// History tab: the registry only knows what is armed now, so past tasks come
// from the event log; and edit is a swap (arm the new one, cancel the old id).
assert.ok(srv.includes('param(query, "history")'), "GET /schedules has no history branch");
assert.ok(srv.includes('"session.schedule_created"'), "the history read filters no event types");
assert.ok(src.includes("async function loadSchedHistory()"), "no history loader");
assert.ok(src.includes("/schedules?history=1"), "the history tab calls no route");
assert.ok(src.includes("let schedTab = $state"), "no armed/history tab state");
assert.ok(src.includes("function beginEdit(e)"), "no in-place edit prefill");
assert.ok(src.includes("stopSchedule(schedEditing)"), "an edit never cancels the old id");
assert.ok(src.includes('`replace #${schedEditing}`'), "the form does not say it replaces a task");
assert.ok(src.includes("openSchedules();"), "/schedules does not open the panel");
assert.ok(src.includes("ICON.clock"), "no dock button for automation tasks");

// The token cost of an MCP server's tool definitions: asked by the server,
// shown beside the server's status in `/mcp`.
assert.ok(srv.includes("get_tool_token_breakdown("), "GET /mcp asks no token breakdown");
assert.ok(src.includes("t.serverName"), "/mcp ignores the token breakdown");

// The pick rows route through `runPick`, like rewind already did.
assert.ok(src.includes('act: "workspace-open"'), "a workspace row has no action");
assert.ok(srv.includes("workspaces().diff(req)"), "GET /changes computes no diff");
assert.ok(src.includes('act: "change-show"'), "a changes row has no action");
assert.ok(src.includes('r.act === "change-show"'), "change-show is not dispatched");
assert.ok(src.includes('r.act === "workspace-open"'), "workspace-open is not dispatched");
assert.ok(src.includes('r.act === "runtime-probe"'), "runtime-probe is not dispatched");

// Events the runtime sends that this page used to drop entirely.
for (const c of [
  'case "session.autopilot_stopped":',
  'case "session.autopilot_objective_changed":',
  'case "session.handoff":',
  'case "session.snapshot_rewind":',
  'case "session.binary_asset":',
  'case "command.queued":',
  'case "command.completed":',
])
  assert.ok(src.includes(c), `${c} is not handled`);

// A queued command is answered by the server, and the default event arm no
// longer falls through into the MCP health arm (a phantom "mcp" banner).
assert.ok(srv.includes("async fn run_queued_command("), "command.queued has no responder");
assert.ok(/return activity\(f\.type, d\);\r?\n\s*\/\/ The tool server/.test(src), "default falls through");

// An MCP server's OAuth ask is a sign-in action, not a dead-end note.
assert.ok(srv.includes('("POST", "/mcp/oauth")'), "chat_server is missing the mcp oauth route");
assert.ok(srv.includes("mcp().oauth().login("), "the mcp oauth route starts no login");

// Approvals: the runtime allow-all posture, a reset of its session approvals and
// a row on `/agents` that cancels a sub-agent.
assert.ok(srv.includes("get_allow_all("), "GET /approvals asks no allow-all state");
assert.ok(srv.includes("reset_session_approvals("), "POST /approvals has no reset branch");
assert.ok(srv.includes("TasksCancelRequest"), "POST /tasks cancels nothing");
assert.ok(src.includes("async function resetApprovals()"), "no reset action in the approvals panel");
assert.ok(src.includes("allowAll = j.allowAll"), "the allow-all posture is not read");
assert.ok(src.includes('act: "task-cancel"'), "an agents row has no cancel action");
assert.ok(src.includes('r.act === "task-cancel"'), "task-cancel is not dispatched");
assert.ok(src.includes('act: "mcp-oauth"'), "the oauth card has no action");
assert.ok(src.includes('r.act === "mcp-oauth"'), "mcp-oauth is not dispatched");

console.log("runtime commands: 51 assertions passed");
