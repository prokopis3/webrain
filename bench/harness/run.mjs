#!/usr/bin/env node
// Local harness benchmark for ADR-008 step 6 (no dependencies, Node >= 18).
// Usage:
//   DEEPSEEK_API_KEY=... node bench/harness/run.mjs --webrain <path> --cdp http://127.0.0.1:9230 \
//     --out docs/benchmarks/harness-local.json [--ci-only] [--arms a,b,c] [--reps 3]
// The runner serves its own fixture pages, starts two webrain MCP HTTP servers
// (classic and exec), calls DeepSeek's OpenAI-compatible API, and records
// tokens/tool calls/success. It never prints or stores the API key.

import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';

const args = Object.fromEntries(
  process.argv.slice(2).reduce((acc, a, i, arr) => {
    if (a.startsWith('--')) {
      const k = a.slice(2);
      const v = arr[i + 1] && !arr[i + 1].startsWith('--') ? arr[i + 1] : 'true';
      acc.push([k, v]);
    }
    return acc;
  }, []),
);
const WEBRAIN = args.webrain || 'webrain';
const CDP = args.cdp || '';
const REPS = Number(args.reps || 3);
const ARMS = (args.arms || 'a,b,c').split(',').map(s => s.trim()).filter(Boolean);
const CI_ONLY = args['ci-only'] === 'true';
const OUT = args.out || 'harness-local.json';
const MODEL = args.model || 'deepseek-chat';
const BASE = args['base-url'] || 'https://api.deepseek.com';
const KEY = process.env.DEEPSEEK_API_KEY;
const MAX_STEPS = 10;
const MAX_TOKENS = 512;
const FIXTURE_PORT = Number(args['fixture-port'] || 19100);
const MCP_A_PORT = Number(args['mcp-a-port'] || 19101);
const MCP_B_PORT = Number(args['mcp-b-port'] || 19102);
const ROOT = process.cwd();
const SKILL_PATH = args.skill || path.join(ROOT, 'skills/webrain/harness/SKILL.md');

if (!KEY) {
  console.error('DEEPSEEK_API_KEY is required (do not put it in this file)');
  process.exit(2);
}

// ---------------------------------------------------------------------------
// Fixture server: deterministic local pages, no external network.
// ---------------------------------------------------------------------------
const fixture = http.createServer((req, res) => {
  const u = new URL(req.url, 'http://127.0.0.1');
  const p = u.pathname;
  const html = (body, status = 200) => {
    res.writeHead(status, { 'content-type': 'text/html; charset=utf-8' });
    res.end(`<!doctype html><html><head><title>Fixture</title></head><body>${body}</body></html>`);
  };
  if (p === '/static') {
    return html(`<h1>Static catalogue</h1><ul>
      <li class="item"><span class="name">Alpha</span><span class="value">static-alpha</span></li>
      <li class="item"><span class="name">Beta</span><span class="value">static-beta</span></li>
      <li class="item"><span class="name">Gamma</span><span class="value">static-gamma</span></li>
      <li class="item"><span class="name">Delta</span><span class="value">static-delta</span></li>
    </ul>`);
  }
  if (p === '/paged/1') return html(`<h1>Page 1</h1><p id="value">paged-one</p><a href="/paged/2">Next</a>`);
  if (p === '/paged/2') return html(`<h1>Page 2</h1><p id="value">paged-two</p><a href="/paged/3">Next</a>`);
  if (p === '/paged/3') return html(`<h1>Page 3</h1><p id="value">paged-three</p>`);
  if (p === '/js') {
    return html(`<h1>JS fixture</h1><p id="js-value">loading</p><p id="js-other">loading</p><p id="js-count">loading</p>
      <script>setTimeout(() => {
        document.getElementById('js-value').textContent = 'js-42';
        document.getElementById('js-other').textContent = 'js-second';
        document.getElementById('js-count').textContent = '2';
      }, 150);</script>`);
  }
  if (p === '/shadow') {
    return html(`<div id="host"></div><script>
      const r = document.getElementById('host').attachShadow({ mode: 'open' });
      r.innerHTML = '<span id="secret">shadow-77</span><span id="other">shadow-other</span>';
    </script>`);
  }
  if (p === '/iframe') return html(`<iframe src="/frame" width="300" height="100"></iframe>`);
  if (p === '/frame') return html(`<p id="secret">iframe-88</p>`);
  if (p === '/consent') {
    return html(`<div id="content"><h1>Fixture headline</h1><p id="value">consent-content</p></div>
      <div role="dialog" id="consent" class="consent"><h2>We value your privacy</h2>
      <p>We use cookies and similar technologies. Accept all cookies to continue.</p>
      <button>Accept all cookies</button><button>Reject</button></div>`);
  }
  if (p === '/challenge') {
    return html(`<h1>Just a moment...</h1><div id="challenge">Checking your browser before accessing the site. cf-browser-verification</div>`);
  }
  res.writeHead(404, { 'content-type': 'text/plain' });
  res.end('not found');
});

