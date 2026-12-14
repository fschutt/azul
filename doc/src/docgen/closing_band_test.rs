use super::*;

use std::fs;

use crate::docgen::hero_devices::{self, Hero, CTA_PRODUCTS};
use crate::docgen::heading_scale_test::{FLORA, LANDING};

/// A finished page: the top band with two buttons and a text link, a block, the closing marker and the footer.
fn page(product: &str) -> String {
    format!(
        "<html><body>\n<section class=\"hero\"><div class=\"container\"><div class=\"hero-content\">\n\
         <h1>Title</h1>\n<p class=\"hero-subtitle\">Intro.</p>\n\
         <p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/download\"><svg width=\"16\" height=\"16\"><path d=\"M0 0\"/></svg>Download</a>\
         <a class=\"btn btn-secondary\" href=\"/docs\">Read the docs</a></p>\n\
         <a class=\"web-link\" href=\"/web\">Web</a>\n\
         </div>{}</div></section>\n\
         <main><a class=\"btn btn-primary\" href=\"/not-in-the-top-band\">Later</a></main>\n\
         {}\n<footer>Footer</footer>\n</body></html>",
        hero_devices::marker(product),
        marker(product)
    )
}

#[test]
fn the_file_of_the_repository_has_one_short_line_for_ci_the_buttons_only_for_the_ui_framework_and_pages_and_no_band_for_the_rest() {
    assert_eq!(validate(CONTENT), Vec::<String>::new());
    for product in CTA_PRODUCTS {
        match product {
            "ci" => {
                let title = title_of(product).unwrap_or_else(|| panic!("{product} has no closing line"));
                let words = title.split_whitespace().count();
                assert!((1..=TITLE_WORDS_MAX).contains(&words), "{product}: {words} words");
            }
            "ui" | "pages" => {
                assert!(line_of(product).is_some(), "{product} has no entry");
                assert_eq!(title_of(product), None, "the owner took the line of {product} away");
            }
            // the owner took the line away, and the buttons left would only repeat the ones of the top band: no band
            _ => assert!(line_of(product).is_none(), "{product} has a band that only repeats the buttons of its top band"),
        }
    }
    assert_eq!(parse(CONTENT).unwrap().len(), 3, "ci, ui and pages");
    assert!(line_of("nothing").is_none() && title_of("nothing").is_none());
    for gone in ["first window", "Your workspace is waiting", "Your servers are idle", "keep your budget intact"] {
        assert!(!CONTENT.contains(gone), "`{gone}` is gone from the file");
    }
}

#[test]
fn a_line_of_nine_words_or_none_is_named() {
    let nine = "[[cta]]\nproduct = \"ci\"\ncta_title = \"one two three four five six seven eight nine\"\n";
    let problems = validate(nine).join("\n");
    assert!(problems.contains("the closing line of `ci` has 9 words, it is one to 8"), "{problems}");
    let none = "[[cta]]\nproduct = \"ci\"\ncta_title = \"  \"\n";
    assert!(validate(none).join("\n").contains("has 0 words"));
    let eight = "[[cta]]\nproduct = \"ci\"\ncta_title = \"one two three four five six seven eight\"\n";
    assert!(validate(eight).is_empty());
    // an entry with no line is allowed: the band has the buttons only
    assert!(validate("[[cta]]\nproduct = \"ci\"\n").is_empty());
}

#[test]
fn a_line_that_is_not_one_line_of_plain_text_is_named() {
    let two = "[[cta]]\nproduct = \"ci\"\ncta_title = \"one\\ntwo\"\n";
    assert!(validate(two).join("\n").contains("is one line of plain text"));
    let markup = "[[cta]]\nproduct = \"ci\"\ncta_title = \"<b>one</b>\"\n";
    assert!(validate(markup).join("\n").contains("is one line of plain text"));
}

#[test]
fn an_unknown_product_a_product_twice_and_a_field_that_is_not_known_are_named() {
    let unknown = "[[cta]]\nproduct = \"nothing\"\ncta_title = \"One.\"\n";
    assert!(validate(unknown).join("\n").contains("the closing line of `nothing`: the product is one of"));
    let twice = "[[cta]]\nproduct = \"ci\"\ncta_title = \"One.\"\n[[cta]]\nproduct = \"ci\"\ncta_title = \"Two.\"\n";
    assert!(validate(twice).join("\n").contains("the closing line of `ci` is given twice"));
    let field = "[[cta]]\nproduct = \"ci\"\ncta_title = \"One.\"\nimage = \"x.webp\"\n";
    assert!(validate(field).join("\n").contains("is not readable"), "a band has no picture, so the file has no field for one");
}

