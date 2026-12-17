// Tests of dropcap.rs. This file is the body of the module `dropcap_test`.
use super::*;
use crate::docgen::site_map::{SiteMap, ACCENTS};
use crate::docgen::heading_scale_test::{be16, be32, be_i16, table, DOCS, FLORA};

const JUSTIFY: &str = include_str!("../../templates/docs-justify.js");

fn fonts() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts")
}

// ---- which paragraph ------------------------------------------------------------------------------------

#[test]
fn the_first_paragraph_gets_the_class_the_letter_and_the_color_of_the_product() {
    let (html, letter) = mark("<p>Reader opens books.</p>\n<p>Second paragraph.</p>", Some("green")).unwrap();
    assert_eq!(letter, 'R');
    assert_eq!(
        html,
        "<p class=\"has-dropcap dc-R\" data-accent=\"green\"><span class=\"dropcap\">R</span>eader opens books.</p>\n<p>Second paragraph.</p>"
    );
    let (plain, _) = mark("<p>Text.</p>", None).unwrap();
    assert_eq!(plain, "<p class=\"has-dropcap dc-T\"><span class=\"dropcap\">T</span>ext.</p>");
    assert!(!plain.contains("data-accent"), "a page of no product has the ultramarine");
}

#[test]
fn a_paragraph_in_a_quote_a_table_or_a_box_is_not_the_first_paragraph() {
    for wrapper in ["blockquote", "table", "form", "details", "figure"] {
        let html = format!("<{wrapper}><li><p>Inside.</p></li></{wrapper}>\n<p>Outside.</p>");
        let (out, letter) = mark(&html, None).unwrap();
        assert_eq!(letter, 'O', "{wrapper}: {out}");
        assert!(out.starts_with(&format!("<{wrapper}><li><p>Inside.</p>")), "{wrapper}: {out}");
    }
    let (out, letter) = mark("<div class=\"docs-box\"><p>In a box.</p></div><p>Plain text.</p>", None).unwrap();
    assert_eq!(letter, 'P', "{out}");
    assert!(out.contains("<div class=\"docs-box\"><p>In a box.</p></div>"), "{out}");
}

#[test]
fn only_the_paragraph_that_opens_the_text_gets_the_initial() {
    // the heading the text opens with may stand before it: `## Introduction`, the title of the first section
    assert_eq!(mark("<h2><a class=\"anchor\" id=\"intro\"></a>Introduction</h2>\n<p>The text.</p>", None).unwrap().1, 'T');
    assert_eq!(mark("<h2>A</h2>\n<h3>B</h3>\n<p>The text.</p>", None).unwrap().1, 'T');
    // a list, a nav, a grid of cards or a second h2 ends the opening: the paragraph after it is not first, and the page has none
    for ended in [
        "<ul><li>One</li></ul>\n<p>After a list.</p>",
        "<ol><li>One</li></ol>\n<p>After a list.</p>",
        "<nav class=\"release-jump\"><ul><li><a href=\"#demos\">Demos</a></li></ul></nav>\n<p>After the nav.</p>",
        "<div class=\"docs-card-grid\"><a class=\"docs-card\" href=\"/x\"><h4>Card</h4></a></div>\n<p>After the cards.</p>",
        "<h2>Install</h2>\n<pre><code>cargo run</code></pre>\n<h2>Use</h2>\n<p>After the second heading.</p>",
        "<section class=\"pd-section\"><h2>Run</h2>\n<ul><li>run</li></ul>\n</section>\n<section class=\"pd-section\"><h2>Watch</h2>\n<p>Watch it.</p></section>",
    ] {
        assert!(mark(ended, None).is_none(), "{ended}");
    }
    // inside a box a list ends nothing: only the level of the text counts
    assert_eq!(mark("<blockquote><ul><li>One</li></ul></blockquote>\n<p>Outside.</p>", None).unwrap().1, 'O');
}

/// The release page as its template writes it, with `notes` as the release notes and every other place empty.
fn release_page(notes: &str) -> String {
    let template = include_str!("../../templates/release-page.template.html");
    template
        .split("$$")
        .enumerate()
        .map(|(i, piece)| match (i % 2, piece) {
            (0, text) => text,
            (_, "releasenotes") => notes,
            _ => "",
        })
        .collect()
}

#[test]
fn the_release_page_opens_its_notes_with_the_initial_and_a_page_whose_notes_open_with_a_list_has_none() {
    let page = mark_main(&release_page("<p>This release is a slice.</p>"), "guide");
    assert!(page.contains("<div id='releasenotes' class='release-notes'>"), "the box of the notes is open");
    assert!(page.contains("<span class=\"dropcap\">T</span>his release is a slice.</p>"), "{page}");
    assert_eq!(page.matches("has-dropcap").count(), 1);
    // the paragraph under the cards is never first
    let listed = mark_main(&release_page("<ul><li>A fix.</li></ul>"), "guide");
    assert!(!listed.contains("dropcap"), "{listed}");
    assert!(listed.contains("<p>For detailed installation instructions please see the main"), "{listed}");
}

#[test]
fn the_paragraphs_of_a_section_and_of_an_app_wrapper_are_paragraphs_of_the_page() {
    let section = "<section class=\"pd-section\" aria-labelledby=\"a\">\n<h2 id=\"a\">A</h2>\n<p>Click Add.</p>\n</section>\n";
    let (out, letter) = mark(section, Some("pink")).unwrap();
    assert_eq!(letter, 'C');
    assert!(out.contains("<p class=\"has-dropcap dc-C\" data-accent=\"pink\"><span class=\"dropcap\">C</span>lick Add.</p>"), "{out}");
    let app = "<div class=\"app-copy app-docs\">\n<p>Launching opens two panes.</p></div>";
    assert_eq!(mark(app, None).unwrap().1, 'L');
    let readme = "<div class=\"app-readme\"><h1>Name</h1><p>The app.</p></div>";
    assert_eq!(mark(readme, None).unwrap().1, 'T');
}

