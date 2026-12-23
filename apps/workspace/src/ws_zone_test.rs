//! "Advanced" of a domain in the window: a simulated Cloudflare account with two zones and tokens of every kind, and a keyring in memory.

use std::sync::Arc;

use azul::prelude::*;
use azworkspace_core::cf_access::Extent;
use azworkspace_testbeds::{cloudflare_sim::CloudflareSim, net::VirtualNet};

use super::*;
use crate::{
    has_id,
    ws::{Field, Services, Sheet, Ws},
    ws_actions::Act,
    ws_e2e::press,
};

const ZONE: &str = "example.org";
const GOOD: &str = "good-token-of-the-zone-0123456789";
const READER: &str = "reader-token-of-the-zone-0123456789";
const ZONES_ONLY: &str = "zones-only-token-0123456789";

struct Bench {
    ws: Ws,
    sim: CloudflareSim,
    zone: String,
}

fn bench() -> Bench {
    let sim = CloudflareSim::new();
    let zone = sim.add_zone(ZONE, "active");
    let _other = sim.add_zone("example.com", "active");
    sim.add_zone_token(GOOD, &[ZONE], true);
    sim.add_zone_token(READER, &[ZONE], false);
    sim.add_zone_token(ZONES_ONLY, &[ZONE], false);
    sim.token_reads_zones_only(ZONES_ONLY);
    sim.put_record(&zone, "A", ZONE, "203.0.113.1", None, None);
    let net = VirtualNet::new();
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    let services = Services { http: Arc::new(net), ..Services::sample() };
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), azworkspace_core::admin_model::sample(), Limits::default(), services, None);
    let _there = ws.workspace.add_domain(ZONE, &Limits::default());
    ws.domain_open = Some(ZONE.to_string());
    Bench { ws, sim, zone }
}

impl Bench {
    fn go(&mut self, act: ZoneAct) {
        press(&mut self.ws, Act::Zone(act));
    }

    fn type_in(&mut self, field: ZoneField, text: &str) {
        self.ws.keep_draft(&Field::Zone(field), text);
    }

    fn check(&mut self, token: &str) {
        self.type_in(ZoneField::Token, token);
        self.go(ZoneAct::Check);
    }

    /// Open, with the good token saved.
    fn saved() -> Bench {
        let mut b = bench();
        b.go(ZoneAct::Toggle(ZONE.to_string()));
        b.check(GOOD);
        b.go(ZoneAct::Save);
        b
    }

    fn entry(&self) -> Option<String> {
        self.ws.services.keyring.get(&zone_token_entry(ZONE)).expect("the keyring in memory")
    }

    fn list(&self) -> Vec<String> {
        match &self.ws.zone_ui.records {
            Records::Shown(list) => list.iter().map(line_of).collect(),
            other => panic!("no list: {other:?}"),
        }
    }

    fn record(&self, name: &str) -> Box<ZoneRecord> {
        Box::new((*self.ws.zone_ui.at_name(name).first().expect("the record")).clone())
    }

    fn said(&self) -> &str {
        match &self.ws.zone_ui.said {
            Said::Nothing => "",
            Said::Done(words) | Said::NotDone(words) => words.key.as_str(),
        }
    }

    fn notice(&self) -> &str {
        self.ws.notice.as_ref().map_or("", |words| words.key.as_str())
    }

    fn part(&self) -> Dom {
        crate::ws_zone_ui::card_of(&self.ws, &RefAny::new(0_u32), ZONE).expect("the part of a domain")
    }

    fn add(&mut self, kind: RecordKind, name: &str, value: &str) {
        self.go(ZoneAct::Sheet(ZoneSheet::Add));
        self.go(ZoneAct::Kind(kind));
        self.type_in(ZoneField::Name, name);
        self.type_in(ZoneField::Value, value);
        self.go(ZoneAct::Add);
    }
}

