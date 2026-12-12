//! The rows of the "Get a server" page: the filter, the three sorts, the badges, the cut at the
//! most rows, and the rough euro value that is used for sorting and for nothing else.

use super::*;
use crate::vm::model::{Arch, Price, Region, SizeInfo, Tax};

fn offer(provider: ProviderId, city: &str, country: &str, memory_mb: u32, price: &str, currency: &str, stock: Stock) -> Offer {
    Offer {
        provider,
        region: Region { id: format!("{}-{}", city.to_ascii_lowercase(), country.to_ascii_lowercase()), city: city.to_string(), country: country.to_string() },
        size: SizeInfo { id: format!("size-{memory_mb}"), cpus: 1, memory_mb, disk_gb: 25, arch: Arch::X86 },
        price: Price { monthly: Money::parse(price).unwrap(), currency: currency.to_string(), hourly: None, tax: Tax::Excluded },
        stock,
        ipv4_included: true,
    }
}

fn mixed() -> Vec<Offer> {
    vec![
        offer(ProviderId::Hetzner, "Falkenstein", "DE", 2048, "5.49", "EUR", Stock::InStock),
        offer(ProviderId::Hetzner, "Helsinki", "FI", 4096, "5.99", "EUR", Stock::OutOfStock),
        offer(ProviderId::Vultr, "Amsterdam", "NL", 1024, "5.00", "USD", Stock::Unknown),
        offer(ProviderId::DigitalOcean, "Frankfurt", "DE", 2048, "18.00", "USD", Stock::InStock),
        offer(ProviderId::DigitalOcean, "Newtown", "", 1024, "6.00", "USD", Stock::InStock),
        offer(ProviderId::Linode, "Frankfurt", "DE", 1024, "5.00", "USD", Stock::Unknown),
        offer(ProviderId::Linode, "Sao Paulo", "BR", 4096, "24.00", "USD", Stock::Unknown),
    ]
}

fn cities(picked: &Picked) -> Vec<String> {
    picked.rows.iter().map(|r| format!("{}:{}", r.offer.provider.as_str(), r.offer.region.city)).collect()
}

#[test]
fn the_default_wish_lists_everything_cheapest_first_by_the_rough_value_in_euros() {
    let picked = pick(&mixed(), &Wish::default());
    assert_eq!(picked.rows.len(), 7);
    assert_eq!((picked.hidden, picked.left_out_of_stock), (0, 0));
    // 5.00 USD is about 4.50 EUR and 6.00 USD about 5.40 EUR: both are below 5.49 EUR. A tie goes
    // to the provider the app prefers.
    assert_eq!(cities(&picked)[..4], ["vultr:Amsterdam", "linode:Frankfurt", "digitalocean:Newtown", "hetzner:Falkenstein"]);
    let values: Vec<u64> = picked.rows.iter().map(|r| r.approx_eur.unwrap()).collect();
    assert!(values.windows(2).all(|w| w[0] <= w[1]), "{values:?}");
}

#[test]
fn a_price_on_the_row_is_the_providers_own_and_the_rough_value_is_only_for_sorting() {
    let picked = pick(&mixed(), &Wish::default());
    let vultr = picked.rows.iter().find(|r| r.offer.provider == ProviderId::Vultr).unwrap();
    assert_eq!((vultr.offer.price.monthly.to_string(), vultr.offer.price.currency.as_str()), ("5.00".to_string(), "USD"));
    assert_eq!(vultr.approx_eur, Some(4_500_000));
    assert_eq!(approx_eur(&offer(ProviderId::Hetzner, "x", "DE", 1024, "5.49", "EUR", Stock::InStock)), Some(5_490_000));
    assert_eq!(approx_eur(&offer(ProviderId::Hetzner, "x", "DE", 1024, "10.00", "GBP", Stock::InStock)), Some(11_500_000));
    assert_eq!(approx_eur(&offer(ProviderId::Hetzner, "x", "DE", 1024, "10.00", "JPY", Stock::InStock)), None);
}

#[test]
fn the_cheapest_row_skips_what_is_out_of_stock_and_a_currency_with_no_rate() {
    let mut offers = mixed();
    offers.push(offer(ProviderId::Vultr, "Tokyo", "JP", 1024, "1.00", "JPY", Stock::InStock));
    offers.push(offer(ProviderId::Linode, "Oslo", "NO", 1024, "0.50", "USD", Stock::OutOfStock));
    let picked = pick(&offers, &Wish::default());
    let cheapest: Vec<&Row> = picked.rows.iter().filter(|r| r.badges.contains(&Badge::Cheapest)).collect();
    assert_eq!(cheapest.len(), 1);
    assert_eq!((cheapest[0].offer.provider, cheapest[0].offer.region.city.as_str()), (ProviderId::Vultr, "Amsterdam"));
    // the row with no rate sorts last
    assert_eq!(picked.rows.last().unwrap().offer.region.city, "Tokyo");
    // the one that is out of stock is marked so
    assert!(picked.rows.iter().find(|r| r.offer.region.city == "Oslo").unwrap().badges.contains(&Badge::OutOfStock));
}

#[test]
fn the_recommended_row_has_two_gigabytes_can_send_mail_and_is_the_cheapest_of_those() {
    let picked = pick(&mixed(), &Wish::default());
    let recommended: Vec<&Row> = picked.rows.iter().filter(|r| r.badges.contains(&Badge::Recommended)).collect();
    assert_eq!(recommended.len(), 1);
    // DigitalOcean 2 GB is not it: it cannot send mail. Helsinki is out of stock.
    assert_eq!((recommended[0].offer.provider, recommended[0].offer.region.city.as_str()), (ProviderId::Hetzner, "Falkenstein"));
}

