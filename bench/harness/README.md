# Local harness benchmark (ADR-008 step 6)

Local, deterministic benchmark comparing three ways to drive webrain with the
same model:

- **a — 19 MCP tools**: the classic `webrain mcp` surface (`tools/list` schemas
  passed to the model).
- **b — `webrain_exec`**: `WEBRAIN_MCP_MODE=exec`, one schema whose steps run
  normal webrain tool calls on one routed session.
- **c — CLI + `webrain-harness` skill**: one `run_shell` tool, the bundled skill
  in the system prompt, and `webrain` CLI commands.

## Tasks

`bench/harness/run.mjs` starts its own local fixture HTTP server and defines
**20 tasks** across five families:

| Family | Tasks | Hermetic CI subset |
|---|---:|---|
| static extraction (browserless) | 5 | yes (all 5) |
| pagination | 4 | no |
| JS-rendered page | 4 | no |
| shadow DOM / iframe | 3 | no |
| consent / challenge walls | 4 | no |

Each task's success is the expected value appearing in the final answer; tool
calls, model calls, prompt/completion tokens and wall time are recorded per run.
The raw JSON is under `docs/benchmarks/` (`harness-local-3rep.json` for the local
20 × 3 × 3 run, `harness-local-3rep-arm-b.json` for the arm-B rerun after the
retry increase, and `harness-local-1rep.json` for the single-rep smoke).

## Run

```sh
# PowerShell on Windows; use the built webrain with the chat feature for the CLI arm
$env:DEEPSEEK_API_KEY = "<key>"        # never commit the key
$env:CDP_URL = "http://127.0.0.1:9230" # real Chrome for browser tasks
node bench/harness/run.mjs `
  --webrain target/debug/webrain.exe `
  --cdp http://127.0.0.1:9230 `
  --reps 3 --out docs/benchmarks/harness-local-3rep.json
```

CI subset (no third-party sites; static fixture pages only):

```sh
node bench/harness/run.mjs --webrain target/debug/webrain.exe --ci-only --reps 3 \
  --out docs/benchmarks/harness-local-ci-3rep.json
```

The fixture server binds `127.0.0.1:19100`; the two MCP servers use
`127.0.0.1:19101` (classic) and `127.0.0.1:19102` (exec). The runner starts and
stops both MCP servers itself and never writes the API key to disk.

## Local result (2026-12-16, `deepseek-chat`)

`docs/benchmarks/harness-local-3rep.json` — 20 tasks × 3 arms × 3 reps:

| Arm | Solved | Mean total tokens | Mean tool calls | Mean wall |
|---|---:|---:|---:|---:|
| a — 19 MCP tools | 60/60 | 40 502 | 1.9 | 4.4 s |
| b — `webrain_exec` | 60/60¹ | 2 625 | 1.5 | 3.4 s |
| c — CLI + skill | 60/60 | 6 750 | 1.7 | 6.5 s |

¹ The original arm-B run was 59/60: one DeepSeek `fetch failed` before a final
answer, not a task failure. Raising the benchmark's transport retries from 3 to
5 (`BENCH_ATTEMPTS`) and rerunning the unchanged arm gave **60/60**, including
the previously failed `paged-three` rep 2 (`docs/benchmarks/harness-local-3rep-arm-b.json`).
The first run before the `webrain_exec` schema listed its ops had the model
guessing `extract` without a mode and looping; that schema guidance was the only
product change between runs.

Hermetic 5-task CI subset (`docs/benchmarks/harness-local-ci-3rep.json`, 15 runs
per arm): 15/15 each; mean total tokens **27 673 / 1 900 / 4 808**; mean tool
calls 1 / 1 / 1; mean wall 3.3 / 1.8 / 3.1 s.

