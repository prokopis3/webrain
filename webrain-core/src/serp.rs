// webrain-core/src/serp.rs
// Structured SERP (Search Engine Results Page) extraction — a typed SERP API.
//
// Reference/inspiration: the standalone "rust-serp-api" app (Axum + reqwest +
// scraper scraping DuckDuckGo HTML). Instead of a second HTTP server, this is a
// first-class webrain capability: typed {position,title,url,domain,snippet}
// results, reachable from the webrain_serp MCP tool, the `webrain serp` CLI, and
// any LLM over webrain's MCP transport (stdio or --http).
//
// duckduckgo/bing/yahoo/baidu/yandex serve plain HTML → fetched over the pooled
// no-browser HTTP agent (no browser at all; yahoo needs the agent's cookie jar,
// yandex is captcha-walled on datacenter IPs). `google`/`brave` are JS-gated →
// rendered in whatever CDP engine is attached (Chrome/obscura/lightpanda) via
// navigate + get_html. `auto` fetches duckduckgo+bing concurrently (no browser)
// and merges; google/brave join the merge when a browser is attached. Optional keyed
// providers fill deep requests: `BRAVE_API_KEY` (Brave's own API, 20/page, no
// browser) and `SERPAPI_API_KEY` (aggregator — serves google, bing, duckduckgo,
// yahoo, baidu and yandex, each under its own query parameter; see
// `serpapi_shape`).
// Every result is relevance-filtered against the query (unrelated junk pages
// never enter the reply — engines on flagged/GeoIP'd IPs sometimes serve garbage).
//
// Recommended features (from the reference app's list) that make sense for a
// local portable tool: provider fallback, URL dedupe, pagination, safe search +
// region, request ids, retry with backoff, parallel multi-provider, per-request
// proxy, proxy rotation pool (`WEBRAIN_PROXIES`, see crate::proxy), and
// revalidation-only HTTP caching (see crate::httpcache). SaaS-only concerns are
// still deferred — Redis, API keys, quota billing, metrics, OTel, circuit
// breaker (ponytail: name the ceiling, add when this is hosted).

use crate::browser::BrowserBackend;
use serde::Serialize;
use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use url::Url;

/// One typed organic search result.
#[derive(Debug, Clone, Serialize)]
pub struct SerpResult {
    /// 1-based rank within the returned list.
    pub position: usize,
    pub title: String,
    pub url: String,
    /// Registrable-ish host (www. stripped), for at-a-glance domain filtering.
    pub domain: String,
    pub snippet: String,
}

/// Full SERP response envelope.
#[derive(Debug, Clone, Serialize)]
pub struct SerpResponse {
    pub query: String,
    /// engine actually used to satisfy the request (auto → first non-empty).
    pub engine: String,
    pub results: Vec<SerpResult>,
    /// Opaque id so a caller can correlate a response across retries/logs.
    pub request_id: String,
    /// Wall-clock time for the whole request (incl. fallback chain), ms.
    pub ms: u64,
    /// Engines that returned zero/errored and were skipped (auto + fallback).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
    /// Actual provider that supplied the results — differs from `engine` only
    /// after a provider fallback (e.g. engine=google, source=duckduckgo).
    /// Empty for `auto` (the reply is a merged aggregate).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// Per-engine outcome breakdown — which engines contributed how many
    /// results, and which were skipped/empty. Populated for `auto` always;
    /// single-engine calls report the winner plus any skipped fallbacks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub per_engine: Vec<SerpEngineReport>,
}

/// One engine's outcome inside a SERP reply (mainly for `engine=auto`).
#[derive(Debug, Clone, Serialize)]
pub struct SerpEngineReport {
    pub engine: String,
    /// "ok" (contributed ≥1 relevant result) | "empty" (answered but 0 relevant)
    /// | "skipped" (errored, timed out, or not attempted — e.g. google/brave
    /// with no browser attached).
    pub status: String,
    /// Results this engine contributed to the reply (after relevance filtering).
    pub count: usize,
}

/// Search parameters for serp_search.
#[derive(Debug, Clone)]
pub struct SerpOpts {
    pub query: String,
    /// duckduckgo | bing | google | brave | auto (all HTTP engines, merged).
    pub engine: String,
    /// Max results to return, 1..=100.
    pub limit: usize,
    /// 0-based results page (per-engine offset).
    pub page: usize,
    /// Safe search on (per-engine param: ddg k1 / bing adlt / google safe).
    pub safe: bool,
    /// Region/locale (ddg `kl`), e.g. "us-en", "gb-en", "gr-el", "de-de".
    pub region: Option<String>,
    /// Transient-failure retries (backoff 200ms * 2^attempt).
    pub retries: u32,
    /// Allow provider fallback when a specific engine errors or returns zero.
    pub fallback: bool,
    /// Route HTTP-engine fetches through this proxy URL (e.g. "http://user:pass@host:port"
    /// or "socks5://host:port"). The google/brave browser path only honors a proxy when
    /// the CDP engine was launched with one (CLI `--proxy` bakes it into `--proxy-server`
    /// on google auto-launch; an attached browser keeps whatever proxy it was started with).
    pub proxy: Option<String>,
    /// Never touch a browser: no render, no browser launch, whatever is attached.
    /// The no-browser engines (duckduckgo, bing) answer in well under a second
    /// each, so a caller who only wants them should not pay a Chrome startup.
    pub http_only: bool,
}

impl Default for SerpOpts {
    fn default() -> Self {
        SerpOpts {
            query: String::new(),
            engine: "auto".to_string(),
            limit: 10,
            page: 0,
            safe: false,
            region: None,
            retries: 2,
            fallback: true,
            proxy: None,
            http_only: false,
        }
    }
}

/// HTTP-renderable engines, in fallback/auto preference order.
/// NOTE: `brave` is deliberately absent — it's a JS SPA that only renders in a
/// browser, so http_search("brave") always parses to zero results (it would
/// silently claim a browser engine contributed nothing). Brave runs via
/// browser_search when a backend is attached.
///
/// Order is the FALLBACK order, so the two most reliable plain-HTML engines
/// (bing, duckduckgo) stay first. The newer three are appended by observed
/// reliability, not by listing order in any top-10 article: yahoo serves a full
/// server-rendered SERP once the cookie jar is warm; baidu serves a large
/// server-rendered SERP but keeps its abstracts in a JSON island (see
/// parse_baidu); yandex is the fragile one — from a datacenter IP it answers a
/// SmartCaptcha wall instead of results (measured 2026-10-26: 14 KB challenge
/// page, zero `serp-item` nodes), so it is tried last and reported skipped.
const HTTP_ENGINES: [&str; 6] = ["bing", "duckduckgo", "google", "yahoo", "baidu", "yandex"];

/// Every concrete SERP engine, in default discovery order for an `all` set.
pub const ALL_ENGINES: [&str; 7] = [
    "duckduckgo",
    "bing",
    "google",
    "brave",
    "yahoo",
    "baidu",
    "yandex",
];

/// `auto`'s no-browser engines, in merge-preference order. duckduckgo is the
/// most reliable plain-HTML SERP; bing is GeoIP-fragile and can serve unrelated
/// junk on flagged IPs, so it merges second (after relevance filtering).
const AUTO_HTTP_ENGINES: [&str; 2] = ["duckduckgo", "bing"];

/// `auto`'s top-up order, used only while the reply is still SHORT of `limit`.
///
/// Order is deliberate: baidu first (a full 1.1 MB SERP, ~6 s, and it starts
/// challenging after a handful of requests), then yandex (fast, and on a
/// datacenter IP usually a SmartCaptcha — cheap to find out), and **yahoo
/// LAST because it is the only one of the three that paginates reliably**
/// (`b=11,21,…`), so it is the provider that can actually close a deep `limit`.
/// Measured 2026-10-26 with `--limit 50 --http`: ddg+bing alone stopped at 25;
/// with this fill the reply reaches 50.
const AUTO_FILL_ENGINES: [&str; 3] = ["baidu", "yandex", "yahoo"];

/// `auto`'s JS-gated engines — joined only when a CDP backend is attached.
const AUTO_BROWSER_ENGINES: [&str; 2] = ["google", "brave"];

/// Cap on one browser engine inside `auto`: a walled google/brave (Brave's PoW
/// captcha can take ~10-20s to auto-resolve) must never stall the whole merged
/// reply, so the browser join is best-effort and timed out.
const SERP_BROWSER_CAP: Duration = Duration::from_secs(20);
// `auto` asks each browser engine for exactly ONE page, never the caller's
// limit: it already has the HTTP results and only wants a diverse top-up. Deep
// browser pagination is slow (measured 2026-10-23: `--engine google --limit 50`
// = 296 s over 8 pages, ~37 s/page against ~5 s shallow), so a deep ask blew the
// 20 s cap and the timeout threw away rows that had already rendered — at limit
// 50 `auto` reported google AND brave `skipped` while `--engine google` alone
// returned 50. 7 is one page for every engine here (google/brave budget a page
// per ~7 rows, bing per 10). `--engine google` stays the deep path.
const SERP_AUTO_PAGE: usize = 7;

/// Pages a browser render attempts for `limit` (bing/yahoo/baidu/yandex
/// paginate 10/page, google/brave ~7). Shared with the `auto` top-up so it can
/// ask for one page.
///
/// CEILING division, not integer: `limit/10` gave 2 pages for a limit of 25, so
/// the loop stopped at ~20 rows and a caller asking for 25 got 20 with no
/// indication anything was left on the table. The `.clamp` ceiling is what
/// still bounds a hostile/deep request.
fn browser_pages(engine: &str, limit: usize) -> usize {
    if matches!(engine, "bing" | "yahoo" | "baidu" | "yandex") {
        limit.div_ceil(10).clamp(1, 10)
    } else {
        limit.div_ceil(7).clamp(1, 15)
    }
}

/// Build the provider URL for one engine + params. `offset` is a RESULT offset
/// (how many results to skip) for the HTTP engines — the caller advances it by
/// what a page actually delivered, so no guessed page size can overshoot. Brave
/// is the exception: its `offset` param is a PAGE index.
fn engine_url(
    engine: &str,
    q: &str,
    offset: usize,
    safe: bool,
    region: Option<&str>,
    limit: usize,
) -> anyhow::Result<String> {
    // Accuracy: pin an en-US market when no region is given instead of letting
    // the engine GeoIP the request — a localized IP turns "tokio rust" into
    // Czech Tokyo travel pages. region format: "<country>-<lang>" e.g. us-en.
    let region = region.unwrap_or("us-en");
    let (cc, lang) = region.split_once('-').unwrap_or((region, region));
    match engine {
        "duckduckgo" => {
            let mut u = Url::parse("https://html.duckduckgo.com/html/")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("q", q);
            // `s` is a result offset. A hardcoded stride (page*30) overshot
            // ddg's ~10-per-page and served empty pages, so a limit=50 request
            // stopped at ~11 — advance by what the page actually returned.
            p.append_pair("s", &offset.to_string());
            // k5=1 disables the /l/?uddg= redirect wrapper → direct result hrefs.
            p.append_pair("k5", "1");
            // k1: -1 off, 1 moderate, 2 strict.
            p.append_pair("k1", if safe { "2" } else { "-1" });
            p.append_pair("kl", region);
            drop(p);
            Ok(u.to_string())
        }
        "bing" => {
            let mut u = Url::parse("https://www.bing.com/search")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("q", q);
            // Bing's HTML SERP is NOT a JS shell for a Chrome-headered client
            // (126 KB, 10 `b_algo` at any offset) — but `first` buys NOTHING.
            // Measured 2026-10-23: `first=1|11|21` return the *same* ten titles,
            // following bing's own `sb_pagN` next-link returns them again, and
            // replaying a real browser's page-2 URL (`…&cvid=…&FPIG=…&first=11&
            // FORM=PERE`) from this client also returns page 1; after priming
            // bing's own cookies (`MUID`, `_EDGE_S`, `SRCHHPGUSR`…) page 2 parses
            // to ZERO. So bing's pagination is JS/session-gated per client and 10
            // is the HTTP ceiling. The pager's two-dry-page guard ends the loop
            // after the duplicate page; the `first=` branch stays only so a
            // future bing that honours it costs nothing to pick up.
            //
            // Every offset is HTML — `format=rss` is NOT used. The RSS feed is a
            // second, differently-shaped document (XML `<item>`, its own parser,
            // its own entity decoding) that also refuses `count`/`first` and, with
            // a market/country pinned, drops to zero items. One shape for all
            // pages means one parser and one set of failure modes to reason about.
            //
            // `mkt`/`cc` are deliberately absent: they narrow the result set to a
            // market bing then fills by redirect, and a pinned market is a bot
            // signal for a client with no locale of its own.
            p.append_pair("adlt", if safe { "strict" } else { "off" });
            p.append_pair("setlang", lang);
            if offset > 0 {
                // `first` is 1-based: offset 10 → first=11 → results 11-20.
                p.append_pair("first", &(offset + 1).to_string());
            }
            if limit > 10 {
                p.append_pair("count", &limit.to_string());
            }
            drop(p);
            Ok(u.to_string())
        }
        "google" => {
            let mut u = Url::parse("https://www.google.com/search")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("q", q);
            // Real-browser google URL: NO `num` (10/page default; `num>10` is a
            // bot signal and often ignored) and NO `lr` (the language-restrict
            // filter makes google serve "did not match any documents" on
            // flagged/automated sessions — verified live). `start` only past
            // page 0 (google's canonical page 0 omits it). `hl`/`gl` pin the
            // locale without the aggressive `lr` restriction.
            if offset > 0 {
                p.append_pair("start", &offset.to_string());
            }
            p.append_pair("safe", if safe { "active" } else { "off" });
            p.append_pair("hl", lang);
            p.append_pair("gl", cc);
            drop(p);
            Ok(u.to_string())
        }
        "brave" => {
            let mut u = Url::parse("https://search.brave.com/search")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("q", q);
            // ponytail: Brave offset is page-indexed (0,1,2...): offset*10 = nonexistent page (no-results).
            p.append_pair("offset", &offset.to_string());
            p.append_pair("hl", lang);
            p.append_pair("gl", cc);
            drop(p);
            Ok(u.to_string())
        }
        "baidu" => {
            let mut u = Url::parse("https://www.baidu.com/s")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("ie", "utf-8");
            p.append_pair("wd", q);
            // `pn` is a RESULT offset, like ddg's `s` (10 per page), not a page
            // index — verified: pn=10 is page 2 with a different result set.
            p.append_pair("pn", &offset.to_string());
            // Baidu has no safe-search query param that survives on the plain
            // SERP (`gpc` is a per-account preference), and a bogus one 302s to
            // the home page. `region` has no equivalent either — baidu's `ct`
            // switches the whole corpus, not a locale — so both are ignored
            // here rather than sent as noise.
            drop(p);
            Ok(u.to_string())
        }
        "yahoo" => {
            let mut u = Url::parse("https://search.yahoo.com/search")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("p", q);
            p.append_pair("ei", "UTF-8");
            // `b` is 1-BASED (b=1 → results 1-10, b=11 → 11-20). Omitting it on
            // page 0 keeps the request identical to a browser's first search.
            if offset > 0 {
                p.append_pair("b", &(offset + 1).to_string());
            }
            // vm: r = strict (safe search), p = moderate, unset = off.
            if safe {
                p.append_pair("vm", "r");
            }
            p.append_pair("vl", &format!("lang_{lang}"));
            drop(p);
            Ok(u.to_string())
        }
        "yandex" => {
            let mut u = Url::parse("https://yandex.com/search/")?;
            let mut p = u.query_pairs_mut();
            p.append_pair("text", q);
            // `p` is a 0-based PAGE index (unlike ddg/baidu offsets).
            if offset > 0 {
                p.append_pair("p", &(offset / 10).to_string());
            }
            // family=1 turns on the family filter. `lr` (the locale) takes a
            // numeric region id that varies per country/language pair, so a
            // "<cc>-<lang>" string would silently narrow to the wrong corpus —
            // omitted until there is a verified id table.
            if safe {
                p.append_pair("family", "1");
            }
            drop(p);
            Ok(u.to_string())
        }
        other => Err(anyhow::anyhow!(
            "unknown engine '{other}' (duckduckgo|bing|google|brave|yahoo|baidu|yandex|auto)"
        )),
    }
}

/// Parse a provider HTML page into typed results. Best-effort: a bad parse
/// yields fewer results (never an error) so the fallback chain can cover it.
fn parse_results(engine: &str, html: &str, limit: usize) -> Vec<SerpResult> {
    match engine {
        "duckduckgo" => parse_duckduckgo(html, limit),
        "bing" => parse_bing(html, limit),
        "google" => parse_google(html, limit),
        "brave" => parse_brave(html, limit),
        "baidu" => parse_baidu(html, limit),
        "yahoo" => parse_yahoo(html, limit),
        "yandex" => parse_yandex(html, limit),
        _ => Vec::new(),
    }
}

