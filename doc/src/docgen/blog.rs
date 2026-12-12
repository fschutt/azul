use comrak::options::{Extension, Parse, Plugins, Render, RenderPlugins};

use super::{azlin_page, AzlinPage};

use super::{blog_header, embed, notify, site_map::SiteMap};

/// The address of the blog. It is a page of the site root and belongs to no product. The posts are
/// `/blog/<post>`. The old addresses `/ui/blog/...` forward here (see [`legacy_redirects`]).
pub const BLOG_PATH: &str = "/blog";

/// The address the blog had when it was a page of the UI Framework.
pub const LEGACY_PATH: &str = "/ui/blog";

/// Blog post information structure
pub struct BlogPost {
    /// Title for the post (extracted from first H1 or filename)
    pub title: String,
    /// File name derived from the .md filename (for URL)
    pub file_name: String,
    /// Date of the post (extracted from filename: YYYY-MM-DD-title.md)
    pub date: String,
    /// Raw markdown content, without the header
    pub content: String,
    /// The product of the "Get notified" form at the end of the post (`blog` for the posts
    /// themselves), when the header says `show-email`. See `blog_header`.
    pub show_email: Option<String>,
}

/// Create a BlogPost from a markdown file path, content
///
/// A malformed header stops the build: a post that silently lost its form would go live without it.
fn blog_post_from_md(md_filename: &str, content: &str) -> BlogPost {
    // Expected format: YYYY-MM-DD-title.md
    let file_name = md_filename.trim_end_matches(".md").to_string();
    let (header, content) = blog_header::split(content, &SiteMap::embedded())
        .unwrap_or_else(|problem| panic!("doc/blog/{file_name}.md: {problem}"));

    // Extract date from filename (first 10 chars: YYYY-MM-DD)
    let date = if file_name.len() >= 10
        && file_name.chars().nth(4) == Some('-')
        && file_name.chars().nth(7) == Some('-')
    {
        file_name[0..10].to_string()
    } else {
        "Unknown".to_string()
    };

    // Extract title from first H1 header in content
    let title = content
        .lines()
        .find(|line| line.starts_with("# "))
        .map(|line| line.trim_start_matches("# ").to_string())
        .unwrap_or_else(|| {
            // Fallback: derive title from filename after date
            if file_name.len() > 11 {
                file_name[11..].replace('-', " ")
            } else {
                file_name.clone()
            }
        });

    BlogPost {
        title,
        file_name,
        date,
        content: content.to_string(),
        show_email: header.show_email,
    }
}

/// The post with its videos taken out: the text that is rendered, and the videos.
/// A video that cannot be embedded stops the build, like a malformed header.
fn take_videos(post: &BlogPost) -> (String, Vec<embed::Embed>) {
    embed::extract(&post.content)
        .unwrap_or_else(|problem| panic!("doc/blog/{}.md: {problem}", post.file_name))
}

/// Pre-process markdown content:
/// - Remove first H1 header (we display it separately)
/// - Remove mermaid code blocks (not supported in HTML output)
fn preprocess_markdown_content(content: &str) -> String {
    let lines: Vec<&str> = content.lines().collect();
    let mut result = Vec::new();
    let mut in_mermaid_block = false;
    let mut removed_first_h1 = false;

    for line in lines {
        // Remove first H1 header
        if !removed_first_h1 && line.starts_with("# ") {
            removed_first_h1 = true;
            continue;
        }

        // Remove mermaid code blocks
        if line.trim().starts_with("```mermaid") {
            in_mermaid_block = true;
            continue;
        }
        if in_mermaid_block {
            if line.trim() == "```" {
                in_mermaid_block = false;
            }
            continue;
        }
        result.push(line);
    }

    crate::docgen::guide::transform_german_quotes(&result.join("\n"))
}

/// Get a list of all blog posts
pub fn get_blog_list() -> Vec<BlogPost> {
    vec![blog_post_from_md(
        "2025-12-13-hello-world",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/blog/2025-12-13-hello-world.md"
        )),
    )]
}

/// Minimal HTML escape for text that came out of markdown source.
fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Strip markdown inline links: `[text](url)` becomes `text`.
fn strip_md_links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('[') {
        let after = &rest[start..];
        if let Some(mid_rel) = after.find("](") {
            if let Some(end_rel) = after[mid_rel..].find(')') {
                out.push_str(&rest[..start]);
                out.push_str(&after[1..mid_rel]);
                rest = &after[mid_rel + end_rel + 1..];
                continue;
            }
        }
        break;
    }
    out.push_str(rest);
    out
}

/// First paragraph of the post (after the H1), de-markdowned, for the
/// blog index excerpt.
fn post_excerpt(post: &BlogPost) -> String {
    let (text, _) = take_videos(post);
    let mut lines: Vec<&str> = Vec::new();
    let mut started = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with("```") || embed::is_token_line(trimmed) {
            if started {
                break;
            }
            continue;
        }
        if trimmed.is_empty() {
            if started {
                break;
            }
            continue;
        }
        started = true;
        lines.push(trimmed);
    }
    let text = strip_md_links(&lines.join(" "))
        .replace("**", "")
        .replace('`', "");
    escape_html(&text)
}

