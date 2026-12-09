# BU Bench V2.1 comparison protocol

Status: **protocol only — no WebRain score has been produced.** This file exists
so a future run is reproducible instead of comparing unrelated numbers.

Upstream: <https://github.com/browser-use/benchmark>, release **v2.1.1**. The
public page summary is <https://browser-use.com/browser-harness> and its raw
data is `benchmarks/harness-bakeoff-2026-11.json` on that site.

## Dataset verification (local only)

The v2.1.1 `BU_Bench_V2.enc` was downloaded and decrypted **in memory only** for
inspection (not committed, not published):

- `n_tasks`: **200**
- `revision`: `2026-09-25-reuters-playback`
- encrypted-file SHA-256: `0c014b056192e261b06f04ed6da6dcf37f2135150cf58c87ea839bd4e150e5c3`
- task IDs: `bu2-001` … `bu2-200` (per-task text/rubric intentionally not recorded here)

This verifies the task set and its revision, not a score. The score requires the
runner, model/judge keys and a WebRain arm as described below.

## What the upstream benchmark measures

- 200 tasks, weighted findings rubric, score 0–100.
- BrowserCode executor, GPT-6.1 Terra medium for the published harness rows;
  findings judge `gpt-5.6-luna`, xhigh.
- 60 minutes per task; one run per row; live sites drift.
- Published rows include Browser Harness, Browser Use, Playwright MCP, Chrome
  DevTools MCP, agent-browser, Stagehand and OpenCode browse.

The tasks are encrypted in `BU_Bench_V2.enc` to keep them out of crawlers and
model training. **Do not publish decrypted tasks or rubrics.**

## Reproduce the upstream baseline

```bash
git clone --branch v2.1.1 --single-branch https://github.com/browser-use/benchmark.git
cd benchmark
uv sync --frozen --python 3.12
curl -fsSL https://bcode.sh/install | bash -s -- --version 0.1.20 --no-modify-path
cp .env.example .env
# set OPENAI_API_KEY (Luna executor + judge)
# set BROWSER_USE_API_KEY (Cloud browser + BrowserCode fetch)
uv run python run_eval.py
```

For a short check: `uv run python run_eval.py --tasks 5` or exact IDs with
`--task-ids bu2-171 bu2-185`. Record the release tag, commit, encrypted-file
checksum and the full `run_data/.../config.json`.

## WebRain arm requirements

A WebRain score is only comparable if all of these match the upstream arm:

1. **Same tasks and judge** — no task subset in the published row.
2. **Same executor model and reasoning effort** — a different model is a
   different row, not a WebRain-vs-Browser-Harness result.
3. **Same browser and timeout** — local Chrome vs Cloud browser is a different
   arm; record it.
4. **WebRain as the browser tool** — the executor must call WebRain's MCP tools
   (navigate/challenge-aware observe/extract/interact) rather than BrowserCode's
   own CDP helpers.
5. **Full evidence** — save task JSON, judge input/output, screenshots and the
   config; do not publish decrypted task text.

There is no WebRain adapter in the upstream runner yet. Until that adapter is
written and the 200-task run completes, the README's BU Bench row stays
**“not run — no score claimed.”**

## Reporting

Put the result in a new table row only after the run:

| Benchmark | Arm | Score | Cost/task | Evidence |
|---|---|---:|---:|---|
| BU Bench V2.1 | Browser Harness / Codex | 70.5 | $0.73 | upstream JSON |
| BU Bench V2.1 | Browser Harness / own loop | 75.0 | $1.06 | upstream JSON |
| BU Bench V2.1 | Browser Use 1.0.3 | 76.0 | $0.67 | upstream JSON |
| BU Bench V2.1 | **WebRain** | **not run** | — | — |

Do not put this score on the same axis as WebRain's 50-page extraction wall
time; one is a rubric score across 200 agent tasks, the other is page throughput.
