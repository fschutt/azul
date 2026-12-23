//! The check of a token and the work on one record (`cf_access`, `cf_records`) against the Cloudflare simulator.

use std::sync::Arc;

use azworkspace_core::{
    cf_access::{check_token, Extent, Inactive, Right, TokenCheck, ValidUntil, ZoneSeen},
    cf_records::{add, change, delete, list, AddEnd, ChangeEnd, DeleteEnd, NewRecord, RecordDraft, RecordKind, ZoneRecord},
    cloudflare::{Cloudflare, Endpoints},
    limits::Limits,
    stalwart_plan::Secret,
};

use crate::{
    cloudflare_sim::{CloudflareSim, Token},
    net::VirtualNet,
};

const TOKEN: &str = "sim-token-0123456789abcdef";

struct World {
    net: VirtualNet,
    sim: CloudflareSim,
    zone: String,
}

fn world() -> World {
    let net = VirtualNet::new();
    let sim = CloudflareSim::new();
    let zone = sim.add_zone("example.org", "active");
    sim.add_zone_token(TOKEN, &["example.org"], true);
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    World { net, sim, zone }
}

fn with<'w>(w: &'w World, token: &str) -> Cloudflare<'w> {
    Cloudflare::new(&w.net, Secret::new(token), Endpoints::production(), Limits::default())
}

fn wanted(kind: RecordKind, name: &str, value: &str) -> NewRecord {
    RecordDraft { kind, name: name.to_string(), value: value.to_string(), priority: String::new() }.read("example.org").expect("a good record")
}

fn seen(check: TokenCheck) -> (Right, Right, Extent) {
    match check {
        TokenCheck::Active { zone: ZoneSeen::Found { read, change, extent, .. }, .. } => (read, change, extent),
        TokenCheck::Active { zone: ZoneSeen::NotListed, .. } | TokenCheck::Inactive(_) | TokenCheck::Unknown => panic!("no zone: {check:?}"),
    }
}

fn found(w: &World, name: &str) -> ZoneRecord {
    list(&with(w, TOKEN), &w.zone).expect("a list").into_iter().find(|r| r.record.name == name).expect("a record")
}

#[test]
fn each_right_of_a_token_is_told_and_nothing_is_written() {
    let w = world();
    w.sim.add_zone("example.com", "active");
    w.sim.token_ends(TOKEN, "2027-01-01T00:00:00Z");
    let good = check_token(&with(&w, TOKEN), "example.org").unwrap();
    assert!(matches!(good, TokenCheck::Active { until: ValidUntil::At(1_798_761_600), .. }), "{good:?}");
    assert!(good.usable_zone().is_some());
    assert_eq!(seen(good), (Right::Yes, Right::Yes, Extent::JustEnough));

    w.sim.add_zone_token("read", &["example.org"], false);
    assert_eq!(seen(check_token(&with(&w, "read"), "example.org").unwrap()), (Right::Yes, Right::No, Extent::JustEnough));

    // what the token of the real try of 23 December had: the zone, and nothing about DNS
    w.sim.add_zone_token("zones", &["example.org"], false);
    w.sim.token_reads_zones_only("zones");
    let only = check_token(&with(&w, "zones"), "example.org").unwrap();
    assert!(only.usable_zone().is_none());
    assert_eq!(seen(only), (Right::No, Right::No, Extent::JustEnough));

    w.sim.add_zone_token("elsewhere", &["example.com"], true);
    assert_eq!(check_token(&with(&w, "elsewhere"), "example.org").unwrap(), TokenCheck::Active { until: ValidUntil::NoEnd, zone: ZoneSeen::NotListed });

    w.sim.add_token("everything");
    w.sim.token_has_more("everything", "#ssl:edit");
    assert_eq!(seen(check_token(&with(&w, "everything"), "example.org").unwrap()), (Right::Yes, Right::Yes, Extent::More { other_zones: 1, rights: vec!["#ssl:edit".to_string()] }));

    w.sim.add_token_with(Token { value: "old".to_string(), status: "expired".to_string(), can_read: true, can_edit: true });
    assert_eq!(check_token(&with(&w, "old"), "example.org").unwrap(), TokenCheck::Inactive(Inactive::Expired));
    assert_eq!(check_token(&with(&w, "nobody"), "example.org").unwrap(), TokenCheck::Unknown);
    assert!(w.sim.records(&w.zone).is_empty(), "nothing was written to find that out");
}

