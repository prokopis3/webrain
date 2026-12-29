/// A single page operation result: navigation, interaction, or extraction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageResult {
    pub url: String,
    pub title: Option<String>,
    pub content: Option<String>,
    pub error: Option<String>,
    pub duration_ms: u64,
}

/// What the browser returned after navigating to a URL.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PageState {
    pub url: String,
    pub title: String,
    /// Visible text (not full HTML — keeps MCP tokens manageable).
    pub text: String,
    /// Interactive elements indexed by position for click/type tools.
    pub elements: Vec<InteractiveElement>,
    /// Same-origin internal links (deduped) — one-call crawl discovery.
    pub links: Vec<String>,
    /// Anti-bot challenge/block kind (`cloudflare_challenge`, `blocked`, `captcha`) when detected.
    pub challenge: Option<String>,
    /// Loaded but stripped to almost no interactivity (bot-limited shell).
    /// Soft hint, not a block. `#[serde(default)]` so old serialized states load.
    #[serde(default)]
    pub crippled: bool,
    /// Chrome error page (dead domain / cert / server error). spider-rs
    /// `is_chrome_error_page` borrow — the `ERR_*` code, or "CHROME_ERROR" for a
    /// generic interstitial. Lets the LLM stop scraping garbage error pages.
    #[serde(default)]
    pub chrome_error: Option<String>,
}

/// Does a cookie domain cover `host`? `.example.com` and `example.com` cover
/// `app.example.com`; `other.example.com` does not, and a suffix match must fall
/// on a dot boundary (`evil-example.com` is not `example.com`).
pub fn cookie_domain_covers(domain: &str, host: &str) -> bool {
    let d = domain.trim_start_matches('.').to_ascii_lowercase();
    let host = host.trim_start_matches('.').to_ascii_lowercase();
    if d.is_empty() || host.is_empty() {
        return false;
    }
    host == d || host.ends_with(&format!(".{d}"))
}

/// Cookies in a `Storage.getCookies` jar that belong to `host` (parent-domain
/// rules included). `op=cookies` exported the WHOLE profile jar before this, so
/// one session could read another site's HttpOnly tokens.
pub fn cookies_for_host(jar: &[serde_json::Value], host: &str) -> Vec<serde_json::Value> {
    jar.iter()
        .filter(|c| cookie_domain_covers(c["domain"].as_str().unwrap_or(""), host))
        .cloned()
        .collect()
}

