// Tests of story.rs. This file is the body of the module `story_test`.

use super::*;

fn map() -> SiteMap {
    crate::docgen::apps::site_map()
}

#[test]
fn every_public_product_has_a_line_and_a_card_on_the_pages_of_the_others() {
    let map = map();
    // the product of the front page has no line: the cards stand on its own page
    let public: Vec<&str> = map.products.iter().filter(|p| p.is_public() && has_line(&p.id)).map(|p| p.id.as_str()).collect();
    assert!(public.len() >= 4, "{public:?}");
    assert!(!has_line("workspace"), "the front page's product has a line nobody shows");
    for current in &public {
        let html = section_html(&map, current);
        let others = public.iter().filter(|o| o != &current).count();
        assert_eq!(html.matches("<article class=\"feature-card story-card\"").count(), others, "{current}: {html}");
        assert!(!html.contains(&format!("data-story=\"{current}\"")), "{current} has a card on its own page");
        for other in public.iter().filter(|o| o != &current) {
            let line = l10n::plain(&line_key(other));
            assert!(!line.trim().is_empty(), "{other} has no line");
            assert!(html.contains(&format!("data-story=\"{other}\"")), "{current}: no card of {other}");
        }
    }
}

#[test]
fn a_card_is_a_heading_that_is_no_link_a_line_and_a_button_to_the_overview() {
    let map = map();
    let html = section_html(&map, "workspace");
    for card in html.split("<article ").skip(1) {
        let heading = &card[card.find("<h3>").expect("a heading")..card.find("</h3>").expect("the end of the heading")];
        assert!(!heading.contains("<a "), "the heading is a link: {heading}");
        assert!(card.contains("<div class=\"app-copy app-card-text\"><p>"), "no line: {card}");
        assert_eq!(card.matches("<a class=\"btn btn-secondary\" href=\"").count(), 1, "one button: {card}");
    }
    let ci = map.product("ci").unwrap().home().unwrap().href.clone();
    assert!(html.contains(&format!("href=\"{ci}\"")), "{html}");
    assert_eq!(html.matches("<h2 id=\"story-heading\">").count(), 1, "{html}");
    // the cards stand in the order of the site map
    let at = |id: &str| html.find(&format!("data-story=\"{id}\"")).unwrap_or_else(|| panic!("{id}: {html}"));
    assert!(at("ui") < at("storage") && at("storage") < at("sdk") && at("sdk") < at("ci") && at("ci") < at("pages"));
}

#[test]
fn the_section_does_not_end_with_a_paragraph_that_is_a_link() {
    let html = section_html(&map(), "sdk");
    assert!(html.trim_end().ends_with("</a>\n</article>\n</div>\n</div>\n</section>"), "{html}");
}

#[test]
fn a_line_is_one_short_sentence() {
    for product in map().products.iter().filter(|p| has_line(&p.id)) {
        let line = l10n::plain(&line_key(&product.id));
        let words = line.split_whitespace().count();
        assert!((4..=22).contains(&words), "{}: {words} words: {line}", product.id);
        assert!(line.ends_with('.') && !line.contains('\n'), "{}: {line}", product.id);
    }
}

#[test]
fn only_the_front_page_has_the_cards_and_it_has_them_above_the_questions() {
    let template = include_str!("../../templates/azlin-index.template.html");
    assert_eq!(template.matches(MARKER).count(), 1);
    assert!(template.find(MARKER).unwrap() < template.find("id=\"faq\"").unwrap(), "the cards stand above the questions");
    assert!(template.find("id=\"apps\"").unwrap() < template.find(MARKER).unwrap(), "the cards stand under the apps");
    let map = map();
    for (path, html) in crate::docgen::product_page::pages_for(&map, None) {
        assert!(!html.contains("story-heading"), "{path}: the cards of the other products are on the front page only");
    }
    assert!(!include_str!("../../templates/index.template.html").contains("STORY_PRODUCTS"));
}
