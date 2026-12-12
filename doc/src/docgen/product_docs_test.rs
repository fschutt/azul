use super::*;
use crate::docgen::site_map::SiteMap;

const GOOD: &str = "# Thing docs\n\n## First part\n\nSome text.\n\n```bash\n## not a heading\nthing --run\n```\n\n## Second part\n\n- a: b\n- c: d\n\n<!-- insert:extra -->\n";

fn no_inserts(name: &str) -> Result<String, String> {
    Err(format!("`{name}` is not known"))
}

#[test]
fn a_file_is_split_into_title_and_sections() {
    let parsed = parse(GOOD).unwrap();
    assert_eq!(parsed.title, "Thing docs");
    let ids: Vec<&str> = parsed.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["first-part", "second-part"]);
    assert!(parsed.sections[0].body.contains("## not a heading"));
}

#[test]
fn a_heading_inside_a_code_block_is_code() {
    let parsed = parse(GOOD).unwrap();
    assert_eq!(parsed.sections.len(), 2, "the `## ` line in the fence must not start a section");
}

#[test]
fn ids_are_lower_case_words_joined_by_one_dash() {
    assert_eq!(slug("Install and set up"), "install-and-set-up");
    assert_eq!(slug("  Data -- safety & more! "), "data-safety-more");
    assert_eq!(slug("S3: the interface"), "s3-the-interface");
    assert_eq!(slug("!!!"), "");
}

#[test]
fn a_second_level_of_headings_is_refused() {
    let text = GOOD.replace("Some text.", "### Detail\n\nSome text.");
    let err = parse(&text).unwrap_err();
    assert!(err.contains("one level of headings"), "{err}");
}

#[test]
fn a_second_title_is_refused() {
    let text = GOOD.replace("Some text.", "# Another title\n\nSome text.");
    assert!(parse(&text).unwrap_err().contains("one title"));
}

#[test]
fn text_before_the_first_section_is_refused() {
    // a line under the title is a subtitle, and a docs page has none
    let text = "# T\n\nA stray line.\n\n## One\n\nx\n";
    assert!(parse(text).unwrap_err().contains("before the first"));
}

#[test]
fn a_file_without_title_or_section_is_refused() {
    assert!(parse("").unwrap_err().contains("# Title"));
    assert!(parse("# T\n").unwrap_err().contains("no `## ` section"));
    assert!(parse("# T\n\nA subtitle.\n").unwrap_err().contains("before the first"));
}

#[test]
fn two_sections_with_the_same_id_are_refused() {
    let text = "# T\n\n## Same\n\nx\n\n## same!\n\ny\n";
    assert!(parse(text).unwrap_err().contains("listed twice"));
}

#[test]
fn a_page_lists_at_most_the_sections_max() {
    let mut text = String::from("# T\n\n");
    for n in 0..=SECTIONS_MAX {
        text.push_str(&format!("## Part {n}\n\nx\n\n"));
    }
    assert!(parse(&text).unwrap_err().contains("at most"));
}

#[test]
fn markers_are_found_in_order() {
    let text = "a\n<!-- insert:downloads -->\nb\n  <!-- insert:figure:disks -->  \n<!-- a comment -->\n";
    assert_eq!(markers(text), ["downloads", "figure:disks"]);
}

fn page(markdown: &str, resolve: &dyn Fn(&str) -> Result<String, String>) -> Result<String, String> {
    let map = SiteMap::embedded();
    let product = map.product("storage").unwrap();
    page_html(&Docs {
        product,
        page_id: "storage-docs",
        markdown,
        resolve,
    })
}

#[test]
fn an_insert_nobody_can_fill_fails_the_build() {
    let err = page(GOOD, &no_inserts).unwrap_err();
    assert!(err.contains("insert `extra`"), "{err}");
}

#[test]
fn the_contents_list_matches_the_headings_of_the_page() {
    let html = page(GOOD, &|_| Ok("<p id=\"made\">made</p>".to_string())).unwrap();
    let toc_start = html.find("<nav class=\"pd-toc\"").unwrap();
    let toc_end = html[toc_start..].find("</nav>").unwrap() + toc_start;
    let toc = &html[toc_start..toc_end];
    let links: Vec<&str> = toc.split("<a href=\"#").skip(1).map(|s| s.split('"').next().unwrap()).collect();
    assert_eq!(links, ["first-part", "second-part"]);
    let content = &html[html.find("<div class=\"docs-content pd-content\">").unwrap()..];
    for id in &links {
        assert!(content.contains(&format!("<h2 id=\"{id}\">")), "{id}");
    }
    assert_eq!(content.matches("<h2 ").count(), links.len(), "one h2 for every entry");
    assert!(!content.contains("<h3") && !content.contains("<h4"), "one level of headings");
}