#[test]
fn the_link_back_that_closes_the_text_never_has_an_initial() {
    // the shape of a docs page: sections, then the link that used to close it
    let mut parts = vec![
        "<section class=\"pd-section\"><h2 id=\"a\">A</h2>\n<p>Click Add a Book.</p>\n</section>\n".to_string(),
        "<section class=\"pd-section\"><h2 id=\"b\">B</h2>\n<p>Then read.</p>\n</section>\n".to_string(),
        "<p><a href=\"/apps/reader\">Reader</a></p>\n".to_string(),
    ];
    assert_eq!(mark_parts(&mut parts, Some("green")), Some('C'));
    assert!(parts[0].contains("dc-C") && !parts[1].contains("dropcap") && !parts[2].contains("dropcap"), "{parts:?}");
    // a text that has only the link has the link as its first paragraph, and the link starts with a capital: the
    // page generators do not write it any more (apps.rs), so this only shows what the rule is
    let mut only = vec!["<p><a href=\"/apps/reader\">Reader</a></p>".to_string()];
    assert_eq!(mark_parts(&mut only, None), Some('R'));
}

#[test]
fn the_first_part_with_a_paragraph_decides() {
    let mut parts = vec![
        "<h2>Only a heading</h2>\n".to_string(),
        "<section class=\"pd-section\"><p>Second part.</p></section>".to_string(),
        "<section class=\"pd-section\"><p>Third part.</p></section>".to_string(),
    ];
    assert_eq!(mark_parts(&mut parts, None), Some('S'));
    assert!(parts[1].contains("has-dropcap") && !parts[2].contains("dropcap"), "{parts:?}");
    // a part that opens with a list ends the opening of the text
    let mut listed = vec!["<h2>A heading</h2>\n<ul><li>Item</li></ul>".to_string(), "<p>Text.</p>".to_string()];
    assert_eq!(mark_parts(&mut listed, None), None);
    // a first paragraph that cannot have an initial stops the search: the next paragraph is not the first
    let mut refused = vec!["<p>lower case</p>".to_string(), "<p>Upper case</p>".to_string()];
    assert_eq!(mark_parts(&mut refused, None), None);
    assert!(!refused[1].contains("dropcap"), "{refused:?}");
}

#[test]
fn a_paragraph_with_a_picture_first_is_passed_over_and_one_that_opens_with_a_sign_has_none() {
    let (out, letter) = mark("<p><img src=\"a.png\" alt=\"\"></p>\n<p>The text.</p>", None).unwrap();
    assert_eq!(letter, 'T', "{out}");
    assert!(out.starts_with("<p><img src=\"a.png\" alt=\"\"></p>"), "{out}");
    for refused in [
        "<p>lower case start</p><p>Second</p>",
        "<p>3 steps follow.</p><p>Second</p>",
        "<p>&quot;Quoted&quot; start.</p><p>Second</p>",
        "<p>\u{00c4}rger beginnt.</p><p>Second</p>",
        "<p><img src=\"a.png\"> Text.</p><p>Second</p>",
        "<p></p><p>Second</p>",
    ] {
        assert!(mark(refused, None).is_none(), "{refused}");
    }
}

#[test]
fn the_capital_may_sit_inside_emphasis_a_link_or_code_and_the_initial_stands_before_the_tag() {
    // the letter leaves the wrapper and the rest of the word stays inside: the initial is a child of the paragraph
    let cases = [
        (
            "<p><em>WIP.</em> The flags.</p>",
            'W',
            "<p class=\"has-dropcap dc-W\"><span class=\"dropcap\">W</span><em>IP.</em> The flags.</p>",
        ),
        (
            "<p><code>AzBuilder</code> is a builder.</p>",
            'A',
            "<p class=\"has-dropcap dc-A\"><span class=\"dropcap\">A</span><code>zBuilder</code> is a builder.</p>",
        ),
        (
            "<p><a href=\"/ui/guide/dom\">DOM</a> showed how.</p>",
            'D',
            "<p class=\"has-dropcap dc-D\"><span class=\"dropcap\">D</span><a href=\"/ui/guide/dom\">OM</a> showed how.</p>",
        ),
        // two wrappers: the initial stands before the outer one
        (
            "<p><a href=\"/x\"><strong>Bold</strong></a> link.</p>",
            'B',
            "<p class=\"has-dropcap dc-B\"><span class=\"dropcap\">B</span><a href=\"/x\"><strong>old</strong></a> link.</p>",
        ),
        // the space between the paragraph and the wrapper stays before the initial
        (
            "<p>\n<i>Intro</i> text.</p>",
            'I',
            "<p class=\"has-dropcap dc-I\">\n<span class=\"dropcap\">I</span><i>ntro</i> text.</p>",
        ),
    ];
    for (html, letter, expected) in cases {
        let (out, found) = mark(html, None).unwrap_or_else(|| panic!("no initial in {html}"));
        assert_eq!(found, letter, "{html}");
        assert_eq!(out, expected, "{html}");
    }
    // a word of one letter leaves an empty wrapper behind the initial, and the stylesheet hides it
    let (out, _) = mark("<p><code>A</code> runs.</p>", None).unwrap();
    assert_eq!(out, "<p class=\"has-dropcap dc-A\"><span class=\"dropcap\">A</span><code></code> runs.</p>");
    assert!(DOCS.contains("p.has-dropcap > span.dropcap + :empty { display: none; }"));
    // lower case in code: no initial
    assert!(mark("<p><code>display: flex</code> lays out.</p>", None).is_none());
}

#[test]
fn a_paragraph_with_attributes_is_a_note_of_the_layout_and_is_passed_over() {
    let (out, letter) = mark("<p class=\"app-actions\">Web</p><p>Text.</p>", None).unwrap();
    assert_eq!(letter, 'T', "{out}");
    assert!(out.starts_with("<p class=\"app-actions\">Web</p>"), "{out}");
}

#[test]
fn a_comment_a_script_and_a_quoted_greater_than_do_not_confuse_the_scan() {
    let html = "<!-- <p>Not a paragraph</p> -->\n<script>var s = '<p>Nor this</p>';</script>\n<div data-x=\"a>b\"><p>In a box.</p></div>\n<p>Real text.</p>";
    let (out, letter) = mark(html, None).unwrap();
    assert_eq!(letter, 'R', "{out}");
    assert!(out.contains("<!-- <p>Not a paragraph</p> -->") && out.contains("<p>Nor this</p>"), "{out}");
}

