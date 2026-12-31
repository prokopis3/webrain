// Native Chrome launcher — spawns real Chrome with a persistent per-account profile.
// Spawns real Chrome with a persistent per-account profile + the same stealth
// flags the sidecar used, hands the CDP URL to CdpBackend (which applies
// STEALTH_JS + UA override on attach). chromiumoxide slots in here later for
// native login/2FA.
//
// ponytail: spawn the subprocess ourselves (keep exit control + exact flags);
// CdpBackend already drives CDP, so no second stack is needed to start.

use anyhow::Context;
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Chrome binary. Override with WEBRAIN_CHROME. Auto-detects the platform's
/// usual Chrome/Chromium/Edge install + PATH lookup (macOS/Linux).
///
/// Order: real Chrome FIRST (patchright's #1 best practice — CfT/Chromium is
/// more fingerprintable and Cloudflare withholds Turnstile tokens from it),
/// then CfT (`webrain install chrome`) as fallback.
pub fn chrome_path() -> PathBuf {
    if let Some(p) = std::env::var_os("WEBRAIN_CHROME") {
        return PathBuf::from(p);
    }
    #[cfg(target_os = "windows")]
    {
        for cand in [
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ] {
            let p = PathBuf::from(cand);
            if p.exists() {
                return p;
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let p = PathBuf::from(local).join(r"Google\Chrome\Application\chrome.exe");
            if p.exists() {
                return p;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        for cand in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ] {
            let p = PathBuf::from(cand);
            if p.exists() {
                return p;
            }
        }
    }
    for name in [
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "microsoft-edge",
        "msedge",
        "brave-browser",
    ] {
        if let Ok(p) = which(name) {
            return p;
        }
    }
    // CfT fallback only when no real Chrome/Edge is installed (must run AFTER
    // the install-path + PATH checks so CfT/Chromium never wins over a real
    // browser — CfT is more fingerprintable and Cloudflare withholds Turnstile
    // tokens from it).
    if let Some(p) = crate::install::find_cft_chrome() {
        return p;
    }
    // Last resort — spawn fails with a clear "failed to spawn Chrome" error.
    PathBuf::from("google-chrome")
}

pub(crate) fn which(name: &str) -> std::io::Result<PathBuf> {
    let path = std::env::var_os("PATH")
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no PATH"))?;
    for dir in std::env::split_paths(&path) {
        let p = dir.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "not found",
    ))
}

/// Per-account profile root (platform-idiomatic data dirs). Override with
/// WEBRAIN_PROFILES_DIR.
pub fn profiles_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("WEBRAIN_PROFILES_DIR") {
        return PathBuf::from(p);
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(app) = std::env::var("APPDATA") {
            return PathBuf::from(app).join("webrain").join("profiles");
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join("Library/Application Support/webrain/profiles");
        }
    }
    if let Ok(x) = std::env::var("XDG_DATA_HOME") {
        return PathBuf::from(x).join("webrain").join("profiles");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/webrain/profiles");
    }
    PathBuf::from("webrain/profiles")
}

/// The CDP endpoint selected by `CDP_URL`, or the loopback default.
/// Empty/blank `CDP_URL` is treated as unset, matching `connect_default`.
pub fn configured_cdp_url() -> String {
    std::env::var("CDP_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:9222".to_string())
}

/// Explicit port of a loopback CDP URL (`http://127.0.0.1:9224` → `Some(9224)`).
/// Remote endpoints and URLs without an explicit port return `None` — SERP
/// must not launch a local Chrome for a target that would never use it.
pub fn loopback_cdp_port(url: &str) -> Option<u16> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    match parsed.host_str()? {
        "127.0.0.1" | "localhost" | "::1" | "[::1]" => parsed.port(),
        _ => None,
    }
}

/// First TCP port from `start` with nothing listening on loopback.
pub fn pick_free_port(start: u16) -> u16 {
    for p in start..start.saturating_add(40) {
        if TcpStream::connect(("127.0.0.1", p)).is_err() {
            return p;
        }
    }
    start
}

/// A launched Chrome process; kills Chrome on drop (no orphans on normal exit).
pub struct Launched {
    pub port: u16,
    pub cdp_url: String,
    pub profile_dir: PathBuf,
    child: std::process::Child,
}

