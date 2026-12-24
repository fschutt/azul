//! The table of the database vendors: only pages of the vendor itself, no mark of a paid link, and an order that is on the page.

use super::*;

const LANGUAGES: [PageLanguage; 2] = [PageLanguage::English, PageLanguage::German];

fn ids(list: &[&'static DbVendor]) -> Vec<&'static str> {
    list.iter().map(|vendor| vendor.id).collect()
}

#[test]
fn every_page_is_https_at_the_vendor_and_carries_nothing_that_pays_or_counts() {
    let own = [("planetscale", "https://app.planetscale.com/"), ("stackhero", "https://www.stackhero.io/"), ("tidb", "https://tidbcloud.com/")];
    assert_eq!(DB_VENDORS.len(), own.len());
    for (id, at) in own {
        let vendor = vendor(id).unwrap();
        for language in LANGUAGES {
            let page = vendor.page(language);
            let rest = page.strip_prefix(at).unwrap_or_else(|| panic!("{page} is not at {at}"));
            assert!(!rest.is_empty() && !rest.contains(['?', '#', '@']), "{page}");
            assert!(!vendor.button(language).is_empty());
        }
    }
}

#[test]
fn every_vendor_says_what_it_costs_where_it_stands_and_where_that_was_read() {
    for vendor in &DB_VENDORS {
        assert!(!vendor.steps.is_empty() && !vendor.sources.is_empty() && vendor.disk_gb > 0, "{}", vendor.id);
        assert!(vendor.sources.iter().all(|source| source.starts_with("https://")));
        match vendor.places {
            Places::Countries(list) => {
                assert!(!list.is_empty() && list.windows(2).all(|pair| pair[0] < pair[1]), "{} is not sorted", vendor.id);
                assert!(list.iter().all(|code| code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_uppercase())));
            }
            Places::EuropeOrUsa => {}
        }
        for language in LANGUAGES {
            assert_eq!(vendor.price.currency(language).is_none(), matches!(vendor.price, Price::FreeUpTo { .. }), "{}", vendor.id);
        }
    }
    assert!(DB_VENDORS.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[test]
fn the_list_goes_by_the_price_or_by_the_name() {
    assert_eq!(DbSort::default(), DbSort::Price);
    assert_eq!(ids(&lines(DbSort::Price)), ["tidb", "stackhero", "planetscale"]);
    assert_eq!(ids(&lines(DbSort::Name)), ["planetscale", "stackhero", "tidb"]);
}