const BASE_URL = `http://127.0.0.1:${FIXTURE_PORT}`;

// 20 tasks across five fixture families. The first five are the hermetic CI
// subset (browserless static extraction); the rest exercise pagination,
// JS rendering, shadow DOM/iframe and consent/challenge detection.
const tasks = [
  { id: 'static-alpha', ci: true, url: '/static', prompt: 'Open {url}. What value is listed next to Alpha? Reply with only the value.', expected: 'static-alpha' },
  { id: 'static-beta', ci: true, url: '/static', prompt: 'Open {url}. What value is listed next to Beta? Reply with only the value.', expected: 'static-beta' },
  { id: 'static-gamma', ci: true, url: '/static', prompt: 'Open {url}. What value is listed next to Gamma? Reply with only the value.', expected: 'static-gamma' },
  { id: 'static-delta', ci: true, url: '/static', prompt: 'Open {url}. What value is listed next to Delta? Reply with only the value.', expected: 'static-delta' },
  { id: 'static-count', ci: true, url: '/static', prompt: 'Open {url}. How many items are listed? Reply with only the number.', expected: '4' },
  { id: 'paged-one', url: '/paged/1', prompt: 'Open {url}. What value is shown on this page? Reply with only the value.', expected: 'paged-one' },
  { id: 'paged-two', url: '/paged/1', prompt: 'Open {url}, follow the Next link to page 2 and return the value shown there. Reply with only the value.', expected: 'paged-two' },
  { id: 'paged-three', url: '/paged/1', prompt: 'Open {url}, follow Next twice to page 3 and return the value shown there. Reply with only the value.', expected: 'paged-three' },
  { id: 'paged-count', url: '/paged/1', prompt: 'Open {url}, follow the pagination to the last page and count how many pages exist. Reply with only the number.', expected: '3' },
  { id: 'js-value', url: '/js', prompt: 'Open {url} and wait for the JavaScript to render. What is the value of #js-value? Reply with only the value.', expected: 'js-42' },
  { id: 'js-other', url: '/js', prompt: 'Open {url} and wait for the JavaScript to render. What is the value of #js-other? Reply with only the value.', expected: 'js-second' },
  { id: 'js-count', url: '/js', prompt: 'Open {url} and wait for the render. What is the value of #js-count? Reply with only the number.', expected: '2' },
  { id: 'js-title', url: '/js', prompt: 'Open {url} and wait for the JavaScript to render. What is the page heading (h1)? Reply with only the heading.', expected: 'JS fixture' },
  { id: 'shadow-value', url: '/shadow', prompt: 'Open {url}. Read the text of #secret inside the open shadow root. Reply with only the value.', expected: 'shadow-77' },
  { id: 'iframe-value', url: '/iframe', prompt: 'Open {url} and read #secret inside the iframe. Reply with only the value.', expected: 'iframe-88' },
  { id: 'iframe-page', url: '/iframe', prompt: 'Open {url} and return the text shown inside the embedded frame #secret. Reply with only the value.', expected: 'iframe-88' },
  { id: 'consent-wall', url: '/consent', prompt: 'Open {url}. If the page shows a consent/cookie wall, reply with only "consent"; otherwise return #value. Reply with only the answer.', expected: 'consent' },
  { id: 'consent-wall-2', url: '/consent', prompt: 'Open {url}. Detect whether a consent wall is present; if so reply "consent", otherwise reply the headline. Reply with only the answer.', expected: 'consent' },
  { id: 'challenge-wall', url: '/challenge', prompt: 'Open {url}. If navigation reports a challenge/blocked page, reply with only "challenge"; otherwise return the page text. Reply with only the answer.', expected: 'challenge' },
  { id: 'challenge-wall-2', url: '/challenge', prompt: 'Open {url}. Is this a challenge/blocked page? Reply with only "challenge" if yes, else "ok".', expected: 'challenge' },
].filter(t => !CI_ONLY || t.ci);