#[test]
fn the_scan_ends_where_the_element_of_the_text_ends() {
    // `mark_main` hands over what follows the opening tag of the docs content: the closing tag ends the scan
    let main = "<section class=\"docs-body\"><div class=\"container\"><div class=\"docs-content\">\n<h2>Head</h2>\n<ul><li>x</li></ul>\n</div></div></section>\n<p>After the text.</p>";
    assert_eq!(mark_main(main, "guide"), main, "a paragraph outside the docs content has no initial");
    assert_eq!(mark_main("<main><p>No docs content.</p></main>", "guide"), "<main><p>No docs content.</p></main>");
}

#[test]
fn a_reference_page_with_the_wide_content_has_no_initial() {
    let main = "<div class=\"docs-content docs-wide\"><p>Dom construction.</p></div>";
    assert_eq!(mark_main(main, "api"), main);
}

#[test]
fn mark_main_marks_inside_the_docs_content_and_names_the_product_of_the_page() {
    let main = "<section class=\"docs-hero\"><h1>T</h1></section>\n<div class=\"docs-content\">\n<p>Welcome here.</p>\n<p>More.</p>\n</div>\n";
    let guide = mark_main(main, "guide");
    assert!(guide.contains("<p class=\"has-dropcap dc-W\" data-accent=\"blue\"><span class=\"dropcap\">W</span>elcome here.</p>"), "{guide}");
    assert_eq!(guide.matches("has-dropcap").count(), 1);
    assert!(guide.contains("<p>More.</p>"));
    // the blog belongs to no product: no data-accent, the ultramarine of `--fl-dropcap`
    let blog = mark_main(main, "blog");
    assert!(blog.contains("<p class=\"has-dropcap dc-W\"><span class=\"dropcap\">W</span>elcome"), "{blog}");
}

// ---- the color --------------------------------------------------------------------------------------------

#[test]
fn every_product_has_its_deep_color_and_the_ui_framework_and_a_page_of_no_product_ultramarine() {
    let with_apps = crate::docgen::apps::site_map();
    for (page, accent) in [
        ("guide", "blue"),
        ("overview", "blue"),
        ("workspace", "green"),
        ("app-passwords", "green"),
        ("storage-docs", "pink"),
        ("sdk-docs", "red"),
        ("ci-docs", "violet"),
        ("pages-proxy-docs", "black"),
        ("ci", "violet"),
        ("pages", "black"),
    ] {
        assert_eq!(accent_of(page).as_deref(), Some(accent), "{page}");
        assert_eq!(with_apps.product_of(page).map(|p| p.accent.as_str()), Some(accent), "{page}");
    }
    assert_eq!(accent_of("blog"), None, "the blog is no product");
    assert_eq!(accent_of("no-such-page"), None);
    // the paragraph carries the name of the product, and flora.css holds the color of that name in --dc-color: by
    // day the deep one, at night the lighter one
    assert!(DOCS.contains("p.has-dropcap[data-accent] span.dropcap { color: var(--dc-color); }"));
    assert!(DOCS.contains("color: var(--fl-dropcap);"), "ultramarine is the default");
    assert!(FLORA.contains("[data-accent] { --dc-color: var(--dc-day); }"));
    assert!(FLORA.contains(":root[data-theme=\"dark\"] [data-accent] { --dc-color: var(--dc-night); }"));
    assert!(FLORA.contains(":root:not([data-theme=\"light\"]) [data-accent] { --dc-color: var(--dc-night); }"));
    // every product has a hex pair for every screen and a P3 pair for the screens that have it
    let p3_block = FLORA
        .split("@supports (color: color(display-p3 1 0 0)) {")
        .find(|b| b.trim_start().starts_with(":root { --fl-dropcap: color(display-p3"))
        .expect("the P3 colors");
    let pair = |css: &str, accent: &str| -> (String, String) {
        let selector = format!("[data-accent=\"{accent}\"]");
        let line = css
            .lines()
            .find(|l| l.trim_start().starts_with(&selector) && l.contains("--dc-day:"))
            .unwrap_or_else(|| panic!("{accent}"));
        let value = |name: &str| line.split(name).nth(1).unwrap().split(';').next().unwrap().trim().to_string();
        (value("--dc-day:"), value("--dc-night:"))
    };
    for accent in ACCENTS {
        let (day, night) = pair(FLORA, accent);
        assert!(day.starts_with('#') && night.starts_with('#'), "{accent}: {day} {night}");
        let (day, night) = pair(p3_block, accent);
        let (day, night) = (p3(&day), p3(&night));
        // deep by day, lighter at night
        assert!(luminance(day) < 0.12, "{accent}: {day:?}");
        assert!(luminance(night) > 2.5 * luminance(day), "{accent}: {day:?} {night:?}");
    }
    // the UI Framework (blue) has the ultramarine of a page of no product
    let fl = |css: &str, selector: &str| -> String {
        let at = css.find(selector).unwrap_or_else(|| panic!("{selector}"));
        css[at..].split("--fl-dropcap:").nth(1).unwrap().split(';').next().unwrap().trim().to_string()
    };
    assert_eq!(pair(p3_block, "blue").0, fl(p3_block, ":root {"));
    assert_eq!(pair(p3_block, "blue").1, fl(p3_block, ":root[data-theme=\"dark\"]"));
    assert_eq!(pair(FLORA, "blue").0, fl(FLORA, "the ultramarine of the initial"));
    assert_eq!(pair(FLORA, "blue").1, fl(FLORA, ":root[data-theme=\"dark\"] { --fl-dropcap"));
    assert_eq!(pair(p3_block, "blue").0, "color(display-p3 0.095 0.058 0.725)");
}

/// The three numbers of `color(display-p3 r g b)`.
fn p3(css: &str) -> [f64; 3] {
    let inner = css.strip_prefix("color(display-p3 ").and_then(|c| c.strip_suffix(')')).unwrap_or_else(|| panic!("{css}"));
    let v: Vec<f64> = inner.split_whitespace().map(|n| n.parse().unwrap()).collect();
    [v[0], v[1], v[2]]
}

