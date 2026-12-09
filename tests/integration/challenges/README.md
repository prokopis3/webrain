# Challenge integration benchmark

This directory defines the **manual/controlled** challenge benchmark for WebRain.
It is intentionally not part of `cargo test`: live challenge sites are
third-party infrastructure, change without notice, and must only be exercised
where you have permission.

## What this measures

| Test | Expected evidence |
|---|---|
| Cloudflare interstitial | challenge gone **and** target content marker present |
| Turnstile managed widget | valid response token (presence only) **and** target content |
| Turnstile interactive | automatic or explicitly human-assisted result + target content |
| reCAPTCHA v2 | verified response token presence + target content |
| hCaptcha | verified response token presence + target content |
| Challenge session reuse | a later navigation on the same profile succeeds without a new gate |
| Hard WAF / IP block | correct failure classification; no false success |

A token, a clicked checkbox, or a blank `challenge` field alone is **not** a
pass. Every row must also prove the intended destination loaded.

## Record per run

- WebRain version and commit.
- Browser/engine (`Chrome 158`, `obscura 0.2.7`, etc.) and version.
- Headed/headless mode; profile/service name.
- Challenge provider and classification (`interstitial`, `widget`, `puzzle`,
  `hard_block`).
- Completed automatically, by vision, or by a human.
- Wall time from first navigation to verified target content.
- Whether a token was present (never record the token value).
- `challenge` value after the attempt.
- A target-content assertion (URL, title, selector, or expected text).

## Run protocol

Use a controlled fixture or a challenge site you are authorized to test.

1. Start real Chrome with a persistent profile:
   `webrain launch <service> <profile> <url>`.
2. Attach WebRain to that Chrome (`CDP_URL=http://127.0.0.1:9222`).
3. `webrain_navigate` the challenge URL and record `challenge`/`crippled`.
4. If a widget appears, use the flow in
   [`skills/webrain/workflows/captcha-solve.md`](../../../skills/webrain/workflows/captcha-solve.md).
5. After the token/attempt, call `webrain_navigate` again or evaluate a
   target-content marker. Record whether it is the real page or still a shell.
6. For session reuse, navigate a second protected page on the same profile and
   repeat the verification.
7. For hard blocks, record the explicit `blocked` result; do not retry as if it
   were a transient timeout.

## Current status

No live challenge run is checked in. The table above is the acceptance matrix;
results must name the environment and date, and must not be generalized into a
"bypass rate". The code paths under test are:

- `webrain-core/src/backends/cdp.rs` — `wait_out_challenge`,
  `wait_turnstile_token`.
- `webrain-core/src/login.rs` — native login and challenge handling.
- `webrain-core/src/browser.rs` — `detect_antibot`, `detect_chrome_error`,
  `detect_crippled`.
