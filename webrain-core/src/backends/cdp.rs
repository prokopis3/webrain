// CDP WebSocket backend — connects to any Chrome-compatible CDP endpoint.
// Works with: obscura serve, lightpanda serve, Chrome --remote-debugging-port.
//
// ponytail: single connection, one page, synchronous CDP command/response per call.

use crate::browser::{
    BrowserBackend, CONSOLE_CAPTOR_JS, ELEMENTS_JS, InteractiveElement, LINKS_JS, PageState,
    detect_antibot, detect_chrome_error, detect_crippled,
};
use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

/// Does this `Target.createTarget` failure mean the browser has **one** tab and
/// the caller must reuse it rather than fan out?
///
/// Legacy Lightpanda (pre-1.0.7) says it with `TargetAlreadyLoaded` (one browser
/// context by design); Lightpanda 1.0.7+ accepts a second target.
/// A Chrome in a single-window / wedged state says `-32000 "Failed to open a new
/// tab"` instead — measured on Chrome 156: `/json/version`, `/json/list` and
/// attach all worked, only target creation failed, and `newWindow: true` failed
/// the same way. Both mean "one tab, reuse it", not "multi-target with a hiccup".
fn one_tab_only(msg: &str) -> bool {
    msg.contains("TargetAlreadyLoaded") || msg.contains("Failed to open a new tab")
}

/// State of a `wait_selector`: `detached` | `visible` | `hidden`.
///
/// **Any** match decides, not the first one: an SPA commonly renders a hidden
/// copy of the list (mobile) before the visible one, and `querySelector` returns
/// the hidden copy — so `visible` never arrived and the poll burned the whole
/// `wait_timeout_secs` on a page that was ready in under a second (measured on
/// masoutis.gr: 31.2 s per URL, 159 s for 27 URLs, both trimmed to ~1/30th).
/// `getClientRects()` is the right box test: it is non-empty for `position:fixed`
/// (where `offsetParent` is null) and empty for `display:none`.
fn wait_state_js(sel: &str) -> String {
    format!(
        r#"(function() {{
            const all = document.querySelectorAll({sel:?});
            if (!all.length) return 'detached';
            for (const el of all) {{
                if (el.getClientRects().length > 0) return 'visible';
            }}
            return 'hidden';
        }})()"#,
        sel = sel
    )
}

/// Is the polled selector state the one the caller asked for? An empty answer
/// means the poll JS failed (an invalid selector throws, a document swap can
/// return Null) and must never satisfy `attached` — the old `got != "detached"`
/// treated `""` as attached, so a typo'd selector reported a successful wait.
fn wait_state_satisfied(got: &str, state: &str) -> bool {
    match state {
        "attached" => matches!(got, "attached" | "visible" | "hidden"),
        "visible" => got == "visible",
        "hidden" => got == "hidden",
        "detached" => got == "detached",
        _ => got == state,
    }
}

/// After a captcha widget was claimed, has the page left the block? A populated
/// token is handled by the caller; here the widget itself must be GONE (some
/// flows remove it after pass) and the block copy must be gone. The old predicate
/// was `not /sorry and no "Just a moment"`, which is true on every ordinary page,
/// so an unsolved widget reported "cleared" after 2 s and login submitted an
/// empty token — then blamed the credentials.
fn left_captcha_block(href: &str, body: &str, widget_present: bool) -> bool {
    if widget_present {
        return false;
    }
    let b = body.to_ascii_lowercase();
    let block_copy = b.contains("unusual traffic")
        || b.contains("just a moment")
        || b.contains("verify you are human")
        || href.to_ascii_lowercase().contains("/sorry");
    !block_copy
}

/// Reject a `Page.navigate` that failed or never committed. CDP's reply carries
/// the only commit/failure signals it gives: `errorText` (net::ERR_ABORTED for a
/// download, ERR_NAME_NOT_RESOLVED for DNS, …) and `loaderId`, absent when no new
/// document was created. Without this a download/204 left the PREVIOUS page in
/// place and the caller got its title/text stamped with the requested URL.
fn navigation_error(url: &str, nav: &Value, before_href: &str, final_href: &str) -> Option<String> {
    if let Some(err) = nav
        .get("errorText")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        return Some(format!("navigation to {url} failed: {err}"));
    }
    let committed = nav
        .get("loaderId")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty());
    // A hash navigation creates no new document but does move location.href.
    if !committed && final_href == before_href {
        return Some(format!(
            "navigation to {url} did not commit (download, 204/attachment, or a no-op) — the page is still {final_href}"
        ));
    }
    None
}

/// Anti-bot JS injected before page scripts run (Page.addScriptToEvaluateOnNewDocument).
/// Self-destructing by design: everything lives inside the IIFE, so no `window.setXxx`
/// helper survives for page scripts to detect (camoufox addInitScript pattern).
///
/// CORE is always on (webdriver→false, real plugins, window.chrome, Function.toString
/// spoof — the bits Cloudflare/Google don't punish). NOISE is ON by default:
/// Whether the fingerprint-noise shim is injected.
///
/// Default ON: the managed Cloudflare challenge (scrapingcourse cf-antibot)
/// measures hardwareConcurrency + WebGL vendor, and real values leave it stuck on
/// "Just a moment…". The noise evasions are applied always, and a site that
/// distrusts the spoofed profile can opt out with `WEBRAIN_STEALTH_NOISE=0`.
///
/// One definition, because the CLI now reports this switch to the user and a
/// report that disagrees with what was injected is worse than no report.
pub fn stealth_noise_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("WEBRAIN_STEALTH_NOISE")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(true)
    })
}

/// ponytail: canvas/audio/WebGL spoofs + hardwareConcurrency/deviceMemory/connection
/// lies — the managed Cloudflare challenge (scrapingcourse cf-antibot) measures
/// exactly these, and real values leave it stuck on "Just a moment…" (verified:
/// the stealth-noise profile applies them always and passes). Real Chrome's
/// real fingerprint alone is NOT CF-managed-challenge-trustworthy. Set
/// WEBRAIN_STEALTH_NOISE=0 to opt out for sites that distrust the spoofed profile.
fn stealth_js() -> String {
    const CORE: &str = r#"(() => {
  const apply = (obj, prop, val) => {
    try { Object.defineProperty(obj, prop, { get: () => val, configurable: true }); } catch (e) {}
  };
  apply(Navigator.prototype, 'webdriver', false);
  apply(Navigator.prototype, 'languages', ['en-US', 'en']);
  // Real fake PluginArray built on the REAL prototype — Array.isArray stays false
  // (a plain array here is the classic detectable leak).
  // ponytail: spoof ONLY when the browser reports none (headless). A headed Chrome
  // already has real plugins, and this shell is not a real PluginArray: `arr.length = n`
  // is silently swallowed by the native length accessor, so `Array.from(navigator.plugins)`
  // invokes that native getter with a foreign `this` and throws "Illegal invocation"
  // INSIDE page code. AB's Next.js hydration iterates navigator.plugins, threw, and the
  // app never mounted (input had 0 react fibers, submit stayed disabled — an eternal
  // "loading" page that loads fine in a hand-opened tab). Never trade a real array for a
  // throwing fake: the real one is also the better fingerprint.
  try {
    if (navigator.plugins.length === 0) {
      const proto = Object.getPrototypeOf(navigator.plugins);
      const names = [['PDF Viewer', 'Portable Document Format'], ['Chrome PDF Viewer', ''], ['Chromium PDF Viewer', ''], ['Internal PDF Viewer', ''], ['Microsoft Edge PDF Viewer', '']];
      const arr = Object.create(proto);
      names.forEach(([n, d], i) => {
        const p = Object.create(proto);
        p.name = n; p.description = d; p.filename = n + '.dll';
        arr[i] = p;
      });
      // defineProperty, not `arr.length = n`: the native accessor swallows assignment.
      Object.defineProperty(arr, 'length', { value: names.length });
      arr.item = (i) => arr[i] || null;
      arr.namedItem = (n) => names.map((_, i) => arr[i]).find((p) => p.name === n) || null;
      apply(Navigator.prototype, 'plugins', arr);
      apply(Navigator.prototype, 'mimeTypes', arr);
    }
  } catch (e) {}
  apply(Navigator.prototype, 'maxTouchPoints', 1);
  apply(Navigator.prototype, 'platform', 'Win32');
  apply(Navigator.prototype, 'vendor', 'Google Inc.');
  apply(Navigator.prototype, 'oscpu', 'Windows NT 10.0; Win64; x64');
  /*STEALTH_NOISE*/
  // Full window.chrome stub (app/runtime/csi/loadTimes) — the `{runtime:{}}`
  // one is detectable (chrome.app/csi/loadTimes missing).
  try {
    window.chrome = {
      app: { isInstalled: false, InstallState: { DISABLED: 'disabled', INSTALLED: 'installed', NOT_INSTALLED: 'not_installed' }, RunningState: { CANNOT_RUN: 'cannot_run', READY_TO_RUN: 'ready_to_run', RUNNING: 'running' } },
      csi: () => {}, loadTimes: () => {},
      runtime: { OnInstalledReason: {}, OnRestartRequiredReason: {}, PlatformArch: {}, PlatformNaclArch: {}, PlatformOs: {}, RequestUpdateCheckStatus: {} },
    };
  } catch (e) {}
  // permissions.query: 'notifications' reflects Notification.permission.
  try {
    const q = navigator.permissions.query.bind(navigator.permissions);
    navigator.permissions.query = (p) => (p && p.name === 'notifications')
      ? Promise.resolve({ state: Notification.permission, onchange: null })
      : q(p);
  } catch (e) {}
  // Function.prototype.toString native spoof (uc): permissions.query and
  // friends must read as `[native code]`, not a wrapped source.
  try {
    const oldCall = Function.prototype.call;
    const oldToString = Function.prototype.toString;
    const nativeStr = Error.toString().replace(/Error/g, 'toString');
    Function.prototype.toString = function () {
      if (this === Function.prototype.toString) return nativeStr;
      if (this === navigator.permissions.query) return 'function query() { [native code] }';
      return oldCall.call(oldToString, this);
    };
  } catch (e) {}
})();"#;
    // Opt-in fingerprint noise — only for foiling third-party hash fingerprinters.
    // Turnstile + reCAPTCHA measure these exact signals; keep them REAL by default.
    const NOISE: &str = r#"
  apply(Navigator.prototype, 'hardwareConcurrency', 8);
  apply(Navigator.prototype, 'deviceMemory', 8);
  apply(Navigator.prototype, 'connection', { effectiveType: '4g', rtt: 100, downlink: 10, saveData: false });
  // WebGL vendor/renderer — hook getParameter once, self-destruct inside the IIFE.
  try {
    const gl = document.createElement('canvas').getContext('webgl');
    if (gl) {
      const ext = gl.getExtension('WEBGL_debug_renderer_info');
      const orig = gl.getParameter.bind(gl);
      gl.getParameter = (p) => {
        if (ext && p === ext.UNMASKED_VENDOR_WEBGL) return 'Google Inc. (Intel)';
        if (ext && p === ext.UNMASKED_RENDERER_WEBGL) return 'ANGLE (Intel, Intel(R) UHD Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)';
        return orig(p);
      };
    }
  } catch (e) {}
  // Canvas + audio fingerprint noise: deterministic per-context seed so the
  // canvas/audio hash differs across contexts but is stable within one
  // (camoufox seed pattern, JS-level approximation). Kills hash fingerprinting.
  try {
    const _seed = (Date.now() & 0x7fffffff) || 1;
    const _det = (i, m) => ((Math.imul(i * 2654435761, _seed) ^ 0x9e3779b9) >>> 8) % m;
    const _hook = (proto, name, mut) => {
      const orig = proto[name];
      proto[name] = function () {
        const out = orig.apply(this, arguments);
        try { mut(out); } catch (e) {}
        return out;
      };
    };
    _hook(CanvasRenderingContext2D.prototype, 'getImageData', (img) => {
      const d = img.data;
      for (let i = 0; i < d.length; i += 4) {
        const n = _det(i, 7) - 3;
        d[i] = (d[i] + n) & 255;
        d[i + 1] = (d[i + 1] + n) & 255;
        d[i + 2] = (d[i + 2] + n) & 255;
      }
    });
    _hook(AudioBuffer.prototype, 'getChannelData', (buf) => {
      for (let i = 0; i < buf.length; i++) buf[i] *= 1 + (_det(i, 25) - 12) / 1000;
    });
  } catch (e) {}
  // window.outerdimensions (puppeteer-extra evasion): report a consistent
  // outer/inner size so window.outerWidth - innerWidth isn't a headless tell.
  try {
    apply(window, 'outerWidth', window.innerWidth);
    apply(window, 'outerHeight', window.innerHeight + 72);
    apply(window, 'outerHeight', Math.max(window.outerHeight, 700));
  } catch (e) {}
  // iframe.contentWindow (puppeteer-extra evasion): the HEADCHR_IFRAME check —
  // cross-origin iframe.contentWindow.chrome must not be undefined. Patchright/
  // stealth_sync include this; a missing chrome in the widget iframe is a
  // bot signal Cloudflare's Turnstile widget checks.
  try {
    const _cwProxy = new Proxy(window, {
      get(t, k) { if (k === 'self') return window; if (k === 'frameElement') return null; return Reflect.get(t, k); }
    });
    const _oDefine = Object.defineProperty;
    Object.defineProperty = function (o, p, d) {
      if (o && o.tagName === 'IFRAME' && p === 'contentWindow' && !o.contentWindow) {
        d.get = () => _cwProxy;
      }
      return _oDefine.call(this, o, p, d);
    };
  } catch (e) {}
  // media.codecs (puppeteer-extra evasion): Chromium reports 'maybe' for
  // proprietary codecs a real Chrome reports 'probably' — the exact check
  // fingerprinters use (avc1.42E01E / mp4).
  try {
    const _cpt = HTMLMediaElement.prototype.canPlayType;
    HTMLMediaElement.prototype.canPlayType = function (arg) {
      const s = String(arg || '').trim();
      if (s.startsWith('video/mp4') && s.includes('avc1.42E01E')) return 'probably';
      if (s.startsWith('audio/x-m4a') && !s.includes('codecs')) return 'maybe';
      return _cpt.call(this, arg);
    };
  } catch (e) {}"#;
    if stealth_noise_on() {
        CORE.replace("/*STEALTH_NOISE*/", NOISE)
    } else {
        CORE.replace("/*STEALTH_NOISE*/", "")
    }
}

/// Proxy↔identity coherence (camoufox `geoip=True`, camofox PROXY + GeoIP).
/// Chrome reports the HOST's timezone and locale, so a foreign proxy exit leaves
/// the page telling two conflicting stories — precisely the incoherence
/// camoufox's `coherence.py` rejects. Set `WEBRAIN_TZ` / `WEBRAIN_LOCALE` to the
/// exit IP's values; both are applied as CDP emulation before page scripts run.
/// ponytail: explicit env only, no IP→geo lookup. Add one when a single process
/// must rotate through proxies in different countries.
fn geo_overrides() -> (Option<String>, Option<String>) {
    let get = |k: &str| {
        std::env::var(k)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    (get("WEBRAIN_TZ"), get("WEBRAIN_LOCALE"))
}

/// Pointer path for `mouse_move_human`: eased, jittered, and drawn from `seed`
/// so no two sessions trace the same curve. camoufox replays 2356 recorded human
/// moves (cursory) for this; a FIXED path is itself a behavioural fingerprint,
/// which the previous constant start (-180/-70), 16 steps and 10ms cadence
/// handed to every profile.
fn human_path(sx: i64, sy: i64, x: i64, y: i64, seed: u64) -> Vec<(i64, i64, u64)> {
    let rnd = |i: u64| {
        ((seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(i.wrapping_mul(1442695040888963407)))
            >> 33) as i64
    };
    let steps = 12 + rnd(1) % 11; // 12..=22
    let amp = 3 + rnd(2) % 4; // ±3..±6 px
    let base = 6 + rnd(3) % 9; // 6..=14 ms
    let cubic = rnd(4) % 2 == 0;
    let mut out = Vec::with_capacity(steps as usize);
    for i in 1..=steps {
        let t = i as f64 / steps as f64;
        let ease = if cubic {
            1.0 - (1.0 - t).powi(3)
        } else {
            1.0 - (1.0 - t).powi(2)
        };
        let jx = rnd(i as u64 * 7) % (amp * 2 + 1) - amp;
        let jy = rnd(i as u64 * 13) % (amp * 2 + 1) - amp;
        let px = sx + ((x - sx) as f64 * ease) as i64 + jx;
        let py = sy + ((y - sy) as f64 * ease) as i64 + jy;
        out.push((px, py, (base + rnd(i as u64 * 17) % 5) as u64));
    }
    // Land exactly on the target: the click that follows dispatches at (x,y) and
    // a 2-3px jump right before mousePressed is itself a tell.
    if let Some(last) = out.last_mut() {
        last.0 = x;
        last.1 = y;
    }
    out
}

/// Trackers/analytics/fingerprinting hosts blocked at the network layer before
/// they load (obscura/camofox-browser pattern). CDP `Network.setBlockedURLs`
/// wildcard patterns; blocking these never breaks page function, only tracking.
const BLOCKED_URLS: &[&str] = &[
    "*google-analytics.com*",
    "*googletagmanager.com*",
    "*googlesyndication.com*",
    "*doubleclick.net*",
    "*facebook.net*",
    "*facebook.com/tr*",
    "*ads-twitter.com*",
    "*hotjar.com*",
    "*newrelic.com*",
    "*mixpanel.com*",
    "*segment.io*",
    "*amplitude.com*",
    "*intercomcdn.com*",
    "*scorecardresearch.com",
    "*criteo.com*",
    "*taboola.com*",
    "*outbrain.com*",
    "*quantserve.com",
    "*chartbeat.com*",
    "*fullstory.com*",
    "*mouseflow.com*",
    "*crazyegg.com*",
    "*snap.licdn.com*",
    "*linkedin.com/analytics*",
    "*gtag/js*",
    "*/gtm.js*",
    "*/analytics.js*",
    "*/ga.js*",
];

/// Resource-type patterns added to the block list when `disable_resources` is on
/// (the font/image/media/stylesheet drop — speeds loads, saves tokens).
const RESOURCE_PATTERNS: &[&str] = &[
    "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.avif", "*.svg", "*.ico", "*.css", "*.woff",
    "*.woff2", "*.ttf", "*.otf", "*.eot", "*.mp4", "*.webm", "*.mp3", "*.ogg", "*.wav", "*.m4a",
    "*.pdf",
];

/// 3500 tracker/ad domains ported from anudeepND/blacklist (see scripts/port_blocklist.ps1).
/// Loaded at compile time via include_str! — zero runtime IO. Applied to CDP only when
/// `block_trackers` is on (the big list is ~35KB over CDP per navigate; keep default fast path
/// at the 28 wildcards above). Lazy OnceLock parse: 3500 lines split once, microsecond cost.
fn tracker_domains() -> &'static [&'static str] {
    static DOMAINS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    DOMAINS.get_or_init(|| {
        include_str!("../../data/tracker_domains.txt")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect()
    })
}
/// Which failures a batch retries. `Timeout` covers the CDP command cap
/// ("… timed out after 30s" / "navigation exceeded … deadline"), `Connect`
/// covers dead or refused sockets, `All` both.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryOn {
    #[default]
    None,
    Timeout,
    Connect,
    All,
}

impl RetryOn {
    /// Parse the tool-level spelling (`timeout|connect|all`); unknown → None.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "timeout" => Self::Timeout,
            "connect" => Self::Connect,
            "all" => Self::All,
            _ => Self::None,
        }
    }

    /// Would this error message be retried under the policy? Matching is on the
    /// rendered error string because `run_on_tab` only sees an `anyhow::Error`;
    /// the phrases mirror `webrain-mcp::lib::is_connection_error` plus the fixed
    /// CDP command-cap wording.
    pub fn matches(self, msg: &str) -> bool {
        if self == Self::None {
            return false;
        }
        let m = msg.to_ascii_lowercase();
        let timeout = m.contains("timed out after")
            || m.contains("timeout")
            || m.contains("deadline")
            || m.contains("exceeded");
        let connect = [
            "connection",
            "reset",
            "broken pipe",
            "stream closed",
            "eof",
            "channel closed",
            "cdp write failed",
            "cdp connection closed",
            "could not get a tab",
            "no tab available",
        ]
        .iter()
        .any(|k| m.contains(k));
        match self {
            Self::Timeout => timeout,
            Self::Connect => connect,
            Self::All => timeout || connect,
            Self::None => false,
        }
    }
}

/// Optional navigate/batch request-quality params (). All default off.
/// ponytail: one shared struct, threaded through navigate + navigate_session so the
/// single-tool path and the batch crawl path hit the SAME wait logic — a fix here
/// covers every caller, not just the one the ticket names.
#[derive(Default, Clone, Debug)]
pub struct NavOpts {
    /// Block font/image/media/stylesheet requests for speed + token savings.
    pub disable_resources: bool,
    /// Also block the 3500-domain tracker list (default off — ~35KB over CDP per navigate).
    pub block_trackers: bool,
    /// Wait until network is idle (no new resource entries ~400ms) before returning.
    pub network_idle: bool,
    /// Wait for a CSS selector to reach `wait_selector_state` before returning.
    pub wait_selector: Option<String>,
    /// attached | visible | hidden | detached (default "visible" when selector set).
    pub wait_selector_state: String,
    /// If set, narrow returned text to this element's innerText (token saver).
    pub css_selector: Option<String>,
    /// Max seconds to wait for readyState + conditions before returning (default 20).
    pub wait_timeout_secs: Option<u64>,
    /// Retry a failed URL on the SAME tab before the batch recycles it.
    /// 0 = never. Tool callers cap this at 3.
    pub retry: u32,
    /// Which errors are worth retrying.
    pub retry_on: RetryOn,
    /// Per-command cap for `Page.navigate` in ms. Default 30 000; the
    /// `send_cmd_with_cap` path clamps it to 5 000–120 000. This is the only way
    /// to let `wait_timeout_secs` above 25 actually complete.
    pub navigate_timeout_ms: Option<u64>,
    /// Batch pacing: fixed pause before each claimed URL, ms.
    pub delay_ms: u64,
    /// Batch pacing: grow the pause when rows fail, decay it on success.
    pub autothrottle: bool,
    /// Upper bound for the adaptive pause, ms.
    pub autothrottle_max_ms: u64,
    /// Extra HTTP headers for the next navigation on this tab, set through
    /// `Network.setExtraHTTPHeaders` (merged with the browser's own headers,
    /// not a replacement). Invalid names/values are dropped — see
    /// `header_map` — so a caller cannot smuggle a second protocol line.
    pub extra_headers: Vec<(String, String)>,
}

/// Header names the CDP wire format can carry: printable ASCII, no colon, no
/// whitespace beyond the name itself.
fn valid_header_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| (33..=126).contains(&b) && b != b':')
}

/// Header values must not contain CR/LF: `Network.setExtraHTTPHeaders` takes a
/// JSON object, but a folded value would still let a caller inject extra header
/// lines into the request the browser sends.
fn valid_header_value(value: &str) -> bool {
    !value.contains('\r') && !value.contains('\n')
}

/// Build the JSON header object, dropping invalid pairs instead of failing the
/// navigation. Empty input yields an empty object, which CLEARS the sticky set.
fn header_map(headers: &[(String, String)]) -> serde_json::Map<String, Value> {
    let mut map = serde_json::Map::new();
    for (k, v) in headers {
        let k = k.trim();
        if valid_header_name(k) && valid_header_value(v) {
            map.insert(k.to_string(), Value::String(v.clone()));
        }
    }
    map
}

/// Effective `Page.navigate` cap: `navigate_timeout_ms` clamped to 5–120 s.
fn navigate_cap(opts: &NavOpts) -> std::time::Duration {
    std::time::Duration::from_millis(
        opts.navigate_timeout_ms
            .unwrap_or(30_000)
            .clamp(5_000, 120_000),
    )
}

/// Compact page-state caps: keep MCP responses small (a11y-style), not full-page dumps.
/// ponytail: 60 elements + 3k text is enough for an agent step; a11y gives full structure.
const PAGE_TEXT_CAP: usize = 3000;

/// Engine family reported by a CDP endpoint. `Unknown` is an answer, not a
/// placeholder: identity is claimed only from a discriminator the engine cannot
/// cheaply forge (see `parse_engine_identity`). `Chrome` and `Obscura` exist in
/// the vocabulary but are not derivable from `/json/version` alone — obscura
/// reports a Chrome-shaped string — so the parser currently never produces them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineFamily {
    Chrome,
    Obscura,
    Lightpanda,
    Moli,
    Unknown,
}

impl EngineFamily {
    /// Wire name used by `caps()`.
    fn as_str(&self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Obscura => "obscura",
            Self::Lightpanda => "lightpanda",
            Self::Moli => "moli",
            Self::Unknown => "unknown",
        }
    }
}

/// What `/json/version` proved about the engine on this connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineIdentity {
    family: EngineFamily,
    /// The engine's OWN version, when it reported one — not the Chrome version a
    /// Chrome-shaped `Browser` string advertises.
    version: Option<String>,
}

impl EngineIdentity {
    /// No proof yet: a ws:// attach, the pipe transport, or a Chrome-shaped
    /// `Browser` that another engine mimics.
    fn unknown() -> Self {
        Self {
            family: EngineFamily::Unknown,
            version: None,
        }
    }
}

/// Derive engine identity from `/json/version`'s JSON. Pure: no I/O.
///
/// Only provenance signals count:
/// - `Moli-Version` → `moli`, with that field as its version;
/// - `Browser` starting with `Lightpanda` → `lightpanda`, with the token after
///   `/` (absent → `None`).
///
/// A Chrome-shaped `Browser` (`"Chrome/151.0.7922.76"`) is deliberately **not**
/// mapped to `chrome`: obscura reports that same shape (`Chrome/145…`) and its
/// `User-Agent` also claims `X11; Linux x86_64`, so neither distinguishes a
/// real Chrome from a look-alike. `unknown` is the honest classification;
/// proving chrome vs obscura needs a probe, not a guess from a forgeable string.
fn parse_engine_identity(version_body: &Value) -> EngineIdentity {
    if let Some(v) = version_body
        .get("Moli-Version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        return EngineIdentity {
            family: EngineFamily::Moli,
            version: Some(v.to_string()),
        };
    }
    if let Some(rest) = version_body
        .get("Browser")
        .and_then(Value::as_str)
        .and_then(|b| b.strip_prefix("Lightpanda"))
    {
        return EngineIdentity {
            family: EngineFamily::Lightpanda,
            version: rest
                .strip_prefix('/')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string),
        };
    }
    EngineIdentity::unknown()
}

/// A dotted numeric version, padded to three components (`"1.0"` → 1.0.0).
///
/// `None` for anything that does not parse (e.g. `"nightly.5816"`): an unknown
/// version must never be compared as "older than X", so callers report `null`.
fn parse_numeric_version(v: &str) -> Option<[u64; 3]> {
    let parts: Vec<&str> = v.trim().split('.').collect();
    // A coarse token ("1.0") cannot decide a 1.0.5/1.0.6 cut-over: treat it as
    // unknown rather than assuming 1.0.0, which would report capabilities as
    // absent on a build that may well have them. Lightpanda's wire format can be
    // just "Lightpanda/1.0", so this path is real, not hypothetical.
    if parts.len() < 3 {
        return None;
    }
    let mut out = [0u64; 3];
    for (slot, part) in out.iter_mut().zip(parts.iter()) {
        *slot = part.parse().ok()?;
    }
    // Extra numeric components (Chrome-style 4-part versions) cannot change a
    // 3-part cut-over; a non-numeric one still means "unknown".
    for part in parts.iter().skip(3) {
        part.parse::<u64>().ok()?;
    }
    Some(out)
}

/// `Some(true/false)` only when the version parsed. `None` = unknown, which
/// `caps()` reports as JSON `null` — never `false`.
fn version_meets(version: Option<&str>, min: [u64; 3]) -> Option<bool> {
    Some(parse_numeric_version(version?)? >= min)
}

/// A capability claim derived ONLY from Lightpanda's published cut-overs.
///
/// Everything else stays `None` = not proven, including obscura render/no-render
/// and Moli mock/lazy modes: those are build flags `/json/version` does not
/// report, so any claim would be a guess.
fn lightpanda_cut_over(identity: &EngineIdentity, min: [u64; 3]) -> Option<bool> {
    match identity.family {
        EngineFamily::Lightpanda => version_meets(identity.version.as_deref(), min),
        _ => None,
    }
}

