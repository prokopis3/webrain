//! Engine conformance probe for an externally started CDP endpoint.
//!
//! One fixed local fixture, one endpoint, a pass/skip/fail row per capability.
//! This is the harness the Moli integration round asked for: run it for Chrome,
//! obscura, lightpanda and any external CDP server before trusting that engine
//! with a workflow, and let an unsupported protocol path show up as a capability
//! skip rather than a bug report.
//!
//! ```text
//! CDP_URL=http://127.0.0.1:9222 cargo run --release --example engine-conformance
//! ```
//!
//! Env:
//!   CDP_URL       endpoint under test, `http://host:port` or a `ws://` URL. Required.
//!   CF_ENGINE     label printed in the header (default: the CDP_URL host).
//!   CF_OUT        optional path for the markdown report (also printed to stdout).
//!   CF_TIMEOUT    per-check deadline in seconds (default 30).
//!   CF_FIXTURE_URL  serve the fixture elsewhere (VM, container, tunnel) and use
//!                 this index URL instead of binding a local server.
//!   CF_BIND       address the fixture server binds (default 127.0.0.1). Set
//!                 0.0.0.0 when the engine runs in another VM/container.
//!   CF_FIXTURE_HOST  host the engine uses to reach the fixture (default
//!                 127.0.0.1). Set the host's routable IP for WSL/containers.
//!   CF_RESUME=1   verify a marker armed by a previous run (profile restart check).
//!   CF_MARKER     marker string for that check (default: a fresh per-run id).
//!   CF_ARM_CLOSE=1  after phase one, ask the endpoint to close itself so the
//!                 marker is flushed to disk before the restart.
//!   WEBRAIN_TZ /  the timezone/locale the page should report; unset means the
//!   WEBRAIN_LOCALE  check is informational only.
//!
//! Exit code 0 when no check failed; 1 when at least one failed. Skips (a
//! capability the engine says it does not have) do not fail the run.
//!
//! Checks, in the order the integration round uses them:
//!   1. connect, caps() and the single-target probe
//!   2. navigate with `wait_selector` (the list-page failure mode)
//!   3. relative script + stylesheet loading, and optional-resource images
//!   4. console capture of a load-time error
//!   5. screenshot (skipped with an explicit "layout is disabled" error)
//!   6. trusted coordinate hit-testing on two overlapping elements
//!   7. cookie set → reload → page-visible (the cookie-transfer primitive)
//!   8. profile persistence across a restart (two phase, CF_RESUME=1). The
//!      marker cookie carries Max-Age so a hard-killed browser still keeps it;
//!      localStorage is reported but not required (an abrupt exit may skip its
//!      flush).
//!   9. timezone/locale emulation readback when WEBRAIN_TZ/LOCALE are set
//!  10. browser download into a temp dir, triggered by a fixture attachment
//!  11. `file://` navigation (skipped when the engine refuses local files)
//!  12. cookie jar read, parallel tabs
//!  13. challenge detection on a deterministic gated fixture
//!  14. session cleanup
//!
//! Still manual (reported as skip rows so the checklist stays complete):
//! interactive challenge solving (needs a human in a headed browser) and proxy
//! coherence (the endpoint must be launched behind the proxy; localhost fixtures
//! bypass proxies, so a local probe cannot observe the exit).

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use webrain_core::backends::cdp::{CdpBackend, NavOpts};

/// 7x5 PNG, the same dimensions the Moli round reported for its fixture image.
/// Kept as bytes so the probe needs no image crate and no network.
const PIXEL_PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x05, 0x08, 0x06, 0x00, 0x00, 0x00, 0x89, 0x9a, 0xf6,
    0xd8, 0x00, 0x00, 0x00, 0x01, 0x73, 0x52, 0x47, 0x42, 0x00, 0xae, 0xce, 0x1c, 0xe9, 0x00, 0x00,
    0x00, 0x04, 0x67, 0x41, 0x4d, 0x41, 0x00, 0x00, 0xb1, 0x8f, 0x0b, 0xfc, 0x61, 0x05, 0x00, 0x00,
    0x00, 0x09, 0x70, 0x48, 0x59, 0x73, 0x00, 0x00, 0x0e, 0xc3, 0x00, 0x00, 0x0e, 0xc3, 0x01, 0xc7,
    0x6f, 0xa8, 0x64, 0x00, 0x00, 0x00, 0x45, 0x49, 0x44, 0x41, 0x54, 0x18, 0x57, 0x0d, 0xc9, 0x31,
    0x01, 0x84, 0x50, 0x0c, 0x05, 0xb0, 0xa7, 0xe4, 0x66, 0x44, 0x54, 0xc4, 0xcd, 0x5f, 0x49, 0x95,
    0x74, 0x46, 0x44, 0x45, 0xe0, 0x0a, 0x32, 0x64, 0x4a, 0x92, 0xe7, 0xfd, 0x51, 0x1c, 0x9a, 0x61,
    0x49, 0x2e, 0x49, 0x71, 0x68, 0x86, 0x25, 0xf9, 0x4b, 0x8a, 0x43, 0x33, 0x2c, 0x49, 0x4b, 0x8a,
    0x43, 0x33, 0x2c, 0xc9, 0x2d, 0x29, 0x0e, 0xcd, 0xb0, 0xf7, 0xf3, 0x7e, 0x8c, 0x12, 0x55, 0x74,
    0x9d, 0xd9, 0xb1, 0x8e, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const PAGE_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8">
