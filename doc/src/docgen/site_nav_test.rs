use std::collections::BTreeSet;

use super::*;

/// Two public products, a planned page, and a product with nothing public.
const MAP: &str = r#"
[[product]]
id = "alpha"
name = "Alpha & Co"
accent = "blue"
status = "available"
beta = false

[[product.group]]
title = "Start"

[[product.group.page]]
id = "alpha-home"
title = "Overview"
href = "/alpha/"

[[product.group.page]]
id = "alpha-guide"
title = "Guide"
href = "/alpha/guide"

[[product.group.page]]
id = "alpha-later"
title = "Later"
href = "/alpha/later"
planned = true

[[product.group]]
title = "Project"

[[product.group.page]]
id = "alpha-code"
title = "Code"
href = "https://example.org/alpha"
external = true

[[product]]
id = "beta"
name = "Beta"
accent = "green"
status = "beta"
beta = true

[[product.group]]
title = "About"

[[product.group.page]]
id = "beta-home"
title = "Overview"
href = "/beta"

[[product]]
id = "gamma"
name = "Gamma"
accent = "red"
status = "planned"
beta = true

[[product.group]]
title = "About"

[[product.group.page]]
id = "gamma-home"
title = "Overview"
href = "/gamma"
planned = true
"#;

fn map() -> SiteMap {
    SiteMap::parse(MAP).unwrap_or_else(|p| panic!("the test map is invalid: {p:?}"))
}

/// Every `href="..."` of `html`.
fn hrefs(html: &str) -> BTreeSet<String> {
    html.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn there_is_one_tab_per_public_product_in_the_order_of_the_map() {
    let html = tabs_html(&map(), "alpha-home");
    assert_eq!(html.matches("fl-tab\"").count(), 2, "{html}");
    assert!(html.find("Alpha &amp; Co</a>").unwrap() < html.find("Beta</a>").unwrap());
    assert!(
        !html.contains("Gamma"),
        "a product with no public page has no tab"
    );
}

/// The product navigation is on a page once. The footer and the drawer do not repeat the tabs.
#[test]
fn the_tabs_are_on_a_page_once() {
    let m = map();
    let html = tabs_html(&m, "alpha-home");
    assert_eq!(
        html.matches("<ul class=\"nav-links\">").count(),
        1,
        "{html}"
    );
    for product in m.public_products() {
        let tab = format!(">{}</a>\n<div class=\"fl-fly\"", esc(&product.name));
        assert_eq!(html.matches(&tab).count(), 1, "{}", product.name);
    }
}

#[test]
fn every_tab_is_a_plain_link_to_the_overview_of_its_product() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(
        html.contains("class=\"btn btn-primary fl-tab\" href=\"/alpha/\""),
        "{html}"
    );
    assert!(
        html.contains("class=\"btn btn-primary fl-tab\" href=\"/beta\""),
        "{html}"
    );
}

#[test]
fn only_the_tab_of_the_current_product_is_marked_current() {
    let html = tabs_html(&map(), "beta-home");
    assert_eq!(
        html.matches("fl-tab\" href=\"/beta\" aria-current=\"page\"")
            .count(),
        1,
        "{html}"
    );
    assert!(
        !html.contains("fl-tab\" href=\"/alpha/\" aria-current"),
        "{html}"
    );
}

#[test]
fn a_page_deeper_in_the_product_marks_the_tab_as_current_but_not_as_the_page() {
    let html = tabs_html(&map(), "alpha-guide");
    assert!(
        html.contains("fl-tab\" href=\"/alpha/\" aria-current=\"true\""),
        "{html}"
    );
    assert!(
        html.contains("<a href=\"/alpha/guide\" aria-current=\"page\">"),
        "{html}"
    );
}

#[test]
fn a_page_of_no_product_marks_no_tab() {
    let html = tabs_html(&map(), "nowhere");
    assert!(!html.contains("aria-current"), "{html}");
}

