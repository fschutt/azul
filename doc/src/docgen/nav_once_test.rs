use super::*;
use crate::docgen::heading_scale_test::FLORA;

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