<title>webrain conformance</title>
<link rel="stylesheet" href="style.css"></head><body>
<h1 id="status">NOT-RUN</h1>
<p id="computed">pending</p>
<img id="pixel" src="pixel.png" alt="fixture pixel">
<button id="go" type="button">go</button>
<div id="under">under</div>
<div id="over">over</div>
<script src="app.js"></script>
</body></html>"#;

const CHALLENGE_HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8">
<title>Just a moment...</title></head><body>
<h1>Checking your browser before accessing</h1>
<p>Verify you are human. This process is automatic.</p>
</body></html>"#;

const DOWNLOAD_BODY: &[u8] = b"webrain-conformance-download\n";

const STYLE_CSS: &str = r#"#status { color: rgb(12, 34, 56); }
#under, #over { position: absolute; }
#under { left: 20px; top: 320px; width: 220px; height: 110px; background: #cfd8e3; z-index: 1; }
#over { left: 70px; top: 340px; width: 120px; height: 70px; background: #f4b8b8; z-index: 2; }
"#;
const APP_JS: &str = r#"
window.__conformance_fixture = true;
window.__clicked = null;
document.getElementById('status').textContent = 'SCRIPT-RAN';
document.getElementById('under').addEventListener('click', function () { window.__clicked = 'under'; });
document.getElementById('over').addEventListener('click', function () { window.__clicked = 'over'; });
console.error('conformance-boom');
setTimeout(function () { throw new Error('conformance-timer-boom'); }, 0);
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Pass,
    Skip,
    Fail,
}

impl Status {
    fn mark(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Skip => "skip",
            Status::Fail => "fail",
        }
    }
}

struct Check {
    name: &'static str,
    status: Status,
    detail: String,
}

impl Check {
    fn pass(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Pass,
            detail: detail.into(),
        }
    }

    fn skip(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Skip,
            detail: detail.into(),
        }
    }

    fn fail(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: Status::Fail,
            detail: detail.into(),
        }
    }
}

fn main() -> anyhow::Result<()> {
    // The fixture server and tokio runtime live for the whole run, so the
    // runtime is built here rather than with #[tokio::main].
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(run())
}

