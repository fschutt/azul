use std::path::Path;

use super::*;
use crate::docgen::absolute_url;

fn one(html: &str) -> Vec<String> {
    lint_page(html)
}

#[test]
fn a_link_with_the_full_address_of_the_site_is_found() {
    let found = one("<p><a href=\"https://azul.rs/ui/guide\">Guide</a></p>");
    assert_eq!(found, ["line 1: <a href=\"https://azul.rs/ui/guide\">"]);
}

#[test]
fn a_root_relative_link_passes() {
    assert!(one("<a href=\"/ui/guide\">Guide</a><img src=\"/ui/images/x.png\">").is_empty());
}

#[test]
fn the_front_page_and_a_query_or_a_fragment_count_as_the_site() {
    for url in [
        "https://azul.rs",
        "https://azul.rs/",
        "https://azul.rs#top",
        "https://azul.rs?x=1",
    ] {
        assert_eq!(one(&format!("<a href=\"{url}\">x</a>")).len(), 1, "{url}");
    }
}

#[test]
fn another_site_whose_name_starts_the_same_passes() {
    assert!(one("<a href=\"https://azul.rs.example.org/x\">x</a>").is_empty());
    assert!(one("<a href=\"https://github.com/fschutt/azul\">x</a>").is_empty());
}

#[test]
fn images_scripts_stylesheets_and_icons_are_found() {
    let html = "<img src='https://azul.rs/a.png'>\n\
                <script src=\"https://azul.rs/a.js\" defer></script>\n\
                <link rel=\"stylesheet\" href=\"https://azul.rs/a.css\">\n\
                <link rel=\"icon\" href=\"https://azul.rs/a.ico\">";
    let found = one(html);
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(found[1].starts_with("line 2: <script src="), "{found:?}");
}

#[test]
fn a_srcset_with_one_full_address_is_found() {
    assert_eq!(
        one("<img srcset=\"/a.png 1x, https://azul.rs/b.png 2x\">").len(),
        1
    );
}

#[test]
fn the_canonical_and_the_alternate_link_may_name_the_site() {
    let html = "<link rel=\"canonical\" href=\"https://azul.rs/ui/guide\">\n\
                <link rel=\"alternate\" type=\"application/rss+xml\" href=\"https://azul.rs/feed.xml\">\n\
                <link href=\"https://azul.rs/ui/guide\" rel=\"canonical\">";
    assert!(one(html).is_empty());
}

#[test]
fn the_social_cards_may_name_the_site() {
    let html = "<meta property=\"og:url\" content=\"https://azul.rs/\">\
                <meta name=\"twitter:image\" content=\"https://azul.rs/card.png\">";
    assert!(one(html).is_empty());
}

#[test]
fn text_that_readers_copy_is_not_markup() {
    let html = "<pre><code>curl -O https://azul.rs/ui/release/0.2.0/azul.h</code></pre>\
                <p>See https://azul.rs/ui/guide.</p>";
    assert!(one(html).is_empty());
}

#[test]
fn the_text_of_a_script_is_not_markup_but_its_tag_is() {
    let html = "<script>var url = '<a href=\"https://azul.rs/x\">';\nif (a < b) {}</script>\
                <script src=\"https://azul.rs/x.js\"></script>";
    let found = one(html);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("x.js"), "{found:?}");
}

#[test]
fn a_page_names_its_tags_by_line() {
    let found = one("<p>a</p>\n<p>b</p>\n<a href=\"https://azul.rs/x\">c</a>");
    assert_eq!(found, ["line 3: <a href=\"https://azul.rs/x\">"]);
}

#[test]
fn the_lint_reads_every_html_page_under_the_root_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let write = |rel: &str, text: &str| {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("index.html", "<a href=\"/ui/\">ok</a>");
    write(
        "ui/guide/dom.html",
        "<a href=\"https://azul.rs/ui/guide\">bad</a>",
    );
    write("ui/llms.txt", "https://azul.rs/ui/guide");
    write("sitemap.xml", "<loc>https://azul.rs/</loc>");
    let found = lint(dir.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("ui/guide/dom.html: 1 tag(s), first: line 1: <a href="),
        "{found:?}"
    );
}

#[test]
fn a_site_path_is_its_address_without_the_host() {
    assert_eq!(site_relative("https://azul.rs/ui/guide"), "/ui/guide");
    assert_eq!(site_relative("https://azul.rs"), "/");
    assert_eq!(
        site_relative("https://azul.rs/ui/guide#dom"),
        "/ui/guide#dom"
    );
    assert_eq!(site_relative("/ui/guide"), "/ui/guide");
    assert_eq!(
        site_relative("https://github.com/x"),
        "https://github.com/x"
    );
    assert_eq!(
        site_relative("https://azul.rs.example.org/"),
        "https://azul.rs.example.org/"
    );
}

#[test]
fn a_command_names_the_site_in_full() {
    assert_eq!(
        absolute_url("/ui/release/0.2.0/a.h"),
        "https://azul.rs/ui/release/0.2.0/a.h"
    );
    assert_eq!(absolute_url("https://github.com/x"), "https://github.com/x");
    assert_eq!(absolute_url("//cdn.example.org/x"), "//cdn.example.org/x");
}

#[test]
fn the_line_numbers_are_those_of_the_page_even_after_a_long_script() {
    let html = "<script>\nvar a;\nvar b;\n</script>\n<a href=\"https://azul.rs/x\">c</a>";
    assert_eq!(one(html), ["line 5: <a href=\"https://azul.rs/x\">"]);
}