/// How many of the cookies just sent the jar actually holds (name + domain),
/// the honest import readback. The old `readback` counted the whole jar, so a
/// 100 % failed import looked like `set: 3, readback: 42`.
pub fn imported_cookie_count(jar: &[serde_json::Value], sent: &[serde_json::Value]) -> usize {
    let key = |c: &serde_json::Value| {
        (
            c["name"].as_str().unwrap_or("").to_ascii_lowercase(),
            c["domain"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches('.')
                .to_ascii_lowercase(),
        )
    };
    let wanted: std::collections::HashSet<(String, String)> = sent.iter().map(key).collect();
    jar.iter().filter(|c| wanted.contains(&key(c))).count()
}

/// Why Chrome would reject each imported cookie, predicted before the network
/// call so `setcookies` can name the drop instead of returning a silent
/// `accepted` shortfall. Only rules Chrome applies at `Network.setCookies`:
/// `SameSite=None` requires `Secure`, a name is required, and an expiry in the
/// past is dropped. Secure-over-http cannot be judged here (no origin).
pub fn cookie_import_problems(
    sent: &[serde_json::Value],
    now_epoch: u64,
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for c in sent {
        let name = c["name"].as_str().unwrap_or("");
        let domain = c["domain"].as_str().unwrap_or("");
        let reason = if name.trim().is_empty() {
            Some("missing name")
        } else if c["sameSite"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("none"))
            && c["secure"].as_bool() != Some(true)
        {
            Some("SameSite=None requires Secure")
        } else if let Some(expires) = c["expires"].as_f64()
            && expires > 0.0
            && expires < now_epoch as f64
        {
            Some("expires in the past")
        } else {
            None
        };
        if let Some(reason) = reason {
            out.push(serde_json::json!({
                "name": name, "domain": domain, "reason": reason
            }));
        }
    }
    out
}

/// A cookie/consent wall is a gate too: the body is the CMP banner, not the
/// article. Only CMP UI copy counts (accept/manage/preferences wording); a
/// long article that merely discusses cookies is not a wall. Returns the kind
/// `"consent"` so a caller can name the gate separately from anti-bot blocks.
pub fn detect_consent(title: &str, text: &str) -> Option<String> {
    let hay = format!("{title}\n{text}").to_ascii_lowercase();
    const MARKERS: &[&str] = &[
        "we value your privacy",
        "before you continue",
        "accept all cookies",
        "manage cookie preferences",
        "your privacy choices",
        "consent to the use of cookies",
        "we use cookies to improve",
    ];
    let hits = MARKERS.iter().filter(|m| hay.contains(*m)).count();
    // A real article is long; a wall is a short page whose visible text is the
    // banner. Two markers are decisive even on a longer page.
    let short = text.chars().count() < 1500;
    (hits >= 2 || (hits >= 1 && short)).then(|| "consent".to_string())
}

/// Classify a page as an anti-bot challenge/block page from its title+visible text.
/// crawl4ai `antibot_detector`, trimmed to the markers we actually hit. No HTML/network.
/// ponytail: tiny marker list; add structural HTML markers if sites evade it.
pub fn detect_antibot(title: &str, text: &str) -> Option<String> {
    if let Some(kind) = detect_antibot_strong(title, text) {
        return Some(kind);
    }
    let hay = format!("{title}\n{text}").to_ascii_lowercase();
    // Generic phrases that can appear in legitimate prose ("forbidden",
    // "access denied", "just a moment") — require TWO corroborating markers
    // before declaring a challenge, so a support article that merely mentions
    // one isn't misread as a blocked page (challenge gates whether the LLM
    // keeps scraping).
    const WEAK: &[(&str, &str)] = &[
        ("cloudflare_challenge", "checking your browser"),
        ("cloudflare_challenge", "just a moment"),
        ("cloudflare_challenge", "verify you are human"),
        ("blocked", "access denied"),
        ("blocked", "forbidden"),
    ];
    let hits: Vec<&str> = WEAK
        .iter()
        .filter(|(_, m)| hay.contains(m))
        .map(|(kind, _)| *kind)
        .collect();
    if hits.len() >= 2 {
        if hits.contains(&"cloudflare_challenge") {
            return Some("cloudflare_challenge".to_string());
        }
        return Some(hits[0].to_string());
    }
    None
}

/// Strong technical markers only: no prose heuristic.
///
/// The batch path fails a whole ROW on this verdict, so it must not fire on a
/// documentation page whose body merely quotes "403 Forbidden" or lists
/// `ERR_NAME_NOT_RESOLVED`. Callers that want the full (prose-aware) read still
/// use `detect_antibot`.
pub fn detect_antibot_strong(title: &str, text: &str) -> Option<String> {
    let t = title.to_ascii_lowercase();
    let b = text.to_ascii_lowercase();
    // Interstitials are short; a long page that merely discusses a vendor is not
    // a gate. The batch path fails a whole row on this verdict, so length is part
    // of the check.
    let short = text.chars().count() <= 1200;
    // "Check your browser" / "Verify you are human" are Cloudflare's own copy and
    // are distinctive enough alone. "Just a moment" is ordinary prose (a blog
    // post, a docs page), so it needs the Ray ID / security-verification body a
    // real interstitial always carries.
    if b.contains("checking your browser")
        || b.contains("verify you are human")
        || b.contains("enable javascript and cookies to continue")
    {
        return Some("cloudflare_challenge".to_string());
    }
    if t.contains("just a moment")
        && (b.contains("ray id") || b.contains("security verification") || b.contains("cloudflare"))
    {
        return Some("cloudflare_challenge".to_string());
    }
    // Vendor copy that does not appear in ordinary prose. "forbidden"/"access
    // denied" stay OUT: they appear in real articles, and that is the false
    // positive the batch path cannot afford.
    const STRONG: &[(&str, &str)] = &[
        ("cloudflare_challenge", "__cf_chl"),
        ("cloudflare_challenge", "challenge-platform"),
        ("blocked", "cf-error-code"),
        ("blocked", "sorry, you have been blocked"),
        ("blocked", "access to this page has been denied"),
        ("blocked", "pardon our interruption"),
        ("blocked", "incapsula incident id"),
        ("blocked", "request unsuccessful"),
        ("captcha", "unusual traffic"),
    ];
    for (kind, m) in STRONG {
        if short && b.contains(m) {
            return Some(kind.to_string());
        }
    }
    None
}

/// Classify an HTTP status+body as an anti-bot gate, for the browserless paths.
///
/// Different inputs from `detect_antibot`: the body is HTML (so markup markers
/// are visible), the status is known, and `cf-mitigated: challenge` is the one
/// header Cloudflare documents as definitive. Only called for `status >= 400`,
/// which is what keeps the every-CF-page JSD script (`challenge-platform`) from
/// turning a healthy page into a false positive.
pub fn classify_http_gate(status: u16, cf_mitigated: Option<&str>, body: &str) -> Option<String> {
    if status < 400 {
        return None;
    }
    if cf_mitigated.is_some_and(|v| v.to_ascii_lowercase().contains("challenge")) {
        return Some("cloudflare_challenge".to_string());
    }
    let b = body.to_ascii_lowercase();
    let has = |m: &str| b.contains(m);
    if has("__cf_chl")
        || has("challenge-form")
        || has("/cdn-cgi/challenge-platform/")
        || has("cf-error-code")
        || has("enable javascript and cookies to continue")
        || has("checking your browser")
        || has("verify you are human")
        || (has("just a moment") && (has("ray id") || has("security verification")))
    {
        return Some("cloudflare_challenge".to_string());
    }
    if has("cf-turnstile")
        || has("g-recaptcha")
        || has("h-captcha")
        || has("captcha-delivery.com")
        || has("px-captcha")
        || has("aws-waf-token")
        || has("_incapsula_resource")
    {
        return Some("captcha".to_string());
    }
    if has("sorry, you have been blocked")
        || has("access to this page has been denied")
        || has("pardon our interruption")
        || has("incapsula incident id")
        || has("unusual traffic")
        || has("request unsuccessful")
    {
        return Some("blocked".to_string());
    }
    None
}

/// The in-page DOM signals a title/text check cannot see (widget classes,
/// challenge iframes, `window.KPSDK`). The probe returns a list of vendor keys;
/// `detect_antibot_with_signals` turns them into the same `challenge` kinds.
/// A login form with a CAPTCHA widget is NOT a block, so widget signals are
/// suppressed when the page has a password field.
pub const ANTIBOT_JS: &str = r#"
(() => {
  const q = (s) => !!document.querySelector(s);
  const login = q('input[type="password"]');
  const hit = [];
  if (q('#challenge-form, #challenge-stage, #cf-chl-widget, #cf-please-wait')) hit.push('cloudflare');
  if (!login && q('.cf-turnstile, [name="cf-turnstile-response"]')) hit.push('turnstile');
  if (!login && q('.g-recaptcha, iframe[src*="recaptcha/"]')) hit.push('recaptcha');
  if (!login && q('.h-captcha, [name="h-captcha-response"]')) hit.push('hcaptcha');
  if (q('#px-captcha, iframe[src*="px-captcha"], iframe[src*="captcha.px-cdn.net"]')) hit.push('perimeterx');
  if (q('iframe[src*="captcha-delivery.com"]')) hit.push('datadome');
  if (q('iframe[src*="_Incapsula_Resource"]')) hit.push('imperva');
  if (window.KPSDK) hit.push('kasada');
  return hit;
})()
"#;

/// `detect_antibot` plus the markup-only signals `ANTIBOT_JS` found. A vendor
/// key that can only mean a block (Cloudflare's challenge form, a press-and-hold
/// widget, a challenge iframe) wins; everything else falls back to the text
/// classifier.
pub fn detect_antibot_with_signals(title: &str, text: &str, signals: &[String]) -> Option<String> {
    let has = |k: &str| signals.iter().any(|s| s == k);
    if has("cloudflare") {
        return Some("cloudflare_challenge".to_string());
    }
    if has("turnstile")
        || has("recaptcha")
        || has("hcaptcha")
        || has("perimeterx")
        || has("datadome")
        || has("imperva")
        || has("kasada")
        || has("aws")
    {
        return Some("captcha".to_string());
    }
    detect_antibot(title, text)
}

/// A page Chrome rendered for a dead/cert/5xx URL (spider-rs
/// `is_chrome_error_page`/`extract_chrome_error_code` borrow): the error page
/// LOOKS like content, so the LLM scrapes garbage silently. Returns the `ERR_*`
/// code when present, else "CHROME_ERROR" for a generic interstitial. Title+
/// text only (no HTML/network), mirrors `detect_antibot`.
pub fn detect_chrome_error(title: &str, text: &str) -> Option<String> {
    let hay = format!("{title}\n{text}");
    // Chrome error pages carry a code — ERR_NAME_NOT_RESOLVED, DNS_PROBE_STARTED,
    // NET::ERR_CERT_* … grab the first one.
    let extract = |region: &str| -> Option<String> {
        for marker in ["ERR_", "DNS_"] {
            if let Some(i) = region.find(marker) {
                let code: String = region[i..]
                    .chars()
                    .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == '_')
                    .collect();
                if !code.is_empty() {
                    return Some(code);
                }
            }
        }
        None
    };
    // A code in the <title> is authoritative — real interstitials put it there.
    if let Some(code) = extract(title) {
        return Some(code);
    }
    // Interstitials without a bare code (apostrophe may be curly — match both).
    let l = hay.to_ascii_lowercase();
    const PHRASES: &[&str] = &[
        "this site can't be reached",
        "this site can’t be reached",
        "this page isn’t working",
        "this page isn't working",
        "your connection is not private",
        "no internet",
    ];
    // A body-only code needs a corroborating interstitial phrase — an ordinary
    // support article that merely mentions "ERR_*" must not be flagged as dead.
    if PHRASES.iter().any(|p| l.contains(*p)) {
        if let Some(code) = extract(&hay) {
            return Some(code);
        }
        return Some("CHROME_ERROR".to_string());
    }
    None
}