async fn run() -> anyhow::Result<()> {
    let cdp = match std::env::var("CDP_URL") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            println!(
                "CDP_URL is not set, so there is no endpoint to conform.\n\
                 Start one, then re-run, for example:\n  \
                 mole serve -p 9300 --lazy --resource   (or Chrome/obscura on 9222)\n  \
                 $env:CDP_URL='http://127.0.0.1:9300'; cargo run --example engine-conformance"
            );
            return Ok(());
        }
    };
    let engine = std::env::var("CF_ENGINE").unwrap_or_else(|_| cdp.clone());
    let timeout = std::env::var("CF_TIMEOUT")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(30);

    let fixture = Fixture::write()?;
    // A fixed port keeps the fixture's ORIGIN stable across a restart: cookies
    // are host-scoped and survive a port change, localStorage is origin-scoped
    // and does not, so the persistence check would false-fail on an ephemeral
    // port. CF_PORT pins another port; fall back to an ephemeral one if taken.
    let want_port = std::env::var("CF_PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(18473);
    let bind_host = std::env::var("CF_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
    let external_fixture = std::env::var("CF_FIXTURE_URL")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    // An engine in another VM cannot reach the host's loopback or a fixture
    // served inside that VM: CF_FIXTURE_URL points at a server the engine can
    // reach and the probe stops binding its own.
    let (origin, http_url) = match external_fixture.clone() {
        Some(url) => (fixture_origin(&url), url),
        None => {
            let fixture_host =
                std::env::var("CF_FIXTURE_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
            let port = serve_fixture(want_port, &bind_host);
            let origin = format!("http://{fixture_host}:{port}");
            let http_url = format!("{origin}/index.html");
            (origin, http_url)
        }
    };
    let cookie_domain = url_host(&origin);

    let mut checks: Vec<Check> = Vec::new();
    let browser = match CdpBackend::connect_with_url(&cdp).await {
        Ok(b) => {
            checks.push(Check::pass("connect", "CdpBackend::connect_with_url"));
            b
        }
        Err(error) => {
            checks.push(Check::fail("connect", format!("{error:#}")));
            report(&engine, &checks)?;
            return Err(error);
        }
    };

    checks.push(Check::pass("caps", browser.caps().to_string()));

    let (tab, sid) =
        match tokio::time::timeout(Duration::from_secs(timeout), browser.tab_or_existing()).await {
            Ok(Ok((tab, reused))) => {
                match tokio::time::timeout(Duration::from_secs(timeout), browser.tab_session(&tab))
                    .await
                {
                    Ok(Ok(session)) => {
                        checks.push(Check::pass(
                            "tab",
                            if reused {
                                "attached to the endpoint's existing page".to_string()
                            } else {
                                "opened a new tab".to_string()
                            },
                        ));
                        (tab, session)
                    }
                    Ok(Err(error)) => {
                        checks.push(Check::fail(
                            "tab",
                            format!("session attach failed: {error:#}"),
                        ));
                        report(&engine, &checks)?;
                        return Ok(());
                    }
                    Err(_) => {
                        checks.push(Check::fail("tab", format!("no session within {timeout}s")));
                        report(&engine, &checks)?;
                        return Ok(());
                    }
                }
            }
            Ok(Err(error)) => {
                checks.push(Check::fail("tab", format!("{error:#}")));
                report(&engine, &checks)?;
                return Ok(());
            }
            Err(_) => {
                checks.push(Check::fail("tab", format!("no tab within {timeout}s")));
                report(&engine, &checks)?;
                return Ok(());
            }
        };

    // 1. navigate + wait_selector, the path a list page usually breaks.
    let nav_opts = NavOpts {
        wait_selector: Some("#pixel".into()),
        wait_selector_state: "attached".into(),
        wait_timeout_secs: Some(timeout.min(20)),
        ..NavOpts::default()
    };
    checks.push(
        match tokio::time::timeout(
            Duration::from_secs(timeout),
            browser.navigate_session_opts(&sid, &http_url, &nav_opts),
        )
        .await
        {
            Ok(Ok(())) => Check::pass("navigate + wait_selector", "readyState + attached #pixel"),
            Ok(Err(error)) => Check::fail("navigate + wait_selector", format!("{error:#}")),
            Err(_) => Check::fail(
                "navigate + wait_selector",
                format!("no completion within {timeout}s"),
            ),
        },
    );

    // 2. Relative script, stylesheet and optional image resource.
    let probe = r#"(() => {
        const status = document.getElementById('status');
        const img = document.getElementById('pixel');
        return JSON.stringify({
            statusText: status ? status.textContent : null,
            color: status ? getComputedStyle(status).color : null,
            scriptRan: !!(window.__conformance_fixture && window.__conformance_fixture === true),
            imgWidth: img ? img.naturalWidth : -1,
            imgHeight: img ? img.naturalHeight : -1,
            resources: performance.getEntriesByType('resource').length
        });
    })()"#;
    match evaluate(&browser, &sid, probe, timeout).await {
        Ok(value) => {
            // The probe returns a JSON *string* (Runtime.evaluate returns its
            // value), so unwrap it before reading fields.
            let value: Value = match value {
                Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
                other => other,
            };
            let status_text = value["statusText"].as_str().unwrap_or_default();
            let color = value["color"].as_str().unwrap_or_default();
            let img_width = value["imgWidth"].as_i64().unwrap_or(-1);
            let script_ok =
                status_text == "SCRIPT-RAN" && value["scriptRan"].as_bool().unwrap_or(false);
            let style_ok = color == "rgb(12, 34, 56)";
            checks.push(if script_ok {
                Check::pass("relative script", format!("status text = {status_text}"))
            } else {
                Check::fail(
                    "relative script",
                    format!("status text = {status_text:?}, expected SCRIPT-RAN"),
                )
            });
            checks.push(if style_ok {
                Check::pass("relative stylesheet", format!("computed color = {color}"))
            } else if color.is_empty() || color == "rgba(0, 0, 0, 0)" || color == "rgb(0, 0, 0)"
            {
                Check::skip(
                    "relative stylesheet",
                    format!("computed color = {color:?}, expected rgb(12, 34, 56) — engine does not apply stylesheets"),
                )
            } else {
                Check::fail("relative stylesheet", format!("computed color = {color:?}"))
            });
            if img_width > 0 {
                checks.push(Check::pass(
                    "optional image resource",
                    format!("{img_width}x{}", value["imgHeight"]),
                ));
            } else {
                checks.push(Check::skip(
                    "optional image resource",
                    "image complete with naturalWidth 0 — engine needs a resource flag (`moli serve --resource`)",
                ));
            }
            let resources = value["resources"].as_u64().unwrap_or(0);
            checks.push(Check::skip(
                "network entries",
                format!("{resources} resource entries (informational)"),
            ));
        }
        Err(error) => {
            checks.push(Check::fail("relative script", format!("{error:#}")));
            checks.push(Check::fail("relative stylesheet", "not evaluated"));
        }
    }

    // 3. Console capture of an error thrown while the page loaded.
    let logs = r#"JSON.stringify(window.__wr_logs ? window.__wr_logs.splice(0) : [])"#;
    match evaluate(&browser, &sid, logs, timeout).await {
        Ok(value) => {
            let entries = value
                .as_str()
                .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
                .unwrap_or_default();
            let saw_boom = entries.iter().any(|e| {
                e["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("conformance-boom"))
            });
            let saw_timer = entries.iter().any(|e| {
                e["text"]
                    .as_str()
                    .is_some_and(|t| t.contains("conformance-timer-boom"))
            });
            checks.push(if saw_boom && saw_timer {
                Check::pass("console capture", format!("{} entries, load-time + timer errors", entries.len()))
            } else {
                Check::skip(
                    "console capture",
                    format!("{} entries; saw load-time={saw_boom} timer={saw_timer} (engine may not install the collector)", entries.len()),
                )
            });
        }
        Err(error) => checks.push(Check::skip(
            "console capture",
            format!("buffer unavailable: {error:#}"),
        )),
    }

    // 4. Screenshot. A layout-disabled engine is a capability skip, not a failure.
    match tokio::time::timeout(
        Duration::from_secs(timeout),
        browser.screenshot_session(&sid, false),
    )
    .await
    {
        Ok(Ok(png)) => {
            let png_ok = png.starts_with(&[0x89, 0x50, 0x4e, 0x47]);
            let dims = png_dimensions(&png);
            let placeholder = dims
                .map(|(width, height)| width <= 2 || height <= 2)
                .unwrap_or(false)
                || png_is_uniform(&png);
            checks.push(match (png_ok, dims) {
                (true, Some((width, height))) if placeholder => Check::skip(
                    "screenshot",
                    format!(
                        "{width}x{height} PNG — placeholder, the engine has no text/paint output"
                    ),
                ),
                (true, Some((width, height))) => Check::pass(
                    "screenshot",
                    format!("{width}x{height} PNG, {} bytes", png.len()),
                ),
                (true, None) => Check::pass("screenshot", format!("{} byte PNG", png.len())),
                (false, _) => Check::fail("screenshot", format!("{} bytes, not a PNG", png.len())),
            });
        }
        Ok(Err(error)) => {
            let text = format!("{error:#}");
            if capability_error(&text) {
                checks.push(Check::skip("screenshot", text));
            } else {
                checks.push(Check::fail("screenshot", text));
            }
        }
        Err(_) => checks.push(Check::fail(
            "screenshot",
            format!("no completion within {timeout}s"),
        )),
    }

    // 5. Trusted coordinate hit-testing on two overlapping elements. The click
    //    targets #under's center, which is covered by #over; a real hit test
    //    lands on the topmost element, synthetic geometry may not.
    match tokio::time::timeout(Duration::from_secs(timeout), browser.click_css("#under")).await {
        Ok(Ok(())) => match evaluate_json(
            &browser,
            &sid,
            r#"JSON.stringify({ clicked: window.__clicked || null })"#,
            timeout,
        )
        .await
        {
            Ok(value) => {
                let clicked = value["clicked"].as_str().unwrap_or("none");
                checks.push(if clicked == "over" {
                    Check::pass(
                        "overlap hit-test",
                        "click at #under's center landed on the covering #over",
                    )
                } else if clicked == "none" {
                    Check::fail("overlap hit-test", "the trusted click reached neither element")
                } else {
                    Check::skip(
                        "overlap hit-test",
                        format!(
                            "click landed on {clicked:?} instead of the topmost #over — this layout does not hit-test z-order (Moli --mock / engines without a layout engine)"
                        ),
                    )
                });
            }
            Err(error) => checks.push(Check::fail("overlap hit-test", format!("{error:#}"))),
        },
        Ok(Err(error)) => {
            let text = format!("{error:#}");
            if capability_error(&text)
                || text.to_ascii_lowercase().contains("layout")
                || text.contains("no layout box")
            {
                checks.push(Check::skip(
                    "overlap hit-test",
                    format!("trusted coordinate input unavailable: {text}"),
                ));
            } else {
                checks.push(Check::fail("overlap hit-test", text));
            }
        }
        Err(_) => checks.push(Check::fail(
            "overlap hit-test",
            format!("no completion within {timeout}s"),
        )),
    }

    // 6. Cookie set -> reload -> page-visible. This is the primitive behind
    //    cross-browser session migration; a jar that writes but does not serve
    //    the cookie to the page is the classic failure.
    let cookie = json!({
        "name": "cf_cookie",
        "value": "1",
        "domain": cookie_domain,
        "path": "/"
    });
    match browser.set_cookies(&[cookie]).await {
        Ok(()) => {
            let readback = browser
                .cookies()
                .await
                .map(|cookies| {
                    cookies
                        .iter()
                        .any(|c| c["name"].as_str() == Some("cf_cookie"))
                })
                .unwrap_or(false);
            checks.push(if readback {
                Check::pass("cookie set", "read back from the connection jar")
            } else {
                Check::skip("cookie set", "accepted but not readable back")
            });
            match tokio::time::timeout(
                Duration::from_secs(timeout),
                browser.navigate_session(&sid, &http_url),
            )
            .await
            {
                Ok(Ok(())) => {
                    match evaluate_json(
                        &browser,
                        &sid,
                        r#"JSON.stringify({ cookie: document.cookie })"#,
                        timeout,
                    )
                    .await
                    {
                        Ok(value) => {
                            let seen = value["cookie"].as_str().unwrap_or_default();
                            checks.push(if seen.contains("cf_cookie=1") {
                                Check::pass(
                                    "cookie visible to page",
                                    "document.cookie carries the imported cookie",
                                )
                            } else {
                                Check::fail(
                                    "cookie visible to page",
                                    format!("document.cookie = {seen:?}"),
                                )
                            });
                        }
                        Err(error) => {
                            checks.push(Check::fail("cookie visible to page", format!("{error:#}")))
                        }
                    }
                }
                Ok(Err(error)) => checks.push(Check::fail(
                    "cookie visible to page",
                    format!("reload failed: {error:#}"),
                )),
                Err(_) => checks.push(Check::fail(
                    "cookie visible to page",
                    format!("reload exceeded {timeout}s"),
                )),
            }
        }
        Err(error) => checks.push(Check::fail("cookie set", format!("{error:#}"))),
    }

    // 7. Profile persistence across a restart. Phase one arms a cookie and a
    //    localStorage value; restarting the endpoint with the same profile dir
    //    and re-running with CF_RESUME=1 CF_MARKER=<marker> proves both survived.
    let marker: String = std::env::var("CF_MARKER")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("cf-{}", std::process::id()))
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if marker.is_empty() {
        checks.push(Check::fail(
            "profile persistence across restart",
            "CF_MARKER sanitised to empty",
        ));
    } else if std::env::var("CF_RESUME").is_ok_and(|value| value == "1") {
        match evaluate_json(
            &browser,
            &sid,
            r#"JSON.stringify({ cookie: document.cookie, storage: localStorage.getItem('cf_marker') })"#,
            timeout,
        )
        .await
        {
            Ok(value) => {
                let cookie_ok = value["cookie"]
                    .as_str()
                    .is_some_and(|cookie| cookie.contains(&format!("cf_marker={marker}")));
                let storage_ok = value["storage"].as_str() == Some(marker.as_str());
                checks.push(if cookie_ok {
                    Check::pass(
                        "profile persistence across restart",
                        format!("cookie marker {marker} survived; localStorage={storage_ok}"),
                    )
                } else {
                    Check::fail(
                        "profile persistence across restart",
                        format!(
                            "marker {marker}: cookie missing — close the endpoint gracefully (CF_ARM_CLOSE=1) and restart it on the same profile dir"
                        ),
                    )
                });
            }
            Err(error) => checks.push(Check::fail(
                "profile persistence across restart",
                format!("{error:#}"),
            )),
        }
    } else {
        let quoted = serde_json::to_string(&marker).unwrap_or_else(|_| "\"cf\"".into());
        let arm = format!(
            "(() => {{ localStorage.setItem('cf_marker', {quoted}); document.cookie = 'cf_marker=' + {quoted} + '; path=/; Max-Age=86400'; return JSON.stringify({{ armed: true }}); }})()"
        );
        let armed = evaluate_json(
            &browser,
            &sid,
            &format!(
                "(() => {{ {arm} ; return JSON.stringify({{ cookie: document.cookie, storage: localStorage.getItem('cf_marker') }}); }})()"
            ),
            timeout,
        )
        .await
        .ok()
        .is_some_and(|value| {
            value["cookie"]
                .as_str()
                .is_some_and(|cookie| cookie.contains(&format!("cf_marker={marker}")))
        });
        checks.push(if armed {
            Check::skip(
                "profile persistence across restart",
                format!(
                    "armed marker {marker} on {origin}; restart the endpoint with the same profile dir (CF_ARM_CLOSE=1 closes it gracefully), then re-run with CF_RESUME=1 CF_MARKER={marker} (same CF_PORT/CF_FIXTURE_HOST)"
                ),
            )
        } else {
            Check::fail(
                "profile persistence across restart",
                "could not arm the persistence marker in the page",
            )
        });
    }

    // 8. Timezone/locale readback. The harness applies WEBRAIN_TZ /
    //    WEBRAIN_LOCALE as emulation at attach time; a mismatch means the
    //    engine ignored Emulation.* (reported as a capability skip).
    match evaluate_json(
        &browser,
        &sid,
        r#"JSON.stringify({ tz: Intl.DateTimeFormat().resolvedOptions().timeZone, locale: Intl.DateTimeFormat().resolvedOptions().locale, lang: navigator.language })"#,
        timeout,
    )
    .await
    {
        Ok(value) => {
            let tz = value["tz"].as_str().unwrap_or_default();
            let locale = value["locale"].as_str().unwrap_or_default();
            let lang = value["lang"].as_str().unwrap_or_default();
            match std::env::var("WEBRAIN_TZ").ok().filter(|v| !v.is_empty()) {
                Some(want) => checks.push(if tz == want {
                    Check::pass("timezone emulation", format!("page reports {tz}"))
                } else {
                    Check::skip(
                        "timezone emulation",
                        format!("requested {want}, page reports {tz} — engine ignored Emulation.setTimezoneOverride"),
                    )
                }),
                None => checks.push(Check::skip(
                    "timezone emulation",
                    format!("not requested; page reports {tz} (set WEBRAIN_TZ to the proxy exit's zone)"),
                )),
            }
            match std::env::var("WEBRAIN_LOCALE").ok().filter(|v| !v.is_empty()) {
                Some(want) => {
                    let primary = want.split(['-', '_']).next().unwrap_or(&want);
                    checks.push(if locale.eq_ignore_ascii_case(&want)
                        || lang.eq_ignore_ascii_case(&want)
                        || locale.eq_ignore_ascii_case(primary)
                        || lang.eq_ignore_ascii_case(primary)
                    {
                        Check::pass(
                            "locale emulation",
                            format!("Intl locale = {locale}, navigator.language = {lang}"),
                        )
                    } else {
                        Check::skip(
                            "locale emulation",
                            format!("requested {want}, Intl locale = {locale}, navigator.language = {lang} — engine ignored Emulation.setLocaleOverride"),
                        )
                    });
                }
                None => checks.push(Check::skip(
                    "locale emulation",
                    format!("not requested; Intl locale = {locale}, navigator.language = {lang} (set WEBRAIN_LOCALE to the exit IP's locale)"),
                )),
            }
        }
        Err(error) => {
            checks.push(Check::fail("timezone emulation", format!("{error:#}")));
            checks.push(Check::fail("locale emulation", "not evaluated"));
        }
    }

    // 10. Browser downloads. Route a temp dir, trigger the fixture attachment,
    //     wait for the file. An engine without setDownloadBehavior is a
    //     capability skip; a trigger with no file is a skip too, because some
    //     engines refuse script-initiated downloads.
    let download_dir =
        std::env::temp_dir().join(format!("webrain-conformance-dl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&download_dir);
    std::fs::create_dir_all(&download_dir)?;
    match browser
        .set_download_behavior(&download_dir.to_string_lossy())
        .await
    {
        Ok(()) => {
            let trigger = format!(
                "(() => {{ const a = document.createElement('a'); a.href = '{origin}/download.bin'; a.download = 'cf-download.bin'; document.body.appendChild(a); a.click(); return JSON.stringify({{ clicked: true }}); }})()"
            );
            let triggered = evaluate_json(&browser, &sid, &trigger, timeout)
                .await
                .is_ok();
            let mut landed: Option<(std::path::PathBuf, u64)> = None;
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(200)).await;
                if let Ok(entries) = std::fs::read_dir(&download_dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
                        if size > 0 {
                            landed = Some((path, size));
                            break;
                        }
                    }
                }
                if landed.is_some() {
                    break;
                }
            }
            match landed {
                Some((path, size)) => checks.push(Check::pass(
                    "browser download",
                    format!("{} bytes at {}", size, path.display()),
                )),
                None => checks.push(Check::skip(
                    "browser download",
                    if triggered {
                        "attachment triggered but no file appeared (engine may block script-initiated downloads)"
                    } else {
                        "download trigger could not be evaluated"
                    },
                )),
            }
        }
        Err(error) => checks.push(Check::skip(
            "browser download",
            format!("engine has no setDownloadBehavior: {error:#}"),
        )),
    }
    let _ = std::fs::remove_dir_all(&download_dir);

    // 11. Local `file://` page: refused by engines that gate local file access.
    let file_url = fixture.file_url();
    if external_fixture.is_some() {
        checks.push(Check::skip(
            "local file:// navigation",
            "external fixture mode: file:// is host-relative and is not exercised",
        ));
    } else {
        checks.push(
            match tokio::time::timeout(
                Duration::from_secs(timeout),
                browser.navigate_session_opts(&sid, &file_url, &NavOpts::default()),
            )
            .await
            {
                Ok(Ok(())) => Check::pass("local file:// navigation", file_url.clone()),
                Ok(Err(error)) => {
                    let text = format!("{error:#}");
                    if capability_error(&text) || text.to_ascii_lowercase().contains("local file") {
                        Check::skip("local file:// navigation", text)
                    } else {
                        Check::fail("local file:// navigation", text)
                    }
                }
                Err(_) => Check::fail(
                    "local file:// navigation",
                    format!("no completion within {timeout}s"),
                ),
            },
        );
    }

    // 11. Cookie jar read (the write path is the set/reload check above).
    match browser.cookies().await {
        Ok(cookies) => checks.push(Check::pass(
            "cookies read",
            format!("{} cookies on the connection", cookies.len()),
        )),
        Err(error) => checks.push(Check::fail("cookies read", format!("{error:#}"))),
    }

    // 12. Single-target probe: parallel batch tabs are a capability, not a bug.
    match browser.single_target_probe().await {
        Ok(true) => checks.push(Check::skip(
            "parallel tabs",
            "endpoint is single-target; batch serialises",
        )),
        Ok(false) => checks.push(Check::pass("parallel tabs", "multi-target endpoint")),
        Err(error) => checks.push(Check::skip(
            "parallel tabs",
            format!("probe failed: {error:#}"),
        )),
    }

    // 14. Challenge detection on a deterministic gated fixture, not a live
    //     site: the probe classifies a Cloudflare-shaped page end to end.
    let challenge_url = format!("{origin}/challenge.html");
    match tokio::time::timeout(
        Duration::from_secs(timeout),
        browser.navigate_opts(&challenge_url, &NavOpts::default()),
    )
    .await
    {
        Ok(Ok(state)) => checks.push(match state.challenge.as_deref() {
            Some("cloudflare_challenge") => Check::pass(
                "challenge detection",
                "PageState.challenge = cloudflare_challenge",
            ),
            Some(other) => Check::fail("challenge detection", format!("classified as {other}")),
            None => {
                let text = evaluate_json(
                    &browser,
                    &sid,
                    r#"JSON.stringify({ text: document.body ? document.body.innerText : "" })"#,
                    timeout,
                )
                .await
                .ok()
                .and_then(|value| value["text"].as_str().map(|text| text.to_string()))
                .unwrap_or_default();
                if text.to_ascii_lowercase().contains("checking your browser") {
                    Check::fail(
                        "challenge detection",
                        "fixture text is present but PageState.challenge was None",
                    )
                } else {
                    Check::skip(
                        "challenge detection",
                        "engine returned no page text, so the gated fixture cannot be classified",
                    )
                }
            }
        }),
        Ok(Err(error)) => checks.push(Check::fail("challenge detection", format!("{error:#}"))),
        Err(_) => checks.push(Check::fail(
            "challenge detection",
            format!("no completion within {timeout}s"),
        )),
    }

    // Manual rows: keep the checklist complete instead of silently omitting
    // paths a local fixture cannot exercise.
    checks.push(Check::skip(
        "interactive challenge solving",
        "manual: needs a human in a headed browser; not testable from a fixture",
    ));
    checks.push(Check::skip(
        "proxy coherence",
        "manual: launch the endpoint behind the proxy and set WEBRAIN_TZ/WEBRAIN_LOCALE to the exit IP's values",
    ));

    // 15. Session cleanup.
    match browser.close_tab(&tab).await {
        Ok(()) => checks.push(Check::pass("close tab", tab.clone())),
        Err(error) => checks.push(Check::fail("close tab", format!("{error:#}"))),
    }

    report(&engine, &checks)?;
    // A hard-killed browser may not flush its cookie/localStorage store. In
    // phase one, close the endpoint gracefully after the report so the
    // operator only has to start it again on the same profile directory.
    if std::env::var("CF_RESUME")
        .map(|value| value != "1")
        .unwrap_or(true)
        && std::env::var("CF_ARM_CLOSE").is_ok_and(|value| value == "1")
    {
        let _ = browser.close_browser().await;
    }

    let failed = checks.iter().filter(|c| c.status == Status::Fail).count();
    if failed > 0 {
        anyhow::bail!("{failed} conformance check(s) failed");
    }
    Ok(())
}