#[test]
fn it_is_closed_and_asks_nobody_until_a_person_opens_it() {
    let mut b = bench();
    let before = b.sim.calls();
    let closed = b.part();
    assert!(has_id(&closed, "workspace-zone-toggle") && !has_id(&closed, "workspace-zone-token"));
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    assert!(matches!(b.ws.zone_ui.saved, Saved::Missing));
    assert_eq!(b.sim.calls(), before, "with no token there is nothing to ask");
    assert!(has_id(&b.part(), "workspace-zone-token"));
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    assert!(!has_id(&b.part(), "workspace-zone-token"));
}

#[test]
fn a_good_token_is_checked_saved_and_gone_from_the_field() {
    let mut b = bench();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    b.check(GOOD);
    assert!(matches!(&b.ws.zone_ui.checked, Checked::Typed(TokenCheck::Active { zone: ZoneSeen::Found { read: Right::Yes, change: Right::Yes, extent: Extent::JustEnough, .. }, .. }, _)));
    for id in ["workspace-zone-row-token", "workspace-zone-row-zone", "workspace-zone-row-read", "workspace-zone-row-change"] {
        assert!(has_id(&b.part(), id), "{id}");
    }
    assert_eq!(b.entry(), None, "a check keeps nothing");
    b.go(ZoneAct::Save);
    assert_eq!(b.entry().as_deref(), Some(GOOD));
    assert!(b.ws.zone_ui.token.is_empty());
    let part = b.part();
    assert!(has_id(&part, "workspace-zone-saved") && !has_id(&part, "workspace-zone-token"));
    assert_eq!(b.list(), ["A example.org 203.0.113.1"]);
}

#[test]
fn a_token_that_lacks_a_right_is_not_saved() {
    let mut b = bench();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    for token in [READER, ZONES_ONLY, "nobody-knows-this-token"] {
        b.check(token);
        b.go(ZoneAct::Save);
        assert_eq!(b.entry(), None, "{token}");
    }
    b.check("two words");
    assert!(matches!(&b.ws.zone_ui.checked, Checked::Failed(words) if words.key == "azworkspace-cf-token-shape"));
}

#[test]
fn another_text_than_the_checked_one_is_not_saved() {
    let mut b = bench();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    b.check(GOOD);
    b.type_in(ZoneField::Token, "another-text");
    b.go(ZoneAct::Save);
    assert_eq!(b.entry(), None);
    assert!(matches!(b.ws.zone_ui.checked, Checked::NotYet));
}

#[test]
fn a_saved_token_is_taken_without_a_question_the_next_time() {
    let mut b = Bench::saved();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    assert!(b.ws.zone_ui.at().is_none(), "closed: the token is gone from the memory");
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    assert_eq!(b.list().len(), 1);
}

#[test]
fn replace_can_be_cancelled_and_remove_takes_it_out_of_the_keyring() {
    let mut b = Bench::saved();
    b.go(ZoneAct::Replace);
    assert!(has_id(&b.part(), "workspace-zone-token"));
    b.go(ZoneAct::KeepSaved);
    assert_eq!((b.entry().as_deref(), b.list().len()), (Some(GOOD), 1));
    press(&mut b.ws, Act::Ask(Box::new(Act::Zone(ZoneAct::RemoveToken))));
    assert!(b.entry().is_some(), "it is asked first");
    press(&mut b.ws, Act::Sure(Box::new(Act::Zone(ZoneAct::RemoveToken))));
    assert_eq!((b.entry(), b.said()), (None, "azworkspace-zone-token-removed"));
}

#[test]
fn one_record_is_added_edited_and_deleted() {
    let mut b = Bench::saved();
    let before = b.sim.records(&b.zone);
    b.add(RecordKind::A, "wp", "203.0.113.10");
    assert_eq!((b.said(), &b.ws.sheet), ("azworkspace-zone-did-add", &Sheet::None));
    assert_eq!(b.list(), ["A example.org 203.0.113.1", "A wp.example.org 203.0.113.10"]);

    let shown = b.record("wp.example.org");
    b.go(ZoneAct::Sheet(ZoneSheet::Edit(shown)));
    assert_eq!(b.ws.draft(&Field::Zone(ZoneField::Value)), "203.0.113.10");
    b.go(ZoneAct::Change);
    assert_eq!(b.notice(), "azworkspace-zone-did-same");
    b.type_in(ZoneField::Value, "203.0.113.11");
    b.go(ZoneAct::Change);
    assert_eq!(b.said(), "azworkspace-zone-did-change");

    let shown = b.record("wp.example.org");
    b.go(ZoneAct::Sheet(ZoneSheet::Delete(shown)));
    assert_eq!(b.list().len(), 2, "it is asked first");
    b.go(ZoneAct::Delete);
    assert_eq!(b.said(), "azworkspace-zone-did-delete");
    assert_eq!(b.sim.records(&b.zone), before);
}

