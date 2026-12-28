//! The list of "Add server": every vendor is a line for each role, the person chooses the order, and what was measured counts more
//! than the word of a vendor.

use super::*;
use crate::vm::{
    lights::{Direction, Light},
    unblock::Channel,
};

const ROLES: [Role; 3] = [Role::Mail, Role::Pages, Role::Runner];

fn nothing(_: &str) -> Probe {
    Probe::new()
}

fn ids(list: &[Line]) -> Vec<&'static str> {
    list.iter().map(|line| line.vendor.id).collect()
}

fn of(list: &[Line], id: &str) -> Line {
    list.iter().find(|line| line.vendor.id == id).cloned().unwrap()
}

#[test]
fn every_vendor_is_one_line_for_every_role_in_every_order() {
    for role in ROLES {
        for sort in SORTS {
            let list = lines(role, sort, &nothing);
            let mut seen = ids(&list);
            seen.sort_unstable();
            assert_eq!(seen, VENDORS.iter().filter(|vendor| runs(vendor, role)).map(|vendor| vendor.id).collect::<Vec<_>>(), "{role:?} {sort:?}");
            assert!(list.iter().all(|line| line.lights.role == role && Some(line.network.id) == line.vendor.network().map(|row| row.id)));
            assert_eq!(lines(role, sort, &nothing), list, "always the same list");
        }
    }
}

#[test]
fn the_list_starts_with_the_lowest_price_and_the_person_can_sort_it_by_name() {
    assert_eq!(Sort::default(), Sort::Price);
    let by_price = lines(Role::Mail, Sort::Price, &nothing);
    assert!(by_price.windows(2).all(|pair| pair[0].vendor.plan.net_euro_cents() <= pair[1].vendor.plan.net_euro_cents()));
    // 10.00 USD at both: by name
    let at = |id: &str| ids(&by_price).iter().position(|other| *other == id).unwrap();
    assert_eq!(at("buyvm") + 1, at("vultr"));
    let by_name = lines(Role::Mail, Sort::Name, &nothing);
    assert_eq!(ids(&by_name), ["buyvm", "digitalocean", "hetzner", "linode", "netcup", "vultr", "worldstream"]);
}

#[test]
fn a_list_for_a_mail_server_starts_with_who_lets_mail_out_first() {
    assert_eq!(Sort::usual(Role::Mail), Sort::Network);
    assert_eq!((Sort::usual(Role::Pages), Sort::usual(Role::Runner)), (Sort::Price, Sort::Price));
    let list = lines(Role::Mail, Sort::Network, &nothing);
    let out: Vec<MailOut> = list.iter().map(Line::mail_out).collect();
    assert!(out.windows(2).all(|pair| pair[0] <= pair[1]), "{out:?}");
    assert_eq!((list[0].vendor.id, out[0]), ("netcup", MailOut::BySwitch));
    assert_eq!(of(&list, "hetzner").mail_out(), MailOut::AfterMonth, "a cheap one sends nothing for a month");
    assert_eq!(list.last().unwrap().vendor.id, "digitalocean", "no mail out at all comes last");
}

#[test]
fn a_port_that_is_closed_without_a_known_way_is_never_told_as_one_that_opens() {
    use crate::vm::unblock::UnblockWay;
    assert_eq!(MailOut::of(Light::ClosedAtFirst, UnblockWay::Unknown), MailOut::NotKnown);
    assert_eq!(MailOut::of(Light::ClosedAtFirst, UnblockWay::NotNeeded), MailOut::NotKnown);
    assert_eq!(MailOut::of(Light::ClosedAtFirst, UnblockWay::NotAtAll), MailOut::Never);
    assert_eq!(MailOut::of(Light::Closed, UnblockWay::Ticket), MailOut::Never);
    assert_eq!(MailOut::of(Light::Open, UnblockWay::WaitThenRequest), MailOut::AtOnce, "a port that was measured open is open");
    assert!(MailOut::NotKnown > MailOut::AfterMonth, "what nobody knows does not stand at the top");
}

#[test]
fn the_role_changes_the_lights_and_nothing_else() {
    let (mail, runner) = (lines(Role::Mail, Sort::Name, &nothing), lines(Role::Runner, Sort::Name, &nothing));
    // Windows runs no websites and no mail
    assert_eq!([&ids(&mail)[..], &["worldstream-windows"]].concat(), ids(&runner));
    // DigitalOcean cannot send mail but runs a runner: HTTPS out is open
    assert_eq!(of(&mail, "digitalocean").lights.outbound.light, Light::Closed);
    assert_eq!(of(&runner, "digitalocean").lights.outbound.light, Light::Open);
}

#[test]
fn what_was_measured_on_a_server_replaces_the_claim_of_its_vendor_in_its_line_only() {
    let measured = |id: &str| if id == "hetzner" { Probe::new().with(Channel::OutSmtp, true, 1_796_778_000) } else { Probe::new() };
    let (claimed, with) = (lines(Role::Mail, Sort::Name, &nothing), lines(Role::Mail, Sort::Name, &measured));
    assert_eq!(of(&claimed, "hetzner").lights.outbound.light, Light::ClosedAtFirst);
    assert_eq!(of(&with, "hetzner").lights.outbound.light, Light::Open);
    assert_eq!(of(&with, "hetzner").lights.inbound, of(&claimed, "hetzner").lights.inbound);
    assert_eq!(of(&with, "vultr"), of(&claimed, "vultr"));
}

#[test]
fn the_popover_of_a_light_has_its_words_its_paths_and_the_source_without_any_text_of_a_language() {
    let hetzner = of(&lines(Role::Mail, Sort::Name, &nothing), "hetzner");
    let pop = hetzner.lights.popover(Direction::Outbound, "Hetzner");
    assert_eq!(pop.title.key, "azworkspace-vm-light-outbound");
    assert_eq!(pop.covers.key, "azworkspace-vm-light-covers-mail-out");
    assert_eq!((pop.light.key.as_str(), pop.why.key.as_str()), ("azworkspace-vm-light-closed-at-first", "azworkspace-vm-light-why-closed-at-first"));
    assert_eq!(pop.why.get("provider"), Some("Hetzner"));
    assert_eq!(pop.parts.len(), 1);
    assert_eq!((pop.parts[0].channel.key.as_str(), pop.parts[0].state.key.as_str(), pop.parts[0].sure), ("azworkspace-vm-chan-out-smtp", "azworkspace-vm-reach-closed-at-first", true));
    assert_eq!(pop.notes[0].key, "azworkspace-vm-light-source-provider");
    let inbound = hetzner.lights.popover(Direction::Inbound, "Hetzner");
    assert_eq!(inbound.parts.len(), 2);
    assert!(inbound.parts.iter().all(|p| !p.sure), "no page says it: the popover warns");
    assert_eq!(inbound.notes.last().unwrap().key, "azworkspace-vm-light-unverified");
}
