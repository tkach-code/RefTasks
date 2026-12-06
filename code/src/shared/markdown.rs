//! Markdown to HTML for Documents: CommonMark plus tables, task lists and
//! strikethrough. Raw HTML is dropped and only safe link targets are kept, so the
//! output can be put into the page as is.

use pulldown_cmark::{CowStr, Event, Options, Parser, Tag, TagEnd, html};

/// Whether a Document's images load. Every image is on another site (there is no
/// upload), and loading one tells that site who looked and when. So share pages, open
/// to anyone, block them; Members see them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Images {
    Shown,
    /// Each image becomes a placeholder showing its alt text.
    Blocked,
}

/// What a blocked image becomes; its alt text goes inside.
const BLOCKED_OPEN: &str =
    "<span class=\"image-blocked\" title=\"Images from other sites aren't shown on share links\">";
const BLOCKED_CLOSE: &str = "</span>";

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH
}

/// Where a document's relative paths point when it comes from a repository, such as
/// the README on the About page. Both bases end with `/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RepoBase {
    /// For relative links: the page that shows the file.
    pub links: &'static str,
    /// For relative images: the raw file.
    pub images: &'static str,
}

/// Whether `url` is a path relative to the document: not a fragment, not
/// protocol-relative (`//host`) and without a scheme.
fn is_relative(url: &str) -> bool {
    let url = url.trim_start();
    if url.is_empty() || url.starts_with('#') || url.starts_with("//") {
        return false;
    }
    match url.find(':') {
        Some(colon) => url[..colon].contains(['/', '?', '#']),
        None => true,
    }
}

/// `url` resolved against `base` when it is relative. A leading `/` means the
/// repository's root, as on GitHub.
fn rebase<'a>(url: CowStr<'a>, base: Option<&'static str>) -> CowStr<'a> {
    match base {
        Some(base) if is_relative(&url) => {
            let path = url.trim_start();
            let path = path.strip_prefix("./").unwrap_or(path);
            format!("{base}{}", path.trim_start_matches('/')).into()
        }
        _ => url,
    }
}

/// Links may go to the web, to an email address, or within the site or page.
fn safe_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    match lower.find(':') {
        // A scheme comes before any '/', '?' or '#'.
        Some(colon) if !lower[..colon].contains(['/', '?', '#']) => {
            matches!(&lower[..colon], "http" | "https" | "mailto")
        }
        _ => true,
    }
}

