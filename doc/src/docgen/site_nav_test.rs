use std::collections::BTreeSet;

use super::*;
use crate::docgen::heading_scale_test::{css_rule, FLORA, PRODUCT};

/// Two public products, a planned page, and a product with nothing public.
const MAP: &str = r#"
[[product]]
id = "alpha"
name = "Alpha & Co"
short = "Alpha"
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
short = "Beta"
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
short = "Gamma"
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
    assert!(
        html.find("fl-tab-long\">Alpha &amp; Co</span>").unwrap()
            < html.find("fl-tab-long\">Beta</span>").unwrap()
    );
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
        let tab = format!(">{}</span></a>\n<div class=\"fl-fly\"", esc(&product.short));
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
fn a_standalone_page_is_listed_and_marked_but_it_lights_no_tab_and_has_no_banner() {
    // `beta-blog` stands in the menu of a product that is in beta, and belongs to no product
    let text = MAP.replace(
        "[[product.group.page]]\nid = \"beta-home\"\ntitle = \"Overview\"\nhref = \"/beta\"\n",
        "[[product.group.page]]\nid = \"beta-home\"\ntitle = \"Overview\"\nhref = \"/beta\"\n\n[[product.group.page]]\nid = \"beta-blog\"\ntitle = \"Blog\"\nhref = \"/blog\"\nstandalone = true\n",
    );
    let m = SiteMap::parse(&text).unwrap_or_else(|p| panic!("{p:?}"));
    assert!(m.product_of("beta-blog").is_none(), "a standalone page has no product");
    assert!(m.product_of("beta-home").is_some());
    let tabs = tabs_html(&m, "beta-blog");
    assert!(tabs.contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"), "{tabs}");
    assert_eq!(tabs.matches("aria-current=\"true\"").count(), 0, "no tab is lit: {tabs}");
    assert!(!tabs.contains("href=\"/beta\" aria-current"), "{tabs}");
    assert_eq!(banner_html(&m, "beta-blog"), "", "the banner is the one of a product");
    // the orb opens the default flyover, as it does on any page of no product
    let marked = tabs.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(marked.is_some_and(|i| i.contains("aria-controls=\"fly-alpha\"")), "{tabs}");
    // the drawer lists it too, marked
    assert!(drawer_html(&m, "beta-blog").contains("<li><a href=\"/blog\" aria-current=\"page\">Blog</a></li>"));
}

#[test]
fn the_first_page_of_a_product_cannot_be_standalone() {
    let text = MAP.replace("href = \"/beta\"\n", "href = \"/beta\"\nstandalone = true\n");
    let problems = SiteMap::parse(&text).unwrap_err();
    assert!(problems.iter().any(|p| p.contains("not standalone")), "{problems:?}");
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
fn the_drawer_lists_the_groups_and_pages_of_a_product_under_its_name() {
    let html = drawer_html(&map(), "alpha-home");
    let at = |needle: &str| html.find(needle).unwrap_or_else(|| panic!("{needle} in {html}"));
    let alpha = at("Alpha &amp; Co</a>");
    let start = at("<ul aria-label=\"Start\">");
    let guide = at("<li><a href=\"/alpha/guide\">Guide</a></li>");
    let project = at("<ul aria-label=\"Project\">");
    let beta = at("Beta</a>");
    assert!(
        alpha < start && start < guide && guide < project && project < beta,
        "{html}"
    );
    assert_eq!(
        html.matches("href=\"/alpha/\"").count(),
        2,
        "the button of the product and its overview in the first group: {html}"
    );
}

/// The two lists come from one function, and a test keeps it so: the groups and the pages are
/// the same, in the same order.
#[test]
fn the_flyovers_and_the_drawer_list_the_same_groups_in_the_same_order() {
    let lists = |html: &str| -> Vec<String> {
        html.split("<ul aria-label=\"")
            .skip(1)
            .map(|rest| rest.split("</ul>").next().unwrap_or("").to_string())
            .collect()
    };
    for m in [map(), SiteMap::embedded()] {
        assert_eq!(
            lists(&drawer_html(&m, "x")),
            lists(&tabs_html(&m, "x")),
            "the drawer and the flyovers differ"
        );
    }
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
    assert_eq!(
        html.matches("aria-current").count(),
        2,
        "the page, and the button of its product: {html}"
    );
    assert!(
        html.contains("fl-m-head\" href=\"/alpha/\" aria-current=\"true\""),
        "{html}"
    );
}

#[test]
fn every_product_block_of_the_drawer_has_the_button_of_its_product() {
    let m = map();
    let html = drawer_html(&m, "beta-home");
    for (name, href) in [("Alpha &amp; Co", "/alpha/"), ("Beta", "/beta")] {
        assert!(
            html.contains(&format!(
                "class=\"btn btn-primary fl-tab fl-m-head\" href=\"{href}\""
            )),
            "{name} in {html}"
        );
    }
    assert_eq!(html.matches("data-accent=").count(), 2, "{html}");
    assert!(html.contains("data-accent=\"green\""), "{html}");
}

// ---- the orb ---------------------------------------------------------------------------------

#[test]
fn the_orb_opens_the_flyover_of_the_current_product() {
    let m = map();
    for (page, product) in [("alpha-guide", "alpha"), ("beta-home", "beta")] {
        let html = tabs_html(&m, page);
        assert_eq!(html.matches("data-orb").count(), 1, "{html}");
        let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
        assert!(
            marked.is_some_and(|i| i.contains(&format!("aria-controls=\"fly-{product}\""))),
            "{page}: {html}"
        );
    }
}

#[test]
fn on_a_page_of_no_product_the_orb_opens_the_workspace_else_the_first_product() {
    let real = SiteMap::embedded();
    let html = tabs_html(&real, "nowhere");
    let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(
        marked.is_some_and(|i| i.contains("aria-controls=\"fly-workspace\"")),
        "{html}"
    );
    // a map without a Workspace falls back to the first product
    let html = tabs_html(&map(), "nowhere");
    let marked = html.split("<li class=\"nav-item\"").find(|i| i.contains("data-orb"));
    assert!(
        marked.is_some_and(|i| i.contains("aria-controls=\"fly-alpha\"")),
        "{html}"
    );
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
        html.contains("<div class=\"container fl-beta-in\">"),
        "the content stands in the container of the strip: {html}"
    );
    assert!(
        html.contains("<span>Product still in Beta:</span> <button type=\"button\" class=\"btn btn-secondary fl-notify\" data-i18n-en data-notify=\"beta\">Get notified</button>"),
        "{html}"
    );
    assert!(
        html.contains("role=\"region\" aria-label=\"Beta notice\""),
        "{html}"
    );
}

#[test]
fn without_script_the_sign_up_is_a_link_to_the_sign_up_page() {
    let html = banner_html(&map(), "beta-home");
    assert!(html.contains("<noscript><a class=\"btn btn-secondary fl-notify\" href=\"/notify.html?product=beta\">Get notified</a></noscript>"), "{html}");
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

// ---- the short labels of the tabs --------------------------------------------------------------

static NAV_JS: &str = include_str!("../../templates/site-nav.js");

/// The block of `css` that opens with `head`, up to its closing brace at the start of a line.
fn css_block<'a>(css: &'a str, head: &str) -> &'a str {
    let start = css
        .find(head)
        .unwrap_or_else(|| panic!("the stylesheet has no block `{head}`"));
    let end = css[start..].find("\n}\n").expect("the block is never closed") + start;
    &css[start..end]
}