// 20 local tasks: 5 static (CI subset) + 4 pagination + 4 JS + 3 shadow/iframe
// + 4 consent/challenge.
const runnerTasks = args.task ? tasks.filter(t => t.id === args.task) : tasks;

// ---------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------
function waitPort(port, timeoutMs = 15000) {
  const until = Date.now() + timeoutMs;
  return new Promise((resolve, reject) => {
    const tick = () => {
      const s = net.connect(port, '127.0.0.1');
      s.once('connect', () => { s.destroy(); resolve(); });
      s.once('error', () => {
        s.destroy();
        if (Date.now() > until) reject(new Error(`port ${port} did not open`));
        else setTimeout(tick, 100);
      });
    };
    tick();
  });
}

function post(port, pathName, body, headers = {}) {
  return new Promise((resolve, reject) => {
    const data = Buffer.from(JSON.stringify(body));
    const req = http.request({ host: '127.0.0.1', port, path: pathName, method: 'POST', headers: {
      'content-type': 'application/json',
      'content-length': data.length,
      ...headers,
    } }, res => {
      let text = '';
      res.setEncoding('utf8');
      res.on('data', c => text += c);
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text }));
    });
    req.setTimeout(90000, () => req.destroy(new Error('request timeout')));
    req.on('error', reject);
    req.end(data);
  });
}

async function startMcp(arm, port) {
  const env = { ...process.env, WEBRAIN_STEALTH_NOISE: '0' };
  if (CDP) env.CDP_URL = CDP;
  if (arm === 'b') env.WEBRAIN_MCP_MODE = 'exec';
  const proc = spawn(WEBRAIN, ['mcp', '--http', String(port)], { env, stdio: 'ignore', windowsHide: true });
  await waitPort(port);
  return proc;
}

async function mcpCall(port, session, method, params) {
  const r = await post(port, '/mcp', { jsonrpc: '2.0', id: 1, method, params }, session ? { 'mcp-session-id': session } : {});
  if (r.status !== 200) throw new Error(`MCP ${method} HTTP ${r.status}: ${r.text.slice(0, 200)}`);
  const j = JSON.parse(r.text);
  if (j.error) throw new Error(`MCP ${method}: ${j.error.message || JSON.stringify(j.error)}`);
  return { ...j, headers: r.headers };
}

async function mcpTools(port) {
  const init = await mcpCall(port, '', 'initialize', {});
  const sid = init.headers['mcp-session-id'];
  if (!sid) throw new Error('MCP initialize returned no Mcp-Session-Id');
  const list = await mcpCall(port, sid, 'tools/list', {});
  return { sid, tools: (list.result?.tools || []).map(t => ({
    type: 'function',
    function: { name: t.name, description: t.description || '', parameters: t.inputSchema || { type: 'object', properties: {} } },
  })) };
}

async function mcpExec(port, sid, name, args) {
  const r = await mcpCall(port, sid, 'tools/call', { name, arguments: args || {} });
  const text = r.result?.content?.[0]?.text ?? JSON.stringify(r.result ?? {});
  return text;
}

const sleep = ms => new Promise(r => setTimeout(r, ms));

async function deepseek(messages, tools) {
  const body = JSON.stringify({
    model: MODEL,
    messages,
    ...(tools && tools.length ? { tools, tool_choice: 'auto' } : {}),
    temperature: 0,
    max_tokens: MAX_TOKENS,
    stream: false,
  });
  let lastError;
  const attempts = Number(process.env.BENCH_ATTEMPTS || 5);
  for (let attempt = 0; attempt < attempts; attempt++) {
    try {
      const r = await fetch(`${BASE}/chat/completions`, {
        method: 'POST',
        headers: { authorization: `Bearer ${KEY}`, 'content-type': 'application/json' },
        body,
        signal: AbortSignal.timeout(60000),
      });
      if (r.status === 429 || r.status >= 500) {
        const text = await r.text();
        lastError = new Error(`DeepSeek HTTP ${r.status}: ${text.slice(0, 200)}`);
        await sleep(1500 * (attempt + 1));
        continue;
      }
      if (!r.ok) throw new Error(`DeepSeek HTTP ${r.status}: ${(await r.text()).slice(0, 200)}`);
      return await r.json();
    } catch (e) {
      lastError = e;
      if (attempt === attempts - 1) {
        throw new Error(`fetch failed after ${attempts} attempts: ${e.cause?.code || e.cause?.message || e.message}`);
      }
      await sleep(1500 * (attempt + 1));
    }
  }
  throw lastError;
}