/// A loaded page with almost no *visible* interactive elements and no challenge
/// is likely a bot-limited "crippled" shell (YouTube/Twitter/X serve stripped
/// pages to automation). Soft hint, not a block.
///
/// Counts visible elements only: a stripped shell can still expose a dozen
/// invisible footer links, and a raw `elements.len()` read those as a healthy
/// page — silently suppressing the hint on exactly the pages it targets.
/// ponytail: naive count heuristic; a <5-visible-element real page (login) trips
/// it too — raise the threshold or scope per-site if it's noisy.
pub fn detect_crippled(challenge: &Option<String>, elements: &[InteractiveElement]) -> bool {
    let visible = elements.iter().filter(|e| e.visible).count();
    challenge.is_none() && visible < 5
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InteractiveElement {
    pub index: usize,
    pub tag: String,
    pub text: String,
    pub selector: String,
    pub visible: bool,
}

/// JS that indexes interactive elements for click/type tools (shared by
/// navigate and snapshot so both produce identical element lists).
/// Interaction is index-based only (querySelectorAll order); precise
/// selectors for extraction come from webrain_a11y (css_path/xpath).
/// Housed here (not in a backend module) so the backend-agnostic
/// `BrowserBackend::snapshot` default doesn't depend on a concrete backend.
pub const ELEMENTS_JS: &str = r#"
        (() => {
            const esc = (s) => (window.CSS && CSS.escape) ? CSS.escape(s) : s.replace(/([^a-zA-Z0-9_-])/g, '\\$1');
            // Index-stable unique selector: id → class → nth-of-type chain from
            // body. A bare tag name ("input") is NOT used — DOM.querySelector
            // would resolve it to the FIRST match, not the element at `index`
            // (broke DOM.setFileInputFiles for id/class-less <input type=file>).
            const uniqSel = (el) => {
                if (el.id) return '#' + esc(el.id);
                if (el.className && typeof el.className === 'string' && el.className.trim()) return '.' + esc(el.className.trim().split(/\s+/)[0]);
                const parts = [];
                let cur = el;
                while (cur && cur.nodeType === 1 && cur !== document.documentElement) {
                    let nth = 1, sib = cur.previousElementSibling;
                    while (sib) { if (sib.tagName === cur.tagName) nth++; sib = sib.previousElementSibling; }
                    parts.unshift(cur.tagName.toLowerCase() + ':nth-of-type(' + nth + ')');
                    cur = cur.parentNode;
                }
                return parts.join(' > ') || el.tagName.toLowerCase();
            };
            const elems = document.querySelectorAll('a, button, input, select, textarea, [role="button"]');
            return Array.from(elems).slice(0, 60).map((el, i) => ({
                index: i,
                tag: el.tagName.toLowerCase(),
                text: (el.type === 'password' ? '' : (el.textContent || el.value || '')).trim().substring(0, 80),
                selector: uniqSel(el),
                // getClientRects, not offsetParent: offsetParent is null for
                // position:fixed (a real visible button) and for every element on
                // an engine with compatibility geometry (Moli's default
                // LayoutPolicy::Mock), which flagged healthy pages as `crippled`.
                visible: el.getClientRects().length > 0
            }));
        })()
        "#;

/// Console/exception collector, installed at document start so the page's own
/// load-time errors are still in the buffer when `webrain_console` asks for them.
///
/// The lazy alternative (inject the listener on the first `console` call) can
/// never see an error thrown before that call, which is the whole case worth
/// debugging: "the SPA never mounted". Installed in the page rather than read off
/// `Runtime.consoleAPICalled` because `Runtime.enable` marks the debugger as
/// attached — the loudest automation leak we avoid (see `attach_and_init`).
/// Drains must `splice()` the SAME array; `__wr_logs` is read at push time so a
/// replaced array would silently swallow every later entry.
pub const CONSOLE_CAPTOR_JS: &str = r#"
    (() => {
        if (window.__wr_logs) return;
        window.__wr_logs = [];
        const fmt = (a) => {
            try {
                if (typeof a === 'string') return a;
                if (a instanceof Error) return a.message;
                return JSON.stringify(a);
            } catch (e) { return String(a); }
        };
        // Shortcut: 200 entries per page, then silence — a page logging in a
        // loop must not grow the buffer unbounded. Raise if truncated logs hurt.
        const push = (type, args) => {
            const buf = window.__wr_logs;
            if (buf && buf.length < 200) {
                buf.push({ type: type, text: Array.prototype.map.call(args, fmt).join(' ').slice(0, 300) });
            }
        };
        // Covers console.error/warn only: page errors are the field agents act on,
        // and patching every level buys noise, not signal.
        try {
            ['error', 'warn'].forEach((l) => {
                const orig = console[l];
                console[l] = function () { push(l, arguments); return orig.apply(this, arguments); };
            });
        } catch (e) { /* console frozen by the page: uncaught-error capture below still works */ }
        window.addEventListener('error', (e) => push('error', [e.message || '']), true);
        window.addEventListener('unhandledrejection', (e) => push('rejection', [e.reason || '']));
    })()
"#;

/// JS that collects deduped same-origin links (capped) for the PageState `links`
/// field. LinkExtractor-level quality: canonicalize, filter non-http
/// schemes, strip fragments, drop content-obvious extensions (images, fonts,
/// pdf, archives, ico, css/js), dedupe in insertion order. Turns "crawl +
/// internal links" into a single navigate call.
/// ponytail: returns the array directly (like ELEMENTS_JS) so returnByValue gives
/// a JSON array — JSON.stringify would make from_value::<Vec<_>>() fail.
/// Page links for a crawl frontier: every http(s) `<a>`/`<area>` href, resolved
/// against the document, deduped and ordered. Unlike `LINKS_JS` (the navigator's
/// same-origin sample) this keeps external links and has no 200-item cap; the
/// spider applies its own domain/allow/deny filters.
pub const PAGE_LINKS_JS: &str = r#"(() => {
    const out = new Set();
    for (const el of document.querySelectorAll('a[href], area[href]')) {
        const raw = el.getAttribute('href') || '';
        if (!raw || raw.startsWith('#')) continue;
        if (raw.toLowerCase().startsWith('javascript:')) continue;
        let u = '';
        try { u = new URL(raw, document.baseURI).href; } catch (e) { continue; }
        if (!/^https?:/i.test(u)) continue;
        out.add(u);
    }
    return [...out];
})()"#;

