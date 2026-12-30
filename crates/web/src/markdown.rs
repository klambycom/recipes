//! Inline Markdown in recipe steps, rendered through an allow-list writer.
//!
//! Only bold, italic, inline code and links are rendered. A step that parses
//! to anything else (a block, an image, no paragraph) is shown as written.
//! Raw HTML is always shown as written, never passed through.

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// Renders one step as HTML, or as the escaped original text if it uses
/// anything outside the allowed inline subset.
pub(crate) fn step_html(text: &str) -> String {
    render(text).unwrap_or_else(|| {
        let mut out = String::with_capacity(text.len());
        escape_into(&mut out, text);
        out
    })
}

fn render(text: &str) -> Option<String> {
    let mut events = Parser::new(text);
    if !matches!(events.next(), Some(Event::Start(Tag::Paragraph))) {
        return None;
    }

    let mut out = String::with_capacity(text.len());
    // For each open link: whether it was emitted as an `<a>`.
    let mut links: Vec<bool> = Vec::new();
    loop {
        match events.next()? {
            Event::End(TagEnd::Paragraph) => break,
            Event::Text(text) => escape_into(&mut out, &text),
            Event::Code(code) => {
                out.push_str("<code>");
                escape_into(&mut out, &code);
                out.push_str("</code>");
            }
            Event::Html(html) | Event::InlineHtml(html) => escape_into(&mut out, &html),
            Event::SoftBreak | Event::HardBreak => out.push(' '),
            Event::Start(Tag::Emphasis) => out.push_str("<em>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</em>"),
            Event::Start(Tag::Strong) => out.push_str("<strong>"),
            Event::End(TagEnd::Strong) => out.push_str("</strong>"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let allowed = is_allowed_target(&dest_url);
                if allowed {
                    out.push_str("<a href=\"");
                    escape_into(&mut out, &dest_url);
                    out.push('"');
                    if !dest_url.starts_with('/') {
                        out.push_str(" target=\"_blank\" rel=\"noopener noreferrer\"");
                    }
                    out.push('>');
                }
                links.push(allowed);
            }
            Event::End(TagEnd::Link) => {
                if links.pop()? {
                    out.push_str("</a>");
                }
            }
            _ => return None,
        }
    }

    events.next().is_none().then_some(out)
}

/// Whether a link may point at `target`: `http`, `https`, or an app path
/// that starts with a single `/`. Control characters are never allowed.
fn is_allowed_target(target: &str) -> bool {
    if target.chars().any(|c| c.is_ascii_control()) {
        return false;
    }
    let bytes = target.as_bytes();
    let has_prefix = |prefix: &str| {
        bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    };
    if has_prefix("http://") || has_prefix("https://") {
        return true;
    }
    matches!(bytes, [b'/', rest @ ..] if !matches!(rest.first(), Some(b'/' | b'\\')))
}