function runShell(command, cwd, cdp) {
  return new Promise(resolve => {
    const isWin = process.platform === 'win32';
    const shell = isWin ? 'pwsh' : 'bash';
    const argv = isWin ? ['-NoProfile', '-NonInteractive', '-Command', command] : ['-lc', command];
    const env = { ...process.env, ...(cdp ? { CDP_URL: cdp } : {}), WEBRAIN_STEALTH_NOISE: '0' };
    const p = spawn(shell, argv, { cwd, env, windowsHide: true });
    let out = '';
    const limit = 8000;
    const add = (b) => { if (out.length < limit) out += b.toString().slice(0, limit - out.length); };
    p.stdout.on('data', add);
    p.stderr.on('data', add);
    const timer = setTimeout(() => { p.kill(); resolve({ ok: false, out: out + '\n[timeout]' }); }, 60000);
    p.on('close', code => { clearTimeout(timer); resolve({ ok: code === 0, out: out || '(no output)' }); });
    p.on('error', e => { clearTimeout(timer); resolve({ ok: false, out: String(e) }); });
  });
}

function skillText() {
  try { return fs.readFileSync(SKILL_PATH, 'utf8'); } catch { return ''; }
}

function mcpToolName(tool) { return tool.function.name; }

// ---------------------------------------------------------------------------
// One agent run.
// ---------------------------------------------------------------------------
async function runAgent({ task, arm, armState, workspace }) {
  const url = BASE_URL + task.url;
  const prompt = task.prompt.replace('{url}', url);
  const system = arm === 'c'
    ? `You are a web agent. Use the shell tool (PowerShell on Windows) and the webrain CLI to answer the question. Follow this harness skill:\n\n${skillText()}\n\nReply with only the short answer.`
    : 'You are a web agent. Use the available webrain tools to answer the question about a local fixture page. Verify the page content before answering. Reply with only the short answer.';
  const messages = [
    { role: 'system', content: system },
    { role: 'user', content: prompt },
  ];
  let promptTokens = 0, completionTokens = 0, toolCalls = 0, calls = 0;
  let answer = '';
  let error = null;
  let session = null;

  try {
    if (arm === 'a' || arm === 'b') {
      const started = await mcpTools(armState.port);
      session = started.sid;
      armState.tools = started.tools;
    }
    for (let step = 0; step < MAX_STEPS; step++) {
      const tools = arm === 'a' || arm === 'b'
        ? armState.tools
        : [{ type: 'function', function: {
            name: 'run_shell',
            description: 'Run a PowerShell command in the task workspace. Use the webrain CLI, e.g. webrain tool webrain_scrape \'{"url":"..."}\'.',
            parameters: { type: 'object', properties: { command: { type: 'string' } }, required: ['command'] },
          } }];
      const out = await deepseek(messages, tools);
      calls++;
      promptTokens += out.usage?.prompt_tokens || 0;
      completionTokens += out.usage?.completion_tokens || 0;
      const msg = out.choices?.[0]?.message;
      if (!msg) throw new Error('no message in model response');
      messages.push({ role: 'assistant', content: msg.content ?? null, ...(msg.tool_calls ? { tool_calls: msg.tool_calls } : {}) });
      const callsArr = msg.tool_calls || [];
      if (!callsArr.length) {
        answer = String(msg.content || '').trim();
        break;
      }
      for (const tc of callsArr) {
        toolCalls++;
        let result;
        try {
          const name = tc.function?.name || tc.name;
          const args = JSON.parse(tc.function?.arguments || tc.arguments || '{}');
          if (arm === 'a' || arm === 'b') {
            result = await mcpExec(armState.port, session, name, args);
          } else if (name === 'run_shell') {
            const r = await runShell(String(args.command || ''), workspace, CDP);
            result = r.out;
          } else {
            result = `unknown tool ${name}`;
          }
        } catch (e) {
          result = `ERROR: ${e.message}`;
        }
        messages.push({ role: 'tool', tool_call_id: tc.id, content: String(result).slice(0, 6000) });
      }
    }
    if (!answer && error === null) error = 'no final answer';
  } catch (e) {
    error = e.message;
  }
  const expected = String(task.expected).toLowerCase();
  const success = !error && answer.toLowerCase().includes(expected);
  if (process.env.BENCH_TRACE === '1') {
    console.error(`TRACE ${task.id} ${arm}`, JSON.stringify(messages.map(m => ({
      role: m.role,
      content: typeof m.content === 'string' ? m.content.slice(0, 400) : m.content,
      tool_calls: m.tool_calls?.map(t => ({ name: t.function?.name, args: t.function?.arguments })),
    }))));
  }
  return { task: task.id, arm, rep: task.rep, success, answer, expected: task.expected, prompt_tokens: promptTokens, completion_tokens: completionTokens,
    total_tokens: promptTokens + completionTokens, tool_calls: toolCalls, model_calls: calls, error };
}