pub const LINKS_JS: &str = r#"
    (() => {
        try {
            const origin = location.origin;
            const skipExt = new Set(['pdf','zip','rar','7z','tar','gz','xz','bz2',
                'jpg','jpeg','png','gif','webp','avif','svg','ico','bmp','tif','tiff',
                'woff','woff2','ttf','otf','eot',
                'mp4','webm','mp3','ogg','wav','mov','avi','m4a',
                'css','js','json','xml','rss',
                'exe','dmg','iso','apk','msi']);
            const seen = new Set();
            const out = [];
            for (const el of document.querySelectorAll('a[href], area[href]')) {
                const raw = el.href || '';
                if (!raw) continue;
                // strip fragment + trailing slash; drop non-http
                let u = raw;
                const hash = u.indexOf('#');
                if (hash > -1) u = u.slice(0, hash);
                // drop non-http(s) schemes (mailto, javascript, tel, file, etc.)
                if (!u.startsWith('http://') && !u.startsWith('https://')) continue;
                // same-origin only
                if (!u.startsWith(origin)) continue;
                // trailing-slash normalise
                const qp = u.indexOf('?');
                let path = qp > -1 ? u.slice(0, qp) : u;
                if (path.endsWith('/')) u = u.slice(0, path.length - 1) + (qp > -1 ? u.slice(qp) : '');
                // drop known non-content extensions
                const seg = u.split('/').pop() || '';
                const dot = seg.lastIndexOf('.');
                if (dot > -1 && skipExt.has(seg.slice(dot + 1).toLowerCase())) continue;
                if (seen.has(u)) continue;
                seen.add(u);
                if (out.push(u) >= 200) break;
            }
            return out;
        } catch (e) { return []; }
    })()
    "#;