/// The relative luminance of a Display P3 color (Y of XYZ, D65).
fn luminance(c: [f64; 3]) -> f64 {
    let lin = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2289746 * lin(c[0]) + 0.6917385 * lin(c[1]) + 0.0792869 * lin(c[2])
}

// ---- the pages of the site ------------------------------------------------------------------------------

/// The part of a page that is shown: the head holds the stylesheet, which may name the markup.
fn body_of(html: &str) -> &str {
    &html[html.find("<body").unwrap_or(0)..]
}

fn initials(html: &str) -> usize {
    body_of(html).matches("<p class=\"has-dropcap ").count()
}

fn first_initial(html: &str) -> &str {
    let html = body_of(html);
    let at = html.find("<p class=\"has-dropcap ").unwrap_or_else(|| panic!("no initial"));
    &html[at..at + html[at..].find('>').unwrap() + 1]
}

/// The guide chapters that open with lower-case code (`display: flex`): their text is the owner's, so they have no initial.
static GUIDE_WITHOUT: [&str; 2] = ["layout/flex", "layout/grid"];

#[test]
fn every_guide_chapter_has_one_initial_in_blue_and_no_other_paragraph_has_one() {
    let mut without = Vec::new();
    for guide in crate::docgen::guide::get_guide_list() {
        let html = crate::docgen::guide::generate_guide_html(&guide, "0.2.0");
        match initials(&html) {
            0 => without.push(guide.file_name.clone()),
            1 => {
                let tag = first_initial(&html);
                assert!(tag.contains("data-accent=\"blue\""), "{}: {tag}", guide.file_name);
                // the initial is the first child of its paragraph, so it has the size of every other initial
                let after = &html[html.find(tag).unwrap() + tag.len()..];
                assert!(after.trim_start().starts_with("<span class=\"dropcap\">"), "{}: {}", guide.file_name, &after[..after.len().min(120)]);
                // the paragraph is in the text, not in the footer
                assert!(html.find(tag).unwrap() < html.find("<p class=\"docs-guide-meta\"").unwrap_or(usize::MAX), "{}", guide.file_name);
            }
            n => panic!("{}: {n} initials", guide.file_name),
        }
    }
    without.sort();
    assert_eq!(without, GUIDE_WITHOUT, "the chapters without an initial");
    // the chapter of the GUI builder opens with a name in code: the initial stands before the code
    let builder = crate::docgen::guide::get_guide_list()
        .into_iter()
        .find(|g| g.file_name == "architecture/gui-builder")
        .expect("the chapter of the GUI builder");
    let html = crate::docgen::guide::generate_guide_html(&builder, "0.2.0");
    assert!(html.contains("<span class=\"dropcap\">A</span><code>zBuilder</code>"), "{}", first_initial(&html));
}

#[test]
fn the_blog_has_the_ultramarine_initial_and_the_donate_page_the_blue_one() {
    for post in crate::docgen::blog::get_blog_list() {
        let html = crate::docgen::blog::generate_blog_post_html(&post);
        assert_eq!(initials(&html), 1, "{}", post.file_name);
        assert!(!first_initial(&html).contains("data-accent"), "{}: {}", post.file_name, first_initial(&html));
        assert!(body_of(&html).find("has-dropcap").unwrap() < html.find("Back to blog").unwrap());
    }
    let index = crate::docgen::blog::generate_blog_index();
    assert_eq!(initials(&index), 0, "the list of the posts has no text paragraph of its own");
    let donate = crate::docgen::donate::generate_donation_page(include_str!("../../../.github/FUNDING.yml")).unwrap();
    assert_eq!(initials(&donate), 1);
    assert!(first_initial(&donate).contains("data-accent=\"blue\""), "the donate page is a page of the UI Framework in the site map");
    assert!(donate.contains("<span class=\"dropcap\">T</span>hank you for considering a donation."), "{donate}");
}

#[test]
fn the_docs_of_storage_and_of_the_sdk_open_with_their_own_color_and_end_with_no_name() {
    let map = SiteMap::embedded();
    let content = crate::docgen::storage_pages::server::Content::parse(&crate::docgen::storage_pages::server::content_text()).unwrap();
    let storage = crate::docgen::storage_pages::docs::storage_docs_page(map.product("storage").unwrap(), &content).unwrap();
    assert_eq!(initials(&storage), 1);
    assert!(first_initial(&storage).contains("data-accent=\"pink\""), "{}", first_initial(&storage));
    // the initial is in the first section, before the second heading
    let storage = body_of(&storage);
    let sections: Vec<usize> = storage.match_indices("<section class=\"pd-section\"").map(|(i, _)| i).collect();
    let at = storage.find("has-dropcap").unwrap();
    assert!(sections.len() > 1 && at > sections[0] && at < sections[1], "{at} {sections:?}");
    let sdk = crate::docgen::storage_pages::docs::sdk_docs_page(map.product("sdk").unwrap()).unwrap();
    assert_eq!(initials(&sdk), 1);
    assert!(first_initial(&sdk).contains("data-accent=\"red\""), "{}", first_initial(&sdk));
}

#[test]
fn the_docs_of_an_app_open_in_the_color_of_the_workspace_and_have_no_trailing_name() {
    let map = crate::docgen::apps::site_map();
    let manifest = crate::dllgen::demo_apps::Manifest::embedded();
    let app = manifest.apps.iter().find(|a| a.package == "AzBuilder").expect("AzBuilder");
    let copy = crate::api::AppCopy {
        docs: vec![
            "Open the library to start.".to_string(),
            String::new(),
            "## Reading".to_string(),
            String::new(),
            "Click Add a Book.".to_string(),
        ],
        ..Default::default()
    };
    let html = crate::docgen::apps::docs_html(&map, app, None, &[], Some(&copy));
    assert_eq!(initials(&html), 1, "{html}");
    let tag = first_initial(&html);
    assert!(tag.contains("dc-O") && tag.contains("data-accent=\"green\""), "the intro is the first paragraph: {tag}");
    assert!(!html.contains("<p><a href=\"/apps/builder\">Builder</a></p>"), "the product name does not trail the page: {html}");
    // the way back to the page of the app is in the navigation: the flyover lists it and lights it
    assert!(html.contains("<li><a href=\"/apps/builder\" aria-current=\"page\">Builder</a></li>"), "{html}");
}