/// Fetch and parse `/json/version` from a CDP HTTP endpoint.
fn fetch_version(http_url: &str) -> anyhow::Result<Value> {
    // ponytail: 5s timeout — a half-open/filtered port must fail fast, not hang
    // every browser-dependent MCP call (seen: batch "0 results" after browser died).
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build(),
    );
    let resp = agent
        .get(&format!("{http_url}/json/version"))
        .call()
        .context("CDP endpoint not reachable. Is a browser running?")?;
    let s = resp.into_body().read_to_string()?;
    Ok(serde_json::from_str(&s)?)
}

/// Resolve a CDP HTTP endpoint (or pass through a ws:// URL) to its browser
/// WebSocket URL, plus whatever identity the same `/json/version` call proved.
fn resolve_ws(http_url: &str) -> anyhow::Result<(String, EngineIdentity)> {
    if http_url.starts_with("ws://") || http_url.starts_with("wss://") {
        // No HTTP endpoint to ask, so identity stays unknown here — this first
        // version deliberately costs no extra network call to find out.
        return Ok((http_url.to_string(), EngineIdentity::unknown()));
    }
    let body = fetch_version(http_url)?;
    let identity = parse_engine_identity(&body);
    let ws = body["webSocketDebuggerUrl"]
        .as_str()
        .map(|s| s.to_string())
        .context("No webSocketDebuggerUrl in response")?;
    // Docker/port-forward: the advertised ws URL can carry the container-INTERNAL
    // host:port (obscura maps host 9224 -> container 9222, so /json/version says
    // ws://127.0.0.1:9222/...). ws is served on the same endpoint we reached, so
    // rewrite to http_url's host:port and keep the path.
    let mut out = ws.clone();
    if let (Ok(u), Ok(mut w)) = (url::Url::parse(http_url), url::Url::parse(&ws)) {
        if let Some(host) = u.host_str() {
            if w.set_host(Some(host)).is_ok() {
                let _ = w.set_port(u.port());
                let scheme = if u.scheme() == "https" { "wss" } else { "ws" };
                let _ = w.set_scheme(scheme);
                out = w.to_string();
            }
        }
    }
    Ok((out, identity))
}

/// In-flight command replies, keyed by CDP id. Filled by the socket reader.
type Pending = Arc<Mutex<HashMap<u64, tokio::sync::oneshot::Sender<Value>>>>;

/// Memory the OS says is free right now, in MB. 0 when the probe fails, which
/// callers treat as "no memory information" and fall back to the core count.
pub fn memory_available_mb() -> u64 {
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    sys.refresh_memory();
    sys.available_memory() / (1024 * 1024)
}

/// Total physical memory in MB, 0 when unknown. Only `webrain_stats` needs the
/// pair, and it needs it on Windows and macOS too, where there is no /proc.
pub fn memory_total_mb() -> u64 {
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    sys.refresh_memory();
    sys.total_memory() / (1024 * 1024)
}

/// Tabs a budget allows for a given amount of free memory. Pure, so the
/// arithmetic is tested without a browser or an OS probe.
///
/// 0 means "this machine cannot afford a tab right now", which callers read as
/// either "fall back to the core count" (when memory is unknown) or "refuse".
pub fn tabs_for(available_mb: u64, cost_mult: u64) -> usize {
    if available_mb == 0 {
        return 0;
    }
    let per_tab = PER_TAB_MB.saturating_mul(cost_mult.max(1));
    (available_mb / 2 / per_tab) as usize
}

/// Measured cost of one live tab: the 2026 memory audit showed +55 to +60 MB per
/// added tab. Exposed because the batch admission check compares free memory to
/// it directly.
pub const PER_TAB_MB: u64 = 56;

/// Under 12% free is where a running batch halves its workers instead of letting
/// the OS kill a renderer. Pure, so the threshold is testable without a box
/// actually running out: either total or available unknown (0) never trips —
/// a failed probe must not throttle a machine that is fine.
pub fn under_pressure(available_mb: u64, total_mb: u64) -> bool {
    total_mb > 0 && available_mb > 0 && available_mb * 100 / total_mb < 12
}

/// Tabs a batch may open on THIS machine, from measured cost rather than cores.
///
/// Half of free memory is the browser's share (the other half stays with the
/// caller and the rest of the process tree). 56 MB per tab is measured, not
/// assumed: the audit measured 85 MB at one tab and +55 to +60 per
/// added tab on a 4 KB fixture. A heavy op passes `cost_mult` 3 (screenshots,
/// pixel tiles, pdf render).
///
/// Returns 0 when memory is unknown so callers fall back to cores.
pub fn memory_tab_budget(cost_mult: u64) -> usize {
    tabs_for(memory_available_mb(), cost_mult)
}

#[cfg(test)]
mod budget_tests {
    use super::{tabs_for, under_pressure};

    #[test]
    fn tabs_follow_memory_and_cost_multiplier() {
        assert_eq!(tabs_for(0, 1), 0, "unknown memory must not imply 'no tabs'");
        assert_eq!(tabs_for(1120, 1), 10, "half of 1120 MB at 56 MB/tab");
        assert_eq!(tabs_for(1120, 3), 3, "screenshot/tile ops cost 3x");
        assert_eq!(tabs_for(56, 1), 0, "under one tab's cost");
    }

    #[test]
    fn pressure_trips_below_twelve_percent_only() {
        assert!(
            !under_pressure(0, 1000),
            "unknown free memory is not pressure"
        );
        assert!(!under_pressure(100, 0), "unknown total is not pressure");
        assert!(under_pressure(119, 1000), "11.9% is under the line");
        assert!(!under_pressure(120, 1000), "12% is the line, not under it");
        assert!(!under_pressure(4000, 8000), "half free is healthy");
    }
}

/// Ceiling enforced by `open_tab`: `WEBRAIN_MAX_TABS` when set, else the
/// memory-derived budget, else a generous floor when memory is unknown.
fn max_tabs() -> usize {
    if let Ok(v) = std::env::var("WEBRAIN_MAX_TABS") {
        if let Ok(n) = v.trim().parse::<usize>() {
            if n > 0 {
                return n;
            }
        }
    }
    memory_tab_budget(1).max(4)
}

/// Per-method CDP latency for `webrain_stats`: count, total ms, max ms.
///
/// Process-global on purpose. A per-backend field would mean touching the struct
/// and both constructors, and the operator question ("which command is slow") is
/// the same across backends. `other` (last slot) keeps every unlisted method
/// counted instead of silently dropped.
static LAT_METHODS: &[&str] = &[
    "Page.navigate",
    "Runtime.evaluate",
    "Page.captureScreenshot",
    "Page.printToPDF",
    "DOM.getContentQuads",
    "Target.createTarget",
    "Accessibility.getFullAXTree",
    "Network.getCookies",
];
const LAT_OTHER: usize = 8;
#[rustfmt::skip]
static LAT_N: [std::sync::atomic::AtomicU64; 9] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 9];
#[rustfmt::skip]
static LAT_MS: [std::sync::atomic::AtomicU64; 9] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 9];
#[rustfmt::skip]
static LAT_MAX: [std::sync::atomic::AtomicU64; 9] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 9];

fn lat_idx(method: &str) -> usize {
    LAT_METHODS
        .iter()
        .position(|m| *m == method)
        .unwrap_or(LAT_OTHER)
}

fn record_latency(method: &str, elapsed: std::time::Duration) {
    let i = lat_idx(method);
    let ms = elapsed.as_millis() as u64;
    LAT_N[i].fetch_add(1, Ordering::Relaxed);
    LAT_MS[i].fetch_add(ms, Ordering::Relaxed);
    LAT_MAX[i].fetch_max(ms, Ordering::Relaxed);
}

/// Snapshot for `webrain_stats`: `{method: {n, avg_ms, max_ms}}`, plus `other`.
pub fn cdp_latency() -> Value {
    let mut out = serde_json::Map::new();
    for (i, name) in LAT_METHODS.iter().chain(["other"].iter()).enumerate() {
        let n = LAT_N[i].load(Ordering::Relaxed);
        if n == 0 {
            continue;
        }
        let total = LAT_MS[i].load(Ordering::Relaxed);
        out.insert(
            (*name).to_string(),
            json!({"n": n, "avg_ms": total / n, "max_ms": LAT_MAX[i].load(Ordering::Relaxed)}),
        );
    }
    Value::Object(out)
}

/// Clone shares the same CDP connection + tab registry (all Arc internals), so
/// concurrent tasks can each own a handle to drive their OWN tab concurrently.
#[derive(Clone)]
pub struct CdpBackend {
    /// Browser-level WebSocket; commands are routed per-tab via sessionId.
    /// Held only long enough to allocate an id and write — never across the
    /// reply wait, or one slow tab would serialize every other tab.
    inner: Arc<Mutex<CdpConnection>>,
    /// Replies awaiting their caller.
    pending: Pending,
    /// Attached page tabs: id → target/session. The active tab receives commands.
    tabs: Arc<Mutex<HashMap<String, Tab>>>,
    active: Arc<Mutex<String>>,
    next_id: Arc<Mutex<u64>>,
    /// D1 fingerprint cache: (element count, text hash) → last PageState.
    fp: Arc<Mutex<Option<(usize, usize)>>>,
    snap: Arc<Mutex<Option<PageState>>>,
    /// Network capture: `Some(session)` arms the reader to buffer that session's
    /// requests ("" = browser-level); None = off. One buffer feeds both media
    /// discovery and `webrain_network`, so the two can never disagree about what
    /// the page fetched.
    net_capture: Arc<Mutex<Option<String>>>,
    net_log: Arc<Mutex<Vec<NetEntry>>>,
    /// User-registered init scripts (agent-browser `--init-script` borrow):
    /// replayed via Page.addScriptToEvaluateOnNewDocument in attach_and_init so
    /// they run before every new document on every tab.
    init_scripts: Arc<Mutex<Vec<String>>>,
    /// Stealth-off for THIS backend (serp google flow: a human's Chrome runs no
    /// injected anti-bot script). Per-backend, not a process-global env —
    /// setting WEBRAIN_NO_STEALTH via set_var from a concurrent MCP handler is
    /// a data race (edition-2024 unsafe) and leaked to every session in-process.
    no_stealth: Arc<std::sync::atomic::AtomicBool>,
    /// Serializes the first-attach path in ensure_page_attached: two concurrent
    /// callers could both see an empty `tabs` map and each attach a separate
    /// page target (silently creating a second tab and repointing `active`).
    attach: Arc<Mutex<()>>,
    /// Browser context this backend's cookie jar belongs to. None = the default
    /// (unproxied) context. `create_proxied_context` sets it: a proxied session
    /// has its own jar, so a browser-level `Storage.setCookies` must name the
    /// context or the import lands where that session's tab cannot see it.
    browser_context: Arc<Mutex<Option<String>>>,
    /// Latched once the socket is proven dead (writer or reader task exited).
    /// The socket is split and owned by those tasks, so this backend can never
    /// recover — it must be dropped and reconnected. Recording that HERE is what
    /// makes death a fact instead of something downstream had to guess from the
    /// wording of an error string (see `is_dead`).
    dead: Arc<AtomicBool>,
    /// Engine capability cache: lightpanda refuses a 2nd createTarget, Chrome and
    /// obscura accept many. That is a property of the binary, not of the call, so
    /// the probe runs once per connection instead of costing two scratch targets
    /// on every batch.
    ///
    /// A counter rather than an `OnceLock`: a *state* can change (a wedged browser
    /// recovers, a single-window browser gets a tab strip back), so a later
    /// successful `Target.createTarget` clears it. 0 = not probed yet.
    single_target: Arc<AtomicU8>,
    /// Tabs the last `batch_map` actually opened — `None` until one has run.
    /// `effective_concurrency` reads this instead of assuming the requested
    /// number was achieved.
    batch_tabs: Arc<AtomicUsize>,
    /// Last pointer position while a low-level `pointer_down` gesture is held.
    pointer_hold: Arc<Mutex<Option<(i64, i64)>>>,
    /// What `/json/version` proved about this engine (family + its own version).
    /// `Unknown` on a ws:// attach or the pipe transport, where there is no HTTP
    /// endpoint to ask — no extra probe for this first version of `caps()`.
    engine: EngineIdentity,
}

/// A single attached page target (one browser tab).
struct Tab {
    target_id: String,
    session_id: Option<String>,
    url: String,
}

/// One request seen while capture is armed. `id` is CDP's requestId, which is
/// what `webrain_network{op:"request"}` needs to fetch that response body.
#[derive(Clone, Default)]
struct NetEntry {
    id: String,
    url: String,
    method: String,
    /// CDP resource type: XHR, Fetch, Document, Script, Image…
    kind: String,
    status: u16,
    mime: String,
    /// Encoded bytes on the wire; 0 until loadingFinished.
    bytes: f64,
    /// Epoch ms (requestWillBeSent.wallTime).
    at: f64,
    /// Request duration in ms; 0 until it finishes.
    ms: f64,
    failed: bool,
    /// CDP monotonic start (seconds) — the base `ms` is measured from.
    mono: f64,
}

impl NetEntry {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "url": self.url, "method": self.method, "type": self.kind,
            "status": self.status, "mime": self.mime, "bytes": self.bytes,
            "at": self.at.round(), "ms": self.ms.round(), "failed": self.failed,
        })
    }
}

/// Cap on buffered entries: a chatty page emits thousands per load and nothing
/// truncates them later. Bodies are not buffered at all — `network_body` asks
/// the renderer on demand, so the log stays a few hundred KB at most.
const NET_LOG_CAP: usize = 2048;
/// Cap on one response body handed to an agent (~200 KB of text).
const NET_BODY_CAP: usize = 200_000;

/// HAR 1.2 from captured rows. A free function so the format is unit-tested
/// without a browser, and shared by `op=har`.
fn har_from_entries(entries: &[NetEntry]) -> Value {
    let list: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "startedDateTime": iso8601_ms(e.at),
                "time": e.ms.round(),
                "request": {
                    "method": e.method,
                    "url": e.url,
                    "httpVersion": "",
                    "cookies": [],
                    "headers": [],
                    "queryString": query_pairs(&e.url),
                    "headersSize": -1,
                    "bodySize": -1,
                },
                "response": {
                    "status": e.status,
                    "statusText": "",
                    "httpVersion": "",
                    "cookies": [],
                    "headers": [],
                    "content": {"size": e.bytes, "mimeType": e.mime},
                    "redirectURL": "",
                    "headersSize": -1,
                    "bodySize": e.bytes,
                },
                "cache": {},
                "timings": {"send": 0.0, "wait": e.ms.round(), "receive": 0.0},
                // HAR's `_`-prefixed extension fields are the documented place
                // for what the spec has no slot for.
                "_resourceType": e.kind,
                "_failed": e.failed,
                "_requestId": e.id,
            })
        })
        .collect();
    json!({
        "log": {
            "version": "1.2",
            "creator": {"name": "webrain", "version": env!("CARGO_PKG_VERSION")},
            "entries": list,
        }
    })
}

/// `?a=1&b=2` → `[{"name":"a","value":"1"},…]`. Values stay percent-encoded:
/// decoding them here would invent a truth (`%2F` is not `/` to every consumer)
/// and HAR calls the field the *decoded* form, so the raw text is the honest one.
fn query_pairs(url: &str) -> Vec<Value> {
    let Some(q) = url
        .split_once('?')
        .map(|(_, q)| q.split('#').next().unwrap_or(q))
    else {
        return Vec::new();
    };
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            json!({"name": k, "value": v})
        })
        .collect()
}

/// Epoch ms → `1970-01-01T00:00:00.000Z`. HAR requires ISO-8601 and the crate
/// carries no date library, so this is Hinnant's civil-from-days, which is exact
/// for every date a request can carry.
fn iso8601_ms(epoch_ms: f64) -> String {
    let ms = epoch_ms.max(0.0) as i64;
    let (secs, millis) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{millis:03}Z")
}

struct CdpConnection {
    /// JSON payloads out to the browser (WS Text frame, or pipe length-framed).
    write: tokio::sync::mpsc::Sender<String>,
    cmd_id: u64,
}

/// Sole reader of the CDP socket: routes replies to the waiting caller by `id`
/// and buffers `Network.requestWillBeSent` while a capture is armed.
///
/// This exists so `send_cmd_with` never holds the connection lock while awaiting
/// a reply. Before it, the lock was held for the whole wait, so one 120s PDF or
/// screenshot serialized every command on every tab of the shared backend. It
/// also drains events with no command in flight, which is why `capture_media`
/// no longer has to fake traffic with evals.
fn spawn_cdp_reader(
    mut in_rx: tokio::sync::mpsc::Receiver<String>,
    pending: Pending,
    net_capture: Arc<Mutex<Option<String>>>,
    net_log: Arc<Mutex<Vec<NetEntry>>>,
) {
    tokio::spawn(async move {
        while let Some(text) = in_rx.recv().await {
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if let Some(id) = v.get("id").and_then(|i| i.as_u64()) {
                if let Some(tx) = pending.lock().await.remove(&id) {
                    let _ = tx.send(v);
                }
                continue;
            }
            let method = v.get("method").and_then(|m| m.as_str()).unwrap_or("");
            if !matches!(
                method,
                "Network.requestWillBeSent"
                    | "Network.responseReceived"
                    | "Network.loadingFinished"
                    | "Network.loadingFailed"
            ) {
                continue;
            }
            let ev_session = v.get("sessionId").and_then(|s| s.as_str());
            let armed = {
                let armed = net_capture.lock().await;
                match armed.as_deref() {
                    Some("") => Some(ev_session.is_none()),
                    Some(want) => Some(ev_session == Some(want)),
                    None => None,
                }
            };
            if armed != Some(true) {
                continue;
            }
            let params = v.get("params").cloned().unwrap_or(Value::Null);
            let mut log = net_log.lock().await;
            absorb(method, &params, &mut log);
        }
    });
}