#[test]
fn a_wrong_field_stays_in_the_sheet_and_nothing_is_sent() {
    let mut b = Bench::saved();
    let calls = b.sim.calls();
    b.add(RecordKind::A, "wp", "not an address");
    assert_eq!((b.notice(), &b.ws.sheet), ("azworkspace-zone-fault-ipv4", &Sheet::Zone(ZoneSheet::Add)));
    assert_eq!(b.sim.calls(), calls);
}

#[test]
fn a_second_address_of_a_name_is_asked_about_once() {
    let mut b = Bench::saved();
    b.add(RecordKind::A, "@", "203.0.113.10");
    assert_eq!((b.ws.zone_ui.beside.len(), b.list().len()), (1, 1));
    b.type_in(ZoneField::Value, "203.0.113.12");
    assert!(b.ws.zone_ui.beside.is_empty(), "another address is another question");
    b.go(ZoneAct::Add);
    assert_eq!(b.list().len(), 1);
    b.go(ZoneAct::Add);
    assert_eq!(b.list().len(), 2);
}

#[test]
fn a_record_that_somebody_changed_in_the_meantime_is_left_alone() {
    let mut b = Bench::saved();
    let shown = b.record(ZONE);
    b.go(ZoneAct::Sheet(ZoneSheet::Delete(shown.clone())));
    b.sim.set_content(&shown.record.id, "203.0.113.77");
    b.go(ZoneAct::Delete);
    assert_eq!(b.said(), "azworkspace-zone-elsewhere");
    assert_eq!(b.list(), ["A example.org 203.0.113.77"], "the list shows it as it is now");
}

#[test]
fn an_answer_that_is_lost_leads_to_the_list_and_not_to_a_second_try() {
    let mut b = Bench::saved();
    b.sim.lose_answers(1);
    b.add(RecordKind::A, "wp", "203.0.113.10");
    assert_eq!((b.said(), b.list().len()), ("azworkspace-zone-unsure", 2));
    assert!(b.ws.zone_ui.to_read(), "the window does not go before somebody has read it");
}

#[test]
fn a_text_that_is_too_long_is_said_and_never_cut() {
    let mut b = Bench::saved();
    let long = "x".repeat(cf_records::MAX_TXT_BYTES + 1);
    b.go(ZoneAct::Sheet(ZoneSheet::Add));
    b.go(ZoneAct::Kind(RecordKind::Txt));
    b.type_in(ZoneField::Name, "wp");
    assert!(crate::ws_actions::field_cap(&b.ws, &Field::Zone(ZoneField::Value)) > long.len(), "the window keeps all of it");
    b.type_in(ZoneField::Value, &long);
    b.go(ZoneAct::Add);
    assert_eq!((b.notice(), b.list().len()), ("azworkspace-zone-fault-long", 1));
}

#[test]
fn the_first_change_shows_the_right_to_change() {
    let change = |b: &Bench| match &b.ws.zone_ui.checked {
        Checked::OfSaved(TokenCheck::Active { zone: ZoneSeen::Found { change, .. }, .. }) => *change,
        other => panic!("no saved token: {other:?}"),
    };
    let mut b = bench();
    b.sim.say_nothing_about_dns();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    b.check(GOOD);
    b.go(ZoneAct::Save);
    assert_eq!(change(&b), Right::NotKnown);
    b.add(RecordKind::A, "wp", "203.0.113.10");
    assert_eq!(change(&b), Right::Yes);

    let mut b = bench();
    b.sim.say_nothing_about_dns();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    b.check(READER);
    b.go(ZoneAct::Save);
    b.add(RecordKind::A, "wp", "203.0.113.10");
    assert_eq!((b.notice(), change(&b)), ("azworkspace-zone-may-not", Right::No));
}

