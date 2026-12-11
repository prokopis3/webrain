//! "Does this page need a browser?" — the render-if-needed decision.
//!
//! The crawler renders every URL by default, so a static page pays a browser
//! tab and its load time for HTML that a pooled HTTP GET would have delivered in
//! ~100 ms. spider-rs calls the alternative "smart" mode, and the idea is the
//! same here: read the HTTP body first and only render when the body is a JS
//! shell (render-if-needed; measured 20 % faster than always-render with no
//! significant coverage loss in the 17,160-site study behind it).
//!
//! The signal is deliberately cheap — no DOM parse, no JS execution:
//!   * the page SAYS it needs JavaScript, or
//!   * it has almost no visible text for a full HTML document.
//!
//! Both are conservative: a false positive costs a render (what the crawler
//! already did), a false negative would silently crawl an empty shell.
//!
//! The text stripper skips `<script>`, `<style>` and `<noscript>` BODIES; counting
//! those as "visible text" made a JS shell with a long inline script look like a
//! content page and skip the render it needed.

/// Visible text of an HTML document: tags dropped, script/style/noscript bodies
/// dropped, whitespace collapsed to single spaces.
pub fn visible_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut skip = 0usize;
    let mut tag = String::new();
    let mut last_space = true;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' => {
                in_tag = false;
                let raw = tag.trim();
                let closing = raw.starts_with('/');
                let name = raw
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(name.as_str(), "script" | "style" | "noscript") {
                    if closing {
                        skip = skip.saturating_sub(1);
                    } else {
                        skip += 1;
                    }
                }
                // A tag boundary is a word boundary.
                if !last_space {
                    out.push(' ');
                    last_space = true;
                }
            }
            _ if in_tag => tag.push(ch),
            _ if skip > 0 => {}
            c if c.is_whitespace() => {
                if !last_space && !out.is_empty() {
                    out.push(' ');
                    last_space = true;
                }
            }
            c => {
                out.push(c);
                last_space = false;
            }
        }
    }
    out.trim().to_string()
}

pub fn visible_text_len(html: &str) -> usize {
    visible_text(html).chars().count()
}

/// Visible text of the BODY only.
///
/// The browser path returns `innerText`, which excludes the document head; a
/// crawl row built from HTTP should read the same way, or the page `<title>`
/// leaks into the first line of every extracted page.
pub fn body_text(html: &str) -> String {
    visible_text(body_inner(html))
}

/// Inner HTML of `<body>…</body>` (or the whole document when there is no body
/// tag). Shared by `body_text` and `main_text` so both read the same region.
fn body_inner(html: &str) -> &str {
    let l = html.to_ascii_lowercase();
    if let Some(i) = l.find("<body") {
        if let Some(open) = l[i..].find('>').map(|x| i + x + 1) {
            let end = l[open..]
                .find("</body")
                .map(|x| open + x)
                .unwrap_or(html.len());
            return &html[open..end];
        }
    }
    html
}

/// Main content text: boilerplate elements dropped, then the densest
/// paragraph-ish block kept.
///
/// A crawl row's `content` is what a model reads, and nav/footer/sidebar text is
/// noise that also poisons near-duplicate detection. This is a simplified
/// Readability (no class/id weights, no sibling merging), kept conservative: when
/// the best block holds less than a quarter of the visible text — an index or
/// list page with no dominant article — the whole scrubbed body is returned.
///
/// shortcut: no <a> density tuning per tag beyond a flat penalty; upgrade when a
/// labelled fixture set exists to calibrate thresholds.
pub fn main_text(html: &str) -> String {
    const BOILERPLATE: &[&str] = &[
        "nav", "footer", "aside", "header", "form", "button", "svg", "iframe", "template",
    ];
    let scrubbed = strip_elements(body_inner(html), BOILERPLATE);
    let total = visible_text(&scrubbed);
    if total.is_empty() {
        return total;
    }
    let mut best = String::new();
    let mut best_score = 0.0f32;
    for tag in [
        "article",
        "main",
        "section",
        "div",
        "p",
        "pre",
        "blockquote",
        "td",
    ] {
        for (start, end) in element_inner_ranges(&scrubbed, tag) {
            let inner = &scrubbed[start..end];
            let text = visible_text(inner);
            let len = text.chars().count();
            if len < 40 {
                continue;
            }
            let density = link_text_len(inner) as f32 / len as f32;
            let commas = text.matches(',').count().min(10) as f32;
            let score = (1.0 + commas + (len as f32 / 100.0).min(3.0)) * (1.0 - density).max(0.05);
            if score > best_score {
                best_score = score;
                best = text;
            }
        }
    }
    if best.chars().count() * 4 >= total.chars().count() {
        best
    } else {
        total
    }
}