/// Fold one Network event into the capture buffer. Pure, so the mapping is
/// testable without a socket — the reader is the only caller.
fn absorb(method: &str, p: &Value, log: &mut Vec<NetEntry>) {
    let rid = p.get("requestId").and_then(|x| x.as_str()).unwrap_or("");
    let num = |ptr: &str| p.pointer(ptr).and_then(|x| x.as_f64()).unwrap_or(0.0);
    let s = |ptr: &str| {
        p.pointer(ptr)
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string()
    };
    match method {
        "Network.requestWillBeSent" => {
            let url = s("/request/url");
            // A redirect re-emits requestWillBeSent for the SAME id: update that
            // row instead of listing one redirect chain as N requests.
            if let Some(e) = log.iter_mut().find(|e| e.id == rid) {
                e.url = url;
                if let Some(st) = p
                    .pointer("/redirectResponse/status")
                    .and_then(|x| x.as_u64())
                {
                    e.status = st as u16;
                }
                e.mono = num("/timestamp");
                return;
            }
            if log.len() >= NET_LOG_CAP {
                return;
            }
            log.push(NetEntry {
                id: rid.to_string(),
                url,
                method: s("/request/method"),
                kind: s("/type"),
                at: num("/wallTime") * 1000.0,
                mono: num("/timestamp"),
                ..Default::default()
            });
        }
        "Network.responseReceived" => {
            if let Some(e) = log.iter_mut().rev().find(|e| e.id == rid) {
                if let Some(st) = p.pointer("/response/status").and_then(|x| x.as_u64()) {
                    e.status = st as u16;
                }
                e.mime = s("/response/mimeType");
                if e.kind.is_empty() {
                    e.kind = s("/type");
                }
            }
        }
        "Network.loadingFinished" => {
            if let Some(e) = log.iter_mut().rev().find(|e| e.id == rid) {
                e.bytes = num("/encodedDataLength");
                let end = num("/timestamp");
                if end > 0.0 && e.mono > 0.0 {
                    e.ms = ((end - e.mono) * 1000.0).max(0.0);
                }
            }
        }
        "Network.loadingFailed" => {
            if let Some(e) = log.iter_mut().rev().find(|e| e.id == rid) {
                e.failed = true;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;

    #[test]
    fn absorb_folds_one_request_into_one_row() {
        let mut log = Vec::new();
        absorb(
            "Network.requestWillBeSent",
            &json!({
                "requestId": "1.1", "type": "XHR", "wallTime": 1_700_000_000.5,
                "timestamp": 100.0, "request": {"url": "https://x/api/p?page=1", "method": "POST"}
            }),
            &mut log,
        );
        absorb(
            "Network.responseReceived",
            &json!({
                "requestId": "1.1", "type": "XHR",
                "response": {"status": 200, "mimeType": "application/json"}
            }),
            &mut log,
        );
        absorb(
            "Network.loadingFinished",
            &json!({"requestId": "1.1", "encodedDataLength": 1234.0, "timestamp": 100.25}),
            &mut log,
        );
        assert_eq!(log.len(), 1);
        let e = &log[0];
        assert_eq!(
            (
                e.method.as_str(),
                e.status,
                e.kind.as_str(),
                e.mime.as_str()
            ),
            ("POST", 200, "XHR", "application/json")
        );
        assert_eq!((e.bytes, e.ms), (1234.0, 250.0));
        assert!(!e.failed);
        assert_eq!(e.to_json()["status"], 200);
    }

    #[test]
    fn absorb_keeps_a_redirect_chain_as_one_row() {
        let mut log = Vec::new();
        for (url, redirect) in [("https://x/a", false), ("https://x/b", true)] {
            let mut p = json!({
                "requestId": "2.1", "type": "Document", "wallTime": 1.0, "timestamp": 5.0,
                "request": {"url": url, "method": "GET"}
            });
            if redirect {
                p["redirectResponse"] = json!({"status": 301});
            }
            absorb("Network.requestWillBeSent", &p, &mut log);
        }
        assert_eq!(
            log.len(),
            1,
            "a redirect is the same request, not a new one"
        );
        assert_eq!(log[0].url, "https://x/b");
        assert_eq!(log[0].status, 301);
    }

    #[test]
    fn absorb_marks_failures_and_caps_the_buffer() {
        let mut log = Vec::new();
        absorb(
            "Network.requestWillBeSent",
            &json!({"requestId": "3.1", "request": {"url": "https://x/c"}}),
            &mut log,
        );
        absorb(
            "Network.loadingFailed",
            &json!({"requestId": "3.1"}),
            &mut log,
        );
        assert!(log[0].failed);
        assert_eq!(log[0].bytes, 0.0);

        let mut full = Vec::new();
        for i in 0..NET_LOG_CAP + 10 {
            absorb(
                "Network.requestWillBeSent",
                &json!({"requestId": format!("{i}"), "request": {"url": "https://x/n"}}),
                &mut full,
            );
        }
        assert_eq!(full.len(), NET_LOG_CAP);
    }

    #[test]
    fn har_carries_the_measured_fields_and_marks_the_unknowns() {
        let mut log = Vec::new();
        absorb(
            "Network.requestWillBeSent",
            &json!({
                "requestId": "9.1", "type": "XHR", "wallTime": 1_709_164_800.0,
                "timestamp": 10.0,
                "request": {"url": "https://x/api/p?page=2&sort=a", "method": "GET"}
            }),
            &mut log,
        );
        absorb(
            "Network.responseReceived",
            &json!({"requestId": "9.1", "response": {"status": 200, "mimeType": "application/json"}}),
            &mut log,
        );
        absorb(
            "Network.loadingFinished",
            &json!({"requestId": "9.1", "encodedDataLength": 512.0, "timestamp": 10.25}),
            &mut log,
        );

        let har = har_from_entries(&log);
        assert_eq!(har["log"]["version"], "1.2");
        assert_eq!(har["log"]["creator"]["name"], "webrain");
        let e = &har["log"]["entries"][0];
        assert_eq!(e["request"]["method"], "GET");
        assert_eq!(e["request"]["url"], "https://x/api/p?page=2&sort=a");
        assert_eq!(e["response"]["status"], 200);
        assert_eq!(e["response"]["content"]["mimeType"], "application/json");
        assert_eq!(e["response"]["content"]["size"], 512.0);
        assert_eq!(e["time"], 250.0);
        assert_eq!(e["timings"]["wait"], 250.0);
        // Not measured is the HAR "unknown", never a plausible zero.
        assert_eq!(e["request"]["headersSize"], -1);
        assert_eq!(e["request"]["headers"], json!([]));
        assert_eq!(e["_resourceType"], "XHR");
        assert_eq!(e["_requestId"], "9.1");
        // 2024-02-29T00:00:00Z — a leap day, the case a naive formatter breaks.
        assert_eq!(e["startedDateTime"], "2024-02-29T00:00:00.000Z");
        assert_eq!(e["request"]["queryString"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn iso8601_handles_the_epoch_and_a_leap_day() {
        assert_eq!(iso8601_ms(0.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601_ms(1_709_164_800_000.0), "2024-02-29T00:00:00.000Z");
        // a negative (pre-epoch) clock must not panic or wrap
        assert_eq!(iso8601_ms(-1.0), "1970-01-01T00:00:00.000Z");
        assert_eq!(query_pairs("https://x/a").len(), 0);
        assert_eq!(query_pairs("https://x/a?q=1#frag")[0]["name"], "q");
    }
}

impl CdpBackend {
    /// Connect to a CDP browser at the given WebSocket URL.
    /// Example: `ws://127.0.0.1:9222/devtools/browser/...`
    pub async fn connect(ws_url: &str) -> anyhow::Result<Self> {
        // A raw ws:// URL carries no `/json/version` to read, so identity is
        // unknown on this path.
        Self::connect_inner(ws_url, EngineIdentity::unknown()).await
    }

    /// `connect` with an identity already parsed from `/json/version`.
    async fn connect_inner(ws_url: &str, engine: EngineIdentity) -> anyhow::Result<Self> {
        // ponytail: 5s fail-fast on the WS handshake (half-open-port guard), but
        // obscura's CDP server can finish its handshake slowly on a cold start —
        // retry once with a longer budget before giving up.
        let (ws, _) = match tokio::time::timeout(
            std::time::Duration::from_secs(5),
            tokio_tungstenite::connect_async(ws_url),
        )
        .await
        {
            Ok(r) => r.context("CDP WebSocket connection failed. Is the browser running?")?,
            Err(_) => tokio::time::timeout(
                std::time::Duration::from_secs(20),
                tokio_tungstenite::connect_async(ws_url),
            )
            .await
            .map_err(|_| anyhow::anyhow!("CDP connect timed out after 20s (retry)"))?
            .context("CDP WebSocket connection failed. Is the browser running?")?,
        };

        let (write, read) = ws.split();
        // Bridge WebSocket frames <-> JSON payload channels — ONE shared
        // connection abstraction for the WebSocket transport and the
        // --remote-debugging-pipe transport (connect_pipe uses the same).
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<String>(64);
        let (in_tx, in_rx) = tokio::sync::mpsc::channel::<String>(64);
        tokio::spawn(async move {
            let mut sink = write;
            while let Some(text) = out_rx.recv().await {
                // tungstenite 0.26+ stores text as `Utf8Bytes`, not `String`.
                if sink.send(Message::Text(text.into())).await.is_err() {
                    break;
                }
            }
            let _ = sink.close().await;
        });
        tokio::spawn(async move {
            let mut stream = read;
            while let Some(msg) = stream.next().await {
                match msg {
                    Ok(Message::Text(t)) => {
                        if in_tx.send(t.to_string()).await.is_err() {
                            break;
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });

        let inner = CdpConnection {
            write: out_tx,
            cmd_id: 1,
        };
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let net_capture = Arc::new(Mutex::new(None));
        let net_log = Arc::new(Mutex::new(Vec::new()));
        spawn_cdp_reader(in_rx, pending.clone(), net_capture.clone(), net_log.clone());

        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
            pending,
            tabs: Arc::new(Mutex::new(HashMap::new())),
            active: Arc::new(Mutex::new(String::new())),
            next_id: Arc::new(Mutex::new(0)),
            fp: Arc::new(Mutex::new(None)),
            snap: Arc::new(Mutex::new(None)),
            net_capture,
            net_log,
            init_scripts: Arc::new(Mutex::new(Vec::new())),
            no_stealth: Arc::new(AtomicBool::new(false)),
            attach: Arc::new(Mutex::new(())),
            browser_context: Arc::new(Mutex::new(None)),
            dead: Arc::new(AtomicBool::new(false)),
            single_target: Arc::new(AtomicU8::new(0)),
            batch_tabs: Arc::new(AtomicUsize::new(0)),
            pointer_hold: Arc::new(Mutex::new(None)),
            engine,
        })
    }

    /// Connect from CDP_URL env (default http://127.0.0.1:9222).
    /// ponytail: one shared resolution for CLI and MCP. Empty CDP_URL (set but
    /// blank) falls back to the default — otherwise a warm 9222 session is never
    /// re-attached and callers wrongly re-launch into a busy port.
    pub async fn connect_default() -> anyhow::Result<Self> {
        let cdp_url = crate::launch::configured_cdp_url();
        Self::connect_with_url(&cdp_url).await
    }

    /// Connect with an explicit CDP URL (e.g. per-session browser routing).
    /// ponytail: same as connect_default but takes url instead of env var.
    pub async fn connect_with_url(cdp_url: &str) -> anyhow::Result<Self> {
        // One `/json/version` call already happens here, so identity costs no
        // extra round-trip.
        let (ws, engine) = resolve_ws(cdp_url)?;
        Self::connect_inner(&ws, engine).await
    }

    /// Disable stealth_js injection for THIS backend (serp google flow: a
    /// human's Chrome runs no anti-bot script; trusted-commands only).
    pub fn set_no_stealth(&self, v: bool) {
        self.no_stealth
            .store(v, std::sync::atomic::Ordering::Relaxed);
    }

    /// One predicate for "inject no stealth_js on this backend", shared by the
    /// attach path and `caps()` so a report can never claim stealth the attach
    /// skipped. Two switches, one decision:
    /// - the per-backend flag (serp google flow: a human's Chrome runs no
    ///   injected JS — no Runtime.evaluate, no injected script);
    /// - `WEBRAIN_NO_STEALTH=1`, the CLI-side fallback (set before the runtime
    ///   starts, so reading it here is race-free).
    fn stealth_disabled(&self) -> bool {
        self.no_stealth.load(Ordering::Relaxed)
            || std::env::var("WEBRAIN_NO_STEALTH")
                .map(|v| v == "1")
                .unwrap_or(false)
    }

    /// Connect to a Chrome launched with `--remote-debugging-pipe` — CDP over
    /// the process's stdin/stdout, NO listening port. An open debugging port is
    /// the automation fingerprint Google keys on for `/sorry`; a pipe-launched
    /// Chrome has none. CDP-over-pipe frames each JSON payload as
    /// `<byte-length>\n<payload>` on stdin/stdout. The `Child` is owned by the
    /// reader bridge task, which kills Chrome when the connection closes (so a
    /// dropped backend never orphans it).
    pub async fn connect_pipe(child: tokio::process::Child) -> anyhow::Result<Self> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let mut child = child;
        let mut stdin = child
            .stdin
            .take()
            .context("pipe: browser stdin not piped")?;
        let stdout = child
            .stdout
            .take()
            .context("pipe: browser stdout not piped")?;
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<String>(64);
        let (in_tx, in_rx) = tokio::sync::mpsc::channel::<String>(64);

        // Writer: length-framed JSON payloads -> child stdin.
        tokio::spawn(async move {
            while let Some(text) = out_rx.recv().await {
                let framed = format!("{}\n{}", text.len(), text);
                if stdin.write_all(framed.as_bytes()).await.is_err() || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
        // Reader: length-framed JSON payloads <- child stdout; kills Chrome on
        // exit (EOF / channel close).
        tokio::spawn(async move {
            let mut child = child;
            let mut reader = BufReader::new(stdout);
            let mut len_buf = String::new();
            loop {
                len_buf.clear();
                if reader.read_line(&mut len_buf).await.is_err() || len_buf.is_empty() {
                    break;
                }
                let Ok(n) = len_buf.trim().parse::<usize>() else {
                    break;
                };
                let mut payload = vec![0u8; n];
                if reader.read_exact(&mut payload).await.is_err() {
                    break;
                }
                let Ok(text) = String::from_utf8(payload) else {
                    break;
                };
                if in_tx.send(text).await.is_err() {
                    break;
                }
            }
            let _ = child.kill().await;
        });

        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let net_capture = Arc::new(Mutex::new(None));
        let net_log = Arc::new(Mutex::new(Vec::new()));
        spawn_cdp_reader(in_rx, pending.clone(), net_capture.clone(), net_log.clone());

        Ok(Self {
            inner: Arc::new(Mutex::new(CdpConnection {
                write: out_tx,
                cmd_id: 1,
            })),
            pending,
            tabs: Arc::new(Mutex::new(HashMap::new())),
            active: Arc::new(Mutex::new(String::new())),
            next_id: Arc::new(Mutex::new(0)),
            fp: Arc::new(Mutex::new(None)),
            snap: Arc::new(Mutex::new(None)),
            net_capture,
            net_log,
            init_scripts: Arc::new(Mutex::new(Vec::new())),
            no_stealth: Arc::new(AtomicBool::new(false)),
            attach: Arc::new(Mutex::new(())),
            browser_context: Arc::new(Mutex::new(None)),
            dead: Arc::new(AtomicBool::new(false)),
            single_target: Arc::new(AtomicU8::new(0)),
            batch_tabs: Arc::new(AtomicUsize::new(0)),
            pointer_hold: Arc::new(Mutex::new(None)),
            engine: EngineIdentity::unknown(),
        })
    }

    /// Send a command scoped to the ACTIVE tab's session.
    /// Escape hatch for the opt-in `cdp` tool: one arbitrary CDP
    /// method call on the current session, with the normal 30 s response cap.
    /// Allow/deny policy and opt-in belong to the caller, not this transport.
    pub async fn cdp_command(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.send_cmd(method, params).await
    }

    async fn send_cmd(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        let session = self.active_session().await;
        self.send_cmd_with(session.as_deref(), method, params).await
    }

    /// `send_cmd` with an explicit response cap (used by `Page.navigate` so
    /// `navigate_timeout_ms` can exceed the 30 s default).
    async fn send_cmd_cap(
        &self,
        method: &str,
        params: Value,
        cap: std::time::Duration,
    ) -> anyhow::Result<Value> {
        let session = self.active_session().await;
        self.send_cmd_with_cap(session.as_deref(), method, params, cap)
            .await
    }

    /// All cookies for the browser context (includes HttpOnly, which
    /// document.cookie can't see). Used for logged_in detection + export.
    ///
    /// `Network.getCookies` is deprecated and returns empty on recent Chrome
    /// page sessions, so prefer browser-level `Storage.getCookies` first and
    /// fall back to Network on the active page session. On a proxied session the
    /// tracked context id keeps the read in the same jar the tabs use.
    pub async fn cookies(&self) -> anyhow::Result<Vec<Value>> {
        let ctx = self.browser_context.lock().await.clone();
        let mut params = json!({});
        if let Some(c) = ctx.as_deref() {
            params["browserContextId"] = json!(c);
        }
        if let Ok(r) = self.send_cmd_with(None, "Storage.getCookies", params).await {
            let c = r["cookies"].as_array().cloned().unwrap_or_default();
            if !c.is_empty() {
                return Ok(c);
            }
        }
        let r = self.send_cmd("Network.getCookies", json!({})).await?;
        Ok(r["cookies"].as_array().cloned().unwrap_or_default())
    }

    /// Set cookies — the ONE write path for every cookie import (MCP
    /// `webrain_setcookies`, `restore_state`, CLI `setcookies`).
    ///
    /// Browser-scoped `Storage.setCookies`, always: it works before any page is
    /// attached and takes the `browserContextId` a proxied session's jar lives in.
    /// There is no page-level fallback — `Network` is a PAGE domain, so
    /// `Network.setCookies` at browser level is the `-32601` this closes, and the
    /// engines that would need a fallback are the same ones that do not implement
    /// that page command either. A browser without the Storage command gets its
    /// own error, not a thrown-away tab and a second failure.
    pub async fn set_cookies(&self, cookies: &[Value]) -> anyhow::Result<()> {
        let clean: Vec<Value> = cookies.iter().map(Self::cookie_param).collect();
        let ctx = self.browser_context.lock().await.clone();
        self.send_cmd_with(
            None,
            "Storage.setCookies",
            Self::cookies_params(&clean, ctx.as_deref()),
        )
        .await?;
        Ok(())
    }

    /// `Storage.setCookies`/`getCookies` params: the cookies plus the context
    /// id when this backend has one.
    fn cookies_params(cookies: &[Value], browser_context: Option<&str>) -> Value {
        let mut params = json!({ "cookies": cookies });
        if let Some(ctx) = browser_context {
            params["browserContextId"] = json!(ctx);
        }
        params
    }

    /// The `Network.setCookies` fields for one exported cookie. `partitionKey` is
    /// included: dropping it silently un-partitions a CHIPS cookie, and the import
    /// then overwrites a different jar entry. Only fields the protocol names are
    /// forwarded, so an export carrying browser-internal metadata cannot leak it in.
    fn cookie_param(c: &Value) -> Value {
        let mut o = serde_json::Map::new();
        for k in [
            "name",
            "value",
            "domain",
            "path",
            "expires",
            "httpOnly",
            "secure",
            "sameSite",
            "priority",
            "partitionKey",
        ] {
            if let Some(v) = c.get(k) {
                o.insert(k.to_string(), v.clone());
            }
        }
        Value::Object(o)
    }

    /// True once the underlying socket has been proven dead. A dead backend can
    /// never recover (the socket is split and owned by its writer/reader tasks),
    /// so a caller holding a cached handle must drop it and reconnect. This is
    /// the deterministic answer the reconnect guard needs; matching on error
    /// text is a guess that silently misses any newly-worded failure.
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// Send a command, optionally scoped to a session id (None = browser-level).
    /// Default 30 s response cap (120 s for the two heavy Page commands).
    async fn send_cmd_with(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> anyhow::Result<Value> {
        let cap = match method {
            "Page.printToPDF" | "Page.captureScreenshot" => std::time::Duration::from_secs(120),
            _ => std::time::Duration::from_secs(30),
        };
        self.send_cmd_with_cap(session, method, params, cap).await
    }

    /// `send_cmd_with` with an explicit response cap. `Page.navigate` uses it so
    /// `NavOpts::navigate_timeout_ms` can exceed the 30 s fail-fast default.
    async fn send_cmd_with_cap(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
        cap: std::time::Duration,
    ) -> anyhow::Result<Value> {
        // Fail the same way every time once the transport is gone. Without this,
        // each later command re-sends into a closed channel and invents its own
        // phrasing of the identical death, which a background task then inspects
        // for keywords. The first failure already knew; latch it there instead.
        if self.dead.load(Ordering::Relaxed) {
            anyhow::bail!("CDP connection closed (transport already dead)");
        }
        // Take the writer handle and an id, then let the lock go. `send()` on a
        // bounded channel (64 slots) can suspend, and holding `inner` across it
        // parks every other tab's command behind one slow socket.
        let (id, write) = {
            let mut conn = self.inner.lock().await;
            let id = conn.cmd_id;
            conn.cmd_id += 1;
            (id, conn.write.clone())
        };

        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(sid) = session {
            msg["sessionId"] = json!(sid);
        }
        let text = serde_json::to_string(&msg)?;

        // Register before writing: the reply can land before send() returns.
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        if let Err(e) = write.send(text).await {
            // Writer task exited => out_rx dropped => this channel is closed
            // for good. Latch it so the very next command short-circuits
            // above rather than inventing a fresh error wording.
            self.dead.store(true, Ordering::Relaxed);
            self.pending.lock().await.remove(&id);
            anyhow::bail!("CDP connection closed (CDP write failed: {e})");
        }

        // The cap is a parameter now: `Page.navigate` carries
        // `navigate_timeout_ms`, everything else keeps 30 s / 120 s defaults.
        let t0 = std::time::Instant::now();
        let reply = match tokio::time::timeout(cap, rx).await {
            Ok(Ok(v)) => v,
            Ok(Err(_)) => {
                // Reader task exited => in_tx dropped => no reply can ever land.
                // Latch it: the same socket cannot be re-read.
                self.dead.store(true, Ordering::Relaxed);
                anyhow::bail!("CDP connection closed (reader task gone)");
            }
            Err(_) => {
                self.pending.lock().await.remove(&id);
                anyhow::bail!("CDP command {method} timed out after {cap:?}");
            }
        };
        record_latency(method, t0.elapsed());
        if let Some(err) = reply.get("error") {
            anyhow::bail!("CDP error [{}]: {}", method, err);
        }
        Ok(reply.get("result").cloned().unwrap_or(json!({})))
    }

    async fn active_session(&self) -> Option<String> {
        let active = self.active.lock().await;
        let tabs = self.tabs.lock().await;
        tabs.get(&*active).and_then(|t| t.session_id.clone())
    }

    /// Allocate the next tab id (monotonic; shared by ensure_page_attached and open_tab).
    async fn next_tab_id(&self) -> String {
        let mut n = self.next_id.lock().await;
        let id = n.to_string();
        *n += 1;
        id
    }

    /// Register an attached tab as the active tab and reset the D1 caches.
    /// Lock order: `active` BEFORE `tabs` — the same order as
    /// active_session/list_tabs/close_tab, so no path can deadlock on the
    /// opposite ordering (tabs→active was the inversion).
    async fn register_tab(&self, id: String, tab: Tab) {
        *self.active.lock().await = id.clone();
        self.tabs.lock().await.insert(id, tab);
        *self.fp.lock().await = None;
        *self.snap.lock().await = None;
    }

    /// Record the committed URL on a tab, so `webrain_tab list` reports the page
    /// instead of the `about:blank` the tab was opened with. Lock order is
    /// `active` BEFORE `tabs`, the same order as register_tab/close_tab.
    async fn record_tab_url(&self, session: Option<&str>, url: &str) {
        let active = self.active.lock().await.clone();
        let mut tabs = self.tabs.lock().await;
        let tab = match session {
            Some(sid) => tabs
                .values_mut()
                .find(|t| t.session_id.as_deref() == Some(sid)),
            None => tabs.get_mut(&active),
        };
        if let Some(t) = tab {
            t.url = url.to_string();
        }
    }

    async fn eval_js(&self, expression: &str) -> anyhow::Result<Value> {
        // ponytail: NO contextId — same as eval_session. The exec_ctx tracking
        // (for Chrome's stale pre-navigation context) misfires on lightpanda:
        // a Turbo-style client re-render fires a SECOND isDefault context that
        // is empty, poisoning every later eval. Callers wait for interactive/
        // complete before extracting, so the browser default context is live.
        let result = self
            .send_cmd(
                "Runtime.evaluate",
                json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
            )
            .await?;
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    async fn ensure_page_attached(&self) -> anyhow::Result<()> {
        if !self.tabs.lock().await.is_empty() {
            return Ok(());
        }
        // Serialize the first attach: two concurrent callers (supported via
        // tab_session) could both pass the fast-path above, each attach a
        // separate page target and register it — re-check under the lock so
        // only one wins and the loser sees the winner's tab.
        let _g = self.attach.lock().await;
        if !self.tabs.lock().await.is_empty() {
            return Ok(());
        }
        // Browser-level: pick the first page target (or create one) and attach it as tab "0".
        let targets = self
            .send_cmd_with(None, "Target.getTargets", json!({}))
            .await?;
        let pages: Vec<&Value> = targets
            .get("targetInfos")
            .and_then(|t| t.as_array())
            .map(|arr| {
                arr.iter()
                    .filter(|t| t.get("type").and_then(|s| s.as_str()) == Some("page"))
                    .collect()
            })
            .unwrap_or_default();

        let (target_id, url) = if let Some(page) = pages.first() {
            (
                page["targetId"].as_str().unwrap_or("").to_string(),
                page["url"].as_str().unwrap_or("").to_string(),
            )
        } else {
            let r = self
                .send_cmd_with(None, "Target.createTarget", json!({"url": "about:blank"}))
                .await?;
            (
                r["targetId"].as_str().unwrap_or("").to_string(),
                "about:blank".to_string(),
            )
        };

        if target_id.is_empty() {
            anyhow::bail!("No page targets available");
        }

        let session_id = self.attach_and_init(&target_id).await?;
        let id = self.next_tab_id().await;
        self.register_tab(
            id,
            Tab {
                target_id,
                session_id: Some(session_id),
                url,
            },
        )
        .await;
        Ok(())
    }

    /// Route this backend through `proxy` by creating a browser context that
    /// carries `proxyServer`, and make its first tab the only tab here.
    ///
    /// Why a context: `--proxy-server` is fixed for the life of the Chrome
    /// process, so the only way to change a LIVE browser's egress is a new
    /// context. Changing the proxy therefore replaces the tab, not the process -
    /// which is what makes a session's exit switchable without a relaunch.
    pub async fn create_proxied_context(&self, proxy: &str) -> anyhow::Result<String> {
        // Engine gate: `proxyServer` is a Chrome/Chromium parameter. obscura and
        // lightpanda accept createBrowserContext but do not route through it, so
        // without this they would report egress they do not have — the one
        // failure worth refusing rather than degrading.
        let product = self
            .send_cmd_with(None, "Browser.getVersion", json!({}))
            .await
            .ok()
            .and_then(|v| v.get("product").and_then(|p| p.as_str()).map(String::from))
            .unwrap_or_default();
        if !product.contains("Chrome") {
            anyhow::bail!(
                "per-context proxy needs real Chrome/Chromium; this engine reports {product:?} — launch it with --proxy-server instead"
            );
        }
        crate::launch::reject_browser_proxy_auth(proxy)?;
        let ctx = self
            .send_cmd_with(
                None,
                "Target.createBrowserContext",
                // No `proxyBypassList: "<-loopback>"`: Chrome's `<-loopback>`
                // REMOVES the implicit loopback bypass (sending 127.0.0.1 through
                // the proxy), the opposite of "loopback stays direct". Omitting
                // the list keeps loopback direct.
                json!({"proxyServer": proxy}),
            )
            .await?;
        let ctx_id = ctx
            .get("browserContextId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if ctx_id.is_empty() {
            anyhow::bail!(
                "engine has no per-context proxy (Target.createBrowserContext returned no browserContextId)"
            );
        }
        // Track it BEFORE creating the tab: a cookie import that races the tab is
        // still a jar write, and it must go to THIS context, not the default one.
        *self.browser_context.lock().await = Some(ctx_id.clone());
        let t = self
            .send_cmd_with(
                None,
                "Target.createTarget",
                json!({"url": "about:blank", "browserContextId": ctx_id}),
            )
            .await?;
        let target_id = t
            .get("targetId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if target_id.is_empty() {
            anyhow::bail!("Target.createTarget returned no targetId for the proxied context");
        }
        let session_id = self.attach_and_init(&target_id).await?;
        // Close the replaced tabs instead of orphaning them: clearing the map used
        // to leave live targets (~56 MB each) that the tab budget no longer counted.
        let old_targets: Vec<String> = {
            let mut tabs = self.tabs.lock().await;
            tabs.drain().map(|(_, t)| t.target_id).collect()
        };
        for old in old_targets {
            let _ = self
                .send_cmd_with(None, "Target.closeTarget", json!({"targetId": old}))
                .await;
        }
        let id = self.next_tab_id().await;
        self.register_tab(
            id,
            Tab {
                target_id,
                session_id: Some(session_id),
                url: "about:blank".to_string(),
            },
        )
        .await;
        Ok(ctx_id)
    }

    /// Copy one context's cookie jar into another.
    ///
    /// Best-effort identity transfer across a proxy switch. Cookies ONLY:
    /// localStorage, IndexedDB, service workers and cache stay behind, so a site
    /// that keys auth on those will still ask to log in. `from` = None reads the
    /// default (unproxied) context's jar.
    pub async fn copy_context_cookies(
        &self,
        from: Option<&str>,
        to: &str,
    ) -> anyhow::Result<usize> {
        let params = match from {
            Some(c) => json!({"browserContextId": c}),
            None => json!({}),
        };
        let got = self
            .send_cmd_with(None, "Storage.getCookies", params)
            .await?;
        let cookies = got
            .get("cookies")
            .and_then(|c| c.as_array())
            .cloned()
            .unwrap_or_default();
        let n = cookies.len();
        if n == 0 {
            return Ok(0);
        }
        self.send_cmd_with(
            None,
            "Storage.setCookies",
            json!({"cookies": cookies, "browserContextId": to}),
        )
        .await?;
        Ok(n)
    }

    /// Dispose a context created by `create_proxied_context`, closing its tabs.
    pub async fn dispose_browser_context(&self, context_id: &str) -> anyhow::Result<()> {
        {
            let mut tracked = self.browser_context.lock().await;
            if tracked.as_deref() == Some(context_id) {
                *tracked = None;
            }
        }
        self.send_cmd_with(
            None,
            "Target.disposeBrowserContext",
            json!({"browserContextId": context_id}),
        )
        .await?;
        Ok(())
    }

    /// Attach to a page target (browser-level) and enable Runtime/Page + inject stealth.
    async fn attach_and_init(&self, target_id: &str) -> anyhow::Result<String> {
        let result = self
            .send_cmd_with(
                None,
                "Target.attachToTarget",
                json!({"targetId": target_id, "flatten": true}),
            )
            .await?;
        let sid = result["sessionId"]
            .as_str()
            .context("No sessionId from attachToTarget")?
            .to_string();
        // ponytail: NO Runtime.enable — patchright's "biggest leak": Runtime.enable
        // marks the debugger as attached (detectable; a real browser has none).
        // Runtime.evaluate works without it (enable only subscribes to
        // consoleAPICalled / executionContextCreated events, which we don't
        // consume — eval already omits contextId). Keep Page.enable for page events.
        self.send_cmd_with(Some(&sid), "Page.enable", json!({}))
            .await?;
        // Stealth at the CDP level: clear the automation flag only. NO
        // Network.setUserAgentOverride — patchright's documented best practice is
        // "do NOT add custom browser headers or user_agent": a forged UA
        // (Chrome/151.0.0.0) mismatches the real browser build's TLS fingerprint +
        // Sec-CH-UA, which Cloudflare flags ("verification failed"). Real Chrome
        // speaks its own, internally-consistent UA. Network.enable stays for
        // blocked-urls / cookie plumbing (best-effort; lightpanda may skip it).
        let _ = self
            .send_cmd_with(Some(&sid), "Network.enable", json!({}))
            .await;
        // Input routing: a background or occluded tab silently DROPS
        // Input.dispatchMouseEvent mousePressed while mouseMoved still lands —
        // so a click on a live widget looks like a dead handler (measured: 12
        // moves, 0 mousedowns, document.visibilityState === "hidden").
        // bringToFront makes this the active tab; focus emulation keeps input
        // flowing when the OS window is behind another application.
        let _ = self
            .send_cmd_with(Some(&sid), "Page.bringToFront", json!({}))
            .await;
        let _ = self
            .send_cmd_with(
                Some(&sid),
                "Emulation.setFocusEmulationEnabled",
                json!({"enabled": true}),
            )
            .await;
        // ponytail: NO Emulation.setAutomationOverride — patchright's driver
        // patch list has zero calls to it, and it's a detectable CDP automation
        // signal (real Chrome never sets it). navigator.webdriver is already
        // masked by stealth_js(); the launch flag --disable-blink-features=
        // AutomationControlled clears the command-flag leak. Leave the emulation
        // domain untouched — that's what patchright does.
        // Identity coherence: match the page's timezone/locale to the proxy exit
        // (WEBRAIN_TZ / WEBRAIN_LOCALE). Best-effort — lightpanda/obscura may not
        // implement Emulation.*, and that must not fail the attach.
        let (geo_tz, geo_locale) = geo_overrides();
        if let Some(tz) = geo_tz {
            let _ = self
                .send_cmd_with(
                    Some(&sid),
                    "Emulation.setTimezoneOverride",
                    json!({"timezoneId": tz}),
                )
                .await;
        }
        if let Some(locale) = geo_locale {
            let _ = self
                .send_cmd_with(
                    Some(&sid),
                    "Emulation.setLocaleOverride",
                    json!({"locale": locale}),
                )
                .await;
        }
        // Block trackers/analytics/fingerprinting hosts before they load.
        // ponytail: adaptive shape — lightpanda wants urlPatterns, Chrome wants urls.
        self.set_blocked_urls(Some(&sid), BLOCKED_URLS).await?;
        // Stealth: mask automation markers before any page script runs. The
        // switch is `stealth_disabled()` (per-backend flag OR WEBRAIN_NO_STEALTH),
        // shared with caps() so the report matches what the attach actually did.
        if self.stealth_disabled() {
            tracing::debug!("stealth_js injection skipped (no_stealth)");
        } else {
            self.send_cmd_with(
                Some(&sid),
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": stealth_js()}),
            )
            .await?;
            // Console capture must exist before the page's own scripts run, or the
            // load-time errors `webrain_console` is asked about are already gone.
            // Inside this branch, not outside: the serp-google flow turns stealth
            // off precisely so no injected JS runs in a human's Chrome.
            let _ = self
                .send_cmd_with(
                    Some(&sid),
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({"source": CONSOLE_CAPTOR_JS}),
                )
                .await;
        }
        // User init scripts (agent-browser --init-script borrow): replay on every
        // newly attached tab so they survive per-tab session creation. Best-effort
        // (a bad user script must not kill the attach).
        for js in self.init_scripts.lock().await.iter() {
            let _ = self
                .send_cmd_with(
                    Some(&sid),
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({"source": js}),
                )
                .await;
        }
        Ok(sid)
    }

    /// Register a page init script (agent-browser `--init-script` borrow): runs
    /// via Page.addScriptToEvaluateOnNewDocument before every FUTURE navigation
    /// (new documents only — already-loaded pages aren't rewritten). Push to the
    /// shared list (replayed in attach_and_init for every new tab) + register on
    /// the active session immediately.
    pub async fn add_init_script(&self, js: &str) -> anyhow::Result<()> {
        self.init_scripts.lock().await.push(js.to_string());
        if let Some(sid) = self.active_session().await {
            let _ = self
                .send_cmd_with(
                    Some(&sid),
                    "Page.addScriptToEvaluateOnNewDocument",
                    json!({"source": js}),
                )
                .await;
        }
        Ok(())
    }

    /// Id of the first registered tab, if any (single-target reuse).
    ///
    /// Falls back to attaching the browser's own first page: a browser that
    /// refuses `Target.createTarget` (guest mode, one window) still HAS a page,
    /// and reporting "no tab" is what made `batch` fail on a browser that
    /// `navigate` handled fine.
    pub async fn existing_tab(&self) -> Option<String> {
        let id = self.tabs.lock().await.keys().next().cloned();
        if id.is_some() {
            return id;
        }
        self.ensure_page_attached().await.ok()?;
        self.tabs.lock().await.keys().next().cloned()
    }

    /// A tab to work in, preferring a fresh one: `(id, reused_existing)`.
    ///
    /// A browser that refuses `Target.createTarget` but still has a live tab (one
    /// window, or a wedged UI thread) has to stay drivable — failing the call
    /// outright is what left the agent hand-rolling PowerShell.
    pub async fn tab_or_existing(&self) -> anyhow::Result<(String, bool)> {
        match self.open_tab("about:blank").await {
            Ok(id) => Ok((id, false)),
            Err(e) => match self.existing_tab().await {
                Some(id) => Ok((id, true)),
                None => Err(e),
            },
        }
    }

    /// Detect single-target mode by probing `Target.createTarget` directly —
    /// bypasses open_tab so it sees the raw CDP behavior. Legacy Lightpanda
    /// builds hold ONE browser context and their 2nd createTarget errors
    /// `TargetAlreadyLoaded` (src/cdp/domains/target.zig); Lightpanda 1.0.7+
    /// accepts the second target and is therefore multi-target. Scratch targets
    /// are closed before returning so the caller starts clean.
    ///
    /// Cached: the answer is a property of the engine binary, so the probe runs
    /// once per connection. A transient error is NOT cached, so a flaky first
    /// call can still be retried — and a successful `open_tab` clears the cache,
    /// so a browser that recovers its ability to make tabs is not stuck serial.
    pub async fn single_target_probe(&self) -> anyhow::Result<bool> {
        if let Some(v) = self.single_target_known() {
            return Ok(v);
        }
        let v = self.single_target_probe_uncached().await?;
        self.single_target
            .store(if v { 2 } else { 1 }, Ordering::Relaxed);
        Ok(v)
    }

    /// Already-known answer, without triggering a probe. Lets batch stats report
    /// `single_target` even when no probe was needed this call.
    pub fn single_target_known(&self) -> Option<bool> {
        match self.single_target.load(Ordering::Relaxed) {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    /// How many tabs the last batch actually obtained, `None` before one ran.
    pub fn batch_tabs(&self) -> Option<usize> {
        match self.batch_tabs.load(Ordering::Relaxed) {
            0 => None,
            n => Some(n),
        }
    }

    /// Recorded by `batch_map`, read by the batch report.
    pub fn set_batch_tabs(&self, n: usize) {
        self.batch_tabs.store(n, Ordering::Relaxed);
    }

    /// What this engine can do, from facts already probed on this connection.
    ///
    /// Reported in `navigate` and batch replies so an agent routes on evidence
    /// instead of assuming every CDP peer behaves like Chrome. `null` means "not
    /// proven on this connection", which is not the same as `false` and must not
    /// be read as a refusal: the probe costs two scratch targets, so it runs on
    /// the batch path rather than on every navigate.
    ///
    /// The only statically-derived claims are Lightpanda's published version
    /// cut-overs. Every other engine capability stays `null`, including
    /// obscura's render/no-render builds and Moli's mock/lazy modes —
    /// `/json/version` does not report those, so a claim would be a guess.
    pub fn caps(&self) -> serde_json::Value {
        let lp = |min: [u64; 3]| lightpanda_cut_over(&self.engine, min);
        json!({
            "transport": BrowserBackend::backend_name(self),
            "parallel_tabs": self.batch_tabs(),
            "single_target": self.single_target_known(),
            "stealth": !self.stealth_disabled(),
            "engine": self.engine.family.as_str(),
            "version": self.engine.version,
            "layout": lp([1, 0, 5]),
            "screenshots": lp([1, 0, 6]),
            // Static cut-over; `parallel_tabs` above is the measured tab count.
            "parallel_tabs_supported": lp([1, 0, 7]),
            "pdf": Value::Null,
            "a11y": Value::Null,
            "trusted_input": Value::Null,
            "geo_emulation": Value::Null,
        })
    }

    async fn single_target_probe_uncached(&self) -> anyhow::Result<bool> {
        let first = self
            .send_cmd_with(None, "Target.createTarget", json!({"url": "about:blank"}))
            .await;
        let (tid, first_err) = match first {
            Ok(r) => (r["targetId"].as_str().unwrap_or("").to_string(), None),
            Err(e) => (String::new(), Some(e)),
        };
        if let Some(e) = first_err {
            // A target already exists (e.g. from a prior navigate) → single-target.
            // Anything else unrecognised is an ERROR, not "multi-target": mapping
            // it to `Ok(false)` claimed concurrency the browser does not have and
            // cached that lie for the life of the connection.
            if one_tab_only(&e.to_string()) {
                return Ok(true);
            }
            return Err(e);
        }
        match self
            .send_cmd_with(None, "Target.createTarget", json!({"url": "about:blank"}))
            .await
        {
            Ok(r2) => {
                if let Some(t2) = r2["targetId"].as_str() {
                    let _ = self
                        .send_cmd_with(None, "Target.closeTarget", json!({"targetId": t2}))
                        .await;
                }
                if !tid.is_empty() {
                    let _ = self
                        .send_cmd_with(None, "Target.closeTarget", json!({"targetId": tid}))
                        .await;
                }
                Ok(false)
            }
            Err(e) => {
                if !tid.is_empty() {
                    let _ = self
                        .send_cmd_with(None, "Target.closeTarget", json!({"targetId": tid}))
                        .await;
                }
                if one_tab_only(&e.to_string()) {
                    Ok(true)
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Open a new tab at `url` (or about:blank when empty), attach, and make it
    /// active. Returns the tab id. A caller that navigates afterwards still gets
    /// the one load it expects; a redirect resolver can pass the URL directly so
    /// Chrome follows it like a clicked link instead of a second navigation.
    /// ponytail: blank tab so the caller's `navigate(url)` is the ONE load — the
    /// old pre-load here made every batch op fetch each URL twice.
    pub async fn open_tab(&self, url: &str) -> anyhow::Result<String> {
        // Hard ceiling HERE, not in every caller: the batch pool asks for
        // `concurrency` tabs and a crawl asks for its worker count, so without
        // this the invariant "tabs never exceed the machine" is only a
        // convention that the next new call path silently breaks. Measured cost
        // is ~56 MB per tab measured, so the budget is
        // memory-derived; `WEBRAIN_MAX_TABS` still overrides.
        let cap = max_tabs();
        let held = self.tabs.lock().await.len();
        if held >= cap {
            anyhow::bail!(
                "tab budget reached ({held}/{cap} tabs); free some tabs, raise \
                 WEBRAIN_MAX_TABS, or lower concurrency"
            );
        }
        let r = match self
            .send_cmd_with(None, "Target.createTarget", json!({"url": url}))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                // Remember a refusal that means "one tab only": the probe cached
                // `multi` a moment ago, and without this the NEXT batch fans out
                // again and fails the same way. A successful create below clears
                // it, so a recovered browser goes back to parallel by itself.
                if one_tab_only(&e.to_string()) {
                    self.single_target.store(2, Ordering::Relaxed);
                }
                return Err(e);
            }
        };
        // It just made a target, so a cached "one tab only" is stale — that is
        // what un-sticks a browser that recovered without reconnecting.
        if self.single_target.load(Ordering::Relaxed) == 2 {
            self.single_target.store(0, Ordering::Relaxed);
        }
        let target_id = r["targetId"]
            .as_str()
            .context("No targetId from createTarget")?
            .to_string();
        let session_id = self.attach_and_init(&target_id).await?;
        let id = self.next_tab_id().await;
        self.register_tab(
            id.clone(),
            Tab {
                target_id,
                session_id: Some(session_id),
                url: url.to_string(),
            },
        )
        .await;
        Ok(id)
    }

    /// Make an existing tab active; its page receives subsequent commands.
    pub async fn activate_tab(&self, id: &str) -> anyhow::Result<()> {
        if !self.tabs.lock().await.contains_key(id) {
            anyhow::bail!("tab '{id}' not found");
        }
        *self.active.lock().await = id.to_string();
        *self.fp.lock().await = None;
        *self.snap.lock().await = None;
        Ok(())
    }

    /// CDP session id for a tab — lets a concurrent task drive its OWN tab via
    /// `send_cmd_with(Some(sid), ...)` instead of racing on the global active tab.
    pub async fn tab_session(&self, id: &str) -> anyhow::Result<String> {
        self.tabs
            .lock()
            .await
            .get(id)
            .and_then(|t| t.session_id.clone())
            .context("tab not found / no session")
    }

    /// Navigate a specific tab (session-scoped, not the global active) and wait
    /// for interactive/complete. Pages load in parallel in the browser across tabs.
    pub async fn navigate_session(&self, sid: &str, url: &str) -> anyhow::Result<()> {
        self.navigate_session_opts(sid, url, &NavOpts::default())
            .await
    }

    /// Same as `navigate_session` but honors `NavOpts` (resource blocking, network
    /// idle, wait_selector). Single shared root — batch and session tools both route
    /// through here so a wait fix covers every caller.
    pub async fn navigate_session_opts(
        &self,
        sid: &str,
        url: &str,
        opts: &NavOpts,
    ) -> anyhow::Result<()> {
        self.apply_blocking(Some(sid), opts).await?;
        self.apply_extra_headers(Some(sid), opts).await?;
        let before_href = self
            .eval_session(sid, "location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let nav = self
            .send_cmd_with_cap(
                Some(sid),
                "Page.navigate",
                json!({"url": url}),
                navigate_cap(opts),
            )
            .await?;
        // ponytail: eval_session omits contextId (default ctx), so no stale ctx here.
        let start = std::time::Instant::now();
        loop {
            let rs: String = self
                .eval_session(sid, "document.readyState")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            let cap = opts.wait_timeout_secs.unwrap_or(20);
            if rs == "interactive" || rs == "complete" || start.elapsed().as_secs() > cap {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        self.wait_for_conditions(Some(sid), opts).await?;
        let mut final_href = self
            .eval_session(sid, "location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        if final_href.is_empty() {
            final_href = url.to_string();
        }
        if let Some(message) = navigation_error(url, &nav, &before_href, &final_href) {
            anyhow::bail!(message);
        }
        crate::engines::guard_url(&final_href)?;
        self.record_tab_url(Some(sid), &final_href).await;
        Ok(())
    }

    /// Send Network.setBlockedURLs, adapting to backend shape: Chrome/obscura
    /// take `urls: [string]`, lightpanda takes `urlPatterns: [{urlPattern, block}]`.
    /// ponytail: try standard first, retry with lightpanda's shape on MissingField.
    async fn set_blocked_urls(&self, sid: Option<&str>, urls: &[&str]) -> anyhow::Result<()> {
        match self
            .send_cmd_with(sid, "Network.setBlockedURLs", json!({ "urls": urls }))
            .await
        {
            Ok(_) => Ok(()),
            Err(e) if e.to_string().contains("MissingField") => {
                let patterns: Vec<Value> = urls
                    .iter()
                    .map(|u| json!({ "urlPattern": u, "block": true }))
                    .collect();
                self.send_cmd_with(
                    sid,
                    "Network.setBlockedURLs",
                    json!({ "urlPatterns": patterns }),
                )
                .await
                .map(|_| ())
            }
            // lightpanda does not implement Network.setBlockedURLs at all
            // (-31998 UnknownMethod); the block list is not required for a
            // working session, so skip it instead of failing the attach.
            Err(e) if e.to_string().contains("UnknownMethod") => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// (Re)apply the network block list; adds resource-type patterns when
    /// `disable_resources` is on and the 3500-domain tracker list when `block_trackers`
    /// is on. Blocks before navigate so requests never start.
    /// ponytail: always re-applies the exact list for these opts. Network.
    /// setBlockedURLs REPLACES the session list, so a previous navigation with
    /// disable_resources/block_trackers would otherwise leave the extended
    /// patterns sticky for every later default navigation — re-applying the
    /// base list when opts are default resets it (one extra round-trip per page).
    async fn apply_blocking(&self, sid: Option<&str>, opts: &NavOpts) -> anyhow::Result<()> {
        let mut urls: Vec<&str> = BLOCKED_URLS.to_vec();
        if opts.disable_resources {
            urls.extend_from_slice(RESOURCE_PATTERNS);
        }
        if opts.block_trackers {
            urls.extend_from_slice(tracker_domains());
        }
        self.set_blocked_urls(sid, &urls).await?;
        Ok(())
    }

    /// Apply the caller's extra request headers for the next navigation.
    ///
    /// Sent for EVERY navigation, even when the list is empty: Chrome keeps the
    /// header set sticky per session, so a previous page's `Referer`/`X-*` would
    /// otherwise leak into every later page on that tab.
    async fn apply_extra_headers(&self, sid: Option<&str>, opts: &NavOpts) -> anyhow::Result<()> {
        let headers = header_map(&opts.extra_headers);
        self.send_cmd_with(
            sid,
            "Network.setExtraHTTPHeaders",
            json!({ "headers": headers }),
        )
        .await?;
        Ok(())
    }

    /// Post-navigate quality waits: network idle + wait_selector(state). Zero-LLM,
    /// pure JS polls via the scoped eval. ponytail: one helper, both paths use it.
    async fn wait_for_conditions(&self, sid: Option<&str>, opts: &NavOpts) -> anyhow::Result<()> {
        // network_idle: resource-entry count stops growing for ~4 consecutive polls.
        if opts.network_idle {
            let mut last: i64 = -1;
            let mut stable = 0u32;
            let start = std::time::Instant::now();
            loop {
                let n: i64 = self
                    .eval_scoped(sid, "performance.getEntriesByType('resource').length")
                    .await?
                    .as_i64()
                    .unwrap_or(last);
                if n == last {
                    stable += 1;
                } else {
                    stable = 0;
                    last = n;
                }
                let cap = opts.wait_timeout_secs.unwrap_or(20);
                if stable >= 4 || start.elapsed().as_secs() > cap {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
        // wait_selector: poll until the element reaches the requested state.
        if let Some(sel) = &opts.wait_selector {
            let state = if opts.wait_selector_state.is_empty() {
                "visible"
            } else {
                &opts.wait_selector_state
            };
            // ANY match, not the first: an SPA often renders a hidden copy
            // (mobile) before the visible one, and `querySelector` returns the
            // hidden one — which stalled the whole `wait_timeout_secs` on pages
            // that were ready in under a second (measured: 159 s → 10 s).
            let js = wait_state_js(sel);
            let start = std::time::Instant::now();
            loop {
                let got: String = self
                    .eval_scoped(sid, &js)
                    .await?
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let done = wait_state_satisfied(&got, state);
                let cap = opts.wait_timeout_secs.unwrap_or(20);
                if done || start.elapsed().as_secs() > cap {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        }
        Ok(())
    }

    /// Wait out a Cloudflare/interactive anti-bot interstitial (the Python
    /// sidecar's poll+reload loop, native): poll title+text for challenge
    /// markers, reload every ~15s to re-kick the proof, cap at `secs`. Returns
    /// true when the challenge cleared. On a normal page returns immediately.
    /// ponytail: marker set is detect_antibot's; challenge layouts that need
    /// HTML markers go there, not here.
    pub async fn wait_out_challenge(&self, secs: u64) -> bool {
        let start = std::time::Instant::now();
        let mut last_reload = std::time::Instant::now();
        loop {
            let title: String = self
                .eval_js("document.title")
                .await
                .map(|v| v.as_str().unwrap_or("").to_string())
                .unwrap_or_default();
            let text: String = self
                .eval_js("document.body ? document.body.innerText || '' : ''")
                .await
                .map(|v| v.as_str().unwrap_or("").to_string())
                .unwrap_or_default();
            if detect_antibot(&title, &text).is_none() {
                return true;
            }
            if start.elapsed().as_secs() >= secs {
                return false;
            }
            // reload every 15s to re-kick the challenge (__cf_chl_rt_tk rotates
            // per reload).
            if last_reload.elapsed().as_secs() >= 15 {
                let _ = self
                    .send_cmd("Page.reload", json!({"ignoreCache": false}))
                    .await;
                last_reload = std::time::Instant::now();
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    }

    /// Generic captcha widget claiming — Turnstile / reCAPTCHA / hCaptcha
    /// (cf-turnstile login form, Google /sorry block page, hCaptcha gates: a
    /// plain page + a checkbox widget, NO "Just a moment" interstitial). Port
    /// of browsemind's `claim_captcha_widget` + `_WIDGET_CLAIM_JS`:
    ///   1. score ALL visible iframes by overlay traits (fixed/sticky, z-index,
    ///      captcha src pattern, size), JS-click the best one
    ///   2. CDP-click its center via Input.dispatchMouseEvent — crosses the
    ///      cross-origin iframe barrier real reCAPTCHA/Turnstile checkboxes
    ///      live behind (a JS el.click() alone can't reach them)
    ///
    /// Then poll until a captcha token populates (`*-response`), or the block
    /// page redirects away (Google /sorry auto-continues on pass). Returns
    /// true when cleared.
    pub async fn wait_turnstile_token(&self, secs: u64) -> bool {
        // browsemind _WIDGET_CLAIM_JS (trimmed): score + click the best captcha
        // iframe, return its center for the cross-origin CDP click.
        const CLAIM_JS: &str = r#"(function() {
  var iframes = document.querySelectorAll('iframe');
  var best = null, bestScore = 0;
  var vw = window.innerWidth, vh = window.innerHeight;
  for (var i = 0; i < iframes.length; i++) {
    var f = iframes[i], r = f.getBoundingClientRect();
    if (r.width < 10 || r.height < 10) continue;
    if (r.top > vh || r.bottom < 0) continue;
    var cs = window.getComputedStyle(f);
    if (cs.display === 'none' || cs.visibility === 'hidden') continue;
    var score = 0;
    var pos = cs.position;
    if (pos === 'fixed') score += 30; else if (pos === 'sticky') score += 20;
    var zi = parseInt(cs.zIndex) || 0;
    if (zi >= 100) score += 20; else if (zi >= 10) score += 10;
    if (r.width >= 60 && r.width <= 500 && r.height >= 60 && r.height <= 600) score += 25;
    if (r.width > vw * 0.8 && r.height > vh * 0.8) score -= 20;
    var src = (f.src || '').toLowerCase();
    if (src.indexOf('google.com/recaptcha') >= 0) score += 10;
    if (src.indexOf('challenges.cloudflare.com') >= 0) score += 10;
    if (src.indexOf('hcaptcha.com') >= 0) score += 10;
    if (f.getAttribute('role') === 'presentation') score += 5;
    if (score > bestScore) { bestScore = score; best = f; }
  }
  if (best) {
    try { best.click(); } catch (e) {}
    var br = best.getBoundingClientRect();
    // reCAPTCHA v2/enterprise anchor (304x78): the checkbox is a 28px box at
    // the TOP-LEFT of the iframe (~27,37 from its origin), NOT the center —
    // center-clicking the anchor hits the "I'm not a robot" text and does
    // nothing. Verified live: checkbox center sits at iframe-left+27,
    // iframe-top+37. Turnstile/hCaptcha widgets keep the center click.
    var src = (best.src || '').toLowerCase();
    var isRecaptchaAnchor = src.indexOf('google.com/recaptcha') >= 0 && br.height >= 70 && br.height <= 90;
    var ox = isRecaptchaAnchor ? 27 : br.width / 2;
    var oy = isRecaptchaAnchor ? 37 : br.height / 2;
    return {claimed: true, cx: Math.round(br.left + ox), cy: Math.round(br.top + oy)};
  }
  return {claimed: false};
})()"#;
        let start = std::time::Instant::now();
        let mut claimed = false;
        loop {
            // Any captcha token set => cleared (Turnstile / reCAPTCHA / hCaptcha
            // all write a hidden `*-response` textarea on pass).
            let val: String = self
                .eval_js(
                    r#"(function(){ var t = document.querySelector('textarea[name="cf-turnstile-response"], textarea[name="g-recaptcha-response"], textarea[name="h-captcha-response"]'); return (t && t.value) || ''; })()"#,
                )
                .await
                .map(|v| v.as_str().unwrap_or("").to_string())
                .unwrap_or_default();
            if !val.is_empty() {
                return true;
            }
            // Google /sorry style: the block page auto-redirects on pass — the
            // widget (and the block copy) vanish from the DOM. An unsolved
            // widget is NOT a cleared block, which is the old bug.
            let probe: Value = self
                .eval_js(
                    r#"(function(){ return {href: location.href, body: (document.body ? document.body.innerText : ''), widget: !!document.querySelector('#cf-turnstile, .cf-turnstile, [name="cf-turnstile-response"], [name="g-recaptcha-response"], [name="h-captcha-response"], .g-recaptcha, .h-captcha, iframe[src*="recaptcha"], iframe[src*="hcaptcha"]')}; })()"#,
                )
                .await
                .unwrap_or(Value::Null);
            let left_block = left_captcha_block(
                probe["href"].as_str().unwrap_or(""),
                probe["body"].as_str().unwrap_or(""),
                probe["widget"].as_bool().unwrap_or(false),
            );
            if left_block && start.elapsed().as_secs() > 2 {
                return true;
            }
            // Not claimed yet: run the widget-claim (JS click + CDP center click).
            if !claimed && start.elapsed().as_secs() < 4 {
                let res: Value = self.eval_js(CLAIM_JS).await.unwrap_or(Value::Null);
                if let Some(obj) = res.as_object() {
                    if obj.get("claimed").and_then(|v| v.as_bool()) == Some(true) {
                        let cx = obj.get("cx").and_then(|v| v.as_i64()).unwrap_or(0);
                        let cy = obj.get("cy").and_then(|v| v.as_i64()).unwrap_or(0);
                        // CDP Input.dispatchMouseEvent — trusted, crosses
                        // cross-origin iframe (real checkbox behind it).
                        let _ = self.click_coords(cx, cy).await;
                        claimed = true;
                    }
                }
                // Fallback nudge: click the widget container div too (some
                // Turnstile builds render the checkbox in-page, not iframe).
                let _ = self
                    .eval_js(
                        r#"(function(){ const w = document.querySelector('#cf-turnstile, .cf-turnstile'); if (w) { w.click(); return true; } return false; })()"#,
                    )
                    .await;
            }
            if start.elapsed().as_secs() >= secs {
                return false;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    }

    /// Evaluate in a session (if any) else the active page — shared by wait helpers.
    async fn eval_scoped(&self, sid: Option<&str>, expr: &str) -> anyhow::Result<Value> {
        match sid {
            Some(s) => self.eval_session(s, expr).await,
            None => self.eval_js(expr).await,
        }
    }

    /// Evaluate JS in a specific tab, scoped to its session (safe for concurrent tabs).
    pub async fn eval_session(&self, sid: &str, expr: &str) -> anyhow::Result<Value> {
        let result = match self
            .send_cmd_with(
                Some(sid),
                "Runtime.evaluate",
                json!({"expression": expr, "returnByValue": true, "awaitPromise": true}),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                // A crashed/closed target leaves a dead map entry that every later
                // call fails on. Drop it so `list_tabs` is honest and the tab
                // budget does not count a target that no longer exists.
                let msg = e.to_string();
                if msg.contains("Session with given id not found")
                    || msg.contains("Target closed")
                    || msg.contains("No target with given id")
                {
                    self.tabs
                        .lock()
                        .await
                        .retain(|_, t| t.session_id.as_deref() != Some(sid));
                }
                return Err(e);
            }
        };
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    /// Full-page screenshot of a specific tab (session-scoped).
    pub async fn screenshot_session(&self, sid: &str, full_page: bool) -> anyhow::Result<Vec<u8>> {
        let result = self
            .send_cmd_with(
                Some(sid),
                "Page.captureScreenshot",
                // ponytail: captureBeyondViewport is the real CDP param; the old
                // "fullPage" was a Playwright abstraction CDP silently ignored.
                json!({"format": "png", "captureBeyondViewport": full_page}),
            )
            .await?;
        let b64 = result["data"].as_str().context("No screenshot data")?;
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .context("Failed to decode screenshot base64")
    }

    /// Ask the endpoint to close itself (`Browser.close`). Used by the
    /// conformance probe's persistence check: a graceful exit flushes cookies
    /// and localStorage, which a SIGKILL may not.
    pub async fn close_browser(&self) -> anyhow::Result<()> {
        self.send_cmd_with(None, "Browser.close", json!({}))
            .await
            .map(|_| ())
    }

    /// Route this browser's downloads into `dir`. Tries the browser-level
    /// command first (Chromium 111+), then the page-level one older engines
    /// implement. An engine that supports neither returns Err; callers report
    /// that as a capability gap, not a failure.
    pub async fn set_download_behavior(&self, dir: &str) -> anyhow::Result<()> {
        let browser_level = self
            .send_cmd_with(
                None,
                "Browser.setDownloadBehavior",
                json!({"behavior": "allow", "downloadPath": dir, "eventsEnabled": false}),
            )
            .await;
        if browser_level.is_ok() {
            return Ok(());
        }
        self.send_cmd(
            "Page.setDownloadBehavior",
            json!({"behavior": "allow", "downloadPath": dir}),
        )
        .await
        .map(|_| ())
    }

    /// Close a tab by id.
    pub async fn close_tab(&self, id: &str) -> anyhow::Result<()> {
        let target_id = self.tabs.lock().await.get(id).map(|t| t.target_id.clone());
        if let Some(tid) = target_id {
            let _ = self
                .send_cmd_with(None, "Target.closeTarget", json!({"targetId": tid}))
                .await;
        }
        // Lock active → tabs (same order as register_tab/active_session) and
        // hold BOTH for the remove + next-active reassignment in one scope — a
        // concurrent close_tab/register_tab must not interleave and leave
        // `active` pointing at a closed tab.
        {
            let mut active = self.active.lock().await;
            let mut tabs = self.tabs.lock().await;
            tabs.remove(id);
            if *active == id {
                *active = tabs.keys().next().cloned().unwrap_or_default();
            }
        }
        *self.fp.lock().await = None;
        *self.snap.lock().await = None;
        Ok(())
    }

    /// List open tabs: [{id, url, active}].
    pub async fn list_tabs(&self) -> anyhow::Result<Value> {
        let active = self.active.lock().await.clone();
        let cached: Vec<(String, String, String)> = {
            let tabs = self.tabs.lock().await;
            tabs.iter()
                .map(|(id, t)| (id.clone(), t.target_id.clone(), t.url.clone()))
                .collect()
        };
        // `Target.getTargets` is the live truth. The cached url is written only by
        // `navigate`, so a click / in-page route change / redirect left it stale
        // and the tab list disagreed with `location.href`.
        let live: std::collections::HashMap<String, String> = self
            .send_cmd_with(None, "Target.getTargets", json!({}))
            .await
            .ok()
            .and_then(|v| v.get("targetInfos").and_then(|a| a.as_array()).cloned())
            .map(|infos| {
                infos
                    .iter()
                    .filter_map(|i| {
                        Some((
                            i.get("targetId")?.as_str()?.to_string(),
                            i.get("url")?.as_str()?.to_string(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let out: Vec<Value> = cached
            .into_iter()
            .map(|(id, target_id, url)| {
                let live_url = live.get(&target_id).cloned().unwrap_or(url);
                json!({"id": id, "url": live_url, "active": id == active})
            })
            .collect();
        Ok(json!(out))
    }

    /// Capture media-ish URLs seen on the network. With `url`, navigates first and
    /// captures the whole load (the antenna player's JS-loaded .m3u8/.mp4 appear
    /// here even though they're invisible to the performance buffer). Without it,
    /// just captures the tail of the current page's traffic for `wait_ms`.
    /// ponytail: Network.requestWillBeSent buffered by the shared WS reader, so
    /// the dwell below is a plain sleep instead of faked eval traffic.
    pub async fn capture_media(&self, url: Option<&str>, wait_ms: u64) -> anyhow::Result<Value> {
        let entries = self.capture_network(url, wait_ms).await?;
        // Media discovery is a one-shot scan: release the arm so a long session
        // does not keep appending to a buffer nobody will read.
        *self.net_capture.lock().await = None;
        let sid = self.active_session().await;
        let _ = self
            .send_cmd_with(sid.as_deref(), "Network.disable", json!({}))
            .await;
        let urls: Vec<String> = entries.into_iter().map(|e| e.url).collect();

        let ext = |u: &str| {
            let low = u.to_lowercase();
            // media + browsemind _DOWNLOAD_EXTENSIONS (docs/archives) so
            // webrain_media can feed download_many for "download any file".
            [
                ".m3u8", ".mpd", ".mp4", ".webm", ".mov", ".m4a", ".mp3", ".wav", ".pdf", ".zip",
                ".gz", ".tar", ".7z", ".rar", ".csv", ".doc", ".docx", ".xls", ".xlsx", ".ppt",
                ".pptx",
            ]
            .iter()
            .any(|e| low.contains(e))
        };
        let hint = |u: &str| {
            let low = u.to_lowercase();
            [
                "player", "video", "media", "manifest", "stream", "videos/", "/api/", ".json",
            ]
            .iter()
            .any(|k| low.contains(k))
        };
        let mut seen = std::collections::HashSet::new();
        let mut media: Vec<String> = Vec::new();
        for u in urls {
            if (ext(&u) || hint(&u)) && seen.insert(u.clone()) {
                media.push(u);
                if media.len() >= 100 {
                    break;
                }
            }
        }
        Ok(json!({"total": seen.len(), "media": media}))
    }

    /// Arm CDP Network capture for the active tab, optionally navigating first,
    /// and return every request seen. Shared by `capture_media` (filters this for
    /// playable URLs) and `webrain_network` (wants the log itself). Leaves
    /// `Network` enabled so response bodies stay reachable afterwards.
    async fn capture_network(
        &self,
        url: Option<&str>,
        wait_ms: u64,
    ) -> anyhow::Result<Vec<NetEntry>> {
        self.ensure_page_attached().await?;
        let sid = self.active_session().await;
        self.send_cmd_with(sid.as_deref(), "Network.enable", json!({}))
            .await?;
        // Arm for THIS page session ("" would mean browser-level events only).
        *self.net_capture.lock().await = Some(sid.clone().unwrap_or_default());
        self.net_log.lock().await.clear();

        let start = std::time::Instant::now();
        if let Some(u) = url.filter(|u| !u.is_empty()) {
            let _ = self.navigate(u).await;
        }
        // Dwell so late XHR/fetch (the SPA's real data) arrives; the reader
        // buffers it.
        let waited = start.elapsed().as_millis() as u64;
        if wait_ms > waited {
            tokio::time::sleep(std::time::Duration::from_millis(wait_ms - waited)).await;
        }

        // The arm STAYS set: the interesting requests are often the ones a click
        // causes after load, so `log` then interact then `requests` must all see
        // the same buffer. Bounded by NET_LOG_CAP, cleared by the next log/clear.
        // clone(), not take(): `op=requests` re-reads this buffer and
        // `network_body` labels its reply from it.
        Ok(self.net_log.lock().await.clone())
    }

    /// The page's own request log: what the app fetched, not what it painted.
    pub async fn network_log(&self, url: Option<&str>, wait_ms: u64) -> anyhow::Result<Vec<Value>> {
        let entries = self.capture_network(url, wait_ms).await?;
        Ok(entries.iter().map(NetEntry::to_json).collect())
    }

    /// Entries from the last capture, without re-arming (no new traffic is
    /// recorded while disarmed, so this is a read of what already happened).
    pub async fn network_entries(&self) -> Vec<Value> {
        self.net_log
            .lock()
            .await
            .iter()
            .map(NetEntry::to_json)
            .collect()
    }

    pub async fn network_clear(&self) {
        self.net_log.lock().await.clear();
    }

    /// HAR 1.2 of the last capture, for a tool that speaks HAR (DevTools import,
    /// a proxy replay, a test fixture). Built from the same rows `op=requests`
    /// returns, so the two can never tell different stories.
    ///
    /// What Chrome would need for a fuller log is not read here: request/response
    /// **headers** and cookies are events we do not subscribe to, so they are the
    /// HAR "unknown" value (`[]` with `headersSize: -1`) rather than invented, and
    /// `timings` carries only what was measured (`wait` = the request's duration;
    /// send/receive are 0 because the split is not in these events).
    pub async fn network_har(&self) -> Value {
        let entries = self.net_log.lock().await.clone();
        har_from_entries(&entries)
    }

    /// One response body by requestId. `Network.getResponseBody` only answers
    /// while the renderer still holds that body: measured, it returns "No data
    /// found for resource with given identifier" for an entry whose `bytes` is 0
    /// (served from cache, or the body already released). Every request that did
    /// transfer data inside the capture window reads back fine.
    pub async fn network_body(&self, id: &str) -> anyhow::Result<Value> {
        let sid = self.active_session().await;
        let r = self
            .send_cmd_with(
                sid.as_deref(),
                "Network.getResponseBody",
                json!({"requestId": id}),
            )
            .await?;
        let b64 = r
            .get("base64Encoded")
            .and_then(|x| x.as_bool())
            .unwrap_or(false);
        let raw = r.get("body").and_then(|x| x.as_str()).unwrap_or("");
        let text = if b64 {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(raw)
                .unwrap_or_default();
            String::from_utf8_lossy(&bytes).to_string()
        } else {
            raw.to_string()
        };
        let truncated = text.chars().count() > NET_BODY_CAP;
        let text: String = if truncated {
            text.chars().take(NET_BODY_CAP).collect()
        } else {
            text
        };
        let entry = self
            .net_log
            .lock()
            .await
            .iter()
            .find(|e| e.id == id)
            .map(NetEntry::to_json);
        Ok(json!({
            "id": id, "base64": b64, "chars": text.chars().count(),
            "truncated": truncated, "entry": entry, "text": text,
        }))
    }
}

/// Inherent navigate honoring `NavOpts` (single shared root with the session
/// path for wait logic). Defaults = trait `navigate` behavior. Kept OUT of the
/// trait impl so callers can pass options without changing the trait contract.
impl CdpBackend {
    /// Navigate the active page with request-quality options.
    pub async fn navigate_opts(&self, url: &str, opts: &NavOpts) -> anyhow::Result<PageState> {
        // Shared guard, same one the HTTP and download paths use: link-local and
        // non-web schemes are refused before any target sees them.
        crate::engines::guard_url(url)?;
        self.ensure_page_attached().await?;
        // Real navigation invalidates any cached snapshot/D1 fingerprint.
        *self.snap.lock().await = None;
        *self.fp.lock().await = None;

        self.apply_blocking(self.active_session().await.as_deref(), opts)
            .await?;
        self.apply_extra_headers(self.active_session().await.as_deref(), opts)
            .await?;
        // Identity of the document we are leaving: a navigation that does not
        // commit leaves it in place, and that must not be reported as success.
        let before_href = self
            .eval_js("location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let nav = self
            .send_cmd_cap("Page.navigate", json!({"url": url}), navigate_cap(opts))
            .await?;

        // Queen Reader wait: poll until DOMContentLoaded (interactive), fall back to
        // full load when the page is still sparse (<500 chars). Faster than a fixed
        // sleep; absorbed the old read_fast/webrain_read (one wait strategy, one tool).
        let cap = opts.wait_timeout_secs.unwrap_or(4);
        let start = std::time::Instant::now();
        loop {
            let rs: String = self
                .eval_js("document.readyState")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            if rs == "interactive" || rs == "complete" || start.elapsed().as_secs() > cap {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let mut text: String = self
            .eval_js("document.body ? document.body.innerText || '' : ''")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        if text.chars().count() < 500 {
            let cap2 = opts.wait_timeout_secs.unwrap_or(6);
            let start2 = std::time::Instant::now();
            loop {
                let rs: String = self
                    .eval_js("document.readyState")
                    .await?
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                if rs == "complete" || start2.elapsed().as_secs() > cap2 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            text = self
                .eval_js("document.body ? document.body.innerText || '' : ''")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
        }

        // network_idle + wait_selector (shared with the session path).
        self.wait_for_conditions(None, opts).await?;

        // What actually committed: redirects change location.href, and a
        // failed/aborted navigation leaves the previous document in place.
        let mut final_href = self
            .eval_js("location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        if final_href.is_empty() {
            final_href = url.to_string();
        }
        if let Some(message) = navigation_error(url, &nav, &before_href, &final_href) {
            anyhow::bail!(message);
        }
        // A redirect can reach a link-local/metadata target after the initial
        // guard passed; refuse it before any of that page's content is returned.
        crate::engines::guard_url(&final_href)?;
        self.record_tab_url(None, &final_href).await;

        // css_selector narrowing: return only that element's innerText (token saver).
        if let Some(sel) = &opts.css_selector {
            text = self
                .eval_js(&format!(
                    r#"(() => {{ const el = document.querySelector({sel:?}); return el ? el.innerText || '' : ''; }})()"#,
                    sel = sel
                ))
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
        }

        // Extract page state via JS
        let title: String = self
            .eval_js("document.title")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();

        // Get interactive elements
        let elements_val = self.eval_js(ELEMENTS_JS).await?;
        // An empty `elements` from a failed eval (Null / wrong shape) must not
        // mislabel a healthy page as a bot-limited "crippled" shell.
        let elements_ok = elements_val.is_array();
        let elements: Vec<InteractiveElement> =
            serde_json::from_value(elements_val).unwrap_or_default();

        // Markup-only vendor signals (challenge form, Turnstile/reCAPTCHA/hCaptcha
        // widget, PX/DataDome/Imperva iframe) never reach innerText, so the text
        // classifier alone missed everything that is not Cloudflare's interstitial.
        let antibot_signals: Vec<String> = self
            .eval_js(crate::browser::ANTIBOT_JS)
            .await
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let challenge =
            crate::browser::detect_antibot_with_signals(&title, &text, &antibot_signals);
        let links: Vec<String> =
            serde_json::from_value(self.eval_js(LINKS_JS).await?).unwrap_or_default();
        let crippled = elements_ok && detect_crippled(&challenge, &elements);
        let chrome_error = detect_chrome_error(&title, &text);
        Ok(PageState {
            // The committed document, not the request: a redirect must be visible
            // to the caller, and a no-commit navigation already errored above.
            url: final_href,
            title,
            text: text.chars().take(PAGE_TEXT_CAP).collect(),
            elements,
            links,
            challenge,
            crippled,
            chrome_error,
        })
    }
}

// ── Trusted-input helpers (browsemind cdp_session_* borrow) ──────────────
// CDP Input.* produces isTrusted=true events React/Polymer/shadow-DOM respect,
// unlike JS el.click()/.value= (synthetic, often swallowed). JS fallback keeps
// engines without Input.* support (lightpanda) working.

/// Refuse a click whose anchor points at a link-local/metadata target. The
/// initial navigate is guarded, but a page's own `<a href>` is not — that is the
/// SSRF path a click opens. Only the static href is checked: a JS-driven
/// `location=` cannot be known before it runs, which is why the post-navigation
/// guard also runs.
async fn guard_click_href(
    b: &CdpBackend,
    css: Option<&str>,
    index: Option<usize>,
) -> anyhow::Result<()> {
    let expr = if let Some(sel) = css {
        format!(
            r#"(() => {{ const el = document.querySelector({sel:?}); const a = el && el.closest('a[href]'); return a ? a.href : ''; }})()"#
        )
    } else if let Some(i) = index {
        format!(
            r#"(() => {{ const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{i}]; const a = el && el.closest('a[href]'); return a ? a.href : ''; }})()"#
        )
    } else {
        return Ok(());
    };
    if let Ok(v) = b.eval_js(&expr).await
        && let Some(href) = v.as_str().filter(|h| !h.is_empty())
    {
        crate::engines::guard_url(href)?;
    }
    Ok(())
}

/// Scroll into view + viewport-center of element `index`. CDP Input uses
/// VIEWPORT coords — do NOT add scrollX/scrollY. None when missing/invisible.
async fn element_center(b: &CdpBackend, index: usize) -> anyhow::Result<Option<(i64, i64)>> {
    let js = format!(
        r#"(function() {{
            const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
            if (!el) return null;
            el.scrollIntoView({{ block: 'center', behavior: 'instant' }});
            const r = el.getBoundingClientRect();
            if (r.width === 0 || r.height === 0) return null;
            return [Math.round(r.left + r.width / 2), Math.round(r.top + r.height / 2)];
        }})()"#
    );
    let v = b.eval_js(&js).await?;
    Ok(v.as_array()
        .and_then(|a| Some((a.first()?.as_i64()?, a.get(1)?.as_i64()?))))
}

/// True when `elementFromPoint(x,y)` resolves to the element at `index` (or a
/// descendant). Coordinate-less engines (obscura: no layout → elementFromPoint
/// is null) return false so callers fall back to element-based JS activation.
async fn click_landed(b: &CdpBackend, x: i64, y: i64, index: usize) -> anyhow::Result<bool> {
    let js = format!(
        r#"(function() {{
            const els = document.querySelectorAll('a, button, input, select, textarea, [role="button"]');
            const el = els[{index}];
            if (!el) return false;
            const hit = document.elementFromPoint({x}, {y});
            if (!hit) return false;
            return el === hit || el.contains(hit);
        }})()"#
    );
    let v = b.eval_js(&js).await?;
    Ok(v.as_bool().unwrap_or(false))
}

/// Focus + clear an input/textarea/contenteditable by index.
async fn focus_clear(b: &CdpBackend, index: usize) -> anyhow::Result<()> {
    let js = format!(
        r#"(function() {{
            const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
            if (!el) return false;
            if (!/input|textarea|select/i.test(el.tagName) && !el.isContentEditable) return false;
            el.focus();
            if ('value' in el) el.value = '';
            return true;
        }})()"#
    );
    let v = b.eval_js(&js).await?;
    if v.as_bool().unwrap_or(false) {
        Ok(())
    } else {
        anyhow::bail!("element {index} is not an input")
    }
}

/// One `Page.captureScreenshot`. `quality` is only meaningful for the lossy
/// encodings — Chrome rejects it on png.
async fn capture_image(
    b: &CdpBackend,
    full_page: bool,
    fmt: &str,
    quality: u8,
) -> anyhow::Result<Vec<u8>> {
    b.ensure_page_attached().await?;
    let mut params = json!({"format": fmt, "captureBeyondViewport": full_page});
    if fmt != "png" {
        params["quality"] = json!(quality.clamp(1, 100));
    }
    let result = b.send_cmd("Page.captureScreenshot", params).await?;
    let b64 = result["data"].as_str().context("No screenshot data")?;
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .context("Failed to decode screenshot base64")
}

/// PNG → AVIF via rav1e. The only screenshot format that pays a second pass,
/// because CDP has no AVIF encoder.
fn encode_avif(png: &[u8], quality: u8) -> anyhow::Result<Vec<u8>> {
    let rgba = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .context("avif: decode png")?
        .to_rgba8();
    let (w, h) = rgba.dimensions();
    // ravif wants &[rgb::RGBA8], not &[u8] — one copy of the frame.
    let px: Vec<ravif::RGBA8> = rgba
        .pixels()
        .map(|p| ravif::RGBA8::new(p[0], p[1], p[2], p[3]))
        .collect();
    // speed 6 is the middle of 0..=10: AVIF at higher effort costs seconds per
    // frame for a few KB on a screen capture.
    let encoded = ravif::Encoder::new()
        .with_quality(quality.clamp(1, 100) as f32)
        .with_speed(6)
        .encode_rgba(ravif::Img::new(&px, w as usize, h as usize))
        .map_err(|e| anyhow::anyhow!("avif encode: {e}"))?;
    Ok(encoded.avif_file)
}

/// Trusted click at viewport coords via CDP Input.dispatchMouseEvent
/// (mousePressed + mouseReleased). Goes through the real browser input
/// pipeline → isTrusted=true, crosses shadow-DOM + cross-origin iframe
/// boundaries (reCAPTCHA). NO JS click here — CDP already fires the click, so
/// adding el.click() would double-fire. Engines without Input.* (lightpanda)
/// return Err; callers fall back to element-based el.click().
async fn dispatch_click(b: &CdpBackend, x: i64, y: i64) -> anyhow::Result<()> {
    // Move the pointer to (x,y) FIRST. reCAPTCHA v2/enterprise (and most
    // modern widgets) track hover/move state: a mousePressed+mouseReleased
    // with no prior pointer position is treated as synthetic and silently
    // ignored even though isTrusted=true. Playwright/browsemind both send a
    // mouseMoved before the click for exactly this reason — verified live:
    // without it the recaptcha-demo checkbox never registers, with it the
    // click lands and advances to the image puzzle.
    let moved = b.send_cmd(
        "Input.dispatchMouseEvent",
        json!({"type": "mouseMoved", "x": x, "y": y}),
    );
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), moved).await;
    // Bound the ack wait (agent-browser `dispatch_mouse_or_dialog` borrow): a
    // synchronous alert()/confirm() in the click handler pauses the renderer,
    // so the CDP input ack never arrives — without a timeout the click call
    // AND every later eval hang forever. On timeout the click usually landed
    // and a dialog is pending: return Ok and let webrain_dialog resolve it.
    let press = b.send_cmd(
        "Input.dispatchMouseEvent",
        json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1, "buttons": 1}),
    );
    match tokio::time::timeout(std::time::Duration::from_secs(2), press).await {
        Ok(inner) => inner.map(|_| ())?, // engine without Input.* → Err → JS fallback
        Err(_) => return Ok(()),         // renderer paused on a dialog — treat as dispatched
    }
    let release = b.send_cmd(
        "Input.dispatchMouseEvent",
        json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1, "buttons": 0}),
    );
    match tokio::time::timeout(std::time::Duration::from_secs(2), release).await {
        Ok(inner) => inner.map(|_| ()), // engine error → caller JS fallback
        Err(_) => Ok(()),               // dialog pending — treated as dispatched
    }
}

/// Stable backend-node click center (browsemind cdp_session_click_backend).
/// Element at `index` → backend node → `DOM.getContentQuads` → first-quad
/// center. `backend_node_id` survives incremental DOM mutations that stale
/// getBoundingClientRect coords don't, so the click lands even after the page
/// shifted. Chrome/Chromium (incl. Playwright chromium on Linux) implement it;
/// obscura/lightpanda lack layout/quads → None and the caller falls back to
/// the viewport-coord path.
async fn backend_click_center(b: &CdpBackend, index: usize) -> Option<(i64, i64)> {
    // Reuse webrain's own per-element CSS selector (ELEMENTS_JS) — the same one
    // navigate/snapshot indices map to.
    let elements: Value = b.eval_js(ELEMENTS_JS).await.ok()?;
    let selector = elements.as_array()?.get(index)?.get("selector")?.as_str()?;
    if selector.is_empty() {
        return None;
    }
    // Resolve the selector to a backend node (stable across DOM mutations).
    let node_id = resolve_css_node(b, selector).await?;
    // nodeId → layout quads.
    let quads = b
        .send_cmd("DOM.getContentQuads", json!({"nodeId": node_id}))
        .await
        .ok()?;
    let first = quads["quads"].as_array()?.first()?;
    // Quad = 8 numbers (x0,y0,x1,y1,x2,y2,x3,y3); center of the first quad.
    let xs: Vec<f64> = (0..4)
        .filter_map(|i| first.get(i * 2).and_then(|v| v.as_f64()))
        .collect();
    let ys: Vec<f64> = (0..4)
        .filter_map(|i| first.get(i * 2 + 1).and_then(|v| v.as_f64()))
        .collect();
    if xs.len() != 4 || ys.len() != 4 {
        return None;
    }
    let cx = ((xs[0] + xs[1] + xs[2] + xs[3]) / 4.0).round() as i64;
    let cy = ((ys[0] + ys[1] + ys[2] + ys[3]) / 4.0).round() as i64;
    if cx <= 0 || cy <= 0 {
        return None;
    }
    Some((cx, cy))
}

/// Dispatch a trusted click at (x,y) IF it lands on the element at `index`.
/// True when the trusted CDP click was actually dispatched (landed + engine
/// accepted Input.dispatchMouseEvent).
async fn try_click_at(b: &CdpBackend, x: i64, y: i64, index: usize) -> bool {
    click_landed(b, x, y, index).await.unwrap_or(false) && dispatch_click(b, x, y).await.is_ok()
}

/// Resolve element `index` (ELEMENTS_JS selector) to a CDP DOM nodeId. Needed by
/// upload (`DOM.setFileInputFiles` wants a node). None when missing/unresolvable.
async fn resolve_node_id(b: &CdpBackend, index: usize) -> Option<i64> {
    let elements: Value = b.eval_js(ELEMENTS_JS).await.ok()?;
    let selector = elements.as_array()?.get(index)?.get("selector")?.as_str()?;
    if selector.is_empty() {
        return None;
    }
    resolve_css_node(b, selector).await
}

/// Real-keystroke helpers for type_text_delayed: map a char to its
/// Input.dispatchKeyEvent `code` (KeyA / Digit1 / Space ...) and Windows VK.
fn char_key_code(c: char) -> String {
    match c {
        'a'..='z' => format!("Key{}", c.to_ascii_uppercase()),
        'A'..='Z' => format!("Key{}", c),
        '0'..='9' => format!("Digit{}", c),
        ' ' => "Space".to_string(),
        '-' => "Minus".to_string(),
        '=' => "Equal".to_string(),
        '[' => "BracketLeft".to_string(),
        ']' => "BracketRight".to_string(),
        '\\' => "Backslash".to_string(),
        ';' => "Semicolon".to_string(),
        '\'' => "Quote".to_string(),
        ',' => "Comma".to_string(),
        '.' => "Period".to_string(),
        '/' => "Slash".to_string(),
        '`' => "Backquote".to_string(),
        _ => String::new(),
    }
}
fn char_vk(c: char) -> i64 {
    match c {
        ' ' => 32,
        '0'..='9' => c as i64,
        'a'..='z' | 'A'..='Z' => c.to_ascii_uppercase() as i64,
        '-' => 189,
        '=' => 187,
        '[' => 219,
        ']' => 221,
        '\\' => 220,
        ';' => 186,
        '\'' => 222,
        ',' => 188,
        '.' => 190,
        '/' => 191,
        '`' => 192,
        _ => 0,
    }
}

// ── agent-browser borrows: select / hover / check / dialog / wait / upload ──
impl CdpBackend {
    /// Select a `<select>` option by value OR visible text (agent-browser
    /// `select_option` borrow). No-match is an ERROR listing available options
    /// so the LLM self-corrects instead of silently staying wrong.
    pub async fn select_option(&self, index: usize, value: &str) -> anyhow::Result<Value> {
        self.ensure_page_attached().await?;
        let js = format!(
            r#"(function() {{
                const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                if (!el) return {{ error: 'no element at index {index}' }};
                if (el.tagName.toLowerCase() !== 'select') return {{ error: 'element {index} is not a <select>' }};
                const options = Array.from(el.options);
                const want = {value:?};
                let matched = 0;
                for (const opt of options) {{
                    opt.selected = opt.value === want || opt.textContent.trim() === want;
                    if (opt.selected) matched += 1;
                }}
                if (matched === 0) {{
                    const avail = options.map(o => o.value + ' ("' + o.textContent.trim() + '")').join(', ');
                    return {{ error: 'No option matched ' + JSON.stringify(want) + '. Available options: ' + avail }};
                }}
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                return {{ matched: matched }};
            }})()"#,
            value = value
        );
        let v = self.eval_js(&js).await?;
        if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
            anyhow::bail!("{e}");
        }
        Ok(v)
    }

    /// Trusted hover (agent-browser `hover` borrow): Input.dispatchMouseEvent
    /// mouseMoved to the element's center — triggers CSS :hover / JS
    /// mouseenter / hover-reveal content. JS fallback for engines w/o Input.*.
    pub async fn hover(&self, index: usize) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        if let Some((x, y)) = element_center(self, index).await? {
            if self
                .send_cmd(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x, "y": y}),
                )
                .await
                .is_ok()
            {
                return Ok(());
            }
        }
        let js = format!(
            r#"(function() {{
                const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                if (!el) return 'not found';
                for (const t of ['mouseover', 'mouseenter', 'mousemove']) el.dispatchEvent(new MouseEvent(t, {{ bubbles: true }}));
                return 'hovered';
            }})()"#
        );
        // A stale element list must surface as an error, not a silent no-op.
        let marker = self.eval_js(&js).await?.as_str().unwrap_or("").to_string();
        if marker != "hovered" {
            anyhow::bail!(
                "hover: element {index} {marker} — stale element list? re-navigate/snapshot"
            );
        }
        Ok(())
    }

    /// Checked state by index (agent-browser `is_element_checked` borrow):
    /// native .checked → aria-checked → label retarget → nested input.
    pub async fn is_checked(&self, index: usize) -> anyhow::Result<bool> {
        self.ensure_page_attached().await?;
        let js = format!(
            r#"(function() {{
                const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                if (!el) return false;
                const tag = el.tagName.toUpperCase();
                if (tag === 'INPUT' && (el.type === 'checkbox' || el.type === 'radio')) return !!el.checked;
                const role = el.getAttribute && el.getAttribute('role');
                if (role && ['checkbox','radio','switch','menuitemcheckbox','menuitemradio','option','treeitem'].indexOf(role) !== -1) return el.getAttribute('aria-checked') === 'true';
                const label = tag === 'LABEL' ? el : (el.closest ? el.closest('label') : null);
                if (label && label.control && (label.control.type === 'checkbox' || label.control.type === 'radio')) return !!label.control.checked;
                const nested = el.querySelector && el.querySelector('input[type="checkbox"], input[type="radio"]');
                return nested ? !!nested.checked : false;
            }})()"#
        );
        Ok(self.eval_js(&js).await?.as_bool().unwrap_or(false))
    }

    /// Drive a checkbox/radio to `want` by index (agent-browser `check`/
    /// `uncheck` borrow). CDP click first; on state mismatch, JS retargets
    /// (native input → label.control → nested input) and clicks that. Returns
    /// the ACTUAL post-click state so the LLM can verify.
    pub async fn set_checked(&self, index: usize, want: bool) -> anyhow::Result<bool> {
        self.click(index).await?;
        let mut state = self.is_checked(index).await.unwrap_or(false);
        if state != want {
            let js = format!(
                r#"(function() {{
                    const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                    if (!el) return false;
                    const tag = el.tagName.toUpperCase();
                    let target = null;
                    if (tag === 'INPUT' && (el.type === 'checkbox' || el.type === 'radio')) target = el;
                    else {{
                        const label = tag === 'LABEL' ? el : (el.closest ? el.closest('label') : null);
                        if (label && label.control && (label.control.type === 'checkbox' || label.control.type === 'radio')) target = label.control;
                        else target = el.querySelector && el.querySelector('input[type="checkbox"], input[type="radio"]');
                    }}
                    if (target) target.click();
                    return !!target;
                }})()"#
            );
            let _ = self.eval_js(&js).await;
            state = self.is_checked(index).await.unwrap_or(state);
        }
        Ok(state)
    }

    /// Resolve a pending JS dialog (agent-browser `handle_dialog` borrow).
    /// Browser-served — works even when a sync alert() has paused the
    /// renderer, unblocking a stuck session.
    pub async fn dialog(&self, accept: bool, prompt_text: Option<&str>) -> anyhow::Result<()> {
        let sid = self
            .active_session()
            .await
            .ok_or_else(|| anyhow::anyhow!("no active page"))?;
        let mut params = json!({"accept": accept});
        if let Some(t) = prompt_text {
            params["promptText"] = json!(t);
        }
        self.send_cmd_with(Some(&sid), "Page.handleJavaScriptDialog", params)
            .await?;
        Ok(())
    }

    /// Upload files to a file input by index (agent-browser `upload_files`
    /// borrow): DOM.getDocument → DOM.querySelector → DOM.setFileInputFiles.
    pub async fn set_file_inputs(&self, index: usize, files: &[String]) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        let is_file: bool = self
            .eval_js(&format!(
                r#"(function() {{
                    const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                    return !!(el && el.tagName === 'INPUT' && el.type === 'file');
                }})()"#
            ))
            .await?
            .as_bool()
            .unwrap_or(false);
        if !is_file {
            anyhow::bail!("element {index} is not an <input type=file>");
        }
        let node_id = resolve_node_id(self, index)
            .await
            .ok_or_else(|| anyhow::anyhow!("could not resolve file input node at index {index}"))?;
        self.send_cmd(
            "DOM.setFileInputFiles",
            json!({"nodeId": node_id, "files": files}),
        )
        .await?;
        Ok(())
    }

    /// Trusted click on a CSS selector, piercing shadow roots — the only path that
    /// can act on a widget inside a **closed** root: page JS cannot see one, so the
    /// index / `ELEMENTS_JS` surface never will. For such a node the selector is
    /// the root-scoped path `observe what=a11y` prints.
    pub async fn click_css(&self, css: &str) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        guard_click_href(self, Some(css), None).await?;
        let node_id = resolve_css_node(self, css).await.ok_or_else(|| {
            anyhow::anyhow!("selector not found (light DOM and pierced shadow roots): {css}")
        })?;
        // `getContentQuads` returns VIEWPORT coordinates, and a mouse event
        // dispatched outside the viewport is a silent no-op. A below-the-fold
        // target therefore used to answer `ok` without acting; scroll first
        // (idempotent for a visible node) so the quads are clickable.
        let _ = self
            .send_cmd("DOM.scrollIntoViewIfNeeded", json!({"nodeId": node_id}))
            .await;
        let quads = self
            .send_cmd("DOM.getContentQuads", json!({"nodeId": node_id}))
            .await?;
        let (x, y) = quad_center(&quads)
            .ok_or_else(|| anyhow::anyhow!("selector has no layout box: {css}"))?;
        self.click_coords(x, y).await
    }

    /// Standalone wait (agent-browser `wait` borrow): poll JS `expr` until
    /// truthy or `timeout_ms`. The LLM's post-action wait primitive
    /// (click→AJAX→render) — navigate already has an internal wait.
    pub async fn wait_for(&self, expr: &str, timeout_ms: u64) -> anyhow::Result<bool> {
        self.ensure_page_attached().await?;
        let start = std::time::Instant::now();
        loop {
            let v = self.eval_js(expr).await?;
            let truthy = match &v {
                Value::Bool(b) => *b,
                Value::String(s) => !s.is_empty(),
                Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
                _ => false,
            };
            if truthy {
                return Ok(true);
            }
            if start.elapsed().as_millis() as u64 >= timeout_ms {
                return Ok(false);
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

impl CdpBackend {
    /// obscura's `LP.getMarkdown`: the engine serialises the live DOM to
    /// Markdown itself — one round-trip, no JS selector play, and it is the
    /// same renderer obscura uses for `obscura fetch --dump markdown`.
    ///
    /// `LP` is obscura-specific, not core CDP, so Chrome and lightpanda answer
    /// `-32601` ("wasn't found"). That is not an error for a caller: it returns
    /// `Ok(None)` so the tool can fall back to webrain's own extractors, and a
    /// genuine transport failure still surfaces as `Err`.
    pub async fn get_markdown(&self) -> anyhow::Result<Option<String>> {
        self.ensure_page_attached().await?;
        match self.send_cmd("LP.getMarkdown", json!({})).await {
            Ok(v) => {
                let md = v
                    .get("markdown")
                    .and_then(|m| m.as_str())
                    // tolerate a bare-string result, which is what obscura's own
                    // CLI path returns when the domain replies without an object
                    .or_else(|| v.as_str())
                    .map(str::to_string);
                Ok(md.filter(|s| !s.trim().is_empty()))
            }
            Err(e) => {
                let msg = e.to_string();
                let lower = msg.to_lowercase();
                if msg.contains("-32601")
                    || lower.contains("wasn't found")
                    || lower.contains("method not found")
                {
                    Ok(None)
                } else {
                    Err(e)
                }
            }
        }
    }
}

impl CdpBackend {
    /// Page-space box of the iframe whose `src` contains `url_contains`.
    /// `selector` (from `observe what=a11y`) goes through `resolve_css_node`,
    /// so closed-shadow iframes resolve the same way as click/upload.
    pub async fn frame_box(
        &self,
        url_contains: &str,
        pick: &str,
        selector: Option<&str>,
    ) -> anyhow::Result<Option<Value>> {
        self.ensure_page_attached().await?;
        let _ = self.send_cmd("DOM.enable", json!({})).await;

        if let Some(selector) = selector.filter(|s| !s.is_empty()) {
            if let Some(node_id) = resolve_css_node(self, selector).await {
                let model = self
                    .send_cmd("DOM.getBoxModel", json!({"nodeId": node_id}))
                    .await?;
                if let Some(quad) = model["model"]["content"].as_array() {
                    let xs: Vec<f64> = quad.iter().step_by(2).filter_map(|v| v.as_f64()).collect();
                    let ys: Vec<f64> = quad
                        .iter()
                        .skip(1)
                        .step_by(2)
                        .filter_map(|v| v.as_f64())
                        .collect();
                    if xs.len() >= 2 && ys.len() >= 2 {
                        let minx = xs.iter().cloned().fold(f64::INFINITY, f64::min);
                        let maxx = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                        let miny = ys.iter().cloned().fold(f64::INFINITY, f64::min);
                        let maxy = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                        return Ok(Some(json!({
                            "x": (minx + maxx) / 2.0,
                            "y": (miny + maxy) / 2.0,
                            "width": maxx - minx,
                            "height": maxy - miny,
                            "selector": selector,
                        })));
                    }
                }
            }
        }

        let doc = self
            .send_cmd("DOM.getDocument", json!({"depth": -1, "pierce": true}))
            .await?;

        fn walk(node: &Value, needle: &str, out: &mut Vec<Value>) {
            let attrs = node
                .get("attributes")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let src = attrs
                .chunks(2)
                .find(|p| p.first().and_then(|v| v.as_str()) == Some("src"))
                .and_then(|p| p.get(1))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if node.get("nodeName").and_then(|v| v.as_str()) == Some("IFRAME")
                && src.contains(needle)
            {
                out.push(node.clone());
            }
            for child in node
                .get("children")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                walk(child, needle, out);
            }
            for shadow in node
                .get("shadowRoots")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                walk(shadow, needle, out);
            }
        }

        let mut nodes = Vec::new();
        walk(&doc["root"], url_contains, &mut nodes);
        let mut best: Option<(f64, Value)> = None;
        for node in nodes {
            let Some(backend_id) = node.get("backendNodeId").and_then(|v| v.as_i64()) else {
                continue;
            };
            let model = match self
                .send_cmd("DOM.getBoxModel", json!({"backendNodeId": backend_id}))
                .await
            {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(quad) = model["model"]["content"].as_array() else {
                continue;
            };
            let xs: Vec<f64> = quad.iter().step_by(2).filter_map(|v| v.as_f64()).collect();
            let ys: Vec<f64> = quad
                .iter()
                .skip(1)
                .step_by(2)
                .filter_map(|v| v.as_f64())
                .collect();
            if xs.len() < 2 || ys.len() < 2 {
                continue;
            }
            let minx = xs.iter().cloned().fold(f64::INFINITY, f64::min);
            let maxx = xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let miny = ys.iter().cloned().fold(f64::INFINITY, f64::min);
            let maxy = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let width = maxx - minx;
            let height = maxy - miny;
            let value = json!({
                "x": (minx + maxx) / 2.0,
                "y": (miny + maxy) / 2.0,
                "width": width,
                "height": height,
            });
            if pick == "first" {
                return Ok(Some(value));
            }
            let area = width * height;
            if best.as_ref().map(|(a, _)| area > *a).unwrap_or(true) {
                best = Some((area, value));
            }
        }
        Ok(best.map(|(_, v)| v))
    }
}

#[async_trait::async_trait]
impl BrowserBackend for CdpBackend {
    async fn navigate(&self, url: &str) -> anyhow::Result<PageState> {
        self.navigate_opts(url, &NavOpts::default()).await
    }

    async fn screenshot(&self, full_page: bool) -> anyhow::Result<Vec<u8>> {
        self.screenshot_fmt(full_page, "png", 90).await
    }

    async fn screenshot_fmt(
        &self,
        full_page: bool,
        format: &str,
        quality: u8,
    ) -> anyhow::Result<Vec<u8>> {
        // CDP encodes png|jpeg|webp itself — the browser's own encoder, no image
        // crate and no second pass over the pixels. avif is the exception: no
        // DevTools encoder exists, so it is captured as png and converted below.
        let want_avif = format.eq_ignore_ascii_case("avif");
        let fmt = match format.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => "jpeg",
            "webp" => "webp",
            _ => "png",
        };
        let bytes = capture_image(self, full_page, fmt, quality).await?;
        if !want_avif {
            return Ok(bytes);
        }
        // Encoding is CPU-bound and can take hundreds of ms — keep it off the
        // async worker so one screenshot cannot stall other tool calls.
        tokio::task::spawn_blocking(move || encode_avif(&bytes, quality)).await?
    }

    async fn evaluate(&self, js: &str) -> anyhow::Result<Value> {
        self.ensure_page_attached().await?;
        self.eval_js(js).await
    }

    async fn eval_in_frame(
        &self,
        url_contains: &str,
        expression: &str,
    ) -> anyhow::Result<Option<Value>> {
        self.ensure_page_attached().await?;
        // Page.getFrameTree → find the frame whose URL matches (needs
        // Page.enable, already on at attach). Returns CDP result obj, so the
        // tree lives under `frameTree`.
        let tree = self.send_cmd("Page.getFrameTree", json!({})).await?;
        fn walk(node: &Value, needle: &str, out: &mut Option<String>) {
            if out.is_some() {
                return;
            }
            let f = node.get("frame");
            if let Some(url) = f.and_then(|x| x.get("url")).and_then(|x| x.as_str()) {
                if url.contains(needle) {
                    if let Some(id) = f.and_then(|x| x.get("id")).and_then(|x| x.as_str()) {
                        *out = Some(id.to_string());
                        return;
                    }
                }
            }
            if let Some(children) = node.get("childFrames").and_then(|c| c.as_array()) {
                for child in children {
                    walk(child, needle, out);
                    if out.is_some() {
                        return;
                    }
                }
            }
        }
        let mut frame_id = None;
        walk(
            &tree.get("frameTree").cloned().unwrap_or(Value::Null),
            url_contains,
            &mut frame_id,
        );
        let Some(frame_id) = frame_id else {
            return Ok(None);
        };
        // Create an isolated world in that frame and evaluate there.
        let world = self
            .send_cmd("Page.createIsolatedWorld", json!({"frameId": frame_id}))
            .await?;
        let Some(ctx) = world.get("executionContextId").and_then(|v| v.as_i64()) else {
            return Ok(None);
        };
        let result = self
            .send_cmd(
                "Runtime.evaluate",
                json!({"contextId": ctx, "expression": expression, "returnByValue": true, "awaitPromise": true}),
            )
            .await?;
        Ok(result.get("result").and_then(|r| r.get("value")).cloned())
    }

    /// `eval_in_frame` for **out-of-process** iframes (OOPIFs), which the local
    /// `Page.getFrameTree` lookup can never see: cross-origin widgets (hCaptcha,
    /// Cloudflare Turnstile, Stripe Elements) are separate CDP targets. This walks
    /// `Target.getTargets`, attaches every url-matched target as a flattened
    /// session and evaluates there.
    ///
    /// `pick`:
    /// - `"first"` → first target that answers (target-list order),
    /// - `"largest"` → biggest viewport wins: an hCaptcha challenge frame is
    ///   ~520×570 while its checkbox frame is ~302×76, and both contain
    ///   `hcaptcha` in the src.
    ///
    /// The in-process path runs first, so same-process iframes keep the old
    /// behaviour and cost nothing extra.
    async fn eval_in_frame_pick(
        &self,
        url_contains: &str,
        expression: &str,
        pick: &str,
    ) -> anyhow::Result<Option<Value>> {
        if let Some(v) = self.eval_in_frame(url_contains, expression).await? {
            return Ok(Some(v));
        }
        let targets = self
            .send_cmd_with(None, "Target.getTargets", json!({}))
            .await?;
        let infos = targets
            .get("targetInfos")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut best: Option<(f64, Value)> = None;
        let mut first: Option<Value> = None;
        for info in infos {
            let kind = info.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(kind, "iframe" | "page" | "other" | "webview") {
                continue;
            }
            let url = info.get("url").and_then(|v| v.as_str()).unwrap_or("");
            if !url.contains(url_contains) {
                continue;
            }
            let Some(target_id) = info.get("targetId").and_then(|v| v.as_str()) else {
                continue;
            };
            let attach = match self
                .send_cmd_with(
                    None,
                    "Target.attachToTarget",
                    json!({"targetId": target_id, "flatten": true}),
                )
                .await
            {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(sid) = attach
                .get("sessionId")
                .and_then(|v| v.as_str())
                .map(String::from)
            else {
                continue;
            };
            let area = self
                .send_cmd_with(
                    Some(&sid),
                    "Runtime.evaluate",
                    json!({"expression": "innerWidth * innerHeight", "returnByValue": true}),
                )
                .await
                .ok()
                .and_then(|v| v.get("result").cloned())
                .and_then(|r| r.get("value").cloned())
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            let evaluated = self
                .send_cmd_with(
                    Some(&sid),
                    "Runtime.evaluate",
                    json!({"expression": expression, "returnByValue": true, "awaitPromise": true}),
                )
                .await
                .ok()
                .and_then(|v| v.get("result").cloned())
                .and_then(|r| r.get("value").cloned());
            let _ = self
                .send_cmd_with(None, "Target.detachFromTarget", json!({"sessionId": sid}))
                .await;
            let Some(value) = evaluated else {
                continue;
            };
            if pick == "first" {
                return Ok(Some(value));
            }
            if first.is_none() {
                first = Some(value.clone());
            }
            if best.as_ref().map(|(a, _)| area > *a).unwrap_or(true) {
                best = Some((area, value));
            }
        }
        Ok(best.map(|(_, v)| v).or(first))
    }

    async fn click(&self, index: usize) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // A click can follow any href the page wrote, so the navigate-time guard
        // is not enough: refuse a link-local/metadata target before the click.
        guard_click_href(self, None, Some(index)).await?;
        // 1) Stable backend-node click (browsemind cdp_session_click_backend):
        //    DOM.getContentQuads via the element's backend node — survives
        //    incremental DOM mutations that stale viewport coords don't.
        //    Chrome/Chromium (incl. Playwright chromium on Linux) implement it;
        //    obscura/lightpanda return None → fall through.
        if let Some((x, y)) = backend_click_center(self, index).await {
            if try_click_at(self, x, y, index).await {
                return Ok(());
            }
        }
        // 2) Trusted CDP at the element's viewport center (browsemind
        //    cdp_session_click). GATE on the click landing: coordinate-less
        //    engines (obscura) report elementFromPoint()==null → fall through
        //    to the element-based JS click, which fires reliably on every
        //    engine.
        if let Ok(Some((x, y))) = element_center(self, index).await {
            if try_click_at(self, x, y, index).await {
                return Ok(());
            }
        }
        // 3) JS fallback: el.click() on the element directly (obscura/lightpanda).
        let js = format!(
            r#"(function() {{
                const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                if (el) {{ el.click(); return 'clicked'; }}
                return 'not found';
            }})()"#
        );
        // A stale element list must surface as an error, not a silent no-op —
        // otherwise the LLM can't self-correct a re-navigate/snapshot.
        let marker = self.eval_js(&js).await?.as_str().unwrap_or("").to_string();
        if marker != "clicked" {
            anyhow::bail!(
                "click: element {index} {marker} — stale element list? re-navigate/snapshot"
            );
        }
        Ok(())
    }

    async fn type_text(&self, index: usize, text: &str) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Trusted CDP path (browsemind cdp_session_type): focus+clear then
        // Input.insertText — React/Vue detect isTrusted=true (JS .value= +
        // synthetic Event is ignored by controlled inputs).
        if focus_clear(self, index).await.is_ok()
            && self
                .send_cmd("Input.insertText", json!({"text": text}))
                .await
                .is_ok()
        {
            return Ok(());
        }
        // JS fallback
        let escaped = text.replace('\\', "\\\\").replace('\'', "\\'");
        // Same selector as ELEMENTS_JS/click so indices from navigate/snapshot
        // map 1:1 to type_text (was: input-only list — index mismatch bug).
        let js = format!(
            r#"(function() {{
                const el = document.querySelectorAll('a, button, input, select, textarea, [role="button"]')[{index}];
                if (!el) return 'not found';
                if (!/input|textarea|select/i.test(el.tagName) && !el.isContentEditable) return 'not an input';
                el.focus();
                el.value = '{escaped}';
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                return 'typed';
            }})()"#
        );
        // A stale element list must surface as an error, not a silent no-op.
        let marker = self.eval_js(&js).await?.as_str().unwrap_or("").to_string();
        if marker != "typed" {
            anyhow::bail!(
                "type_text: element {index} {marker} — stale element list? re-navigate/snapshot"
            );
        }
        Ok(())
    }

    async fn type_text_delayed(
        &self,
        index: usize,
        text: &str,
        delay_ms: u64,
    ) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Focus+clear once, then REAL per-key keystrokes via
        // Input.dispatchKeyEvent (browsemind press_sequentially). NOT
        // Input.insertText: insertText is a paste/IME insert with NO
        // keydown/keyup events — Chrome documents it as "text that doesn't
        // come from a key press", and Google's controlled input flags it as
        // non-human. Real typing = keyDown(key,text)+keyUp per character.
        if focus_clear(self, index).await.is_ok() {
            for c in text.chars() {
                let key = c.to_string();
                let code = char_key_code(c);
                let vk = char_vk(c);
                let mut down = json!({
                    "type": "keyDown", "key": key, "text": key, "unmodifiedText": key
                });
                let mut up = json!({ "type": "keyUp", "key": key });
                if !code.is_empty() {
                    down["code"] = json!(code);
                    up["code"] = json!(code);
                }
                if vk > 0 {
                    down["windowsVirtualKeyCode"] = json!(vk);
                    down["nativeVirtualKeyCode"] = json!(vk);
                    up["windowsVirtualKeyCode"] = json!(vk);
                }
                if self.send_cmd("Input.dispatchKeyEvent", down).await.is_err()
                    || self.send_cmd("Input.dispatchKeyEvent", up).await.is_err()
                {
                    return self.type_text(index, text).await; // fallback (no Input.* engine)
                }
                tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            }
            return Ok(());
        }
        self.type_text(index, text).await
    }

    async fn press(&self, key: &str) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Shortcut support: "ctrl+a", "shift+Tab", "meta+v", "alt+ArrowLeft".
        // The modifier bitmask (Alt 1, Ctrl 2, Meta 4, Shift 8) must ride on
        // BOTH keyDown and keyUp, and the accelerator only fires when the base
        // key is a real `code` (KeyA), not just a `key` — which is exactly what
        // clearing a captcha field or tabbing through an audio challenge needs.
        let mut mods = 0;
        let mut base = key;
        if key.len() > 1 && key.contains('+') {
            for part in key.split('+') {
                match part.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => mods |= 2,
                    "shift" => mods |= 8,
                    "alt" | "option" => mods |= 1,
                    "meta" | "cmd" | "command" | "win" => mods |= 4,
                    "" => {}
                    _ => base = part,
                }
            }
        }
        // Trusted CDP path (browsemind cdp_session_press). NOTE: CDP
        // dispatchKeyEvent does NOT trigger native form submission for Enter —
        // Enter keeps the JS path which dispatches form.submit().
        let enter = base == "Enter" || base == "Return";
        if !enter {
            let (k, code): (&str, String) = match base {
                "Tab" => ("Tab", "Tab".to_string()),
                "Escape" | "Esc" => ("Escape", "Escape".to_string()),
                "Backspace" => ("Backspace", "Backspace".to_string()),
                "Delete" | "Del" => ("Delete", "Delete".to_string()),
                "Space" => (" ", "Space".to_string()),
                // Sliders/audio players are keyboard-operable by ARIA; these are
                // the keys an accessibility slider actually listens for.
                "Home" => ("Home", "Home".to_string()),
                "End" => ("End", "End".to_string()),
                "PageUp" => ("PageUp", "PageUp".to_string()),
                "PageDown" => ("PageDown", "PageDown".to_string()),
                "Insert" => ("Insert", "Insert".to_string()),
                // "a" alone must still carry code KeyA, or alt+a / ctrl+a
                // shortcuts never bind
                k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphabetic() => {
                    (base, format!("Key{}", base.to_ascii_uppercase()))
                }
                _ => (base, base.to_string()),
            };
            let p = json!({"type": "keyDown", "key": k, "code": code, "modifiers": mods});
            if self.send_cmd("Input.dispatchKeyEvent", p).await.is_ok()
                && self
                    .send_cmd(
                        "Input.dispatchKeyEvent",
                        json!({"type": "keyUp", "key": k, "code": code, "modifiers": mods}),
                    )
                    .await
                    .is_ok()
            {
                return Ok(());
            }
        }
        // JS fallback (Enter here — dispatches form.submit; lightpanda too)
        let js = format!(
            r#"(function() {{
                const k = {base:?};
                const map = {{'Enter':'Enter','Tab':'Tab','Escape':'Escape','Backspace':'Backspace','ArrowDown':'ArrowDown','ArrowUp':'ArrowUp','ArrowLeft':'ArrowLeft','ArrowRight':'ArrowRight','Space':' '}};
                const key = map[k] || k;
                const el = document.activeElement || document.body;
                const opts = {{ key, code: key, bubbles: true, cancelable: true,
                    ctrlKey: {ctrl}, shiftKey: {shift}, altKey: {alt}, metaKey: {meta} }};
                el.dispatchEvent(new KeyboardEvent('keydown', opts));
                el.dispatchEvent(new KeyboardEvent('keyup', opts));
                if (el.form && k === 'Enter' && !{ctrl} && !{meta} && !{alt}) {{
                    const ev = new Event('submit', {{ bubbles: true, cancelable: true }});
                    // Dispatch first so React/Vue onSubmit (validation, XHR,
                    // preventDefault) runs; only native-submit if not canceled.
                    // el.form.submit() alone skips the submit event entirely.
                    const proceed = el.form.dispatchEvent(ev);
                    if (proceed) {{ el.form.submit(); }}
                    return 'form-submitted';
                }}
                return 'pressed ' + k;
            }})()"#,
            base = base,
            ctrl = mods & 2 != 0,
            shift = mods & 8 != 0,
            alt = mods & 1 != 0,
            meta = mods & 4 != 0,
        );
        self.eval_js(&js).await?;
        Ok(())
    }

    async fn click_coords(&self, x: i64, y: i64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Trusted coordinate click (browsemind cdp_session_click_coords):
        // crosses cross-origin iframe boundaries (reCAPTCHA) where JS clicks
        // only focus. dispatch_click already has a JS pointer fallback.
        if dispatch_click(self, x, y).await.is_err() {
            // JS fallback (lightpanda lacks Input.*)
            self.eval_js(&format!(
                r#"(function() {{ const el = document.elementFromPoint({x}, {y}); if (el) el.click(); return !!el; }})()"#
            ))
            .await?;
        }
        Ok(())
    }

    async fn mouse_move_human(&self, x: i64, y: i64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Trace an eased, slightly-jittered path from a plausible start toward
        // (x,y) — a real pointer travels, it doesn't teleport. Engines without
        // Input.* return Err and the caller's click_coords falls back on its own.
        // Seeded per call: the shape must not repeat across profiles.
        let mut buf = [0u8; 8];
        let seed = if getrandom::fill(&mut buf).is_ok() {
            u64::from_le_bytes(buf)
        } else {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x5eed)
        };
        let sx = (x - 120 - (seed % 301) as i64).max(0);
        let sy = (y - 40 - ((seed >> 9) % 181) as i64).max(0);
        for (px, py, ms) in human_path(sx, sy, x, y, seed) {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({ "type": "mouseMoved", "x": px, "y": py }),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
        Ok(())
    }

    async fn reload_hard(&self) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Ctrl+Shift+R equivalent: Page.reload with ignoreCache — the anti-bot
        // wall sets state that a plain navigation re-uses; the hard reload
        // drops it (the manual recipe that works).
        self.send_cmd("Page.reload", json!({ "ignoreCache": true }))
            .await?;
        Ok(())
    }

    async fn drag(&self, x1: i64, y1: i64, x2: i64, y2: i64, hold_ms: u64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Trusted drag (drag-and-drop / slider CAPTCHAs): approach the handle,
        // press, SETTLE so the widget registers the grab, trace an eased
        // jittered path to the target, settle again so the drop registers,
        // release. 10 even steps teleporting to the end reads as synthetic to
        // sliders; a real pointer accelerates, curves slightly and slows in.
        // Crosses cross-origin iframes like clicks.
        for _ in 0..2 {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x1, "y": y1, "buttons": 0}),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x1, "y": y1, "button": "left", "buttons": 1, "clickCount": 1}),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;

        // Caller-set dwell on the handle before the movement starts (`ms`).
        // PerimeterX press-and-hold needs seconds; a slider needs a beat.
        let extra = hold_ms.saturating_sub(150);
        if extra > 0 {
            let ticks = extra / 250;
            for _ in 0..ticks {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                self.send_cmd(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x1, "y": y1, "button": "left", "buttons": 1}),
                )
                .await?;
            }
        }

        let steps = 28;
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            // ease-in-out: slow off the handle, fast through the middle, slow in
            let ease = if t < 0.5 {
                2.0 * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
            };
            // slight arc so the path is not a dead-straight line
            let bow = (t * std::f64::consts::PI).sin() * 3.0;
            let jx = ((i * 7) % 5) as i64 - 2;
            let jy = ((i * 13) % 7) as i64 - 3;
            let x = x1 + ((x2 - x1) as f64 * ease) as i64 + jx;
            let y = y1 + ((y2 - y1) as f64 * ease) as i64 + bow as i64 + jy;
            let x = if x2 >= x1 { x.min(x2) } else { x.max(x2) };
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y, "button": "left", "buttons": 1}),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(10 + (i % 5) as u64)).await;
        }
        // land exactly on the target and pause before letting go
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseMoved", "x": x2, "y": y2, "button": "left", "buttons": 1}),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x2, "y": y2, "button": "left", "buttons": 0}),
        )
        .await?;
        Ok(())
    }

    async fn drag_path(&self, points: &[(i64, i64)], hold_ms: u64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        let (x0, y0) = *points
            .first()
            .ok_or_else(|| anyhow::anyhow!("drag_path: no points"))?;
        let (x_last, y_last) = *points.last().unwrap();
        // Approach the start so the page has a live pointer over the widget.
        for _ in 0..2 {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x0, "y": y0, "buttons": 0}),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x0, "y": y0, "button": "left", "buttons": 1, "clickCount": 1}),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        let extra = hold_ms.saturating_sub(150);
        if extra > 0 {
            let ticks = extra / 250;
            for _ in 0..ticks {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                self.send_cmd(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseMoved", "x": x0, "y": y0, "button": "left", "buttons": 1}),
                )
                .await?;
            }
        }
        // Paint: ONE held stroke through every point; interpolate short segments
        // so the widget sees a dense trajectory, not a teleport.
        for (x, y) in stroke_positions(points) {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y, "button": "left", "buttons": 1}),
            )
            .await?;
            // Jitter, not a metronome: a perfectly even interval is itself a signal.
            tokio::time::sleep(std::time::Duration::from_millis(
                10 + ((x as u64) ^ (y as u64)) & 3,
            ))
            .await;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseMoved", "x": x_last, "y": y_last, "button": "left", "buttons": 1}),
        )
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x_last, "y": y_last, "button": "left", "buttons": 0}),
        )
        .await?;
        Ok(())
    }

    async fn hold_at(&self, x: i64, y: i64, ms: u64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // Trusted press-and-hold (PerimeterX/HUMAN "Press & Hold to confirm you
        // are a human"). Two moves first: those widgets ignore a press with no
        // prior pointer position. Then press and keep the button down — with a
        // live pointer — for the whole hold window, and only then release.
        for _ in 0..2 {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y, "buttons": 0}),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(180)).await;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1}),
        )
        .await?;
        let step = std::time::Duration::from_millis(250);
        let ticks = (ms / 250).max(1);
        for _ in 0..ticks {
            tokio::time::sleep(step).await;
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y, "button": "left", "buttons": 1}),
            )
            .await?;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1}),
        )
        .await?;
        Ok(())
    }

    async fn pointer_down(&self, x: i64, y: i64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        let mut held = self.pointer_hold.lock().await;
        if held.is_some() {
            anyhow::bail!("pointer already down; call pointer_up first");
        }
        for _ in 0..2 {
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y, "buttons": 0}),
            )
            .await?;
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        }
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "buttons": 1, "clickCount": 1}),
        )
        .await?;
        *held = Some((x, y));
        Ok(())
    }

    async fn pointer_move(&self, x: i64, y: i64) -> anyhow::Result<()> {
        let mut held = self.pointer_hold.lock().await;
        let Some((px, py)) = *held else {
            anyhow::bail!("pointer_move requires pointer_down first");
        };
        self.ensure_page_attached().await?;
        let dx = x - px;
        let dy = y - py;
        let steps = ((dx.abs().max(dy.abs()) + 5) / 6).clamp(1, 24);
        for i in 1..=steps {
            let xi = px + ((dx as f64) * (i as f64) / (steps as f64)).round() as i64;
            let yi = py + ((dy as f64) * (i as f64) / (steps as f64)).round() as i64;
            self.send_cmd(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": xi, "y": yi, "button": "left", "buttons": 1}),
            )
            .await?;
            if i < steps {
                tokio::time::sleep(std::time::Duration::from_millis(8)).await;
            }
        }
        *held = Some((x, y));
        Ok(())
    }

    async fn pointer_up(&self) -> anyhow::Result<()> {
        let mut held = self.pointer_hold.lock().await;
        let Some((x, y)) = *held else {
            anyhow::bail!("pointer_up requires pointer_down first");
        };
        self.ensure_page_attached().await?;
        self.send_cmd(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "buttons": 0, "clickCount": 1}),
        )
        .await?;
        *held = None;
        Ok(())
    }

    async fn scroll(&self, direction: &str) -> anyhow::Result<()> {
        let delta = if direction == "down" { 500.0 } else { -500.0 };
        self.scroll_at(direction, 640, 400, delta).await
    }

    async fn scroll_at(&self, direction: &str, x: i64, y: i64, delta: f64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        // TRUSTED wheel scroll — Input.dispatchMouseEvent mouseWheel is a real
        // mouse-wheel event (isTrusted=true); window.scrollBy (JS) is a
        // detectable non-human signal. The point matters: a wheel at (x,y)
        // scrolls the element UNDER it, which is how a captcha modal or a
        // scrollable side panel moves at all (the window does not). JS fallback
        // only for engines without Input.* (lightpanda).
        let p = json!({
            "type": "mouseWheel", "x": x, "y": y,
            "deltaX": 0, "deltaY": delta
        });
        if self.send_cmd("Input.dispatchMouseEvent", p).await.is_ok() {
            return Ok(());
        }
        let _ = direction;
        self.eval_js(&format!("window.scrollBy(0, {delta})"))
            .await?;
        Ok(())
    }

    async fn get_html(&self) -> anyhow::Result<String> {
        self.ensure_page_attached().await?;
        let html: String = self
            .eval_js("document.documentElement.outerHTML")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        Ok(html)
    }

    async fn screenshot_clip(
        &self,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        scale: f64,
    ) -> anyhow::Result<Vec<u8>> {
        self.ensure_page_attached().await?;
        let result = self
            .send_cmd(
                "Page.captureScreenshot",
                json!({
                    "format": "png",
                    "clip": {"x": x, "y": y, "width": width, "height": height, "scale": scale.max(0.5)},
                    "captureBeyondViewport": true
                }),
            )
            .await?;
        let b64 = result["data"].as_str().context("No screenshot data")?;
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .context("Failed to decode screenshot base64")
    }

    async fn pdf(&self) -> anyhow::Result<Vec<u8>> {
        self.ensure_page_attached().await?;
        let result = self.send_cmd("Page.printToPDF", json!({})).await?;
        let b64 = result["data"].as_str().context("No PDF data")?;
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .context("Failed to decode PDF base64")
    }

    async fn snapshot(&self) -> anyhow::Result<PageState> {
        self.ensure_page_attached().await?;
        // D1 fingerprint: element count + djb2 hash of first 4000 text chars.
        let fp_js = r#"
        (() => {
            const t = (document.body ? document.body.innerText || '' : '');
            let h = 5381;
            const s = t.slice(0, 4000);
            for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) >>> 0;
            return [document.querySelectorAll('*').length, h];
        })()
        "#;
        let fp_v = self.eval_js(fp_js).await?;
        let fp = (
            fp_v[0].as_u64().unwrap_or(0) as usize,
            fp_v[1].as_u64().unwrap_or(0) as usize,
        );
        {
            let mut f = self.fp.lock().await;
            if *f == Some(fp) {
                if let Some(state) = self.snap.lock().await.clone() {
                    return Ok(state);
                }
            }
            *f = Some(fp);
        }
        // Full capture
        let url = self
            .eval_js("location.href")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let title: String = self
            .eval_js("document.title")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let text: String = self
            .eval_js("document.body ? document.body.innerText || '' : ''")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let elements_val = self.eval_js(ELEMENTS_JS).await?;
        // An empty `elements` from a failed eval (Null / wrong shape) must not
        // mislabel a healthy page as a bot-limited "crippled" shell.
        let elements_ok = elements_val.is_array();
        let elements: Vec<InteractiveElement> =
            serde_json::from_value(elements_val).unwrap_or_default();
        // Markup-only vendor signals (challenge form, Turnstile/reCAPTCHA/hCaptcha
        // widget, PX/DataDome/Imperva iframe) never reach innerText, so the text
        // classifier alone missed everything that is not Cloudflare's interstitial.
        let antibot_signals: Vec<String> = self
            .eval_js(crate::browser::ANTIBOT_JS)
            .await
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let challenge =
            crate::browser::detect_antibot_with_signals(&title, &text, &antibot_signals);
        let links: Vec<String> =
            serde_json::from_value(self.eval_js(LINKS_JS).await?).unwrap_or_default();
        let crippled = elements_ok && detect_crippled(&challenge, &elements);
        let chrome_error = detect_chrome_error(&title, &text);
        let state = PageState {
            url,
            title,
            text: text.chars().take(PAGE_TEXT_CAP).collect(),
            elements,
            links,
            challenge,
            crippled,
            chrome_error,
        };
        *self.snap.lock().await = Some(state.clone());
        Ok(state)
    }

    fn backend_name(&self) -> &'static str {
        "cdp"
    }

    async fn open_tab(&self, url: &str) -> anyhow::Result<String> {
        CdpBackend::open_tab(self, url).await
    }

    async fn add_init_script(&self, js: &str) -> anyhow::Result<()> {
        CdpBackend::add_init_script(self, js).await
    }
    async fn activate_tab(&self, id: &str) -> anyhow::Result<()> {
        CdpBackend::activate_tab(self, id).await
    }
    async fn close_tab(&self, id: &str) -> anyhow::Result<()> {
        CdpBackend::close_tab(self, id).await
    }
    /// Real per-tab addressing: the session of THAT target, so a second engine
    /// can navigate/read its own tab while the first is still loading.
    async fn navigate_tab(&self, tab: &str, url: &str) -> anyhow::Result<()> {
        let sid = self.tab_session(tab).await?;
        self.navigate_session(&sid, url).await
    }
    /// A probed "one tab only" browser (obscura/lightpanda single-target builds)
    /// must not be driven in parallel; everything else can.
    fn multi_tab(&self) -> bool {
        self.single_target.load(Ordering::Relaxed) != 1
    }
    async fn eval_tab(&self, tab: &str, js: &str) -> anyhow::Result<Value> {
        let sid = self.tab_session(tab).await?;
        self.eval_session(&sid, js).await
    }
    async fn html_tab(&self, tab: &str) -> anyhow::Result<String> {
        let sid = self.tab_session(tab).await?;
        let v = self
            .eval_session(&sid, "document.documentElement.outerHTML")
            .await?;
        Ok(v.as_str().unwrap_or("").to_string())
    }
    async fn list_tabs(&self) -> anyhow::Result<Value> {
        CdpBackend::list_tabs(self).await
    }

    /// Prefetch / discovery-only navigation — fast path that skips innerText
    /// extraction and the full-load fallback (crawl4ai prefetch=True).
    /// ponytail: wait for interactive only, then extract links; no content.
    async fn discover_links(&self, url: &str) -> anyhow::Result<Vec<String>> {
        self.ensure_page_attached().await?;
        *self.snap.lock().await = None;
        *self.fp.lock().await = None;
        self.send_cmd("Page.navigate", json!({"url": url})).await?;
        let start = std::time::Instant::now();
        loop {
            let rs: String = self
                .eval_js("document.readyState")
                .await?
                .as_str()
                .unwrap_or("")
                .to_string();
            if rs == "interactive" || rs == "complete" || start.elapsed().as_secs() > 4 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let v = self
            .eval_js("Array.from(document.querySelectorAll('a[href]')).map(a => a.href)")
            .await?;
        let mut out = vec![];
        if let Some(arr) = v.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s.to_string());
                }
            }
        }
        Ok(out)
    }

    /// Accessibility-tree snapshot with CSS paths / XPaths for precise extraction.
    /// role/name/value from the AX tree; css_path/xpath resolved from the DOM tree
    /// so extraction (get_html by selector / CSS-schema / regex) can target exactly.
    async fn a11y(&self) -> anyhow::Result<Value> {
        self.ensure_page_attached().await?;
        let tree = self
            .send_cmd("Accessibility.getFullAXTree", json!({}))
            .await?;
        // Borrow the AX nodes: `.cloned()` deep-copied the whole tree before the
        // role/name filter threw most of it away.
        let nodes: &[Value] = tree["nodes"]
            .as_array()
            .map(|v| v.as_slice())
            .unwrap_or(&[]);

        // Only nodes that survive the role/name filter can be reported, so only
        // those need a css/xpath. The DOM walk is skipped outright when nothing
        // is reportable — it is the most expensive command in here (depth: -1).
        let wanted: std::collections::HashSet<i64> = nodes
            .iter()
            .filter(|n| {
                let role = n
                    .get("role")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str());
                let name = n
                    .get("name")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str());
                role.is_some_and(|r| !r.is_empty()) || name.is_some_and(|n| !n.is_empty())
            })
            .filter_map(|n| n.get("backendDOMNodeId").and_then(|v| v.as_i64()))
            .collect();

        // One DOM.getDocument walk maps backendNodeId -> (css_path, xpath).
        let mut paths: std::collections::HashMap<i64, (String, String)> = Default::default();
        if !wanted.is_empty() {
            if let Ok(doc) = self
                .send_cmd("DOM.getDocument", json!({"depth": -1, "pierce": true}))
                .await
            {
                if let Some(children) = doc
                    .get("root")
                    .and_then(|r| r.get("children"))
                    .and_then(|c| c.as_array())
                {
                    let mut segs = Vec::new();
                    build_dom_paths(children, 0, &mut segs, &wanted, &mut paths);
                }
            }
        }

        let flat: Vec<Value> = nodes
            .iter()
            .filter_map(|n| {
                let role = n
                    .get("role")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let name = n
                    .get("name")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let value = n
                    .get("value")
                    .and_then(|r| r.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if role.is_empty() && name.is_empty() {
                    return None;
                }
                let mut m = json!({"role": role, "name": name, "value": value});
                if let Some(bid) = n.get("backendDOMNodeId").and_then(|v| v.as_i64()) {
                    if let Some((css, xp)) = paths.get(&bid) {
                        m["css_path"] = json!(css);
                        m["xpath"] = json!(xp);
                    }
                }
                Some(m)
            })
            .collect();
        Ok(json!(flat))
    }

    /// TRUSTED (no page JS): DOM.querySelectorAll → getContentQuads → first
    /// element with a real rect. Used by the serp google flow to keep only
    /// trusted commands (no Runtime.evaluate).
    async fn element_center(&self, css: &str) -> Option<(i64, i64)> {
        self.ensure_page_attached().await.ok()?;
        let _ = self.send_cmd("DOM.enable", json!({})).await;
        let doc = self
            .send_cmd("DOM.getDocument", json!({"depth": 0}))
            .await
            .ok()?;
        let root = doc["root"]["nodeId"].as_i64()?;
        let q = self
            .send_cmd(
                "DOM.querySelectorAll",
                json!({"nodeId": root, "selector": css}),
            )
            .await
            .ok()?;
        for id in q["nodeIds"].as_array()? {
            let node_id = id.as_i64()?;
            let quads = self
                .send_cmd("DOM.getContentQuads", json!({"nodeId": node_id}))
                .await
                .ok()?;
            if let Some(c) = quad_center(&quads) {
                return Some(c);
            }
        }
        None
    }

    /// TRUSTED (no page JS): Accessibility.getFullAXTree → backendDOMNodeId →
    /// getContentQuads. Phase 1: a button/link whose accessible name matches a
    /// pattern (accept/reject, language-independent — never "Sign in").
    /// Phase 2: the last visible button/link (Google's accept/reject sits at
    /// the dialog's end). Returns (x, y, tag).
    ///
    /// PONytail latency gate: getFullAXTree on a heavy page (Google SERP is a
    /// huge DOM) serializes the ENTIRE accessibility tree over CDP — measured
    /// ~3.5s/call. When there's no consent overlay that's pure waste, and the
    /// caller may poll this many times. So first run a CHEAP DOM querySelector
    /// gate (comma-list of known consent containers, ~1ms); only when an
    /// overlay exists do the expensive full-AX-tree button hunt.
    async fn consent_button(&self, patterns: &[&str]) -> Option<(i64, i64, String)> {
        self.ensure_page_attached().await.ok()?;
        // DOM gate: no consent container → no overlay → return fast, no AX walk.
        let doc = self
            .send_cmd("DOM.getDocument", json!({"depth": 0}))
            .await
            .ok()?;
        let root = doc["root"]["nodeId"].as_i64()?;
        // NOTE: `#yDmH0d` (Google's app shell) is deliberately NOT in the gate —
        // it exists on EVERY google page, so it used to authorize the blind
        // last-button fallback on a plain results page and CLICK A RESULT LINK
        // ("consent=clicked:Tokyo provides an asynch" — the tab navigated to
        // YouTube mid-search, parse → 0, fresh=0). A real consent overlay is a
        // dialog/banner container; only that may authorize a click.
        let gate = "div[role='dialog'], form[action*='consent'], [aria-modal='true'], #cnsw, .consent-bump, [id*='consent'], #onetrust-banner-sdk, [id^='onetrust']";
        let hit = self
            .send_cmd(
                "DOM.querySelector",
                json!({"nodeId": root, "selector": gate}),
            )
            .await
            .ok()?;
        if hit["nodeId"].as_i64().unwrap_or(0) == 0 {
            return None;
        }
        // A REAL overlay (dialog/banner/form) is required before the Phase-2
        // blind last-button fallback may click anything; a loose consent-ish
        // container alone ([id*='consent'], #cnsw, .consent-bump) only
        // authorizes pattern-matched buttons. Without this, a page with a
        // stray `consent`-named element but no dialog could still get an
        // arbitrary last-link click.
        //
        // 2026-10-23: the blind fallback is GONE. It clicked whatever button sat
        // last inside any dialog, and Google's own "About this result" panel is
        // a dialog — every SERP run logged `consent=clicked:About this result`,
        // opening a side panel over a perfectly good results page (the same
        // shape as the earlier "clicked a result link → 0 results → retries"
        // incident). Pattern matching already covers the real consent buttons in
        // every language this list knows; guessing is worse than not dismissing.
        let tree = self
            .send_cmd("Accessibility.getFullAXTree", json!({}))
            .await
            .ok()?;
        let nodes = tree["nodes"].as_array()?.clone();
        for n in &nodes {
            let role = n
                .get("role")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if role != "button" && role != "link" && role != "menuitem" {
                continue;
            }
            let name = n
                .get("name")
                .and_then(|r| r.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let Some(bid) = n.get("backendDOMNodeId").and_then(|v| v.as_i64()) else {
                continue;
            };
            // bid is a browser-global backendDOMNodeId — pass it via
            // backendNodeId (nodeId expects a document-scoped DOM id, so the
            // old call always failed and consent buttons were never clicked).
            let Ok(quads) = self
                .send_cmd("DOM.getContentQuads", json!({"backendNodeId": bid}))
                .await
            else {
                // A stale AX node (detached since the snapshot, or bid==0) must
                // NOT abort the whole hunt — skip it and keep scanning so a
                // valid consent button later in the list still gets clicked.
                continue;
            };
            let Some((x, y)) = quad_center(&quads) else {
                continue;
            };
            let lower = name.to_lowercase();
            if patterns.iter().any(|p| lower.contains(&p.to_lowercase())) {
                return Some((x, y, name));
            }
        }
        None
    }

    /// TRUSTED (no page JS): Page.getFrameTree → main-frame URL.
    async fn current_url(&self) -> Option<String> {
        self.ensure_page_attached().await.ok()?;
        self.send_cmd("Page.getFrameTree", json!({}))
            .await
            .ok()
            .and_then(|v| {
                v.pointer("/frameTree/frame/url")
                    .and_then(|u| u.as_str())
                    .map(|s| s.to_string())
            })
    }

    /// TRUSTED (no page JS): real per-key Input.dispatchKeyEvent into the
    /// FOCUSED element (the caller clicks the field first). Google's controlled
    /// input accepts trusted keys; a whole-string insertText/paste is flagged.
    async fn type_focused(&self, text: &str, delay_ms: u64) -> anyhow::Result<()> {
        self.ensure_page_attached().await?;
        for c in text.chars() {
            let key = c.to_string();
            let code = char_key_code(c);
            let vk = char_vk(c);
            let mut down = json!({
                "type": "keyDown", "key": key, "text": key, "unmodifiedText": key
            });
            let mut up = json!({ "type": "keyUp", "key": key });
            if !code.is_empty() {
                down["code"] = json!(code);
                up["code"] = json!(code);
            }
            if vk > 0 {
                down["windowsVirtualKeyCode"] = json!(vk);
                down["nativeVirtualKeyCode"] = json!(vk);
                up["windowsVirtualKeyCode"] = json!(vk);
            }
            if self.send_cmd("Input.dispatchKeyEvent", down).await.is_err()
                || self.send_cmd("Input.dispatchKeyEvent", up).await.is_err()
            {
                return Err(anyhow::anyhow!(
                    "type_focused: Input.dispatchKeyEvent unsupported"
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        }
        Ok(())
    }
}

/// First content-quad center from a DOM.getContentQuads result (8 numbers per
/// quad: x0,y0,x1,y1,x2,y2,x3,y3). None when there's no real layout quad.
fn quad_center(quads: &Value) -> Option<(i64, i64)> {
    let first = quads["quads"].as_array()?.first()?;
    let xs: Vec<f64> = (0..4)
        .filter_map(|i| first.get(i * 2).and_then(|v| v.as_f64()))
        .collect();
    let ys: Vec<f64> = (0..4)
        .filter_map(|i| first.get(i * 2 + 1).and_then(|v| v.as_f64()))
        .collect();
    if xs.len() != 4 || ys.len() != 4 {
        return None;
    }
    let cx = ((xs[0] + xs[1] + xs[2] + xs[3]) / 4.0).round() as i64;
    let cy = ((ys[0] + ys[1] + ys[2] + ys[3]) / 4.0).round() as i64;
    if cx <= 0 || cy <= 0 {
        return None;
    }
    Some((cx, cy))
}

/// Every shadow root in a `DOM.getDocument({pierce: true})` tree — **closed**
/// ones included, which page JS cannot reach at all. Depth-first, document order.
fn collect_shadow_root_ids(node: &Value, out: &mut Vec<i64>) {
    if let Some(roots) = node.get("shadowRoots").and_then(|r| r.as_array()) {
        for sr in roots {
            if let Some(id) = sr
                .get("nodeId")
                .and_then(|v| v.as_i64())
                .filter(|id| *id > 0)
            {
                out.push(id);
            }
            collect_shadow_root_ids(sr, out);
        }
    }
    if let Some(children) = node.get("children").and_then(|c| c.as_array()) {
        for child in children {
            collect_shadow_root_ids(child, out);
        }
    }
}

/// Resolve a CSS selector to a CDP nodeId, piercing shadow roots.
///
/// `DOM.querySelector` from the document root only sees the light DOM, and page
/// JS cannot see a *closed* root at all, so anything inside one is unreachable by
/// the index paths. `DOM.getDocument({pierce: true})` does return closed shadow
/// trees, so the fallback queries each shadow root with the selector as a
/// root-scoped path — exactly the shape `build_dom_paths` prints for those nodes.
///
/// ponytail: root-scoped selectors are not deduplicated across shadow roots —
/// first match in document order wins. Absolute paths stay light-DOM only.
async fn resolve_css_node(b: &CdpBackend, selector: &str) -> Option<i64> {
    // DOM.enable is idempotent; ignore failure — the queries below fail too.
    let _ = b.send_cmd("DOM.enable", json!({})).await;
    let doc = b
        .send_cmd("DOM.getDocument", json!({"depth": 0}))
        .await
        .ok()?;
    let root = doc["root"]["nodeId"].as_i64()?;
    if let Ok(q) = b
        .send_cmd(
            "DOM.querySelector",
            json!({"nodeId": root, "selector": selector}),
        )
        .await
    {
        if let Some(id) = q["nodeId"].as_i64().filter(|id| *id > 0) {
            return Some(id);
        }
    }
    let pierced = b
        .send_cmd("DOM.getDocument", json!({"depth": -1, "pierce": true}))
        .await
        .ok()?;
    let mut roots = Vec::new();
    collect_shadow_root_ids(&pierced["root"], &mut roots);
    for sr in roots {
        if let Ok(q) = b
            .send_cmd(
                "DOM.querySelectorAll",
                json!({"nodeId": sr, "selector": selector}),
            )
            .await
        {
            if let Some(id) = q["nodeIds"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_i64())
                .filter(|id| *id > 0)
            {
                return Some(id);
            }
        }
    }
    None
}

/// Emit a css_path (nth-of-type chain, id-shortcut) and an xpath (tag[n]) for the
/// elements whose backendNodeId is in `wanted` — only those. Building both strings
/// for every element costs O(nodes x depth) bytes and the caller's role/name
/// filter throws most of them away, so segments go on a stack and are joined when
/// a wanted node is reached. `css_from` is the stack index the css path starts at
/// (a shadow root restarts it).
fn build_dom_paths(
    children: &[Value],
    css_from: usize,
    segs: &mut Vec<(String, String)>,
    wanted: &std::collections::HashSet<i64>,
    out: &mut std::collections::HashMap<i64, (String, String)>,
) {
    let mut by_tag: std::collections::HashMap<String, usize> = Default::default();
    for child in children {
        let Some(name) = child.get("nodeName").and_then(|v| v.as_str()) else {
            continue;
        };
        if child.get("nodeType").and_then(|v| v.as_u64()) != Some(1) {
            continue;
        }
        let tag = name.to_ascii_lowercase();
        let n = by_tag.entry(tag.clone()).or_insert(0);
        *n += 1;

        let mut id = "";
        if let Some(attrs) = child.get("attributes").and_then(|a| a.as_array()) {
            for pair in attrs.chunks(2) {
                if pair.len() == 2 && pair[0].as_str() == Some("id") {
                    if let Some(v) = pair[1].as_str() {
                        if !v.is_empty() {
                            id = v;
                        }
                    }
                }
            }
        }
        let css_seg = if id.is_empty() {
            format!("{tag}:nth-of-type({n})")
        } else {
            format!("#{}", css_escape(id))
        };
        segs.push((css_seg, format!("{tag}[{n}]")));

        if let Some(bid) = child.get("backendNodeId").and_then(|v| v.as_i64()) {
            if wanted.contains(&bid) {
                let css = segs[css_from..]
                    .iter()
                    .map(|s| s.0.as_str())
                    .collect::<Vec<_>>()
                    .join(" > ");
                let xp = format!(
                    "/{}",
                    segs.iter()
                        .map(|s| s.1.as_str())
                        .collect::<Vec<_>>()
                        .join("/")
                );
                out.insert(bid, (css, xp));
            }
        }
        if let Some(grand) = child.get("children").and_then(|c| c.as_array()) {
            build_dom_paths(grand, css_from, segs, wanted, out);
        }
        // Shadow content (open AND closed — getDocument pierces both) is not
        // reachable from this css path, so restart the css path inside the root.
        // The local path is what `resolve_css_node` matches against the root, and
        // printing it is what makes such a widget addressable at all: page JS
        // cannot even see a closed one.
        if let Some(roots) = child.get("shadowRoots").and_then(|r| r.as_array()) {
            for sr in roots {
                if let Some(sc) = sr.get("children").and_then(|c| c.as_array()) {
                    build_dom_paths(sc, segs.len(), segs, wanted, out);
                }
            }
        }
        segs.pop();
    }
}

/// Mouse positions for the held stroke after the press at `points[0]`.
///
/// Each segment is split into at most 8 steps roughly 6 px apart, so a draw-CAPTCHA
/// widget sees a dense trajectory instead of a teleport between vertices, and the
/// LAST point is always emitted (it is where the release happens). Empty or
/// single-point input yields no moves.
fn stroke_positions(points: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut prev = first;
    for &(px, py) in points.iter().skip(1) {
        let dx = (px - prev.0) as f64;
        let dy = (py - prev.1) as f64;
        let dist = (dx * dx + dy * dy).sqrt();
        let sub = ((dist / 6.0).ceil() as usize).clamp(1, 8);
        for s in 1..=sub {
            let t = s as f64 / sub as f64;
            out.push((
                prev.0 + (dx * t).round() as i64,
                prev.1 + (dy * t).round() as i64,
            ));
        }
        prev = (px, py);
    }
    out
}

/// CSS-safe id: plain [A-Za-z0-9_-] as-is, otherwise an attribute selector.
fn css_escape(id: &str) -> String {
    if id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        id.to_string()
    } else {
        format!("[id={id:?}]")
    }
}

#[cfg(test)]
mod tests {
    use super::EngineFamily;
    use super::EngineIdentity;
    use super::RetryOn;
    use super::header_map;
    use super::human_path;
    use super::lightpanda_cut_over;
    use super::navigate_cap;
    use super::one_tab_only;
    use super::parse_engine_identity;
    use super::parse_numeric_version;
    use super::valid_header_name;
    use super::valid_header_value;
    use super::wait_state_js;
    use super::{build_dom_paths, collect_shadow_root_ids};
    use serde_json::json;

    /// The drawn stroke must reach every vertex, end exactly on the last point
    /// (where the release happens), and never teleport: Baidu's "draw the curve"
    /// widget rejected a sparse two-point drag and separate strokes alike, and a
    /// dense single press-and-paint path is what passed it.
    #[test]
    fn stroke_positions_are_dense_and_end_on_the_last_point() {
        assert!(super::stroke_positions(&[]).is_empty());
        assert!(
            super::stroke_positions(&[(5, 5)]).is_empty(),
            "a press with no movement is not a stroke"
        );

        // Long segment: the 8-step cap keeps the command count bounded.
        let straight = super::stroke_positions(&[(0, 0), (100, 0)]);
        assert_eq!(straight.len(), 8);
        assert_eq!(straight.last(), Some(&(100, 0)));
        assert!(
            straight.windows(2).all(|w| w[1].0 > w[0].0),
            "monotonic along the segment: {straight:?}"
        );

        // A curve: every input vertex is reached and no move is a teleport.
        let curve = [(100, 100), (120, 120), (126, 140), (160, 150)];
        let path = super::stroke_positions(&curve);
        assert_eq!(path.last(), Some(&(160, 150)));
        let mut all = vec![curve[0]];
        all.extend(path.iter().copied());
        for v in curve.iter().skip(1) {
            assert!(all.contains(v), "vertex {v:?} missing from {path:?}");
        }
        assert!(
            all.windows(2).all(|w| {
                let dx = (w[1].0 - w[0].0) as f64;
                let dy = (w[1].1 - w[0].1) as f64;
                (dx * dx + dy * dy).sqrt() <= 8.0
            }),
            "a stroke that jumps is a teleport: {all:?}"
        );
        // A short segment still moves (one step), so a press-and-drag of a few
        // pixels registers instead of being swallowed by the interpolation.
        assert_eq!(super::stroke_positions(&[(0, 0), (6, 0)]).len(), 1);
    }

    /// Header validation is a security boundary, not cosmetics: a CR/LF in a
    /// value is a request-splitting attempt, and a colon or space in a name is
    /// not a header at all.
    #[test]
    fn extra_headers_reject_protocol_injection() {
        assert!(valid_header_name("X-Webrain-Test"));
        assert!(!valid_header_name(""));
        assert!(!valid_header_name("Bad Name"));
        assert!(!valid_header_name("X-Test: injected"));

        assert!(valid_header_value("plain value"));
        assert!(!valid_header_value("value\r\nX-Injected: 1"));
        assert!(!valid_header_value("line\nbreak"));

        let map = header_map(&[
            ("X-Ok".to_string(), "1".to_string()),
            (" X-Trimmed ".to_string(), "2".to_string()),
            ("Bad Name".to_string(), "3".to_string()),
            ("X-Evil".to_string(), "a\r\nX-Injected: 1".to_string()),
        ]);
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("X-Ok").and_then(|v| v.as_str()), Some("1"));
        assert_eq!(map.get("X-Trimmed").and_then(|v| v.as_str()), Some("2"));
        assert!(map.get("X-Evil").is_none());
        // Empty input is meaningful: it CLEARS whatever the tab carried before.
        assert!(header_map(&[]).is_empty());
    }

    /// A batch retry must be opt-in and must only claim the failures the caller
    /// asked for: a timeout policy must NOT swallow an auth/login failure (which
    /// no retry can fix), and `connect` must catch a dead socket.
    #[test]
    fn retry_policy_classifies_only_the_errors_it_claims() {
        let timeout = "CDP command Page.navigate timed out after 30s";
        let deadline = "CDP error [Page.navigate]: {\"code\":-32000,\"message\":\"Network error: navigation exceeded 30000ms deadline\"}";
        let connect = "CDP connection closed (transport already dead)";
        let hard = "CDP error [Page.navigate]: net::ERR_NAME_NOT_RESOLVED";
        assert!(!RetryOn::None.matches(timeout));
        assert!(!RetryOn::parse("off").matches(timeout));
        assert!(RetryOn::parse("timeout").matches(timeout));
        assert!(RetryOn::parse("timeout").matches(deadline));
        assert!(!RetryOn::parse("timeout").matches(connect));
        assert!(RetryOn::parse("connect").matches(connect));
        assert!(!RetryOn::parse("connect").matches(timeout));
        assert!(RetryOn::parse("all").matches(timeout));
        assert!(RetryOn::parse("all").matches(connect));
        // A DNS/auth error is not retryable under any policy — retrying it only
        // burns the tab budget.
        assert!(!RetryOn::parse("all").matches(hard));
    }

    /// `navigate_timeout_ms` is clamped so a typo cannot pin a tab forever and a
    /// too-small value cannot make every navigation fail.
    #[test]
    fn navigate_cap_is_clamped() {
        let cap = |ms: Option<u64>| {
            navigate_cap(&super::NavOpts {
                navigate_timeout_ms: ms,
                ..super::NavOpts::default()
            })
            .as_secs()
        };
        assert_eq!(cap(None), 30);
        assert_eq!(cap(Some(1_000)), 5);
        assert_eq!(cap(Some(45_000)), 45);
        assert_eq!(cap(Some(999_000)), 120);
    }

    /// Chrome reporting "Failed to open a new tab" must be classified as
    /// single-target. Treating it as multi-target made `batch_map` fan out N
    /// workers that all failed to open a tab (measured: 4 workers, 0 tabs).
    #[test]
    fn a_browser_that_refuses_tabs_is_single_target_not_multi() {
        assert!(one_tab_only(
            "Send failed: {\"code\":-32000,\"message\":\"Failed to open a new tab\"}"
        ));
        assert!(one_tab_only("TargetAlreadyLoaded: one context only"));
        // A transient transport error is neither: it must surface as an error
        // instead of being cached as "multi-target".
        assert!(!one_tab_only("Websocket closed unexpectedly"));
    }

    /// The wait must consider every match: a hidden mobile copy of the list is
    /// usually first in the DOM, and `querySelector` alone stalled 30 s per page.
    #[test]
    fn the_wait_looks_at_every_match_not_only_the_first() {
        let js = wait_state_js("div.product");
        assert!(js.contains("querySelectorAll"), "{js}");
        assert!(js.contains("getClientRects"), "{js}");
        assert!(!js.contains("offsetParent"), "{js}");
        assert!(js.contains("\"div.product\""), "selector is quoted: {js}");
    }

    /// An empty answer means the poll JS failed; it must not count as `attached`
    /// (the old `got != "detached"` did), or a typo'd selector reads as success.
    #[test]
    fn a_failed_wait_poll_never_satisfies_attached() {
        assert!(!super::wait_state_satisfied("", "attached"));
        assert!(super::wait_state_satisfied("attached", "attached"));
        assert!(super::wait_state_satisfied("visible", "attached"));
        assert!(super::wait_state_satisfied("hidden", "attached"));
        assert!(!super::wait_state_satisfied("detached", "attached"));
        assert!(super::wait_state_satisfied("visible", "visible"));
    }

    /// A partition key must survive an import (CHIPS cookies are partitioned by
    /// top-level site), and browser-internal fields must not be forwarded.
    #[test]
    fn cookie_import_keeps_the_partition_key_and_drops_foreign_fields() {
        let sent = json!({
            "name": "a", "value": "v", "domain": "x",
            "partitionKey": {"topLevelSite": "https://x"},
            "_internal": "leak"
        });
        let param = super::CdpBackend::cookie_param(&sent);
        assert_eq!(param["partitionKey"]["topLevelSite"], "https://x");
        assert!(param.get("_internal").is_none());
        assert_eq!(param["name"], "a");
    }

    /// The import is browser-scoped (`Storage`, works with zero tabs) and names
    /// the proxied session's context. It has no page-level fallback: sending
    /// `Network.setCookies` browser-level is the `-32601` this fix closes.
    #[test]
    fn cookie_import_is_browser_scoped_and_context_aware() {
        let cookies = vec![json!({"name": "a", "value": "v", "domain": "x"})];
        let default = super::CdpBackend::cookies_params(&cookies, None);
        assert!(
            default.get("browserContextId").is_none(),
            "the default context must not be named explicitly: {default}"
        );
        let proxied = super::CdpBackend::cookies_params(&cookies, Some("ctx-7"));
        assert_eq!(proxied["browserContextId"], "ctx-7");
        assert_eq!(proxied["cookies"], json!(cookies), "cookies ride along");
    }

    /// An unsolved captcha widget is not a cleared block: the old predicate said
    /// "cleared" on any page that was not `/sorry`, so login submitted an empty
    /// token and then blamed the credentials.
    #[test]
    fn an_unsolved_captcha_widget_is_not_a_cleared_block() {
        assert!(!super::left_captcha_block(
            "https://site.example/login",
            "Sign in",
            true
        ));
        assert!(super::left_captcha_block(
            "https://site.example/login",
            "Sign in",
            false
        ));
        assert!(!super::left_captcha_block(
            "https://www.google.com/sorry/index",
            "",
            false
        ));
        assert!(!super::left_captcha_block(
            "https://x.example/",
            "Our systems have detected unusual traffic",
            false
        ));
        assert!(!super::left_captcha_block(
            "https://x.example/",
            "Just a moment...",
            false
        ));
    }

    /// A closed shadow root is reachable only through the pierced tree, and the
    /// printed css path must be the root-scoped shape `resolve_css_node` queries
    /// against that root — otherwise the handle a11y prints matches nothing.
    #[test]
    fn shadow_roots_are_collected_and_named_locally() {
        let root = json!({
            "nodeName": "#document", "nodeType": 9, "nodeId": 1,
            "children": [{
                "nodeName": "DIV", "nodeType": 1, "nodeId": 2, "backendNodeId": 20,
                "shadowRoots": [{
                    "nodeName": "#shadow-root", "nodeType": 11, "nodeId": 3,
                    "shadowRootType": "closed",
                    "children": [
                        {"nodeName": "BUTTON", "nodeType": 1, "nodeId": 4, "backendNodeId": 40},
                        {"nodeName": "SPAN", "nodeType": 1, "nodeId": 5, "backendNodeId": 50,
                         "shadowRoots": [{"nodeName": "#shadow-root", "nodeType": 11, "nodeId": 6}]}
                    ]
                }]
            }]
        });

        let mut ids = Vec::new();
        collect_shadow_root_ids(&root, &mut ids);
        assert_eq!(ids, vec![3, 6], "nested closed roots, document order");

        let wanted: std::collections::HashSet<i64> = [20, 40].into_iter().collect();
        let mut segs = Vec::new();
        let mut paths = std::collections::HashMap::new();
        build_dom_paths(
            root["children"].as_array().unwrap(),
            0,
            &mut segs,
            &wanted,
            &mut paths,
        );
        assert_eq!(paths[&20].0, "div:nth-of-type(1)");
        assert_eq!(
            paths[&40].0, "button:nth-of-type(1)",
            "root-scoped, not absolute"
        );
        assert_eq!(
            paths[&40].1, "/div[1]/button[1]",
            "xpath keeps the host path; only css restarts at the root"
        );
        assert_eq!(
            paths.len(),
            2,
            "paths are built only for the ids the caller asked for"
        );
        assert!(segs.is_empty(), "the segment stack unwinds");
    }

    /// Manual cost check for the a11y path build. Run before/after touching
    /// `build_dom_paths` or `CdpBackend::a11y`:
    ///   cargo test -p webrain-core --lib -- --ignored a11y_path_build_cost --nocapture
    #[test]
    #[ignore = "manual: prints the path-build cost"]
    fn a11y_path_build_cost() {
        fn tree(depth: usize, width: usize, next: &mut i64) -> serde_json::Value {
            let mut kids = Vec::new();
            for _ in 0..width {
                let mut node = if depth == 0 {
                    json!({"nodeName": "SPAN", "nodeType": 1})
                } else {
                    tree(depth - 1, width, next)
                };
                *next += 1;
                node["backendNodeId"] = json!(*next);
                kids.push(node);
            }
            json!({"nodeName": "DIV", "nodeType": 1, "children": kids})
        }
        fn bytes(m: &std::collections::HashMap<i64, (String, String)>) -> usize {
            m.values().map(|(c, x)| c.len() + x.len()).sum()
        }

        let mut next = 0;
        let root = tree(4, 6, &mut next);
        let children = root["children"].as_array().unwrap();
        let all: std::collections::HashSet<i64> = (1..=next).collect();

        let started = std::time::Instant::now();
        let mut segs = Vec::new();
        let mut every = std::collections::HashMap::new();
        build_dom_paths(children, 0, &mut segs, &all, &mut every);
        let every_ms = started.elapsed().as_millis();

        // What a11y actually needs: the nodes that carry a role or a name.
        let few: std::collections::HashSet<i64> = (1..=next).step_by(30).collect();
        let started = std::time::Instant::now();
        let mut segs = Vec::new();
        let mut some = std::collections::HashMap::new();
        build_dom_paths(children, 0, &mut segs, &few, &mut some);
        let few_ms = started.elapsed().as_millis();

        println!(
            "nodes={next} every={}paths/{}B in {every_ms}ms · wanted={}paths/{}B in {few_ms}ms",
            every.len(),
            bytes(&every),
            some.len(),
            bytes(&some),
        );
        assert_eq!(some.len(), few.len(), "only wanted ids carry a path");
    }

    /// CDP's only commit/failure signals: `errorText` and a missing `loaderId`.
    /// A download/204 used to return the previous document under the new URL.
    #[test]
    fn a_failed_or_uncommitted_navigation_is_an_error() {
        let aborted = json!({"frameId": "F", "errorText": "net::ERR_ABORTED"});
        assert!(
            super::navigation_error(
                "https://x/file.zip",
                &aborted,
                "https://x/old",
                "https://x/old"
            )
            .is_some()
        );
        // A committed reload of the same URL is fine.
        let committed = json!({"frameId": "F", "loaderId": "L"});
        assert!(
            super::navigation_error("https://x/", &committed, "https://x/", "https://x/").is_none()
        );
        // A hash navigation creates no document but does move location.href.
        let same_doc = json!({"frameId": "F"});
        assert!(
            super::navigation_error("https://x/#a", &same_doc, "https://x/", "https://x/#a")
                .is_none()
        );
        // No commit, no movement: the previous page is still loaded.
        assert!(
            super::navigation_error("https://x/file.zip", &same_doc, "https://x/", "https://x/")
                .is_some()
        );
    }

    /// One-shot HTTP fixture for the ignored live tests below: path →
    /// (status line, extra headers, body), served until `stop` or a deadline.
    #[allow(dead_code)]
    fn spawn_fixture(
        routes: Vec<(&'static str, &'static str, &'static str, &'static str)>,
    ) -> (
        std::net::SocketAddr,
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) {
        use std::io::{Read, Write};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !stop_srv.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                let Ok((mut s, _)) = listener.accept() else {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                };
                s.set_nonblocking(false).ok();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/");
                let (status, extra, body) = routes
                    .iter()
                    .find(|(p, ..)| *p == path)
                    .map(|(_, st, ex, b)| (*st, *ex, *b))
                    .unwrap_or(("404 Not Found", "", "missing"));
                let resp = format!(
                    "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        (addr, stop)
    }

    /// Live: a cookie import must succeed on a FRESH connection with no page
    /// attached (the `restore_state` / `setcookies`-before-navigation case), and
    /// the page attached afterwards must see the jar. Before the fix the import
    /// answered `-32601 'Network.setCookies' wasn't found`.
    /// Run manually: `$env:CDP_URL="http://127.0.0.1:9222"; cargo test -p
    /// webrain-core --lib -- --ignored live_cookie_import_needs_no_page_session`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_cookie_import_needs_no_page_session() {
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        assert!(
            b.tabs.lock().await.is_empty(),
            "a fresh connection has no page attached — that is the case under test"
        );
        assert!(b.browser_context.lock().await.is_none(), "default context");
        b.set_cookies(&[json!({
            "name": "wb_probe", "value": "1", "domain": "127.0.0.1", "path": "/"
        })])
        .await
        .expect("a no-page import must not hit -32601");
        let jar = b.cookies().await.expect("readback");
        assert!(
            jar.iter().any(|c| c["name"] == "wb_probe"),
            "imported cookie missing from the jar: {jar:?}"
        );
    }

    /// Live: an import on a proxied session must land in THAT session's context
    /// jar, not the default one. The proxy points at a dead port on purpose —
    /// the context (and its jar) is created regardless, and nothing navigates.
    /// Run manually: `$env:CDP_URL="http://127.0.0.1:9222"; cargo test -p
    /// webrain-core --lib -- --ignored live_cookie_import_lands_in_the_proxied_context`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_cookie_import_lands_in_the_proxied_context() {
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        // Port 9 (discard) is never a working proxy, but the context is real.
        let ctx = b
            .create_proxied_context("http://127.0.0.1:9")
            .await
            .expect("create a proxied context");
        b.set_cookies(&[json!({
            "name": "wb_ctx_probe", "value": "1", "domain": "example.test", "path": "/"
        })])
        .await
        .expect("import must go to the tracked context");
        let in_ctx = b
            .send_cmd_with(None, "Storage.getCookies", json!({"browserContextId": ctx}))
            .await
            .expect("read the context jar");
        assert!(
            in_ctx["cookies"]
                .as_array()
                .map(|c| c.iter().any(|c| c["name"] == "wb_ctx_probe"))
                .unwrap_or(false),
            "context jar = {in_ctx}"
        );
        let default = b
            .send_cmd_with(None, "Storage.getCookies", json!({}))
            .await
            .expect("read the default jar");
        assert!(
            !default["cookies"]
                .as_array()
                .map(|c| c.iter().any(|c| c["name"] == "wb_ctx_probe"))
                .unwrap_or(false),
            "the default jar must not receive a proxied session's cookie: {default}"
        );
        let _ = b.dispose_browser_context(&ctx).await;
    }

    /// Live: a redirect must be visible as the committed URL, not the request.
    /// Run manually: `$env:CDP_URL="http://127.0.0.1:9222"; cargo test -p
    /// webrain-core --lib -- --ignored live_a_redirect`.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_a_redirect_reports_the_committed_url() {
        let (addr, stop) = spawn_fixture(vec![
            ("/start", "302 Found", "Location: /final\r\n", ""),
            (
                "/final",
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html><head><title>final</title></head><body>the final page</body></html>",
            ),
        ]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        let state = b
            .navigate_opts(&format!("http://{addr}/start"), &opts)
            .await
            .expect("redirect should navigate");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(state.url.ends_with("/final"), "url = {}", state.url);
        assert!(
            state.text.contains("the final page"),
            "text = {}",
            state.text
        );
    }

    /// Live: a 204 (or any no-commit navigation) must never return the previous
    /// document's content under the new URL.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_a_204_never_returns_the_previous_page() {
        let (addr, stop) = spawn_fixture(vec![
            (
                "/old",
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html><head><title>old</title></head><body>OLD PAGE TEXT</body></html>",
            ),
            ("/empty", "204 No Content", "", ""),
        ]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.navigate_opts(&format!("http://{addr}/old"), &opts)
            .await
            .expect("first page");
        let res = b
            .navigate_opts(&format!("http://{addr}/empty"), &opts)
            .await;
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        match res {
            Err(e) => assert!(
                e.to_string().contains("did not commit") || e.to_string().contains("failed"),
                "unexpected error: {e}"
            ),
            Ok(state) => {
                assert!(state.url.ends_with("/empty"), "url = {}", state.url);
                assert!(
                    !state.text.contains("OLD PAGE TEXT"),
                    "previous document leaked under the new URL: {:?}",
                    state.text
                );
            }
        }
    }

    /// Live: a page's own metadata link must be refused before the click.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_a_metadata_click_is_refused() {
        let html = "<!doctype html><body><a id=evil href=\"http://2852039166/latest/meta-data\">metadata</a></body>";
        let path = std::env::temp_dir().join("webrain-metadata-fixture.html");
        std::fs::write(&path, html).unwrap();
        let url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.navigate_opts(&url, &opts).await.expect("fixture page");
        use crate::browser::BrowserBackend as _;
        let err = b
            .click(0)
            .await
            .expect_err("metadata click must be refused");
        assert!(err.to_string().contains("refusing"), "{err}");
    }

    /// Live: selecting a link below the fold must scroll it into view and then
    /// click it. `getContentQuads` gives viewport coordinates, so the old path
    /// dispatched the click outside the viewport and reported success without
    /// navigating.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_selector_click_below_the_fold_navigates() {
        let (addr, stop) = spawn_fixture(vec![
            (
                "/a",
                "200 OK",
                "Content-Type: text/html\r\n",
                r#"<html><body><h1>top</h1><div style="height:2000px"></div><a id="go" href="/b">go</a></body></html>"#,
            ),
            (
                "/b",
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html><body><h1>page b</h1></body></html>",
            ),
        ]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.navigate_opts(&format!("http://{addr}/a"), &opts)
            .await
            .expect("navigate to fixture");
        let below = b
            .eval_js("document.getElementById('go').getBoundingClientRect().top > innerHeight")
            .await
            .expect("measure");
        assert_eq!(
            below,
            serde_json::json!(true),
            "fixture link must be below the fold"
        );
        b.click_css("#go").await.expect("selector click");
        let mut href = String::new();
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            href = b
                .eval_js("location.href")
                .await
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            if href.ends_with("/b") {
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(
            href.ends_with("/b"),
            "click did not navigate, location={href}"
        );
    }

    /// Live: `webrain_tab list` must show the URL the page is on, not the one the
    /// tab was opened with. A click (or JS navigation) after `navigate` used to
    /// leave the cached map stale.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_list_tabs_reflects_in_page_navigation() {
        let (addr, stop) = spawn_fixture(vec![
            (
                "/a",
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html><body><h1>a</h1></body></html>",
            ),
            (
                "/b",
                "200 OK",
                "Content-Type: text/html\r\n",
                "<html><body><h1>page b</h1></body></html>",
            ),
        ]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.navigate_opts(&format!("http://{addr}/a"), &opts)
            .await
            .expect("navigate to fixture");
        // In-page navigation, the way a click or SPA route change does it.
        let _ = b
            .eval_js(&format!("location.href = 'http://{addr}/b'"))
            .await;
        let mut urls = Vec::new();
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let tabs = b.list_tabs().await.unwrap_or(serde_json::json!([]));
            urls = tabs
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|t| t["url"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if urls.iter().any(|u| u.ends_with("/b")) {
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(
            urls.iter().any(|u| u.ends_with("/b")),
            "tab list did not follow the navigation: {urls:?}"
        );
    }

    /// Live: navigation records the committed URL on the tab, so `webrain_tab
    /// list` no longer reports `about:blank` forever.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_navigate_updates_the_tab_url() {
        let (addr, stop) = spawn_fixture(vec![(
            "/p",
            "200 OK",
            "Content-Type: text/html\r\n",
            "<html><body>page</body></html>",
        )]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.open_tab("about:blank").await.expect("open tab");
        b.navigate_opts(&format!("http://{addr}/p"), &opts)
            .await
            .expect("navigate");
        let tabs = b.list_tabs().await.expect("list tabs");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let urls: Vec<String> = tabs
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|t| t["url"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            urls.iter().any(|u| u.ends_with("/p")),
            "tab url not updated: {urls:?}"
        );
    }

    /// Live: with a DEAD proxy configured, a loopback target must still load —
    /// Chrome bypasses loopback unless `proxyBypassList: "<-loopback>"` removes
    /// that bypass (the old bug).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_proxied_context_keeps_loopback_direct() {
        let (addr, stop) = spawn_fixture(vec![(
            "/loop",
            "200 OK",
            "Content-Type: text/html\r\n",
            "<html><body>loopback direct</body></html>",
        )]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        b.create_proxied_context("http://127.0.0.1:1")
            .await
            .expect("proxied context");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        let state = b
            .navigate_opts(&format!("http://{addr}/loop"), &opts)
            .await
            .expect("loopback must bypass the proxy");
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(state.text.contains("loopback direct"), "{}", state.text);
    }

    /// Live proof that a widget inside a **closed** shadow root is untouchable by
    /// page JS yet still clickable. Run manually against a real Chrome:
    ///   $env:CDP_URL="http://127.0.0.1:9333"; cargo test -p webrain-core --lib -- --ignored live_closed_shadow
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_closed_shadow_click() {
        let html = "<!doctype html><body><div id=host></div><script>\
const r = document.getElementById('host').attachShadow({mode:'closed'});\
r.innerHTML = '<button id=inner>Pay now</button>';\
r.querySelector('#inner').addEventListener('click', () => { document.title = 'CLICKED'; });\
</script></body>";
        let path = std::env::temp_dir().join("webrain-shadow-fixture.html");
        std::fs::write(&path, html).unwrap();
        let url = format!("file:///{}", path.to_string_lossy().replace('\\', "/"));

        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        b.ensure_page_attached()
            .await
            .expect("attach a page target");
        b.send_cmd("Page.navigate", json!({ "url": url }))
            .await
            .expect("navigate");
        for _ in 0..50 {
            let ready = b.eval_js("document.readyState").await.ok();
            if ready.as_ref().and_then(|v| v.as_str()) == Some("complete") {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }

        // The whole reason this path exists: page JS sees nothing.
        let seen = b
            .eval_js("document.querySelectorAll('button').length")
            .await
            .unwrap();
        assert_eq!(
            seen.as_i64(),
            Some(0),
            "a closed root must be invisible to page JS"
        );
        assert!(
            super::resolve_css_node(&b, "#inner").await.is_some(),
            "pierced resolve must reach the closed node"
        );
        b.click_css("#inner").await.expect("click_css");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let title = b.eval_js("document.title").await.unwrap();
        assert_eq!(
            title.as_str(),
            Some("CLICKED"),
            "trusted click must land inside the closed root"
        );
    }

    #[test]
    fn human_path_lands_on_target_and_varies() {
        let a = human_path(10, 10, 400, 300, 0x1111_2222_3333_4444);
        let b = human_path(10, 10, 400, 300, 0x9999_8888_7777_6666);
        // Paths must be reproducible per seed but differ between seeds — a
        // constant trace is the behavioural fingerprint camoufox avoids.
        assert_eq!(a, human_path(10, 10, 400, 300, 0x1111_2222_3333_4444));
        assert_ne!(a, b);
        // Bounded step count, and the final move sits exactly on the target so
        // the click that follows has no 2-3px jump to explain.
        assert!((12..=22).contains(&a.len()));
        assert_eq!(a.last().map(|p| (p.0, p.1)), Some((400, 300)));
        assert!(a.iter().all(|p| (6..=18).contains(&p.2)));
    }

    /// `/json/version` may identify an engine only from a discriminator it cannot
    /// cheaply forge. A Chrome-shaped `Browser` is what obscura reports too, so
    /// it must stay `unknown` rather than claim Chrome.
    #[test]
    fn engine_identity_is_claimed_only_from_its_own_token() {
        let lp = parse_engine_identity(&json!({
            "Browser": "Lightpanda/1.0",
            "User-Agent": "Mozilla/5.0 (X11; Linux x86_64) Lightpanda/1.0"
        }));
        assert_eq!(lp.family, EngineFamily::Lightpanda);
        assert_eq!(lp.version.as_deref(), Some("1.0"));

        // A product token with no version is still a proven family, version None.
        let no_version = parse_engine_identity(&json!({"Browser": "Lightpanda"}));
        assert_eq!(no_version.family, EngineFamily::Lightpanda);
        assert_eq!(no_version.version, None);
        let trailing_slash = parse_engine_identity(&json!({"Browser": "Lightpanda/"}));
        assert_eq!(trailing_slash.version, None);

        let moli = parse_engine_identity(&json!({
            "Browser": "Chrome/151.0.7922.76",
            "Moli-Version": "1.1.29"
        }));
        assert_eq!(moli.family, EngineFamily::Moli);
        assert_eq!(moli.version.as_deref(), Some("1.1.29"));

        // Chrome-shaped Browser (obscura mimics it) -> unknown, not chrome. The
        // UA says Linux like obscura's does; neither string is proof.
        let look_alike = parse_engine_identity(&json!({
            "Browser": "Chrome/145.0.7632.6",
            "User-Agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
                           (KHTML, like Gecko) Chrome/145.0.7632.6 Safari/537.36"
        }));
        assert_eq!(look_alike, EngineIdentity::unknown());

        // Empty / malformed payloads must not panic or invent an engine.
        assert_eq!(parse_engine_identity(&json!({})), EngineIdentity::unknown());
        assert_eq!(
            parse_engine_identity(&json!(null)),
            EngineIdentity::unknown()
        );
    }

    /// Lightpanda's published cut-overs are the only statically-derived claims:
    /// layout >= 1.0.5, screenshots >= 1.0.6, parallel tabs >= 1.0.7. A version
    /// that does not parse (nightly) is unknown -> null, never `false`.
    #[test]
    fn lightpanda_cut_overs_follow_the_published_versions() {
        let lp = |v: Option<&str>| EngineIdentity {
            family: EngineFamily::Lightpanda,
            version: v.map(str::to_string),
        };
        let (layout, shots, tabs) = ([1, 0, 5], [1, 0, 6], [1, 0, 7]);

        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.5")), layout), Some(true));
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.4")), layout), Some(false));
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.6")), shots), Some(true));
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.5")), shots), Some(false));
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.7")), tabs), Some(true));
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0.6")), tabs), Some(false));

        // A coarse token ("1.0") is ambiguous, not 1.0.0: unknown -> null. The
        // Lightpanda wire format can report exactly "Lightpanda/1.0", and
        // claiming layout/screenshots absent there would be a false negative.
        assert_eq!(parse_numeric_version("1.0"), None);
        assert_eq!(lightpanda_cut_over(&lp(Some("1.0")), layout), None);

        // Non-numeric versions are unknown, which must surface as null.
        assert_eq!(parse_numeric_version("nightly.5816"), None);
        assert_eq!(lightpanda_cut_over(&lp(Some("nightly.5816")), layout), None);
        assert_eq!(lightpanda_cut_over(&lp(None), layout), None);

        // Another engine's version proves nothing about Lightpanda cut-overs.
        let moli = EngineIdentity {
            family: EngineFamily::Moli,
            version: Some("1.1.29".to_string()),
        };
        assert_eq!(lightpanda_cut_over(&moli, layout), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "needs a real Chrome at CDP_URL"]
    async fn live_pointer_holder_keeps_button_down_across_calls() {
        use crate::browser::BrowserBackend;
        let (addr, stop) = spawn_fixture(vec![(
            "/pointer",
            "200 OK",
            "Content-Type: text/html\r\n",
            r#"<html><body style="margin:0"><div style="width:400px;height:300px;background:#ddd"></div>
            <script>
            window.events=[];
            for (const t of ['mousedown','mousemove','mouseup'])
              document.addEventListener(t,e=>window.events.push({t,x:e.clientX,y:e.clientY,buttons:e.buttons,trusted:e.isTrusted}));
            </script></body></html>"#,
        )]);
        let cdp = std::env::var("CDP_URL").unwrap_or_else(|_| "http://127.0.0.1:9222".into());
        let b = super::CdpBackend::connect_with_url(&cdp)
            .await
            .expect("connect to CDP_URL");
        let opts = super::NavOpts {
            wait_timeout_secs: Some(5),
            ..Default::default()
        };
        b.navigate_opts(&format!("http://{addr}/pointer"), &opts)
            .await
            .expect("navigate to fixture");
        b.pointer_down(100, 100).await.expect("pointer down");
        b.pointer_move(160, 140).await.expect("first move");
        b.pointer_move(220, 160).await.expect("second move");
        b.pointer_up().await.expect("pointer up");
        let events: Vec<serde_json::Value> = serde_json::from_str(
            b.eval_js("JSON.stringify(window.events)")
                .await
                .expect("read events")
                .as_str()
                .unwrap_or("[]"),
        )
        .unwrap();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(events.iter().any(|e| e["t"] == "mousedown"
            && e["x"] == 100
            && e["y"] == 100
            && e["buttons"] == 1
            && e["trusted"] == true));
        assert!(
            events.iter().any(|e| e["t"] == "mousemove"
                && e["x"] == 160
                && e["y"] == 140
                && e["buttons"] == 1)
        );
        assert!(
            events.iter().any(|e| e["t"] == "mousemove"
                && e["x"] == 220
                && e["y"] == 160
                && e["buttons"] == 1)
        );
        assert!(
            events.iter().any(|e| e["t"] == "mouseup"
                && e["x"] == 220
                && e["y"] == 160
                && e["buttons"] == 0)
        );
        assert!(b.pointer_up().await.is_err(), "second pointer_up must fail");
    }

    /// A backend with no socket behind it: `caps()` reads only cached probe state
    /// and the parsed identity, so it is constructible without a browser.
    fn offline_backend(engine: EngineIdentity) -> super::CdpBackend {
        let (write, _rx) = tokio::sync::mpsc::channel(1);
        super::CdpBackend {
            inner: std::sync::Arc::new(tokio::sync::Mutex::new(super::CdpConnection {
                write,
                cmd_id: 1,
            })),
            pending: Default::default(),
            tabs: Default::default(),
            active: Default::default(),
            next_id: Default::default(),
            fp: Default::default(),
            snap: Default::default(),
            net_capture: Default::default(),
            net_log: Default::default(),
            init_scripts: Default::default(),
            no_stealth: Default::default(),
            attach: Default::default(),
            browser_context: Default::default(),
            dead: Default::default(),
            single_target: Default::default(),
            batch_tabs: Default::default(),
            pointer_hold: Default::default(),
            engine,
        }
    }

    fn caps_for(engine: EngineIdentity) -> serde_json::Value {
        offline_backend(engine).caps()
    }

    #[tokio::test]
    async fn pointer_move_and_up_require_an_active_pointer_down() {
        use crate::browser::BrowserBackend;
        let backend = offline_backend(EngineIdentity::unknown());
        let move_err = backend.pointer_move(1, 2).await.unwrap_err().to_string();
        assert!(move_err.contains("requires pointer_down"), "{move_err}");
        let up_err = backend.pointer_up().await.unwrap_err().to_string();
        assert!(up_err.contains("requires pointer_down"), "{up_err}");
    }

    /// caps() is additive: the pre-existing keys keep their types, and an
    /// unproven engine reports `null`, never a guessed `false`.
    #[test]
    fn caps_keep_the_existing_keys_and_stay_tri_state() {
        let caps = caps_for(EngineIdentity::unknown());
        assert!(caps["transport"].is_string());
        assert!(caps["parallel_tabs"].is_null() || caps["parallel_tabs"].is_u64());
        assert!(caps["single_target"].is_null() || caps["single_target"].is_boolean());
        assert!(caps["stealth"].is_boolean());
        assert_eq!(caps["engine"], "unknown");
        assert!(caps["version"].is_null());
        for key in [
            "layout",
            "screenshots",
            "pdf",
            "a11y",
            "trusted_input",
            "geo_emulation",
        ] {
            assert!(caps[key].is_null(), "{key} must be null when unproven");
        }
    }

    /// The parser feeds caps() end to end: a parsed Lightpanda 1.0.6 proves
    /// layout + screenshots, disproves nothing it cannot (pdf/a11y stay null),
    /// and does not yet support parallel tabs.
    #[test]
    fn caps_derive_only_lightpanda_cut_overs() {
        let caps = caps_for(parse_engine_identity(
            &json!({"Browser": "Lightpanda/1.0.6"}),
        ));
        assert_eq!(caps["engine"], "lightpanda");
        assert_eq!(caps["version"], "1.0.6");
        assert_eq!(caps["layout"], true);
        assert_eq!(caps["screenshots"], true);
        assert_eq!(caps["parallel_tabs_supported"], false);
        for key in ["pdf", "a11y", "trusted_input", "geo_emulation"] {
            assert!(caps[key].is_null(), "{key} is not proven by a version");
        }
    }
}