#[test]
fn a_provider_that_cannot_send_mail_is_marked_on_every_row() {
    let picked = pick(&mixed(), &Wish::default());
    for row in &picked.rows {
        assert_eq!(row.badges.contains(&Badge::NoMail), row.offer.provider == ProviderId::DigitalOcean, "{:?}", row.offer.provider);
    }
}

#[test]
fn the_facts_of_the_provider_are_on_every_row() {
    for row in pick(&mixed(), &Wish::default()).rows {
        assert_eq!(row.facts.provider, row.offer.provider);
        assert_eq!(row.facts.lines().len(), 4);
    }
}

#[test]
fn the_filter_keeps_the_providers_the_countries_and_the_sizes_the_user_asked_for() {
    let only_hetzner = pick(&mixed(), &Wish { providers: vec![ProviderId::Hetzner], ..Wish::default() });
    assert!(only_hetzner.rows.iter().all(|r| r.offer.provider == ProviderId::Hetzner));
    assert_eq!(only_hetzner.rows.len(), 2);

    let germany = pick(&mixed(), &Wish { countries: vec!["DE".to_string()], ..Wish::default() });
    // a place with no known country stays: the user can still look at it
    assert_eq!(cities(&germany).iter().filter(|c| c.ends_with("Newtown")).count(), 1);
    assert!(germany.rows.iter().all(|r| r.offer.region.country == "DE" || r.offer.region.country.is_empty()));
    assert_eq!(germany.rows.len(), 4);

    let big = pick(&mixed(), &Wish { min_memory_mb: 4096, ..Wish::default() });
    assert!(big.rows.iter().all(|r| r.offer.size.memory_mb >= 4096));
    assert_eq!(big.rows.len(), 2);
}

#[test]
fn what_is_out_of_stock_can_be_left_out_and_is_counted() {
    let picked = pick(&mixed(), &Wish { hide_out_of_stock: true, ..Wish::default() });
    assert_eq!(picked.rows.len(), 6);
    assert_eq!(picked.left_out_of_stock, 1);
    assert!(picked.rows.iter().all(|r| !r.badges.contains(&Badge::OutOfStock)));
}

#[test]
fn the_europe_preset_names_only_countries_of_europe_and_the_picker_takes_it_as_a_list() {
    assert!(EUROPE.contains(&"DE") && EUROPE.contains(&"FI") && EUROPE.contains(&"NL") && !EUROPE.contains(&"US"));
    let wish = Wish { countries: EUROPE.iter().map(|c| (*c).to_string()).collect(), ..Wish::default() };
    let picked = pick(&mixed(), &wish);
    assert!(picked.rows.iter().all(|r| r.offer.region.country != "BR"));
    assert!(EUROPE.iter().all(|c| c.len() == 2 && c.chars().all(|x| x.is_ascii_uppercase())));
}

#[test]
fn the_sort_by_provider_follows_the_order_the_app_prefers_and_then_the_price() {
    let picked = pick(&mixed(), &Wish { sort: Sort::Provider, ..Wish::default() });
    let order: Vec<&str> = picked.rows.iter().map(|r| r.offer.provider.as_str()).collect();
    assert_eq!(order, vec!["hetzner", "hetzner", "vultr", "digitalocean", "digitalocean", "linode", "linode"]);
    let hetzner: Vec<u64> = picked.rows.iter().take(2).map(|r| r.approx_eur.unwrap()).collect();
    assert!(hetzner[0] <= hetzner[1]);
}

#[test]
fn the_sort_by_place_groups_by_country_then_city() {
    let picked = pick(&mixed(), &Wish { sort: Sort::Place, ..Wish::default() });
    let places: Vec<String> = picked.rows.iter().map(|r| format!("{}/{}", r.offer.region.country, r.offer.region.city)).collect();
    // a place with no country comes first: its country is the empty text
    assert_eq!(places[0], "/Newtown");
    let mut sorted = places.clone();
    sorted.sort();
    assert_eq!(places, sorted);
}

#[test]
fn only_the_first_rows_are_drawn_and_the_rest_is_counted_and_the_cheapest_is_still_marked() {
    let mut offers = Vec::new();
    for n in 0..(MAX_ROWS + 15) {
        offers.push(offer(ProviderId::Hetzner, &format!("City{n:03}"), "DE", 1024, &format!("{}.00", 5 + n), "EUR", Stock::InStock));
    }
    let picked = pick(&offers, &Wish::default());
    assert_eq!(picked.rows.len(), MAX_ROWS);
    assert_eq!(picked.hidden, 15);
    assert!(picked.rows[0].badges.contains(&Badge::Cheapest));
    assert_eq!(picked.rows[0].offer.region.city, "City000");
    // the same wish on the same list gives the same rows
    assert_eq!(pick(&offers, &Wish::default()), picked);
}

#[test]
fn an_empty_list_and_a_wish_nothing_fits_give_no_rows() {
    let none = pick(&[], &Wish::default());
    assert_eq!((none.rows.len(), none.hidden, none.left_out_of_stock), (0, 0, 0));
    let none = pick(&mixed(), &Wish { min_memory_mb: 1_000_000, ..Wish::default() });
    assert!(none.rows.is_empty());
}

#[test]
fn the_cheapest_of_a_provider_ignores_what_is_out_of_stock() {
    let offers = mixed();
    assert_eq!(cheapest_of(&offers, ProviderId::Hetzner), Some((Money::parse("5.49").unwrap(), "EUR".to_string())));
    assert_eq!(cheapest_of(&offers, ProviderId::Linode), Some((Money::parse("5.00").unwrap(), "USD".to_string())));
    assert_eq!(cheapest_of(&offers, ProviderId::BuyVm), None);
}
