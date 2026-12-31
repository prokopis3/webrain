//! Shared HTML sanitising and Markdown conversion for `read`, `read --browser`
//! and the batch read/markdown ops.
//!
//! `htmd` skips real `<style>` elements, but HTML5 parses the contents of a
//! `<textarea>` as text. A page that hides CSS in `<textarea><style>...</style>
//! </textarea>` would therefore leak the stylesheet into Markdown as escaped
//! text. Sanitise the DOM first, then let `htmd` handle the Markdown dialect.

use std::sync::OnceLock;

const DROP_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "link", "meta", "iframe", "canvas", "object",
    "embed", "textarea",
];

/// Convert full HTML to Markdown, dropping non-rendered and hidden content.
pub fn html_to_markdown(html: &str) -> String {
    render_page(html).1
}

/// Convert full HTML to `(title, markdown)` with one DOM parse.
pub fn html_to_markdown_with_title(html: &str) -> (String, String) {
    render_page(html)
}

fn render_page(html: &str) -> (String, String) {
    let mut doc = scraper::Html::parse_document(html);
    let title = doc
        .select(&scraper::Selector::parse("title").expect("static selector"))
        .next()
        .map(|e| e.text().collect::<String>().trim().to_string())
        .unwrap_or_default();

    let mut drop_ids: Vec<_> = doc
        .tree
        .nodes()
        .filter_map(|node| {
            let drop = match node.value() {
                scraper::Node::Comment(_) => true,
                scraper::Node::Element(el) => DROP_TAGS.contains(&el.name()) || is_hidden(el),
                _ => false,
            };
            drop.then(|| node.id())
        })
        .collect();
    // Reverse document order: detach a child before its parent so the parent's
    // subtree removal cannot invalidate a later child detach.
    drop_ids.reverse();
    for id in drop_ids {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.detach();
        }
    }

    let cleaned = doc.html();
    (title, converter().convert(&cleaned).unwrap_or_default())
}

fn converter() -> &'static htmd::HtmlToMarkdown {
    static CONVERTER: OnceLock<htmd::HtmlToMarkdown> = OnceLock::new();
    CONVERTER.get_or_init(|| {
        htmd::HtmlToMarkdown::builder()
            .skip_tags(vec!["script", "style", "noscript", "template", "svg"])
            .build()
    })
}

fn is_hidden(el: &scraper::node::Element) -> bool {
    if el.attr("hidden").is_some() {
        return true;
    }
    if el
        .attr("aria-hidden")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
    {
        return true;
    }
    let Some(style) = el.attr("style") else {
        return false;
    };
    let style = strip_css_comments(style);
    for decl in style.split(';') {
        let Some((name, value)) = decl.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim().to_ascii_lowercase();
        let value = value.trim_end_matches("!important").trim_end();
        let hidden = match name.as_str() {
            "display" => value == "none",
            "visibility" => value == "hidden" || value == "collapse",
            "content-visibility" => value == "hidden",
            _ => false,
        };
        if hidden {
            return true;
        }
    }
    false
}

fn strip_css_comments(style: &str) -> String {
    let mut out = String::with_capacity(style.len());
    let mut rest = style;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("*/") {
            Some(end) => rest = &after[end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_textarea_css_is_removed_but_visible_content_remains() {
        let html = r#"<html><head><title>Test</title></head><body>
            <h1>Hello</h1>
            <textarea id="s_is_result_css" style="display:none"><style data-for="result">html{font-size:100px;color:red}</style></textarea>
            <p>Real article content with enough words to stay.</p>
        </body></html>"#;
        let md = html_to_markdown(html);
        assert!(md.contains("# Hello"), "{md}");
        assert!(md.contains("Real article content"), "{md}");
        assert!(!md.contains("font-size:100px"), "CSS leaked: {md}");
        assert!(!md.contains("data-for=\"result\""), "style leaked: {md}");
    }

    #[test]
    fn hidden_attributes_and_inline_styles_are_removed() {
        let html = r#"<div>keep</div>
            <div hidden>hidden-attr</div>
            <div aria-hidden="TRUE">aria-hidden</div>
            <div style="color: red; DISPLAY: NONE !important">display-none</div>
            <div style="/* x */ visibility : HIDDEN">visibility-hidden</div>
            <div style="content-visibility: hidden">content-hidden</div>"#;
        let md = html_to_markdown(html);
        assert!(md.contains("keep"), "{md}");
        for secret in [
            "hidden-attr",
            "aria-hidden",
            "display-none",
            "visibility-hidden",
            "content-hidden",
        ] {
            assert!(!md.contains(secret), "{secret} leaked: {md}");
        }
    }

    #[test]
    fn code_text_that_mentions_style_is_not_regex_stripped() {
        let html = r#"<pre><code>&lt;style&gt;html{font-size:100px}&lt;/style&gt;
display:none</code></pre>"#;
        let md = html_to_markdown(html);
        assert!(md.contains("<style>"), "{md}");
        assert!(md.contains("display:none"), "{md}");
    }

    #[test]
    fn real_script_style_and_comments_are_removed() {
        let html = r#"<html><head><script>let x=1;</script><style>b{}</style></head>
            <body><!-- secret-comment --><h1>Title</h1><noscript>no-js</noscript>
            <p>Body <strong>bold</strong> <a href="/x">a link</a>.</p>
            <ul><li>one</li><li>two</li></ul><pre><code>fn main() {}</code></pre>
            </body></html>"#;
        let md = html_to_markdown(html);
        assert!(md.contains("# Title"), "{md}");
        assert!(md.contains("**bold**"), "{md}");
        assert!(md.contains("[a link](/x)"), "{md}");
        assert!(md.contains("fn main() {}"), "{md}");
        for secret in ["let x=1", "b{}", "no-js", "secret-comment"] {
            assert!(!md.contains(secret), "{secret} leaked: {md}");
        }
    }
}