#[test]
fn a_tab_names_the_flyover_it_controls_and_the_flyover_exists() {
    let html = tabs_html(&map(), "alpha-home");
    for id in ["fly-alpha", "fly-beta"] {
        assert!(html.contains(&format!("aria-controls=\"{id}\"")), "{html}");
        assert!(html.contains(&format!("id=\"{id}\"")), "{html}");
    }
    assert_eq!(html.matches("aria-expanded=\"false\"").count(), 2);
}

#[test]
fn the_flyover_lists_the_groups_with_the_names_of_their_pages() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(html.contains("<ul aria-label=\"Start\">"), "{html}");
    assert!(
        html.contains("<li><a href=\"/alpha/guide\">Guide</a></li>"),
        "{html}"
    );
    assert!(html.contains("<ul aria-label=\"Project\">"), "{html}");
    assert!(
        html.contains("<li><a href=\"https://example.org/alpha\">Code</a></li>"),
        "{html}"
    );
}

/// The navigation shows names. A sentence in it needs the owner's word.
#[test]
fn the_flyover_and_the_drawer_hold_names_and_no_sentence() {
    let m = map();
    for html in [tabs_html(&m, "alpha-home"), drawer_html(&m, "alpha-home")] {
        for tag in ["<small", "<span", "<i ", "<b>"] {
            assert!(!html.contains(tag), "{tag} in {html}");
        }
        assert!(!html.contains(". "), "{html}");
    }
}

#[test]
fn a_planned_page_is_in_no_list() {
    let m = map();
    for html in [tabs_html(&m, "alpha-home"), drawer_html(&m, "alpha-home")] {
        assert!(!html.contains("/alpha/later"), "{html}");
        assert!(!html.contains("/gamma"), "{html}");
        assert!(!html.contains("Gamma"), "{html}");
    }
}

#[test]
fn the_drawer_has_the_same_links_as_the_flyovers() {
    let m = map();
    assert_eq!(
        hrefs(&drawer_html(&m, "alpha-home")),
        hrefs(&tabs_html(&m, "alpha-home"))
    );
}

#[test]
fn the_drawer_lists_every_product_with_all_its_pages_expanded() {
    let html = drawer_html(&map(), "beta-home");
    for needle in [
        "Alpha &amp; Co</a>",
        "<a href=\"/alpha/guide\">Guide</a>",
        "Beta</a>",
    ] {
        assert!(html.contains(needle), "{needle} in {html}");
    }
    assert!(!html.contains("<details"), "nothing is collapsed: {html}");
}

#[test]
fn the_drawer_lists_the_pages_of_a_product_directly_under_its_name() {
    let html = drawer_html(&map(), "alpha-home");
    let alpha = html.find("Alpha &amp; Co</a>").unwrap();
    let guide = html
        .find("<li><a href=\"/alpha/guide\">Guide</a></li>")
        .unwrap();
    let beta = html.find("Beta</a>").unwrap();
    assert!(alpha < guide && guide < beta, "{html}");
    assert_eq!(
        html.matches("href=\"/alpha/\"").count(),
        1,
        "the overview is the product name, once: {html}"
    );
}

#[test]
fn the_drawer_keeps_the_id_the_orb_points_to() {
    let html = drawer_html(&map(), "alpha-home");
    assert!(
        html.starts_with("<aside class=\"mobile-menu\" id=\"site-nav-panel\""),
        "{html}"
    );
    assert!(html.ends_with("</aside>"));
}

#[test]
fn the_current_page_is_marked_in_the_drawer() {
    let html = drawer_html(&map(), "alpha-guide");
    assert!(
        html.contains("<a href=\"/alpha/guide\" aria-current=\"page\">Guide</a>"),
        "{html}"
    );
    assert_eq!(html.matches("aria-current").count(), 1, "{html}");
}

#[test]
fn text_is_escaped() {
    assert!(tabs_html(&map(), "x").contains("Alpha &amp; Co"));
    assert!(!tabs_html(&map(), "x").contains("Alpha & Co"));
}

// ---- the beta banner -------------------------------------------------------------------------

#[test]
fn a_product_in_beta_gets_the_banner_with_the_words_and_the_button() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<span>Product still in Beta:</span> <button type=\"button\" class=\"btn btn-secondary fl-notify\" data-notify=\"beta\">Get notified</button>"),
        "{html}"
    );
    assert!(
        html.contains("role=\"region\" aria-label=\"Beta notice\""),
        "{html}"
    );
}