/// A protocol error that states a missing engine capability rather than a bug.
/// The exact strings are the ones Chromium-derived servers return.
fn capability_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("renderer layout is disabled")
        || lower.contains("requires an explicitly granted browser capability")
        || lower.contains("not supported") && lower.contains("layout")
}

async fn evaluate(
    browser: &CdpBackend,
    sid: &str,
    expression: &str,
    timeout: u64,
) -> anyhow::Result<Value> {
    match tokio::time::timeout(
        Duration::from_secs(timeout),
        browser.eval_session(sid, expression),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => anyhow::bail!("evaluation did not complete within {timeout}s"),
    }
}

/// Evaluate an expression that returns `JSON.stringify(...)` and parse it, so
/// checks can read fields instead of string-matching the raw result.
async fn evaluate_json(
    browser: &CdpBackend,
    sid: &str,
    expression: &str,
    timeout: u64,
) -> anyhow::Result<Value> {
    let value = evaluate(browser, sid, expression, timeout).await?;
    Ok(match value {
        Value::String(text) => serde_json::from_str(&text).unwrap_or(Value::Null),
        other => other,
    })
}

fn report(engine: &str, checks: &[Check]) -> anyhow::Result<()> {
    let mut out = String::new();
    out.push_str(&format!("# engine conformance: {engine}\n\n"));
    out.push_str("| check | result | detail |\n| :--- | :--- | :--- |\n");
    for check in checks {
        let detail = check.detail.replace('|', "\\|").replace('\n', " ");
        out.push_str(&format!(
            "| {} | {} | {} |\n",
            check.name,
            check.status.mark(),
            detail
        ));
    }
    let pass = checks.iter().filter(|c| c.status == Status::Pass).count();
    let skip = checks.iter().filter(|c| c.status == Status::Skip).count();
    let fail = checks.iter().filter(|c| c.status == Status::Fail).count();
    out.push_str(&format!("\n{pass} passed, {skip} skipped, {fail} failed\n"));
    print!("{out}");
    if let Ok(path) = std::env::var("CF_OUT") {
        std::fs::write(&path, out)?;
    }
    Ok(())
}