#[test]
fn the_part_stays_open_while_a_record_is_written() {
    let mut b = Bench::saved();
    b.go(ZoneAct::Sheet(ZoneSheet::Add));
    b.type_in(ZoneField::Name, "wp");
    b.type_in(ZoneField::Value, "203.0.113.10");
    let mut out = Vec::new();
    crate::ws_host_zone::reduce(&mut b.ws, ZoneAct::Add, &mut out);
    assert!(b.ws.zone_ui.holds());
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    assert_eq!(b.ws.zone_ui.open.as_deref(), Some(ZONE));
}

#[test]
fn a_replaced_token_of_a_longer_name_does_not_stay_in_the_way() {
    let b = Bench::saved();
    let keyring = b.ws.services.keyring.as_ref();
    keyring.set(&zone_token_entry("shop.example.org"), READER).expect("the keyring in memory");
    let kept = keep(keyring, ZONE.to_string(), Secret::new(GOOD), Some("shop.example.org".to_string()));
    assert!(matches!(kept, Ok(kept) if kept.zone == ZONE));
    assert!(matches!(load(keyring, "shop.example.org"), Ok(LoadEnd::Found(kept)) if kept.zone == ZONE));
}

#[test]
fn the_token_of_the_domain_over_it_stays_when_a_domain_gets_its_own() {
    let b = Bench::saved();
    let keyring = b.ws.services.keyring.as_ref();
    let kept = keep(keyring, "shop.example.org".to_string(), Secret::new(READER), Some(ZONE.to_string()));
    assert!(matches!(kept, Ok(kept) if kept.zone == "shop.example.org"));
    assert_eq!(b.entry().as_deref(), Some(GOOD));
}

#[test]
fn a_domain_that_goes_or_moves_to_another_company_closes_the_part() {
    let mut b = Bench::saved();
    // opened from the list at the side: no domain was picked
    b.ws.domain_open = None;
    press(&mut b.ws, Act::RemoveDomain(ZONE.to_string()));
    assert!(b.ws.zone_ui.open.is_none() && b.ws.zone_ui.at().is_none());
}

#[test]
fn the_token_is_in_no_text_of_the_state() {
    let mut b = bench();
    b.go(ZoneAct::Toggle(ZONE.to_string()));
    b.type_in(ZoneField::Token, GOOD);
    assert!(!format!("{:?}", b.ws.zone_ui).contains(GOOD));
    b.go(ZoneAct::Check);
    b.go(ZoneAct::Save);
    assert!(!format!("{:?}", b.ws.zone_ui).contains(GOOD));
}

#[test]
fn another_domain_or_section_forgets_the_token() {
    let mut b = Bench::saved();
    let _there = b.ws.workspace.add_domain("example.com", &Limits::default());
    press(&mut b.ws, Act::OpenDomain("example.com".to_string()));
    assert!(b.ws.zone_ui.open.is_none() && b.ws.zone_ui.at().is_none());
}

#[test]
fn the_own_servers_that_fit_are_offered() {
    let mut model = azworkspace_core::admin_model::sample();
    model.servers.truncate(1);
    model.servers[0].host = "2001:db8::10".to_string();
    model.servers[0].ipv4 = Some("203.0.113.10".to_string());
    let of = |kind| servers_for(&model, kind).into_iter().map(|(_, address)| address.to_string()).collect::<Vec<_>>();
    assert_eq!(of(RecordKind::A), ["203.0.113.10"]);
    assert_eq!(of(RecordKind::Aaaa), ["2001:db8::10"]);
    assert!(of(RecordKind::Cname).is_empty());
}

#[test]
fn a_token_of_the_domain_over_it_is_found() {
    assert_eq!(zones_over("shop.example.org"), ["shop.example.org", "example.org"]);
    let b = Bench::saved();
    assert!(matches!(load(b.ws.services.keyring.as_ref(), "shop.example.org"), Ok(LoadEnd::Found(kept)) if kept.zone == ZONE));
}
