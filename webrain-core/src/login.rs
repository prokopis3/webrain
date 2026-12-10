// Native login automation — submit_login + 2FA gate through CdpBackend + vault,
// driven through the existing CdpBackend.evaluate + vault (no Python, no
// chromiumoxide). Browser + CDP are the only moving parts, so this is OS-agnostic.
//
// ponytail: composite login JS in one evaluate call (vs N fill/click round-trips);
// synthetic-Enter is a weak fallback — the headed human always finishes the rest.

use crate::backends::cdp::CdpBackend;
use crate::browser::BrowserBackend;
use crate::vault;
use serde_json::{Value, json};

fn jstr(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// Session-ish cookie names: presence of any after submit implies logged in
/// (Instagram sessionid, Google SID, Facebook c_user, ...).
// ponytail: real session cookies only. datr/dpr/mid/ig_did are set on the
// LOGIN page while logged OUT — including them made has_session() report
// logged_in:true falsely (the session's false-positive).
pub const SESSION_COOKIES: &[&str] = &[
    "sessionid",
    "ds_user_id",
    "session",
    "SID",
    "SSID",
    "APISID",
    "SAPISID",
    "c_user",
    "auth_token",
];

/// Fill the visible login form + submit. Returns `{ok, clicked, reason?}`.
pub fn login_js(user: &str, pass: &str) -> String {
    const TPL: &str = r#"(() => {
  const q = (s) => document.querySelector(s);
  const setVal = (el, val) => {
    const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, val);
    el.dispatchEvent(new Event('input', {bubbles:true}));
    el.dispatchEvent(new Event('change', {bubbles:true}));
  };
  const userEl = q('input[name="email"], input[name="username"], input[name="login"], input[type="email"]');
  const passEl = q('input[name="password"], input[type="password"]');
  if (!userEl || !passEl) return {ok:false, reason:'no-fields'};
  setVal(userEl, USER);
  setVal(passEl, PASS);
  const btn = q('button[type="submit"]') ||
    Array.from(document.querySelectorAll('[role="button"]')).find(b => /^(log in|sign in|continue|submit)$/i.test((b.innerText||'').trim()));
  if (btn) { btn.click(); return {ok:true, clicked:true}; }
  passEl.dispatchEvent(new KeyboardEvent('keydown', {key:'Enter', bubbles:true}));
  return {ok:true, clicked:false};
})()"#;
    // Two-phase replacement via control-char sentinels: each substitution runs
    // over the OTHER placeholder's token, so a username containing "PASS" (or a
    // password containing "USER") can't corrupt the other field's JSON.
    TPL.replace("USER", "\u{1}")
        .replace("PASS", "\u{2}")
        .replace("\u{1}", &jstr(user))
        .replace("\u{2}", &jstr(pass))
}

/// True when a 2FA / approval / device-verification gate needs the human.
pub fn twofa_js() -> &'static str {
    r#"(() => {
  const u = location.href.toLowerCase();
  if (/challenge|two_factor|checkpoint|verify|onetap|login_required|otp|2fa/.test(u)) return true;
  const otp = document.querySelector('input[autocomplete="one-time-code"], input[name="code"], input[name="otp"], input[inputmode="numeric"][maxlength="6"]');
  // getClientRects, not offsetParent: null for position:fixed and for engines
  // with compatibility geometry (Moli Mock), so a live OTP input read as hidden.
  if (otp && otp.getClientRects().length > 0) return true;
  const t = (document.body ? document.body.innerText : '').toLowerCase();
  return /enter the code from your authenticator app|enter your verification code|approve this device|confirm it's you|check your phone|we've sent a code/.test(t);
})()"#
}

/// Selector for the one-time-code field (TOTP injection).
pub fn otp_selector() -> &'static str {
    r#"input[autocomplete="one-time-code"], input[name="code"], input[name="otp"], input[inputmode="numeric"][maxlength="6"]"#
}

/// Host part of the login target, lowercased — the domain a session cookie must
/// belong to before its presence proves THIS login.
fn target_host(url: Option<&str>) -> Option<String> {
    let raw = url?.trim();
    let parsed = url::Url::parse(raw)
        .ok()
        .or_else(|| url::Url::parse(&format!("https://{raw}")).ok())?;
    parsed
        .host_str()
        .map(|h| h.trim_start_matches('.').to_ascii_lowercase())
        .filter(|h| !h.is_empty())
}

/// Does a cookie domain cover `host`? `.example.com` and `example.com` cover
/// `app.example.com`; `other.example.com` does not, and a suffix match must fall
/// on a dot boundary (`evil-example.com` is not `example.com`).
fn cookie_domain_covers(domain: &str, host: &str) -> bool {
    let d = domain.trim_start_matches('.').to_ascii_lowercase();
    if d.is_empty() {
        return false;
    }
    host == d || host.ends_with(&format!(".{d}"))
}

