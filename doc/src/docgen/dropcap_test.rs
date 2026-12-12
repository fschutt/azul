// Tests of dropcap.rs. This file is the body of the module `dropcap_test`.
use super::*;
use crate::docgen::site_map::{SiteMap, ACCENTS};

const DOCS: &str = include_str!("../../templates/azul-docs.css");
const FLORA: &str = include_str!("../../templates/flora.css");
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
        "<p class=\"dropcap-kanzlei dc-R\" data-accent=\"green\"><span class=\"dropcap\">R</span>eader opens books.</p>\n<p>Second paragraph.</p>"
    );
    let (plain, _) = mark("<p>Text.</p>", None).unwrap();
    assert_eq!(plain, "<p class=\"dropcap-kanzlei dc-T\"><span class=\"dropcap\">T</span>ext.</p>");
    assert!(!plain.contains("data-accent"), "a page of no product has the red");
}

#[test]
fn a_paragraph_in_a_list_a_quote_a_table_or_a_box_is_not_the_first_paragraph() {
    for wrapper in ["ul", "ol", "blockquote", "table", "form", "details", "figure"] {
        let html = format!("<{wrapper}><li><p>Inside.</p></li></{wrapper}>\n<p>Outside.</p>");
        let (out, letter) = mark(&html, None).unwrap();
        assert_eq!(letter, 'O', "{wrapper}: {out}");
        assert!(out.starts_with(&format!("<{wrapper}><li><p>Inside.</p>")), "{wrapper}: {out}");
    }
    let (out, letter) = mark("<div class=\"docs-card-grid\"><p>In a card.</p></div><p>Plain text.</p>", None).unwrap();
    assert_eq!(letter, 'P', "{out}");
    assert!(out.contains("<div class=\"docs-card-grid\"><p>In a card.</p></div>"), "{out}");
}

#[test]
fn the_paragraphs_of_a_section_and_of_an_app_wrapper_are_paragraphs_of_the_page() {
    let section = "<section class=\"pd-section\" aria-labelledby=\"a\">\n<h2 id=\"a\">A</h2>\n<p>Click Add.</p>\n</section>\n";
    let (out, letter) = mark(section, Some("pink")).unwrap();
    assert_eq!(letter, 'C');
    assert!(out.contains("<p class=\"dropcap-kanzlei dc-C\" data-accent=\"pink\"><span class=\"dropcap\">C</span>lick Add.</p>"), "{out}");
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
        "<h2>Only a heading</h2>\n<ul><li>Item</li></ul>".to_string(),
        "<section class=\"pd-section\"><p>Second part.</p></section>".to_string(),
        "<section class=\"pd-section\"><p>Third part.</p></section>".to_string(),
    ];
    assert_eq!(mark_parts(&mut parts, None), Some('S'));
    assert!(parts[1].contains("dropcap-kanzlei") && !parts[2].contains("dropcap"), "{parts:?}");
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
fn the_capital_may_sit_inside_emphasis_a_link_or_code() {
    let (out, letter) = mark("<p><em>WIP.</em> The flags.</p>", None).unwrap();
    assert_eq!(letter, 'W');
    assert_eq!(out, "<p class=\"dropcap-kanzlei dc-W\"><em><span class=\"dropcap\">W</span>IP.</em> The flags.</p>");
    let (out, letter) = mark("<p><a href=\"/ui/guide/dom\">DOM</a> showed how.</p>", None).unwrap();
    assert_eq!(letter, 'D');
    assert!(out.contains("<a href=\"/ui/guide/dom\"><span class=\"dropcap\">D</span>OM</a>"), "{out}");
    assert_eq!(mark("<p><code>Thread</code> runs.</p>", None).unwrap().1, 'T');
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
    assert!(guide.contains("<p class=\"dropcap-kanzlei dc-W\" data-accent=\"blue\"><span class=\"dropcap\">W</span>elcome here.</p>"), "{guide}");
    assert_eq!(guide.matches("dropcap-kanzlei").count(), 1);
    assert!(guide.contains("<p>More.</p>"));
    // the blog belongs to no product: no data-accent, the red of `--fl-dropcap`
    let blog = mark_main(main, "blog");
    assert!(blog.contains("<p class=\"dropcap-kanzlei dc-W\"><span class=\"dropcap\">W</span>elcome"), "{blog}");
}

