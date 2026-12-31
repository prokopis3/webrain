# ADR-009: SERP browser lifecycle — one normal-profile Chrome

- **Status:** Accepted (2026-12-31)
- **Project:** webrain
- **Related:** `webrain-cli/src/main.rs` (`serp` arm), `webrain-mcp/src/lib.rs`
  (`serp` handler), `webrain-core/src/serp.rs` (`browser_search`,
  `resolve_google_redirect_in_tab`), `webrain-core/src/launch.rs`
  (`chrome_launch_args`, `launch_chrome`, `launch_chrome_default`), ADR-006

## Context

`webrain serp "query" --engine google` needs a real CDP browser. The reported
symptom was **two browsers per command: one incognito window and one real Chrome
window with a profile**. Codebase-memory graph inspection and the release
history locate the trigger in the released **v0.24.3** launch path:

1. The old `launch_chrome_guest` passed `--incognito` for the Google SERP
   browser.
2. Google's opaque `/goto?url=…` result links are resolved in scratch tabs via
   `CdpBackend::open_tab` → `Target.createTarget`.
3. Inside an incognito Chrome, `Target.createTarget` creates the tab in the
   default (real-profile) context, which opens a second real Chrome window.

PR #207 (`3d5dc5e`, shipped in v0.25.0) removed `--incognito` and
`launch_chrome_guest`, and switched SERP to normal Chrome with a per-endpoint
profile. A stale installed `webrain 0.24.3` binary still exhibits the old
behaviour; `webrain --version` distinguishes it from the fixed 0.25.0+ builds.

## Decision

1. **Profile Chrome launches are always normal Chrome.** `chrome_launch_args`
   emits `--remote-debugging-port`, `--remote-debugging-address=127.0.0.1`, a
   persistent `--user-data-dir`, standard automation flags, optional
   `--headless=new`/`--proxy-server`, and `about:blank`. It never emits
   `--incognito` or `--guest`.
2. **One browser per SERP run, from one engine policy.** CLI and MCP share
   `engine_needs_browser` and `engine_has_captcha_wall`. Google and unkeyed
   Brave attach to a live `CDP_URL`/9222 endpoint when available; otherwise they
   launch normal Chrome on the loopback endpoint with a per-endpoint profile
   (`serp/google`, `serp/google-<port>`, `serp/brave`). Baidu and Yandex are
   HTTP-first: only an empty/walled reply triggers a one-shot normal-Chrome
   fallback (attach first, then launch). Single-engine Google stays warm between
   runs; CLI one-shot launches hold and kill at exit. `--fresh` uses a new
   profile and free port; `--http` / MCP `http: true` never touches a browser.
3. **Scratch tabs stay in the same normal-profile browser.** Opaque Google
   redirects use `Target.createTarget` in the default context — no separate
   browser context or second browser process.
4. **Guest mode is limited to the explicit bare `webrain launch` path.**
   `launch_chrome_default` keeps `--guest` for that clean-browsing command; SERP
   never calls it.
5. **Regression coverage pins the launch args.** The unit test
   `profile_chrome_launch_args_never_request_incognito_or_guest` fails if a
   future change reintroduces transient-profile flags into profile Chrome.
6. **Engine/fallback decisions are shared.** Core exposes the browser-required
   and captcha-wall predicates; CLI and MCP both honor the `http` opt-out,
   fall back to HTTP only for engines that have an HTTP path, and rely on the
   serialized launch lock / loopback port check to avoid a second Chrome.

## Consequences

- A Google SERP run opens one Chrome process/window; consent/session cookies
  remain in that profile and scratch redirect tabs reuse it.
- Users on v0.24.3 or older must update the binary (`webrain upgrade`, package
  manager, or a current build); the repository's current code is already
  single-browser. Do not diagnose from a stale PATH binary without checking
  `webrain --version`.
- Any future need for ephemeral isolation must use a distinct normal profile
  and loopback port, not `--incognito` with CDP tab creation.

## Verification

- Codebase-memory graph: `launch_chrome` → `launch_chrome_opt` →
  `chrome_launch_args`; no current Rust launch path contains `--incognito`;
  `launch_chrome_default`'s only caller is the CLI `launch` command.
- `cargo test -p webrain-core profile_chrome_launch_args_never_request_incognito_or_guest`
  (plus the workspace test suite).