/// Session-ish cookie name. Site-specific names are common
/// (`scrapingcoursecom_session`, `laravel_session`, `PHPSESSID`, `connect.sid`,
/// `JSESSIONID`); `datr`/`dpr`/`mid`/`ig_did` are set while logged OUT and stay
/// out (`SESSION_COOKIES`).
fn session_cookie_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    SESSION_COOKIES.iter().any(|s| s.eq_ignore_ascii_case(name))
        || n.contains("session")
        || n.contains("sessid")
        || n == "connect.sid"
}

/// A session-ish cookie belonging to the target host. The old check read the
/// WHOLE profile jar with no host filter, so a `laravel_session`/`PHPSESSID`
/// cookie left by an earlier visit (or by another tab) reported
/// `logged_in:true` on a failed login — the false success that then scrapes a
/// login page as authenticated content.
pub fn is_session_cookie_for(cookies: &[Value], host: &str) -> bool {
    let host = host.trim_start_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    cookies.iter().any(|c| {
        let name = c["name"].as_str().unwrap_or("");
        let domain = c["domain"].as_str().unwrap_or("");
        session_cookie_name(name) && cookie_domain_covers(domain, &host)
    })
}

/// True when the active page carries a session-ish cookie (HttpOnly-aware).
/// With no known host the old answer is kept rather than turning a working
/// login into a false negative; `run_login` almost always knows the host.
async fn has_session(b: &CdpBackend, host: Option<&str>) -> anyhow::Result<bool> {
    let cookies = b.cookies().await?;
    Ok(match host {
        Some(h) => is_session_cookie_for(&cookies, h),
        None => cookies
            .iter()
            .filter_map(|c| c["name"].as_str())
            .any(session_cookie_name),
    })
}

async fn gate_up(b: &CdpBackend) -> bool {
    // ponytail: a transient "Execution context was destroyed" right after submit
    // navigation is expected — treat it as "no gate yet" and keep polling (the
    // loop re-probes every 3s). But surface the failure in the log so a
    // PERSISTENT probe error isn't indistinguishable from "no gate".
    match b.evaluate(twofa_js()).await {
        Ok(v) => v.as_bool().unwrap_or(false),
        Err(e) => {
            tracing::debug!(error = %e, "login gate probe failed — treating as no gate");
            false
        }
    }
}

/// reCAPTCHA / anti-bot challenge — creds were accepted, a human must solve.
/// Distinct from the 2FA gate: URL/iframe markers only, not the 2FA vocabulary.
async fn captcha_up(b: &CdpBackend) -> bool {
    let r = b
        .evaluate(
            r#"(() => {
  const u = location.href.toLowerCase();
  if (/recaptcha|captcha|auth_platform/.test(u)) return true;
  if (document.getElementById('captcha-recaptcha')) return true;
  const t = (document.body ? document.body.innerText : '').toLowerCase();
  return /unusual traffic|verify you are human|complete the security check/.test(t);
})()"#,
        )
        .await;
    match r {
        Ok(v) => v.as_bool().unwrap_or(false),
        Err(e) => {
            tracing::debug!(error = %e, "captcha probe failed — treating as no challenge");
            false
        }
    }
}

