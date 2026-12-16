// Tests of blog.rs. This file is the body of the module `blog_test`.

use super::*;

const ID: &str = "aqz-KE-bpKQ";

fn page(markdown: &str) -> String {
    generate_blog_post_html(&blog_post_from_md("2026-01-01-test-post.md", markdown))
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

// ---- videos --------------------------------------------------------------------------------

fn one_video(markdown: &str) -> String {
    let html = page(markdown);
    // a YouTube video is a facade: the page holds no frame and no address of the player until the visitor clicks
    assert_eq!(count(&html, "<iframe"), 0, "no frame in {markdown:?}");
    assert_eq!(count(&html, "<figure class=\"fl-embed fl-embed-facade\""), 1);
    assert_eq!(count(&html, "<button type=\"button\" class=\"fl-embed-play\">"), 1);
    assert!(!html.contains("AZEMBED"), "a token is left");
    assert!(!html.contains("raw HTML omitted"), "the renderer dropped markup");
    assert!(html.contains(&format!(" data-id=\"{ID}\"")), "no id of the video");
    assert!(!html.contains("youtube-nocookie.com"), "the host of the frame is in the page before the click");
    // the script that opens it is in the head, once
    assert_eq!(count(&html, "<script src=\"/embed.js\" defer></script>"), 1);
    html
}

#[test]
fn a_link_on_a_line_of_its_own_becomes_a_frame() {
    let html = one_video(&format!("# T\n\nBefore.\n\nhttps://www.youtube.com/watch?v={ID}\n\nAfter.\n"));
    // the first paragraph carries the initial: `<span class="dropcap">B</span>efore.`
    assert!(html.contains("efore.</p>") && html.contains("<p>After.</p>"));
    assert!(!html.contains("<p><figure"), "a figure inside a paragraph");
}

#[test]
fn the_image_form_becomes_a_frame() {
    let html = one_video(&format!("# T\n\n![The demo](https://youtu.be/{ID}?t=1m30s)\n"));
    assert!(html.contains(" data-title=\"The demo\""));
    assert!(html.contains(" data-start=\"90\""));
}

#[test]
fn the_iframe_of_the_embed_dialog_becomes_a_frame() {
    let dialog = format!(
        "<iframe width=\"560\" height=\"315\" src=\"https://www.youtube.com/embed/{ID}?si=abcdEFGH12345678\" \
         title=\"YouTube video player\" frameborder=\"0\" allow=\"accelerometer; autoplay; clipboard-write; \
         encrypted-media; gyroscope; picture-in-picture; web-share\" referrerpolicy=\"strict-origin-when-cross-origin\" \
         allowfullscreen></iframe>"
    );
    let html = one_video(&format!("# T\n\n{dialog}\n"));
    // the attributes of the dialog are not passed on: the permissions it asked for, the size and the old frameborder
    let figure = &html[html.find("<figure class=\"fl-embed").unwrap()..html.find("</figure>").unwrap()];
    for passed in ["accelerometer", "clipboard-write", "gyroscope", "web-share", "width=", "height=", "frameborder"] {
        assert!(!figure.contains(passed), "{passed} in {figure}");
    }
    assert!(figure.contains(" data-title=\"YouTube video player\""));
}

#[test]
fn a_vimeo_link_becomes_a_frame() {
    let html = page("# T\n\nhttps://vimeo.com/76979871\n");
    assert_eq!(count(&html, "<iframe"), 1);
    assert!(html.contains("src=\"https://player.vimeo.com/video/76979871?dnt=1\""));
}

#[test]
fn the_frame_keeps_the_ascii_quotes_next_to_german_text() {
    let html = one_video(&format!("# T\n\nEin \"Wort\".\n\nhttps://youtu.be/{ID}\n"));
    assert!(html.contains("\u{201E}Wort\u{201C}"));
    // the markup of the facade keeps its ascii quotes
    assert!(html.contains("<button type=\"button\" class=\"fl-embed-play\">") && html.contains(" data-provider=\"youtube\""));
}

#[test]
fn a_post_with_videos_carries_the_rules_of_the_frame_and_one_without_does_not() {
    let with = page(&format!("# T\n\nhttps://youtu.be/{ID}\n"));
    assert!(with.contains(".fl-embed-frame {"));
    let without = page("# T\n\nText only.\n");
    assert!(!without.contains(".fl-embed-frame {"));
}

#[test]
fn four_videos_make_four_boxes_in_order() {
    let html = page(&format!(
        "# T\n\nhttps://youtu.be/aaaaaaaaaaa\n\n![x](https://youtu.be/bbbbbbbbbbb)\n\n\
         <iframe src=\"https://www.youtube.com/embed/ccccccccccc\"></iframe>\n\nhttps://vimeo.com/123\n"
    ));
    assert_eq!(count(&html, "<figure class=\"fl-embed"), 4);
    // three YouTube facades and the frame of the Vimeo video
    assert_eq!(count(&html, "<iframe"), 1);
    assert_eq!(count(&html, "<figure class=\"fl-embed fl-embed-facade\""), 3, "{html}");
    assert_eq!(count(&html, "<script src=\"/embed.js\" defer></script>"), 1, "one script for three facades");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("no {needle}"));
    assert!(at("aaaaaaaaaaa") < at("bbbbbbbbbbb") && at("bbbbbbbbbbb") < at("ccccccccccc") && at("ccccccccccc") < at("vimeo.com/video/123"));
}

