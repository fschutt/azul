use comrak::options::{Extension, Parse, Plugins, Render, RenderPlugins};

use super::{azlin_page, AzlinPage};

use super::{blog_header, embed, notify, site_map::SiteMap};

/// The address of the blog. It is a page of the site root and belongs to no product. The posts are
/// `/blog/<slug>`: the name of the file of the post without the date in front of it, so a post keeps its
/// address when its date is corrected. The old addresses `/ui/blog/...` and the dated ones `/blog/<date>-<slug>`
/// forward here (see [`legacy_redirects`]).
pub const BLOG_PATH: &str = "/blog";

/// The address the blog had when it was a page of the UI Framework.
pub const LEGACY_PATH: &str = "/ui/blog";

/// Blog post information structure
pub struct BlogPost {
    /// Title for the post (extracted from first H1 or filename)
    pub title: String,
    /// The name of the .md file without `.md`: `YYYY-MM-DD-slug`. Older addresses of the post carry it.
    pub file_name: String,
    /// The address of the post below the blog: the file name without the date (`/blog/<slug>`).
    pub slug: String,
    /// Date of the post (extracted from filename: YYYY-MM-DD-slug.md)
    pub date: String,
    /// The author of the post, as the header names them (`author: Felix Schütt`), shown with the date.
    pub author: Option<String>,
    /// Raw markdown content, without the header
    pub content: String,
    /// The product of the "Get notified" form at the end of the post (`blog` for the posts
    /// themselves), when the header says `show-email`. See `blog_header`.
    pub show_email: Option<String>,
}

/// True for a date written `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10 && bytes.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() })
}

/// The date and the slug of a file name `YYYY-MM-DD-slug`. A name without the date in front of it is its own slug.
fn split_file_name(file_name: &str) -> (Option<&str>, &str) {
    let date = file_name.get(..10).filter(|d| is_date(d));
    match date {
        Some(date) if file_name.len() == 10 => (Some(date), file_name),
        Some(date) if file_name.as_bytes()[10] == b'-' => (Some(date), &file_name[11..]),
        _ => (None, file_name),
    }
}

/// The slug of a post: the file name without the date. An address is made of letters, digits, `-` and `_`.
fn slug_of(file_name: &str) -> Result<String, String> {
    let (_, slug) = split_file_name(file_name);
    if slug.is_empty() || !slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err(format!("`{file_name}` makes no address: use letters, digits, `-` and `_` after the date"));
    }
    Ok(slug.to_string())
}

/// Create a BlogPost from a markdown file path, content
///
/// A malformed header stops the build: a post that silently lost its form would go live without it.
fn blog_post_from_md(md_filename: &str, content: &str) -> BlogPost {
    // Expected format: YYYY-MM-DD-slug.md
    let file_name = md_filename.trim_end_matches(".md").to_string();
    let (header, content) = blog_header::split(content, &SiteMap::embedded())
        .unwrap_or_else(|problem| panic!("doc/blog/{file_name}.md: {problem}"));
    let slug = slug_of(&file_name).unwrap_or_else(|problem| panic!("doc/blog/{file_name}.md: {problem}"));

    // The date is the start of the file name
    let date = split_file_name(&file_name).0.unwrap_or("Unknown").to_string();

    // Extract title from first H1 header in content
    let title = content
        .lines()
        .find(|line| line.starts_with("# "))
        .map(|line| line.trim_start_matches("# ").to_string())
        .unwrap_or_else(|| slug.replace('-', " "));

    BlogPost {
        title,
        file_name,
        slug,
        date,
        author: header.author,
        content: content.to_string(),
        show_email: header.show_email,
    }
}

/// The address of a post, from the root of the site.
pub fn post_path(post: &BlogPost) -> String {
    format!("{BLOG_PATH}/{}", post.slug)
}

/// The posts of the blog. Two posts with one slug would write one page over the other, so the build stops.
fn checked(posts: Vec<BlogPost>) -> Vec<BlogPost> {
    for (i, post) in posts.iter().enumerate() {
        if let Some(other) = posts[..i].iter().find(|p| p.slug == post.slug) {
            panic!("doc/blog/{}.md and doc/blog/{}.md have the address {}", other.file_name, post.file_name, post_path(post));
        }
    }
    posts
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
    checked(vec![blog_post_from_md(
        "2025-12-13-hello-world",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/blog/2025-12-13-hello-world.md"
        )),
    )])
}

