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
        ("worldstream", "www.worldstream.com"),
        ("worldstream-windows", "www.worldstream.com"),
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
fn every_plan_runs_a_mail_server_and_has_a_price() {
    for vendor in &VENDORS {
        assert!(vendor.plan.memory_gb >= LEAST_MEMORY_GB && vendor.plan.cpus > 0 && vendor.plan.disk_gb > 0);
        assert!(vendor.plan.cents > 0, "{}", vendor.id);
    }
}

#[test]
fn prices_are_compared_without_tax_and_in_one_currency() {
    let plan = vendor("netcup").unwrap().plan;
    assert_eq!((plan.cents, plan.net_euro_cents()), (950, 798), "19 per cent are in the price");
    assert_eq!(vendor("vultr").unwrap().plan.net_euro_cents(), 900);
    assert_eq!(vendor("hetzner").unwrap().plan.net_euro_cents(), 599);
}

/// The ARM server of a row is the same server with another processor.
#[test]
fn an_arm_plan_is_a_plan_like_the_other() {
    let netcup = vendor("netcup").unwrap();
    let arm = netcup.arm.unwrap();
    assert!(arm.name.contains("ARM"));
    assert_eq!(Plan { name: netcup.plan.name, ..arm }, netcup.plan);
}

#[test]
fn a_server_is_signed_in_to_as_the_user_that_its_company_names() {
    assert_eq!(FirstWay::Password { user: "ubuntu" }.user(), "ubuntu");
    assert_eq!(FirstWay::NotSaid.user(), "root");
}

#[test]
fn an_id_that_is_not_in_the_table_opens_nothing() {
    for id in ["", "Hetzner", "contabo", "https://example.org"] {
        assert_eq!(vendor(id), None, "{id}");
    }
}