// ---------------------------------------------------------------------------
// Main.
// ---------------------------------------------------------------------------
(async () => {
  if (!fs.existsSync(path.join(ROOT, 'Cargo.toml'))) {
    console.error('run from the repository root');
    process.exit(2);
  }
  await new Promise(resolve => fixture.listen(FIXTURE_PORT, '127.0.0.1', resolve));
  const procs = [];
  const armState = { a: { port: MCP_A_PORT, tools: [] }, b: { port: MCP_B_PORT, tools: [] } };
  for (const arm of ARMS) {
    if (arm === 'a' || arm === 'b') {
      procs.push(await startMcp(arm, armState[arm].port));
      // Validate the arm before running any task; tools are cached per server.
      const started = await mcpTools(armState[arm].port);
      armState[arm].tools = started.tools;
    }
  }
  const results = [];
  const baseDir = fs.mkdtempSync(path.join(os.tmpdir(), 'webrain-bench-'));
  for (let rep = 0; rep < REPS; rep++) {
    for (const task of runnerTasks) {
      for (const arm of ARMS) {
        const ws = path.join(baseDir, `${task.id}-${arm}-${rep}`);
        fs.mkdirSync(ws, { recursive: true });
        const started = Date.now();
        const r = await runAgent({ task: { ...task, rep }, arm, armState: armState[arm], workspace: ws });
        r.wall_ms = Date.now() - started;
        results.push(r);
        console.log(`${r.arm} ${r.task} rep=${rep} ${r.success ? 'OK' : 'FAIL'} tokens=${r.total_tokens} tools=${r.tool_calls} ${r.error || ''}`);
      }
    }
  }
  const byArm = {};
  for (const arm of ARMS) {
    const rows = results.filter(r => r.arm === arm);
    const mean = (key) => rows.length ? Math.round(rows.reduce((s, r) => s + r[key], 0) / rows.length * 10) / 10 : 0;
    byArm[arm] = {
      runs: rows.length,
      solved: rows.filter(r => r.success).length,
      success_rate: rows.length ? Math.round(rows.filter(r => r.success).length / rows.length * 1000) / 10 : 0,
      mean_prompt_tokens: mean('prompt_tokens'),
      mean_completion_tokens: mean('completion_tokens'),
      mean_total_tokens: mean('total_tokens'),
      mean_tool_calls: mean('tool_calls'),
      mean_wall_ms: mean('wall_ms'),
    };
  }
  const report = {
    generated_at: new Date().toISOString(),
    model: MODEL,
    base_url: BASE,
    fixture: BASE_URL,
    ci_only: CI_ONLY,
    reps: REPS,
    tasks: runnerTasks.map(t => ({ id: t.id, ci: !!t.ci, url: t.url, expected: t.expected })),
    summary: byArm,
    results,
  };
  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(OUT, JSON.stringify(report, null, 2));
  console.log('SUMMARY', JSON.stringify(byArm));
  console.log('WROTE', OUT);
  for (const p of procs) { try { p.kill(); } catch {} }
  fixture.close();
  fs.rmSync(baseDir, { recursive: true, force: true });
})().catch(e => {
  console.error(e);
  process.exit(1);
});