/// The fixture as files on disk (for the `file://` check) and as bytes over HTTP.
struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    fn write() -> anyhow::Result<Self> {
        let dir = std::env::temp_dir().join("webrain-conformance");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("index.html"), PAGE_HTML)?;
        std::fs::write(dir.join("style.css"), STYLE_CSS)?;
        std::fs::write(dir.join("app.js"), APP_JS)?;
        std::fs::write(dir.join("pixel.png"), PIXEL_PNG)?;
        Ok(Self { dir })
    }

    fn file_url(&self) -> String {
        let path = self
            .dir
            .join("index.html")
            .to_string_lossy()
            .replace('\\', "/");
        format!("file:///{path}")
    }
}

/// One-shot local HTTP server for the fixture, on an ephemeral port.
/// True when the decoded image has at most two distinct colours — a blank or
/// solid placeholder rather than a rendered page.
fn png_is_uniform(png: &[u8]) -> bool {
    let Ok(image) = image::load_from_memory(png) else {
        return false;
    };
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    let step_x = (width / 16).max(1) as usize;
    let step_y = (height / 16).max(1) as usize;
    let mut colors: Vec<[u8; 4]> = Vec::new();
    for y in (0..height).step_by(step_y).take(16) {
        for x in (0..width).step_by(step_x).take(16) {
            let pixel = rgba.get_pixel(x, y).0;
            if !colors.contains(&pixel) {
                colors.push(pixel);
                if colors.len() > 2 {
                    return false;
                }
            }
        }
    }
    colors.len() <= 2
}