impl Drop for Launched {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // Reap the child: std Child does NOT wait() in its own Drop, so without
        // this a long-lived parent would accumulate a zombie per killed Chrome.
        let _ = self.child.wait();
    }
}

fn port_open(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// True when `port` actually serves CDP. A plain TCP connect succeeds against
/// ANY listener, so the wait loop would otherwise declare readiness against a
/// foreign process that grabbed the port between the check and our engine's
/// bind. Requiring the CDP signature (GET /json/version → webSocketDebuggerUrl)
/// means readiness only ever matches the spawned engine.
fn cdp_ready(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/json/version");
    // Short 3s budget — this runs inside the 250ms readiness poll; a hung
    // endpoint must not stall the whole wait loop.
    let agent = ureq::Agent::new_with_config(
        ureq::config::Config::builder()
            .timeout_global(Some(Duration::from_secs(3)))
            .build(),
    );
    match agent.get(&url).call() {
        Ok(resp) => resp
            .into_body()
            .read_to_string()
            .unwrap_or_default()
            .contains("webSocketDebuggerUrl"),
        Err(_) => false,
    }
}

/// A service/profile name is a single path component — anything containing a
/// path separator, a drive/ADS colon, control character or `..` would escape the
/// profiles root via `--user-data-dir` or a sibling `state.json` path.
pub fn validate_profile_component(name: &str) -> anyhow::Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', ':', '\0'])
        || name.chars().any(char::is_control)
    {
        anyhow::bail!("invalid profile/service name {name:?} — must be a single path component");
    }
    Ok(())
}

/// Chrome is the only engine the HTTP `/json/version` probe can verify; obscura
/// and lightpanda expose raw CDP over WS, so they fall back to a port check.
/// The caller passes `"Chrome"` (capitalised) — a case-sensitive compare made
/// Chrome take the weaker fallback and accept a foreign listener.
fn verify_by_cdp_signature(name: &str) -> bool {
    name.eq_ignore_ascii_case("chrome")
}

/// Chrome's `--proxy-server` cannot carry credentials: it answers
/// `ERR_PROXY_AUTH_UNSUPPORTED` (or a 407 page read as content) instead of
/// authenticating. Refusing here is honest — the HTTP path supports `user:pass@`,
/// the browser path needs an auth extension or Fetch.authRequired handling.
pub(crate) fn reject_browser_proxy_auth(proxy: &str) -> anyhow::Result<()> {
    if let Ok(u) = url::Url::parse(proxy)
        && (!u.username().is_empty() || u.password().is_some())
    {
        anyhow::bail!(
            "browser proxy {proxy:?} carries credentials, which Chrome's --proxy-server does not support; use an unauthenticated exit, a per-request HTTP proxy (scrape/serp), or a proxy-auth extension"
        );
    }
    Ok(())
}

