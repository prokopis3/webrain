# ADR-006: Chrome anti-detect — CDP control, not native binary patching

- **Status:** Accepted (2026-12-01)
- **Project:** webrain
- **Related:** `docs/adr/rust-stealth-browser-research.md`, `docs/FEATURE_GAPS.md` (T1),
  `webrain-core/src/launch.rs`, `webrain-core/src/backends/cdp.rs`

## Context

The question was whether the Rust binary can drive real Chrome and **patch Chrome
itself** to beat Google's anti-bot checks. The immediate trigger was a Google
`/sorry` reCAPTCHA: a real Chrome and obscura both received it, and an obscura
screenshot showed an unrendered iframe, proving the block is not a missing
image solve.

This ADR records what the binary can do today, why native Chrome patching is a
bad fit, and which anti-detect direction is worth engineering.

## Findings (source-verified)

### 1. The binary already handles Chrome without chromedriver

- `chrome_path()` (`launch.rs:21`) resolves real Chrome first, then Edge, then
  Chrome for Testing; `WEBRAIN_CHROME` overrides the executable.
- `launch_chrome_opt()` (`launch.rs:232`) spawns Chrome with
  `--remote-debugging-port`, a persistent `--user-data-dir`, `--proxy-server`
  when supplied, and headed/`--headless=new` modes. There is no chromedriver and
  therefore no `cdc_`/webdriver injection to patch.
- `CdpBackend::attach_and_init()` (`cdp.rs:1731`) attaches over CDP and applies
  page initialization before navigation.

### 2. Stealth is CDP/JS-level, deliberately

`attach_and_init` currently:

- does **not** enable `Runtime.enable` (patchright's “biggest leak”);
- does **not** forge a User-Agent — a forged UA mismatches Chrome's real TLS and
  `Sec-CH-UA`; real Chrome speaks its own consistent identity;
- does **not** call `Emulation.setAutomationOverride` (a detectable CDP signal);
- sets timezone/locale only when `WEBRAIN_TZ`/`WEBRAIN_LOCALE` are configured;
- blocks fingerprinting/tracker hosts;
- injects `stealth_js()` (`cdp.rs:84`) via
  `Page.addScriptToEvaluateOnNewDocument`.

`stealth_js()` masks `navigator.webdriver`, plugins, `window.chrome`,
permissions, native `Function.prototype.toString`, hardwareConcurrency,
deviceMemory, connection, WebGL vendor/renderer, canvas/audio noise, screen
geometry, media codecs, and iframe `contentWindow`. This is a strong
**patchright/nodriver-class** JS layer, not a browser patch.

### 3. The binary does not patch Chrome

There is no byte-patching, DLL injection, detour, or Chrome source patch in the
workspace. The only binary-patch technique in the research notes is
undetected-chromedriver's `cdc_` patch — irrelevant because webrain is
CDP-direct.

Local Chrome evidence:

- Chrome `158.0.8127.38`, `chrome.exe` 4.51 MB, Authenticode **Valid**,
  signer `CN=Google LLC`;
- `chrome.dll` 299.13 MB, Authenticode **Valid**, under a versioned directory.

Patching either binary invalidates the signature, is tied to exact version
offsets, and is reverted by Google Update. Renderer fingerprint values live in
sandboxed child processes; native injection would require weakening or escaping
the sandbox (`--no-sandbox` is itself a tell) and would be a security hazard.

### 4. A Chrome patch would not fix the observed Google block

The Google result was an IP/network-level reCAPTCHA (`/sorry/index`, datacenter
IPv6). Fingerprint patches, JS shims, and C++ hooks do not change a flagged IP,
account reputation, or interactive CAPTCHA. The only honest fixes there are a
clean exit, a warmed profile, or human challenge handling.

### 5. Prior research already reached the same decision

`docs/adr/rust-stealth-browser-research.md` recommends extending the CDP-direct
path and explicitly says **do not add an engine or binary**. It names
CloakBrowser (source-patched Chromium) as the gold standard but notes it vendors
a custom Chromium build, requires per-version rebuilds, and breaks webrain's
three-engine model.

## Options

| Option | Feasibility | Assessment |
|---|---|---|
| **A. Finish the CDP-direct path + identity/network work** | High | Keeps signed Chrome, portable, no update breakage; matches nodriver/patchright architecture. Recommended. |
| **B. Patch `chrome.exe`/`chrome.dll` or inject a native DLL** | Low | Signature invalidation, version-locked offsets, sandbox problems, update reversion, redistribution/ToS risk. Rejected. |
| **C. Source-patched Chromium build selected via `WEBRAIN_CHROME`** | Medium | Real C++-level spoofing (CloakBrowser-style) without touching the Rust patch layer; but a maintained fork/build is a separate product. Viable escape hatch, not a default. |
| **D. Swap to Camoufox / camofox-browser** | Medium | C++ anti-detect Firefox; not CDP, so webrain's backend model does not apply. A future Juggler/WebDriver-BiDi backend could be researched. |

## Decision

1. **Keep real Chrome as the primary engine and do not patch its binaries in
   this repository.**
2. Continue anti-detect work at the **CDP/JS + identity + network** layers.
3. Support externally built browsers through the existing `WEBRAIN_CHROME`
   override; document it as the supported escape hatch for a source-patched
   Chromium, not as a binary-patch mechanism.
4. If C++-level patching is pursued, it must be a **source-built Chromium fork**
   with a new ADR — not a runtime byte patch of signed Chrome.

## Consequences

**Positive**

- No signature/update fragility; works with the user's real Chrome.
- Portable across Chrome versions and platforms.
- Honest capability claims: JS masking is not a C++ fingerprint or an IP fix.

**Negative**

- JS getters/prototypes remain detectable by determined C++/native checks.
- Cannot defeat IP reputation, account flags, or interactive CAPTCHAs.
- C++-level spoofing requires option C or D.

## Validation

- Re-run `webrain_navigate` against a bot-detector page and inspect the
  `challenge` field, not just the rendered text.
- Test Google only with a clean residential exit and a warmed persistent
  profile; a datacenter IP is not a valid fingerprint test.
- Verify `WEBRAIN_CHROME` selects a custom build and that no
  `--disable-blink-features=AutomationControlled`-style banner appears.

## Follow-up backlog

1. Document `WEBRAIN_CHROME` as the source-patched-Chromium escape hatch and add
   a smoke test for executable override.
2. Keep identity coherence explicit: proxy exit, `WEBRAIN_TZ`, `WEBRAIN_LOCALE`,
   and `Accept-Language` must agree.
3. Do not add `userAgentMetadata` unless a UA override is reintroduced; real
   Chrome already emits consistent Client Hints.
4. For non-Chrome HTTP paths, implement the T1 network-level items (TLS/HTTP2
   impersonation, GREASE-correct `sec-ch-ua`, consistent header order).
5. Research a Camoufox/Juggler backend separately if C++-level Firefox
   anti-detect is required.

## Recommended next experiments (ranked)

Do these in order; each one is cheap and can kill a more expensive idea.

### E1 — Is the wall IP/reputation or fingerprint? (highest leverage)

Matrix on the same Google query:

| Variable | Values |
|---|---|
| Exit | datacenter vs residential/mobile |
| Profile | fresh vs warmed (consent + cookies) |
| Automation | stock Chrome vs current CDP stealth |

Measure: `challenge` (`captcha`/`crippled`), organic-result count, time to
first result. Hypothesis from the observed `/sorry` page: **exit reputation
dominates**; a binary patch would not move the result. If a clean residential
exit still challenges, proceed to E2.

### E2 — Identity coherence audit

`geo_overrides()` (`cdp.rs:248`) currently reads **only** `WEBRAIN_TZ` and
`WEBRAIN_LOCALE`; there is no IP→GeoIP lookup. For each proxy exit, assert that
these agree with the exit's country/city:

- timezone, locale, `Accept-Language`, `navigator.language(s)`;
- WebGL vendor/renderer vs platform (`ANGLE` on Windows);
- screen/viewport/devicePixelRatio vs UA/Client Hints;
- WebRTC candidates vs proxy exit (if WebRTC is enabled).

A mismatch is a stronger bot signal than a missing C++ patch. Add a preflight
that resolves the proxy exit (configurable GeoIP endpoint; no new hard
dependency) and populates the two overrides per session.

### E3 — CDP protocol-leak audit

Run the rebrowser bot detector and the existing `stealth_js` test page through
real Chrome. Confirm: no `Runtime.enable`, no forged UA/`Sec-CH-UA` mismatch,
no `Emulation.setAutomationOverride`, and no `webdriver`/`Function.toString`
tell. This is already largely implemented; the experiment is regression
coverage, not new code.

### E4 — Evaluate a source-patched Chromium only after E1–E3

Candidates:

- **CloakBrowser** (35k★, 108 C++ source patches, Chromium 158): strongest
  fingerprint-level option, but it is a **licensed binary** (free key, binary
  license) and a separate build/update pipeline. It is not a Rust patch.
- **Camoufox/camofox-browser**: open-source C++ anti-detect Firefox; requires a
  Juggler/WebDriver-BiDi backend, not CDP.

Integrate only through `WEBRAIN_CHROME` (external executable), never by
byte-patching signed Chrome. Gate: only pursue if E2/E3 prove a reproducible
C++-level check that IP + CDP cannot satisfy.

### E5 — Behavioral layer

`human_path()` already randomizes mouse curves per seed. Extend only after
E1–E3: typing cadence, scroll shapes, and inter-request dwell time keyed by a
per-persona seed. Do not fake telemetry the browser doesn't emit.