#[test]
fn the_line_breaker_leaves_the_paragraph_with_the_initial_to_css_and_nothing_else() {
    assert!(JUSTIFY.contains("!e.matches('p.has-dropcap')"));
    assert!(!JUSTIFY.contains("first-of-type"));
    assert!(!DOCS.contains("first-of-type") && !DOCS.contains("::first-letter"));
}

// ---- the geometry -----------------------------------------------------------------------------------------

/// A number of the stylesheet: the text after `name` up to the `;`.
fn css_number(css: &str, name: &str) -> f64 {
    let at = css.find(name).unwrap_or_else(|| panic!("{name} is not in the stylesheet")) + name.len();
    let rest = css[at..].trim_start();
    let end = rest.find(';').unwrap();
    rest[..end].trim().parse().unwrap_or_else(|_| panic!("{name}: {}", &rest[..end]))
}

/// The metrics of a font file in em: the ascent and the descent of its line box as a browser takes them
/// from `hhea`, and the cap height from `OS/2` (`None` for a font whose `OS/2` has no such field). The last
/// value is the top of the ink, from `head`.
fn metrics(path: &std::path::Path) -> (geometry::Face, f64) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let head = table(&d, "head");
    let upm = be16(head, 18) as f64;
    let y_max = f64::from(be_i16(head, 42)) / upm;
    let hhea = table(&d, "hhea");
    let ascent = f64::from(be_i16(hhea, 4)) / upm;
    let descent = -f64::from(be_i16(hhea, 6)) / upm;
    let os2 = table(&d, "OS/2");
    let cap = if be16(os2, 0) >= 2 { f64::from(be_i16(os2, 88)) / upm } else { 0.0 };
    (geometry::Face { ascent, descent, cap }, y_max)
}

/// The ink of a capital of a font file, its lowest and its highest point in em: the `cmap`, `loca` and `glyf` of the file.
fn ink_of(path: &std::path::Path, c: char) -> (f64, f64) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let head = table(&d, "head");
    let upm = be16(head, 18) as f64;
    let long = be_i16(head, 50) == 1;
    let glyph = Advances::read(path).glyph(c);
    assert!(glyph != 0, "{c} has a glyph");
    let loca = table(&d, "loca");
    let offset = if long { be32(loca, 4 * glyph) } else { 2 * be16(loca, 2 * glyph) };
    let glyf = &table(&d, "glyf")[offset..];
    (f64::from(be_i16(glyf, 4)) / upm, f64::from(be_i16(glyf, 8)) / upm)
}

#[test]
fn the_constants_of_the_stylesheet_are_the_metrics_of_the_two_fonts() {
    let (body, _) = metrics(&fonts().join("CalmetUI-Regular.ttf"));
    assert!((css_number(DOCS, "--dc-cap:") - body.cap).abs() < 0.005, "cap height of Calmet UI: {}", body.cap);
    assert!((CAP - body.cap).abs() < 0.005);
    // the height of the capitals is the median top of the ink of A to Z
    let file = fonts().join(FONT_FILE);
    let inks: Vec<(char, f64, f64)> = ('A'..='Z').map(|c| (c, ink_of(&file, c).0, ink_of(&file, c).1)).collect();
    let mut tops: Vec<f64> = inks.iter().map(|i| i.2).collect();
    tops.sort_by(f64::total_cmp);
    let median = (tops[12] + tops[13]) / 2.0;
    assert!((INK - median).abs() < 0.005, "the median top of the capitals is {median} em");
    assert_eq!(css_number(DOCS, "--dc-ink:"), INK);
    // the shift centres the capitals in the face: (ink + descent - ascent) / 2
    let (initial, _) = metrics(&file);
    assert!((initial.ascent - 0.75).abs() < 1e-9 && (initial.descent - 0.25).abs() < 1e-9, "{initial:?}");
    assert!((SHIFT - (INK + initial.descent - initial.ascent) / 2.0).abs() < 0.001, "{initial:?}");
    assert_eq!(css_number(DOCS, "--dc-shift:"), SHIFT);
    for lines in [LINES_PHONE, LINES_WIDE] {
        let size = geometry::size_factor(lines, LINE_HEIGHT, CAP, INK);
        for &(c, bottom, top) in &inks {
            // no capital stands more than a fifth of a line above or below the capitals of line 1
            let off = (top - INK) * size / LINE_HEIGHT;
            assert!(off.abs() < 0.2, "{c} {lines}: the top is {off} lines from the capitals");
            // the tail of a Q or a Y stays above the capitals of the line under the initial
            let tail = -bottom * size / LINE_HEIGHT;
            assert!(tail < (LINE_HEIGHT - CAP) / LINE_HEIGHT, "{c} {lines}: the tail hangs {tail} lines");
        }
    }
    assert_eq!(css_number(DOCS, "--line-height:"), LINE_HEIGHT);
    // the line height of the paragraphs of a docs page is the one the initial is sized for
    let rule = DOCS.split("/* ---- Prose ---- */").nth(1).unwrap();
    let prose = &rule[..rule.find('}').unwrap()];
    assert!(prose.contains(&format!("line-height: {LINE_HEIGHT};")), "{prose}");
    // two lines on a phone, four lines from 650 px
    assert_eq!(css_number(DOCS, "--dc-lines:"), f64::from(LINES_PHONE));
    let wide = DOCS.split(&format!("@media (min-width: {WIDE_FROM_PX}px)")).nth(1).unwrap();
    assert_eq!(css_number(wide, "--dc-lines:"), f64::from(LINES_WIDE));
}

