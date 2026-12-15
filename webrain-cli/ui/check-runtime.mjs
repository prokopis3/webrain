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
for (const cmd of ["schedules", "workspace", "objective", "runtime"]) {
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
  '("GET", "/objective")',
  '("GET", "/runtime")',
  '("POST", "/runtime")',
]) {
  assert.ok(srv.includes(route), `chat_server is missing ${route}`);
}

// Every probe the pick list offers has a server arm, and vice versa.
for (const what of ["peers", "eventlog", "visibility", "flags", "board", "canvas", "workflows", "remote"]) {
  assert.ok(src.includes(`["${what}",`), `PROBES is missing ${what}`);
  assert.ok(srv.includes(`"${what}" =>`), `/runtime has no arm for ${what}`);
}

// The pick rows route through `runPick`, like rewind already did.
assert.ok(src.includes('act: "schedule-stop"'), "a schedule row has no action");
assert.ok(src.includes('r.act === "schedule-stop"'), "schedule-stop is not dispatched");
assert.ok(src.includes('act: "workspace-open"'), "a workspace row has no action");
assert.ok(src.includes('r.act === "workspace-open"'), "workspace-open is not dispatched");
assert.ok(src.includes('r.act === "runtime-probe"'), "runtime-probe is not dispatched");

console.log("runtime commands: 34 assertions passed");