// ---- the color --------------------------------------------------------------------------------------------

#[test]
fn every_product_has_the_color_of_its_pill_and_a_page_of_no_product_the_red() {
    let with_apps = crate::docgen::apps::site_map();
    for (page, accent) in [
        ("guide", "blue"),
        ("overview", "blue"),
        ("workspace", "green"),
        ("app-reader", "green"),
        ("storage-docs", "pink"),
        ("sdk-docs", "red"),
        ("ci", "violet"),
        ("pages", "black"),
    ] {
        assert_eq!(accent_of(page).as_deref(), Some(accent), "{page}");
        assert_eq!(with_apps.product_of(page).map(|p| p.accent.as_str()), Some(accent), "{page}");
    }
    assert_eq!(accent_of("blog"), None, "the blog is no product");
    assert_eq!(accent_of("no-such-page"), None);
    // the paragraph carries the name, and the token that holds the color of that name is in flora.css:
    // by day the color of the pill, at night its light edge, and P3 comes from the pass over the site
    assert!(DOCS.contains("p.dropcap-kanzlei[data-accent] span.dropcap { color: var(--tab-hint); }"));
    assert!(DOCS.contains("color: var(--fl-dropcap);"), "the red stays the default");
    for accent in ACCENTS {
        let rule = format!("[data-accent=\"{accent}\"] {{ --tab-acc: var(--site-accent-{accent});");
        assert!(FLORA.contains(&rule), "{accent}");
    }
    assert!(FLORA.contains("[data-accent] { --tab-hint: var(--tab-acc); }"));
    assert!(FLORA.contains(":root[data-theme=\"dark\"] [data-accent] { --tab-hint: var(--tab-glow); }"));
    assert!(FLORA.contains("--fl-dropcap:   #A8121F") && FLORA.contains("color(display-p3 0.66 0.02 0.08)"));
}

// ---- the pages of the site ------------------------------------------------------------------------------

/// The part of a page that is shown: the head holds the stylesheet, which may name the markup.
fn body_of(html: &str) -> &str {
    &html[html.find("<body").unwrap_or(0)..]
}

fn initials(html: &str) -> usize {
    body_of(html).matches("<p class=\"dropcap-kanzlei ").count()
}

fn first_initial(html: &str) -> &str {
    let html = body_of(html);
    let at = html.find("<p class=\"dropcap-kanzlei ").unwrap_or_else(|| panic!("no initial"));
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
                // the paragraph is in the text, not in the footer
                assert!(html.find(tag).unwrap() < html.find("<p class=\"docs-guide-meta\"").unwrap_or(usize::MAX), "{}", guide.file_name);
            }
            n => panic!("{}: {n} initials", guide.file_name),
        }
    }
    without.sort();
    assert_eq!(without, GUIDE_WITHOUT, "the chapters without an initial");
}