#[test]
fn the_ink_spans_the_lines_from_the_capitals_of_line_one_to_the_baseline_of_the_last_line() {
    let (body, _) = metrics(&fonts().join("CalmetUI-Regular.ttf"));
    let (initial, _) = metrics(&fonts().join(FONT_FILE));
    for lines in [LINES_PHONE, LINES_WIDE] {
        let span = geometry::ink(lines, LINE_HEIGHT, body, initial, INK, SHIFT);
        let cap_top = geometry::cap_top(LINE_HEIGHT, body);
        let baseline = geometry::baseline(lines, LINE_HEIGHT, body);
        // top level with the capitals of line 1, bottom on the baseline of line N: within a hundredth of a line
        assert!((span.top - cap_top).abs() < 0.01, "{lines}: top {} against {}", span.top, cap_top);
        assert!((span.bottom - baseline).abs() < 0.01, "{lines}: bottom {} against {}", span.bottom, baseline);
        // the capitals are N - 1 lines and one cap height tall
        let height = span.bottom - span.top;
        let expected = f64::from(lines - 1) + body.cap / LINE_HEIGHT;
        assert!((height - expected).abs() < 0.01, "{lines}: {height} against {expected}");
        // without the shift the capitals would stand a fifth of a line (two lines) to half a line (four lines) too high
        let unshifted = geometry::ink(lines, LINE_HEIGHT, body, initial, INK, 0.0);
        let moved = span.top - unshifted.top;
        let size = geometry::size_factor(lines, LINE_HEIGHT, CAP, INK);
        assert!((moved - SHIFT * size / LINE_HEIGHT).abs() < 1e-9 && moved > 0.15, "{lines}: the shift moves the letter {moved} lines");
    }
}

#[test]
fn no_extra_line_is_indented_and_no_gap_is_left_below_the_initial() {
    // The float is one line box N lines tall. Its bottom margin of -0.1 line keeps its margin box above the top
    // of line N + 1, so line N + 1 is not indented. The ink ends on the baseline of line N, so under it is only the
    // space the descenders of line N need.
    let (body, _) = metrics(&fonts().join("CalmetUI-Regular.ttf"));
    let (initial, _) = metrics(&fonts().join(FONT_FILE));
    // `margin-bottom: calc(-0.1lh / var(--dc-lines))`: lh in a margin is the line height of the float, N body lines,
    // so the margin is that fraction of one body line
    let fraction: f64 = DOCS.split("margin-bottom: calc(-").nth(1).expect("a bottom margin").split("lh").next().unwrap().parse().unwrap();
    assert!(fraction > 0.0 && fraction <= 0.2, "{fraction}");
    for lines in [LINES_PHONE, LINES_WIDE] {
        let n = f64::from(lines);
        let margin_box = n - fraction;
        assert!(margin_box < n, "{lines}: the margin box ends above line {}", lines + 1);
        let span = geometry::ink(lines, LINE_HEIGHT, body, initial, INK, SHIFT);
        let gap = n - span.bottom;
        assert!(gap > 0.0 && gap < 0.3, "{lines}: the space under the ink is {gap} lines");
        // the margin box does not end much above line N either: no gap that line N + 1 could fill by itself
        assert!(margin_box > n - 0.2, "{lines}: {margin_box}");
    }
    // a short first paragraph still makes room
    assert!(DOCS.contains("min-height: calc(var(--dc-lines) * 1lh);"));
    assert!(DOCS.contains("min-height: calc(var(--dc-lines) * var(--line-height) * 1em);"));
}

#[test]
fn the_fallback_for_a_browser_without_the_lh_unit_has_the_size_of_the_lh_rule() {
    let lh_rule = "font-size: calc(((var(--dc-lines) - 1) * 1lh + var(--dc-cap) * 1em) / var(--dc-ink));";
    let fallback = "font-size: calc(((var(--dc-lines) - 1) * var(--line-height) + var(--dc-cap)) / var(--dc-ink) * 1em);";
    assert!(DOCS.contains(lh_rule) && DOCS.contains(fallback));
    assert!(DOCS.contains("line-height: calc(var(--dc-lines) * 1lh);"));
    for lines in [LINES_PHONE, LINES_WIDE] {
        // with 1lh = LINE_HEIGHT em, both rules are `geometry::size_factor`
        let by_lh = ((f64::from(lines) - 1.0) * LINE_HEIGHT + CAP) / INK;
        assert_eq!(by_lh, geometry::size_factor(lines, LINE_HEIGHT, CAP, INK));
        assert!(by_lh > 2.5 && by_lh < 7.5, "{by_lh}");
    }
}

#[test]
fn the_initials_are_one_family_of_one_face_from_one_file_with_its_licence() {
    let file = fonts().join(FONT_FILE);
    assert!(fonts().join("CapoEcclesia-OFL.txt").exists(), "the SIL OFL of the font ships with it");
    let initials = Advances::read(&file);
    for letter in 'A'..='Z' {
        assert!(initials.glyph(letter) != 0, "{letter} is in {FONT_FILE}");
    }
    let faces: Vec<&str> = FLORA.lines().filter(|l| l.contains(&format!("font-family: '{FAMILY}'"))).collect();
    assert_eq!(faces.len(), 1, "{faces:?}");
    assert!(faces[0].contains(&format!("url('/ui/fonts/{FONT_FILE}')")), "{}", faces[0]);
    // a family of one face has no range, so the strut of the float is that face
    assert!(!faces[0].contains("unicode-range"), "{}", faces[0]);
    assert!(DOCS.contains(&format!("font-family: '{FAMILY}', var(--font-serif);")));
    assert!(DOCS.contains("top: calc(var(--dc-shift) * 1em);") && DOCS.contains("position: relative;"));
    assert!(!FLORA.contains("Kanzlei") && !DOCS.contains("Kanzlei"), "the old initials are gone");
}

// ---- the lines next to the initial -----------------------------------------------------------------------

use crate::docgen::heading_scale_test::{el, rules_of, value, Rule, PHONE};

/// The advance widths of a font file, in em of the font: the `cmap` of the platform 3 (format 4) and the `hmtx`.
struct Advances {
    upm: f64,
    metrics: usize,
    cmap: Vec<u8>,
    hmtx: Vec<u8>,
}

