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
        "class=\"nav-links\"",
        "fl-tab",
        "docs-footer-nav",
        "<ul",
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

/// On the pages of a product the ring and the glow of the orb take its color. Elsewhere they stay
/// gold.
#[test]
fn the_orb_takes_the_color_of_the_product_and_stays_gold_on_other_pages() {
    let map = apps::site_map();
    for product in map.public_products() {
        let home = product.home().unwrap();
        let html = azlin_nav(&home.id);
        assert!(
            html.contains(&format!(
                "<div class=\"nav-right\" data-accent=\"{}\">",
                product.accent
            )),
            "{}",
            product.id
        );
    }
    let html = azlin_nav("nowhere");
    assert!(html.contains("<div class=\"nav-right\">"), "{html}");
}
