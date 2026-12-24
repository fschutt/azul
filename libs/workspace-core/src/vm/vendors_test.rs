//! The table of the vendors: only pages of the vendor itself, no mark of a paid link, and numbers the page can show.

use super::*;

const LANGUAGES: [PageLanguage; 2] = [PageLanguage::English, PageLanguage::German];

fn host(url: &str) -> &str {
    url.strip_prefix("https://").unwrap().split('/').next().unwrap()
}

#[test]
fn every_page_is_https_at_the_vendor_and_carries_nothing_that_pays_or_counts() {
    let own = [
        ("buyvm", "my.frantech.ca"),
        ("digitalocean", "cloud.digitalocean.com"),
        ("hetzner", "console.hetzner.com"),
        ("linode", "cloud.linode.com"),
        ("netcup", "www.netcup.com"),
        ("vultr", "my.vultr.com"),
    ];
    assert_eq!(VENDORS.len(), own.len());
    for (id, at) in own {
        let vendor = vendor(id).unwrap();
        for language in LANGUAGES {
            let page = vendor.page(language);
            assert_eq!(host(page), at, "{id}");
            // a paid link carries a code: the only question a page may have is the number of a list of the shop
            let question = page.split_once('?').map(|(_, question)| question);
            assert!(question.is_none() || question == Some("gid=37"), "{page}");
            assert!(!page.contains('#') && !page.contains('@'), "{page}");
            assert!(!page.trim_end_matches('/').ends_with(at), "{page} is the front page");
        }
    }
}

#[test]
fn every_vendor_has_a_network_row_and_the_name_of_it() {
    for vendor in &VENDORS {
        assert!(vendor.network().is_some(), "{}", vendor.id);
        assert!(!vendor.countries.is_empty() && !vendor.steps.is_empty() && !vendor.sources.is_empty());
        assert!(vendor.countries.windows(2).all(|pair| pair[0] < pair[1]), "{} is not sorted", vendor.id);
        assert!(vendor.countries.iter().all(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase())));
        assert!(vendor.sources.iter().all(|source| source.starts_with("https://")));
        assert!(LANGUAGES.iter().all(|language| !vendor.button(*language).is_empty()));
    }
    assert!(VENDORS.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[test]
fn every_plan_runs_a_mail_server_and_has_a_price_with_two_places() {
    for vendor in &VENDORS {
        assert!(vendor.plan.memory_gb >= LEAST_MEMORY_GB && vendor.plan.cpus > 0 && vendor.plan.disk_gb > 0);
        let price = vendor.plan.price();
        assert_eq!(price.split_once('.').map(|(_, cents)| cents.len()), Some(2), "{price}");
    }
    assert_eq!(vendor("hetzner").unwrap().plan.price(), "5.99");
    assert_eq!(vendor("buyvm").unwrap().plan.price(), "10.00");
}

#[test]
fn prices_are_compared_without_tax_and_in_one_currency() {
    let plan = vendor("netcup").unwrap().plan;
    assert_eq!((plan.cents, plan.net_euro_cents()), (826, 694), "19 per cent are in the price");
    assert_eq!(vendor("vultr").unwrap().plan.net_euro_cents(), 900);
    assert_eq!(vendor("hetzner").unwrap().plan.net_euro_cents(), 599);
}

#[test]
fn an_id_that_is_not_in_the_table_opens_nothing() {
    for id in ["", "Hetzner", "contabo", "https://example.org"] {
        assert_eq!(vendor(id), None, "{id}");
    }
}