/// Shared engine spawn: spawn `bin`, wait up to 20s for the CDP port, kill on
/// drop. ponytail: one wait loop for Chrome/lightpanda/obscura.
fn spawn_and_wait(
    bin: &std::path::Path,
    args: &[String],
    port: u16,
    cdp_url: String,
    profile_dir: PathBuf,
    name: &str,
) -> anyhow::Result<Launched> {
    // Detach stdio: a warm browser/engine outlives this process, and an
    // inherited stdout/stderr pipe keeps a piped caller (`| jq`, Node spawn,
    // CI capture) waiting for EOF long after webrain itself exits.
    let mut command = std::process::Command::new(bin);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Obscura's 30s Page.navigate deadline is shorter than a heavy JS page can
    // take under a fresh local profile; match the browser-read 60s cap unless
    // the operator set an explicit budget.
    if name == "obscura" && std::env::var_os("OBSCURA_NAV_TIMEOUT_MS").is_none() {
        command.env("OBSCURA_NAV_TIMEOUT_MS", "60000");
    }
    let child = command
        .spawn()
        .with_context(|| format!("failed to spawn {name} at {}", bin.display()))?;
    let mut launched = Launched {
        port,
        cdp_url,
        profile_dir,
        child,
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        // Child died during startup (bad binary, incompatible flags, crash) —
        // surface the real exit status instead of a misleading 20s timeout.
        if let Some(status) = launched
            .child
            .try_wait()
            .with_context(|| format!("wait {name}"))?
        {
            // Chrome hands a concurrent launch with the same profile off to
            // the existing instance and exits 0. Adopt the endpoint that
            // owner is bringing up instead of failing the second agent.
            if status.success() && verify_by_cdp_signature(name) {
                while Instant::now() < deadline {
                    if cdp_ready(port) {
                        return Ok(launched);
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
                anyhow::bail!(
                    "{name} handed off to an existing instance but no CDP endpoint appeared on port {port}"
                );
            }
            anyhow::bail!(
                "{name} exited during startup with {status} (did not open CDP on port {port})"
            );
        }
        // Verify the CDP signature, not just an open TCP port — a foreign
        // listener on the port must not be mistaken for our engine. But only
        // Chrome exposes the HTTP /json/version probe; obscura/lightpanda
        // expose raw CDP over WS (no /json/version), so fall back to a
        // port-open check for them (the connect/handshake catches a foreign
        // listener downstream).
        if cdp_ready(port) || (!verify_by_cdp_signature(name) && port_open(port)) {
            return Ok(launched);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    anyhow::bail!("{name} did not open CDP on port {port} within 20s")
}

/// Spawn real Chrome (headed by default) with a persistent per-account profile,
/// wait for its CDP endpoint, and return a handle + CDP URL.
/// Chrome locks `user-data-dir` — one instance per profile/port.
/// No stealth launch flags: the AutomationControlled suppression flags were
/// removed — Chrome shows an "unsupported command-line flag" warning banner for
/// them (a visible fingerprint) and they're detectable. All automation masking
/// is CDP-level (attach_and_init's stealth_js).
fn chrome_launch_args(
    port: u16,
    profile_dir: &std::path::Path,
    headed: bool,
    proxy: Option<&str>,
) -> anyhow::Result<Vec<String>> {
    let mut args = vec![
        format!("--remote-debugging-port={port}"),
        "--remote-debugging-address=127.0.0.1".to_string(),
        format!("--user-data-dir={}", profile_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        // Never throttle an occluded/background window. An automated browser
        // normally sits behind the editor, and Chrome deprioritizes (and on
        // Windows HIDES) a window it believes nobody is looking at: measured
        // 2026-10-23, one google SERP page took 16-22s behind the editor vs 3.4s
        // once visible, and `document.visibilityState` read "hidden" while it
        // sat behind VS Code. CalculateNativeWinOcclusion is the Windows flag
        // that stops Chrome declaring the window hidden at all; the other three
        // keep renderer/timer priority. Standard automation flags — none raises
        // the "unsupported command-line flag" banner.
        "--disable-features=CalculateNativeWinOcclusion".to_string(),
        "--disable-backgrounding-occluded-windows".to_string(),
        "--disable-background-timer-throttling".to_string(),
        "--disable-renderer-backgrounding".to_string(),
    ];
    if let Some(p) = proxy {
        reject_browser_proxy_auth(p)?;
        args.push(format!("--proxy-server={p}"));
    }
    if !headed {
        args.push("--headless=new".to_string());
    }
    args.push("about:blank".to_string());
    Ok(args)
}

fn launch_chrome_opt(
    service: &str,
    profile: &str,
    port: u16,
    headed: bool,
    proxy: Option<&str>,
) -> anyhow::Result<Launched> {
    if port_open(port) {
        anyhow::bail!("port {port} already has a CDP endpoint — another Chrome is running there");
    }
    // service/profile are user-supplied and joined into --user-data-dir: a
    // name containing `/` or `..` would escape the profiles root.
    validate_profile_component(service)?;
    validate_profile_component(profile)?;
    let profile_dir = profiles_dir().join(service).join(profile);
    std::fs::create_dir_all(&profile_dir)?;

    // SERP relies on Target.createTarget for opaque redirects. Launching Chrome
    // with --incognito made that call open a tab in the default context and pop
    // a second, real-profile Chrome window; profile launches stay normal Chrome.
    let args = chrome_launch_args(port, &profile_dir, headed, proxy)?;
    spawn_and_wait(
        &chrome_path(),
        &args,
        port,
        format!("http://127.0.0.1:{port}"),
        profile_dir,
        "Chrome",
    )
}

/// Spawn real Chrome with a persistent per-account profile and stealth flags,
/// wait for its CDP endpoint, and return a handle + CDP URL.
/// `proxy` is baked into `--proxy-server`, so it covers EVERY tool that uses
/// this browser afterwards -- the only place a browser-path exit can be set.
/// Chrome locks `user-data-dir` — one instance per profile/port.
pub fn launch_chrome(
    service: &str,
    profile: &str,
    port: u16,
    headed: bool,
    proxy: Option<&str>,
) -> anyhow::Result<Launched> {
    launch_chrome_opt(service, profile, port, headed, proxy)
}

/// Open Chrome in GUEST MODE like launching a fresh guest window: `--guest` — a
/// clean, ephemeral session with NO profile state (nothing persisted, no
/// bookmarks/sign-in/history), the laziest "no profile, nothing" mode. Chrome
/// stays open on its own; this is the bare `webrain` / `webrain launch` (no
/// args) default path.
pub fn launch_chrome_default(url: &str) -> anyhow::Result<()> {
    let bin = chrome_path();
    std::process::Command::new(&bin)
        .arg("--guest")
        .arg(url)
        .spawn()
        .with_context(|| format!("failed to spawn Chrome at {}", bin.display()))?;
    Ok(())
}

/// Spawn a Chrome over `--remote-debugging-pipe` (stdin/stdout, NO listening
/// port) — the undetectable-CDP path for google: an open debugging port is the
/// automation fingerprint Google flags on `/sorry`, and a pipe-launched Chrome
/// has none. Returns the `Child` (stdio piped); pass it to
/// `CdpBackend::connect_pipe`, which owns it and kills it when the connection
/// closes. No proxy support (pipe mode can't bake `--proxy-server` here).
pub async fn launch_chrome_pipe(
    service: &str,
    profile: &str,
    headed: bool,
) -> anyhow::Result<tokio::process::Child> {
    validate_profile_component(service)?;
    validate_profile_component(profile)?;
    let profile_dir = profiles_dir().join(service).join(profile);
    std::fs::create_dir_all(&profile_dir)?;
    let mut cmd = tokio::process::Command::new(chrome_path());
    cmd.arg("--remote-debugging-pipe")
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        // Same occluded-window throttle guard as launch_chrome_opt: a pipe
        // Chrome sits behind the editor too.
        .arg("--disable-features=CalculateNativeWinOcclusion")
        .arg("--disable-backgrounding-occluded-windows")
        .arg("--disable-background-timer-throttling")
        .arg("--disable-renderer-backgrounding");
    if !headed {
        cmd.arg("--headless=new");
    }
    cmd.arg("about:blank")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    cmd.spawn()
        .with_context(|| format!("failed to spawn pipe Chrome at {}", chrome_path().display()))
}

/// Launch-only flags a CDP client cannot set afterwards. Both are opt-in and
/// both are unknown to older builds, so the caller retries without them.
fn lightpanda_launch_flags(tz: bool, obey_robots: bool) -> Vec<String> {
    let mut v = Vec::new();
    // 1.0.6+: without this lightpanda ACCEPTS and IGNORES
    // Emulation.setTimezoneOverride, so WEBRAIN_TZ would silently not apply.
    // The zone is process-wide there, which is how we set it anyway.
    if tz {
        v.push("--cdp-allow-timezone-override".to_string());
    }
    if obey_robots {
        v.push("--obey-robots".to_string());
    }
    v
}

/// Spawn the lightpanda CDP server (agent-browser `--engine lightpanda`).
/// `lightpanda serve` exposes raw CDP on the port; CdpBackend connects via
/// ws:// (resolve_ws passes it through). Binary from install::find_lightpanda()
/// (PATH, ~/.lightpanda, ~/.local/bin, or WEBRAIN_LIGHTPANDA).
/// ponytail: reuse `Launched` (kills on drop); no profile dir for lightpanda.
pub fn launch_lightpanda(port: u16) -> anyhow::Result<Launched> {
    if port_open(port) {
        anyhow::bail!("port {port} already has a CDP endpoint — another server is running there");
    }
    let bin = crate::install::find_lightpanda().ok_or_else(|| {
        anyhow::anyhow!(
            "lightpanda not found — install the binary (see docs/guides/agent-decision-guide.mdx) or set WEBRAIN_LIGHTPANDA"
        )
    })?;
    // Bind to loopback: an unauthenticated CDP server on 0.0.0.0 would give any
    // network peer full browser control. CdpBackend connects via 127.0.0.1.
    let mut args = vec![
        "serve".to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--advertise-host".to_string(),
        "127.0.0.1".to_string(),
    ];
    // Launch-only capabilities — a CDP client cannot set either afterwards.
    let mut extras = lightpanda_launch_flags(
        std::env::var_os("WEBRAIN_TZ").is_some_and(|v| !v.is_empty()),
        env_on("WEBRAIN_LIGHTPANDA_OBEY_ROBOTS"),
    );
    // Lightpanda has no per-context proxy. Its global `--http-proxy` is the
    // only browser-level egress switch, and it must be present at launch.
    // Read the env here (not in lightpanda_launch_flags) so the fallback for
    // older builds can refuse to retry without a requested proxy.
    let proxy = std::env::var("WEBRAIN_LIGHTPANDA_PROXY")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let bearer = std::env::var("WEBRAIN_LIGHTPANDA_PROXY_BEARER_TOKEN")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    if let Some(p) = proxy.as_deref() {
        extras.push("--http-proxy".to_string());
        extras.push(p.to_string());
        if let Some(t) = bearer.as_deref() {
            extras.push("--proxy-bearer-token".to_string());
            extras.push(t.to_string());
        }
    } else if bearer.is_some() {
        anyhow::bail!(
            "WEBRAIN_LIGHTPANDA_PROXY_BEARER_TOKEN is set but WEBRAIN_LIGHTPANDA_PROXY is empty"
        );
    }
    let proxy_requested = proxy.is_some();
    let base = args.clone();
    args.extend(extras.iter().cloned());
    let cdp_url = format!("ws://127.0.0.1:{port}");
    match spawn_and_wait(
        &bin,
        &args,
        port,
        cdp_url.clone(),
        PathBuf::new(),
        "lightpanda",
    ) {
        Ok(l) => Ok(l),
        // A build older than these flags exits on them; it must still run.
        // A requested proxy is different: silently retrying without it would
        // leak the host IP, so surface the launch failure instead.
        Err(e) if !extras.is_empty() && !proxy_requested => {
            eprintln!("webrain: lightpanda refused {extras:?} ({e}) — retrying without them");
            spawn_and_wait(&bin, &base, port, cdp_url, PathBuf::new(), "lightpanda")
        }
        Err(e) => Err(e),
    }
}

/// Spawn the Obscura CDP server (agent-browser-style engine). Binary from
/// install::find_obscura() (`webrain install --engine obscura`, PATH,
/// WEBRAIN_OBSCURA). CDP endpoint mirrors Chrome's /devtools/browser path.
/// ponytail: reuse `Launched`; no profile dir for obscura.
/// Obscura's per-launch capabilities that a CDP client cannot set later.
fn env_on(key: &str) -> bool {
    matches!(
        std::env::var(key).ok().as_deref(),
        Some("1") | Some("true") | Some("yes")
    )
}

pub fn launch_obscura(port: u16) -> anyhow::Result<Launched> {
    if port_open(port) {
        anyhow::bail!("port {port} already has a CDP endpoint — another server is running there");
    }
    let bin = crate::install::find_obscura().ok_or_else(|| {
        anyhow::anyhow!(
            "obscura not found — run `webrain install --engine obscura` or set WEBRAIN_OBSCURA"
        )
    })?;
    // Bind to loopback: an unauthenticated CDP server on 0.0.0.0 would give any
    // network peer full browser control. CdpBackend connects via 127.0.0.1.
    let mut args = vec![
        "serve".to_string(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "--stealth".to_string(),
    ];
    // Obscura's per-launch capabilities that a CDP client cannot set later.
    // Without these the binary is stuck on its defaults (1 worker, no proxy, no
    // UA override, SSRF-blocked localhost), which is exactly the gap that made
    // operators relaunch it by hand for cf_clearance transfers and LAN targets.
    let env_arg = |key: &str, flag: &str, args: &mut Vec<String>| {
        if let Ok(v) = std::env::var(key) {
            let v = v.trim();
            if !v.is_empty() {
                args.push(flag.to_string());
                args.push(v.to_string());
            }
        }
    };
    env_arg("WEBRAIN_OBSCURA_PROXY", "--proxy", &mut args);
    env_arg("WEBRAIN_OBSCURA_USER_AGENT", "--user-agent", &mut args);
    env_arg("WEBRAIN_OBSCURA_STORAGE_DIR", "--storage-dir", &mut args);
    if let Ok(v) = std::env::var("WEBRAIN_OBSCURA_WORKERS") {
        // `--workers 0` would start nothing; reject rather than spawn a dead server.
        let n: u32 = v.trim().parse().unwrap_or(1);
        if n > 1 {
            args.push("--workers".to_string());
            args.push(n.to_string());
        }
    }
    if env_on("WEBRAIN_OBSCURA_ALLOW_PRIVATE_NETWORK") {
        args.push("--allow-private-network".to_string());
    }
    if env_on("WEBRAIN_OBSCURA_OBEY_ROBOTS") {
        args.push("--obey-robots".to_string());
    }
    // Escape hatch for flags this build of webrain does not know yet (e.g.
    // --font-dir for a render build); whitespace-separated, appended last so an
    // explicit caller value wins over the ones above.
    if let Ok(extra) = std::env::var("WEBRAIN_OBSCURA_ARGS") {
        args.extend(extra.split_whitespace().map(str::to_string));
    }
    spawn_and_wait(
        &bin,
        &args,
        port,
        format!("ws://127.0.0.1:{port}/devtools/browser"),
        PathBuf::new(),
        "obscura",
    )
}

#[cfg(test)]
mod tests {
    use super::{
        chrome_launch_args, loopback_cdp_port, reject_browser_proxy_auth, verify_by_cdp_signature,
    };

    /// The caller spells it "Chrome"; the old case-sensitive compare skipped the
    /// CDP-signature check for exactly the engine that has one.
    #[test]
    fn chrome_is_verified_by_cdp_signature_in_any_case() {
        assert!(verify_by_cdp_signature("Chrome"));
        assert!(verify_by_cdp_signature("chrome"));
        assert!(!verify_by_cdp_signature("obscura"));
        assert!(!verify_by_cdp_signature("lightpanda"));
    }

    #[test]
    fn credentialed_browser_proxies_are_refused_but_http_ones_work() {
        assert!(reject_browser_proxy_auth("http://user:pass@proxy:8080").is_err());
        assert!(reject_browser_proxy_auth("socks5://user@proxy:1080").is_err());
        assert!(reject_browser_proxy_auth("http://proxy:8080").is_ok());
        assert!(reject_browser_proxy_auth("socks5://proxy:1080").is_ok());
    }

    #[test]
    fn only_explicit_loopback_cdp_ports_are_launchable() {
        assert_eq!(loopback_cdp_port("http://127.0.0.1:9224"), Some(9224));
        assert_eq!(loopback_cdp_port("http://localhost:9300/"), Some(9300));
        assert_eq!(
            loopback_cdp_port("ws://127.0.0.1:9321/devtools/browser/x"),
            Some(9321)
        );
        assert_eq!(loopback_cdp_port("http://127.0.0.1"), None);
        assert_eq!(
            loopback_cdp_port("wss://chrome.browserless.io?token=x"),
            None
        );
    }

    #[test]
    fn profile_chrome_launch_args_never_request_incognito_or_guest() {
        let profile = std::path::Path::new("profile-dir");
        let headed = chrome_launch_args(9222, profile, true, None).expect("headed args");
        assert!(headed.iter().any(|a| a == "--remote-debugging-port=9222"));
        assert!(headed.iter().any(|a| a == "--user-data-dir=profile-dir"));
        assert!(
            !headed.iter().any(|a| a == "--incognito" || a == "--guest"),
            "SERP profile Chrome must be normal Chrome, got {headed:?}"
        );
        assert!(!headed.iter().any(|a| a == "--headless=new"));

        let headless = chrome_launch_args(9222, profile, false, None).expect("headless args");
        assert!(headless.iter().any(|a| a == "--headless=new"));
    }

    // The extras are what the retry path keys on: an empty vec must mean "no
    // retry", so an unset knob can never cost a second spawn.
    #[test]
    fn lightpanda_extras_are_opt_in() {
        assert!(super::lightpanda_launch_flags(false, false).is_empty());
        assert_eq!(
            super::lightpanda_launch_flags(true, false),
            vec!["--cdp-allow-timezone-override"]
        );
        assert_eq!(
            super::lightpanda_launch_flags(false, true),
            vec!["--obey-robots"]
        );
        assert_eq!(super::lightpanda_launch_flags(true, true).len(), 2);
    }
}