/// Render the post's markdown body to HTML (shared prose/code/img styles in
/// azul-docs.css cover the output; Prism handles code fences client-side).
fn render_markdown(content: &str) -> String {
    comrak::markdown_to_html_with_plugins(
        content,
        &comrak::Options {
            render: Render::default(),
            parse: Parse::default(),
            extension: Extension {
                strikethrough: true,
                tagfilter: true,
                table: true,
                autolink: true,
                tasklist: true,
                superscript: true,
                footnotes: true,
                description_lists: true,
                multiline_block_quotes: true,
                alerts: true,
                math_dollars: true,
                math_code: true,
                wikilinks_title_after_pipe: true,
                wikilinks_title_before_pipe: true,
                underline: true,
                subscript: true,
                spoiler: true,
                greentext: true,
                ..Default::default()
            },
        },
        &Plugins {
            render: RenderPlugins {
                codefence_syntax_highlighter: None, // Syntax highlighting handled by Prism.js
                heading_adapter: None,
            },
        },
    )
}

/// Generate HTML for a specific blog post (azlin docs shell).
pub fn generate_blog_post_html(post: &BlogPost) -> String {
    generate_blog_post_with(post, &notify::Config::embedded())
}

/// The page of a post, with the settings of the form given.
fn generate_blog_post_with(post: &BlogPost, notify_config: &notify::Config) -> String {
    let (text, videos) = take_videos(post);
    let processed_content = preprocess_markdown_content(&text);
    let content = embed::insert(&render_markdown(&processed_content), &videos);
    // The form at the end of the post, for the posts whose header asks for it.
    let (notify_form, notify_assets) = match &post.show_email {
        Some(product) => (
            notify::inline_section(product, notify_config, &SiteMap::embedded()),
            notify::asset_tags(),
        ),
        None => (String::new(), ""),
    };

    let title = escape_html(&post.title);
    let date = &post.date;

    let main_html = format!(
        r#"    <section class="docs-hero">
      <div class="container">
        <h1>{title}</h1>
        <p class="docs-meta">{date}</p>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-content">
{content}
{notify_form}
          <hr/>
          <p><a href="{BLOG_PATH}">&larr; Back to blog</a></p>
        </div>
      </div>
    </section>"#
    );

    azlin_page(
        &AzlinPage {
            title: format!("{} - Azul Blog", post.title),
            active_nav: "blog",
            // Sticky API-search rail next to the post body (the post's
            // reading measure leaves the right gutter free for results).
            head_extra: format!(
                "{}\n{}\n{}",
                crate::docgen::get_prism_script(),
                crate::docgen::get_search_init(crate::docgen::PageKind::Other),
                notify_assets
            ),
            // The frame of a video needs its rules. A post without one does not carry them.
            page_css: (!videos.is_empty()).then(|| {
                crate::live_templates::get("embed.css", include_str!("../../templates/embed.css"))
                    .into_owned()
            }),
            main_html,
        },
        true,
    )
}

/// Generate the blog index page listing all posts (azlin docs shell).
pub fn generate_blog_index() -> String {
    // Get all blog posts, sorted by date (newest first)
    let mut posts = get_blog_list();
    posts.sort_by(|a, b| b.date.cmp(&a.date));

    let mut post_items = String::new();
    for post in &posts {
        let href = format!("{BLOG_PATH}/{}", post.file_name);
        let title = escape_html(&post.title);
        let excerpt = post_excerpt(post);
        post_items.push_str(&format!(
            // One destination per entry, and it looks like one: the heading
            // is a heading, the accent stone below it is the control. A
            // half-underlined title that happened to be clickable made the
            // reader guess which of the two to aim at.
            r#"        <article class="docs-list-item">
          <h3>{title}</h3>
          <p class="docs-meta">{date}</p>
          <p>{excerpt}</p>
          <a class="btn btn-primary docs-read-more" href="{href}">Read more &rarr;</a>
        </article>
"#,
            date = post.date,
        ));
    }

    let main_html = format!(
        r#"    <section class="docs-hero">
      <div class="container">
        <h1>Blog</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-list">
{post_items}        </div>
      </div>
    </section>"#
    );

    azlin_page(
        &AzlinPage {
            title: "Blog - Azul GUI framework".to_string(),
            active_nav: "blog",
            head_extra: String::new(),
            page_css: None,
            main_html,
        },
        true,
    )
}

/// Every page of the blog as (path of the file under the root of the site, html): the index at `blog`
/// and one page for each post at `blog/<post>`. The writer adds the twin `<path>/index.html`.
pub fn pages() -> Vec<(String, String)> {
    let mut out = vec![("blog".to_string(), generate_blog_index())];
    for post in get_blog_list() {
        out.push((format!("blog/{}", post.file_name), generate_blog_post_html(&post)));
    }
    out
}

/// The old address of each post and where it forwards to: `/ui/blog/<post>` to `/blog/<post>`. The
/// index (`/ui/blog` to `/blog`) is in `site_map.toml`.
pub fn legacy_redirects() -> Vec<(String, String)> {
    get_blog_list()
        .iter()
        .map(|post| (format!("{LEGACY_PATH}/{}", post.file_name), format!("{BLOG_PATH}/{}", post.file_name)))
        .collect()
}

#[cfg(test)]
#[path = "blog_test.rs"]
mod blog_test;
