//! The provider list: every provider is a line for each role, the app's own providers come first,
//! the lights follow the facts, stock is a badge and not a light, and the list is the same for
//! the same input.

use super::*;
use crate::vm::{
    lights::{Direction, Light},
    model::{Arch, Price, Region, SizeInfo, Tax},
    unblock::{Channel, Reach},
};

fn offer(provider: ProviderId, price: &str, currency: &str, stock: Stock) -> Offer {
    Offer {
        provider,
        region: Region { id: "r1".to_string(), city: "Somewhere".to_string(), country: "DE".to_string() },
        size: SizeInfo { id: "s1".to_string(), cpus: 1, memory_mb: 2048, disk_gb: 40, arch: Arch::X86 },
        price: Price { monthly: Money::parse(price).unwrap(), currency: currency.to_string(), hourly: None, tax: Tax::Excluded },
        stock,
        ipv4_included: true,
    }
}

fn ids(list: &[Line]) -> Vec<&'static str> {
    list.iter().map(|l| l.entry.id).collect()
}

#[test]
fn every_provider_is_a_line_for_every_role_and_there_is_no_line_twice() {
    for role in [Role::Mail, Role::Pages, Role::Runner] {
        let list = lines(role, &[]);
        assert_eq!(list.len(), 14, "{role:?}");
        let mut seen = ids(&list);
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 14);
        assert!(list.iter().all(|l| l.lights.role == role));
    }
}

#[test]
fn the_providers_the_app_orders_from_come_first_then_the_guided_one_then_the_ones_it_only_describes() {
    let list = lines(Role::Mail, &[]);
    let ways: Vec<OrderWay> = list.iter().map(|l| l.order).collect();
    assert_eq!(ways[..4], [OrderWay::Api; 4]);
    assert_eq!(ways[4], OrderWay::Guided);
    assert!(ways[5..].iter().all(|w| *w == OrderWay::FactsOnly));
    assert_eq!(list[4].entry.id, "buyvm");
    let mut first_four = ids(&list)[..4].to_vec();
    first_four.sort_unstable();
    assert_eq!(first_four, ["digitalocean", "hetzner", "linode", "vultr"]);
    assert!(list[..5].iter().all(Line::can_order) && list[5..].iter().all(|l| !l.can_order()));
}

#[test]
fn within_a_group_the_better_outbound_light_comes_first_and_the_list_is_always_the_same() {
    let list = lines(Role::Mail, &[]);
    let api = &list[..4];
    let severities: Vec<u8> = api.iter().map(|l| l.lights.outbound.light.severity()).collect();
    assert!(severities.windows(2).all(|w| w[0] <= w[1]), "{severities:?}");
    assert_eq!(api[3].entry.id, "digitalocean", "no mail out at all comes last");
    assert_eq!(lines(Role::Mail, &[]), list);
}

#[test]
fn the_role_changes_the_lights_and_nothing_else() {
    let mail = lines(Role::Mail, &[]);
    let runner = lines(Role::Runner, &[]);
    let by_id = |list: &[Line], id: &str| list.iter().find(|l| l.entry.id == id).cloned().unwrap();
    // DigitalOcean cannot send mail but runs a runner: HTTPS out is open
    assert_eq!(by_id(&mail, "digitalocean").lights.outbound.light, Light::Closed);
    assert_eq!(by_id(&runner, "digitalocean").lights.outbound.light, Light::Open);
    assert_eq!(by_id(&mail, "digitalocean").order, by_id(&runner, "digitalocean").order);
    // Scaleway has the checkbox for mail out; for pages everything is open and read on a page
    let scaleway = by_id(&lines(Role::Pages, &[]), "scaleway");
    assert_eq!((scaleway.lights.inbound.light, scaleway.lights.outbound.light), (Light::Open, Light::Open));
    assert!(scaleway.lights.inbound.verified && scaleway.lights.outbound.verified);
}

#[test]
fn stock_is_a_badge_of_its_own_and_never_changes_a_light() {
    let offers = [offer(ProviderId::Hetzner, "5.49", "EUR", Stock::OutOfStock), offer(ProviderId::Vultr, "5.00", "USD", Stock::InStock), offer(ProviderId::Linode, "5.00", "USD", Stock::Unknown)];
    let with = lines(Role::Mail, &offers);
    let without = lines(Role::Mail, &[]);
    let stock = |list: &[Line], id: &str| list.iter().find(|l| l.entry.id == id).unwrap().stock;
    assert_eq!(stock(&with, "hetzner"), StockBadge::OutOfStock);
    assert_eq!(stock(&with, "vultr"), StockBadge::InStock);
    assert_eq!(stock(&with, "linode"), StockBadge::NotTold);
    assert_eq!(stock(&with, "digitalocean"), StockBadge::NotTold, "no offer read yet");
    assert_eq!(stock(&with, "ionos"), StockBadge::NotOrderable);
    for id in ["hetzner", "vultr", "linode", "digitalocean"] {
        let (a, b) = (with.iter().find(|l| l.entry.id == id).unwrap(), without.iter().find(|l| l.entry.id == id).unwrap());
        assert_eq!(a.lights, b.lights, "{id}");
    }
}