#[test]
fn markdown_becomes_a_list_and_a_code_block_and_the_insert_is_filled() {
    let html = page(GOOD, &|_| Ok("<p id=\"made\">made</p>".to_string())).unwrap();
    assert!(html.contains("<li>a: b</li>"));
    assert!(!html.contains("<table"), "a docs page has no table of its own");
    assert!(html.contains("<pre><code class=\"language-bash\">"));
    assert!(html.contains("<p id=\"made\">made</p>"));
    assert!(!html.contains("<!-- insert:"), "every insert is replaced");
}

#[test]
fn the_page_wears_its_product() {
    let html = page(GOOD, &|_| Ok(String::new())).unwrap();
    assert!(html.contains("data-accent=\"pink\""), "the accent of the Storage Server");
    assert!(html.contains("Product still in Beta"), "the beta bar is the status of the product");
    assert!(html.contains("<body class=\"docs\">"));
    assert!(html.contains("<div class=\"docs-content pd-content\">"));
    // no line above the title, no subtitle under it, no small word above the contents list
    assert!(!html.contains("docs-eyebrow") && !html.contains("docs-lede") && !html.contains("pd-toc-title"));
    assert!(html.contains("<h1>Thing docs</h1>"));
    assert!(html.contains("<title>Thing docs - Azlin</title>"));
    // the docs tab of the product is the page that is lit in the navigation
    assert!(html.contains("href=\"/storage/docs\""));
    assert!(!html.contains("Status: planned"), "the beta bar says the status, the page does not");
}

#[test]
fn the_script_marks_the_section_in_view() {
    let html = page(GOOD, &|_| Ok(String::new())).unwrap();
    assert!(html.contains("IntersectionObserver"));
    assert!(html.contains("aria-current"));
}

#[test]
fn a_table_in_a_docs_file_is_refused_so_that_no_page_has_one_that_cannot_scroll() {
    for rule in ["|---|---|", "| --- | :---: |", "|:--|--:|", "a | b\n--|--"] {
        let (head, delimiter) = rule.rsplit_once('\n').unwrap_or(("| a | b |", rule));
        let text = GOOD.replace("- a: b\n- c: d", &format!("{head}\n{delimiter}\n| 1 | 2 |"));
        let err = parse(&text).unwrap_err();
        assert!(err.contains("no table") && err.contains("phone"), "{rule}: {err}");
    }
}

#[test]
fn a_rule_a_list_a_pipe_in_code_and_a_table_in_a_fence_are_no_table() {
    let text = "# T\n\n## One\n\n---\n\n- a | b\n\nSay `a | b` or `a --- b`.\n\n```text\n|---|---|\n```\n";
    assert!(parse(text).is_ok());
    let html = page(text, &|_| Ok(String::new())).unwrap();
    assert!(!html.contains("<table"), "the line in the fence stays text");
    assert!(html.contains("|---|---|"));
}

#[test]
fn an_entry_of_the_list_of_contents_links_to_the_id_and_escapes_the_title() {
    assert_eq!(toc_item_html("a-b", "A & <B>"), "<li><a href=\"#a-b\">A &amp; &lt;B&gt;</a></li>\n");
}

#[test]
fn a_section_has_the_id_of_the_entry_that_links_to_it() {
    assert_eq!(
        section_html("a-b", "A & B", "<p>x</p>\n"),
        "<section class=\"pd-section\" aria-labelledby=\"a-b\">\n<h2 id=\"a-b\">A &amp; B</h2>\n<p>x</p>\n</section>\n"
    );
}

#[test]
fn the_two_columns_hold_the_list_of_contents_and_the_sections() {
    assert_eq!(
        layout_html("<li>one</li>\n", "<section>s</section>\n"),
        "<div class=\"pd-layout\">\n<nav class=\"pd-toc\" aria-label=\"Contents\">\n<ol>\n<li>one</li>\n</ol>\n</nav>\n\
         <div class=\"docs-content pd-content\">\n<section>s</section>\n</div>\n</div>\n"
    );
}