/// Remove whole elements (with nested copies) from an HTML string, matching tag
/// names case-insensitively. String-based because `body_text`/`visible_text`
/// already are, and this must stay cheap (one crawl page per call).
fn strip_elements(html: &str, names: &[&str]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut i = 0usize;
    while i < html.len() {
        if let Some((_, open_end, name)) = tag_at(html, i) {
            if names.contains(&name.as_str()) {
                if let Some(close_start) = matching_close(html, open_end, &name) {
                    i = close_start;
                    continue;
                }
            }
            out.push_str(&html[i..open_end]);
            i = open_end;
            continue;
        }
        let ch = html[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Sum of visible text inside every `<a>` element of `html`, for link density.
fn link_text_len(html: &str) -> usize {
    let mut total = 0usize;
    for (start, end) in element_inner_ranges(html, "a") {
        total += visible_text(&html[start..end]).chars().count();
    }
    total
}

/// Byte range of the inner HTML of every `<tag>` element (matching close aware).
fn element_inner_ranges(html: &str, tag: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < html.len() {
        let Some((open_start, open_end, name)) = tag_at(html, i) else {
            i += html[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            continue;
        };
        if name == tag
            && !html[open_start..open_end]
                .trim_start_matches('<')
                .starts_with('/')
            && let Some(close_start) = matching_close(html, open_end, tag)
        {
            out.push((open_end, close_start));
            i = close_start;
            continue;
        }
        i = open_end;
    }
    out
}

/// Parse the tag starting at `i` (must be `<`). Returns (start, end-after-`>`,
/// lowercase name). Comments and doctypes yield an empty name.
fn tag_at(html: &str, i: usize) -> Option<(usize, usize, String)> {
    if !html[i..].starts_with('<') {
        return None;
    }
    let end = i + html[i..].find('>')? + 1;
    let raw = &html[i + 1..end - 1];
    let name = raw
        .trim_start_matches('/')
        .split(|c: char| c.is_whitespace() || c == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    Some((i, end, name))
}

/// Start index of the `</tag>` that closes the element opened just before
/// `from`, counting nested copies of the same tag.
fn matching_close(html: &str, from: usize, tag: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut i = from;
    while i < html.len() {
        let Some((start, end, name)) = tag_at(html, i) else {
            i += html[i..].chars().next().map(char::len_utf8).unwrap_or(1);
            continue;
        };
        if name == tag {
            if html[start..end].trim_start_matches('<').starts_with('/') {
                depth -= 1;
                if depth == 0 {
                    return Some(start);
                }
            } else if !html[start..end].trim_end_matches('>').ends_with('/') {
                depth += 1;
            }
        }
        i = end;
    }
    None
}

/// Is this HTTP body a JS shell the browser is needed for?
pub fn needs_render(html: &str) -> bool {
    let l = html.to_ascii_lowercase();
    const JS_MARKERS: &[&str] = &[
        "enable javascript",
        "javascript is required",
        "javascript is disabled",
        "enable js",
    ];
    if JS_MARKERS.iter().any(|m| l.contains(m)) {
        return true;
    }
    // A full HTML document with almost no visible text is almost certainly
    // rendered by script. (Script tags often sit past any text cap, so their
    // presence is not required — the emptiness is the signal.)
    let visible = visible_text_len(html);
    if visible < 100 && l.contains("<html") {
        return true;
    }
    // A data-driven SPA shell can carry a consent banner/footer and still be a
    // shell: the mount root plus a large document and little visible text is the
    // shape that the 100-char test misses (measured failure: a Next.js page whose
    // shell text was a cookie banner).
    const SPA_ROOTS: &[&str] = &[
        "id=\"__next\"",
        "id='__next'",
        "id=\"__nuxt\"",
        "id=\"root\"",
        "id=\"app\"",
    ];
    visible < 1500 && html.len() > 20_000 && SPA_ROOTS.iter().any(|m| l.contains(m))
}

/// The document's `<title>`, whitespace-collapsed. Empty when absent.
pub fn title(html: &str) -> String {
    let l = html.to_ascii_lowercase();
    let Some(start) = l.find("<title") else {
        return String::new();
    };
    let Some(open) = l[start..].find('>').map(|i| start + i + 1) else {
        return String::new();
    };
    let Some(end) = l[open..].find("</title").map(|i| open + i) else {
        return String::new();
    };
    visible_text(&html[open..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARTICLE: &str = "<html><head><title>Rust async runtimes</title>\
        <style>body{color:red}</style></head>\
        <body><h1>Runtimes</h1>\
        <p>Tokio schedules tasks on a work-stealing executor, and the executor drives \
        futures to completion on each worker thread. async-std mirrors the standard \
        library API, which makes porting threaded code straightforward but leaves a \
        smaller ecosystem around it.</p>\
        <script>var x = 1; // long js body that must not count as text</script>\
        </body></html>";

    /// A server-rendered article: no render needed, and the script body is not
    /// mistaken for content.
    #[test]
    fn static_article_needs_no_render() {
        assert!(!needs_render(ARTICLE));
        let text = visible_text(ARTICLE);
        assert!(text.contains("Runtimes"), "{text}");
        assert!(text.contains("work-stealing"), "{text}");
        assert!(!text.contains("var x = 1"), "script body leaked: {text}");
        assert!(!text.contains("color:red"), "style body leaked: {text}");
    }

    /// A JS shell: an empty app root and a long script body. The script text must
    /// not make it look like a content page.
    #[test]
    fn a_js_shell_needs_a_render() {
        let shell = "<html><head><title>App</title></head><body><div id=\"app\"></div>\
            <script>window.__DATA__ = {\"a\":1};document.querySelector('#app').focus();</script>\
            </body></html>";
        assert!(needs_render(shell));
        // …and the explicit marker wins even when there is some text.
        let says = "<html><body><p>Please enable JavaScript to continue.</p></body></html>";
        assert!(needs_render(says));
    }

    /// A shell with a consent banner clears the 100-char test; the mount root
    /// plus a large document still marks it as needing a render.
    #[test]
    fn a_shell_with_a_banner_still_needs_a_render() {
        let pad = "x".repeat(25_000);
        let shell = format!(
            "<html><head><title>App</title><script>var data=\"{pad}\";</script></head>\
             <body><div id=\"__next\"></div>\
             <p>We value your privacy. This site uses cookies to improve your experience. \
             Please accept all cookies to continue.</p></body></html>"
        );
        assert!(needs_render(&shell));
        // A real article that happens to use id="root" and mentions cookies is not
        // a shell: enough visible text keeps it on the HTTP path.
        let prose = format!(
            "<html><body><div id=\"root\"><p>{}</p>\
             <p>Our cookie policy explains what we store.</p></div></body></html>",
            "A real article body. ".repeat(200)
        );
        assert!(!needs_render(&prose));
    }

    /// Article pages keep the prose and drop nav/footer; an index page with no
    /// dominant block falls back to the scrubbed body instead of losing rows.
    #[test]
    fn main_text_drops_chrome_and_falls_back_for_index_pages() {
        let article = format!(
            "<html><body><header><a href='/'>Home</a></header>\
             <nav><a href='/x'>Products</a></nav>\
             <article><h1>Title</h1><p>{}</p><p>{}</p></article>\
             <footer>Privacy policy, terms</footer></body></html>",
            "The first paragraph explains the topic in detail, with clauses, examples, and numbers, so it reads like prose. ".repeat(3),
            "A second paragraph continues the explanation, adding context, caveats, and a conclusion. ".repeat(3)
        );
        let text = super::main_text(&article);
        assert!(text.contains("first paragraph"), "{text}");
        assert!(!text.contains("Privacy"), "footer kept: {text}");
        assert!(!text.contains("Products"), "nav kept: {text}");

        let index = "<html><body><main><ul><li><a href='/a'>Alpha</a></li>\
                     <li><a href='/b'>Beta</a></li></ul></main><footer>Privacy</footer></body></html>";
        let text = super::main_text(index);
        assert!(text.contains("Alpha") && text.contains("Beta"), "{text}");
        assert!(!text.contains("Privacy"), "footer kept: {text}");
    }

    #[test]
    fn title_is_extracted_and_collapsed() {
        assert_eq!(title(ARTICLE), "Rust async runtimes");
        assert_eq!(
            title("<html><head><title> a \n b </title></head></html>"),
            "a b"
        );
        assert_eq!(title("<html><body>no title</body></html>"), "");
    }

    /// Body text excludes the head, so the page title does not become the first
    /// line of every HTTP-crawled row.
    #[test]
    fn body_text_excludes_the_title() {
        let text = body_text(ARTICLE);
        assert!(
            !text.contains("Rust async runtimes"),
            "title leaked: {text}"
        );
        assert!(text.starts_with("Runtimes"), "{text}");
    }
}