#[test]
fn one_offer_in_stock_makes_the_provider_in_stock_and_the_price_is_the_lowest_that_can_be_had() {
    let offers = [offer(ProviderId::Hetzner, "9.00", "EUR", Stock::OutOfStock), offer(ProviderId::Hetzner, "6.00", "EUR", Stock::InStock), offer(ProviderId::Hetzner, "7.00", "EUR", Stock::Unknown)];
    let list = lines(Role::Mail, &offers);
    let hetzner = list.iter().find(|l| l.entry.id == "hetzner").unwrap();
    assert_eq!(hetzner.stock, StockBadge::InStock);
    assert_eq!(hetzner.offers, 3);
    let (price, currency) = hetzner.from.clone().unwrap();
    assert_eq!((price.to_string(), currency.as_str()), ("6.00".to_string(), "EUR"), "the out-of-stock offer at 9.00 is not the price");
    assert_eq!(list.iter().find(|l| l.entry.id == "vultr").unwrap().from, None);
    assert_eq!(hetzner.name(), "Hetzner Cloud");
    assert_eq!(list.iter().find(|l| l.entry.id == "ionos").unwrap().name(), "IONOS");
}

#[test]
fn what_was_measured_on_a_server_replaces_the_claim_of_its_provider_in_its_line() {
    let hetzner = crate::vm::unblock::of("hetzner").unwrap();
    let claimed = line(hetzner, Role::Mail, &[], &Probe::new());
    assert_eq!(claimed.lights.outbound.light, Light::ClosedAtFirst);
    let probe = Probe::new().with(Channel::OutSmtp, true, 1_796_778_000);
    let measured = line(hetzner, Role::Mail, &[], &probe);
    assert_eq!(measured.lights.outbound.light, Light::Open);
    assert_eq!(measured.lights.inbound, claimed.lights.inbound);
}

#[test]
fn the_popover_of_a_light_has_its_words_its_paths_and_the_source_without_any_text_of_a_language() {
    let list = lines(Role::Mail, &[]);
    let hetzner = list.iter().find(|l| l.entry.id == "hetzner").unwrap();
    let pop = hetzner.lights.popover(Direction::Outbound, "Hetzner Cloud");
    assert_eq!(pop.title.key, "azworkspace-vm-light-outbound");
    assert_eq!(pop.covers.key, "azworkspace-vm-light-covers-mail-out");
    assert_eq!((pop.light.key.as_str(), pop.why.key.as_str()), ("azworkspace-vm-light-closed-at-first", "azworkspace-vm-light-why-closed-at-first"));
    assert_eq!(pop.why.get("provider"), Some("Hetzner Cloud"));
    assert_eq!(pop.parts.len(), 1);
    assert_eq!((pop.parts[0].channel.key.as_str(), pop.parts[0].state.key.as_str(), pop.parts[0].sure), ("azworkspace-vm-chan-out-smtp", "azworkspace-vm-reach-closed-at-first", true));
    assert_eq!(pop.notes[0].key, "azworkspace-vm-light-source-provider");
    let inbound = hetzner.lights.popover(Direction::Inbound, "Hetzner Cloud");
    assert_eq!(inbound.parts.len(), 2);
    assert!(inbound.parts.iter().all(|p| !p.sure), "no page says it: the popover warns");
    assert_eq!(inbound.notes.last().unwrap().key, "azworkspace-vm-light-unverified");
}

#[test]
fn the_card_of_port_25_is_words_and_flags_and_the_ticket_flags_are_true_only_where_they_are() {
    use crate::vm::unblock::of;
    let linode = of("linode").unwrap().card();
    assert_eq!(linode.way.key, "azworkspace-vm-way-ticket");
    assert_eq!(linode.way.get("provider"), Some("Linode"));
    assert!(linode.ticket_text && linode.ticket_call && linode.way_verified && linode.url_verified);
    assert_eq!(linode.url, "https://cloud.linode.com/support/tickets");
    assert_eq!(linode.asks.len(), 5);
    let hetzner = of("hetzner").unwrap().card();
    assert!(hetzner.ticket_text && !hetzner.ticket_call);
    assert_eq!(hetzner.wait.key, "azworkspace-vm-wait-month");
    assert_eq!(hetzner.url, "https://console.hetzner.com/limits");
    let digitalocean = of("digitalocean").unwrap().card();
    assert!(!digitalocean.ticket_text && !digitalocean.ticket_call);
    assert_eq!(digitalocean.way.key, "azworkspace-vm-way-not-at-all");
    let mythic = of("mythicbeasts").unwrap().card();
    assert_eq!(mythic.way.key, "azworkspace-vm-way-unknown");
    assert!(!mythic.way_verified && mythic.url_verified && mythic.ticket_text, "no page names a way: the app writes the request and says it does not know the way");
    assert_eq!(mythic.url, "https://www.mythic-beasts.com/support/support_email");
    let contabo = of("contabo").unwrap().card();
    assert_eq!(contabo.way.key, "azworkspace-vm-way-not-needed");
    assert!(!contabo.ticket_text && contabo.way_verified);
    let _ = Reach::Open;
}
