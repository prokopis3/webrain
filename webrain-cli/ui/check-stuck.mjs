// A turn can end without the frames that would settle it: the runtime drops a
// tool's completion when the call is interrupted, and an SSE reader that lagged
// behind can miss `assistant.idle` outright. These assertions pin the three
// recovery rules the page keeps: a running row is closed when the turn ends, the
// turn flag is reconciled against the server, and the context ring belongs to
// the conversation on screen.
//
//   node check-stuck.mjs        (from webrain-cli/ui)
import { readFileSync } from "node:fs";
import { strict as assert } from "node:assert";

const src = readFileSync(new URL("./src/App.svelte", import.meta.url), "utf8");

// `closeRuns` is the one place a stale `run` row is settled.
const start = src.indexOf("  function closeRuns(");
const end = src.indexOf("\n  }", start);
assert.ok(start > 0 && end > start, "closeRuns not found in App.svelte");
const closeRuns = new Function(src.slice(start, end + 4) + "\n  return closeRuns;")();

const run = { id: 1, kind: "tool", name: "webrain_serp", status: "run", note: "approved" };
const ok = { id: 2, kind: "tool", name: "webrain_serp", status: "ok", note: "" };
const say = { id: 3, kind: "assistant", text: "hello" };
const out = closeRuns([run, ok, say]);
assert.equal(out[0].status, "fail", "a running tool row is left spinning");
assert.ok(out[0].note.includes("no result"), "the closed row does not say why");
assert.equal(out[1].status, "ok", "a finished row is rewritten");
assert.equal(out[1].note, "", "a finished row's note is rewritten");
assert.deepEqual(out[2], say, "a non-tool row is touched");

// Every way a turn ends closes the rows left behind.
for (const hook of ['case "assistant.idle":', 'case "session.idle":']) {
  const at = src.indexOf(hook);
  assert.ok(at > 0, `${hook} not found`);
  assert.ok(
    src.indexOf("items = closeRuns(items);", at) > 0 &&
      src.indexOf("items = closeRuns(items);", at) - at < 400,
    `${hook} does not settle running rows`,
  );
}
assert.ok(
  src.includes('if (String(what).includes("interrupted"))'),
  "the runtime's interrupted_tools warning does not settle the row it names",
);

// A completion whose start was missed still finds its row.
assert.ok(src.includes("let id = cards.get("), "tool.execution_complete has no fallback match");
assert.ok(src.includes('i.kind === "tool" && i.status === "run"'), "the fallback ignores run rows");

// The turn flag is reconciled against the server, not only lowered by a frame.
assert.ok(src.includes("async function syncBusy()"), "no busy reconciliation");
assert.ok(src.includes("setInterval(syncBusy, 4000)"), "the watchdog does not run");
assert.ok(src.includes('case "webrain.gap":'), "a lagged fan-out is not handled");
assert.ok(src.includes("} else if (busy && busyAck && onScreen?.busy === false"), "a list read cannot lower busy");

// The context window is the conversation's own.
assert.ok(src.includes("async function seedCtx(id = current)"), "seedCtx is not per conversation");
assert.ok(src.includes("let ctxConvo = $state"), "the ring records no conversation");
assert.ok(src.includes("seedCtx(id);"), "switching threads does not re-read the ring");

// A reload or a reconnect restores the server state no transcript row carries:
// a pending ask card, the queue, the todo rail.
assert.ok(src.includes("function reconcile()"), "no reconcile on reconnect");
const reconcile = src.slice(src.indexOf("function reconcile()"), src.indexOf("function reconcile()") + 220);
for (const call of ["loadPending();", "loadQueue();", "syncTodos(false, true);"]) {
  assert.ok(reconcile.includes(call), `reconcile skips ${call}`);
}
const onopen = src.slice(src.indexOf("es.onopen"), src.indexOf("es.onerror"));
assert.ok(onopen.includes("reconcile();"), "a reconnect does not restore pending cards");
const boot = src.slice(src.indexOf("$effect(() => untrack(() => {"), src.indexOf("const watchdog"));
assert.ok(
  boot.includes("loadQueue();") && boot.includes("syncTodos(false, true);"),
  "boot does not restore the queue or the todo rail",
);

// Events the runtime sends that a reconnect or a reload used to drop entirely.
for (const c of [
  'case "session.schedule_created":',
  'case "session.schedule_cancelled":',
  'case "session.schedule_rearmed":',
  'case "session.permissions_changed":',
  'case "assistant.server_tool_progress":',
  'case "mcp.oauth_required":',
])
  assert.ok(src.includes(c), `${c} is not handled`);

// The hosted-tool label reaches the spinner and cannot outlive the turn.
assert.ok(src.includes("if (serverTool) return serverTool;"), "the hosted-tool label is never shown");

console.log("stuck rows: 31 assertions passed");
