use super::*;

fn page() -> String {
    azlin_page(
        &AzlinPage {
            title: "t".to_string(),
            active_nav: "guide",
            head_extra: String::new(),
            page_css: None,
            main_html: "<p>x</p>".to_string(),
        },
        false,
    )
}

#[test]
fn a_page_has_the_product_navigation_once() {
    let html = page();
    let products = site_map::SiteMap::embedded().public_products().len();
    assert_eq!(html.matches("<ul class=\"nav-links\">").count(), 1);
    assert_eq!(html.matches("fl-tab\"").count(), products);
    assert_eq!(html.matches("<aside class=\"mobile-menu\"").count(), 1);
}

#[test]
fn the_footer_is_the_line_it_was_and_repeats_no_navigation() {
    let footer = azlin_footer();
    for repeated in [
        "<ul",
        "<nav",
        "class=\"nav-links\"",
        "fl-tab",
        "docs-footer-nav",
        "docs-footer-tools",
        "Server tools",
        "UI Framework",
        "Workspace",
    ] {
        assert!(!footer.contains(repeated), "the footer carries {repeated}");
    }
    assert!(footer.contains("A.M.D.G."));
}

#[test]
fn the_landing_templates_carry_the_navigation_marker_once_and_no_skip_link_of_their_own() {
    for (name, html) in [
        (
            "index.template.html",
            include_str!("../../templates/index.template.html"),
        ),
        (
            "azlin-index.template.html",
            include_str!("../../templates/azlin-index.template.html"),
        ),
        (
            "product.template.html",
            include_str!("../../templates/product.template.html"),
        ),
    ] {
        assert_eq!(html.matches("<!-- NAV -->").count(), 1, "{name}");
        assert_eq!(
            html.matches("skip-to-content").count(),
            0,
            "{name} writes a skip link the navigation writes"
        );
    }
}

/// On the pages of a product the glass disc of the orb takes its color: both orbs hold the mark
/// with the stops of the accent. Elsewhere they hold the blue of the logo. The ids of the two marks
/// differ. The well and the collar are the same on every page.
#[test]
fn the_orb_holds_the_mark_in_the_color_of_the_product_and_the_blue_logo_elsewhere() {
    let map = apps::site_map();
    for product in map.public_products() {
        let home = product.home().unwrap();
        let html = azlin_nav(&home.id);
        let tones = orb::tones(include_str!("../../templates/flora.css"), &product.accent).unwrap();
        assert_eq!(
            html.matches(&format!("<stop stop-color=\"{}\" offset=\"0\"/>", tones.hi)).count(),
            2,
            "{}",
            product.id
        );
        assert_eq!(html.matches("<svg class=\"nav-brand-logo\"").count(), 2, "{}", product.id);
        assert!(!html.contains("src=\"/logo.svg\""), "{}", product.id);
    }
    let html = azlin_nav("nowhere");
    assert_eq!(html.matches("<stop stop-color=\"#0071d3\" offset=\"0\"/>").count(), 2);
}

#[test]
fn the_ids_of_the_two_orbs_are_unique_in_the_navigation() {
    let html = azlin_nav("workspace");
    let mut ids: Vec<&str> = html
        .split("id=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), all, "an id is used twice in the navigation");
    assert!(html.contains("id=\"orb-h-a\"") && html.contains("id=\"orb-m-a\""));
}

#[test]
fn the_ring_is_the_same_on_every_page() {
    let rest = |html: &str| {
        let a = html.find("<span class=\"fl-orb-well\"").unwrap();
        let b = html.find("<span class=\"fl-orb-stone\">").unwrap();
        html[a..b].to_string()
    };
    assert_eq!(rest(&azlin_nav("workspace")), rest(&azlin_nav("ci")));
    assert_eq!(rest(&azlin_nav("workspace")), rest(&azlin_nav("nowhere")));
    assert!(!azlin_nav("workspace").contains("<div class=\"nav-right\" data-accent"));
}

#[test]
fn a_page_names_erp_and_present_once_in_the_flyover_and_once_in_the_drawer_and_never_the_reader() {
    let html = page();
    for entry in ["<li><a href=\"/apps/erp\">ERP</a></li>", "<li><a href=\"/apps/present\">Present</a></li>"] {
        assert_eq!(html.matches(entry).count(), 2, "{entry}: the flyover and the drawer");
    }
    assert!(!html.contains("/apps/reader") && !html.contains(">Reader<"), "the Reader is in no menu");
    assert!(!html.contains(">Show<"), "the app is called Present");
}
