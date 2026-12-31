# ADR-010: Runtime panic safety — fail with an error, not a crash

- **Status:** Accepted (2026-12-31)
- **Project:** webrain
- **Related:** `webrain-core/src/engines.rs`, `webrain-core/src/install.rs`,
  `webrain-core/src/video.rs`, `webrain-core/src/backends/cdp.rs`,
  `webrain-cli/src/chat_tools.rs`, `webrain-mcp/src/lib.rs`,
  [Cloudflare outage postmortem](https://blog.cloudflare.com/18-november-2025-outage)

## Context

The November 18, 2025 Cloudflare outage was triggered when a runtime validation
error (`Err`) met a Rust `Result::unwrap()` in a worker hot path. The panic
propagated through the fleet as 5xx failures and restart loops. Webrain is a
local single-user Rust CLI/MCP server, not a fleet proxy, but the same rule
applies: a panic in an MCP/HTTP worker or shared-state thread kills the request
or poisons state instead of returning a useful error.

Codebase-memory graph inspection and production-only Clippy panic lints
(`unwrap_used`, `expect_used`, `panic`, `unreachable`) identified the runtime
sites worth hardening.

## Decision

1. **Runtime inputs and worker results return errors.** Convert `unwrap`/`expect`
   on fallible network, filesystem, environment, or worker results into an
   `anyhow::Error` or a safe fallback. The wreq impersonation runtime/worker now
   returns an error instead of panicking, and missing HTTP responses in
   `download_files` / `PdfSource::open` are explicit errors.
2. **Recover shared locks after a worker failure.** Downloads and chat job/log
   registries use `unwrap_or_else(|p| p.into_inner())`. The join boundary already
   reports a worker failure; recovery prevents a second panic on a poisoned mutex.
3. **Fallback estimates beat panics for non-critical accounting.** If the bundled
   BPE tokenizer cannot initialize, token usage reports `chars / 4` instead of
   panicking.
4. **Keep only proven invariants as expectations.** Constant regexes, HMAC's
   any-length key contract, build-script failures, and test code may `expect`.
   Session IDs still fail hard on OS CSPRNG failure — never substitute a weak
   fallback for a bearer token.
5. **Local input validation remains explicit.** `drag_path` handles an empty
   point list as an error; guarded `Option` branches do not use panic as control
   flow. Local vision without its local server stack returns an error.

## Consequences

- A failed wreq worker or missing HTTP response produces a normal tool error and
  allows the caller/fallback chain to continue.
- A panicking download or chat worker is reported once; peers can still read
  the shared map/log instead of crashing on lock poison.
- The successful paths and capabilities are unchanged; no new dependencies or
  configuration knobs were added.

## Verification

- `cargo test -p webrain-core impersonation_worker_panic_becomes_error`
  (success result and worker panic converted to `Err`).
- `cargo test -p webrain-cli --features chat poisoned_job_lock_is_recovered`.
- Production-only Clippy panic-lint scan after the change leaves only build-time,
  compile-time-regex, HMAC, OS-CSPRNG, and runtime-name invariant expects.