#[test]
fn the_buttons_are_the_buttons_of_the_top_band_without_the_picture_in_them() {
    let buttons = buttons_of(&page("ci"));
    assert_eq!(
        buttons,
        vec![
            "<a class=\"btn btn-primary\" href=\"/download\">Download</a>".to_string(),
            "<a class=\"btn btn-secondary\" href=\"/docs\">Read the docs</a>".to_string(),
        ]
    );
}

#[test]
fn a_text_link_and_a_button_further_down_the_page_are_no_buttons_of_the_band() {
    let buttons = buttons_of(&page("ci")).join("");
    assert!(!buttons.contains("/web"), "{buttons}");
    assert!(!buttons.contains("not-in-the-top-band"), "{buttons}");
}

#[test]
fn at_most_three_buttons_are_taken() {
    let four: String = (0..4).map(|i| format!("<a class=\"btn btn-secondary\" href=\"/{i}\">B{i}</a>")).collect();
    let page = format!("<section class=\"hero\"><div class=\"container\">{four}</div></section>");
    let buttons = buttons_of(&page);
    assert_eq!(buttons.len(), BUTTONS_MAX);
    assert!(buttons[2].contains("/2"));
}

#[test]
fn the_front_page_of_the_ui_framework_has_its_top_band_in_the_class_ui_hero() {
    let page = "<section class=\"ui-hero\"><div class=\"container\"><a class=\"btn btn-primary\" href=\"/get\">Get started</a></div></section>";
    assert_eq!(buttons_of(page), vec!["<a class=\"btn btn-primary\" href=\"/get\">Get started</a>".to_string()]);
}

#[test]
fn a_page_without_a_top_band_or_without_a_button_has_no_band() {
    assert!(buttons_of("<main>Nothing.</main>").is_empty());
    let no_buttons = "<section class=\"hero\"><div class=\"container\"><h1>T</h1><a href=\"/web\">Web</a></div></section>";
    assert!(buttons_of(no_buttons).is_empty());
    assert_eq!(band_for("ci", no_buttons), "");
    assert_eq!(band_html(Some("Give your idle machines something useful to build."), &[]), "");
    // a product with no entry has no band either: the three whose line the owner took away, too
    assert_eq!(band_for("nothing", &page("ci")), "");
    for product in ["workspace", "storage", "sdk"] {
        assert_eq!(band_for(product, &page(product)), "", "{product}");
    }
}

#[test]
fn the_band_is_a_title_and_the_buttons_and_nothing_else() {
    let html = band_for("ci", &page("ci"));
    assert!(html.starts_with("<section class=\"cta-band\""), "{html}");
    assert_eq!(html.matches("<h2").count(), 1, "{html}");
    assert!(html.contains("<h2 id=\"cta-band-heading\">Give your idle machines something useful to build.</h2>"), "{html}");
    assert_eq!(html.matches("class=\"btn ").count(), 2, "{html}");
    for forbidden in ["<img", "<svg", "<picture", "<figure", "<video", "<canvas", "<pre", "<code", "hero-terminal", "hero-diagram", "hero-devices"] {
        assert!(!html.contains(forbidden), "the band has {forbidden}: {html}");
    }
}

#[test]
fn a_band_without_a_line_has_the_buttons_and_no_heading_and_no_label() {
    let html = band_for("ui", &page("ui"));
    assert!(html.starts_with("<section class=\"cta-band\">"), "{html}");
    assert!(!html.contains("<h2") && !html.contains("aria-labelledby") && !html.contains("cta-band-heading"), "{html}");
    assert_eq!(html.matches("class=\"btn ").count(), 2, "the buttons stay: {html}");
    assert!(html.contains("<p class=\"cta-band-actions\">"), "{html}");
    assert!(!html.contains("waiting"), "{html}");
    // a band with a line still has the heading it is named by
    let with = band_html(Some("One."), &["<a class=\"btn\" href=\"/\">Go</a>".to_string()]);
    assert!(with.contains("aria-labelledby=\"cta-band-heading\"") && with.contains("<h2 id=\"cta-band-heading\">One.</h2>"), "{with}");
}