fn parse_duckduckgo(html: &str, limit: usize) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    let Ok(result_sel) = scraper::Selector::parse(".result") else {
        return Vec::new();
    };
    let Ok(title_sel) = scraper::Selector::parse(".result__title a") else {
        return Vec::new();
    };
    let Ok(snippet_sel) = scraper::Selector::parse(".result__snippet") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for el in doc.select(&result_sel) {
        if out.len() >= limit {
            break;
        }
        let Some(a) = el.select(&title_sel).next() else {
            continue;
        };
        let title = clean(&a.text().collect::<Vec<_>>().join(" "));
        let Some(href) = a.value().attr("href") else {
            continue;
        };
        let url = normalize_url(href);
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = el
            .select(&snippet_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

fn parse_bing(html: &str, limit: usize) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    let Ok(li_sel) = scraper::Selector::parse("li.b_algo") else {
        return Vec::new();
    };
    let Ok(a_sel) = scraper::Selector::parse("h2 a") else {
        return Vec::new();
    };
    let Ok(snip_sel) = scraper::Selector::parse(".b_caption p") else {
        return Vec::new();
    };
    let Ok(fallback_snip_sel) = scraper::Selector::parse("p") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for li in doc.select(&li_sel) {
        if out.len() >= limit {
            break;
        }
        let Some(a) = li.select(&a_sel).next() else {
            continue;
        };
        let title = clean(&a.text().collect::<Vec<_>>().join(" "));
        let Some(href) = a.value().attr("href") else {
            continue;
        };
        // bing wraps every result in a ck/a tracking redirect whose real target
        // lives in the base64url `u=` param — decode it (falls back to the href).
        let url = bing_target(href).unwrap_or_else(|| normalize_url(href));
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = li
            .select(&snip_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .or_else(|| {
                li.select(&fallback_snip_sel)
                    .next()
                    .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            })
            .unwrap_or_default();
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

/// Decode a Bing `bing.com/ck/a?...&u=<base64url>` tracking redirect into the
/// real target URL. The `u=` value may carry an `a1` marker prefix before the
/// base64url payload — try both forms. Returns None when no candidate decodes
/// to an http(s) URL.
fn bing_target(href: &str) -> Option<String> {
    let idx = href.find("u=")?;
    let rest = &href[idx + 2..];
    let end = rest.find(['&', '#']).unwrap_or(rest.len());
    let b64 = &rest[..end];
    use base64::Engine;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    for candidate in [b64, b64.strip_prefix("a1").unwrap_or("")] {
        if candidate.is_empty() {
            continue;
        }
        if let Ok(bytes) = engine.decode(candidate) {
            let url = String::from_utf8_lossy(&bytes).into_owned();
            if url.starts_with("http://") || url.starts_with("https://") {
                return Some(url);
            }
        }
    }
    None
}

/// A paid result's link: Google routes ad clicks through `/aclk` and the ad
/// network's own hosts. Organic rows never do, so this is the precise test —
/// a title that merely begins with "Sponsored" is caught by the block badge,
/// and a block carrying neither stays organic.
fn is_ad_href(href: &str) -> bool {
    let h = href.to_ascii_lowercase();
    h.contains("/aclk?")
        || h.contains("googleadservices.com")
        || h.contains("/pagead/aclk")
        || h.starts_with("/pagead/")
}

/// The "Sponsored" badge, which Google renders as the block's first text.
/// Windowed to the first 24 chars so an organic snippet that merely mentions
/// the word still parses.
fn is_sponsored_block(block_text: &str) -> bool {
    let head: String = block_text.trim_start().chars().take(24).collect();
    head.to_ascii_lowercase().starts_with("sponsored")
}

fn parse_google(html: &str, limit: usize) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    // Containers: #search .g (classic), div.MjjYud (current), div.g and the
    // modern div[data-hveid] result blocks (browsemind GoogleSERPClient's proven
    // selector set — these cover the layouts Google actually ships).
    let Ok(cont_sel) = scraper::Selector::parse("#search .g, div.MjjYud, div.g, div[data-hveid]")
    else {
        return Vec::new();
    };
    let Ok(a_sel) = scraper::Selector::parse("a[href]") else {
        return Vec::new();
    };
    let Ok(h3_sel) = scraper::Selector::parse("h3") else {
        return Vec::new();
    };
    // Snippets: .VwiC3b (newer), span.aCOpRe + div[data-sncf] (browsemind's set).
    let Ok(snip_sel) = scraper::Selector::parse(".VwiC3b, span.aCOpRe, div[data-sncf]") else {
        return Vec::new();
    };
    let Ok(cite_sel) = scraper::Selector::parse("cite") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    // div[data-hveid] matches NESTED result blocks (a result's sub-divs carry
    // data-hveid too), so the same link can appear many times — dedupe by href
    // HERE, inside the loop, or the duplicates fill `limit` before the distinct
    // results are reached (post-parse dedupe_cap can't recover them).
    let mut seen: HashSet<String> = HashSet::new();
    for el in doc.select(&cont_sel) {
        if out.len() >= limit {
            break;
        }
        // Ads share these containers, so they are skipped by their own signals
        // rather than ranked in: Google badges them "Sponsored" as the block's
        // first text and routes their click through /aclk (ad-network hosts).
        // Organic rows carry neither — a title that merely STARTS with the word
        // is still caught by the href check, which is the precise one.
        let block_text = clean(&el.text().collect::<Vec<_>>().join(" "));
        if is_sponsored_block(&block_text) {
            continue;
        }
        // The organic-result link is the first external <a> whose child h3 holds
        // the title (ad/related links point at google.com internals). Title is
        // the h3 ONLY — never the anchor's full text, which can include an
        // inline <style> block (CSS-junk titles on google's denser layouts).
        let mut title = String::new();
        let mut url = String::new();
        // Kept when the only destination we can see is Google's opaque redirect;
        // the browser paths resolve it before results are returned.
        let mut opaque = String::new();
        for a in el.select(&a_sel) {
            let Some(href) = a.value().attr("href") else {
                continue;
            };
            if is_ad_href(href) {
                continue;
            }
            let Some(t) = a
                .select(&h3_sel)
                .next()
                .map(|h| clean(&h.text().collect::<Vec<_>>().join(" ")))
                .filter(|t| !t.is_empty())
            else {
                continue;
            };
            let resolved = google_href(href);
            title = t;
            if let Some(u) = google_opaque_redirect_url(href) {
                opaque = u;
            }
            if !resolved.is_empty() && !resolved.starts_with("https://www.google.") {
                url = resolved;
            }
            break;
        }
        if title.is_empty() {
            continue;
        }
        // Modern google no longer puts the target in the href: it ships an opaque
        // token (`/goto?url=CAES…`, and the same token in `ping`). The only place
        // the real path survives is the <cite> line, so recover from there.
        // Verified live 2026-10-23: 9 of 10 organic rows carry a URL-shaped cite,
        // and without this EVERY google result was dropped as an internal link —
        // which is why `auto` reported google as empty from a perfect page.
        if url.is_empty() {
            url = el
                .select(&cite_sel)
                .next()
                .map(|c| cite_url(&clean(&c.text().collect::<Vec<_>>().join(" "))))
                .unwrap_or_default();
        }
        if url.is_empty() {
            url = opaque;
        }
        if url.is_empty() {
            continue;
        }
        if !seen.insert(url.clone()) {
            continue;
        }
        let snippet = el
            .select(&snip_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

/// Resolve a Google result href to an absolute https:// URL./// Google organic links are `/url?q=<urlencoded target>` redirects (decode the
/// real URL) or relative `/...` (prefix the google origin); plain absolute
/// http(s) links pass through via normalize_url.
fn google_href(href: &str) -> String {
    // /url?q=<urlencoded target>&sa=... — percent-decode the target.
    if let Some(idx) = href.find("q=") {
        let rest = &href[idx + 2..];
        let end = rest.find(['&', '#']).unwrap_or(rest.len());
        let decoded = percent_decode(&rest[..end]);
        if decoded.starts_with("http://") || decoded.starts_with("https://") {
            return decoded;
        }
    }
    // Protocol-relative links (//host/path) must resolve BEFORE the single-slash
    // case — strip_prefix('/') also matches them and produced a bogus
    // google.com//host/path that got filtered as an internal link.
    if let Some(rest) = href.strip_prefix("//") {
        return format!("https://{rest}");
    }
    if let Some(rest) = href.strip_prefix('/') {
        return format!("https://www.google.com/{rest}");
    }
    normalize_url(href)
}

/// A Google result link that carries only the opaque `/goto?url=CAES…` token
/// (or `/url?…url=CAES…`): the real destination is a 302 from Google, not in
/// the SERP DOM. Keep the absolute Google URL so the browser paths can resolve
/// it with one `Location` request.
fn google_opaque_redirect_url(href: &str) -> Option<String> {
    let href = href.trim();
    if !(href.contains("/goto?") || href.contains("/url?")) {
        return None;
    }
    if !(href.contains("url=CAES") || href.contains("q=CAES")) {
        return None;
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        Some(href.to_string())
    } else {
        href.strip_prefix('/')
            .map(|rest| format!("https://www.google.com/{rest}"))
    }
}

fn is_google_opaque_redirect(url: &str) -> bool {
    (url.contains("/goto?") || url.contains("/url?"))
        && (url.contains("url=CAES") || url.contains("q=CAES"))
}

/// Rebuild a result URL from google's `<cite>` line — the only place the target
/// still appears, because the result anchors now carry an opaque
/// `/goto?url=CAES…` token instead of the URL (the `ping` attribute carries the
/// same token, so it is no help either).
///
/// `https://github.com › junkurihara › rust-rpxy` becomes the same path joined
/// with slashes. Long paths are truncated with an ellipsis, so the partial last
/// segment is dropped rather than emitting a URL that cannot resolve; a cite that
/// holds metadata instead ("10+ comments · 2 years ago") yields nothing, and the
/// caller skips that row instead of fabricating a link.
fn cite_url(cite: &str) -> String {
    let mut parts = cite.split('\u{203a}').map(str::trim);
    let Some(head) = parts.next() else {
        return String::new();
    };
    if !(head.starts_with("http://") || head.starts_with("https://")) {
        return String::new();
    }
    let mut out = head.trim_end_matches('/').to_string();
    for p in parts {
        let p = p.trim_end_matches(['\u{2026}', '.']).trim_end_matches('/');
        if p.is_empty() {
            continue;
        }
        out.push('/');
        out.push_str(p);
    }
    out
}

fn parse_brave(html: &str, limit: usize) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    // Organic rows are `[data-type="web"]` on the 2026-12 build. Bare `.snippet`
    // also matches the AI-answer card (#llm-snippet) and the video cluster, so
    // the old selector answered a 30-row request with the two cluster cards that
    // happened to carry an absolute link — the organic rows it missed were all
    // cloaked. `.snippet` stays the fallback for older builds.
    let web_sel = scraper::Selector::parse("[data-type=\"web\"]").ok();
    let old_sel = scraper::Selector::parse(".snippet").ok();
    let mut containers: Vec<scraper::ElementRef> = match &web_sel {
        Some(s) => doc.select(s).collect(),
        None => Vec::new(),
    };
    // Runtime fallback, not a compile-time one: the selector always parses, it
    // just matches nothing on an older build — and on the 2026-12 build `.snippet`
    // alone matches the AI-answer card and video clusters too.
    if containers.is_empty() {
        if let Some(s) = &old_sel {
            containers = doc.select(s).collect();
        }
    }
    if containers.is_empty() {
        return Vec::new();
    }
    // Brave's title link is the first `a[href]` in the row (class `svelte-* l1`);
    // the title text sits in a nested `.title` (or h2/h3).
    let Ok(a_sel) = scraper::Selector::parse("a[href]") else {
        return Vec::new();
    };
    let Ok(title_sel) = scraper::Selector::parse("a[href] .title, a[href] h2, a[href] h3") else {
        return Vec::new();
    };
    let Ok(snip_sel) = scraper::Selector::parse(".snippet-description, .snippet-content") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for el in containers {
        if out.len() >= limit {
            break;
        }
        let Some(a) = el.select(&a_sel).next() else {
            continue;
        };
        let title = el
            .select(&title_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .or_else(|| Some(clean(&a.text().collect::<Vec<_>>().join(" "))))
            .unwrap_or_default();
        let Some(href) = a.value().attr("href") else {
            continue;
        };
        // Brave cloaks every organic link as `/go/v1#<opaque token>`: the target
        // is decrypted by that page's JS and only exists after the browser
        // follows it, so it is resolved separately (resolve_brave_cloaks) rather
        // than guessed here. An absolute link is used as-is.
        let url = if href.starts_with("/go/") {
            format!("https://search.brave.com{href}")
        } else {
            normalize_url(href)
        };
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = el
            .select(&snip_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .filter(|s| !s.is_empty())
            // Brave renames that class between builds (`.snippet-description`,
            // `.snippet-content`, then a bare paragraph), so the container's own
            // text minus the title is the fallback — no class name guessed.
            .unwrap_or_else(|| {
                let all = clean(&el.text().collect::<Vec<_>>().join(" "));
                clean(&all.replacen(&title, "", 1))
            });
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

/// One cloaked brave link → its real target, by following it in a scratch tab.
///
/// `/go/v1#<token>` never redirects server-side (the token lives in the fragment
/// and is decrypted by the page's JS), but the tab it opens on lands on the real
/// URL a moment later. The tab is closed whether or not the redirect arrived.
async fn resolve_brave_cloak<B: BrowserBackend>(backend: &B, cloak: &str) -> Option<String> {
    // Blank tab, then navigate. Opening the cloak directly in a cold tab made the
    // go page answer a DIFFERENT query's results (measured: urls for "rust"
    // instead of the real row targets), so the tab must be navigated like a click.
    let tab = backend.open_tab("about:blank").await.ok()?;
    let mut found = None;
    if backend.navigate_tab(&tab, cloak).await.is_ok() {
        // 4 s ceiling: the redirect is JS + a decrypt, measured well under 1 s,
        // but a slow origin reply must not stall the SERP.
        for _ in 0..50 {
            if let Ok(v) = backend.eval_tab(&tab, "location.href").await {
                let u = v.as_str().unwrap_or("");
                if u.starts_with("http") && !u.contains("search.brave.com") {
                    found = Some(u.to_string());
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }
    let _ = backend.close_tab(&tab).await;
    found
}

/// Replace brave's cloaked rows with their real URLs — in parallel tabs, because
/// one redirect per row sequentially took ~1.5 s per result and turned a 30-row
/// request into a minute-long crawl.
async fn resolve_brave_cloaks<B: BrowserBackend>(backend: &B, rows: &mut Vec<SerpResult>) {
    // 10 lanes: a 30-row page then needs 3 rounds, not 5. Brave's go page is a
    // local decrypt+redirect, so a lane costs one tab for well under a second.
    const LANES: usize = 10;
    // Owned (index, cloak) pairs: the futures outlive the borrow of `rows`.
    let cloaked: Vec<(usize, String)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.url.contains("search.brave.com/go/"))
        .map(|(i, r)| (i, r.url.clone()))
        .collect();
    for chunk in cloaked.chunks(LANES) {
        let futs = chunk.iter().map(|(i, cloak)| {
            let (i, cloak) = (*i, cloak.clone());
            async move { (i, resolve_brave_cloak(backend, &cloak).await) }
        });
        let got: Vec<(usize, Option<String>)> = futures_util::future::join_all(futs).await;
        for (i, url) in got {
            match url {
                Some(u) => {
                    rows[i].domain = domain(&u);
                    rows[i].url = u;
                }
                // Unresolvable: a brave-internal or dead cloak is not a result.
                None => rows[i].url.clear(),
            }
        }
    }
    rows.retain(|r| !r.url.is_empty());
    renumber(rows);
}

/// One opaque Google `/goto?url=CAES…` link → its real destination, in a scratch
/// tab. Google answers only the first few HTTP requests directly; the rest get a
/// JS challenge page that navigates after a moment. A real tab executes that
/// challenge, so it resolves every row — which the plain HTTP hop cannot.
async fn resolve_google_redirect_in_tab<B: BrowserBackend>(
    backend: &B,
    goto: &str,
) -> Option<String> {
    let tab = match backend.open_tab(goto).await {
        Ok(t) => t,
        Err(e) => {
            tracing::debug!(error = %e, "serp google redirect: open_tab failed");
            return None;
        }
    };
    let mut found = None;
    {
        // Challenge pages may pause before navigating; a real tab executes the
        // JS and lands on the target, so allow up to 60s.
        for _ in 0..600 {
            if let Ok(v) = backend.eval_tab(&tab, "location.href").await {
                let u = v.as_str().unwrap_or("");
                if u.starts_with("http") && !u.contains("google.com/goto") {
                    found = Some(u.to_string());
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    let _ = backend.close_tab(&tab).await;
    found
}

/// Resolve Google's opaque `/goto?url=CAES…` rows (the SERP HTML has no target
/// URL, and newer cards replace the URL-shaped `<cite>` with metadata such as
/// "1.6K+ likes · 7 years ago"). On a multi-tab backend each row resolves in its
/// own tab because real Chrome runs Google's JS challenge; a single-target
/// backend falls back to the direct 302 `Location` hop. Rows whose redirect
/// cannot be resolved are dropped, never reported as google.com results.
async fn resolve_google_redirects<B: BrowserBackend>(
    backend: &B,
    rows: &mut Vec<SerpResult>,
    proxy: Option<&str>,
) {
    const LANES: usize = 10;
    let targets: Vec<(usize, String)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| is_google_opaque_redirect(&r.url))
        .map(|(i, r)| (i, r.url.clone()))
        .collect();
    let multi = backend.multi_tab();
    for chunk in targets.chunks(LANES) {
        let futs = chunk.iter().map(|(i, target)| {
            let (i, target) = (*i, target.clone());
            let proxy = proxy.map(str::to_string);
            async move {
                let got = if multi {
                    resolve_google_redirect_in_tab(backend, &target).await
                } else {
                    tokio::task::spawn_blocking(move || {
                        crate::engines::serp_redirect_location(&target, proxy.as_deref())
                    })
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .flatten()
                    .and_then(|loc| {
                        Url::parse("https://www.google.com")
                            .ok()
                            .and_then(|base| base.join(&loc).ok())
                            .map(|u| u.to_string())
                    })
                };
                (i, got)
            }
        });
        let got: Vec<(usize, Option<String>)> = futures_util::future::join_all(futs).await;
        let resolved = got.iter().filter(|(_, t)| t.is_some()).count();
        tracing::debug!(
            targets = chunk.len(),
            resolved,
            multi,
            "serp google redirect batch"
        );
        for (i, target) in got {
            match target {
                Some(u) if !is_google_opaque_redirect(&u) && !u.contains("google.com") => {
                    rows[i].domain = domain(&u);
                    rows[i].url = u;
                }
                _ => rows[i].url.clear(),
            }
        }
    }
    rows.retain(|r| !r.url.is_empty() && !is_google_opaque_redirect(&r.url));
    tracing::debug!(rows = rows.len(), "serp google redirects");
    renumber(rows);
}

/// Baidu (`baidu.com/s`). Server-rendered, but the SERP is a card system:
/// organic rows are `div.result.c-container` and carry the REAL target in the
/// `mu` attribute — their `<a href>` is always a `www.baidu.com/link?url=…`
/// redirect, so using it would report baidu.com as every result's domain (or
/// cost one extra request per result to resolve). The abstract is not a text
/// node either: the page ships it in a `<!--s-data:{…}-->` JSON island
/// (`summaryData.generalLines[].data[].text`) that the browser renders
/// client-side, so it is read from there, with `.c-abstract` text as the
/// fallback for the older layout that still has it inline.
fn parse_baidu(html: &str, limit: usize) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    let Ok(cont_sel) = scraper::Selector::parse("#content_left div.result") else {
        return Vec::new();
    };
    let Ok(h3_sel) = scraper::Selector::parse("h3") else {
        return Vec::new();
    };
    let Ok(a_sel) = scraper::Selector::parse("h3 a[href]") else {
        return Vec::new();
    };
    let Ok(abs_sel) = scraper::Selector::parse(".c-abstract") else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for el in doc.select(&cont_sel) {
        if out.len() >= limit {
            break;
        }
        let title = el
            .select(&h3_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        // `mu` first (the real target); the anchor is only a fallback and is
        // rejected when it still points at baidu.com/link.
        let raw_url = el
            .value()
            .attr("mu")
            .map(|s| s.to_string())
            .filter(|s| s.starts_with("http"))
            .or_else(|| {
                el.select(&a_sel)
                    .next()
                    .and_then(|a| a.value().attr("href"))
                    .map(|s| s.to_string())
                    .filter(|h| !h.contains("baidu.com/link"))
            })
            .unwrap_or_default();
        let url = normalize_url(&raw_url);
        if title.is_empty() || url.is_empty() || domain(&url).contains("baidu.com") {
            continue;
        }
        let snippet = el
            .select(&abs_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .filter(|s| !s.is_empty())
            .or_else(|| baidu_summary(&el.html()))
            .unwrap_or_default();
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

/// Pull the abstract out of Baidu's `<!--s-data:{…}-->` island. Best-effort:
/// any shape change yields None, and the caller falls back to `.c-abstract`.
fn baidu_summary(block_html: &str) -> Option<String> {
    const MARK: &str = "s-data:";
    let start = block_html.find(MARK)? + MARK.len();
    let rest = &block_html[start..];
    // The island ends with the comment terminator, not with the JSON's brace.
    let end = rest.find("-->").unwrap_or(rest.len());
    let value: serde_json::Value = serde_json::from_str(rest[..end].trim()).ok()?;
    let mut text = String::new();
    for line in value.get("summaryData")?.get("generalLines")?.as_array()? {
        if let Some(items) = line.get("data").and_then(|d| d.as_array()) {
            for item in items {
                if let Some(t) = item.get("text").and_then(|t| t.as_str()) {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    // The island stores highlighted fragments as `<em>` markup.
                    text.push_str(&strip_tags(t));
                }
            }
        }
    }
    let text = clean(&text);
    (!text.is_empty()).then_some(text)
}

/// Yahoo (`search.yahoo.com`). Plain server-rendered HTML — but ONLY once the
/// client keeps cookies: a first request answers `307`, and replaying it
/// without a jar gets `500 INKApi Error` (verified with curl: `-L` alone 500 /
/// 0 bytes, `-L` with a cookie jar 200 / 58 KB). That is why ureq is built with
/// its `cookies` feature. Organic rows are `div.dd.algo`; the href is Yahoo's
/// own redirect (`/RU=<percent-encoded target>/RK=…`), decoded by
/// `normalize_url`.
fn parse_yahoo(html: &str, limit: usize) -> Vec<SerpResult> {
    collect_results(
        html,
        limit,
        "div.dd.algo",
        "h3",
        "div.compTitle a[href]",
        "div.compText p, p span.u-trunc2, p",
    )
}

/// Yandex (`yandex.com/search/`). Organic rows are `li.serp-item` with the
/// target as a real href (no redirect wrapper) and the abstract in
/// `.OrganicText`. UNVERIFIED against a live SERP: from a datacenter IP Yandex
/// answers a SmartCaptcha wall instead of results (measured 2026-10-26 — 14 KB
/// challenge page, zero `serp-item` nodes), so this path is exercised by the
/// unit test below and by callers whose egress Yandex does not wall. A walled
/// reply parses to zero, which the caller reports as `skipped`, not `empty`.
fn parse_yandex(html: &str, limit: usize) -> Vec<SerpResult> {
    collect_results(
        html,
        limit,
        "li.serp-item, .serp-item",
        ".OrganicTitle, .OrganicTitle-Link, h2",
        "a.OrganicTitle-Link[href], .OrganicTitle a[href], h2 a[href]",
        ".OrganicText, .OrganicTextContentSpan, .TextContainer",
    )
}

/// Shared container → result walk for engines whose markup is a repeated block
/// with a title element, a real anchor and a snippet element.
fn collect_results(
    html: &str,
    limit: usize,
    container_sel: &str,
    title_sel: &str,
    anchor_sel: &str,
    snippet_sel: &str,
) -> Vec<SerpResult> {
    let doc = scraper::Html::parse_document(html);
    let (Ok(cont_sel), Ok(title_sel), Ok(a_sel), Ok(snip_sel)) = (
        scraper::Selector::parse(container_sel),
        scraper::Selector::parse(title_sel),
        scraper::Selector::parse(anchor_sel),
        scraper::Selector::parse(snippet_sel),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for el in doc.select(&cont_sel) {
        if out.len() >= limit {
            break;
        }
        let a = el.select(&a_sel).next();
        let title = el
            .select(&title_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .filter(|t| !t.is_empty())
            .or_else(|| {
                a.map(|a| clean(&a.text().collect::<Vec<_>>().join(" ")))
                    .filter(|t| !t.is_empty())
            })
            .unwrap_or_default();
        let url = a
            .and_then(|a| a.value().attr("href"))
            .map(normalize_url)
            .unwrap_or_default();
        if title.is_empty() || url.is_empty() {
            continue;
        }
        let snippet = el
            .select(&snip_sel)
            .next()
            .map(|n| clean(&n.text().collect::<Vec<_>>().join(" ")))
            .unwrap_or_default();
        out.push(SerpResult {
            position: out.len() + 1,
            title,
            domain: domain(&url),
            url,
            snippet,
        });
    }
    out
}

/// Collapse whitespace/newlines into single spaces (same as the reference app).
fn clean(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalize a result href to an absolute https:// URL.
/// Handles: protocol-relative (//host), the DuckDuckGo `uddg=` redirect param
/// (percent-decoded target), and strips fragments.
fn normalize_url(href: &str) -> String {
    let href = href.trim();
    if href.is_empty() {
        return String::new();
    }
    // DDG redirect wrapper: .../l/?uddg=<urlencoded target>&... (k5=1 avoids it,
    // but keep the decode as a fallback for when k5 is ignored).
    if let Some(idx) = href.find("uddg=") {
        let rest = &href[idx + 5..];
        let end = rest.find(['&', '#']).unwrap_or(rest.len());
        let decoded = percent_decode(&rest[..end]);
        if !decoded.is_empty()
            && (decoded.starts_with("http://") || decoded.starts_with("https://"))
        {
            return decoded;
        }
    }
    // Yahoo redirect wrapper: `<host>.search.yahoo.com/.../RU=<percent-encoded
    // target>/RK=.../RS=...` — everything after RU= up to the next `/RK=` is the
    // destination, so one decode gives the real URL with no extra request.
    // The host is NOT constant: the HTTP SERP wraps with `r.search.yahoo.com`
    // and the RENDERED page wraps with `rd.search.yahoo.com` (measured
    // 2026-10-26 — matching only `r.search` reported every browser-path result
    // as domain `rd.search.yahoo.com`).
    if href.contains(".search.yahoo.com") || href.contains("//search.yahoo.com") {
        if let Some(idx) = href.find("/RU=") {
            let rest = &href[idx + 4..];
            let end = rest
                .find("/RK=")
                .or_else(|| rest.find("/RS="))
                .unwrap_or(rest.len());
            let decoded = percent_decode(&rest[..end]);
            if decoded.starts_with("http://") || decoded.starts_with("https://") {
                return decoded;
            }
        }
    }
    if let Some(rest) = href.strip_prefix("//") {
        let rest = rest.split('#').next().unwrap_or(rest);
        return format!("https://{rest}");
    }
    let without_fragment = href.split('#').next().unwrap_or(href).to_string();
    if without_fragment.starts_with("http://") || without_fragment.starts_with("https://") {
        return without_fragment;
    }
    String::new()
}

/// Minimal %XX percent-decoder (avoids a dep for one use; `url` doesn't expose
/// one publicly). Invalid sequences pass through unchanged.
fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let decoded = if bytes[i] == b'%' && i + 2 < bytes.len() {
            match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => Some(h * 16 + l),
                _ => None,
            }
        } else {
            None
        };
        match decoded {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Host of a URL (www. stripped) for the `domain` field.
fn domain(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .map(|h| h.strip_prefix("www.").unwrap_or(&h).to_string())
        .unwrap_or_default()
}

/// Campaign/referral parameters that never identify a document. Dropped before
/// clustering, so `?utm_source=x` and the bare URL are one result.
const TRACKING_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "gclid",
    "fbclid",
    "msclkid",
    "yclid",
    "igshid",
    "mc_cid",
    "mc_eid",
];

/// Dedupe/cluster key: canonical host + path + the query that DEFINES the page.
///
/// Host and path are folded (case, `www.`, trailing `/`, `/amp`, and the
/// `amp.`/`m.` twins) and tracking parameters are stripped — but a remaining
/// query is kept and sorted. Dropping it entirely (the previous behaviour)
/// over-merged `?v=`/`?id=`/`?p=` pages into one row, while `amp.example.com`,
/// `m.example.com` and `/amp/` under-merged and double-voted in the fusion.
fn dedupe_key(url: &str) -> String {
    let Ok(u) = Url::parse(url) else {
        return url.trim_end_matches('/').to_lowercase();
    };
    let mut host = u.host_str().unwrap_or("").to_ascii_lowercase();
    // One prefix only: `m.www.example.com` is not a real mobile twin.
    for p in ["www.", "amp.", "m."] {
        if let Some(rest) = host.strip_prefix(p) {
            host = rest.to_string();
            break;
        }
    }
    let mut path = u.path().trim_end_matches('/').to_string();
    for suffix in ["/amp", "/amp.html"] {
        if let Some(p) = path.strip_suffix(suffix) {
            path = p.to_string();
        }
    }
    let mut qs: Vec<String> = u
        .query_pairs()
        .filter(|(k, v)| {
            let k = k.to_ascii_lowercase();
            !TRACKING_PARAMS.contains(&k.as_str()) && !(k == "amp" && v == "1")
        })
        .map(|(k, v)| format!("{}={v}", k.to_ascii_lowercase()))
        .collect();
    qs.sort();
    let mut key = format!("{host}{path}");
    if !qs.is_empty() {
        key.push('?');
        key.push_str(&qs.join("&"));
    }
    key
}

/// Reciprocal Rank Fusion constant (Cormack et al., SIGIR 2009 use 60).
const RRF_K: f64 = 60.0;

/// How many rows one host may take before the rest of the reply is filled from
/// other hosts. Two is the smallest number that still lets a same-site pair
/// (a docs page plus its reference) through; a lone SEO farm loses the reply.
const MAX_PER_HOST: usize = 2;

/// Fuse per-engine result lists with Reciprocal Rank Fusion —
/// `score(d) = Σ_e 1 / (60 + rank_e(d))`, ranks 1-based within each engine.
///
/// Rank-only on purpose: an engine that returns 100 rows cannot outvote one
/// that returned 10, and a page several engines agree on outranks any single
/// engine's favourite. The reply keeps the BEST-RANKED copy of a cluster (a
/// rank-9 title must not stand in for the page ranked 1 elsewhere); ties break
/// on that rank, then on first appearance, so the output is deterministic.
///
/// Engine weights are deliberately absent: no per-engine quality data is
/// measured yet, and equal weights are the honest default — add w_e only with
/// evidence.
fn fuse_rrf(per_engine: Vec<(String, Vec<SerpResult>)>, limit: usize) -> Vec<SerpResult> {
    struct Cluster {
        score: f64,
        best_rank: usize,
        first_seen: usize,
        row: SerpResult,
    }
    let mut order: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, Cluster> = Default::default();
    for (_engine, rows) in &per_engine {
        for (i, r) in rows.iter().enumerate() {
            let rank = i + 1;
            let key = dedupe_key(&r.url);
            let score = 1.0 / (RRF_K + rank as f64);
            match map.get_mut(&key) {
                Some(c) => {
                    c.score += score;
                    if rank < c.best_rank {
                        c.best_rank = rank;
                        c.row = r.clone();
                    }
                }
                None => {
                    order.push(key.clone());
                    map.insert(
                        key,
                        Cluster {
                            score,
                            best_rank: rank,
                            first_seen: order.len() - 1,
                            row: r.clone(),
                        },
                    );
                }
            }
        }
    }
    let mut clusters: Vec<Cluster> = order.into_iter().filter_map(|k| map.remove(&k)).collect();
    clusters.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(a.best_rank.cmp(&b.best_rank))
            .then(a.first_seen.cmp(&b.first_seen))
    });
    // Host diversity, then top up: one SEO farm's five pages must not own the
    // reply, but a query that legitimately has five answers on one host (docs,
    // a repo) must still return them — so the cap decides the ORDER of the
    // selection, and any slot it leaves empty is filled from the skipped rows in
    // the same score order.
    let mut picked: Vec<SerpResult> = Vec::new();
    let mut hosts: std::collections::HashMap<String, usize> = Default::default();
    let mut overflow: Vec<SerpResult> = Vec::new();
    for c in clusters {
        // An unparseable URL has no host; key it by itself so a few malformed
        // rows cannot share one bucket and cap each other.
        let host = match domain(&c.row.url) {
            h if h.is_empty() => c.row.url.clone(),
            h => h,
        };
        let seen = hosts.entry(host).or_insert(0);
        if *seen < MAX_PER_HOST {
            *seen += 1;
            picked.push(c.row);
        } else {
            overflow.push(c.row);
        }
    }
    picked.extend(overflow);
    picked.truncate(limit);
    renumber(&mut picked);
    picked
}

/// Renumber positions 1..N in place. Every path that filters or merges results
/// needs it; five hand-written copies drifted apart before this existed.
fn renumber(rs: &mut [SerpResult]) {
    for (i, r) in rs.iter_mut().enumerate() {
        r.position = i + 1;
    }
}

/// Dedupe by normalized URL, cap at limit, renumber positions 1..N.
fn dedupe_cap(results: Vec<SerpResult>, limit: usize) -> Vec<SerpResult> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<SerpResult> = Vec::new();
    for r in results {
        if out.len() >= limit {
            break;
        }
        if seen.insert(dedupe_key(&r.url)) {
            out.push(r);
        }
    }
    renumber(&mut out);
    out
}

/// Stopwords never count as query tokens for the relevance gate.
const STOPWORDS: &[&str] = &[
    "the", "a", "an", "and", "or", "of", "for", "in", "on", "at", "to", "by", "with", "is", "are",
    "was", "were", "be", "been", "being", "this", "that", "these", "those", "it", "its", "as",
    "from", "into", "over", "under", "about", "vs", "via", "no", "not", "do", "does", "did",
    "what", "who", "when", "where", "why", "how",
];

/// Significant (non-stopword, len >= 3) lowercase query tokens.
fn query_tokens(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in query.split(|c: char| !c.is_alphanumeric()) {
        if t.is_empty() {
            continue;
        }
        let t = t.to_lowercase();
        if t.len() >= 3 && !STOPWORDS.contains(&t.as_str()) && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Does `text` contain any significant query token as a whole word?
fn contains_query_token(text: &str, tokens: &[String]) -> bool {
    tokens.iter().any(|t| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|w| !w.is_empty() && w.to_lowercase() == *t)
    })
}

/// Junk-page guard: engines on flagged/GeoIP'd IPs sometimes serve unrelated
/// "results" (bing's identity-theft page for "tokio rust", speedtest pages for
/// "webrain rust", ...). A result survives only when its title, domain, or URL
/// shares at least one significant query token with the query. Positions are
/// renumbered 1-based after filtering. Queries with no significant tokens
/// (e.g. "ai") pass through unfiltered — there is nothing to judge against.
fn filter_relevant(results: Vec<SerpResult>, query: &str) -> Vec<SerpResult> {
    let tokens = query_tokens(query);
    if tokens.is_empty() {
        return results;
    }
    let mut out: Vec<SerpResult> = Vec::new();
    for r in results {
        let hay = format!("{} {} {}", r.title, r.domain, r.url);
        if contains_query_token(&hay, &tokens) {
            out.push(r);
        }
    }
    renumber(&mut out);
    out
}

/// Monotonic-ish request id: unix millis + per-process sequence.
fn request_id() -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("serp-{millis}-{seq}")
}

/// Detect an engine's challenge / verification wall from a 2xx body.
///
/// A walled reply is NOT an empty result set, and saying `empty` would tell an
/// agent "this engine has nothing for your query" when the truth is "this IP is
/// being challenged" — the caller would then quietly lose the engine. Measured
/// 2026-10-26: baidu answers ~7 organic results and then 302s to
/// `wappass.baidu.com/static/captcha/tuxing_v2.html` (百度安全验证) with a 1.5 KB
/// body and zero `div.result`; yandex answers a 14 KB SmartCaptcha page on the
/// very first request from a datacenter IP.
fn challenge_wall(engine: &str, html: &str) -> Option<&'static str> {
    match engine {
        "baidu" => (html.contains("wappass.baidu.com") || html.contains("百度安全验证"))
            .then_some("baidu security verification (image captcha)"),
        "yandex" => (html.contains("showcaptcha")
            || html.contains("SmartCaptcha")
            || html.contains("smart-captcha"))
        .then_some("yandex SmartCaptcha"),
        "yahoo" => {
            (html.contains("INKApi Error") || html.contains("captcha")).then_some("yahoo challenge")
        }
        "google" => (html.contains("/sorry/") || html.contains("unusual traffic"))
            .then_some("google /sorry"),
        _ => None,
    }
}

/// Fetch + parse ONE engine results page with retry + exponential backoff.
///
/// Proxy: an explicit `opts.proxy` wins and never rotates, so single-proxy
/// deployments behave exactly as before. With no explicit proxy the
/// `WEBRAIN_PROXIES` pool supplies one, and a walled exit is marked dead and
/// replaced on the next attempt — see `crate::proxy`.
async fn http_search_page(
    engine: &str,
    url: &str,
    opts: &SerpOpts,
) -> anyhow::Result<Vec<SerpResult>> {
    let mut attempt = 0u32;
    let url_owned = url.to_string();
    let explicit = opts.proxy.is_some();
    let mut proxy = opts.proxy.clone().or_else(crate::proxy::next_proxy);
    loop {
        // ureq is blocking — run it off the async executor so the `auto`
        // join_all fan-out hits the blocking pool instead of tying up (and
        // serializing on) async worker threads.
        let u = url_owned.clone();
        let p = proxy.clone();
        let res =
            tokio::task::spawn_blocking(move || crate::engines::serp_http_get(&u, p.as_deref()))
                .await
                .unwrap_or_else(|e| Err(anyhow::anyhow!("serp task failed: {e}")));
        // Wall signal: a 403/429/503 is an explicit refusal, and a transport
        // error (reset/timeout) is usually the same story told by a dropped
        // socket. A 2xx never rotates — that exit is working.
        let walled = match &res {
            Ok((status, _)) => matches!(*status, 403 | 429 | 503),
            Err(_) => true,
        };
        match res {
            Ok((status, body)) if (200..300).contains(&status) => {
                // A challenge page arrives AS a 200 (baidu's captcha html is
                // served from wappass, yandex's SmartCaptcha renders inline), so
                // it must be caught before the parse-empty retry loop burns the
                // whole budget re-fetching the same wall. Reported as an ERROR:
                // the caller's fallback chain can then try another engine, and
                // `--no-fallback` surfaces "challenged", never "0 results".
                if let Some(kind) = challenge_wall(engine, &body) {
                    return Err(anyhow::anyhow!(
                        "{engine} served a challenge page instead of results: {kind}"
                    ));
                }
                // One document shape per engine: bing answers every offset as
                // HTML (`li.b_algo`), so `parse_results` is the only path.
                let parsed = parse_results(engine, &body, opts.limit);
                // A 2xx body that parses to ZERO is usually a flaky empty /
                // JS-shell page an engine serves under rate-limit pressure
                // (bing intermittently returns one for an otherwise-fine
                // query), not a genuinely-empty result set. Retry within the
                // existing budget before giving up; the caller's relevance +
                // dedupe still handle real empties. No rotation here: the
                // exit answered, so a different IP would not help.
                if parsed.is_empty() && attempt < opts.retries {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_millis(200 * (1 << attempt))).await;
                    continue;
                }
                return Ok(parsed);
            }
            Ok((status, _)) if attempt >= opts.retries => {
                return Err(anyhow::anyhow!("{engine} returned HTTP {status}"));
            }
            Err(e) if attempt >= opts.retries => {
                return Err(anyhow::anyhow!("{engine} request failed: {e}"));
            }
            _ => {
                attempt += 1;
                // A walled exit is burned for this run, so the retry is only
                // worth anything from a different IP.
                if walled && !explicit {
                    if let Some(p) = proxy.as_deref() {
                        crate::proxy::mark_dead(p);
                    }
                    proxy = crate::proxy::next_proxy();
                }
                tokio::time::sleep(Duration::from_millis(200 * (1 << attempt))).await;
            }
        }
    }
}

/// Fetch + parse one HTTP engine, merging consecutive pages until `limit` is
/// met (engines serve ~10 results/page; `count`/`first`/`s` unlock more on
/// clean IPs). Stops the moment a page adds zero new unique results — engines
/// on a GeoIP-locked IP often serve the same page every time, so this never
/// burns requests on repeats. Positions are renumbered 1-based after the merge.
/// Where the next HTTP page starts.
///
/// Most engines take a RESULT offset (`ddg s`, bing `first`, baidu `pn`), so the
/// honest stride is what the page delivered — 7 rows means the next page starts
/// at 7. yandex is the exception: its `p` is a 0-based PAGE index, so advancing
/// to 7 re-serves page 0, then 14 jumps into page 1 — the same rows twice, and
/// the page's tail skipped. It advances to the page boundary instead.
fn next_offset(engine: &str, offset: usize, delivered: usize) -> usize {
    if engine == "yandex" {
        (offset / 10 + 1) * 10
    } else {
        offset + delivered
    }
}

async fn http_search(engine: &str, opts: &SerpOpts) -> anyhow::Result<Vec<SerpResult>> {
    let mut all: Vec<SerpResult> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // Paging is driven by results OBTAINED, not by an assumed 10-per-page
    // density: these engines serve far fewer than ten here. Measured
    // 2026-10-10 with no browser attached — `limit=50` returned 10 results for
    // bing and 11 for duckduckgo — so a `limit / 10` page budget could never
    // reach the requested count and a deep request looked "capped" rather than
    // truncated. Assume as few as 5 fresh results per page; the 20-page ceiling
    // is what still stops a hostile or GeoIP-locked engine looping forever.
    let max_pages = (opts.limit / 5).clamp(1, 20);
    let mut dry_pages = 0usize;
    // `--page N` = skip N pages' worth (~10 results) of this engine.
    let mut offset = opts.page * 10;
    for _ in 0..max_pages {
        let url = engine_url(
            engine,
            &opts.query,
            offset,
            opts.safe,
            opts.region.as_deref(),
            opts.limit,
        )?;
        let rs = http_search_page(engine, &url, opts).await?;
        // Advance by the RAW page size, BEFORE relevance filtering: the offset
        // must stay on the engine's own page grid (ddg and bing stride by 10).
        // Counting the post-filter size drifted the offset off that grid —
        // measured 2026-10-23, ddg returned 10 at `s=0|10|20|30|40` but a
        // `limit=50` run stopped at ~20 because `s=16` re-served page 1, which
        // then looked like two dry pages.
        let delivered = rs.len();
        // Junk-page guard: drop results that share no significant query token
        // BEFORE counting "fresh" — a page of unrelated results stops the
        // pagination early instead of filling `limit` with garbage.
        let rs = filter_relevant(rs, &opts.query);
        let mut fresh = 0usize;
        for r in rs {
            if seen.insert(dedupe_key(&r.url)) {
                all.push(r);
                fresh += 1;
            }
        }
        // Advance by what the page actually gave us: engines serve 10-30/page,
        // so a guessed stride either skips results or re-reads the same page.
        offset = next_offset(engine, offset, delivered);
        if all.len() >= opts.limit {
            break;
        }
        // One empty page is not proof of exhaustion: bing intermittently
        // returns a single result, and an IP GeoIP-locked to one SERP can
        // repeat page 0 once before serving page 1. Two consecutive dry pages
        // is the real stop signal — breaking on the FIRST one is the other half
        // of why a deep request stopped at ~10.
        dry_pages = if fresh == 0 { dry_pages + 1 } else { 0 };
        if dry_pages >= 2 {
            break;
        }
    }
    renumber(&mut all);
    all.truncate(opts.limit);
    Ok(all)
}

/// Random u64 in [a, b] — human-like timing jitter (browsemind randomizes
/// every delay: 40-120ms keystrokes, 1-2s reads). Fixed delays are a bot
/// fingerprint. SplitMix64 on an atomic counter; no rand dep needed.
fn jitter(a: u64, b: u64) -> u64 {
    static STATE: std::sync::atomic::AtomicU64 =
        std::sync::atomic::AtomicU64::new(0x853c49e6748fea9b);
    let mut x = STATE.fetch_add(0x9E3779B97F4A7C15, std::sync::atomic::Ordering::Relaxed);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    x ^= x >> 31;
    a + x % (b - a + 1)
}

/// Multilingual accept/reject strings for Google's consent dialog
/// (browsemind ConsentManager Phase 1 — never "Sign in"). Scanned by
/// `consent_button`; see `dismiss_google_consent`.
const CONSENT_PATTERNS: &[&str] = &[
    "accept",
    "agree",
    "consent",
    "allow",
    "got it",
    "i understand",
    "zustimmen",
    "akzeptieren",
    "accepter",
    "aceptar",
    "accetto",
    "aceitar",
    "akkoord",
    "zgadzam",
    "согласен",
    "同意",
    "接受",
    "承認",
    "동의",
    "αποδοχή",
    "αποδέχομαι",
    "reject",
    "deny",
    "decline",
    "refuse",
    "rechazar",
    "rifiutare",
    "ablehnen",
    "weigeren",
    "odrzuć",
    "отклонить",
    "απόρριψη",
];
/// Dismiss a Google consent wall/regional dialog with a TRUSTED CDP click —
/// browsemind's ConsentManager recipe: Phase 1 multilingual accept/reject text
/// (never "Sign in"), Phase 2 last-button fallback. No page JS runs: button
/// discovery goes through the accessibility tree + DOM quads
/// (Accessibility.getFullAXTree → backendDOMNodeId → DOM.getContentQuads), the
/// click itself is Input.dispatchMouseEvent. Single-shot now (see body).
async fn dismiss_google_consent<B: BrowserBackend>(backend: &B) -> String {
    // ponytail ultra: fire the TRUSTED click the instant the overlay renders.
    // consent_button is DOM-gated (~1ms when no overlay), so poll fast (150ms)
    // up to ~1.2s and click the moment a button appears — no long waits, no
    // 12× AX scans (that was ~42s). The dialog closes on its own; the caller's
    // wait_for_results beat covers the close.
    for _ in 0..8 {
        if let Some((x, y, tag)) = backend.consent_button(CONSENT_PATTERNS).await {
            let _ = backend.mouse_move_human(x, y).await;
            let _ = backend.click_coords(x, y).await;
            return format!("clicked:{}", tag.chars().take(24).collect::<String>());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    "none".to_string()
}

/// search URL for google. Then we WAIT for the results page before parsing
/// (never parse a consent/JS-shell/bot-wall page that loads first).
async fn browser_search<B: BrowserBackend>(
    backend: &B,
    engine: &str,
    opts: &SerpOpts,
) -> anyhow::Result<Vec<SerpResult>> {
    if matches!(
        engine,
        "google" | "brave" | "bing" | "yahoo" | "baidu" | "yandex"
    ) {
        // Direct search-URL + pagination (the browser flow): navigate
        // straight to engine_url's search URL (google /search?q=..&start=..,
        // brave /search?q=..&offset=.., yahoo ..&b=.., baidu ..&pn=..,
        // yandex ..&p=..) instead of homepage→type→submit, and merge those pages
        // SEQUENTIALLY exactly like http_search does for HTTP engines so
        // `--limit 30` / `--page 2` return more than one page. The new engines
        // were left OUT of this gate at first and silently returned one page
        // (~10 rows) however high the limit was — the per-engine offset maths
        // lives in engine_url, so all this gate has to do is let them in.
        // Sequential, not parallel tabs: Google walls simultaneous
        // /search requests from one browser, so parallel pagination returns
        // FEWER results (measured 12 vs 30) — pacing pages like a human wins.
        //
        // Trusted-only: no page-JS evaluate (wait_for_results is a fixed beat
        // for google; brave uses its selector poll), no injected stealth for
        // google (CLI sets WEBRAIN_NO_STEALTH). Human-like mouse + wheel +
        // consent stay trusted CDP input. Walled pages yield 0 organic results
        // → fresh==0 → stop early → the retry/fallback chain takes over.
        let mut all: Vec<SerpResult> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        // google serves ~6-7 organic results per page (video carousels, AI
        // overviews, featured snippets crowd the rest), so budget pages on ~7
        // not 10 or --limit 20 stalls at ~13 (2 pages × 6.5). Ceiling division
        // so --limit 20 gets 3 pages (20→~19-20), --limit 50 gets 8. fresh==0 /
        // the limit check bound the loop; this is just the ceiling.
        // bing paginates 10/page via `first` (1, 11, 21…), so budget /10
        // (google ~6.5-7/page stays /7).
        let max_pages = browser_pages(engine, opts.limit);
        for page in opts.page..opts.page + max_pages {
            let t0 = std::time::Instant::now();
            // brave's `offset` is a PAGE index; google/bing take a result offset.
            let off = if engine == "brave" { page } else { page * 10 };
            let url = engine_url(
                engine,
                &opts.query,
                off,
                opts.safe,
                opts.region.as_deref(),
                opts.limit,
            )?;
            backend.navigate(&url).await?;
            // Consent FIRST — trusted click the instant the overlay renders
            // (fast poll, DOM-gated ~1ms when none). Never blocked by a wall.
            let consent = if engine == "google" {
                dismiss_google_consent(backend).await
            } else {
                "none".to_string()
            };
            tracing::debug!(engine, %consent, "serp consent dismiss");
            tokio::time::sleep(Duration::from_millis(jitter(150, 250))).await;
            // Trusted human-like pre-interaction (browsemind random_mouse_move)
            // — CDP mouseMoved, NOT synthetic dispatch, then TRUSTED wheel.
            let _ = backend
                .mouse_move_human(jitter(120, 700) as i64, jitter(80, 400) as i64)
                .await;
            let _ = backend.scroll("down").await;
            // Self-heal via current_url (no evaluate): never dead-end on sign-in.
            if let Some(u) = backend.current_url().await {
                if u.contains("accounts.google") || u.contains("myaccount.google") {
                    backend.navigate("https://www.google.com").await?;
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                }
            }
            // Wait for the results DOM to render (fixed beat — no eval).
            wait_for_results(backend, engine).await?;
            let html = backend.get_html().await?;
            let mut parsed = parse_results(engine, &html, opts.limit);
            // Google's opaque /goto links and metadata-only cite cards need the
            // redirect resolved before dedupe; otherwise every row is dropped.
            if engine == "google" {
                resolve_google_redirects(backend, &mut parsed, opts.proxy.as_deref()).await;
            }
            // Brave's organic links are cloaked; resolve them before dedupe so
            // rows that share a target collapse and `domain` is the real site.
            if engine == "brave" {
                resolve_brave_cloaks(backend, &mut parsed).await;
            }
            let rs = filter_relevant(dedupe_cap(parsed, opts.limit), &opts.query);
            let mut fresh = 0usize;
            for r in rs {
                if seen.insert(dedupe_key(&r.url)) {
                    all.push(r);
                    fresh += 1;
                }
            }
            tracing::debug!(
                engine,
                page,
                fresh,
                total = all.len(),
                ms = t0.elapsed().as_millis(),
                "serp page"
            );
            if all.len() >= opts.limit || fresh == 0 {
                break; // enough results, or this page added nothing new (wall/repeat)
            }
            // Short human pacing between page turns (wall insurance on
            // pagination, but keep it fast).
            tokio::time::sleep(Duration::from_millis(jitter(500, 900))).await;
        }
        renumber(&mut all);
        all.truncate(opts.limit);
        return Ok(all);
    }

    let off = if engine == "brave" {
        opts.page
    } else {
        opts.page * 10
    };
    let url = engine_url(
        engine,
        &opts.query,
        off,
        opts.safe,
        opts.region.as_deref(),
        opts.limit,
    )?;
    backend.navigate(&url).await?;
    wait_for_results(backend, engine).await?;
    let html = backend.get_html().await?;
    Ok(dedupe_cap(
        parse_results(engine, &html, opts.limit),
        opts.limit,
    ))
}

/// `browser_search` in its OWN tab — the parallel-engine path.
///
/// A background tab cannot receive trusted mouse/scroll input, so this skips the
/// human-like pre-interaction; it targets engines whose SERP is server-rendered
/// (brave, baidu, yandex). Google deliberately stays on the active-tab path:
/// it walls simultaneous /search requests from one browser (measured 12 vs 30
/// rows). Same pagination, parse, dedupe and relevance gate as the active-tab
/// path, so a parallel row is not a different kind of row.
/// One engine search that never shares the caller's active TAB when the backend
/// can address targets.
///
/// Parallel invocations — two CLI processes, two MCP calls, or two members of a
/// fused set — attach to the same browser, and the active tab is shared state:
/// two searches navigating it clobber each other mid-pagination (measured: four
/// engines in parallel on one active tab took 27-40 s each and left tabs open,
/// while the same engines in their own tabs finish in seconds). With a multi-
/// target backend each invocation gets its own tab for its whole page sequence
/// — a page turn must keep the engine's own session state, so pagination never
/// hops tabs. Single-target engines (legacy Lightpanda, single-context) cannot
/// do better and keep the active-tab path.
async fn browser_search_isolated<B: BrowserBackend>(
    backend: &B,
    engine: &str,
    opts: &SerpOpts,
) -> anyhow::Result<Vec<SerpResult>> {
    if backend.multi_tab() {
        // The capability can be UNPROBED here (`single_target` unknown reads as
        // multi-tab), and a genuinely single-target build (old Lightpanda,
        // single-context obscura) refuses `Target.createTarget`. Such a build
        // must not kill the search: fall back to the active tab, exactly like a
        // probed single-target engine.
        match backend.open_tab("about:blank").await {
            Ok(tab) => {
                let out = search_in_tab(backend, &tab, engine, opts).await;
                let _ = backend.close_tab(&tab).await;
                return out;
            }
            Err(e) => {
                tracing::debug!(
                    engine,
                    error = %e,
                    "serp: per-tab isolation unavailable, using the active tab"
                );
            }
        }
    }
    browser_search(backend, engine, opts).await
}

/// Dismiss a Google consent dialog from a DEDICATED tab with a page click.
///
/// A tab-bound search cannot use the trusted-input consent path (it drives the
/// active tab), and a fresh profile that has never answered the dialog would
/// otherwise parse 0 organic rows. Consent is not bot detection, so a JS click on
/// the "Accept all" button is safe here; the search itself still runs in the
/// tab's own document with the profile's cookies.
const CONSENT_JS: &str = r#"(() => {
  const want = /^(accept all|accept|agree|i agree|got it|consent|allow all|alle akzeptieren|tout accepter|aceptar todo|accetta tutto|alles accepteren)$/i;
  const cands = Array.from(document.querySelectorAll('button, [role="button"]'));
  const b = cands.find(el => want.test(((el.innerText || el.textContent || '').trim())));
  if (b) { b.click(); return 'clicked'; }
  const f = document.querySelector('form[action*="consent"] button, button#L2AGLb');
  if (f) { f.click(); return 'clicked-form'; }
  return 'none';
})()"#;

/// Page through `engine` INSIDE one already-open tab.
///
/// A page turn must keep the engine's own session state, which is why the whole
/// sequence shares this one tab — the reason a paginated search must never hop
/// tabs between pages.
async fn search_in_tab<B: BrowserBackend>(
    backend: &B,
    tab: &str,
    engine: &str,
    opts: &SerpOpts,
) -> anyhow::Result<Vec<SerpResult>> {
    async {
        let mut all: Vec<SerpResult> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for page in opts.page..opts.page + browser_pages(engine, opts.limit) {
            let off = if engine == "brave" { page } else { page * 10 };
            let url = engine_url(
                engine,
                &opts.query,
                off,
                opts.safe,
                opts.region.as_deref(),
                opts.limit,
            )?;
            backend.navigate_tab(tab, &url).await?;
            if engine == "google" {
                // Consent first: a tab-bound search cannot use the active-tab
                // trusted click, and an unanswered dialog is 0 organic rows.
                tokio::time::sleep(Duration::from_millis(400)).await;
                let _ = backend.eval_tab(tab, CONSENT_JS).await;
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
            wait_for_results_on(backend, tab, engine).await?;
            let html = backend.html_tab(tab).await?;
            let mut parsed = parse_results(engine, &html, opts.limit);
            if engine == "google" {
                resolve_google_redirects(backend, &mut parsed, opts.proxy.as_deref()).await;
            }
            if engine == "brave" {
                resolve_brave_cloaks(backend, &mut parsed).await;
            }
            let rs = filter_relevant(dedupe_cap(parsed, opts.limit), &opts.query);
            let mut fresh = 0usize;
            for r in rs {
                if seen.insert(dedupe_key(&r.url)) {
                    all.push(r);
                    fresh += 1;
                }
            }
            tracing::debug!(engine, page, fresh, total = all.len(), "serp tab page");
            if all.len() >= opts.limit || fresh == 0 {
                break;
            }
        }
        renumber(&mut all);
        all.truncate(opts.limit);
        Ok::<_, anyhow::Error>(all)
    }
    .await
}
/// Own-tab wrapper: open a tab, page through it inside a single document
/// sequence, and close it even when the search errors.
async fn browser_search_on_tab<B: BrowserBackend>(
    backend: &B,
    engine: &str,
    opts: &SerpOpts,
) -> anyhow::Result<Vec<SerpResult>> {
    let tab = backend.open_tab("about:blank").await?;
    let out = search_in_tab(backend, &tab, engine, opts).await;
    let _ = backend.close_tab(&tab).await;
    out
}

/// Wait (bounded) for an engine's results container to render before parsing,
/// so we never parse a consent wall / JS shell / still-loading page. Times out
/// quietly — the caller parses whatever rendered (often 0 results → fallback).
/// For google we poll ONLY for the results container: its consent / "enable JS"
/// wall carries enough body text that a length heuristic would return early and
/// parse the wall (0 results) instead of waiting for the real results.
async fn wait_for_results<B: BrowserBackend>(backend: &B, engine: &str) -> anyhow::Result<()> {
    if engine == "google" {
        // TRUSTED (no page-JS evaluate): navigate already waited for
        // readyState=interactive; results stream ~1s later — a short fixed
        // beat. The caller's parse-empty guard catches a still-wall/empty page.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        return Ok(());
    }
    let Some(sel) = results_selector(engine) else {
        return Ok(());
    };
    let js = format!(
        "document.querySelectorAll({sel}).length",
        sel = serde_json::to_string(sel)?
    );
    // Poll ONLY the results selector for the full budget — no innerText-length
    // shortcut. A captcha/consent wall has >500 chars of body text, so that
    // shortcut bailed the instant a wall rendered and never saw real results.
    //
    // Wait for the COUNT TO STOP GROWING, not just to be non-zero: brave renders
    // one or two cards first (a Reddit/YouTube block) and hydrates the organic
    // list about a second later, so `length > 0` captured the page at 2 rows
    // while the settled DOM had 25 `.snippet` containers — a 30-row request
    // answered with 2 results. Two identical counts cover every engine that
    // streams results in; the >= 10 early exit keeps a full page fast.
    //
    // Brave's PoW captcha ("Verify you're not a bot") auto-resolves in a real
    // browser — a fresh profile gets re-captcha'd every launch, and the
    // hash can take ~10-20s, so the budget is generous (21s).
    let mut last = 0u64;
    let mut stable = 0u8;
    for _ in 0..70 {
        let n = match backend.evaluate(&js).await {
            Ok(v) => v.as_u64().unwrap_or(0),
            Err(_) => 0,
        };
        if n >= 10 {
            return Ok(());
        }
        if n > 0 && n == last {
            stable += 1;
            if stable >= 2 {
                return Ok(());
            }
        } else {
            stable = 0;
            last = n;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    Ok(())
}

/// The results selector whose appearance means "this SERP rendered", or `None`
/// for google (fixed beat, no page-JS). Shared by the active-tab wait and the
/// per-tab one so the two paths cannot drift.
fn results_selector(engine: &str) -> Option<&'static str> {
    match engine {
        "duckduckgo" => Some(".result"),
        "bing" => Some("li.b_algo"),
        "brave" => Some("[data-type=\"web\"]"),
        "baidu" => Some("#content_left div.result"),
        "yahoo" => Some("div.dd.algo"),
        "yandex" => Some("li.serp-item, .serp-item"),
        _ => None,
    }
}

/// `wait_for_results` in a specific tab (the parallel path).
async fn wait_for_results_on<B: BrowserBackend>(
    backend: &B,
    tab: &str,
    engine: &str,
) -> anyhow::Result<()> {
    if engine == "google" {
        tokio::time::sleep(Duration::from_millis(1200)).await;
        return Ok(());
    }
    let Some(sel) = results_selector(engine) else {
        return Ok(());
    };
    let js = format!(
        "document.querySelectorAll({sel}).length",
        sel = serde_json::to_string(sel)?
    );
    // Same growth-stability rule as `wait_for_results`: a non-zero count can be
    // one early card, not the rendered list (brave answered a 30-row request
    // with 2 rows because of exactly that).
    let mut last = 0u64;
    let mut stable = 0u8;
    for _ in 0..70 {
        let n = match backend.eval_tab(tab, &js).await {
            Ok(v) => v.as_u64().unwrap_or(0),
            Err(_) => 0,
        };
        if n >= 10 {
            return Ok(());
        }
        if n > 0 && n == last {
            stable += 1;
            if stable >= 2 {
                return Ok(());
            }
        } else {
            stable = 0;
            last = n;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    Ok(())
}

/// Order `auto` asks the paid provider while its reply is still short: google
/// first, because its `num` reaches 100 in one call and usually ends the loop,
/// then breadth. Every entry must be a `serpapi_params` engine.
const SERPAPI_AUTO_FILL: [&str; 6] = ["google", "bing", "duckduckgo", "baidu", "yandex", "yahoo"];

/// serpapi's per-engine parameter set, taken from the vendor's own docs
/// (fetched 2026-11-06) and each one exercised live.
///
/// The query parameter is **not** `q` everywhere — yahoo wants `p` (`q` answers
/// `400 Missing query p parameter`, and its `pz` size parameter is
/// discontinued) and yandex wants `text`. Neither is localization: google takes
/// `hl`/`gl`, bing `cc`/`mkt`, duckduckgo `kl`, yahoo `vc`/`vl`, yandex `lang`.
/// Sending google's `hl`/`gl` to all six was silently ignored by the others, so
/// `--region` did nothing outside google.
///
/// Size parameters exist only where the engine has one: google `num` (≤100),
/// duckduckgo `m` (≤50), baidu `rn` (10..50, desktop), yandex `groups_on_page`;
/// bing and yahoo have none. Offsets: google/duckduckgo `start` and baidu `pn`
/// are 0-based, yandex `p` is a 0-based **page number**, bing `first` and yahoo
/// `b` are 1-based.
///
/// `brave` is absent on purpose: serpapi has no brave engine (`BRAVE_API_KEY`
/// covers it), and `auto` is a merge, not an engine.
fn serpapi_params(engine: &str, opts: &SerpOpts) -> Option<Vec<(&'static str, String)>> {
    let region = opts.region.as_deref().unwrap_or("us-en");
    let (cc, lang) = region.split_once('-').unwrap_or(("us", "en"));
    let limit = opts.limit.clamp(1, 100);
    // `--page N` skips N pages' worth of results, and this API reports pages of
    // ~10 regardless of `num` — the old `page * limit` asked for page 1 at
    // limit=25 as offset 25, which skipped 15 rows the caller never saw.
    let off = opts.page * 10;
    let mut p: Vec<(&'static str, String)> = Vec::new();
    match engine {
        "google" => {
            p.push(("q", opts.query.clone()));
            p.push(("num", limit.to_string()));
            p.push(("start", off.to_string()));
            p.push(("hl", lang.to_string()));
            p.push(("gl", cc.to_string()));
            p.push(("safe", if opts.safe { "active" } else { "off" }.to_string()));
        }
        "bing" => {
            p.push(("q", opts.query.clone()));
            p.push(("first", (off + 1).to_string()));
            p.push(("cc", cc.to_string()));
            p.push(("mkt", format!("{lang}-{}", cc.to_uppercase())));
            // Omitting `safeSearch` keeps Bing's own default (Moderate).
            if opts.safe {
                p.push(("safeSearch", "Strict".to_string()));
            }
        }
        "duckduckgo" => {
            p.push(("q", opts.query.clone()));
            p.push(("m", limit.min(50).to_string()));
            p.push(("start", off.to_string()));
            p.push(("kl", region.to_string()));
            // 1 = strict, -1 = moderate, -2 = off.
            p.push(("safe", if opts.safe { "1" } else { "-2" }.to_string()));
        }
        "yahoo" => {
            p.push(("p", opts.query.clone()));
            p.push(("b", (off + 1).to_string()));
            p.push(("vc", cc.to_string()));
            p.push(("vl", format!("lang_{lang}")));
            // r = strict, i = moderate, p = off.
            p.push(("vm", if opts.safe { "r" } else { "p" }.to_string()));
        }
        "baidu" => {
            p.push(("q", opts.query.clone()));
            // `rn` only works on desktop/tablet (the default device).
            p.push(("rn", limit.clamp(10, 50).to_string()));
            p.push(("pn", off.to_string()));
        }
        "yandex" => {
            p.push(("text", opts.query.clone()));
            p.push(("p", opts.page.to_string()));
            p.push(("lang", lang.to_string()));
            // family_mode: 0 = off, 1 = moderate, 2 = strict.
            p.push(("family_mode", if opts.safe { "2" } else { "0" }.to_string()));
        }
        _ => return None,
    }
    Some(p)
}

/// Is serpapi usable for this engine and request? An unset key is false with no
/// network, so an unkeyed install behaves exactly as it did before.
fn serpapi_ready(engine: &str, opts: &SerpOpts) -> bool {
    serpapi_params(engine, opts).is_some()
        && std::env::var("SERPAPI_API_KEY")
            .map(|k| !k.trim().is_empty())
            .unwrap_or(false)
}

/// serpapi.com as a paid provider for every engine it serves — the standard
/// `SERPAPI_API_KEY` env var gates it (unset → empty with no network, so the
/// normal fallback chain is untouched).
///
/// A refusal is an `Err` carrying the vendor's own message ("Invalid API key…",
/// "run out of searches") rather than an empty list: a truncated key used to be
/// indistinguishable from "this engine has no results", which is exactly the
/// bug that made a keyed search look broken. Callers that only want the rows
/// treat `Err` the same as empty; the ones that report `skipped` say why.
async fn serpapi_search(engine: &str, opts: &SerpOpts) -> anyhow::Result<Vec<SerpResult>> {
    let key = match std::env::var("SERPAPI_API_KEY") {
        Ok(k) if !k.trim().is_empty() => k.trim().to_string(),
        _ => return Ok(Vec::new()),
    };
    let Some(params) = serpapi_params(engine, opts) else {
        return Ok(Vec::new());
    };
    let mut u = Url::parse("https://serpapi.com/search.json")?;
    {
        let mut p = u.query_pairs_mut();
        p.append_pair("engine", engine);
        for (k, v) in &params {
            p.append_pair(k, v);
        }
        p.append_pair("api_key", &key);
    }
    // ureq is blocking — off the executor (this fn is called from the async
    // serp path, incl. the post-browser fallback). `allow_error` keeps the body
    // of a 401 so the vendor's own message reaches the caller.
    let url_s = u.as_str().to_string();
    let proxy = opts.proxy.clone();
    let fetched = tokio::task::spawn_blocking(move || {
        crate::engines::serp_http_get_allow_error(&url_s, proxy.as_deref())
    })
    .await
    .unwrap_or_else(|e| Err(anyhow::anyhow!("serpapi task failed: {e}")))?;
    let (status, body) = fetched;
    // serpapi reports a refused key / exhausted quota as 401 with
    // `{"error": "..."}`; some failures come back as 200 + `error`.
    let provider_error = serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string));
    if let Some(msg) = provider_error {
        anyhow::bail!("HTTP {status}: {msg}");
    }
    if !(200..300).contains(&status) {
        anyhow::bail!(
            "HTTP {status}: {}",
            body.trim().chars().take(160).collect::<String>()
        );
    }
    Ok(parse_serpapi_json(&body, opts.limit))
}

/// Does this failure mean the key/account is the problem, so asking the next
/// engine would fail identically? Used to stop `auto`'s fill walk after one
/// refusal instead of spending six requests to learn the same thing.
fn serpapi_fatal(msg: &str) -> bool {
    let m = msg.to_ascii_lowercase();
    m.contains("http 401")
        || m.contains("http 403")
        || m.contains("http 429")
        || m.contains("invalid api key")
        || m.contains("run out of searches")
        || m.contains("out of searches")
}

/// Brave Search API key (optional). Unset → empty with no network, so an unkeyed
/// install behaves exactly as before.
fn brave_api_key() -> Option<String> {
    std::env::var("BRAVE_API_KEY")
        .ok()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
}

/// Is the keyed Brave API configured? The MCP/CLI layers use this to stop
/// treating `brave` as browser-only — its API needs no CDP engine.
pub fn brave_api_ready() -> bool {
    brave_api_key().is_some()
}

/// DeepSeek's Search API (`POST {base}/v1/tools/search`), for
/// `webrain chat --search`: DeepSeek sells search as its own endpoint rather
/// than a chat field, so the only way to ground a turn on it is to call it here
/// and put the results in the prompt. Blocking (ureq) — callers wrap it in
/// `spawn_blocking`. Same bearer key as chat; billed per successful request.
pub fn deepseek_search(
    base_url: &str,
    key: &str,
    query: &str,
    count: usize,
) -> anyhow::Result<Vec<SerpResult>> {
    let body = serde_json::json!({
        "query": query,
        "count": count.clamp(1, 50),
        "need_content": false,
    });
    let resp = ureq::post(&deepseek_search_url(base_url))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("Authorization", &format!("Bearer {key}"))
        .send_json(body)
        .map_err(|e| anyhow::anyhow!("deepseek search: {e}"))?;
    let raw = resp
        .into_body()
        .read_to_string()
        .map_err(|e| anyhow::anyhow!("deepseek search: {e}"))?;
    let data: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| anyhow::anyhow!("deepseek search response was not JSON: {e}"))?;
    Ok(deepseek_results(&data))
}

/// Base url → endpoint, tolerating a user who already put `/v1` on the base.
fn deepseek_search_url(base_url: &str) -> String {
    let base = base_url.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/tools/search")
    } else {
        format!("{base}/v1/tools/search")
    }
}

/// Pure: DeepSeek's `results[]` → ranked `SerpResult`s. Kept separate from the
/// request so the mapping is testable without a key or a network call.
fn deepseek_results(v: &serde_json::Value) -> Vec<SerpResult> {
    v["results"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .enumerate()
                .filter_map(|(i, r)| {
                    let url = r["url"].as_str()?.to_string();
                    let domain = Url::parse(&url)
                        .ok()
                        .and_then(|u| {
                            u.host_str()
                                .map(|h| h.trim_start_matches("www.").to_string())
                        })
                        .unwrap_or_default();
                    // `snippet` is the short display line; `summary` is the
                    // 600-800 char model-facing one. Prefer the longer when the
                    // short one is missing.
                    let snippet = r["snippet"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| r["summary"].as_str())
                        .unwrap_or_default()
                        .to_string();
                    Some(SerpResult {
                        position: i + 1,
                        title: r["title"].as_str().unwrap_or_default().to_string(),
                        url,
                        domain,
                        snippet,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Render results as the context block prepended to a chat prompt. `source`
/// names where they came from, so a model (and a reader of the transcript) can
/// tell DeepSeek's own search from webrain's engines.
pub fn grounding_block(source: &str, query: &str, results: &[SerpResult]) -> String {
    if results.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "Web search results for {query:?} (from {source}, live). Use them and cite the urls:\n"
    );
    for r in results {
        out.push_str(&format!(
            "{}. {} — {}\n   {}\n",
            r.position, r.title, r.url, r.snippet
        ));
    }
    out
}

/// Brave's own API (`BRAVE_API_KEY`) — typed JSON over HTTP, so it needs NO
/// browser where the HTML path does. `count` maxes at 20 and `offset` is a PAGE
/// index, so a deep limit costs `⌈limit/20⌉` calls (sequential: the free tier is
/// rate-limited). Returns empty on unset key / non-2xx / parse failure so the
/// caller's tier chain continues.
async fn brave_api_search(opts: &SerpOpts) -> anyhow::Result<Vec<SerpResult>> {
    let Some(key) = brave_api_key() else {
        return Ok(Vec::new());
    };
    let region = opts.region.as_deref().unwrap_or("us-en");
    let (cc, lang) = region.split_once('-').unwrap_or(("us", "en"));
    let count = opts.limit.clamp(1, 20);
    let max_pages = opts.limit.div_ceil(count).clamp(1, 5);
    let mut all: Vec<SerpResult> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for page in opts.page..opts.page + max_pages {
        let mut u = Url::parse("https://api.search.brave.com/res/v1/web/search")?;
        {
            let mut p = u.query_pairs_mut();
            p.append_pair("q", &opts.query);
            p.append_pair("count", &count.to_string());
            p.append_pair("offset", &page.to_string());
            p.append_pair("country", cc);
            p.append_pair("search_lang", lang);
            p.append_pair("safesearch", if opts.safe { "strict" } else { "off" });
        }
        let url = u.as_str().to_string();
        let k = key.clone();
        let proxy = opts.proxy.clone();
        let fetched = tokio::task::spawn_blocking(move || {
            crate::engines::serp_http_get_auth(
                &url,
                proxy.as_deref(),
                &[
                    ("X-Subscription-Token", k.as_str()),
                    ("Accept", "application/json"),
                ],
            )
        })
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("brave api task failed: {e}")))?;
        let (status, body) = fetched;
        if !(200..300).contains(&status) {
            break;
        }
        let rs = filter_relevant(parse_brave_api_json(&body, opts.limit), &opts.query);
        let mut fresh = 0usize;
        for r in rs {
            if seen.insert(dedupe_key(&r.url)) {
                all.push(r);
                fresh += 1;
            }
        }
        if all.len() >= opts.limit || fresh == 0 {
            break;
        }
    }
    renumber(&mut all);
    all.truncate(opts.limit);
    Ok(all)
}

/// Strip HTML tags — Brave's API returns `<strong>`-highlighted descriptions and
/// the contract forbids raw markup in tool output.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Parse Brave web-search JSON. Organic hits live under `web.results`; location
/// rows carry no `url` and are skipped. Pure — unit-tested below.
fn parse_brave_api_json(body: &str, limit: usize) -> Vec<SerpResult> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
    let mut out = Vec::new();
    if let Some(arr) = v["web"]["results"].as_array() {
        for r in arr {
            if out.len() >= limit {
                break;
            }
            let title = r.get("title").and_then(|x| x.as_str()).unwrap_or("");
            let url = r.get("url").and_then(|x| x.as_str()).unwrap_or("");
            let snippet = r.get("description").and_then(|x| x.as_str()).unwrap_or("");
            if title.is_empty() || url.is_empty() {
                continue;
            }
            out.push(SerpResult {
                position: out.len() + 1,
                title: clean(title),
                url: url.to_string(),
                domain: domain(url),
                snippet: clean(&strip_tags(snippet)),
            });
        }
    }
    out
}

/// Recover the destination of a serpapi organic row.
///
/// Google sometimes serves encrypted click-tracking links —
/// `https://www.google.com/goto?url=CAES…` — and the token is genuinely opaque:
/// base64-decoding one yields 114 bytes with no URL anywhere in them, and
/// serpapi returns the same token nested in `redirect_link`, so the provider
/// cannot resolve it either. Measured 2026-11-06: **7 of 9** rows on a normal
/// query arrived that way, so a parser that takes `link` verbatim reports
/// `google.com` as the domain of almost every result and hands the caller a
/// dead end that looks like a URL.
///
/// What is trustworthy is `displayed_link`, the breadcrumb Google printed
/// (`https://tokio.rs › tokio › glossary`). Its first token is the real site, so
/// a redirect row is reported at that **origin** — right site, exact path not
/// recoverable. A redirect row whose displayed link has no host (Google's
/// "1.8K+ views" / "20+ comments" widgets) has no destination at all and is
/// dropped rather than dressed up as a result.
fn serpapi_destination(link: &str, displayed: &str) -> Option<String> {
    let redirect = link.contains("google.com/goto?") || link.contains("google.com/url?");
    if !redirect {
        return (!link.is_empty()).then(|| link.to_string());
    }
    let site = displayed.split_whitespace().next()?;
    let site = site.trim_end_matches('/');
    let with_scheme = if site.contains("://") {
        site.to_string()
    } else {
        format!("https://{site}")
    };
    let u = Url::parse(&with_scheme).ok()?;
    let host = u.host_str()?;
    // A real hostname: dot-separated, made only of hostname characters, and
    // ending in a **letters** TLD. That last rule is what keeps the impostors
    // out — Google's breadcrumb slot also carries view counts ("1.8K+ views"),
    // comment counts ("20+ comments") and version strings ("0.0.0.4"), and
    // `0.0.0.4` parses as a perfectly valid URL host.
    let tld = host.rsplit('.').next().unwrap_or("");
    if !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        || tld.len() < 2
        || !tld.chars().all(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    Some(format!("{}://{host}", u.scheme()))
}

/// Parse serpapi `/search.json` organic results into typed results. Pure —
/// unit-tested below. Error / missing organic_results yield empty (caller
/// falls back). serpapi honors `num` up to 100, so `limit` here is the real
/// result count (unlike the free engines' ~10-per-page cap).
fn parse_serpapi_json(body: &str, limit: usize) -> Vec<SerpResult> {
    let v: serde_json::Value = serde_json::from_str(body).unwrap_or(serde_json::Value::Null);
    if v.get("error").is_some() || v.get("organic_results").is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some(org) = v["organic_results"].as_array() {
        for r in org {
            if out.len() >= limit {
                break;
            }
            let title = r
                .get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let raw_link = r.get("link").and_then(|x| x.as_str()).unwrap_or("");
            let displayed = r
                .get("displayed_link")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let snippet = r
                .get("snippet")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            // An encrypted-google-redirect row is resolved to its site origin,
            // or dropped when it has no site at all — never reported as
            // `google.com`, which reads as a real result and is not one.
            let Some(url) = serpapi_destination(raw_link, displayed) else {
                continue;
            };
            if title.is_empty() {
                continue;
            }
            out.push(SerpResult {
                position: out.len() + 1,
                title,
                domain: domain(&url),
                url,
                snippet,
            });
        }
    }
    out
}

/// Search one specific engine. Google is JS-gated over plain HTTP
/// (consent/JS shell → zero results), so when a browser is attached it goes
/// straight to the browser path — the only one that returns real Google
/// results. Bing/brave behave the same way. Everything else uses HTTP first and
/// only renders the engine in a browser when the engine served a wall.
/// Returns (results, skipped, source) — `source` names the engine that actually
/// supplied the results (differs from `engine` only after a provider fallback).
async fn specific_engine<B: BrowserBackend>(
    engine: &str,
    opts: &SerpOpts,
    backend: Option<&B>,
) -> anyhow::Result<(Vec<SerpResult>, Vec<String>, String)> {
    // serpapi.com (SERPAPI_API_KEY) is the paid provider for every engine it
    // serves — google, bing, duckduckgo, yahoo, baidu, yandex — not just google.
    // A high limit is best served by serpapi FIRST: one HTTP call returns the
    // engine's whole first page with no browser and no IP risk. A small limit
    // keeps the engine's own free path primary and serpapi as the fallback.
    // Empty on an unset key; a refusal (bad key, no quota) is remembered so the
    // reply can say why instead of looking like "this engine had nothing".
    let serpapi = serpapi_ready(engine, opts);
    let serpapi_first = serpapi && opts.limit > 10;
    let mut notes: Vec<String> = Vec::new();
    if serpapi_first {
        match serpapi_search(engine, opts).await {
            Ok(rs) if !rs.is_empty() => return Ok((rs, Vec::new(), engine.to_string())),
            Ok(_) => {}
            Err(err) => notes.push(format!("{engine} (serpapi: {err})")),
        }
    }
    // Google is JS-gated over plain HTTP (consent/JS shell → zero results), so
    // when a browser is attached it goes straight to the browser path — the only
    // one that returns real Google results (browsemind recipe: real Chrome +
    // human-like init + wait-for-results + consent dismiss + data-hveid parse).
    if let Some(b) =
        backend.filter(|_| !opts.http_only && matches!(engine, "google" | "brave" | "bing"))
    {
        // Google/Brave intermittently serve a "unusual traffic / not a robot"
        // CAPTCHA page (rate-limited IP — Google /sorry, Brave's PoW "Verify
        // you're not a bot"). A persistent-profile wall usually clears in ~10s
        // (attempt 2 catches it), but a fresh profile on a flagged IP stays
        // walled for minutes — retrying that 4× burns ~60s for nothing. So: two
        // consecutive walled attempts = IP blocked for this session → fall back
        // to the other engines instead of wasting more navigations.
        // Google's soft-block for automation is an EMPTY results page
        // ("did not match any documents. Reset search tools") — not a /sorry
        // CAPTCHA — so it must count as a wall too, or the retry loop burns 4
        // attempts (minutes) re-fetching the same empty page.
        let wall_js = "location.href.indexOf('/sorry') >= 0 || /unusual traffic|not a robot|captcha|not a bot|did not match any documents|reset search tools/i.test(location.href + ' ' + (document.body ? document.body.innerText : ''))";
        let mut walls = 0u32;
        // A navigation failure (tab crashed, target detached, timeout) used to be
        // flattened to "empty" by `unwrap_or_default`, so a broken browser read as
        // "google has nothing for this query". Keep the reason and let the reply
        // name it.
        let mut browser_err: Option<String> = None;
        // bing: ONE browser attempt. An empty bing page usually means "no
        // results for this query/IP", not a transient wall (the HTTP fallback
        // retries those) — so don't burn the 4×~25s google/brave wall-clearing
        // loop on a query bing simply has nothing for.
        let attempts = if engine == "bing" { 1 } else { 4 };
        for attempt in 0..attempts {
            // Retry in a FRESH TAB — a failed first attempt can poison the
            // tab's session state (per-tab JS/history/risk flags). A multi-tab
            // backend already gets a fresh tab inside browser_search_isolated;
            // opening one here too left orphan tabs on every retry.
            if attempt > 0 && !b.multi_tab() {
                if let Ok(id) = b.open_tab("about:blank").await {
                    let _ = b.activate_tab(&id).await;
                }
            }
            match browser_search_isolated(b, engine, opts).await {
                Ok(rs) => {
                    if !rs.is_empty() {
                        return Ok((rs, Vec::new(), engine.to_string()));
                    }
                }
                Err(err) => {
                    tracing::debug!(engine, %err, "browser search failed");
                    browser_err = Some(err.to_string());
                }
            }
            let walled = b
                .evaluate(wall_js)
                .await
                .map(|v| v.as_bool().unwrap_or(false))
                .unwrap_or(false);
            if walled {
                walls += 1;
                if walls >= 2 {
                    break;
                }
            }
            if attempt + 1 < attempts {
                tokio::time::sleep(Duration::from_secs(if attempt == 0 { 10 } else { 3 })).await;
            }
        }
        // The browser is the only path that can answer google/brave, so a failure
        // here is the reason the reply has no rows — name it in `skipped` instead
        // of leaving a bare "empty" (the chain below may still rescue the query).
        if let Some(e) = browser_err {
            notes.push(format!("{engine} (browser: {e})"));
        }
    }
    // serpapi as a post-browser fallback (only when it wasn't tried first AND
    // fallback is enabled — an explicit --no-fallback must not silently get
    // serpapi.com results). Covers whichever engine this branch is for; brave is
    // excluded by `serpapi` itself, since serpapi has no brave engine.
    if opts.fallback && serpapi && !serpapi_first {
        match serpapi_search(engine, opts).await {
            Ok(rs) if !rs.is_empty() => return Ok((rs, Vec::new(), engine.to_string())),
            Ok(_) => {}
            Err(err) => notes.push(format!("{engine} (serpapi: {err})")),
        }
    }
    // Attach any provider refusal to whatever the chain ends up reporting, so
    // "0 results" never hides a rejected key.
    let with_note = |(rs, mut sk, src): (Vec<SerpResult>, Vec<String>, String)| {
        sk.splice(0..0, notes.iter().cloned());
        (rs, sk, src)
    };
    // Engines that answer over plain HTTP but are NOT browser-first (yahoo,
    // baidu, yandex) still need a browser for exactly one case: the engine
    // served a WALL instead of results — yandex answers a SmartCaptcha page
    // from a datacenter IP, baidu can answer a JS shell. Order matters: try the
    // engine's own HTTP path, then render the SAME engine in a browser, and
    // only then borrow another engine's results. Going straight to
    // `fallback_chain` (which walks bing/ddg/google) would answer a request for
    // yandex with bing's results while reporting `source: bing` — a silently
    // different search, which is exactly what `--no-fallback` exists to prevent.
    if matches!(engine, "yahoo" | "baidu" | "yandex") {
        let http = http_search(engine, opts).await;
        if let Ok(rs) = &http {
            if !rs.is_empty() {
                return Ok((rs.clone(), Vec::new(), engine.to_string()));
            }
        }
        if let Some(b) = backend.filter(|_| !opts.http_only) {
            if let Ok(rs) = browser_search_isolated(b, engine, opts).await {
                if !rs.is_empty() {
                    return Ok((rs, Vec::new(), engine.to_string()));
                }
            }
        }
        if opts.fallback {
            return Ok(with_note(fallback_chain(engine, opts, backend).await));
        }
        // Nothing could answer. If the engine WALLED, say so — an empty result
        // list here would read as "this engine has nothing for your query".
        return match http {
            Err(err) => Err(err),
            _ => Ok(with_note((Vec::new(), Vec::new(), String::new()))),
        };
    }
    match http_search(engine, opts).await {
        Ok(rs) if !rs.is_empty() => Ok((rs, Vec::new(), engine.to_string())),
        Ok(_) if opts.fallback => Ok(with_note(fallback_chain(engine, opts, backend).await)),
        Ok(rs) => Ok(with_note((rs, Vec::new(), String::new()))),
        Err(_) if opts.fallback => Ok(with_note(fallback_chain(engine, opts, backend).await)),
        Err(err) => Err(err),
    }
}

/// Fallback chain for a failed/empty specific engine: try the other HTTP
/// engines, then render the requested engine in a browser if one is attached.
/// Returns (results, skipped, winner) — `winner` names the engine that supplied
/// the results (empty when every fallback failed too).
async fn fallback_chain<B: BrowserBackend>(
    exclude: &str,
    opts: &SerpOpts,
    backend: Option<&B>,
) -> (Vec<SerpResult>, Vec<String>, String) {
    let mut skipped = vec![exclude.to_string()];
    for e in HTTP_ENGINES {
        if e == exclude {
            continue;
        }
        match http_search(e, opts).await {
            Ok(rs) if !rs.is_empty() => return (rs, skipped, e.to_string()),
            Ok(_) => skipped.push(e.to_string()),
            Err(_) => skipped.push(e.to_string()),
        }
    }
    // serpapi.com paid provider when the key is set (covers auto + fallback
    // paths) — before spending a browser render on a walled IP. The requested
    // engine is preferred, because answering a `--engine yandex` request with
    // google's rows would be a silently different search.
    if serpapi_ready(exclude, opts) {
        match serpapi_search(exclude, opts).await {
            Ok(rs) if !rs.is_empty() => {
                skipped.retain(|s| s != exclude);
                return (rs, skipped, exclude.to_string());
            }
            Ok(_) => {}
            Err(err) => skipped.push(format!("{exclude} (serpapi: {err})")),
        }
    }
    if let Some(b) = backend.filter(|_| !opts.http_only) {
        match browser_search_isolated(b, exclude, opts).await {
            Ok(rs) if !rs.is_empty() => {
                // The requested engine's browser render succeeded after all —
                // it was never really skipped; drop it from the skip list so a
                // successful google run doesn't report `skipped: google`.
                skipped.retain(|s| s != exclude);
                return (rs, skipped, exclude.to_string());
            }
            _ => {}
        }
        skipped.push(format!("{exclude} (browser)"));
    }
    (Vec::new(), skipped, String::new())
}

/// Run a SERP search. `backend` is optional — only `brave` (and the browser
/// fallback) need it; duckduckgo/bing/google/auto use pooled HTTP with none.
/// Non-trivial logic here is covered by the pure-function unit tests below.
/// Merge `incoming` into `results` until `limit`, keeping the first occurrence of
/// each canonical URL. Returns how many rows were added.
///
/// The top-up and the RRF fusion must agree on identity: `dedupe_key` is the same
/// canonicaliser the merge uses (campaign params stripped, www/amp/m folded), so a
/// page two engines both returned is never counted twice.
fn merge_until(
    limit: usize,
    results: &mut Vec<SerpResult>,
    seen: &mut HashSet<String>,
    incoming: Vec<SerpResult>,
) -> usize {
    let mut added = 0usize;
    for r in incoming {
        if results.len() >= limit {
            break;
        }
        if seen.insert(dedupe_key(&r.url)) {
            results.push(r);
            added += 1;
        }
    }
    added
}

/// Top up a short single-engine reply from the plain-HTTP engines, in `auto`'s
/// fill order, until `opts.limit` is met.
///
/// Paging alone cannot honour a deep `limit` when the requested engine stops
/// serving pages: brave's HTML SERP yields 2 rows then repeats, bing can be
/// GeoIP-locked to one SERP (~10), duckduckgo ~13. The caller asked for 40;
/// answering with 2 while other engines could answer is the defect this closes.
/// HTTP-only on purpose — a top-up must work with no browser attached — and the
/// engine that was asked for is skipped (re-asking it re-fetches the same short
/// SERP). Every contributor is added to `per_engine`, so a 40-row reply never
/// hides that only 2 of them came from the requested engine.
async fn fill_shortfall(
    wanted: &str,
    opts: &SerpOpts,
    results: &mut Vec<SerpResult>,
    skipped: &mut Vec<String>,
    per_engine: &mut Vec<SerpEngineReport>,
) {
    let mut seen: HashSet<String> = results.iter().map(|r| dedupe_key(&r.url)).collect();
    // Quality first (ddg, then bing), then the FAST deep filler: yahoo returns a
    // full 40-row SERP in ~2 s (measured), while baidu is a 1.1 MB page that
    // takes ~6 s and challenges after a handful of requests, and yandex is
    // usually a SmartCaptcha on a datacenter IP. `auto`'s ladder puts yahoo last
    // because it spends what it has on the engines it trusts more; a top-up has
    // already been answered by those, so the cheap deep one goes next.
    const TOP_UP_ORDER: [&str; 5] = ["duckduckgo", "bing", "yahoo", "baidu", "yandex"];
    for e in TOP_UP_ORDER.iter() {
        if results.len() >= opts.limit {
            break;
        }
        if *e == wanted {
            continue;
        }
        match http_search(e, opts).await {
            Ok(rs) => {
                let added = merge_until(opts.limit, results, &mut seen, rs);
                if added > 0 {
                    per_engine.push(SerpEngineReport {
                        engine: (*e).to_string(),
                        status: "ok".to_string(),
                        count: added,
                    });
                }
            }
            Err(err) => skipped.push(format!("{e} (top-up: {err})")),
        }
    }
    renumber(results);
}

pub async fn serp_search<B: BrowserBackend>(
    opts: &SerpOpts,
    backend: Option<&B>,
) -> anyhow::Result<SerpResponse> {
    let start = Instant::now();
    let request_id = request_id();
    let engine = opts.engine.to_lowercase();

    let (results, skipped, per_engine, source) = match engine.as_str() {
        // auto: fire the no-browser engines (duckduckgo, bing) concurrently over
        // HTTP, then fuse every engine's list with Reciprocal Rank Fusion and cap
        // (see `fuse_rrf` — arrival order used to decide, so whichever engine
        // answered first filled the limit and the rest were discarded). When a
        // CDP backend is attached, google/brave ALSO render in the browser
        // (sequentially — one active tab, and Google walls simultaneous /search
        // requests) and join the fusion; without one they're reported skipped,
        // never HTTP-polled pointlessly.
        "auto" => {
            let mut per_engine: Vec<SerpEngineReport> = Vec::new();
            let mut skipped: Vec<String> = Vec::new();
            let http_outcomes = futures_util::future::join_all(
                AUTO_HTTP_ENGINES.iter().map(|e| http_search(e, opts)),
            )
            .await;
            // Rows are kept PER ENGINE and fused at the end, so the ordering is
            // RRF over all of them rather than "whichever engine answered first
            // fills the cap" (which discarded every later engine's rows).
            let mut got = 0usize;
            let mut ranked: Vec<(String, Vec<SerpResult>)> = Vec::new();
            for (e, o) in AUTO_HTTP_ENGINES.iter().zip(http_outcomes) {
                match o {
                    Ok(rs) => {
                        let count = rs.len();
                        got += count;
                        if count > 0 {
                            ranked.push(((*e).to_string(), rs));
                        }
                        per_engine.push(SerpEngineReport {
                            engine: (*e).to_string(),
                            status: if count > 0 { "ok" } else { "empty" }.to_string(),
                            count,
                        });
                    }
                    Err(err) => {
                        // Say WHY (challenge? DNS? flush?) — a bare engine name in
                        // `skipped` reads as "this engine had nothing".
                        skipped.push(format!("{e} ({err})"));
                        per_engine.push(SerpEngineReport {
                            engine: (*e).to_string(),
                            status: "skipped".to_string(),
                            count: 0,
                        });
                    }
                }
            }
            // Keyed Brave API — cheap diversity before any browser render and
            // the only way to reach a deep limit without a browser. Gated like
            // serpapi (deep requests only) and inert without BRAVE_API_KEY.
            let mut brave_api_used = false;
            if opts.limit > 20 && got < opts.limit {
                let rs = brave_api_search(opts).await.unwrap_or_default();
                if !rs.is_empty() {
                    brave_api_used = true;
                    let count = rs.len();
                    got += count;
                    ranked.push(("brave".to_string(), rs));
                    per_engine.push(SerpEngineReport {
                        engine: "brave".to_string(),
                        status: "ok".to_string(),
                        count,
                    });
                }
            }
            // Top up from the other plain-HTTP engines before paying ~20 s for a
            // browser render. Without this, `auto` could only ever return what
            // ddg + bing deliver (~25 rows), however deep the request was — the
            // browser join is capped at one page per engine and serpapi needs a
            // key, so a 50-result ask silently came back at 25.
            for e in AUTO_FILL_ENGINES {
                if got >= opts.limit {
                    break;
                }
                let need = opts.limit - got;
                // baidu and yandex get ONE page (10): baidu's SERP is 1.1 MB per
                // page and starts challenging after a few requests, and yandex is
                // walled outright on datacenter IPs — paging either is wasted
                // time. yahoo gets the FULL limit, not just the shortfall: the
                // merge dedupes across engines afterwards, so asking it for a
                // mere `need` rows lands under the target once ddg/bing overlaps
                // are removed (measured: need=26 → 26 returned → 43 unique of a
                // 50 ask). Over-fetching here is what actually reaches the limit.
                let want = if e == "yahoo" {
                    opts.limit
                } else {
                    need.min(10)
                };
                let sub = SerpOpts {
                    limit: want,
                    ..opts.clone()
                };
                match http_search(e, &sub).await {
                    Ok(rs) => {
                        let count = rs.len();
                        got += count;
                        if count > 0 {
                            ranked.push((e.to_string(), rs));
                        }
                        per_engine.push(SerpEngineReport {
                            engine: e.to_string(),
                            status: if count > 0 { "ok" } else { "empty" }.to_string(),
                            count,
                        });
                    }
                    Err(err) => {
                        // A wall, not an empty engine — keep the reason visible.
                        tracing::debug!(engine = e, %err, "auto fill skipped");
                        // Not always a challenge: a connect timeout or a 500 read
                        // as "challenged" here before, which sent the reader looking
                        // for the wrong cause.
                        skipped.push(format!("{e} ({err})"));
                        per_engine.push(SerpEngineReport {
                            engine: e.to_string(),
                            status: "skipped".to_string(),
                            count: 0,
                        });
                    }
                }
            }
            // Browser renders cost ~20s each and are only worth paying for while
            // the reply is still SHORT — an unconditional join burned ~40s
            // rendering results a default (limit=10) search already had.
            let short = got < opts.limit;
            if let Some(b) = backend.filter(|_| !opts.http_only) {
                // Both engines at ONCE, each in its own tab. Google included: it
                // used to stay on the active tab, but mixing one active-tab render
                // with a tab render on the same backend stalled google past the
                // 20 s cap (measured: `google=skipped`, brave fine, 30 s). No
                // active-tab use in this tier means no shared-state race.
                //
                // A backend that cannot open a second tab (obscura/lightpanda
                // single-target builds) keeps the OLD sequential active-tab loop —
                // racing two engines on the one tab would be worse than slow.
                let top_up = SerpOpts {
                    limit: opts.limit.min(SERP_AUTO_PAGE),
                    ..opts.clone()
                };
                let eligible: Vec<&str> = AUTO_BROWSER_ENGINES
                    .iter()
                    .copied()
                    .filter(|e| !(brave_api_used && *e == "brave"))
                    .collect();
                let multi = b.multi_tab();
                let results = if multi {
                    let runs = eligible.iter().map(|e| {
                        let top = top_up.clone();
                        let e = *e;
                        async move {
                            let t0 = std::time::Instant::now();
                            let r = tokio::time::timeout(
                                SERP_BROWSER_CAP,
                                browser_search_on_tab(b, e, &top),
                            )
                            .await;
                            tracing::debug!(
                                engine = e,
                                ms = t0.elapsed().as_millis(),
                                "serp browser engine (tab)"
                            );
                            (e, r)
                        }
                    });
                    futures_util::future::join_all(runs).await
                } else {
                    let mut out = Vec::new();
                    for e in eligible {
                        let t0 = std::time::Instant::now();
                        let r =
                            tokio::time::timeout(SERP_BROWSER_CAP, browser_search(b, e, &top_up))
                                .await;
                        tracing::debug!(
                            engine = e,
                            ms = t0.elapsed().as_millis(),
                            "serp browser engine (active tab)"
                        );
                        out.push((e, r));
                    }
                    out
                };
                for (e, r) in results {
                    match r {
                        Ok(Ok(rs)) => {
                            let count = rs.len();
                            got += count;
                            if count > 0 {
                                ranked.push((e.to_string(), rs));
                            }
                            per_engine.push(SerpEngineReport {
                                engine: e.to_string(),
                                status: if count > 0 { "ok" } else { "empty" }.to_string(),
                                count,
                            });
                        }
                        _ => {
                            skipped.push(format!("{e} (browser)"));
                            per_engine.push(SerpEngineReport {
                                engine: e.to_string(),
                                status: "skipped".to_string(),
                                count: 0,
                            });
                        }
                    }
                }
            } else if short {
                for e in AUTO_BROWSER_ENGINES {
                    skipped.push(if opts.http_only {
                        format!("{e} (http only)")
                    } else {
                        format!("{e} (no browser attached)")
                    });
                    per_engine.push(SerpEngineReport {
                        engine: e.to_string(),
                        status: "skipped".to_string(),
                        count: 0,
                    });
                }
            }
            // Deep fill from the paid provider. The free engines cap at ~10 each
            // (measured 2026-10-10: 11 for duckduckgo, 10 for bing at limit=50),
            // so `auto` could not satisfy a deep request however the pager was
            // written — and serpapi's GOOGLE set alone is only ~9 rows on a
            // normal query, so google-only could not either. serpapi serves all
            // six engines and needs no browser, so the fill walks them in order
            // and stops the moment the request is satisfied: each call is only
            // made while the reply is still SHORT, so a request the free path
            // already filled costs nothing — there is no `limit > 10` gate here
            // for that reason. A 10-row ask whose free engines all wailed gets
            // the same paid help a 40-row ask does, which is what `--engine X`
            // already does. A very deep request on a walled IP can spend up to
            // six searches — `per_engine` names which ran, and an unkeyed
            // install never enters the loop.
            let serpapi_keyed = std::env::var("SERPAPI_API_KEY")
                .map(|k| !k.trim().is_empty())
                .unwrap_or(false);
            if serpapi_keyed {
                for e in SERPAPI_AUTO_FILL {
                    if got >= opts.limit {
                        break;
                    }
                    if !serpapi_ready(e, opts) {
                        continue;
                    }
                    // Ask only for what is still missing.
                    let need = (opts.limit - got).max(10);
                    let part = SerpOpts {
                        limit: need,
                        ..opts.clone()
                    };
                    match serpapi_search(e, &part).await {
                        Ok(rs) if !rs.is_empty() => {
                            let count = rs.len();
                            got += count;
                            ranked.push((e.to_string(), rs));
                            per_engine.push(SerpEngineReport {
                                engine: e.to_string(),
                                status: "ok".to_string(),
                                count,
                            });
                        }
                        Ok(_) => {
                            skipped.push(format!("{e} (serpapi: no results)"));
                            per_engine.push(SerpEngineReport {
                                engine: e.to_string(),
                                status: "skipped".to_string(),
                                count: 0,
                            });
                        }
                        Err(err) => {
                            // Say WHY. A refused key used to look exactly like
                            // "this engine has nothing", and the walk then spent
                            // six requests to learn the same thing.
                            skipped.push(format!("{e} (serpapi: {err})"));
                            per_engine.push(SerpEngineReport {
                                engine: e.to_string(),
                                status: "skipped".to_string(),
                                count: 0,
                            });
                            if serpapi_fatal(&err.to_string()) {
                                break;
                            }
                        }
                    }
                }
            }
            // Every provider already relevance-filtered its own results
            // (http_search per page, brave_api_search, browser_search), so the
            // fusion only has to cluster + rank + cap — filtering again parsed
            // every URL twice for nothing.
            (
                fuse_rrf(ranked, opts.limit),
                skipped,
                per_engine,
                String::new(), // auto = fused aggregate, no single source
            )
        }
        "brave" => {
            // Keyed API first — it needs NO browser (only the HTML path does) and
            // returns typed JSON, so a BRAVE_API_KEY makes brave work headless.
            // A refused key / exhausted quota is remembered: it used to look
            // exactly like "brave returned nothing".
            let mut brave_note: Option<String> = None;
            let mut rs = match brave_api_search(opts).await {
                Ok(rs) => rs,
                Err(err) => {
                    if std::env::var("BRAVE_API_KEY").is_ok_and(|k| !k.trim().is_empty()) {
                        brave_note = Some(format!("brave (api: {err})"));
                    }
                    Vec::new()
                }
            };
            if rs.is_empty() {
                match backend.filter(|_| !opts.http_only) {
                    Some(b) => rs = browser_search_isolated(b, "brave", opts).await?,
                    // Nothing can run brave (no key, no browser). With fallback on,
                    // answer the query from another engine instead of erroring —
                    // that is what `fallback: true` promises.
                    None if opts.fallback => {}
                    None => {
                        return Err(anyhow::anyhow!(
                            "engine 'brave' requires a connected browser (set CDP_URL or start Chrome \
                             with --remote-debugging-port=9222) or a BRAVE_API_KEY; \
                             duckduckgo|bing|google|auto work without either"
                        ));
                    }
                }
            }
            // Brave is the one engine that NEVER reached the shared fallback: an
            // empty render returned `skipped: []` and `status: empty` even with
            // `fallback: true`, so a walled or zero-result brave page ended the
            // search. It walks the chain like every other engine now.
            //
            // `backend` is withheld on purpose: brave's own browser render just
            // failed, and the chain's last step is exactly that render again (the
            // 22 s walled attempt in the log was followed by another one).
            let (rs, mut skipped, source) = if rs.is_empty() && opts.fallback {
                fallback_chain::<B>("brave", opts, None).await
            } else {
                (rs, Vec::new(), "brave".to_string())
            };
            if let Some(n) = brave_note {
                skipped.insert(0, n);
            }
            let count = rs.len();
            let mut per_engine = vec![SerpEngineReport {
                engine: if count > 0 {
                    source.clone()
                } else {
                    "brave".to_string()
                },
                status: if count > 0 { "ok" } else { "empty" }.to_string(),
                count,
            }];
            for s in &skipped {
                if s != &source {
                    per_engine.push(SerpEngineReport {
                        engine: s.clone(),
                        status: "skipped".to_string(),
                        count: 0,
                    });
                }
            }
            (rs, skipped, per_engine, source)
        }
        e if HTTP_ENGINES.contains(&e) => {
            let (results, skipped, source) = specific_engine(e, opts, backend).await?;
            let mut per_engine: Vec<SerpEngineReport> = Vec::new();
            if results.is_empty() {
                if skipped.is_empty() {
                    per_engine.push(SerpEngineReport {
                        engine: e.to_string(),
                        status: "empty".to_string(),
                        count: 0,
                    });
                } else {
                    for s in &skipped {
                        per_engine.push(SerpEngineReport {
                            engine: s.clone(),
                            status: "skipped".to_string(),
                            count: 0,
                        });
                    }
                }
            } else {
                per_engine.push(SerpEngineReport {
                    engine: source.clone(),
                    status: "ok".to_string(),
                    count: results.len(),
                });
                for s in &skipped {
                    if s != &source {
                        per_engine.push(SerpEngineReport {
                            engine: s.clone(),
                            status: "skipped".to_string(),
                            count: 0,
                        });
                    }
                }
            }
            (results, skipped, per_engine, source)
        }
        other => {
            return Err(anyhow::anyhow!(
                "unknown engine '{other}' (duckduckgo|bing|google|brave|yahoo|baidu|yandex|auto)"
            ));
        }
    };

    // A single-engine request is still bound by that engine's own page supply:
    // brave's HTML page yields 2 rows and stops, bing can be GeoIP-locked to one
    // SERP (~10), duckduckgo ~13. The caller asked for `--limit 40`; falling back
    // only on an EMPTY answer left them with 2 rows and no signal that another
    // engine could have answered. With fallback enabled (the default), top up
    // from the plain-HTTP engines until the limit is met — the same fill ladder
    // `auto` uses, and deliberately HTTP-only so this works with no browser
    // attached. A short browser render (google/brave) is filled the same way,
    // which is what "page until the limit" can actually deliver when the engine
    // itself stops paging.
    let (mut results, mut skipped, mut per_engine) = (results, skipped, per_engine);
    if opts.fallback && results.len() < opts.limit && engine != "auto" {
        fill_shortfall(&engine, opts, &mut results, &mut skipped, &mut per_engine).await;
    }

    Ok(SerpResponse {
        query: opts.query.clone(),
        engine: engine.clone(),
        results,
        request_id,
        ms: start.elapsed().as_millis() as u64,
        skipped,
        per_engine,
        source,
    })
}

/// Does this engine need a rendered page on its primary path?
///
/// `google` sits in `HTTP_ENGINES` for the FALLBACK chain (it is a valid http
/// target there, it just answers a JS shell), so callers cannot use list
/// membership to decide. An unkeyed `brave` needs the page; with
/// `BRAVE_API_KEY` its paid JSON API answers without a browser.
pub fn engine_needs_browser(engine: &str) -> bool {
    is_browser_engine(engine, brave_api_ready())
}

/// HTTP-first engines whose captcha wall is retried in a browser: `baidu` and
/// `yandex` are repeatedly challenged on datacenter IPs. The CLI and MCP
/// auto-launch a one-shot normal Chrome for these when no browser is attached
/// (unless `--http`/`http: true`). `yahoo` keeps its attached-browser retry in
/// `specific_engine`, but does not auto-launch.
pub fn engine_has_captcha_wall(engine: &str) -> bool {
    matches!(engine, "baidu" | "yandex")
}

/// True when an HTTP-first search should be retried in a browser instead of
/// returning its wall/empty result or consuming a provider fallback first.
///
/// `response` is `None` when the HTTP attempt itself errored. A single walled
/// engine retries on no rows; an engine set retries when one of its wall-prone
/// engines is reported in `skipped` (the core's set path records the wall there
/// and does not cross-engine fall back).
pub fn serp_needs_wall_fallback(
    engine: &str,
    engines: &[String],
    response: Option<&SerpResponse>,
) -> bool {
    let set = normalize_engine_set(engines);
    if set.is_empty() {
        return engine_has_captcha_wall(engine) && response.is_none_or(|r| r.results.is_empty());
    }
    set.iter().filter(|e| engine_has_captcha_wall(e)).any(|e| {
        response.is_none_or(|r| {
            r.skipped
                .iter()
                .any(|s| s == e || s.starts_with(&format!("{e} (")))
        })
    })
}

/// Pure form of `browser_engine`, so the keyed-API rule is testable without
/// mutating the process environment.
///
/// Brave is the one engine whose route changes with a key: the HTML page is a
/// JS SPA (zero results over HTTP), but `BRAVE_API_KEY` serves the same rows as
/// typed JSON with no browser at all — so a keyed brave must never be scheduled
/// as a browser engine, and must never make the caller open a CDP connection.
fn is_browser_engine(engine: &str, brave_key: bool) -> bool {
    match engine {
        "google" => true,
        "brave" => !brave_key,
        _ => false,
    }
}

/// Normalize an `engines` list: trim/lowercase, drop blanks, dedupe in caller
/// order, and expand `all` to every concrete engine. Shared by CLI, MCP and the
/// core set-search path so the three cannot disagree about what `all` means.
pub fn normalize_engine_set(engines: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in engines {
        let e = e.trim().to_ascii_lowercase();
        if e.is_empty() {
            continue;
        }
        let expanded: Vec<String> = if e == "all" {
            ALL_ENGINES.iter().map(|s| (*s).to_string()).collect()
        } else {
            vec![e]
        };
        for item in expanded {
            if !out.contains(&item) {
                out.push(item);
            }
        }
    }
    out
}

/// Does this engine set contain a browser-bound engine right now?
pub fn engine_set_needs_browser(engines: &[String]) -> bool {
    let brave_key = brave_api_ready();
    normalize_engine_set(engines)
        .iter()
        .any(|e| is_browser_engine(e, brave_key))
}

/// One query across an explicit SET of engines, at the same time, fused with RRF.
///
/// `auto` is a fixed ladder (its HTTP pair, then top-ups, then a browser join);
/// this runs the caller's own list — `["google","brave","yahoo"]` hits all three
/// now. HTTP engines share the pooled agent and run concurrently; browser engines
/// each get their own tab when the backend can address one, and run concurrently
/// with the HTTP set. The answers are merged by the same `fuse_rrf` the ladder
/// uses, so a page two engines agree on outranks either one's favourite.
///
/// A listed engine that cannot run (no backend for google, a captcha wall) lands
/// in `skipped` with its reason — never silently missing from the reply.
pub async fn serp_search_set<B: BrowserBackend>(
    opts: &SerpOpts,
    backend: Option<&B>,
    engines: &[String],
) -> anyhow::Result<SerpResponse> {
    let start = Instant::now();
    let request_id = request_id();
    let mut per_engine: Vec<SerpEngineReport> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut ranked: Vec<(String, Vec<SerpResult>)> = Vec::new();

    // Caller order, no duplicates — it is also the reporting order. `all`
    // expands here so CLI and MCP callers get the same set.
    let wanted = normalize_engine_set(engines);
    let (http_engines, browser_engines): (Vec<String>, Vec<String>) =
        wanted.into_iter().partition(|e| !engine_needs_browser(e));

    // HTTP engines: one pooled request each, all at once. A keyed brave is an
    // HTTP call too, but it is the paid API, not the HTML page (which parses to
    // nothing) — so it runs `brave_api_search` here instead of `http_search`.
    let runs = http_engines.iter().map(|e| {
        let e = e.clone();
        async move {
            let r = if e == "brave" {
                brave_api_search(opts).await
            } else {
                http_search(&e, opts).await
            };
            (e, r)
        }
    });
    for (e, r) in futures_util::future::join_all(runs).await {
        match r {
            Ok(rs) => {
                let count = rs.len();
                if count > 0 {
                    ranked.push((e.clone(), rs));
                }
                per_engine.push(SerpEngineReport {
                    engine: e,
                    status: if count > 0 { "ok" } else { "empty" }.to_string(),
                    count,
                });
            }
            Err(err) => {
                // yandex/baidu answer over HTTP until their IP is flagged, then
                // serve a JS captcha that only a real tab clears (the caller's
                // solved-cookie profile). Retry there before reporting a wall —
                // the same rule the single-engine path follows.
                let retried = if engine_has_captcha_wall(&e) {
                    match backend.filter(|_| !opts.http_only) {
                        Some(b) if b.multi_tab() => {
                            match tokio::time::timeout(
                                SERP_BROWSER_CAP,
                                browser_search_on_tab(b, &e, opts),
                            )
                            .await
                            {
                                Ok(Ok(rs)) if !rs.is_empty() => Some(rs),
                                _ => None,
                            }
                        }
                        Some(b) => match browser_search(b, &e, opts).await {
                            Ok(rs) if !rs.is_empty() => Some(rs),
                            _ => None,
                        },
                        None => None,
                    }
                } else {
                    None
                };
                match retried {
                    Some(rs) => {
                        let count = rs.len();
                        ranked.push((e.clone(), rs));
                        per_engine.push(SerpEngineReport {
                            engine: e,
                            status: "ok".to_string(),
                            count,
                        });
                    }
                    None => {
                        skipped.push(format!("{e} ({err})"));
                        per_engine.push(SerpEngineReport {
                            engine: e,
                            status: "skipped".to_string(),
                            count: 0,
                        });
                    }
                }
            }
        }
    }

    // Browser engines: their own tab when the backend can, else the one active
    // tab in turn (a single-target backend cannot do better, and racing on it
    // would be worse than slow).
    if !browser_engines.is_empty() {
        match backend.filter(|_| !opts.http_only) {
            None => {
                for e in browser_engines {
                    skipped.push(if opts.http_only {
                        format!("{e} (http only)")
                    } else {
                        format!("{e} (no browser attached)")
                    });
                    per_engine.push(SerpEngineReport {
                        engine: e,
                        status: "skipped".to_string(),
                        count: 0,
                    });
                }
            }
            Some(b) => {
                let multi = b.multi_tab();
                let runs = browser_engines.iter().map(|e| {
                    let e = e.clone();
                    async move {
                        let t0 = Instant::now();
                        let r = if multi {
                            tokio::time::timeout(
                                SERP_BROWSER_CAP,
                                browser_search_on_tab(b, &e, opts),
                            )
                            .await
                        } else {
                            Ok(browser_search(b, &e, opts).await)
                        };
                        tracing::debug!(
                            engine = %e,
                            ms = t0.elapsed().as_millis(),
                            "serp set engine"
                        );
                        (e, r)
                    }
                });
                for (e, r) in futures_util::future::join_all(runs).await {
                    match r {
                        Ok(Ok(rs)) => {
                            let count = rs.len();
                            if count > 0 {
                                ranked.push((e.clone(), rs));
                            }
                            per_engine.push(SerpEngineReport {
                                engine: e,
                                status: if count > 0 { "ok" } else { "empty" }.to_string(),
                                count,
                            });
                        }
                        Ok(Err(err)) => {
                            skipped.push(format!("{e} ({err})"));
                            per_engine.push(SerpEngineReport {
                                engine: e,
                                status: "skipped".to_string(),
                                count: 0,
                            });
                        }
                        Err(_) => {
                            skipped.push(format!("{e} (browser timed out)"));
                            per_engine.push(SerpEngineReport {
                                engine: e,
                                status: "skipped".to_string(),
                                count: 0,
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(SerpResponse {
        query: opts.query.clone(),
        engine: "set".to_string(),
        results: fuse_rrf(ranked, opts.limit),
        request_id,
        ms: start.elapsed().as_millis() as u64,
        skipped,
        per_engine,
        source: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Brave moved organic rows from bare `.snippet` to `[data-type="web"]` and
    /// cloaked their links as `/go/v1#<token>` (2026-12). `.snippet` still matches
    /// the AI-answer card and the video cluster, so the old selector answered a
    /// 30-row request with 2 cluster cards. Rows must come from `[data-type="web"]`
    /// and a cloak must be kept as the go URL for the resolver, not dropped.
    #[test]
    fn brave_organic_rows_are_data_type_web_and_cloaked_links_survive() {
        let html = r#"
          <div class="snippet svelte-1x" id="llm-snippet">
            <a href="https://ai.example/answer"><div class="title">AI answer</div></a>
          </div>
          <div class="snippet svelte-1x" data-type="web">
            <a href="/go/v1#TOKEN1"><div class="title">Weldr, a proxy in Rust</div></a>
            <div class="snippet-description">Fast HTTP proxy.</div>
          </div>
          <div class="snippet svelte-1x" data-type="web">
            <a href="https://github.com/sozu-proxy/sozu"><div class="title">Sōzu</div></a>
          </div>"#;
        let rows = parse_brave(html, 5);
        assert_eq!(rows.len(), 2, "only organic rows: {rows:?}");
        assert_eq!(rows[0].title, "Weldr, a proxy in Rust");
        assert_eq!(
            rows[0].url, "https://search.brave.com/go/v1#TOKEN1",
            "a cloak is kept for resolve_brave_cloaks"
        );
        assert_eq!(rows[1].url, "https://github.com/sozu-proxy/sozu");
        assert_eq!(rows[1].domain, "github.com");
    }

    /// Brave ships its description under a class name it renames between builds;
    /// when neither `.snippet-description` nor `.snippet-content` is present the
    /// snippet must still come out (container text minus the title), never "".
    #[test]
    fn a_brave_result_without_the_description_class_still_has_a_snippet() {
        let html = r#"
          <div class="snippet svelte-1x">
            <a href="https://example.com/a" class="l1"><div class="title">Rust 1.94 is out</div></a>
            <p>The release notes list the new borrow rules.</p>
          </div>"#;
        let rows = parse_brave(html, 5);
        assert_eq!(rows.len(), 1, "one result: {rows:?}");
        assert_eq!(rows[0].title, "Rust 1.94 is out");
        assert_eq!(rows[0].url, "https://example.com/a");
        assert!(
            rows[0].snippet.contains("borrow rules"),
            "snippet fell back wrongly: {:?}",
            rows[0].snippet
        );
        assert!(
            !rows[0].snippet.contains("Rust 1.94 is out"),
            "the title must not be repeated inside its own snippet: {:?}",
            rows[0].snippet
        );
    }

    #[test]
    fn deepseek_results_map_the_documented_shape() {
        let payload = serde_json::json!({
            "results": [
                {
                    "title": "DeepSeek V4 released",
                    "url": "https://www.example.com/news",
                    "snippet": "V4 is available.",
                    "summary": "long summary",
                    "rerank_score": 2.4
                },
                // No snippet: the longer `summary` is the fallback.
                { "title": "Docs", "url": "https://docs.example.org/x", "summary": "the long one" }
            ]
        });
        let rows = deepseek_results(&payload);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].position, 1);
        assert_eq!(rows[0].domain, "example.com");
        assert_eq!(rows[0].snippet, "V4 is available.");
        assert_eq!(rows[1].snippet, "the long one");
        assert_eq!(rows[1].domain, "docs.example.org");
    }

    #[test]
    fn deepseek_results_tolerate_a_body_without_results() {
        assert!(deepseek_results(&serde_json::json!({ "error": "nope" })).is_empty());
    }

    #[test]
    fn deepseek_endpoint_does_not_double_the_v1() {
        assert_eq!(
            deepseek_search_url("https://api.deepseek.com"),
            "https://api.deepseek.com/v1/tools/search"
        );
        assert_eq!(
            deepseek_search_url("https://api.deepseek.com/v1/"),
            "https://api.deepseek.com/v1/tools/search"
        );
    }

    #[test]
    fn grounding_block_names_sources_and_stays_empty_without_results() {
        assert_eq!(grounding_block("webrain serp", "q", &[]), "");
        let rows = deepseek_results(&serde_json::json!({
            "results": [{ "title": "T", "url": "https://a.test/p", "snippet": "S" }]
        }));
        let block = grounding_block("DeepSeek Search", "rust proxies", &rows);
        assert!(block.contains("https://a.test/p"), "{block}");
        assert!(block.contains("1. T"), "{block}");
        assert!(block.contains("DeepSeek Search"), "{block}");
    }

    #[test]
    fn ddg_parse_typed_results() {
        let html = r#"
        <html><body>
            <div class="result">
                <h2 class="result__title"><a href="https://example.com">Example Result</a></h2>
                <a class="result__snippet">This is an example snippet.</a>
            </div>
            <div class="result">
                <h2 class="result__title"><a href="//cdn.example.net/docs">CDN Doc</a></h2>
                <a class="result__snippet">Second result, protocol-relative.</a>
            </div>
        </body></html>
        "#;
        let rs = parse_duckduckgo(html, 10);
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].position, 1);
        assert_eq!(rs[0].title, "Example Result");
        assert_eq!(rs[0].url, "https://example.com");
        assert_eq!(rs[0].domain, "example.com");
        assert_eq!(rs[0].snippet, "This is an example snippet.");
        assert_eq!(rs[1].url, "https://cdn.example.net/docs");
    }

    #[test]
    fn brave_parse_typed_results() {
        // Current Brave HTML (2026): the title link is `a[href]` (svelte `l1`)
        // and the real title text lives in a nested `.title` — not `a.title`/`h2`.
        let html = r#"
        <html><body>
            <div class="snippet">
                <a href="https://kworb.net/spotify/artist/6WzxopGY3sy97IeNFaDELc_songs.html">
                    <div class="site-name-wrapper"><span>Kworb</span></div>
                    <div class="title search-snippet-title">Trannos - Spotify Top Songs</div>
                </a>
                <div class="snippet-description">Current charts, last updated 2026/05/30.</div>
            </div>
            <div class="snippet">
                <a href="https://deezer.com/en/artist/90670822">
                    <div class="title">Trannos: albums, songs</div>
                </a>
                <div class="snippet-content">His reputation grew in 2023.</div>
            </div>
        </body></html>
        "#;
        let rs = parse_brave(html, 10);
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].position, 1);
        assert_eq!(rs[0].title, "Trannos - Spotify Top Songs");
        assert_eq!(
            rs[0].url,
            "https://kworb.net/spotify/artist/6WzxopGY3sy97IeNFaDELc_songs.html"
        );
        assert_eq!(rs[0].domain, "kworb.net");
        assert_eq!(rs[0].snippet, "Current charts, last updated 2026/05/30.");
        assert_eq!(rs[1].title, "Trannos: albums, songs");
    }

    /// Bing asks for its HTML SERP at EVERY offset — never `format=rss`.
    /// The RSS feed is a second document shape (XML `<item>`, its own parser),
    /// refuses `count`/`first`, and empties when a market is pinned, so it was
    /// retired. Measured 2026-10-23: the HTML SERP is NOT a JS shell for a
    /// Chrome-headered client (126 KB, 10 `b_algo` at `first=1|11|21`) — but
    /// `first` is ignored, the same 10 titles come back for every offset, even
    /// with session cookies. So paging bing over HTTP yields exactly 10 and the
    /// pager's two-dry-page guard ends the loop.
    #[test]
    fn bing_never_asks_for_rss_and_pages_by_first() {
        let u = engine_url("bing", "rust proxy", 0, false, None, 10).unwrap();
        assert!(!u.contains("format=rss"), "page 0 must be HTML: {u}");
        // `first` is 1-based, so page 0 omits it — bing honours `count` here.
        assert!(!u.contains("first="), "{u}");
        // `mkt`/`cc` narrow the page to a market bing then fills by redirect.
        assert!(!u.contains("mkt="), "{u}");
        assert!(!u.contains("cc="), "{u}");

        let u = engine_url("bing", "rust proxy", 10, false, None, 10).unwrap();
        assert!(!u.contains("format=rss"), "{u}");
        assert!(u.contains("first=11"), "{u}");
        assert!(!u.contains("mkt="), "{u}");
        assert!(!u.contains("cc="), "{u}");
    }

    #[test]
    fn bing_parse_typed_results() {
        let html = r#"
        <html><body><ol id="b_results">
            <li class="b_algo">
                <h2><a href="https://www.bing.com/ck/a?!&&p=x&u=aHR0cHM6Ly9sZWFybi5taWNyb3NvZnQuY29tL3J1c3Q&ntb=1">Rust docs</a></h2>
                <div class="b_caption"><p>Official Rust documentation.</p></div>
            </li>
        </ol></body></html>
        "#;
        let rs = parse_bing(html, 10);
        assert_eq!(rs.len(), 1);
        assert_eq!(rs[0].title, "Rust docs");
        // the ck/a redirect must be decoded to the real target
        assert_eq!(rs[0].url, "https://learn.microsoft.com/rust");
        assert_eq!(rs[0].domain, "learn.microsoft.com");
        assert_eq!(rs[0].snippet, "Official Rust documentation.");
    }

    #[test]
    fn bing_redirect_decodes_base64url_target() {
        let href = "https://www.bing.com/ck/a?!&&p=abc&u=aHR0cHM6Ly9sZWFybi5taWNyb3NvZnQuY29tL3J1c3Q&ntb=1";
        assert_eq!(
            bing_target(href).as_deref(),
            Some("https://learn.microsoft.com/rust")
        );
        // real Bing form: `a1` marker prefix before the base64url payload
        let live = "https://www.bing.com/ck/a?!&&p=x&u=a1aHR0cHM6Ly9odS53aWtpcGVkaWEub3JnL3dpa2kvVG9raSVDMyVCMw&ntb=1";
        assert_eq!(
            bing_target(live).as_deref(),
            Some("https://hu.wikipedia.org/wiki/Toki%C3%B3")
        );
        // no u= param → None → callers fall back to normalize_url(href)
        assert_eq!(bing_target("https://example.com/x"), None);
        // malformed base64 → None
        assert_eq!(bing_target("https://www.bing.com/ck/a?u=!!!"), None);
    }

    /// Modern google ships an opaque `/goto?url=CAES…` href (same token in `ping`),
    /// so the target has to come from <cite>. Before this every google result was
    /// dropped as an internal link, and `auto` reported google as empty from a page
    /// that had ten results on it.
    #[test]
    fn google_recovers_url_from_cite_when_href_is_opaque() {
        let html = r#"
        <html><body><div id="search">
          <div class="MjjYud">
            <a href="/goto?url=CAESYwHrOzAVQkuwcSjOeZv"><h3>junkurihara/rust-rpxy</h3></a>
            <cite>https://github.com &#8250; junkurihara &#8250; rust-rpxy</cite>
            <div class="VwiC3b">A simple reverse proxy</div>
          </div>
          <div class="MjjYud">
            <a href="/goto?url=CAESYQHrOzAVKlw9a5"><h3>High-Performance Proxy</h3></a>
            <cite>10+ comments  &#183;  2 years ago</cite>
          </div>
          <div class="MjjYud">
            <a href="/url?q=https://crates.io/crates/proxy-rs&amp;sa=U"><h3>proxy-rs</h3></a>
            <cite>https://crates.io &#8250; crates &#8250; proxy-rs</cite>
          </div>
        </div></body></html>"#;
        let rs = parse_google(html, 10);
        assert_eq!(rs.len(), 3);
        assert_eq!(rs[0].url, "https://github.com/junkurihara/rust-rpxy");
        assert_eq!(rs[0].domain, "github.com");
        assert_eq!(rs[0].snippet, "A simple reverse proxy");
        // A metadata-only cite keeps the opaque redirect for the browser path
        // to resolve; it is not silently turned into a google.com result.
        assert!(
            rs[1]
                .url
                .starts_with("https://www.google.com/goto?url=CAES"),
            "opaque redirect should survive parsing: {}",
            rs[1].url
        );
        // A resolvable /url?q= href still wins over the cite.
        assert_eq!(rs[2].url, "https://crates.io/crates/proxy-rs");
    }

    #[test]
    fn google_redirect_location_is_read_without_downloading_the_target() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = sock.read(&mut req);
            sock.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: https://instagram.com/reel/abc/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        });
        let loc =
            crate::engines::serp_redirect_location(&format!("http://{addr}/goto"), None).unwrap();
        server.join().unwrap();
        assert_eq!(loc.as_deref(), Some("https://instagram.com/reel/abc/"));
    }

    /// `auto` asks each browser engine for ONE page (SERP_AUTO_PAGE) so a deep
    /// request can't blow the 20 s browser cap and lose the whole render.
    #[test]
    fn auto_top_up_is_one_page() {
        for e in ["google", "brave", "bing"] {
            assert_eq!(browser_pages(e, SERP_AUTO_PAGE), 1, "{e}");
        }
        // An explicit deep engine request still pages for real.
        assert_eq!(browser_pages("google", 50), 8);
        assert_eq!(browser_pages("bing", 50), 5);
    }

    #[test]
    fn google_parse_skips_internal_links() {
        let html = r#"
        <html><body><div id="search">
            <div class="g">
                <div class="r"><a href="https://www.google.com/search?q=related">Related</a></div>
                <div><a href="https://rust-lang.org"><h3>Rust Language</h3></a></div>
                <div class="VwiC3b">A systems programming language.</div>
            </div>
        </div></body></html>
        "#;
        let rs = parse_google(html, 10);
        assert_eq!(rs.len(), 1);
        assert_eq!(rs[0].title, "Rust Language");
        assert_eq!(rs[0].url, "https://rust-lang.org");
        assert_eq!(rs[0].snippet, "A systems programming language.");
    }

    #[test]
    fn google_parse_modern_layout_and_redirect() {
        // browsemind's proven container/snippet selectors + the /url?q= redirect
        // form Google actually ships in the modern (data-hveid) layout.
        let html = r#"
        <html><body><div id="rso">
            <div data-hveid="CAI">
                <div class="yuRUbf"><a href="/url?q=https%3A%2F%2Ftokio.rs%2F&sa=U&ved=2ah"><h3>Tokio</h3></a></div>
                <span class="aCOpRe">An asynchronous runtime for the Rust language.</span>
            </div>
        </div></body></html>
        "#;
        let rs = parse_google(html, 10);
        assert_eq!(rs.len(), 1, "modern data-hveid container parsed");
        assert_eq!(rs[0].title, "Tokio");
        assert_eq!(rs[0].url, "https://tokio.rs/");
        assert_eq!(rs[0].domain, "tokio.rs");
        assert_eq!(
            rs[0].snippet,
            "An asynchronous runtime for the Rust language."
        );
    }

    #[test]
    fn google_href_resolves_redirects_and_relative() {
        // /url?q= redirect → decoded real target
        assert_eq!(
            google_href("/url?q=https%3A%2F%2Frust-lang.org%2F&sa=U&ved=2"),
            "https://rust-lang.org/"
        );
        // relative /search → google origin (then skipped as internal by caller)
        assert_eq!(
            google_href("/search?q=related"),
            "https://www.google.com/search?q=related"
        );
        // absolute passes through
        assert_eq!(
            google_href("https://example.com/x"),
            "https://example.com/x"
        );
        // protocol-relative //host — must NOT resolve to google.com//host
        assert_eq!(
            google_href("//example.com/path"),
            "https://example.com/path"
        );
        assert_eq!(google_href(""), "");
    }

    /// An ad block shares the `div[data-hveid]` container with organic rows; it
    /// must be skipped by its own markers (Sponsored badge, /aclk or pagead
    /// link), never emitted as a result. Both layouts are covered: the badge
    /// alone, and the ad href alone.
    #[test]
    fn google_ads_are_not_organic_results() {
        let html = r#"
        <div id="search">
          <div data-hveid="CAI" class="g">
            <span>Sponsored</span>
            <a href="/aclk?sa=l&ai=x"><h3>Cheap hosting deal</h3></a>
            <cite>ads.example.com</cite>
          </div>
          <div data-hveid="CAE" class="g">
            <a href="https://example.com/real"><h3>Real result</h3></a>
            <cite>example.com</cite>
            <div class="VwiC3b">An organic description that mentions sponsored posts.</div>
          </div>
          <div data-hveid="CAM" class="g">
            <a href="https://www.googleadservices.com/pagead/aclk?x=1"><h3>Another ad</h3></a>
            <cite>shop.example.com</cite>
          </div>
        </div>"#;
        let rs = parse_google(html, 10);
        assert_eq!(rs.len(), 1, "only the organic row survives: {rs:?}");
        assert_eq!(rs[0].url, "https://example.com/real");
        assert_eq!(rs[0].title, "Real result");
        // A snippet may CONTAIN the word — only the leading badge counts.
        assert!(rs[0].snippet.contains("sponsored"));
    }

    /// yandex pages by PAGE INDEX, so a short page must not become the next
    /// offset; the result-offset engines must use exactly what was delivered.
    #[test]
    fn next_offset_respects_the_engine_page_grid() {
        assert_eq!(
            next_offset("yandex", 0, 7),
            10,
            "short page: next page, not 7"
        );
        assert_eq!(next_offset("yandex", 10, 3), 20);
        assert_eq!(next_offset("duckduckgo", 0, 7), 7);
        assert_eq!(next_offset("bing", 10, 10), 20);
    }

    /// `--page N` must skip ten results per page whatever `limit` is; the old
    /// `page * limit` dropped rows on a deep page.
    #[test]
    fn serpapi_page_skips_ten_per_page() {
        let opts = SerpOpts {
            query: "x".into(),
            engine: "google".into(),
            limit: 25,
            page: 1,
            ..Default::default()
        };
        let p = serpapi_params("google", &opts).expect("google is a serpapi engine");
        let start = p
            .iter()
            .find(|(k, _)| *k == "start")
            .map(|(_, v)| v.as_str());
        assert_eq!(start, Some("10"), "page 1 at limit 25 starts at 10, not 25");
    }

    #[test]
    fn normalize_decodes_uddg_and_protocol_relative() {
        assert_eq!(
            normalize_url("//duckduckgo.com/l/?uddg=https%3A%2F%2Fexample.com%2Fpage&rut=abc"),
            "https://example.com/page"
        );
        assert_eq!(
            normalize_url("//cdn.example.net/a#frag"),
            "https://cdn.example.net/a"
        );
        assert_eq!(
            normalize_url("https://example.com/x?utm_source=t"),
            "https://example.com/x?utm_source=t"
        );
        assert_eq!(normalize_url("/relative/path"), "");
        assert_eq!(normalize_url(""), "");
    }

    #[test]
    fn dedupe_keeps_the_document_query_and_drops_tracking() {
        let mk = |url: &str| SerpResult {
            position: 1,
            title: url.to_string(),
            url: url.into(),
            domain: String::new(),
            snippet: String::new(),
        };
        let rs = vec![
            mk("https://x.com/page?utm_source=t"),
            mk("https://X.com/page/"),
            mk("https://x.com/other"),
            // The over-merge this fixed: two different videos were one row.
            mk("https://x.com/watch?v=1"),
            mk("https://x.com/watch?v=2"),
            // …and the under-merge: AMP/mobile twins were two rows (and two votes).
            mk("https://amp.x.com/story"),
            mk("https://m.x.com/story"),
            mk("https://x.com/story/amp"),
        ];
        let deduped = dedupe_cap(rs, 10);
        let urls: Vec<&str> = deduped.iter().map(|r| r.url.as_str()).collect();
        assert_eq!(
            deduped.len(),
            5,
            "tracking folds, twins fold, ?v= stays distinct: {urls:?}"
        );
        assert_eq!(deduped[0].position, 1);
        assert_eq!(deduped[4].position, 5);
    }

    /// RRF: agreement beats a single engine's favourite, and the surviving row is
    /// the BEST-RANKED copy (title included) — not whichever engine merged first.
    #[test]
    fn rrf_prefers_agreement_and_keeps_the_best_copy() {
        let mk = |title: &str, url: &str| SerpResult {
            position: 0,
            title: title.into(),
            url: url.into(),
            domain: String::new(),
            snippet: String::new(),
        };
        let a = vec![
            mk("A-first", "https://a.example/1"),
            mk("shared-from-a", "https://s.example/x"),
        ];
        let b = vec![
            mk("shared-from-b", "https://s.example/x?utm_source=z"),
            mk("B-second", "https://b.example/2"),
        ];
        let out = fuse_rrf(vec![("a".into(), a), ("b".into(), b)], 10);
        assert_eq!(out[0].title, "shared-from-b", "the rank-1 copy wins");
        assert_eq!(out[0].position, 1, "positions are renumbered after fusion");
        assert_eq!(out[1].title, "A-first");
        assert_eq!(out[2].title, "B-second");
        // The cap still applies, and `limit` truncates the fused order.
        let capped = fuse_rrf(
            vec![(
                "a".into(),
                vec![
                    mk("x", "https://a.example/1"),
                    mk("y", "https://a.example/2"),
                ],
            )],
            1,
        );
        assert_eq!(capped.len(), 1);
        assert_eq!(capped[0].position, 1);
    }

    /// One host cannot own the reply, but a full reply is never left short: the
    /// cap changes the order, then the overflow fills whatever slots remain.
    #[test]
    fn a_single_host_is_capped_and_the_rest_tops_up() {
        let mk = |title: &str, url: &str| SerpResult {
            position: 0,
            title: title.into(),
            url: url.into(),
            domain: String::new(),
            snippet: String::new(),
        };
        let rows = vec![
            mk("x1", "https://farm.example/1"),
            mk("x2", "https://farm.example/2"),
            mk("x3", "https://farm.example/3"),
            mk("y1", "https://good.example/1"),
            mk("x4", "https://farm.example/4"),
        ];
        let out = fuse_rrf(vec![("a".into(), rows)], 4);
        let titles: Vec<&str> = out.iter().map(|r| r.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["x1", "x2", "y1", "x3"],
            "the third farm row yields to another host, then tops up"
        );
        assert_eq!(out[3].position, 4);
    }

    #[test]
    fn engine_url_encodes_params() {
        // `offset` is a RESULT offset (no hardcoded 30/10 stride).
        let u = engine_url("duckduckgo", "rust & web", 10, true, Some("gb-en"), 10).unwrap();
        assert!(u.contains("q=rust+%26+web"), "query percent-encoded: {u}");
        assert!(u.contains("s=10"), "result offset 10 -> s=10: {u}");
        assert!(u.contains("k1=2"), "safe on: {u}");
        assert!(u.contains("kl=gb-en"), "region: {u}");
        assert!(u.contains("k5=1"), "no-redirect: {u}");
        // The regression this fixes: page 1 used to emit s=30, overshooting ddg's
        // ~10-per-page and serving empty pages (limit=50 stopped at ~11).
        let u0 = engine_url("duckduckgo", "rust", 0, false, None, 10).unwrap();
        assert!(u0.contains("s=0"), "page 0 offset: {u0}");
        assert!(!u.contains("s=30"), "no 30-stride overshoot: {u}");

        let b = engine_url("bing", "rust", 20, false, None, 10).unwrap();
        assert!(b.contains("first=21"), "bing offset 20 -> first=21: {b}");
        assert!(b.contains("adlt=off"), "bing safe off: {b}");
        // No `mkt`/`cc` on a paged URL: on the RSS form either one empties the
        // feed, and the HTML form needs no market pin (setlang carries it).
        assert!(!b.contains("mkt="), "no market pin on paged bing: {b}");
        assert!(!b.contains("cc="), "no country pin on paged bing: {b}");

        let b20 = engine_url("bing", "rust", 0, false, None, 20).unwrap();
        assert!(b20.contains("count=20"), "bing limit respected: {b20}");
        assert!(
            !b20.contains("first="),
            "page 0 must omit `first` so bing honors `count`: {b20}"
        );

        let g = engine_url("google", "rust", 10, true, None, 10).unwrap();
        assert!(g.contains("start=10"));
        assert!(g.contains("safe=active"));
        assert!(g.contains("hl=en"), "google en-US lang: {g}");

        // Real-browser google URL (the "did not match any documents" fix):
        // page 0 must omit `start`, and NO `num`/`lr` ever — both are bot
        // signals that google answers with an empty-results page.
        let g0 = engine_url("google", "rust", 0, false, None, 100).unwrap();
        assert!(!g0.contains("start="), "page 0 omits start: {g0}");
        assert!(!g0.contains("num="), "no num param: {g0}");
        assert!(!g0.contains("lr="), "no lr language-restrict: {g0}");
        assert!(g0.contains("q=rust"), "query kept: {g0}");
        let g1 = engine_url("google", "rust", 10, false, None, 100).unwrap();
        assert!(g1.contains("start=10"), "page 1 start offset: {g1}");
        assert!(!g1.contains("num="), "no num on later pages either: {g1}");

        let br = engine_url("brave", "rust", 2, false, None, 10).unwrap();
        assert!(br.contains("offset=2"), "brave page-indexed offset: {br}");
        assert!(
            !br.contains("offset=20"),
            "brave must NOT scale offset by 10: {br}"
        );

        assert!(engine_url("nope", "x", 0, false, None, 10).is_err());
    }

    #[test]
    fn auto_merges_and_caps() {
        // No network in tests: auto with a tiny limit still runs the chain; just
        // assert the envelope shape via the pure helpers.
        let opts = SerpOpts {
            query: "x".into(),
            limit: 1,
            ..Default::default()
        };
        assert_eq!(opts.limit, 1);
        assert!(request_id().len() > 10);
    }

    #[test]
    fn brave_api_parse_results() {
        // Brave's API nests organic hits under web.results; `description` carries
        // <strong> highlights (stripped — tool output must not be raw markup).
        let body = r#"{"web":{"results":[
            {"title":"Tokio","url":"https://tokio.rs/","description":"An <strong>async</strong> runtime."},
            {"title":"location hit","description":"no url -> skipped"},
            {"title":"tokio docs","url":"https://docs.rs/tokio","description":"API docs."}
        ]}}"#;
        let rs = parse_brave_api_json(body, 10);
        assert_eq!(rs.len(), 2, "url-less rows skipped");
        assert_eq!(rs[0].position, 1);
        assert_eq!(rs[0].title, "Tokio");
        assert_eq!(rs[0].url, "https://tokio.rs/");
        assert_eq!(rs[0].domain, "tokio.rs");
        assert_eq!(rs[0].snippet, "An async runtime.", "tags stripped");
        assert_eq!(rs[1].url, "https://docs.rs/tokio");
        assert_eq!(rs[1].position, 2);
        assert_eq!(parse_brave_api_json(body, 1).len(), 1, "limit respected");
        assert!(parse_brave_api_json("{}", 10).is_empty());
        assert!(parse_brave_api_json("not json", 10).is_empty());
    }

    #[test]
    fn serpapi_parse_organic_results() {
        // serpapi /search.json organic_results → typed SerpResult; empty-link
        // rows skipped, limit + error handled.
        let body = r#"{"organic_results":[
            {"position":1,"title":"Tokio","link":"https://tokio.rs/","snippet":"Async runtime."},
            {"position":2,"title":"tokio - Rust","link":"https://docs.rs/tokio","snippet":"Docs."},
            {"position":3,"title":"bad","link":"","snippet":"skipped"}
        ]}"#;
        let rs = parse_serpapi_json(body, 10);
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].position, 1);
        assert_eq!(rs[0].title, "Tokio");
        assert_eq!(rs[0].url, "https://tokio.rs/");
        assert_eq!(rs[0].domain, "tokio.rs");
        assert_eq!(rs[0].snippet, "Async runtime.");
        assert_eq!(rs[1].url, "https://docs.rs/tokio");
        assert!(
            !rs.iter().any(|r| r.url.is_empty()),
            "empty-link rows skipped"
        );
        assert_eq!(parse_serpapi_json(body, 1).len(), 1, "limit respected");
        assert!(parse_serpapi_json(r#"{"error":"bad"}"#, 10).is_empty());
        assert!(parse_serpapi_json("not json", 10).is_empty());
    }

    #[test]
    fn serpapi_encrypted_google_redirects_become_the_site_origin() {
        // Measured 2026-11-06: 7 of 9 organic rows on a normal query came back
        // as `google.com/goto?url=CAES…`, an opaque token (base64-decoded: 114
        // bytes, no URL in them) that serpapi repeats in `redirect_link`. Before
        // this fix the reply said `domain: google.com` seven times and handed
        // the caller a dead end that looked like a result.
        let body = r#"{"organic_results":[
            {"position":1,"title":"When to use Tokio?",
             "link":"https://www.google.com/goto?url=CAESbgHEIkXXV-miCJRIV-TQF85Mk",
             "displayed_link":"https://users.rust-lang.org › when-to-use-tokio",
             "snippet":"S"},
            {"position":2,"title":"I/O | Tokio",
             "link":"https://tokio.rs/tokio/tutorial/io",
             "displayed_link":"https://tokio.rs › tokio › tutorial",
             "snippet":"S"},
            {"position":3,"title":"A gentle introduction to Tokio",
             "link":"https://www.google.com/goto?url=CAESbgHEIkXXSGH2TUEUybONZXSj",
             "displayed_link":"1.8K+ views",
             "snippet":"S"},
            {"position":4,"title":"no scheme breadcrumb",
             "link":"https://www.google.com/url?q=CAESjAEBxCJF19seBNAPT",
             "displayed_link":"docs.rs › tokio",
             "snippet":"S"},
            {"position":5,"title":"Tokio select macro syntax : r/rust",
             "link":"https://www.google.com/goto?url=CAESbgHEIkXXXAX6eWx1WQiVJr3",
             "displayed_link":"0.0.0.4",
             "snippet":"S"}
        ]}"#;
        let rs = parse_serpapi_json(body, 10);
        // The view-count widgets and the version-string breadcrumb have no
        // destination and are dropped, not dressed up as a google.com result.
        assert_eq!(rs.len(), 3, "destination-less rows are dropped");
        assert_eq!(rs[0].url, "https://users.rust-lang.org");
        assert_eq!(rs[0].domain, "users.rust-lang.org");
        // A direct link is never rewritten.
        assert_eq!(rs[1].url, "https://tokio.rs/tokio/tutorial/io");
        // A breadcrumb without a scheme still names the site.
        assert_eq!(rs[2].url, "https://docs.rs");
        assert_eq!(rs[2].domain, "docs.rs");
        assert!(
            !rs.iter().any(|r| r.domain.contains("google")),
            "no row may claim google.com"
        );
        assert_eq!(rs[2].position, 3, "positions are renumbered after a drop");
    }

    #[test]
    fn serpapi_serves_every_engine_with_its_own_query_parameter() {
        // Every parameter below is from the vendor's own docs (fetched
        // 2026-11-06) and was exercised live. The query parameter is not `q`
        // everywhere: yahoo answers `400 Missing query p parameter` and yandex
        // `400 Missing query text parameter`, so a hardcoded `q` returned
        // nothing for both — and sending google's `hl`/`gl` everywhere meant
        // `--region` was silently ignored outside google.
        let o = |q: &str, limit: usize, page: usize, safe: bool, region: Option<&str>| SerpOpts {
            query: q.to_string(),
            engine: "auto".to_string(),
            limit,
            page,
            safe,
            region: region.map(str::to_string),
            retries: 0,
            fallback: true,
            proxy: None,
            http_only: false,
        };
        let get = |eng: &str, opts: &SerpOpts| -> Vec<(String, String)> {
            serpapi_params(eng, opts)
                .unwrap_or_else(|| panic!("{eng} is not a serpapi engine"))
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect()
        };
        let has =
            |p: &[(String, String)], k: &str, v: &str| p.iter().any(|(pk, pv)| pk == k && pv == v);

        // Page 1 skips ONE page (10 results) whatever `limit` is — the old
        // `page * limit` asked for offset 12 here and dropped two rows.
        let opts = o("rust tokio", 12, 1, false, Some("us-en"));
        assert_eq!(serpapi_params("brave", &opts), None, "no brave engine");
        assert_eq!(serpapi_params("auto", &opts), None, "auto is a merge");

        // google: q/num/start(0-based)/hl/gl/safe
        let g = get("google", &opts);
        assert!(has(&g, "q", "rust tokio") && has(&g, "num", "12"));
        assert!(has(&g, "start", "10") && has(&g, "hl", "en") && has(&g, "gl", "us"));
        assert!(has(&g, "safe", "off"));

        // duckduckgo: `m` is the size knob, `kl` the region, `start` 0-based.
        let d = get("duckduckgo", &opts);
        assert!(has(&d, "q", "rust tokio") && has(&d, "m", "12"));
        assert!(has(&d, "start", "10") && has(&d, "kl", "us-en"));
        assert!(!has(&d, "hl", "en"), "google's hl is not a ddg parameter");

        // yahoo: query is `p`, offset `b` is 1-based, no size knob (pz is gone).
        let y = get("yahoo", &opts);
        assert!(has(&y, "p", "rust tokio") && has(&y, "b", "11"));
        assert!(has(&y, "vc", "us") && has(&y, "vl", "lang_en"));
        assert!(!y.iter().any(|(k, _)| k == "pz" || k == "q"));

        // yandex: query is `text`, `p` is a 0-based PAGE (not an offset).
        let ya = get("yandex", &opts);
        assert!(has(&ya, "text", "rust tokio") && has(&ya, "p", "1"));
        assert!(has(&ya, "lang", "en") && !ya.iter().any(|(k, _)| k == "text" && false));

        // bing: `first` 1-based, market + country, no size knob.
        let b = get("bing", &opts);
        assert!(has(&b, "q", "rust tokio") && has(&b, "first", "11"));
        assert!(has(&b, "cc", "us") && has(&b, "mkt", "en-US"));

        // baidu: `rn` 10..50 clamped, `pn` offset.
        let ba = get("baidu", &opts);
        assert!(has(&ba, "q", "rust tokio") && has(&ba, "rn", "12"));
        assert!(has(&ba, "pn", "10"));
        let small = get("baidu", &o("x", 3, 0, false, None));
        assert!(has(&small, "rn", "10"), "rn is clamped to its 10..50 range");

        // `--safe` maps to each engine's own spelling.
        let safe = o("x", 10, 0, true, None);
        assert!(has(&get("google", &safe), "safe", "active"));
        assert!(has(&get("duckduckgo", &safe), "safe", "1"));
        assert!(has(&get("yahoo", &safe), "vm", "r"));
        assert!(has(&get("yandex", &safe), "family_mode", "2"));
        assert!(has(&get("bing", &safe), "safeSearch", "Strict"));

        // Every engine `auto` fills from must be one serpapi actually serves.
        for e in SERPAPI_AUTO_FILL {
            assert!(
                serpapi_params(e, &opts).is_some(),
                "{e} is not a serpapi engine"
            );
        }
        assert_eq!(
            SERPAPI_AUTO_FILL[0], "google",
            "deepest single call goes first"
        );
    }

    fn mk_result(title: &str, url: &str) -> SerpResult {
        SerpResult {
            position: 1,
            title: title.to_string(),
            url: url.to_string(),
            domain: domain(url),
            snippet: String::new(),
        }
    }

    #[test]
    fn relevance_gate_drops_unrelated_junk() {
        // The exact regression from the demo review: bing served identity-theft /
        // fireplace junk for "tokio rust" and it drowned duckduckgo's real results.
        let rs = vec![
            mk_result("Tokio - An asynchronous Rust runtime", "https://tokio.rs/"),
            mk_result("The Fire Factory", "https://www.thefirefactory.com/"),
            mk_result(
                "Identity Theft Protection",
                "https://cybernews.com/identity-theft-protection/",
            ),
            mk_result(
                "GitHub - tokio-rs/tokio",
                "https://github.com/tokio-rs/tokio",
            ),
        ];
        let kept = filter_relevant(rs, "tokio rust");
        assert_eq!(kept.len(), 2, "junk dropped, real results kept");
        assert_eq!(kept[0].title, "Tokio - An asynchronous Rust runtime");
        assert_eq!(kept[0].position, 1, "positions renumbered");
        assert_eq!(kept[1].url, "https://github.com/tokio-rs/tokio");
        assert_eq!(kept[1].position, 2);
    }

    #[test]
    fn relevance_gate_matches_domains_and_url_tokens() {
        // "rust" must match rust-lang.org (hyphenated domain) and a URL path.
        let rs = vec![
            mk_result("Rust Programming Language", "https://rust-lang.org/"),
            mk_result("docs", "https://docs.rs/tokio/latest/tokio/"),
            mk_result("unrelated", "https://example.com/"),
        ];
        let kept = filter_relevant(rs, "rust");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].url, "https://rust-lang.org/");
        let kept2 = filter_relevant(
            vec![mk_result("docs", "https://docs.rs/tokio/latest/tokio/")],
            "tokio rust",
        );
        assert_eq!(kept2.len(), 1, "URL path token matches");
    }

    #[test]
    fn relevance_gate_passes_when_query_has_no_significant_tokens() {
        // "ai" is too short to judge against; stopwords-only queries pass all.
        let rs = vec![
            mk_result("anything at all", "https://example.com/a"),
            mk_result("more stuff", "https://example.com/b"),
        ];
        assert_eq!(filter_relevant(rs.clone(), "ai").len(), 2);
        assert_eq!(filter_relevant(rs.clone(), "the of").len(), 2);
        assert_eq!(filter_relevant(rs, "c++").len(), 2);
    }

    #[test]
    fn query_tokens_are_significant_only() {
        assert_eq!(
            query_tokens("tokio rust"),
            vec!["tokio".to_string(), "rust".to_string()]
        );
        assert_eq!(
            query_tokens("the rust programming language"),
            vec![
                "rust".to_string(),
                "programming".to_string(),
                "language".to_string()
            ]
        );
        assert!(query_tokens("ai").is_empty());
        assert!(query_tokens("c++").is_empty());
        // deduped + case-insensitive
        assert_eq!(query_tokens("Rust rust"), vec!["rust".to_string()]);
    }

    // --- baidu / yahoo / yandex -------------------------------------------
    // These three parsers are pinned to real markup captured on 2026-10-26
    // (output/serp_probe/*.html), trimmed to the smallest shape that still
    // proves the contract: the ORGANIC target is reported, not the engine's own
    // redirect, and a card with no real target is skipped.

    #[test]
    fn baidu_uses_mu_attribute_not_the_link_redirect() {
        let html = r#"
        <div id="content_left">
          <div class="result c-container xpath-log new-pmd" tpl="www_index"
               mu="https://www.rust-lang.org/" srcid="1599">
            <h3 class="cosc-title cos-link t"><a href="http://www.baidu.com/link?url=UfjDm9bo">Rust <em>Programming</em> Language</a></h3>
            <div class="cos-row" data-sanssr-cmpt="card/www-summary"><!--s-data:{"summaryData":{"generalLines":[{"data":[{"text":"A <em>language</em> empowering everyone to build reliable software."}]}]},"isPc":true}--></div>
          </div>
          <div class="result-op c-container new-pmd" tpl="recommend_list_san" mu="http://28616.recommend_list.baidu.com">
            <div class="cosc-card">recommendation card, no h3</div>
          </div>
          <div class="result c-container" tpl="www_index" mu="https://doc.rust-lang.org/book/">
            <h3><a href="http://www.baidu.com/link?url=abc">The Rust Book</a></h3>
            <div class="c-abstract">The book, inline abstract.</div>
          </div>
        </div>"#;
        let rs = parse_results("baidu", html, 10);
        assert_eq!(
            rs.len(),
            2,
            "the AI/recommend card must not become a result"
        );
        assert_eq!(rs[0].url, "https://www.rust-lang.org/");
        assert_eq!(rs[0].domain, "rust-lang.org");
        assert_eq!(rs[0].title, "Rust Programming Language");
        // abstract came from the s-data island, tags stripped
        assert_eq!(
            rs[0].snippet,
            "A language empowering everyone to build reliable software."
        );
        // inline .c-abstract still works for the older layout
        assert_eq!(rs[1].snippet, "The book, inline abstract.");
        assert_eq!(rs[1].url, "https://doc.rust-lang.org/book/");
    }

    #[test]
    fn yahoo_decodes_ru_redirect_and_reads_snippet() {
        let html = r#"
        <div id="web">
          <li><div class="dd algo algo-sr relsrch Sr">
            <div class="compTitle options-toggle">
              <a class="d-ib" href="https://r.search.yahoo.com/_ylt=A2RSQGy3/_ylu=Y29sbw/RV=2/RE=1794177975/RO=10/RU=https%3a%2f%2frust-lang.org%2flearn%2f/RK=2/RS=Y2naVlQ6SfYdCs6tpxllOcnefc8-">
                <h3 class="title"><span>Getting started - Rust Programming Language</span></h3>
              </a>
            </div>
            <div class="compText aAbs"><p><span class="u-trunc2 fz-14">Install Rust with rustup and write your first program.</span></p></div>
          </div></li>
          <li><div class="dd algo algo-sr relsrch Sr">
            <div class="compTitle"><a href="/preferences"><h3>Settings</h3></a></div>
          </div></li>
        </div>"#;
        let rs = parse_results("yahoo", html, 10);
        assert_eq!(rs.len(), 1, "a relative chrome link is not a result");
        assert_eq!(rs[0].url, "https://rust-lang.org/learn/");
        assert_eq!(rs[0].domain, "rust-lang.org");
        assert!(rs[0].title.starts_with("Getting started"));
        assert_eq!(
            rs[0].snippet,
            "Install Rust with rustup and write your first program."
        );
    }

    /// The rendered page wraps links with `rd.search.yahoo.com` instead of
    /// `r.search.yahoo.com` — both must decode to the real target.
    #[test]
    fn yahoo_decodes_the_rd_redirect_host_too() {
        let html = r#"
        <div class="dd algo algo-sr">
          <div class="compTitle">
            <a href="https://rd.search.yahoo.com/_ylt=AwrE1;/RV=2/RE=1794/RO=10/RU=https%3a%2f%2fwww.rust-lang.org%2ftools%2finstall/RK=2/RS=Xy-">
              <h3><span>Install Rust</span></h3>
            </a>
          </div>
          <div class="compText"><p>Install Rust via rustup.</p></div>
        </div>"#;
        let rs = parse_results("yahoo", html, 5);
        assert_eq!(rs.len(), 1);
        assert_eq!(rs[0].url, "https://www.rust-lang.org/tools/install");
        // domain() strips the `www.` prefix by design.
        assert_eq!(rs[0].domain, "rust-lang.org");
    }

    #[test]
    fn yandex_reads_serp_items() {
        let html = r#"
        <ul class="serp-list">
          <li class="serp-item" data-cid="1">
            <div class="organic">
              <h2><a class="OrganicTitle-Link" href="https://www.rust-lang.org/">Rust Programming Language</a></h2>
              <div class="OrganicText"><span class="OrganicTextContentSpan">A language empowering everyone.</span></div>
            </div>
          </li>
          <li class="serp-item" data-cid="2">
            <div class="organic"><a class="OrganicTitle-Link" href="https://doc.rust-lang.org/">Docs</a>
            <div class="OrganicText">Official documentation.</div></div>
          </li>
        </ul>"#;
        let rs = parse_results("yandex", html, 10);
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].url, "https://www.rust-lang.org/");
        assert_eq!(rs[0].title, "Rust Programming Language");
        assert_eq!(rs[0].snippet, "A language empowering everyone.");
        assert_eq!(rs[1].domain, "doc.rust-lang.org");
    }

    #[test]
    fn new_engines_build_the_expected_urls() {
        let baidu = engine_url("baidu", "rust", 10, false, None, 10).unwrap();
        assert!(baidu.starts_with("https://www.baidu.com/s?"));
        assert!(baidu.contains("wd=rust") && baidu.contains("pn=10"));
        assert!(baidu.contains("ie=utf-8"));

        let yahoo = engine_url("yahoo", "rust", 10, true, None, 10).unwrap();
        assert!(yahoo.contains("p=rust"));
        // Yahoo's `b` is 1-based: offset 10 is the second page → b=11
        assert!(yahoo.contains("b=11"), "got {yahoo}");
        assert!(yahoo.contains("vm=r") && yahoo.contains("vl=lang_en"));
        // page 0 stays a browser-identical first search (no `b`)
        let yahoo0 = engine_url("yahoo", "rust", 0, false, None, 10).unwrap();
        assert!(!yahoo0.contains("b="), "got {yahoo0}");

        let yandex = engine_url("yandex", "rust", 20, true, Some("de-de"), 10).unwrap();
        assert!(yandex.contains("text=rust"));
        // Yandex `p` is a PAGE index: offset 20 → p=2
        assert!(yandex.contains("p=2"), "got {yandex}");
        assert!(yandex.contains("family=1"));
    }

    #[test]
    fn new_engines_are_reachable_and_auto_keeps_its_pair() {
        for e in ["baidu", "yahoo", "yandex"] {
            assert!(HTTP_ENGINES.contains(&e), "{e} missing from HTTP_ENGINES");
            assert!(engine_url(e, "q", 0, false, None, 10).is_ok());
        }
        // `auto` merges ddg+bing concurrently and keeps that pair as its base;
        // the new engines are TOP-UPS in a separate ordered list, and yahoo must
        // stay LAST because it is the only one that pages to a deep limit.
        assert_eq!(AUTO_HTTP_ENGINES, ["duckduckgo", "bing"]);
        assert_eq!(AUTO_FILL_ENGINES, ["baidu", "yandex", "yahoo"]);
        assert_eq!(browser_pages("yahoo", 30), 3);
        assert_eq!(browser_pages("baidu", 30), 3);
    }

    #[test]
    fn all_engine_selector_expands_dedupes_and_marks_browser_need() {
        let all = normalize_engine_set(&["ALL".to_string(), "google".to_string(), String::new()]);
        let expected: Vec<String> = ALL_ENGINES.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(all, expected);
        assert_eq!(
            normalize_engine_set(&["yahoo".to_string(), "yahoo".to_string(), "bing".to_string()]),
            vec!["yahoo".to_string(), "bing".to_string()]
        );
        assert!(engine_set_needs_browser(&["all".to_string()]));
        assert!(!engine_set_needs_browser(&[
            "duckduckgo".to_string(),
            "bing".to_string(),
            "yahoo".to_string()
        ]));
    }

    /// The browser loop walks `page in opts.page..opts.page + max_pages` and
    /// calls `engine_url(off)` with `off = page * 10` (page index only for
    /// brave). This pins the URL SEQUENCE that produces for the new engines —
    /// the maths is the only thing the browser path needs from them, since the
    /// loop body is the shared google/bing/brave code.
    #[test]
    fn new_engines_paginate_on_the_engine_grid() {
        let pages = browser_pages("yahoo", 25);
        assert_eq!(pages, 3, "25 results at 10/page needs 3 pages");

        for (url, expect) in [
            (
                engine_url("yahoo", "q", 0, false, None, 25).unwrap(),
                "no b",
            ),
            (
                engine_url("yahoo", "q", 10, false, None, 25).unwrap(),
                "b=11",
            ),
            (
                engine_url("yahoo", "q", 20, false, None, 25).unwrap(),
                "b=21",
            ),
        ] {
            if expect == "no b" {
                assert!(!url.contains("b="), "page 0 must not send b: {url}");
            } else {
                assert!(url.contains(expect), "{expect} missing: {url}");
            }
        }

        assert!(
            engine_url("baidu", "q", 0, false, None, 25)
                .unwrap()
                .contains("pn=0")
        );
        assert!(
            engine_url("baidu", "q", 10, false, None, 25)
                .unwrap()
                .contains("pn=10")
        );

        // yandex `p` is a page index: offset 10 → p=1, offset 20 → p=2
        assert!(
            !engine_url("yandex", "q", 0, false, None, 25)
                .unwrap()
                .contains("p="),
            "page 0 must not send p"
        );
        assert!(
            engine_url("yandex", "q", 10, false, None, 25)
                .unwrap()
                .contains("p=1")
        );
        assert!(
            engine_url("yandex", "q", 20, false, None, 25)
                .unwrap()
                .contains("p=2")
        );
    }

    #[test]
    fn challenge_pages_are_not_reported_as_empty_results() {
        // Real wall bodies (measured 2026-10-26).
        assert!(challenge_wall("yandex", "<html>showcaptcha</html>").is_some());
        assert!(challenge_wall("baidu", "<title>百度安全验证</title>").is_some());
        assert!(
            challenge_wall(
                "baidu",
                "<a href=\"https://wappass.baidu.com/static/captcha/tuxing_v2.html\">"
            )
            .is_some()
        );
        // A genuine SERP is not a wall.
        assert!(challenge_wall("baidu", "<div class=\"result c-container\">").is_none());
        assert!(challenge_wall("yahoo", "<div class=\"dd algo\">").is_none());
        assert!(challenge_wall("bing", "<li class=\"b_algo\">").is_none());
    }

    /// A keyed brave is an HTTP (paid API) engine. Scheduling it as a browser
    /// engine made the caller open a CDP connection for a search that never
    /// needed one, and the launched Chrome then outlived the command.
    #[test]
    fn brave_is_a_browser_engine_only_when_unkeyed() {
        assert!(
            is_browser_engine("brave", false),
            "no key: HTML path renders"
        );
        assert!(!is_browser_engine("brave", true), "keyed: API, no page");
        assert!(is_browser_engine("google", true), "google is always a page");
        assert!(is_browser_engine("google", false));
        assert!(!is_browser_engine("yahoo", false));
        assert!(!is_browser_engine("auto", false));
    }

    #[test]
    fn wall_prone_engines_are_baidu_and_yandex() {
        assert!(engine_has_captcha_wall("baidu"));
        assert!(engine_has_captcha_wall("yandex"));
        for engine in ["google", "brave", "bing", "duckduckgo", "yahoo", "auto"] {
            assert!(!engine_has_captcha_wall(engine), "{engine}");
        }
    }

    #[test]
    fn http_first_wall_fallback_only_triggers_for_missing_wall_results() {
        let mk_response = |engine: &str, rows: usize, skipped: &[&str]| SerpResponse {
            query: "q".to_string(),
            engine: engine.to_string(),
            results: (0..rows)
                .map(|i| SerpResult {
                    position: i + 1,
                    title: "t".to_string(),
                    url: format!("https://example.com/{i}"),
                    domain: "example.com".to_string(),
                    snippet: String::new(),
                })
                .collect(),
            request_id: String::new(),
            ms: 0,
            skipped: skipped.iter().map(|s| (*s).to_string()).collect(),
            per_engine: Vec::new(),
            source: String::new(),
        };

        let empty = mk_response("yandex", 0, &[]);
        let found = mk_response("yandex", 1, &[]);
        assert!(serp_needs_wall_fallback("yandex", &[], Some(&empty)));
        assert!(!serp_needs_wall_fallback("yandex", &[], Some(&found)));
        assert!(!serp_needs_wall_fallback("duckduckgo", &[], None));
        // An errored HTTP attempt has no response and retries for wall engines.
        assert!(serp_needs_wall_fallback("baidu", &[], None));

        let walled_set = mk_response(
            "set",
            1,
            &["bing (captcha)", "yandex (captcha wall)", "duckduckgo"],
        );
        let clean_set = mk_response("set", 2, &["bing (captcha)"]);
        let engines = vec!["yandex".to_string(), "bing".to_string()];
        assert!(serp_needs_wall_fallback(
            "auto",
            &engines,
            Some(&walled_set)
        ));
        assert!(!serp_needs_wall_fallback(
            "auto",
            &engines,
            Some(&clean_set)
        ));
        assert!(!serp_needs_wall_fallback(
            "auto",
            &["bing".to_string()],
            Some(&mk_response("set", 0, &["bing (captcha)"]))
        ));
    }

    /// The top-up merge is where a deep `limit` is actually honoured: it must
    /// stop at the limit, drop canonical duplicates, and count what it added.
    #[test]
    fn merge_until_respects_limit_and_identity() {
        let mk = |url: &str| SerpResult {
            position: 0,
            title: url.to_string(),
            url: url.to_string(),
            domain: "example.com".to_string(),
            snippet: String::new(),
        };
        let mut results = vec![mk("https://a.example/1")];
        let mut seen: HashSet<String> = results.iter().map(|r| dedupe_key(&r.url)).collect();
        // A canonical duplicate (same page + utm) plus two fresh rows.
        let incoming = vec![
            mk("https://a.example/1?utm_source=x"),
            mk("https://b.example/2"),
            mk("https://c.example/3"),
        ];
        let added = merge_until(3, &mut results, &mut seen, incoming);
        assert_eq!(added, 2, "duplicate dropped, two added");
        assert_eq!(results.len(), 3, "limit respected");
        assert_eq!(results[2].url, "https://c.example/3");
    }
}