#[test]
fn the_accessible_name_of_a_tab_is_the_long_name() {
    let html = tabs_html(&map(), "alpha-home");
    assert!(html.contains(" aria-label=\"Alpha &amp; Co\" aria-expanded=\"false\""), "{html}");
    assert!(html.contains(" aria-label=\"Beta\" aria-expanded=\"false\""), "{html}");
    assert!(
        !html.contains("fl-tab-long\" aria-hidden"),
        "the long label is not hidden from the reader: {html}"
    );
}

// ---- the entries of the menus: an underline, not a button ---------------------------------------

#[test]
fn an_unlinked_page_is_plain_text_in_the_flyover_and_the_drawer() {
    let mut map = map();
    for page in map.products[0].groups.iter_mut().flat_map(|g| g.pages.iter_mut()) {
        if page.id == "alpha-guide" {
            page.linked = false;
        }
    }
    for html in [tabs_html(&map, "alpha-home"), drawer_html(&map, "alpha-home")] {
        assert!(html.contains("<li><span class=\"fl-plain\">Guide</span></li>"), "{html}");
        assert!(!html.contains("/alpha/guide"), "no link and no address: {html}");
        assert!(html.contains("<li><a href=\"/alpha/\" aria-current=\"page\">Overview</a></li>"), "the others stay links: {html}");
    }
}

#[test]
fn the_apps_of_the_workspace_are_in_the_flyover_and_the_drawer_and_the_hidden_demos_are_in_no_menu() {
    let map = crate::docgen::apps::site_map();
    for html in [tabs_html(&map, "workspace"), drawer_html(&map, "workspace")] {
        // the group Development lists its four apps in order, as links
        let open = html.find("<ul aria-label=\"Development\">").expect("the group Development");
        let development = &html[open..open + html[open..].find("</ul>").unwrap()];
        let entries: Vec<&str> = development.split("<li>").skip(1).collect();
        assert_eq!(
            entries,
            [
                "<a href=\"/apps/code\">Code</a></li>\n",
                "<a href=\"/apps/review\">Review</a></li>\n",
                "<a href=\"/apps/companion\">Review Companion</a></li>\n",
                "<a href=\"/apps/builder\">Builder</a></li>\n",
            ],
            "{development}"
        );
        assert!(!html.contains("aria-label=\"Personal\""), "the group Personal is gone");
        for hidden in ["Reader", "Terminal", "Maps", "News", "Player", "ERP"] {
            assert!(!html.contains(&format!(">{hidden}<")), "{hidden} is in no menu");
        }
        assert!(!html.contains("/apps/reader") && !html.contains("/apps/erp"), "a hidden demo is in no menu");
        assert!(html.contains("<li><a href=\"/apps/passwords\">Passwords</a></li>"), "{html}");
        // the presentation app has the name of the app
        assert!(html.contains("<li><a href=\"/apps/present\">Present</a></li>"), "{html}");
        assert!(!html.contains(">Show<"), "{html}");
    }
}