/// One login attempt: fill+submit, poll briefly for a session cookie, and if a
/// 2FA/approval gate appears return immediately with `waiting_for_human: true`
/// (never blocks — the agent tells the user to act, then calls login again).
/// Shared by the CLI (`webrain login`) and the MCP `webrain_login` tool.
pub async fn run_login(
    backend: &CdpBackend,
    user: &str,
    pass: &str,
    totp: Option<&str>,
    url: Option<&str>,
) -> anyhow::Result<Value> {
    if let Some(u) = url {
        backend.navigate(u).await?;
    }
    // The host a session cookie must belong to. The URL argument is the target;
    // without one, the page the caller already navigated to is the target.
    let host = match target_host(url) {
        Some(h) => Some(h),
        None => backend
            .evaluate("location.hostname")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|h| !h.is_empty()),
    };
    // Auto-bypass any Cloudflare/anti-bot interstitial BEFORE form-fill — the
    // form only exists after the challenge clears. Native poll+reload loop; the
    // 15s reload re-kicks the proof until it clears (90s budget). NO
    // waiting_for_human — the loop auto-clears; if it still can't, login_js
    // reports no-fields below.
    let _cleared = backend.wait_out_challenge(90).await;
    // Interactive captcha widget variant (cf-turnstile login form, Google
    // /sorry, hCaptcha gate: plain page + checkbox widget, NO "Just a moment"
    // interstitial). Claim + wait for the token to populate — submitting with
    // an EMPTY token is a 403. Generic: Turnstile / reCAPTCHA / hCaptcha all
    // get the iframe-claim + CDP center click (browsemind port). patchright's
    // parity: real Chrome + noise evasions + token wait.
    if backend
        .evaluate(
            r#"!!document.querySelector('#cf-turnstile, .cf-turnstile, [name="cf-turnstile-response"], [name="g-recaptcha-response"], [name="h-captcha-response"], .g-recaptcha, .h-captcha, iframe[src*="recaptcha"], iframe[src*="hcaptcha"]')"#,
        )
        .await
        .map(|v| v.as_bool().unwrap_or(false))
        .unwrap_or(false)
    {
        // Submitting with an EMPTY token is a guaranteed 403 that gets misread
        // as a credentials problem — bail for the human if the widget never
        // populated.
        if !backend.wait_turnstile_token(30).await {
            return Ok(json!({
                "logged_in": false,
                "waiting_for_human": true,
                "challenge": "captcha",
                "message": "captcha token did not populate — solve the widget in the headed browser, then call login again",
            }));
        }
    }
    let submitted = backend.evaluate(&login_js(user, pass)).await?;
    // no form found => page is a tablet/app interstitial or not the login form;
    // waiting out the 15s would report a misleading "check creds".
    if submitted.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        return Ok(json!({
            "logged_in": false,
            "waiting_for_human": false,
            "message": "login form not found — the page is likely a tablet/app interstitial; click its 'Log in' button or use the real login URL, then call login again",
            "submitted": submitted,
        }));
    }
    let t0 = std::time::Instant::now();
    loop {
        if has_session(backend, host.as_deref()).await? {
            return Ok(json!({ "logged_in": true, "submitted": submitted }));
        }
        if captcha_up(backend).await {
            return Ok(json!({
                "logged_in": false,
                "waiting_for_human": true,
                "challenge": "captcha",
                "message": "reCAPTCHA/anti-bot challenge — solve it in the headed browser, then call login again",
                "submitted": submitted,
            }));
        }
        if gate_up(backend).await {
            // TOTP auto-fill if a seed is stored; the human still confirms submit.
            // Report whether the code actually landed (vs. a missing OTP field
            // or a failed injection) so the caller can distinguish "entered"
            // from "injection failed".
            let mut totp_filled = false;
            if let Some(seed) = totp {
                if let Ok(code) = vault::totp_code(seed) {
                    totp_filled = backend
                        .evaluate(&vault::fill_js(otp_selector(), &code))
                        .await
                        .map(|v| v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false))
                        .unwrap_or(false);
                }
            }
            return Ok(json!({
                "logged_in": false,
                "waiting_for_human": true,
                "message": "2FA/approval gate — approve or enter the code in the browser, then call login again",
                "submitted": submitted,
                "totp_filled": totp_filled,
            }));
        }
        if t0.elapsed().as_secs() > 15 {
            return Ok(json!({
                "logged_in": false,
                "waiting_for_human": false,
                "message": "no session cookie after 15s — check creds or log in manually",
                "submitted": submitted,
            }));
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_cookie_must_belong_to_the_login_host() {
        let c = |name: &str, domain: &str| json!({"name": name, "domain": domain});

        // The regression: a session cookie for ANOTHER site in the shared jar
        // used to prove this login.
        assert!(!is_session_cookie_for(
            &[c("laravel_session", "other.example.com")],
            "app.example.com"
        ));
        assert!(!is_session_cookie_for(
            &[c("sessionid", "evil-example.com")],
            "example.com"
        ));
        // A parent-domain cookie covers the subdomain; a child cookie does not
        // cover the parent.
        assert!(is_session_cookie_for(
            &[c("laravel_session", ".example.com")],
            "app.example.com"
        ));
        assert!(is_session_cookie_for(
            &[c("PHPSESSID", "app.example.com")],
            "app.example.com"
        ));
        assert!(!is_session_cookie_for(
            &[c("session", ".app.example.com")],
            "example.com"
        ));
        // Name alone is never enough — the login-page `datr` false positive.
        assert!(!is_session_cookie_for(
            &[c("datr", "example.com")],
            "example.com"
        ));
        // A cookie with no domain cannot be attributed to a host.
        assert!(!is_session_cookie_for(
            &[json!({"name": "session"})],
            "example.com"
        ));
    }

    #[test]
    fn login_target_host_normalises_urls_and_bare_hosts() {
        assert_eq!(
            target_host(Some("https://app.example.com/login")),
            Some("app.example.com".to_string())
        );
        assert_eq!(
            target_host(Some("app.example.com/login")),
            Some("app.example.com".to_string())
        );
        assert_eq!(target_host(None), None);
        assert_eq!(target_host(Some("not a url")), None);
    }
}