/// Abstraction over a browser backend.
/// ponytail: trait with async_trait when needed; dyn dispatch for now.
#[async_trait::async_trait]
pub trait BrowserBackend: Send + Sync {
    async fn navigate(&self, url: &str) -> anyhow::Result<PageState>;
    async fn screenshot(&self, full_page: bool) -> anyhow::Result<Vec<u8>>;

    /// Screenshot with an explicit image format. Chrome/Chromium encode
    /// `png` | `jpeg` | `webp` inside `Page.captureScreenshot`, so choosing a
    /// format costs no dependency and no re-encode pass; engines that cannot
    /// honour it return their default encoding instead of failing.
    async fn screenshot_fmt(
        &self,
        full_page: bool,
        _format: &str,
        _quality: u8,
    ) -> anyhow::Result<Vec<u8>> {
        self.screenshot(full_page).await
    }
    async fn evaluate(&self, js: &str) -> anyhow::Result<serde_json::Value>;
    async fn click(&self, index: usize) -> anyhow::Result<()>;
    async fn type_text(&self, index: usize, text: &str) -> anyhow::Result<()>;
    /// Type text character-by-character with a per-keystroke delay (human-like
    /// pacing; Google flags a whole-string insertText). Backends without
    /// per-char input fall back to a single insertText.
    async fn type_text_delayed(
        &self,
        index: usize,
        text: &str,
        _delay_ms: u64,
    ) -> anyhow::Result<()> {
        self.type_text(index, text).await
    }
    async fn scroll(&self, direction: &str) -> anyhow::Result<()>;

    /// Trusted wheel at (x,y) with an explicit signed delta — scrolls whatever
    /// sits under that point (captcha modal, side panel, inner list) instead of
    /// the window. Backends without wheel input fall back to the window scroll.
    async fn scroll_at(
        &self,
        direction: &str,
        _x: i64,
        _y: i64,
        _delta: f64,
    ) -> anyhow::Result<()> {
        self.scroll(direction).await
    }
    /// Press a key (Enter, Tab, ArrowDown...) in the focused element. Trusted
    /// CDP Input when supported, JS fallback (Enter -> form.submit) otherwise.
    async fn press(&self, key: &str) -> anyhow::Result<()>;
    /// Trusted click at raw viewport coords (cross-origin iframes / reCAPTCHA).
    async fn click_coords(&self, x: i64, y: i64) -> anyhow::Result<()>;
    /// Trace a human-like mouse path toward (x,y) (eased, jittered steps) before
    /// a click — a real pointer travels, it doesn't teleport. Backends without
    /// trusted input no-op (the click still lands).
    async fn mouse_move_human(&self, _x: i64, _y: i64) -> anyhow::Result<()> {
        Ok(())
    }
    /// Hard-reload the current page bypassing cache (Ctrl+Shift+R) — drops the
    /// anti-bot state Google set on a flagged request; the manual recipe that
    /// beats the /sorry wall. Default falls back to location.reload() (best-
    /// effort; CDP backends override with Page.reload ignoreCache:true — the
    /// boolean is non-standard and ignored by browsers).
    async fn reload_hard(&self) -> anyhow::Result<()> {
        self.evaluate("location.reload(); true").await.map(|_| ())
    }

    /// Trusted drag (press at x1,y1 → move with the button held → release at
    /// x2,y2) for drag-and-drop / slider CAPTCHAs. Crosses cross-origin iframes.
    /// `hold_ms` = how long to sit on the handle after pressing, before moving.
    async fn drag(
        &self,
        _x1: i64,
        _y1: i64,
        _x2: i64,
        _y2: i64,
        _hold_ms: u64,
    ) -> anyhow::Result<()> {
        anyhow::bail!("drag not supported by this backend")
    }
    /// Trusted path drag: press at points[0], move through every point with the
    /// button held (one continuous stroke, like painting), release at the last
    /// point. For curve captchas ("draw the curve") that reject multi-stroke
    /// drags; `hold_ms` is the dwell before the first move.
    async fn drag_path(&self, _points: &[(i64, i64)], _hold_ms: u64) -> anyhow::Result<()> {
        anyhow::bail!("drag_path not supported by this backend")
    }
    /// Trusted press-and-hold at (x,y) for `ms`, then release. For "Press & Hold
    /// to confirm you are a human" widgets (PerimeterX/HUMAN), which only fire
    /// after a long mousedown — a click or a 150 ms drag never registers.
    async fn hold_at(&self, _x: i64, _y: i64, _ms: u64) -> anyhow::Result<()> {
        anyhow::bail!("hold_at not supported by this backend")
    }
    /// Trusted pointer-down at (x,y), left button held across calls. Pair with
    /// `pointer_move` (screenshot/eval between moves) and `pointer_up` to steer
    /// any drag while keeping the button held. One active gesture per backend.
    async fn pointer_down(&self, _x: i64, _y: i64) -> anyhow::Result<()> {
        anyhow::bail!("pointer_down not supported by this backend")
    }
    /// Move the already-held pointer to (x,y). Requires a preceding
    /// `pointer_down`; releases nothing.
    async fn pointer_move(&self, _x: i64, _y: i64) -> anyhow::Result<()> {
        anyhow::bail!("pointer_move not supported by this backend")
    }
    /// Release the held pointer at its last position. Requires `pointer_down`.
    async fn pointer_up(&self) -> anyhow::Result<()> {
        anyhow::bail!("pointer_up not supported by this backend")
    }
    async fn get_html(&self) -> anyhow::Result<String>;