impl Advances {
    fn read(path: &std::path::Path) -> Advances {
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        Advances {
            upm: be16(table(&data, "head"), 18) as f64,
            metrics: be16(table(&data, "hhea"), 34),
            cmap: table(&data, "cmap").to_vec(),
            hmtx: table(&data, "hmtx").to_vec(),
        }
    }

    fn glyph(&self, c: char) -> usize {
        let d = &self.cmap;
        let c = c as usize;
        assert!(c < 0x1_0000, "{c:x} is not in the basic plane");
        let sub = (0..be16(d, 2))
            .find_map(|i| {
                let record = 4 + 8 * i;
                (be16(d, record) == 3 && be16(d, record + 2) == 1).then(|| be32(d, record + 4))
            })
            .expect("a cmap for the platform 3");
        assert_eq!(be16(d, sub), 4, "the cmap is of the format 4");
        let segments = be16(d, sub + 6) / 2;
        let (ends, starts) = (sub + 14, sub + 16 + 2 * segments);
        let (deltas, ranges) = (starts + 2 * segments, starts + 4 * segments);
        for k in 0..segments {
            if c <= be16(d, ends + 2 * k) {
                let start = be16(d, starts + 2 * k);
                if c < start {
                    return 0;
                }
                let delta = be16(d, deltas + 2 * k);
                let offset = be16(d, ranges + 2 * k);
                if offset == 0 {
                    return (c + delta) & 0xffff;
                }
                let glyph = be16(d, ranges + 2 * k + offset + 2 * (c - start));
                return if glyph == 0 { 0 } else { (glyph + delta) & 0xffff };
            }
        }
        0
    }

    fn advance(&self, c: char) -> f64 {
        let metric = self.glyph(c).min(self.metrics - 1);
        be16(&self.hmtx, 4 * metric) as f64 / self.upm
    }

    fn width(&self, text: &str) -> f64 {
        text.chars().map(|c| self.advance(c)).sum()
    }
}

/// The letter of the initial of a page and the words that follow it in its paragraph, as the page shows them: no tags, one
/// space between the words.
fn initial_paragraph(html: &str) -> (char, Vec<String>) {
    let body = body_of(html);
    let at = body.find("<p class=\"has-dropcap ").expect("an initial");
    let inner = &body[at + body[at..].find('>').unwrap() + 1..at + body[at..].find("</p>").unwrap()];
    let span = "<span class=\"dropcap\">";
    assert!(inner.starts_with(span), "the paragraph opens with the initial: {inner}");
    let letter = inner[span.len()..].chars().next().unwrap();
    let after = &inner[span.len() + letter.len_utf8() + "</span>".len()..];
    let mut text = String::new();
    let mut in_tag = false;
    for c in after.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    assert!(!text.contains('&'), "an entity is not measured: {text}");
    (letter, text.split_whitespace().map(str::to_string).collect())
}

/// A product of numbers and lengths such as `calc(var(--fl-text) * 1.04)`, in px.
fn px_of(rules: &[Rule], expr: &str, width: u32) -> f64 {
    let expr = expr.trim();
    let inner = expr.strip_prefix("calc(").and_then(|e| e.strip_suffix(')')).unwrap_or(expr);
    inner
        .split('*')
        .map(|factor| {
            let factor = factor.trim();
            if let Some(name) = factor.strip_prefix("var(").and_then(|f| f.strip_suffix(')')) {
                let root = value(rules, &[el("html", &[], "")], name.trim(), width).unwrap_or_else(|| panic!("{name} has no value"));
                px_of(rules, &root, width)
            } else {
                factor.trim_end_matches("px").trim().parse().unwrap_or_else(|_| panic!("{factor} in {expr}"))
            }
        })
        .product()
}

/// The column of a docs page at a width, read from the two sheets the way the browser reads them: the font size of a paragraph
/// in px, the lines of its initial, and the width of its lines in em of the paragraph.
fn column(width: u32) -> (f64, u32, f64) {
    let mut rules = rules_of(FLORA);
    rules.extend(rules_of(DOCS));
    let mut chain = vec![
        el("html", &[], ""),
        el("body", &["docs"], ""),
        el("main", &[], "main-content"),
        el("section", &["docs-body"], ""),
        el("div", &["container"], ""),
    ];
    let side = value(&rules, &chain, "padding", width).expect("the padding of the container");
    let side = side.split_whitespace().nth(1).unwrap_or_else(|| side.split_whitespace().next().unwrap()).to_string();
    let container = px_of(&rules, &value(&rules, &chain, "max-width", width).expect("the width of the container"), width);
    chain.push(el("div", &["docs-content"], ""));
    let content = px_of(&rules, &value(&rules, &chain, "max-width", width).expect("the width of the text column"), width);
    chain.push(el("p", &["has-dropcap"], ""));
    let font = px_of(&rules, &value(&rules, &chain, "font-size", width).expect("the size of a paragraph"), width);
    let lines: u32 = value(&rules, &chain, "--dc-lines", width).expect("the lines of the initial").parse().unwrap();
    // the column is the measure, and everything in it has that width
    let line = (f64::from(width).min(container) - 2.0 * px_of(&rules, &side, width)).min(content);
    (font, lines, line / font)
}

/// The lines the paragraph of the initial of a page takes at a width, and the lines of the initial beside it.
fn predicted_lines(html: &str, width: u32) -> (u32, u32) {
    let (_, beside, full) = column(width);
    let (letter, words) = initial_paragraph(html);
    let body = Advances::read(&fonts().join("CalmetUI-Regular.ttf"));
    let initial = Advances::read(&fonts().join(FONT_FILE));
    let float = geometry::float_width(initial.advance(letter), beside, LINE_HEIGHT, CAP, INK);
    let widths: Vec<f64> = words.iter().map(|word| body.width(word)).collect();
    (geometry::lines_beside(&widths, body.advance(' '), full, full - float, beside), beside)
}