/// The banner has the words, the sign-up button and the close button. No other text.
#[test]
fn the_banner_holds_no_other_text() {
    let html = banner_html(&map(), "beta-home");
    let text: String = html
        .split(|c| c == '<' || c == '>')
        .enumerate()
        .filter(|(i, _)| i % 2 == 0)
        .map(|(_, t)| t.trim())
        .filter(|t| !t.is_empty() && !t.contains("localStorage"))
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(
        text, "Product still in Beta:|Get notified|Get notified|&times;",
        "{html}"
    );
}

#[test]
fn without_script_the_sign_up_is_a_link_to_the_sign_up_page() {
    let html = banner_html(&map(), "beta-home");
    assert!(html.contains("<noscript><a class=\"btn btn-secondary fl-notify\" href=\"/notify.html?product=beta\">Get notified</a></noscript>"), "{html}");
}

#[test]
fn the_banner_loads_the_sign_up_script_and_style() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<link rel=\"stylesheet\" href=\"/notify.css\">"),
        "{html}"
    );
    assert!(
        html.contains("<script src=\"/notify.js\" defer></script>"),
        "{html}"
    );
    assert_eq!(
        banner_html(&map(), "alpha-home"),
        "",
        "a page without a banner loads neither"
    );
}

#[test]
fn the_banner_has_a_real_button_named_dismiss() {
    let html = banner_html(&map(), "beta-home");
    assert!(
        html.contains("<button class=\"fl-beta-x\" type=\"button\" aria-label=\"Dismiss\">"),
        "{html}"
    );
    assert!(
        html.contains("<span aria-hidden=\"true\">&times;</span>"),
        "{html}"
    );
}

#[test]
fn the_banner_remembers_the_dismissal_per_product_and_survives_blocked_storage() {
    let html = banner_html(&map(), "beta-home");
    assert!(html.contains("data-beta=\"beta\""), "{html}");
    assert!(
        html.contains("localStorage.getItem(\"azul-beta-beta\")"),
        "{html}"
    );
    assert!(
        html.contains("try{") && html.contains("catch(e){}"),
        "{html}"
    );
}

#[test]
fn a_product_that_is_available_gets_no_banner() {
    assert_eq!(banner_html(&map(), "alpha-home"), "");
    assert_eq!(banner_html(&map(), "alpha-guide"), "");
}

#[test]
fn a_page_of_no_product_gets_no_banner() {
    assert_eq!(banner_html(&map(), "nowhere"), "");
}

#[test]
fn the_flag_in_the_map_switches_the_banner() {
    let off = MAP.replace(
        "status = \"beta\"\nbeta = true",
        "status = \"available\"\nbeta = false",
    );
    let m = SiteMap::parse(&off).unwrap();
    assert_eq!(banner_html(&m, "beta-home"), "");
}

// ---- the real map ----------------------------------------------------------------------------

#[test]
fn the_old_tab_shoulders_are_gone() {
    let m = SiteMap::embedded();
    let all = format!(
        "{}{}",
        tabs_html(&m, "overview"),
        drawer_html(&m, "overview")
    );
    for old in [
        "fl-tab-flare",
        "fl-tab-cove",
        "fl-tab-runout",
        "fl-tab-foot",
        "role=\"menuitem\"",
    ] {
        assert!(!all.contains(old), "{old} is still in the markup");
    }
}

#[test]
fn every_public_page_of_the_real_map_is_in_the_flyovers_and_the_drawer() {
    let m = SiteMap::embedded();
    let tabs = hrefs(&tabs_html(&m, "overview"));
    let drawer = hrefs(&drawer_html(&m, "overview"));
    for product in m.public_products() {
        for page in product.pages().filter(|p| p.is_public()) {
            assert!(
                tabs.contains(&page.href),
                "{} is not in a flyover",
                page.href
            );
            assert!(
                drawer.contains(&page.href),
                "{} is not in the drawer",
                page.href
            );
        }
    }
}