#[test]
fn a_token_of_the_account_works_too() {
    let w = world();
    w.sim.add_zone_token("account", &["example.org"], true);
    w.sim.token_of_account("account");
    w.sim.token_ends("account", "2027-01-01T00:00:00Z");
    let check = check_token(&with(&w, "account"), "shop.example.org").unwrap();
    assert!(matches!(check, TokenCheck::Active { until: ValidUntil::At(_), zone: ZoneSeen::Found { .. } }), "{check:?}");
}

#[test]
fn a_silent_list_leaves_the_right_to_change_open() {
    let w = world();
    w.sim.say_nothing_about_dns();
    let check = check_token(&with(&w, TOKEN), "example.org").unwrap();
    assert!(check.usable_zone().is_some(), "it can be used, the first change shows it");
    assert_eq!(seen(check), (Right::Yes, Right::NotKnown, Extent::JustEnough));
}

#[test]
fn no_answer_says_nothing_about_the_token() {
    let w = world();
    w.sim.rate_limit_next(1);
    assert_eq!(check_token(&with(&w, TOKEN), "example.org").unwrap_err().key, "azworkspace-cf-rate-limited");
    w.sim.fail_next(1);
    assert_eq!(check_token(&with(&w, TOKEN), "example.org").unwrap_err().key, "azworkspace-cf-error");
}