#[test]
fn the_breaker_of_the_model_puts_a_word_on_a_line_while_it_fits_and_narrows_the_lines_beside_the_initial() {
    // words of 3, a space of 1: two words need 7
    let words = [3.0; 10];
    assert_eq!(geometry::lines_beside(&words, 1.0, 10.0, 10.0, 0), 5, "two words a line, as 3 + 1 + 3 + 1 + 3 is 11");
    assert_eq!(geometry::lines_beside(&words, 1.0, 11.0, 6.0, 2), 5, "one word on each of the two narrow lines, three on the others");
    assert_eq!(geometry::lines_beside(&[], 1.0, 10.0, 6.0, 4), 1, "an empty paragraph has its one line");
    assert_eq!(geometry::lines_beside(&[20.0, 2.0], 1.0, 10.0, 10.0, 0), 2, "a word wider than the line stands alone");
    assert_eq!(geometry::lines_beside(&[2.0, 2.0, 2.0], 1.0, 10.0, 10.0, 0), 1);
}

#[test]
fn the_margins_of_the_initial_in_the_model_are_the_margins_of_the_stylesheet() {
    assert!(DOCS.contains("margin: 0 0.06em 0 0;"), "the margin of the initial");
    assert_eq!(geometry::MARGIN_LEFT, 0.0);
    assert!(DOCS.contains("margin-right: calc(0.3lh / var(--dc-lines));"), "the margin on the right of the initial");
    assert_eq!(geometry::MARGIN_RIGHT_LINES, 0.3);
    // the float of a capital T is a few em wide: wide enough to be seen, narrow enough to leave the lines their words
    let t = Advances::read(&fonts().join(FONT_FILE)).advance('T');
    assert!(t > 0.3 && t < 1.2, "the capital T is {t} em wide");
    let float = geometry::float_width(t, LINES_WIDE, LINE_HEIGHT, CAP, INK);
    assert!(float > 2.0 && float < 8.0, "the float of a T is {float} em wide");
}

#[test]
fn the_column_of_a_docs_page_is_the_measure_on_a_laptop_and_the_screen_less_the_padding_on_a_phone() {
    let (font, lines, laptop) = column(1280);
    assert!((font - 20.8).abs() < 1e-9 && (laptop - 31.0).abs() < 1e-9 && lines == LINES_WIDE, "20 px times 1.04 for the text, 31 em for the measure: {font} {laptop}");
    let (font, lines, phone) = column(PHONE);
    assert!((font - 20.8).abs() < 1e-9 && lines == LINES_PHONE, "{font} {lines}");
    assert!((phone * font - f64::from(PHONE - 48)).abs() < 1e-9, "the container has 24 px on each side: {phone} em");
    assert_eq!(column(649).1, LINES_PHONE);
    assert_eq!(column(650).1, LINES_WIDE);
}

#[test]
fn the_donate_paragraph_takes_the_lines_the_model_predicts_next_to_its_initial() {
    let html = crate::docgen::donate::generate_donation_page(include_str!("../../../.github/FUNDING.yml")).unwrap();
    // the paragraph is one: the words of the owner, the link to the issues, and no other paragraph of text on the page
    let (letter, words) = initial_paragraph(&html);
    assert_eq!(letter, 'T');
    assert_eq!(
        words.join(" "),
        "hank you for considering a donation. You can use the options below - every contribution helps fund ongoing development. If you have questions about donations, open an issue on GitHub."
    );
    let content = &html[html.find("<div class=\"docs-content\">").expect("the text column")..];
    let content = &content[..content.find("</section>").unwrap()];
    assert_eq!(content.matches("<p").count(), 1, "one paragraph of text: {content}");
    assert!(content.find("<p").unwrap() < content.find("docs-card-grid").unwrap(), "the paragraph stands above the cards");
    assert!(content.contains("<a href=\"https://github.com/fschutt/azul/issues\">GitHub</a>.</p>"), "{content}");
    // the lines at the widths of the site: the model has no kerning and no hyphenation, a browser needs no more lines
    let mut seen = Vec::new();
    for width in [360, PHONE, 600, 650, 768, 1280] {
        let (lines, beside) = predicted_lines(&html, width);
        println!("donate paragraph at {width} px: {lines} lines, the initial is {beside} lines tall");
        assert!((3..=6).contains(&lines), "{width} px: {lines} lines");
        seen.push((width, lines, beside));
    }
    // the phone: the text runs on under the initial of two lines
    let phone = seen.iter().find(|s| s.0 == PHONE).unwrap();
    assert_eq!((phone.1, phone.2), (5, LINES_PHONE));
    // the laptop: the words fill three of the four lines of the initial, and `min-height` keeps the fourth
    let laptop = seen.iter().find(|s| s.0 == 1280).unwrap();
    assert_eq!((laptop.1, laptop.2), (3, LINES_WIDE));
    assert!(DOCS.contains("min-height: calc(var(--dc-lines) * 1lh);"));
}

// ---- a paragraph that is one key ---------------------------------------------------------------------------

#[test]
fn a_paragraph_that_is_one_key_gets_the_initial_of_its_english_and_names_its_key() {
    use crate::l10n::resolve::{make_token, make_token_md};
    let token = make_token("app-x-intro-1", &[], &[], Some("Reader opens books & more."));
    let html = format!("<div class=\"docs-content\">\n<p>{token}</p>\n</div>");
    let out = mark_main(&html, "workspace");
    assert!(out.contains("<p class=\"has-dropcap dc-R\""), "{out}");
    assert!(
        out.contains("data-i18n-dc=\"app-x-intro-1\"><span class=\"dropcap\">R</span>eader opens books &amp; more.</p>"),
        "{out}"
    );
    // English that went through a Markdown renderer is escaped as that renderer escapes
    let token = make_token_md("app-x-intro-2", "Say \"hello\" to a book.");
    let out = mark_main(&format!("<div class=\"docs-content\"><p>{token}</p></div>"), "workspace");
    assert!(out.contains("<span class=\"dropcap\">S</span>ay &quot;hello&quot; to a book.</p>"), "{out}");
    // a first letter that is no capital A to Z: no initial, as for any paragraph
    let token = make_token("app-x-intro-3", &[], &[], Some("an opening in lower case"));
    let html = format!("<div class=\"docs-content\"><p>{token}</p></div>");
    assert_eq!(mark_main(&html, "workspace"), html);
}