fn clean(url: CowStr<'_>) -> CowStr<'_> {
    if safe_url(&url) { url } else { "#".into() }
}

/// Render a Document's markdown as safe HTML.
pub fn to_html(markdown: &str, images: Images) -> String {
    render(markdown, images, None)
}

/// Render markdown from a repository as safe HTML, with its relative links and images
/// pointing into that repository.
pub fn to_html_in_repo(markdown: &str, images: Images, repo: RepoBase) -> String {
    render(markdown, images, Some(repo))
}

fn render(markdown: &str, images: Images, repo: Option<RepoBase>) -> String {
    let events = Parser::new_ext(markdown, options()).filter_map(|event| match event {
        Event::Html(_) | Event::InlineHtml(_) => None,
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }) => Some(Event::Start(Tag::Link {
            link_type,
            dest_url: rebase(clean(dest_url), repo.map(|r| r.links)),
            title,
            id,
        })),
        // The alt text between the start and the end renders as plain inline text.
        Event::Start(Tag::Image { .. }) if images == Images::Blocked => {
            Some(Event::InlineHtml(BLOCKED_OPEN.into()))
        }
        Event::End(TagEnd::Image) if images == Images::Blocked => {
            Some(Event::InlineHtml(BLOCKED_CLOSE.into()))
        }
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => Some(Event::Start(Tag::Image {
            link_type,
            dest_url: rebase(clean(dest_url), repo.map(|r| r.images)),
            title,
            id,
        })),
        other => Some(other),
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_the_supported_extensions() {
        let html = to_html(
            "# Title\n\n- [x] done\n- [ ] todo\n\n~~old~~\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
            Images::Shown,
        );
        assert!(html.contains("<h1>Title</h1>"));
        assert!(html.contains("type=\"checkbox\""));
        assert!(html.contains("<del>old</del>"));
        assert!(html.contains("<table>"));
    }

    #[test]
    fn raw_html_is_removed() {
        let html = to_html(
            "Hi <script>alert(1)</script>\n\n<div onclick=\"x()\">block</div>\n",
            Images::Shown,
        );
        assert!(!html.contains("<script"));
        assert!(!html.contains("onclick"));
        assert!(html.contains("Hi"));
    }

    #[test]
    fn unsafe_links_are_neutralised() {
        let html = to_html(
            "[a](javascript:alert(1)) [b](JavaScript:x) ![c](data:image/png;base64,AA)",
            Images::Shown,
        );
        assert!(!html.to_ascii_lowercase().contains("javascript:"));
        assert!(!html.contains("data:"));
        let html = to_html(
            "[ok](https://example.com) [mail](mailto:a@b.c) [rel](/tasks/1) [frag](#x) [q](?a=b:c)",
            Images::Shown,
        );
        for url in [
            "https://example.com",
            "mailto:a@b.c",
            "/tasks/1",
            "#x",
            "?a=b:c",
        ] {
            assert!(html.contains(&format!("href=\"{url}\"")), "{url} kept");
        }
    }

    #[test]
    fn images_are_shown_or_blocked() {
        let markdown = "See ![the *flow* chart](https://example.com/flow.png \"Flow\") here.";
        let shown = to_html(markdown, Images::Shown);
        assert!(
            shown.contains("<img src=\"https://example.com/flow.png\""),
            "{shown}"
        );
        let blocked = to_html(markdown, Images::Blocked);
        assert!(!blocked.contains("<img"), "{blocked}");
        assert!(!blocked.contains("example.com"), "{blocked}");
        assert!(
            blocked.contains("<span class=\"image-blocked\"") && blocked.contains("chart</span>"),
            "{blocked}"
        );
        assert!(
            blocked.contains("<em>flow</em>"),
            "alt text keeps its emphasis: {blocked}"
        );
        // A reference image, and one inside a link, are blocked too.
        let blocked = to_html(
            "[![logo](https://x.test/a.png)](https://x.test)

![r][img]

[img]: https://x.test/b.png",
            Images::Blocked,
        );
        assert!(!blocked.contains("<img"), "{blocked}");
        assert!(!blocked.contains(".png"), "{blocked}");
    }

    const REPO: RepoBase = RepoBase {
        links: "https://github.com/o/r/blob/main/",
        images: "https://raw.githubusercontent.com/o/r/main/",
    };

    #[test]
    fn relative_paths_point_into_the_repo() {
        let html = to_html_in_repo(
            "[a](docs/a.md) [b](./b.md) [c](/c.md) ![s](img/s.png) ![t](/t.png)",
            Images::Shown,
            REPO,
        );
        for url in [
            "href=\"https://github.com/o/r/blob/main/docs/a.md\"",
            "href=\"https://github.com/o/r/blob/main/b.md\"",
            "href=\"https://github.com/o/r/blob/main/c.md\"",
            "src=\"https://raw.githubusercontent.com/o/r/main/img/s.png\"",
            "src=\"https://raw.githubusercontent.com/o/r/main/t.png\"",
        ] {
            assert!(html.contains(url), "{url} in {html}");
        }
    }

    #[test]
    fn fragments_and_absolute_urls_stay_in_a_repo() {
        let html = to_html_in_repo(
            "[f](#setup) [w](https://example.com/x) [m](mailto:a@b.c) [p](//cdn.test/x) ![i](https://img.test/i.png)",
            Images::Shown,
            REPO,
        );
        for url in [
            "href=\"#setup\"",
            "href=\"https://example.com/x\"",
            "href=\"mailto:a@b.c\"",
            "href=\"//cdn.test/x\"",
            "src=\"https://img.test/i.png\"",
        ] {
            assert!(html.contains(url), "{url} in {html}");
        }
    }

    #[test]
    fn unsafe_links_stay_neutralised_in_a_repo() {
        let html = to_html_in_repo(
            "[x](javascript:alert(1)) <script>x</script>",
            Images::Shown,
            REPO,
        );
        assert!(!html.to_ascii_lowercase().contains("javascript:"), "{html}");
        assert!(!html.contains("<script"), "{html}");
        assert!(html.contains("href=\"#\""), "{html}");
    }

    #[test]
    fn text_is_escaped() {
        assert!(to_html("a < b & c", Images::Shown).contains("a &lt; b &amp; c"));
    }
}