#[test]
fn the_blog_has_the_red_initial_and_the_donate_page_the_blue_one() {
    for post in crate::docgen::blog::get_blog_list() {
        let html = crate::docgen::blog::generate_blog_post_html(&post);
        assert_eq!(initials(&html), 1, "{}", post.file_name);
        assert!(!first_initial(&html).contains("data-accent"), "{}: {}", post.file_name, first_initial(&html));
        assert!(body_of(&html).find("dropcap-kanzlei").unwrap() < html.find("Back to blog").unwrap());
    }
    let index = crate::docgen::blog::generate_blog_index();
    assert_eq!(initials(&index), 0, "the list of the posts has no text paragraph of its own");
    let donate = crate::docgen::donate::generate_donation_page(include_str!("../../../.github/FUNDING.yml")).unwrap();
    assert_eq!(initials(&donate), 1);
    assert!(first_initial(&donate).contains("data-accent=\"blue\""), "the donate page is a page of the UI Framework in the site map");
    assert!(donate.contains("<span class=\"dropcap\">C</span>hoose one of the options"), "{donate}");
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
    let at = storage.find("dropcap-kanzlei").unwrap();
    assert!(sections.len() > 1 && at > sections[0] && at < sections[1], "{at} {sections:?}");
    let sdk = crate::docgen::storage_pages::docs::sdk_docs_page(map.product("sdk").unwrap()).unwrap();
    assert_eq!(initials(&sdk), 1);
    assert!(first_initial(&sdk).contains("data-accent=\"red\""), "{}", first_initial(&sdk));
}

#[test]
fn the_docs_of_an_app_open_in_the_color_of_the_workspace_and_have_no_trailing_name() {
    let map = crate::docgen::apps::site_map();
    let manifest = crate::dllgen::demo_apps::Manifest::embedded();
    let app = manifest.apps.iter().find(|a| a.package == "AzPlayer").expect("AzPlayer");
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
    assert!(!html.contains("<p><a href=\"/apps/player\">Player</a></p>"), "the product name does not trail the page: {html}");
    // the way back to the page of the app is in the navigation: the flyover lists it and lights it
    assert!(html.contains("<li><a href=\"/apps/player\" aria-current=\"page\">Player</a></li>"), "{html}");
}