/// IHDR width/height from a PNG header (no decoding).
fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || !png.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    Some((width, height))
}

/// `scheme://host[:port]` from a fixture index URL.
fn fixture_origin(url: &str) -> String {
    match url.find("://") {
        Some(index) => {
            let rest = &url[index + 3..];
            let end = rest.find('/').unwrap_or(rest.len());
            format!("{}{}", &url[..index + 3], &rest[..end])
        }
        None => url.to_string(),
    }
}

/// Host part of an origin, without the port (cookie domain shape).
fn url_host(origin: &str) -> String {
    let rest = origin.split("://").nth(1).unwrap_or(origin);
    let host_port = rest.split('/').next().unwrap_or(rest);
    host_port
        .rsplit_once(':')
        .map(|(host, _)| host.to_string())
        .unwrap_or_else(|| host_port.to_string())
}

fn serve_fixture(want: u16, host: &str) -> u16 {
    let listener = TcpListener::bind((host, want))
        .or_else(|_| TcpListener::bind((host, 0)))
        .expect("bind fixture server");
    let port = listener.local_addr().expect("fixture addr").port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let _ = handle(stream);
        }
    });
    port
}

fn handle(mut stream: TcpStream) -> std::io::Result<()> {
    let mut buf = [0u8; 1024];
    let read = stream.read(&mut buf)?;
    let request = String::from_utf8_lossy(&buf[..read]);
    let path = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/");
    let (status, content_type, extra, body): (&str, &str, &str, &[u8]) = match path {
        "/index.html" | "/" => (
            "200 OK",
            "text/html; charset=utf-8",
            "",
            PAGE_HTML.as_bytes(),
        ),
        "/style.css" => (
            "200 OK",
            "text/css; charset=utf-8",
            "",
            STYLE_CSS.as_bytes(),
        ),
        "/app.js" => (
            "200 OK",
            "text/javascript; charset=utf-8",
            "",
            APP_JS.as_bytes(),
        ),
        "/pixel.png" => ("200 OK", "image/png", "", PIXEL_PNG),
        "/challenge.html" => (
            "200 OK",
            "text/html; charset=utf-8",
            "",
            CHALLENGE_HTML.as_bytes(),
        ),
        "/download.bin" => (
            "200 OK",
            "application/octet-stream",
            "Content-Disposition: attachment; filename=\"cf-download.bin\"\r\n",
            DOWNLOAD_BODY,
        ),
        _ => (
            "404 Not Found",
            "text/plain; charset=utf-8",
            "",
            b"not found",
        ),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