#[test]
fn the_buttons_of_the_band_are_the_buttons_of_the_top_band_with_the_same_labels_and_targets() {
    let page = page("ci");
    let top = buttons_of(&page);
    let band = band_for("ci", &page);
    let start = band.find("<p class=\"cta-band-actions\">").unwrap();
    let in_band = &band[start..start + band[start..].find("</p>").unwrap()];
    assert_eq!(top.len(), 2);
    assert_eq!(in_band.matches("<a ").count(), top.len());
    let mut at = 0;
    for button in &top {
        let found = in_band[at..].find(button.as_str()).unwrap_or_else(|| panic!("{button} is not in the band: {band}"));
        at += found + button.len();
    }
}

#[test]
fn the_text_of_the_line_is_escaped() {
    let html = band_html(Some("Q & A <b>\"now\"</b>"), &["<a class=\"btn\" href=\"/\">Go</a>".to_string()]);
    assert!(html.contains("Q &amp; A &lt;b&gt;&quot;now&quot;&lt;/b&gt;"), "{html}");
}

#[test]
fn the_marker_names_the_product() {
    assert_eq!(marker("ci"), "<!-- CLOSING_BAND ci -->");
    assert!(marker("ci").starts_with(MARKER_START));
}

fn heroes() -> Vec<Hero> {
    CTA_PRODUCTS
        .iter()
        .map(|p| Hero {
            product: p.to_string(),
            name: p.to_string(),
            file: format!("{p}.webp"),
            alt: format!("The {p} on a desktop and on a phone."),
            width: 1200,
            height: 760,
            bytes: 50_000,
        })
        .collect()
}

#[test]
fn the_filled_page_ends_with_the_band_before_the_footer_and_has_no_marker_left() {
    let filled = hero_devices::fill_page(&page("ci"), &heroes()).expect("the page has markers");
    assert!(!filled.contains(hero_devices::MARKER_START), "{filled}");
    assert!(!filled.contains(MARKER_START), "{filled}");
    let band = filled.find("<section class=\"cta-band\"").expect("the band");
    let footer = filled.find("<footer>").expect("the footer");
    let main_end = filled.find("</main>").expect("the end of main");
    assert!(main_end < band && band < footer, "the band is after the blocks and before the footer");
    assert_eq!(filled.matches("<section class=\"cta-band\"").count(), 1);
    // nothing but the footer comes after the band
    let after = &filled[band..];
    let band_end = after.find("</section>").unwrap() + "</section>".len();
    let rest = after[band_end..].replace(['\n', ' '], "");
    assert_eq!(rest, "<footer>Footer</footer></body></html>");
}

#[test]
fn the_picture_stands_in_the_top_band_and_the_band_has_none() {
    let filled = hero_devices::fill_page(&page("ci"), &heroes()).unwrap();
    let top_end = filled.find("</section>").unwrap();
    let picture = filled.find("<figure class=\"hero-devices\">").expect("the picture");
    assert!(picture < top_end, "the picture is in the top band");
    assert_eq!(filled.matches("<img ").count(), 1, "one picture on the page, none in the band");
    let band = &filled[filled.find("<section class=\"cta-band\"").unwrap()..];
    assert!(!band.contains("<img"), "{band}");
}

#[test]
fn a_page_without_a_picture_of_its_product_gets_the_empty_panel_and_one_without_a_button_loses_only_the_band_marker() {
    let mut list = heroes();
    list.retain(|h| h.product != "ci");
    let filled = hero_devices::fill_page(&page("ci"), &list).unwrap();
    assert!(filled.contains("<figure class=\"hero-devices hero-devices-empty\" aria-hidden=\"true\"></figure>"), "{filled}");
    assert!(!filled.contains("<img"), "{filled}");
    assert!(filled.contains("cta-band"), "the band does not depend on the picture");
    let bare = "<section class=\"hero\"><div class=\"container\"><h1>T</h1></div></section><main></main><!-- CLOSING_BAND ci --><footer></footer>";
    let filled = hero_devices::fill_page(bare, &heroes()).unwrap();
    assert!(!filled.contains("cta-band") && !filled.contains("CLOSING_BAND"), "{filled}");
}

#[test]
fn the_page_of_a_product_with_no_band_loses_only_its_marker() {
    for product in ["workspace", "storage", "sdk"] {
        let filled = hero_devices::fill_page(&page(product), &heroes()).expect("the page has markers");
        assert!(!filled.contains("cta-band") && !filled.contains(MARKER_START), "{product}: {filled}");
        assert!(filled.contains("<main>") && filled.contains("<footer>Footer</footer>"), "{product}: the rest of the page stays");
    }
}