    /// Register a JS init script (agent-browser `--init-script` borrow): runs
    /// before every FUTURE navigation via Page.addScriptToEvaluateOnNewDocument.
    async fn add_init_script(&self, _js: &str) -> anyhow::Result<()> {
        anyhow::bail!("add_init_script not supported by this backend")
    }

    /// Open a new tab at `url`; returns a tab id. Multi-page backends only.
    async fn open_tab(&self, _url: &str) -> anyhow::Result<String> {
        anyhow::bail!("open_tab not supported by this backend")
    }
    /// Switch the active tab by id.
    async fn activate_tab(&self, _id: &str) -> anyhow::Result<()> {
        anyhow::bail!("activate_tab not supported by this backend")
    }
    /// Close a tab by id.
    async fn close_tab(&self, _id: &str) -> anyhow::Result<()> {
        anyhow::bail!("close_tab not supported by this backend")
    }

    /// Navigate a SPECIFIC tab (id from `open_tab`), leaving the active tab alone.
    ///
    /// The default falls back to the active-tab call, so a backend without
    /// per-tab addressing still works — its "parallel" callers simply serialize.
    /// `CdpBackend` overrides this with a real session, which is what makes
    /// several engine SERPs run at once on one Chrome.
    async fn navigate_tab(&self, _tab: &str, url: &str) -> anyhow::Result<()> {
        self.navigate(url).await.map(|_| ())
    }
    /// Can this backend drive more than one tab at a time? Callers that would
    /// otherwise probe with `open_tab` ask this instead (a probe tab changes the
    /// browser's focus state and costs a round trip). False by default.
    fn multi_tab(&self) -> bool {
        false
    }
    /// Evaluate JS in a specific tab (default: the active tab).
    async fn eval_tab(&self, _tab: &str, js: &str) -> anyhow::Result<serde_json::Value> {
        self.evaluate(js).await
    }
    /// HTML of a specific tab (default: the active tab).
    async fn html_tab(&self, _tab: &str) -> anyhow::Result<String> {
        self.get_html().await
    }
    /// List open tabs: [{id, url, active}].
    async fn list_tabs(&self) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("list_tabs not supported by this backend")
    }
    /// Accessibility-tree snapshot of the current page (read-only; interact via elements[]).
    async fn a11y(&self) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("a11y not supported by this backend")
    }

    /// TRUSTED, evaluate-free element discovery: viewport center of the FIRST
    /// element matching `css` with a real layout rect, via the DOM domain
    /// (DOM.querySelectorAll → DOM.getContentQuads) — no page JS runs.
    /// None on backends without DOM/layout support (caller falls back).
    async fn element_center(&self, _css: &str) -> Option<(i64, i64)> {
        None
    }

    /// TRUSTED, evaluate-free consent-button discovery via the accessibility
    /// tree (Accessibility.getFullAXTree → backendDOMNodeId → getContentQuads):
    /// phase 1 = a button/link whose accessible name matches `patterns`;
    /// phase 2 = the last visible button/link. Returns (x, y, tag).
    async fn consent_button(&self, _patterns: &[&str]) -> Option<(i64, i64, String)> {
        None
    }

    /// TRUSTED, evaluate-free current URL (Page.getFrameTree — no page JS).
    async fn current_url(&self) -> Option<String> {
        None
    }

    /// Type into the FOCUSED element with real per-key Input.dispatchKeyEvent
    /// (no evaluate; the target field must already be focused/clicked).
    async fn type_focused(&self, _text: &str, _delay_ms: u64) -> anyhow::Result<()> {
        anyhow::bail!("type_focused not supported by this backend")
    }

    /// Prefetch / discovery-only navigation: visit `url` and return its outbound
    /// links, skipping full content extraction. Fast path for site-mapping
    /// (crawl4ai `prefetch=True`). Default impl falls back to navigate+evaluate.
    async fn discover_links(&self, url: &str) -> anyhow::Result<Vec<String>> {
        self.navigate(url).await?;
        let v = self.evaluate(PAGE_LINKS_JS).await?;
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

    /// Capture a rectangular region of the page in CSS px (PixelRAG-style tiles).
    /// `scale` upscales the capture (>1 = higher-res output — the crop+upscale
    /// precision pass for small captcha tiles the 2B vision model misreads).
    async fn screenshot_clip(
        &self,
        _x: f64,
        _y: f64,
        _width: f64,
        _height: f64,
        _scale: f64,
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("screenshot_clip not supported by this backend")
    }

    /// Evaluate JS inside a cross-origin iframe's isolated world (reCAPTCHA
    /// puzzle bframe, challenge frames) where parent-page JS can't reach.
    /// Returns None when the backend can't do it (non-CDP) or the frame isn't
    /// found — callers fall back to vision-locate heuristics.
    async fn eval_in_frame(
        &self,
        _url_contains: &str,
        _js: &str,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        Ok(None)
    }

    /// `eval_in_frame` with a cross-origin (OOPIF) fallback and a target-selection
    /// policy (`"first"` | `"largest"`). The default keeps the plain in-process
    /// behaviour; CDP backends override it to attach to out-of-process iframe
    /// targets, which `Page.getFrameTree` can never list (hCaptcha, Turnstile,
    /// Stripe Elements) — see `CdpBackend::eval_in_frame_pick`.
    async fn eval_in_frame_pick(
        &self,
        url_contains: &str,
        expression: &str,
        _pick: &str,
    ) -> anyhow::Result<Option<serde_json::Value>> {
        self.eval_in_frame(url_contains, expression).await
    }

    /// Save the current page as PDF.
    async fn pdf(&self) -> anyhow::Result<Vec<u8>> {
        anyhow::bail!("pdf not supported by this backend")
    }

    /// Re-capture the current page state without navigating (D1: skip if unchanged).
    async fn snapshot(&self) -> anyhow::Result<PageState> {
        let url = self
            .evaluate("location.href")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let title = self
            .evaluate("document.title")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let text: String = self
            .evaluate("document.body ? document.body.innerText || '' : ''")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string();
        let elements_val = self.evaluate(ELEMENTS_JS).await?;
        // An empty `elements` from a failed eval (Null / wrong shape) must not
        // mislabel a healthy page as a bot-limited "crippled" shell.
        let elements_ok = elements_val.is_array();
        let elements: Vec<InteractiveElement> =
            serde_json::from_value(elements_val).unwrap_or_default();
        let links: Vec<String> =
            serde_json::from_value(self.evaluate(LINKS_JS).await?).unwrap_or_default();
        let challenge = detect_antibot(&title, &text);
        let crippled = elements_ok && detect_crippled(&challenge, &elements);
        let chrome_error = detect_chrome_error(&title, &text);
        Ok(PageState {
            url,
            title,
            text: text.chars().take(8000).collect(),
            elements,
            links,
            challenge,
            crippled,
            chrome_error,
        })
    }

    fn backend_name(&self) -> &'static str;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(index: usize, visible: bool) -> InteractiveElement {
        InteractiveElement {
            index,
            tag: "a".to_string(),
            text: String::new(),
            selector: format!("a:nth-of-type({})", index + 1),
            visible,
        }
    }

    /// A CMP banner is a gate, but a long article about cookies is not.
    #[test]
    fn a_consent_wall_is_a_gate_but_a_cookie_article_is_not() {
        assert_eq!(
            detect_consent(
                "",
                "We value your privacy. Accept all cookies to continue to the site."
            ),
            Some("consent".to_string())
        );
        assert_eq!(
            detect_consent("", "Accept all cookies"),
            Some("consent".to_string()),
            "short page + CMP copy"
        );
        let long = "A cookie policy article with details. ".repeat(200);
        assert_eq!(
            detect_consent(
                "Privacy policy",
                &format!("{long} The phrase we value your privacy appears here.")
            ),
            None,
            "long content is not a wall"
        );
    }

    /// A failed cookie import must say why, not just report a short `accepted`.
    #[test]
    fn cookie_import_problems_name_the_likely_drops() {
        let now = 1_700_000_000u64;
        let problems = cookie_import_problems(
            &[
                serde_json::json!({"name": "a", "domain": "x", "sameSite": "None"}),
                serde_json::json!({"name": "b", "domain": "x", "sameSite": "None", "secure": true}),
                serde_json::json!({"name": "", "domain": "x"}),
                serde_json::json!({"name": "old", "domain": "x", "expires": now as f64 - 10.0}),
                serde_json::json!({"name": "fresh", "domain": "x", "expires": now as f64 + 100.0}),
            ],
            now,
        );
        assert_eq!(problems.len(), 3, "{problems:?}");
        let names: Vec<&str> = problems
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"a"));
        assert!(names.contains(&""));
        assert!(names.contains(&"old"));
    }

    /// A scoped cookie export and the honest import readback both key off the
    /// same domain rule; the whole-jar count made a failed import look fine.
    #[test]
    fn cookie_exports_are_host_scoped_and_readback_counts_matches() {
        let jar = vec![
            serde_json::json!({"name": "a", "domain": ".example.com"}),
            serde_json::json!({"name": "b", "domain": "other.com"}),
        ];
        assert_eq!(cookies_for_host(&jar, "app.example.com").len(), 1);
        assert_eq!(cookies_for_host(&jar, "other.com").len(), 1);
        assert_eq!(
            imported_cookie_count(
                &jar,
                &[
                    serde_json::json!({"name": "A", "domain": "example.com"}),
                    serde_json::json!({"name": "b", "domain": "other.com"}),
                ]
            ),
            2
        );
        assert_eq!(
            imported_cookie_count(
                &jar,
                &[serde_json::json!({"name": "c", "domain": "example.com"})]
            ),
            0,
            "a cookie the jar does not hold must not count as imported"
        );
    }

    /// Real capture from the YouTube results shell: 15 anchors, every one
    /// `visible: false` (About / Press / Copyright / ... footer links).
    /// The old `elements.len()` count saw 15 and called it a healthy page.
    #[test]
    fn youtube_shell_is_flagged_crippled() {
        let elements: Vec<InteractiveElement> = (0..15).map(|i| el(i, false)).collect();
        assert_eq!(elements.len(), 15, "raw count still looks healthy");
        assert!(
            detect_crippled(&None, &elements),
            "0 visible elements must be flagged as a crippled shell"
        );
    }

    /// A genuinely interactive page must not be flagged.
    #[test]
    fn healthy_page_is_not_flagged() {
        let elements: Vec<InteractiveElement> = (0..5).map(|i| el(i, true)).collect();
        assert!(!detect_crippled(&None, &elements));
    }

    /// Pre-existing caveat, still true: a small real page (e.g. a login form)
    /// trips the heuristic. Documented in the ponytail note, not fixed here.
    #[test]
    fn small_real_page_still_trips() {
        let elements: Vec<InteractiveElement> = (0..4).map(|i| el(i, true)).collect();
        assert!(detect_crippled(&None, &elements));
    }

    /// A challenge is a block, not a crippled shell — different signal.
    #[test]
    fn challenge_is_not_crippled() {
        let elements: Vec<InteractiveElement> = (0..15).map(|i| el(i, false)).collect();
        assert!(!detect_crippled(
            &Some("cloudflare_challenge".to_string()),
            &elements
        ));
    }

    /// The batch path's verdict: it fails a whole row, so it takes the strong
    /// markers only. A real interstitial carries the Ray ID body with its title.
    #[test]
    fn a_cloudflare_interstitial_is_a_strong_gate() {
        assert_eq!(
            detect_antibot_strong(
                "Just a moment...",
                "Performing security verification. Ray ID: 8f2a1c3d4e5f"
            ),
            Some("cloudflare_challenge".to_string())
        );
        assert_eq!(
            detect_antibot_strong("", "Checking your browser before accessing"),
            Some("cloudflare_challenge".to_string())
        );
        assert_eq!(
            detect_antibot_strong("x", "… /cdn-cgi/challenge-platform/…"),
            Some("cloudflare_challenge".to_string())
        );
    }

    /// "Just a moment" alone is ordinary prose: a docs page or blog post titled
    /// that must not be failed as a challenge by the batch path.
    #[test]
    fn a_page_merely_titled_just_a_moment_is_not_a_gate() {
        assert_eq!(
            detect_antibot_strong("Just a moment", "A short story about waiting."),
            None
        );
        assert_eq!(
            detect_antibot_strong("Just a moment", ""),
            None,
            "the title alone is not a strong marker"
        );
    }

    /// Non-Cloudflare vendors whose copy is unique enough to classify, so a
    /// DataDome/PerimeterX/Akamai/Imperva block is not returned as content.
    #[test]
    fn vendor_block_pages_are_classified() {
        assert_eq!(
            detect_antibot_strong("Blocked", "Sorry, you have been blocked. Cloudflare Ray ID"),
            Some("blocked".to_string())
        );
        assert_eq!(
            detect_antibot_strong("", "Access to this page has been denied."),
            Some("blocked".to_string())
        );
        assert_eq!(
            detect_antibot_strong("", "Pardon Our Interruption"),
            Some("blocked".to_string())
        );
        assert_eq!(
            detect_antibot_strong("", "Request unsuccessful. Incapsula incident ID: 123"),
            Some("blocked".to_string())
        );
        assert_eq!(
            detect_antibot_strong(
                "",
                "Our systems have detected unusual traffic from your network"
            ),
            Some("captcha".to_string())
        );
    }

    /// The HTTP path sees the status and the markup; `cf-mitigated: challenge`
    /// is definitive, and a 200 page carrying a reCAPTCHA widget is never a gate.
    #[test]
    fn http_gate_classification_uses_status_and_markup() {
        assert_eq!(
            classify_http_gate(403, Some("challenge"), "<html>anything</html>"),
            Some("cloudflare_challenge".to_string())
        );
        assert_eq!(
            classify_http_gate(
                503,
                None,
                "<html><script src=\"/cdn-cgi/challenge-platform/x.js\"></script></html>"
            ),
            Some("cloudflare_challenge".to_string())
        );
        assert_eq!(
            classify_http_gate(403, None, "<div class=\"g-recaptcha\"></div>"),
            Some("captcha".to_string())
        );
        assert_eq!(
            classify_http_gate(429, None, "<html>Too many requests</html>"),
            None,
            "a plain 429 is a throttle, not an anti-bot gate"
        );
        assert_eq!(
            classify_http_gate(200, None, "<div class=\"g-recaptcha\"></div>"),
            None,
            "status below 400 is never a gate"
        );
    }

    /// Markup signals win over the text classifier, and a login form with a
    /// Turnstile widget is not a challenge page.
    #[test]
    fn dom_signals_are_vendor_attributed() {
        assert_eq!(
            detect_antibot_with_signals("", "", &["cloudflare".to_string()]),
            Some("cloudflare_challenge".to_string())
        );
        assert_eq!(
            detect_antibot_with_signals("", "A normal page", &["turnstile".to_string()]),
            Some("captcha".to_string())
        );
        assert_eq!(
            detect_antibot_with_signals("", "A normal page", &[]),
            None,
            "no signal and no text marker is not a gate"
        );
    }

    /// The regression the batch path must never have: a documentation page that
    /// QUOTES the words is not a gate. The loose detector may still call it
    /// blocked (it wants two prose markers); the strong one must not.
    #[test]
    fn a_docs_page_quoting_forbidden_is_not_a_strong_gate() {
        let title = "403 Forbidden - HTTP | MDN";
        let body = "The 403 Forbidden response status code indicates that the server \
                    refuses access denied requests: it understood the request but will \
                    not fulfil it.";
        assert_eq!(detect_antibot_strong(title, body), None);
        assert!(
            detect_antibot(title, body).is_some(),
            "the loose read still sees two"
        );
    }
}