#[test]
fn a_post_with_only_a_vimeo_video_carries_no_script_of_the_facade() {
    let html = page("# T\n\nhttps://vimeo.com/76979871\n");
    assert_eq!(count(&html, "<iframe"), 1);
    assert!(!html.contains("/embed.js"), "{html}");
    assert!(page("# T\n\nText only.\n").find("/embed.js").is_none());
}

#[test]
fn a_table_of_a_post_stands_in_a_box_that_scrolls_inside_the_column() {
    let html = page("# T\n\nText.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
    assert_eq!(count(&html, "<div class=\"docs-table\"><table>"), 1, "{html}");
    assert_eq!(count(&html, "</table></div>"), 1);
}

#[test]
fn text_in_a_code_fence_is_not_a_video() {
    let html = page(&format!("# T\n\n```html\n<iframe src=\"https://www.youtube.com/embed/{ID}\"></iframe>\n```\n"));
    assert_eq!(count(&html, "<figure"), 0);
    assert!(html.contains("&lt;iframe"));
}

#[test]
#[should_panic(expected = "not allowed")]
fn an_iframe_of_another_host_stops_the_build() {
    page("# T\n\n<iframe src=\"https://evil.example/frame\"></iframe>\n");
}

#[test]
#[should_panic(expected = "2026-01-01-test-post.md")]
fn the_message_names_the_post() {
    page("# T\n\n<iframe src=\"https://evil.example/frame\"></iframe>\n");
}

// ---- the form at the end of a post -------------------------------------------------------------

#[test]
fn show_email_true_adds_the_form_for_the_blog_after_the_text() {
    let html = page("---\nshow-email: true\n---\n# T\n\nText of the post.\n");
    assert_eq!(count(&html, "<section class=\"fl-notify-inline\""), 1);
    assert!(html.contains("name=\"product\" value=\"blog\""));
    assert!(html.contains("href=\"/notify.css\"") && html.contains("src=\"/notify.js\""));
    assert!(html.contains(notify::PRIVACY_BLOG));
    let at = |needle: &str| html.find(needle).unwrap();
    assert!(at("ext of the post.") < at("fl-notify-inline") && at("fl-notify-inline") < at("Back to blog"));
}

#[test]
fn show_email_with_a_product_uses_that_product() {
    let map = SiteMap::embedded();
    let product = map.products.iter().find(|p| p.beta).expect("a beta product").id.clone();
    let html = page(&format!("---\nshow-email: {product}\n---\n# T\n\nText.\n"));
    assert!(html.contains(&format!("name=\"product\" value=\"{product}\"")));
    assert!(html.contains(notify::PRIVACY_PRODUCT));
}

#[test]
fn a_post_without_show_email_has_no_form_and_no_script() {
    for markdown in ["# T\n\nText.\n", "---\nshow-email: false\n---\n# T\n\nText.\n"] {
        let html = page(markdown);
        // flora.css carries the rules of the banner button, so the class name alone proves nothing
        assert!(!html.contains("src=\"/notify.js\"") && !html.contains("<form class=\"fl-notify-form\""), "{markdown:?}");
    }
}

#[test]
fn the_form_and_a_video_together() {
    let html = page(&format!("---\nshow-email: true\n---\n# T\n\nhttps://youtu.be/{ID}\n\nText.\n"));
    assert_eq!(count(&html, "<figure class=\"fl-embed fl-embed-facade\""), 1);
    assert_eq!(count(&html, "<form class=\"fl-notify-form\""), 1);
}

#[test]
#[should_panic(expected = "unknown key")]
fn a_header_with_a_typo_stops_the_build() {
    page("---\nshow-mail: true\n---\n# T\n");
}

#[test]
fn the_header_is_not_part_of_the_post() {
    let post = blog_post_from_md("2026-01-01-test-post.md", "---\nshow-email: true\n---\n# The Title\n\nText.\n");
    assert_eq!(post.title, "The Title");
    assert_eq!(post.show_email.as_deref(), Some("blog"));
    assert!(!post.content.contains("show-email"));
}

// ---- the address -------------------------------------------------------------------------------

/// True when the first ten characters of `text` are a date `YYYY-MM-DD`.
fn starts_with_a_date(text: &str) -> bool {
    text.get(..10).is_some_and(is_date)
}

#[test]
fn the_blog_is_a_page_of_the_root_with_its_posts_below_it_and_no_pill_is_lit() {
    let pages = pages();
    assert_eq!(pages[0].0, "blog");
    for post in get_blog_list() {
        assert!(pages.iter().any(|(path, _)| *path == format!("blog/{}", post.slug)), "{}", post.slug);
    }
    let index = &pages[0].1;
    for post in get_blog_list() {
        assert!(index.contains(&format!("href=\"/blog/{}\"", post.slug)), "{index}");
        assert!(!index.contains(&format!("{}.html", post.slug)), "a link of the blog has no .html: {index}");
    }
    for (path, html) in &pages {
        assert!(!html.contains("/ui/blog"), "{path}: a link into /ui");
        // listed below the FAQ and lit there, and no tab of a product is lit
        assert!(html.contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"), "{path}");
        assert!(!html.contains("aria-current=\"true\""), "{path}: a pill is lit");
        assert!(!html.contains("class=\"fl-beta\""), "{path}: the beta banner is the one of a product");
        // the neutral header: no color of a product on the page
        assert!(!html.contains("<html lang=\"en\" data-accent"), "{path}");
        assert_eq!(html.matches("<p class=\"dropcap-kanzlei ").count(), usize::from(path != "blog"), "{path}");
    }
    let post = &pages[1].1;
    assert!(post.contains("<a href=\"/blog\">&larr; Back to blog</a>"), "{post}");
}

#[test]
fn the_slug_is_the_name_of_the_file_without_its_date() {
    assert_eq!(slug_of("2025-12-13-hello-world").unwrap(), "hello-world");
    assert_eq!(slug_of("2026-01-01-test_post-2").unwrap(), "test_post-2");
    assert_eq!(slug_of("a-post-without-a-date").unwrap(), "a-post-without-a-date");
    assert_eq!(slug_of("2026-01-01").unwrap(), "2026-01-01", "a name that is only a date is its own address");
    assert_eq!(slug_of("2026-1-01-x").unwrap(), "2026-1-01-x", "not a date");
    for bad in ["2026-01-01-", "", "2026-01-01-a b", "2026-01-01-a/b", "2026-01-01-ä", "2026-01-01-a.b"] {
        assert!(slug_of(bad).is_err(), "{bad:?} makes an address");
    }
    assert_eq!(split_file_name("2025-12-13-hello-world"), (Some("2025-12-13"), "hello-world"));
    assert_eq!(split_file_name("hello"), (None, "hello"));
}

#[test]
fn every_blog_address_is_dateless_and_the_hello_world_post_is_at_blog_hello_world() {
    let posts = get_blog_list();
    assert!(posts.iter().any(|p| p.slug == "hello-world"));
    let hello = posts.iter().find(|p| p.file_name == "2025-12-13-hello-world").unwrap();
    assert_eq!(post_path(hello), "/blog/hello-world");
    assert_eq!(hello.date, "2025-12-13", "the date still comes from the file name");
    for post in &posts {
        assert!(!starts_with_a_date(&post.slug), "{}: the address starts with a date", post.slug);
        assert!(!post_path(post).contains(&post.date), "{}", post_path(post));
    }
    for (path, _) in pages() {
        let name = path.strip_prefix("blog/").unwrap_or("");
        assert!(!starts_with_a_date(name), "{path} is a page with a date in its address");
    }
    let index = generate_blog_index();
    for post in &posts {
        assert!(index.contains(&format!("href=\"/blog/{}\"", post.slug)), "{index}");
        assert!(!index.contains(&post.file_name), "the index links the old address of {}", post.file_name);
    }
}

#[test]
fn the_pages_of_the_blog_are_written_at_the_dateless_address() {
    let paths: Vec<String> = pages().into_iter().map(|(path, _)| path).collect();
    assert_eq!(paths, ["blog", "blog/hello-world"]);
}

#[test]
fn two_posts_with_one_slug_stop_the_build() {
    let a = blog_post_from_md("2025-01-01-news.md", "# A\n");
    let b = blog_post_from_md("2026-02-02-news.md", "# B\n");
    let Err(panic) = std::panic::catch_unwind(|| checked(vec![a, b])) else {
        panic!("two posts with one slug were accepted");
    };
    let text = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(text.contains("2025-01-01-news.md") && text.contains("2026-02-02-news.md") && text.contains("/blog/news"), "{text}");
}

#[test]
fn the_old_addresses_of_the_posts_forward_to_the_new_ones() {
    let redirects = legacy_redirects();
    // each post has its address below /ui and its dated address below /blog
    assert_eq!(redirects.len(), 2 * get_blog_list().len());
    for post in get_blog_list() {
        let to = format!("/blog/{}", post.slug);
        assert!(redirects.contains(&(format!("/ui/blog/{}", post.file_name), to.clone())), "{redirects:?}");
        assert!(redirects.contains(&(format!("/blog/{}", post.file_name), to)), "{redirects:?}");
    }
    assert!(redirects.contains(&("/blog/2025-12-13-hello-world".to_string(), "/blog/hello-world".to_string())));
    // no address is the target of a redirect and a page at once
    let pages: Vec<String> = pages().into_iter().map(|(path, _)| format!("/{path}")).collect();
    for (from, to) in &redirects {
        assert!(!pages.contains(from), "{from} is a page and a redirect");
        assert!(pages.contains(to), "{from} forwards to {to}, which is no page");
    }
    // the index is forwarded by the site map
    let map = SiteMap::embedded();
    assert!(map.redirects.iter().any(|r| r.from == "/ui/blog" && r.to == "/blog"));
    assert_eq!(LEGACY_PATH, "/ui/blog");
    assert_eq!(BLOG_PATH, "/blog");
}

#[test]
fn a_post_without_a_date_has_no_dated_address_to_forward() {
    let post = blog_post_from_md("plain-post.md", "# T\n");
    assert_eq!((post.slug.as_str(), post.date.as_str()), ("plain-post", "Unknown"));
    assert_eq!(post_path(&post), "/blog/plain-post");
}

#[test]
fn the_sitemap_lists_the_posts_at_their_address_and_not_the_pages_that_forward() {
    let dir = tempfile::tempdir().unwrap();
    let blog = dir.path().join("blog");
    // the pages of the blog and the small pages of the dated addresses, each at both of its files
    let forwarding = legacy_redirects().into_iter().map(|(from, _)| from).filter(|from| from.starts_with("/blog/"));
    let posts = pages().into_iter().map(|(path, _)| format!("/{path}"));
    for path in forwarding.chain(posts) {
        let name = path.trim_start_matches('/');
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
        std::fs::write(dir.path().join(name).join("index.html"), "x").unwrap();
        std::fs::write(dir.path().join(format!("{name}.html")), "x").unwrap();
    }
    assert!(blog.join("2025-12-13-hello-world").join("index.html").is_file(), "the dated page is there");
    assert_eq!(listed_paths(&blog), ["/blog/hello-world"]);
}

// ---- the line under the title ------------------------------------------------------------------

#[test]
fn the_hello_world_post_names_its_author_and_its_date_under_the_title() {
    let post = get_blog_list().into_iter().find(|p| p.slug == "hello-world").unwrap();
    assert_eq!(post.author.as_deref(), Some("Felix Schütt"));
    assert_eq!(post.title, "Hello World - First Blog Post");
    assert!(!post.content.contains("author:"), "the header is not part of the text");
    let html = generate_blog_post_html(&post);
    assert!(html.contains("<h1>Hello World - First Blog Post</h1>\n<p class=\"docs-meta\"><span class=\"docs-author\">Felix Schütt</span> &middot; <time datetime=\"2025-12-13\">2025-12-13</time></p>"), "{html}");
    assert!(html.contains("<meta name=\"author\" content=\"Felix Schütt\">"));
    // the title and the line under it stand centred over the text, as on the title page of a book; the list of posts is no title page
    assert!(html.contains("<section class=\"docs-hero docs-hero-centred\">\n<div class=\"container\">\n<h1>Hello World"), "{html}");
    // the list of posts inlines the stylesheet, which names the class: the hero itself must not carry it
    assert!(!generate_blog_index().contains("<section class=\"docs-hero docs-hero-centred\">"));
    let index = generate_blog_index();
    assert!(index.contains("<p class=\"docs-meta\"><span class=\"docs-author\">Felix Schütt</span> &middot; <time datetime=\"2025-12-13\">2025-12-13</time></p>"), "{index}");
}

#[test]
fn a_post_without_an_author_shows_the_date_alone() {
    let html = page("# T\n\nText.\n");
    assert!(html.contains("<p class=\"docs-meta\"><time datetime=\"2026-01-01\">2026-01-01</time></p>"), "{html}");
    assert!(!html.contains("docs-author") && !html.contains("name=\"author\""));
    let undated = generate_blog_post_html(&blog_post_from_md("plain-post.md", "# T\n"));
    assert!(undated.contains("<p class=\"docs-meta\">Unknown</p>"), "{undated}");
}

#[test]
fn the_author_cannot_leave_its_place() {
    let html = page("---\nauthor: A <b>\"B\" & C\n---\n# T\n\nText.\n");
    assert!(html.contains("<span class=\"docs-author\">A &lt;b&gt;\"B\" &amp; C</span>"), "{html}");
    assert!(html.contains("<meta name=\"author\" content=\"A &lt;b&gt;&quot;B&quot; &amp; C\">"), "{html}");
    assert!(!html.contains("<b>\"B\""));
}

// ---- the index --------------------------------------------------------------------------------

#[test]
fn the_excerpt_skips_a_video_at_the_top() {
    let post = blog_post_from_md(
        "2026-01-01-test-post.md",
        &format!("# T\n\nhttps://youtu.be/{ID}\n\nThe first paragraph.\n\nThe second.\n"),
    );
    assert_eq!(post_excerpt(&post), "The first paragraph.");
}

#[test]
fn every_post_of_the_site_builds() {
    for post in get_blog_list() {
        let html = generate_blog_post_html(&post);
        assert!(!html.contains("AZEMBED"), "{}", post.file_name);
        assert!(!post_excerpt(&post).contains("AZEMBED"));
    }
    assert!(generate_blog_index().contains("Blog"));
}

// ---- pages for a visual check ----------------------------------------------------------------

const PREVIEW_POST: &str = "---\nshow-email: true\n---\n# A post with a video\n\n\
The text of a post comes first. It is long enough to wrap on a phone, so that the frame below it has a column to fit into, and the form at the end of the post has something above it.\n\n\
https://www.youtube.com/watch?v=aqz-KE-bpKQ\n\n\
A second paragraph follows the video.\n\n\
![The same video in the image form](https://youtu.be/aqz-KE-bpKQ?t=30)\n\n\
<iframe width=\"560\" height=\"315\" src=\"https://www.youtube.com/embed/aqz-KE-bpKQ?si=abcdEFGH12345678\" title=\"YouTube video player\" frameborder=\"0\" allow=\"accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share\" referrerpolicy=\"strict-origin-when-cross-origin\" allowfullscreen></iframe>\n\n\
https://vimeo.com/76979871\n\n\
The last paragraph of the post.\n";

/// The pages the screenshots are taken from, with the script and the styles they load, as
/// (file name, text). `worker` is the address the forms post to.
fn preview_pages(worker: &str) -> Vec<(&'static str, String)> {
    let config = notify::Config::parse(&format!(
        "worker_url = \"{worker}\"\nconsent_version = \"1\"\nprivacy_href = \"/privacy\"\n"
    ))
    .expect("settings");
    let post = |markdown: &str| generate_blog_post_with(&blog_post_from_md("2026-01-01-preview.md", markdown), &config);
    vec![
        ("blog_video_and_form.html", post(PREVIEW_POST)),
        ("blog_form_only.html", post("---\nshow-email: true\n---\n# A post\n\nText of the post.\n")),
        ("blog_video_only.html", post(&PREVIEW_POST.replace("show-email: true", "show-email: false"))),
        ("notify.html", notify::page_html(&config, &SiteMap::embedded())),
        ("notify.css", include_str!("../../templates/notify.css").to_string()),
        ("notify.js", include_str!("../../templates/notify.js").to_string()),
        ("popover.html", notify::popover_html(&config, &SiteMap::embedded())),
    ]
}

/// The preview pages hold what the screenshots are meant to show. With `NOTIFY_PREVIEW_DIR` set, the
/// test also writes them there, for a visual check:
/// `NOTIFY_PREVIEW_DIR=<dir> NOTIFY_PREVIEW_WORKER=http://127.0.0.1:8802 cargo test -r -p azul-doc --bins -- preview_pages`
#[test]
fn the_preview_pages_show_what_the_screenshots_are_for() {
    let worker = std::env::var("NOTIFY_PREVIEW_WORKER").unwrap_or_default();
    let pages = preview_pages(&worker);
    let get = |name: &str| &pages.iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no page {name}")).1;
    let both = get("blog_video_and_form.html");
    assert_eq!(count(both, "<figure class=\"fl-embed"), 4, "four boxes");
    assert_eq!(count(both, "<form class=\"fl-notify-form\""), 1, "one form");
    let form = get("blog_form_only.html");
    assert_eq!(count(form, "<form class=\"fl-notify-form\""), 1);
    assert_eq!(count(form, "<figure"), 0, "no box in the post without a video");
    let video = get("blog_video_only.html");
    assert_eq!(count(video, "<figure class=\"fl-embed"), 4);
    assert_eq!(count(video, "<form class=\"fl-notify-form\""), 0, "no form in the post without show-email");
    assert!(get("notify.html").contains("<form class=\"fl-notify-form\""), "the form page has its form");
    assert!(get("popover.html").contains("id=\"notify-pop\""), "the popover");
    assert!(!get("notify.js").is_empty() && !get("notify.css").is_empty());

    if let Ok(dir) = std::env::var("NOTIFY_PREVIEW_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, text) in &pages {
            std::fs::write(dir.join(name), text).unwrap();
        }
    }
}

#[test]
fn the_pages_of_the_blog_carry_the_orb_with_the_wheel_in_both_sockets_and_no_other_page_does() {
    let post = page("# T\n\nText.\n");
    let index = generate_blog_index();
    for (what, html) in [("post", &post), ("index", &index)] {
        for prefix in ["orb-h-", "orb-m-"] {
            for id in ["b", "c", "blue", "wheel"] {
                assert_eq!(count(html, &format!("id=\"{prefix}{id}\"")), 1, "{what}: {prefix}{id}");
            }
            assert_eq!(count(html, &format!("<use href=\"#{prefix}wheel\"")), 30, "{what}: the copies of the wheel in {prefix}");
        }
        assert!(html.contains("fill=\"#dcc17c\""), "{what}: the wheel is gold where it was white");
        assert!(!html.contains("id=\"orb-h-a\""), "{what}: the blue disc of the logo is not in the blog orb");
    }
    // the orb of a product page has its own color and no wheel
    let product = crate::docgen::azlin_nav("workspace");
    assert!(!product.contains("wheel") && product.contains("id=\"orb-h-a\""));
}