#[test]
fn a_page_without_a_marker_is_not_touched() {
    assert_eq!(hero_devices::fill_page("<html><body>Hello</body></html>", &heroes()), None);
}

#[test]
fn a_site_is_filled_page_by_page_and_the_lint_finds_a_marker_that_is_left() {
    let site = tempfile::tempdir().unwrap();
    fs::create_dir_all(site.path().join("ci")).unwrap();
    fs::write(site.path().join("ci/index.html"), page("ci")).unwrap();
    fs::write(site.path().join("index.html"), "<html>plain</html>").unwrap();
    assert!(!hero_devices::markers_left(site.path()).is_empty(), "the markers are in the page before it is filled");
    assert_eq!(hero_devices::fill_tree(site.path(), &heroes()).unwrap(), 1);
    assert_eq!(hero_devices::markers_left(site.path()), Vec::<String>::new());
    assert_eq!(fs::read_to_string(site.path().join("index.html")).unwrap(), "<html>plain</html>");
    // a marker typed in another way is the case the lint is for
    fs::write(site.path().join("x.html"), "<!-- CLOSING_BAND ci --").unwrap();
    let left = hero_devices::markers_left(site.path());
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].starts_with("x.html still has the marker"), "{left:?}");
}

/// The block of the rule that opens at the start of `text` (`@media ... { ... }`), from its first brace to the one that closes it.
fn block_at(text: &str) -> &str {
    let open = text.find('{').expect("a block opens");
    let mut depth = 0;
    for (i, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("the block is not closed");
}

#[test]
fn the_css_has_the_rules_of_the_band_and_a_phone_rule_that_stacks_the_buttons() {
    let css = FLORA;
    let band = css.find(".cta-band {").expect("flora.css has no rule for the band");
    let rule = block_at(&css[band..]);
    assert!(rule.contains("var(--fl-band)"), "the band has the colour of the top band: {rule}");
    assert!(rule.contains("text-align: right"), "{rule}");
    assert!(!rule.contains("background-image"), "the band has no picture: {rule}");
    assert!(css.contains(".cta-band-actions {"), "flora.css has no rule for the buttons of the band");
    // the rule for a phone follows the rules of the band: one under the other, as wide as the screen
    let phone = css[band..].find("@media (max-width: 600px) {").map(|i| band + i).expect("a rule for a phone after the rules of the band");
    let block = block_at(&css[phone..]);
    assert!(block.contains(".cta-band-actions {") && block.contains("flex-direction: column"), "the buttons are stacked on a phone: {block}");
    assert!(block.contains("width: 100%"), "the buttons are as wide as the phone: {block}");
    assert!(block.contains(".cta-band h2") && block.contains(".cta-band {"), "the band is lower and its line smaller on a phone: {block}");
}

#[test]
fn the_css_has_the_rules_of_the_picture_and_it_stays_on_a_phone() {
    let css = FLORA;
    let picture = css.find(".hero .hero-devices {").expect("flora.css has no rule for the picture of the top band");
    let rule = block_at(&css[picture..]);
    assert!(rule.contains("order: 2") && rule.contains("min-width: 0") && rule.contains("max-width"), "{rule}");
    let image = css.find(".hero-devices-img {").expect("flora.css has no rule for the image");
    assert!(block_at(&css[image..]).contains("drop-shadow"), "the shadow follows the cut corners");
    assert!(block_at(&css[image..]).contains("width: 100%"));
    // a phone: the picture is centred under the words, and nothing hides it at any width
    let phone = css[picture..].find("@media (max-width: 768px) {").map(|i| picture + i).expect("a rule for a phone after the picture");
    assert!(block_at(&css[phone..]).contains(".hero .hero-devices"), "{}", block_at(&css[phone..]));
    for hidden in css.match_indices("hero-devices").map(|(i, _)| block_at(&css[i..]).to_string()) {
        assert!(!hidden.contains("display: none"), "the picture is hidden: {hidden}");
    }
    let ui = LANDING;
    assert!(!ui.contains(".ui-hero-side .hero-devices"), "/ui has no product picture beside its release box");
}

/// The page has the marker of the closing band once, at the end of its main part: after the blocks, before `</main>` and the footer.
pub(crate) fn assert_ends_with_the_marker(html: &str, product: &str) {
    let at = html.find(&marker(product)).unwrap_or_else(|| panic!("{product}: no marker"));
    assert_eq!(html.matches(MARKER_START).count(), 1, "{product}");
    let main_end = html.find("</main>").expect("the main part ends");
    assert!(html[at + marker(product).len()..main_end].trim().is_empty(), "{product}: nothing but the marker before </main>");
    assert!(main_end < html.find("<footer").expect("the footer"), "{product}: the marker is above the footer");
    assert!(html[..at].contains("<section class=\"hero\""), "{product}: the marker is below the top band");
}

#[test]
fn the_front_pages_of_ci_and_pages_end_their_main_part_with_the_marker_before_the_footer() {
    let map = crate::docgen::site_map::SiteMap::embedded();
    let written = crate::docgen::product_page::pages(&map);
    for product in ["ci", "pages"] {
        let html = &written.iter().find(|(p, _)| p == product).unwrap_or_else(|| panic!("{product}")).1;
        assert_ends_with_the_marker(html, product);
    }
}

#[test]
fn the_shell_puts_no_marker_in_any_page_so_the_tool_pages_and_the_other_pages_of_a_product_have_no_band() {
    for id in ["ci", "pages", "sdk", "storage", "app-drive", "workspace-apps", "workspace-faq", "storage-docs", "sdk-docs", "storage-releases", "ci-docs", "pages-proxy-docs"] {
        let html = crate::docgen::product_page::shell("Title - Azlin", "blue", id, "<p>Blocks.</p>");
        assert!(!html.contains(MARKER_START), "{id}");
    }
    // the pages of the three tools carry the id of their product, and have no band
    let map = crate::docgen::site_map::SiteMap::embedded();
    let tools = crate::docgen::tool_pages::pages(&map).expect("the tool pages");
    assert!(tools.len() >= 3, "{}", tools.len());
    for (path, html) in &tools {
        assert!(!html.contains(MARKER_START) && !html.contains("cta-band"), "{path}: a tool page has no closing band");
    }
}

#[test]
fn the_two_templates_that_are_no_product_pages_carry_the_markers_of_their_product() {
    let front = include_str!("../../templates/azlin-index.template.html");
    assert!(front.contains(&hero_devices::marker("workspace")), "the front page has no place for its picture");
    assert!(front.contains(&marker("workspace")), "the front page has no closing band");
    assert!(front.find(&marker("workspace")).unwrap() < front.find("</main>").unwrap());
    assert!(front.find(&hero_devices::marker("workspace")).unwrap() < front.find("</section>").unwrap(), "the picture is in the top band");
    let ui = include_str!("../../templates/index.template.html");
    assert!(!ui.contains(&hero_devices::marker("ui")) && ui.contains(&marker("ui")));
    assert!(ui.find(&marker("ui")).unwrap() < ui.find("</main>").unwrap());
    let hero_end = ui.find("</section>").unwrap();
    let release = ui.find("id=\"latestrelease\"").expect("the release box is the hero media of /ui");
    assert!(release < hero_end, "the release box is in the top band of /ui");
    assert!(ui.find("ui-hero-side").unwrap() < release, "the release box of /ui is in its right column");
}

#[test]
fn the_top_band_of_the_ui_framework_has_get_started_and_browse_widgets_and_no_api_docs_button() {
    let ui = include_str!("../../templates/index.template.html");
    let buttons = buttons_of(ui);
    assert_eq!(
        buttons,
        vec![
            "<a href=\"/ui/guide\" class=\"btn btn-primary btn-hero-primary\">Get started</a>".to_string(),
            "<a href=\"/ui/widgets\" class=\"btn btn-secondary btn-hero-secondary\">Browse Widgets</a>".to_string(),
        ]
    );
    let band = &ui[..ui.find("</section>").unwrap()];
    assert!(!band.contains("API docs →") && !band.contains("API Docs"), "the button to the API is gone from the band");
    // the button leads to the page of the widgets that the site map lists
    let map = crate::docgen::site_map::SiteMap::embedded();
    assert!(map.product("ui").unwrap().pages().any(|p| p.id == "widgets" && p.href == "/ui/widgets"));
    // the closing band of /ui takes the same two buttons and has no line
    let band = band_for("ui", ui);
    assert!(band.contains("Browse Widgets") && band.contains("Get started") && !band.contains("<h2"), "{band}");
}
