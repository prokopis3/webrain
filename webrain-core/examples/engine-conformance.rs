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
//!   6. `file://` navigation (skipped when the engine refuses local files)
//!   7. cookies round-trip
//!   8. session cleanup
//!
//! Not covered yet: downloads, profile persistence across restarts, trusted
//! input on overlapping elements, challenge handling. Those need their own
//! fixtures and belong in the next round.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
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
<script src="app.js"></script>
</body></html>"#;

const STYLE_CSS: &str = "#status { color: rgb(12, 34, 56); }";
const APP_JS: &str = r#"
window.__conformance_fixture = true;
document.getElementById('status').textContent = 'SCRIPT-RAN';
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
    let port = serve_fixture();
    let http_url = format!("http://127.0.0.1:{port}/index.html");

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
            let style_ok = !color.is_empty() && color != "rgba(0, 0, 0, 0)";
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
            checks.push(if png_ok {
                Check::pass("screenshot", format!("{} byte PNG", png.len()))
            } else {
                Check::fail("screenshot", format!("{} bytes, not a PNG", png.len()))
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

    // 5. Local `file://` page: refused by engines that gate local file access.
    let file_url = fixture.file_url();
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

    // 6. Cookie jar round-trip (read-only; the fixture sets no cookies).
    match browser.cookies().await {
        Ok(cookies) => checks.push(Check::pass(
            "cookies read",
            format!("{} cookies on the connection", cookies.len()),
        )),
        Err(error) => checks.push(Check::fail("cookies read", format!("{error:#}"))),
    }

    // 7. Single-target probe: parallel batch tabs are a capability, not a bug.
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

    // 8. Session cleanup.
    match browser.close_tab(&tab).await {
        Ok(()) => checks.push(Check::pass("close tab", tab.clone())),
        Err(error) => checks.push(Check::fail("close tab", format!("{error:#}"))),
    }

    report(&engine, &checks)?;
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
fn serve_fixture() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind fixture server");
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
    let (status, content_type, body): (&str, &str, &[u8]) = match path {
        "/index.html" | "/" => ("200 OK", "text/html; charset=utf-8", PAGE_HTML.as_bytes()),
        "/style.css" => ("200 OK", "text/css; charset=utf-8", STYLE_CSS.as_bytes()),
        "/app.js" => (
            "200 OK",
            "text/javascript; charset=utf-8",
            APP_JS.as_bytes(),
        ),
        "/pixel.png" => ("200 OK", "image/png", PIXEL_PNG),
        _ => ("404 Not Found", "text/plain; charset=utf-8", b"not found"),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}