/// Escapes text for HTML content and attributes, with the same numeric
/// entities as askama.
fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&#38;"),
            '<' => out.push_str("&#60;"),
            '>' => out.push_str("&#62;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_escaped_with_numeric_entities() {
        assert_eq!(step_html("Stir"), "Stir");
        assert_eq!(
            step_html(r#"Bake < 200 grader & "don't" > burn"#),
            "Bake &#60; 200 grader &#38; &#34;don&#39;t&#34; &#62; burn"
        );
    }

    #[test]
    fn entities_and_backslash_escapes_are_decoded() {
        assert_eq!(step_html("salt &amp; pepper"), "salt &#38; pepper");
        assert_eq!(step_html("&copy;"), "©");
        assert_eq!(step_html(r"2 \* 3"), "2 * 3");
    }

    #[test]
    fn emphasis_strong_and_code_are_rendered() {
        assert_eq!(
            step_html("**don't** boil"),
            "<strong>don&#39;t</strong> boil"
        );
        assert_eq!(step_html("*gently*"), "<em>gently</em>");
        assert_eq!(step_html("_gently_"), "<em>gently</em>");
        assert_eq!(step_html("use `<pan>`"), "use <code>&#60;pan&#62;</code>");
        assert_eq!(
            step_html("**bold _it_**"),
            "<strong>bold <em>it</em></strong>"
        );
    }

    #[test]
    fn links_are_rendered_with_new_tab_only_for_external_targets() {
        assert_eq!(
            step_html("[source](https://example.com/a)"),
            r#"<a href="https://example.com/a" target="_blank" rel="noopener noreferrer">source</a>"#
        );
        assert_eq!(
            step_html("[source](http://example.com)"),
            r#"<a href="http://example.com" target="_blank" rel="noopener noreferrer">source</a>"#
        );
        assert_eq!(
            step_html("[the sauce](/recipes/12)"),
            r#"<a href="/recipes/12">the sauce</a>"#
        );
        assert_eq!(
            step_html("see [**the sauce**](/recipes/12)"),
            r#"see <a href="/recipes/12"><strong>the sauce</strong></a>"#
        );
    }

    #[test]
    fn autolinks_follow_the_same_rules() {
        assert_eq!(
            step_html("<https://example.com>"),
            r#"<a href="https://example.com" target="_blank" rel="noopener noreferrer">https://example.com</a>"#
        );
        assert_eq!(step_html("<me@example.com>"), "me@example.com");
    }

    #[test]
    fn refused_targets_show_only_the_link_text() {
        for target in [
            "javascript:alert(1)",
            "data:text/html,x",
            "mailto:me@example.com",
            "//evil.example",
            r"/\evil.example",
            "recipes/1",
            "java&#115;cript:alert(1)",
            "&#47;/evil.example",
            "/&#92;evil.example",
        ] {
            assert_eq!(
                step_html(&format!("[**x**]({target})")),
                "<strong>x</strong>",
                "{target}"
            );
        }
        assert_eq!(step_html("[x](</a\tb>)"), "x");
    }

    #[test]
    fn quotes_and_ampersands_in_href_are_escaped() {
        assert_eq!(
            step_html(r#"[x](/a?b=1&c="2")"#),
            r#"<a href="/a?b=1&#38;c=&#34;2&#34;">x</a>"#
        );
    }

    #[test]
    fn other_markdown_falls_back_to_the_escaped_text() {
        for text in ["## x", "> x", "---", "***", "+ x", "[a]: /x"] {
            assert_eq!(step_html(text), escaped(text), "{text}");
        }
        assert_eq!(
            step_html("see ![pic](/x.png) & go"),
            "see ![pic](/x.png) &#38; go"
        );
    }

    #[test]
    fn line_breaks_become_a_space() {
        assert_eq!(step_html("Koka\nupp."), "Koka upp.");
        assert_eq!(step_html("Koka  \nupp."), "Koka upp.");
    }

    #[test]
    fn several_paragraphs_fall_back_to_the_escaped_text() {
        assert_eq!(step_html("a\n\n**b**"), "a\n\n**b**");
    }

    #[test]
    fn inline_html_is_shown_as_written() {
        assert_eq!(step_html("<b>x</b>"), "&#60;b&#62;x&#60;/b&#62;");
        assert_eq!(
            step_html("a <script>alert(1)</script>"),
            "a &#60;script&#62;alert(1)&#60;/script&#62;"
        );
    }

    #[test]
    fn intraword_underscores_stay_as_written() {
        assert_eq!(step_html("snake_case_name"), "snake_case_name");
    }

    #[test]
    fn allowed_targets() {
        assert!(is_allowed_target("http://example.com"));
        assert!(is_allowed_target("https://example.com"));
        assert!(is_allowed_target("HTTPS://example.com"));
        assert!(is_allowed_target("/"));
        assert!(is_allowed_target("/recipes/12"));

        assert!(!is_allowed_target(""));
        assert!(!is_allowed_target("recipes/1"));
        assert!(!is_allowed_target("//host"));
        assert!(!is_allowed_target(r"/\host"));
        assert!(!is_allowed_target("javascript:alert(1)"));
        assert!(!is_allowed_target("data:text/html,x"));
        assert!(!is_allowed_target("mailto:me@example.com"));
        assert!(!is_allowed_target("https:/"));
        assert!(!is_allowed_target("/a\tb"));
        assert!(!is_allowed_target("https://a\nb"));
        assert!(!is_allowed_target("/a\u{7f}"));
    }

    fn escaped(text: &str) -> String {
        let mut out = String::new();
        escape_into(&mut out, text);
        out
    }
}