/// Minimal HTML escape for text that came out of markdown source.
fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The same for the value of an attribute.
fn escape_attr(s: &str) -> String {
    escape_html(s).replace('"', "&quot;")
}

/// What the line under the title of a post says: the author and the date, `Felix Schütt · 2025-12-13`. A post with
/// no author names the date only.
fn byline_html(author: Option<&str>, date: &str) -> String {
    let when = if is_date(date) {
        format!("<time datetime=\"{date}\">{date}</time>")
    } else {
        escape_html(date)
    };
    match author {
        Some(author) => format!("<span class=\"docs-author\">{}</span> &middot; {when}", escape_html(author)),
        None => when,
    }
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
pub(super) fn render_markdown(content: &str) -> String {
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
    let byline = byline_html(post.author.as_deref(), &post.date);
    let author_meta = post
        .author
        .as_deref()
        .map(|author| format!("<meta name=\"author\" content=\"{}\">\n", escape_attr(author)))
        .unwrap_or_default();
    // The script that opens the facade of a YouTube video, for a post that has one.
    let video_script = if embed::needs_script(&videos) { format!("\n{}", embed::asset_tags()) } else { String::new() };

    let main_html = format!(
        r#"    <section class="docs-hero">
      <div class="container">
        <h1>{title}</h1>
        <p class="docs-meta">{byline}</p>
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
                "{author_meta}{}\n{}\n{}{video_script}",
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
        let href = post_path(post);
        let title = escape_html(&post.title);
        let excerpt = post_excerpt(post);
        post_items.push_str(&format!(
            // One destination per entry, and it looks like one: the heading
            // is a heading, the accent stone below it is the control. A
            // half-underlined title that happened to be clickable made the
            // reader guess which of the two to aim at.
            r#"        <article class="docs-list-item">
          <h3>{title}</h3>
          <p class="docs-meta">{byline}</p>
          <p>{excerpt}</p>
          <a class="btn btn-primary docs-read-more" href="{href}">Read more &rarr;</a>
        </article>
"#,
            byline = byline_html(post.author.as_deref(), &post.date),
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
/// and one page for each post at `blog/<slug>`. The writer adds the twin `<path>/index.html`.
pub fn pages() -> Vec<(String, String)> {
    let mut out = vec![("blog".to_string(), generate_blog_index())];
    for post in get_blog_list() {
        out.push((format!("blog/{}", post.slug), generate_blog_post_html(&post)));
    }
    out
}

/// The old addresses of each post and where they forward to, as (from, to). Each is written as a small page with a
/// refresh and the canonical link of the new address, so no old link dies:
/// - `/ui/blog/<file name>`, where the posts were when the blog was a page of the UI Framework,
/// - `/blog/<file name>`, where they were with the date in front. It is left out for a post that has no date.
///
/// The index (`/ui/blog` to `/blog`) is in `site_map.toml`.
pub fn legacy_redirects() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for post in get_blog_list() {
        let to = post_path(&post);
        out.push((format!("{LEGACY_PATH}/{}", post.file_name), to.clone()));
        if post.file_name != post.slug {
            out.push((format!("{BLOG_PATH}/{}", post.file_name), to));
        }
    }
    out
}

/// The pages below `blog_dir` (the folder `blog` of the written site) that the sitemap lists: the posts at their own
/// address. The index is listed by the site map, and the small pages that forward an old address are not pages.
pub fn listed_paths(blog_dir: &std::path::Path) -> Vec<String> {
    let forwarding: Vec<String> = legacy_redirects().into_iter().map(|(from, _)| from).collect();
    super::site_map::pages_in(blog_dir, BLOG_PATH)
        .into_iter()
        .filter(|path| path != &format!("{BLOG_PATH}/") && !forwarding.contains(path))
        .collect()
}

#[cfg(test)]
#[path = "blog_test.rs"]
mod blog_test;