#[test]
fn the_line_breaker_leaves_the_paragraph_with_the_initial_to_css_and_nothing_else() {
    assert!(JUSTIFY.contains("!e.matches('p.dropcap-kanzlei')"));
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

fn be16(d: &[u8], at: usize) -> i32 {
    i32::from(i16::from_be_bytes([d[at], d[at + 1]]))
}

fn table(d: &[u8], tag: &[u8; 4]) -> usize {
    let count = usize::from(u16::from_be_bytes([d[4], d[5]]));
    for i in 0..count {
        let at = 12 + 16 * i;
        if &d[at..at + 4] == tag {
            return u32::from_be_bytes([d[at + 8], d[at + 9], d[at + 10], d[at + 11]]) as usize;
        }
    }
    panic!("no table {}", String::from_utf8_lossy(tag));
}

/// The metrics of a font file in em: the ascent and the descent of its line box as a browser takes them
/// from `hhea`, and the cap height from `OS/2` (`None` for a font whose `OS/2` has no such field). The last
/// value is the top of the ink, from `head`.
fn metrics(path: &std::path::Path) -> (geometry::Face, f64) {
    let d = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let head = table(&d, b"head");
    let upm = f64::from(u16::from_be_bytes([d[head + 18], d[head + 19]]));
    let y_max = f64::from(be16(&d, head + 42)) / upm;
    let hhea = table(&d, b"hhea");
    let ascent = f64::from(be16(&d, hhea + 4)) / upm;
    let descent = -f64::from(be16(&d, hhea + 6)) / upm;
    let os2 = table(&d, b"OS/2");
    let version = u16::from_be_bytes([d[os2], d[os2 + 1]]);
    let cap = if version >= 2 { f64::from(be16(&d, os2 + 88)) / upm } else { 0.0 };
    (geometry::Face { ascent, descent, cap }, y_max)
}

#[test]
fn the_constants_of_the_stylesheet_are_the_metrics_of_the_two_fonts() {
    let (body, _) = metrics(&fonts().join("CalmetUI-Regular.ttf"));
    assert!((css_number(DOCS, "--dc-cap:") - body.cap).abs() < 0.005, "cap height of Calmet UI: {}", body.cap);
    assert!((CAP - body.cap).abs() < 0.005);
    for letter in 'A'..='Z' {
        let (initial, y_max) = metrics(&fonts().join(format!("kanzlei/Kanzlei-Initialen-{letter}.ttf")));
        assert!((css_number(DOCS, "--dc-ink:") - y_max).abs() < 0.01, "{letter}: the ink is {y_max} em tall");
        assert!(initial.ascent > 0.79 && initial.ascent < 0.82 && initial.descent < 0.01, "{letter}: {initial:?}");
    }
    assert_eq!(css_number(DOCS, "--dc-ink:"), INK);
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
    for letter in ['A', 'R', 'W'] {
        let (initial, _) = metrics(&fonts().join(format!("kanzlei/Kanzlei-Initialen-{letter}.ttf")));
        for lines in [LINES_PHONE, LINES_WIDE] {
            let span = geometry::ink(lines, LINE_HEIGHT, body, initial, INK);
            let cap_top = geometry::cap_top(LINE_HEIGHT, body);
            let baseline = geometry::baseline(lines, LINE_HEIGHT, body);
            // top level with the capitals of line 1, bottom on the baseline of line N: within a hundredth of a line
            assert!((span.top - cap_top).abs() < 0.01, "{letter} {lines}: top {} against {}", span.top, cap_top);
            assert!((span.bottom - baseline).abs() < 0.01, "{letter} {lines}: bottom {} against {}", span.bottom, baseline);
            // the ink is N - 1 lines and one cap height tall
            let height = span.bottom - span.top;
            let expected = f64::from(lines - 1) + body.cap / LINE_HEIGHT;
            assert!((height - expected).abs() < 0.01, "{letter} {lines}: {height} against {expected}");
        }
    }
}

#[test]
fn no_extra_line_is_indented_and_no_gap_is_left_below_the_initial() {
    // The float is one line box N lines tall. Its bottom margin of -0.1 line keeps its margin box above the top
    // of line N + 1, so line N + 1 is not indented. The ink ends on the baseline of line N, so under it is only the
    // space the descenders of line N need.
    let (body, _) = metrics(&fonts().join("CalmetUI-Regular.ttf"));
    let (initial, _) = metrics(&fonts().join("kanzlei/Kanzlei-Initialen-R.ttf"));
    // `margin-bottom: calc(-0.1lh / var(--dc-lines))`: lh in a margin is the line height of the float, N body lines,
    // so the margin is that fraction of one body line
    let fraction: f64 = DOCS.split("margin-bottom: calc(-").nth(1).expect("a bottom margin").split("lh").next().unwrap().parse().unwrap();
    assert!(fraction > 0.0 && fraction <= 0.2, "{fraction}");
    for lines in [LINES_PHONE, LINES_WIDE] {
        let n = f64::from(lines);
        let margin_box = n - fraction;
        assert!(margin_box < n, "{lines}: the margin box ends above line {}", lines + 1);
        let span = geometry::ink(lines, LINE_HEIGHT, body, initial, INK);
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
        assert!(by_lh > 2.5 && by_lh < 6.5, "{by_lh}");
    }
}

#[test]
fn every_letter_is_a_family_of_its_own_with_one_face_and_one_rule() {
    for letter in 'A'..='Z' {
        let file = format!("Kanzlei-Initialen-{letter}.ttf");
        assert!(fonts().join("kanzlei").join(&file).exists(), "{file}");
        let face = FLORA.lines().find(|l| l.contains(&file)).unwrap_or_else(|| panic!("no @font-face for {file}"));
        assert!(face.contains(&format!("font-family: '{}'", family(letter))), "{face}");
        assert!(!face.contains("unicode-range"), "a family of one face has no range, so the strut of the float is that face: {face}");
        let rule = format!("p.{} span.dropcap {{ font-family: '{}', var(--font-serif); }}", letter_class(letter), family(letter));
        assert!(DOCS.contains(&rule), "{rule}");
    }
    assert_eq!(FLORA.matches("font-family: 'Kanzlei Initialen ").count(), 26);
    assert!(!FLORA.contains("font-family: 'Kanzlei Initialen';"), "the family of 26 faces that all cover the space is gone");
}