#[test]
fn one_record_is_added_changed_and_deleted_and_the_others_stay() {
    let w = world();
    w.sim.put_record(&w.zone, "A", "example.org", "203.0.113.1", None, None);
    w.sim.put_record(&w.zone, "MX", "example.org", "mail.example.org", Some(10), Some("azlin"));
    let before = w.sim.records(&w.zone);
    let cf = with(&w, TOKEN);

    let AddEnd::Added(new) = add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap() else { panic!("not added") };
    assert_eq!((new.record.name.as_str(), new.record.content.as_str(), new.record.comment.as_deref()), ("wp.example.org", "203.0.113.7", None));
    assert!(matches!(add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap(), AddEnd::AlreadyThere(_)));

    assert_eq!(change(&cf, &w.zone, &new, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap(), ChangeEnd::Same);
    let ChangeEnd::Changed(moved) = change(&cf, &w.zone, &new, &wanted(RecordKind::A, "wp", "203.0.113.8"), &[]).unwrap() else { panic!("not changed") };
    assert_eq!((moved.record.id.as_str(), moved.record.content.as_str()), (new.record.id.as_str(), "203.0.113.8"));

    assert_eq!(delete(&cf, &w.zone, &moved).unwrap(), DeleteEnd::Deleted);
    assert_eq!(delete(&cf, &w.zone, &moved).unwrap(), DeleteEnd::Gone);
    assert_eq!(change(&cf, &w.zone, &moved, &wanted(RecordKind::A, "wp", "203.0.113.9"), &[]).unwrap(), ChangeEnd::Gone);
    assert_eq!(w.sim.records(&w.zone), before);
}

#[test]
fn a_change_keeps_the_time_and_the_proxy_of_the_record() {
    let w = world();
    let id = w.sim.put_proxied_record(&w.zone, "A", "www.example.org", "203.0.113.1");
    let shown = found(&w, "www.example.org");
    assert!(matches!(change(&with(&w, TOKEN), &w.zone, &shown, &wanted(RecordKind::A, "www", "203.0.113.2"), &[]).unwrap(), ChangeEnd::Changed(_)));
    assert_eq!(w.sim.settings_of(&id), Some(("www.example.org".to_string(), 1, true)));
}

#[test]
fn a_record_that_is_not_what_was_shown_is_left_alone() {
    let w = world();
    let id = w.sim.put_record(&w.zone, "A", "wp.example.org", "203.0.113.1", None, None);
    let shown = found(&w, "wp.example.org");
    w.sim.set_content(&id, "203.0.113.99");
    let cf = with(&w, TOKEN);
    let before = w.sim.records(&w.zone);
    assert!(matches!(change(&cf, &w.zone, &shown, &wanted(RecordKind::A, "wp", "203.0.113.2"), &[]).unwrap(), ChangeEnd::ChangedElsewhere(now) if now.record.content == "203.0.113.99"));
    assert!(matches!(delete(&cf, &w.zone, &shown).unwrap(), DeleteEnd::ChangedElsewhere(_)));
    assert_eq!(w.sim.records(&w.zone), before);
}

#[test]
fn a_record_of_a_service_of_cloudflare_is_left_alone() {
    let w = world();
    let id = w.sim.put_record(&w.zone, "MX", "example.org", "route1.mx.cloudflare.net", Some(10), None);
    w.sim.manage_record(&id);
    let shown = found(&w, "example.org");
    let cf = with(&w, TOKEN);
    let other = RecordDraft { priority: "5".to_string(), ..RecordDraft::of(&shown).expect("an MX record") }.read("example.org").unwrap();
    assert_eq!(change(&cf, &w.zone, &shown, &other, &[]).unwrap(), ChangeEnd::OfCloudflare);
    assert_eq!(delete(&cf, &w.zone, &shown).unwrap(), DeleteEnd::OfCloudflare);
    assert_eq!(w.sim.records(&w.zone).len(), 1);
}

#[test]
fn a_name_with_an_alias_takes_no_address() {
    let w = world();
    w.sim.put_record(&w.zone, "CNAME", "wp.example.org", "elsewhere.example.com", None, None);
    w.sim.put_record(&w.zone, "A", "www.example.org", "203.0.113.1", None, None);
    let cf = with(&w, TOKEN);
    let before = w.sim.records(&w.zone);
    assert!(matches!(add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap(), AddEnd::Blocked(list) if list.len() == 1));
    let shown = found(&w, "www.example.org");
    assert!(matches!(change(&cf, &w.zone, &shown, &wanted(RecordKind::A, "wp", "203.0.113.1"), &[]).unwrap(), ChangeEnd::Blocked(list) if list.len() == 1));
    assert_eq!(w.sim.records(&w.zone), before);
}

#[test]
fn an_answer_that_is_lost_is_not_called_a_failure() {
    let w = world();
    let cf = with(&w, TOKEN);
    w.sim.lose_answers(1);
    assert_eq!(add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap(), AddEnd::Unsure);
    let shown = found(&w, "wp.example.org");
    w.sim.lose_answers(1);
    assert_eq!(change(&cf, &w.zone, &shown, &wanted(RecordKind::A, "wp", "203.0.113.8"), &[]).unwrap(), ChangeEnd::Unsure);
    let shown = found(&w, "wp.example.org");
    w.sim.lose_answers(1);
    assert_eq!(delete(&cf, &w.zone, &shown).unwrap(), DeleteEnd::Unsure);
    assert!(w.sim.records(&w.zone).is_empty());
}

#[test]
fn a_token_without_the_right_changes_nothing_and_says_why() {
    let w = world();
    w.sim.put_record(&w.zone, "A", "www.example.org", "203.0.113.1", None, None);
    let before = w.sim.records(&w.zone);
    w.sim.add_zone_token("read", &["example.org"], false);
    assert_eq!(add(&with(&w, "read"), &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap(), AddEnd::MayNot);
    let shown = found(&w, "www.example.org");
    assert_eq!(change(&with(&w, "read"), &w.zone, &shown, &wanted(RecordKind::A, "www", "203.0.113.7"), &[]).unwrap(), ChangeEnd::MayNot);
    assert_eq!(delete(&with(&w, "read"), &w.zone, &shown).unwrap(), DeleteEnd::MayNot);
    assert_eq!(w.sim.records(&w.zone), before);
}

#[test]
fn a_second_address_is_written_only_beside_the_ones_that_were_agreed_to() {
    let w = world();
    w.sim.put_record(&w.zone, "A", "wp.example.org", "203.0.113.1", None, None);
    w.sim.put_record(&w.zone, "A", "www.example.org", "203.0.113.2", None, None);
    let cf = with(&w, TOKEN);
    let before = w.sim.records(&w.zone);
    let AddEnd::Beside(seen) = add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &[]).unwrap() else { panic!("not asked") };
    assert_eq!(seen.len(), 1);
    // a record that gets the name of another one is the same question
    let shown = found(&w, "www.example.org");
    assert_eq!(change(&cf, &w.zone, &shown, &wanted(RecordKind::A, "wp", "203.0.113.2"), &[]).unwrap(), ChangeEnd::Beside(seen.clone()));
    assert_eq!(w.sim.records(&w.zone), before);
    // one more came since: it was not agreed to
    w.sim.put_record(&w.zone, "A", "wp.example.org", "203.0.113.3", None, None);
    let AddEnd::Beside(seen) = add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &seen).unwrap() else { panic!("not asked again") };
    assert_eq!(seen.len(), 2);
    assert!(matches!(add(&cf, &w.zone, &wanted(RecordKind::A, "wp", "203.0.113.7"), &seen).unwrap(), AddEnd::Added(_)));
    assert!(matches!(add(&cf, &w.zone, &wanted(RecordKind::Aaaa, "wp", "2001:db8::7"), &[]).unwrap(), AddEnd::Added(_)), "the other kind of address is no question");
}
