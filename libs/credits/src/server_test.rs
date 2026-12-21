use std::collections::BTreeMap;

use azlin_contract::credits::{DevicesRequest, DEVICES_DOMAIN, DEVICE_HEADER, SIGNATURE_HEADER, SIGN_DOMAIN, TIME_HEADER};
use azul_crypto::{
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys},
};

use super::{
    request::{Claim, Denied},
    roster::network_id,
    ticket::{Ticket, TicketKey},
    *,
};
use crate::{ledger::*, Day, Micros};
use azlin_contract::Currency;

const NOW: u64 = 1_797_638_400; // 2026-12-19

struct Key(SigningKeys);

impl Key {
    fn new() -> Key {
        Key(sig_keygen(SUITE_STRONG_1024, &mut OsRng).expect("a key").1)
    }
    fn public(&self) -> String {
        hex(&self.0.verify_keys().to_bytes())
    }
    fn sign(&self, domain: &str, message: &[u8]) -> String {
        hex(&sign(&Policy::strongest().at(NOW), &self.0, domain, message, &mut OsRng).expect("signed").to_bytes())
    }
}

fn list(owner: &Key, devices: &[(char, &str, &Key)], epoch: u64) -> String {
    let devices: Vec<serde_json::Value> = devices
        .iter()
        .map(|(id, role, k)| serde_json::json!({"id": id.to_string().repeat(64), "name": "pc", "role": role, "suite": 3, "keys": k.public()}))
        .collect();
    serde_json::json!({"v": 1, "name": "home", "epoch": epoch, "issued": NOW, "owner": {"suite": 3, "keys": owner.public()}, "devices": devices}).to_string()
}

fn request(owner: &Key, list: String) -> DevicesRequest {
    let account = network_id(&owner.public()).expect("id")[..12].to_string();
    let signature = owner.sign(DEVICES_DOMAIN, list.as_bytes());
    DevicesRequest { account, list, signature }
}

#[test]
fn a_signed_list_names_its_account_and_its_owner_machine() {
    let (owner, a, b) = (Key::new(), Key::new(), Key::new());
    let r = request(&owner, list(&owner, &[('a', "founder", &a), ('b', "member", &b)], 7));
    let roster = Roster::open(&r, NOW).expect("opened");
    assert_eq!((roster.account(), roster.epoch), (r.account.as_str(), 7));
    assert!(roster.find(&"a".repeat(64)).is_some_and(|m| m.owner));
    assert!(roster.find(&"b".repeat(64)).is_some_and(|m| !m.owner));
}

#[test]
fn a_list_somebody_else_signed_or_changed_is_refused() {
    let (owner, thief, a) = (Key::new(), Key::new(), Key::new());
    let good = request(&owner, list(&owner, &[('a', "founder", &a)], 1));
    // another key signs the owner's list
    let forged = DevicesRequest { signature: thief.sign(DEVICES_DOMAIN, good.list.as_bytes()), ..good.clone() };
    assert!(Roster::open(&forged, NOW).is_err_and(|e| e.contains("did not sign")));
    // the owner's signature under a list with one more machine
    let more = DevicesRequest { list: list(&owner, &[('a', "founder", &a), ('b', "member", &thief)], 1), ..good.clone() };
    assert!(Roster::open(&more, NOW).is_err_and(|e| e.contains("did not sign")));
    // the thief's own good list, sent for the owner's account
    let own = request(&thief, list(&thief, &[('b', "founder", &thief)], 9));
    let elsewhere = DevicesRequest { account: good.account.clone(), ..own };
    assert!(Roster::open(&elsewhere, NOW).is_err_and(|e| e.contains("another network")));
    // a good signature in another domain
    let domain = DevicesRequest { signature: owner.sign(SIGN_DOMAIN, good.list.as_bytes()), ..good };
    assert!(Roster::open(&domain, NOW).is_err_and(|e| e.contains("did not sign")));
}

#[test]
fn a_list_needs_one_owner_machine_and_each_machine_once() {
    let (owner, a) = (Key::new(), Key::new());
    for devices in [vec![('a', "member", &a)], vec![('a', "founder", &a), ('b', "founder", &a)], vec![('a', "founder", &a), ('a', "member", &a)], vec![('a', "founder", &a), ('b', "admin", &a)]] {
        assert!(Roster::open(&request(&owner, list(&owner, &devices, 1)), NOW).is_err(), "{}", devices.len());
    }
    let many: Vec<(char, &str, &Key)> = (0..40).map(|_| ('a', "member", &a)).collect();
    assert!(Roster::open(&request(&owner, list(&owner, &many, 1)), NOW).is_err());
}

fn headers(device: &str, time: u64, signature: String) -> BTreeMap<String, String> {
    BTreeMap::from([
        (DEVICE_HEADER.to_string(), device.to_string()),
        (TIME_HEADER.to_string(), time.to_string()),
        (SIGNATURE_HEADER.to_string(), signature),
    ])
}

#[test]
fn a_request_verifies_only_as_it_was_signed_and_in_its_time() {
    let key = Key::new();
    let device = "a".repeat(64);
    let message = azlin_contract::credits::signed_message("POST", "/v1/credits/limit", NOW, b"{}");
    let h = headers(&device, NOW, key.sign(SIGN_DOMAIN, &message));
    let read = |now| Claim::read(&|n| h.get(n).cloned(), now);
    let claim = read(NOW).expect("claim");
    let check = |m: &str, p: &str, b: &[u8]| claim.verify(3, &key.public(), m, p, b, NOW);
    assert_eq!(check("POST", "/v1/credits/limit", b"{}"), Ok(()));
    assert_eq!(check("POST", "/v1/credits/limit", b"{ }"), Err(Denied::BadSignature));
    assert_eq!(check("GET", "/v1/credits/limit", b"{}"), Err(Denied::BadSignature));
    assert_eq!(check("POST", "/v1/credits/topup", b"{}"), Err(Denied::BadSignature));
    assert_eq!(claim.verify(3, &Key::new().public(), "POST", "/v1/credits/limit", b"{}", NOW), Err(Denied::BadSignature));
    assert!(read(NOW + 300).is_ok() && read(NOW - 300).is_ok());
    assert_eq!(read(NOW + 301), Err(Denied::Stale));
    assert_eq!(read(NOW - 301), Err(Denied::Stale));
}

#[test]
fn headers_that_do_not_read_are_unsigned() {
    let device = "a".repeat(64);
    let good = headers(&device, NOW, "00ff".into());
    for (name, value) in [(DEVICE_HEADER, "A".repeat(64)), (DEVICE_HEADER, "d1".into()), (TIME_HEADER, "now".into()), (TIME_HEADER, "-1".into()), (SIGNATURE_HEADER, String::new()), (SIGNATURE_HEADER, "0".into()), (SIGNATURE_HEADER, "zz".into())] {
        let mut h = good.clone();
        h.insert(name.to_string(), value);
        assert_eq!(Claim::read(&|n| h.get(n).cloned(), NOW), Err(Denied::Unsigned), "{name}");
    }
    assert_eq!(Claim::read(&|_| None, NOW), Err(Denied::Unsigned));
}

#[test]
fn a_request_has_the_same_name_under_a_fresh_signature_and_another_for_another_body() {
    let device = "a".repeat(64);
    let claim = |sig: &str| Claim::read(&|n| headers(&device, NOW, sig.into()).get(n).cloned(), NOW).expect("claim");
    assert_eq!(claim("00").request_id("POST", "/x", b"1"), claim("01").request_id("POST", "/x", b"1"));
    assert_ne!(claim("00").request_id("POST", "/x", b"1"), claim("00").request_id("POST", "/x", b"2"));
}

#[test]
fn a_ticket_opens_with_the_servers_key_until_its_end_and_names_no_account() {
    let key = TicketKey::generate().expect("key");
    let t = Ticket { hold: "h_1".into(), cap_micros: 1500, currency: "EUR".into(), class: "linux-x86-64".into(), cpu_s: 30, cpu_nanos: 50_000, egress_micros: 10_000, expires_at: NOW + 60 };
    assert_eq!((t.used_micros(30, 0), t.used_micros(10, 1 << 30)), (1500, 10_500), "the bytes sent count too");
    let (text, signature) = t.sign(&key, NOW).expect("signed");
    assert!(!text.contains("account"));
    let (suite, public) = key.public();
    assert_eq!(Ticket::open(&text, &signature, suite, &public, NOW), Some(t.clone()));
    assert_eq!(Ticket::open(&text, &signature, suite, &public, NOW + 61), None);
    let raised = text.replace("cap_micros=1500", "cap_micros=9500");
    assert_eq!(Ticket::open(&raised, &signature, suite, &public, NOW), None);
    let other = TicketKey::generate().expect("key").public();
    assert_eq!(Ticket::open(&text, &signature, other.0, &other.1, NOW), None);
    let again = TicketKey::parse(&key.to_text()).expect("reads back");
    assert_eq!(again.public(), (suite, public));
    assert!(TicketKey::parse("3:00").is_err() && TicketKey::parse("x").is_err());
    assert_eq!(Ticket::parse(&format!("{text}more=1\n")), None);
}

#[test]
fn a_ledger_reads_back_as_it_was_stored() {
    let day = Day(20_806);
    let mut l = Ledger::new(Currency::parse("EUR").expect("EUR"));
    let s = |t: &str| Source(t.into());
    let events = [
        Event::Deposit { source: s("d"), amount: Micros(20_000_000) },
        Event::Hold { source: s("h1"), job: "j1".into(), project: "azul".into(), member: Some("m".into()), estimate: Micros(1_000_000), factor: 1500, min: Micros(1) },
        Event::Hold { source: s("h2"), job: "j2".into(), project: "site".into(), member: None, estimate: Micros(1_000), factor: 1500, min: Micros(1) },
        Event::Settle { source: s("s1"), hold: HoldId(1), cost: Micros(700_000) },
        Event::SetAuto { source: s("a"), auto: AutoRule { on: true, below: Micros(50_000_000), amount: Micros(5_000_000), month_max: Micros(9_000_000) }, by: Actor::Owner },
        Event::AutoStart { source: s("c") },
        Event::StorageDay { source: s("st"), namespace: "cache".into(), project: "azul".into(), cost: Micros(30_000_000) },
    ];
    for e in events {
        assert!(matches!(l.apply(e, day), Outcome::Applied(_)));
    }
    l.count_unpaid_day(day);
    let mut back = snapshot::load(&snapshot::save(&l)).expect("reads");
    assert_eq!(back.status(day), l.status(day));
    assert_eq!((back.auto(), back.unpaid_days(), back.paid()), (l.auto(), 1, true));
    // the open hold is known by its source, the closed one through the journal
    let again = |source: &str| Event::Hold { source: s(source), job: "j".into(), project: "azul".into(), member: None, estimate: Micros(1), factor: 1500, min: Micros(1) };
    assert_eq!(back.apply(again("h2"), day), Outcome::Repeat);
    back.note_applied(s("d"));
    assert_eq!(back.apply(Event::Deposit { source: s("d"), amount: Micros(1) }, day), Outcome::Repeat);
}

#[test]
fn a_stored_ledger_whose_holds_do_not_add_up_is_refused() {
    let mut l = Ledger::new(Currency::parse("EUR").expect("EUR"));
    l.apply(Event::Deposit { source: Source("d".into()), amount: Micros(5_000_000) }, Day(1));
    l.apply(Event::Hold { source: Source("h".into()), job: "j".into(), project: "p".into(), member: None, estimate: Micros(1000), factor: 1000, min: Micros(1) }, Day(1));
    let text = snapshot::save(&l);
    assert!(snapshot::load(&text).is_ok());
    for (from, to) in [("\"held\":1000", "\"held\":0"), ("\"balance\":5000000", "\"balance\":1"), ("\"v\":1", "\"v\":2"), ("\"next_hold\":2", "\"next_hold\":1")] {
        assert!(text.contains(from), "{from} in {text}");
        assert!(snapshot::load(&text.replace(from, to)).is_err(), "{to}");
    }
    assert!(snapshot::load("").is_err());
}

const SETTINGS: &str = r#"{"currency":"EUR","prices":{"EUR":{"classes":[{"class":"linux-x86-64","nanos_per_cpu_s":50000}],
  "egress_micros_per_gib":10000,"storage_micros_per_gib_month":20000,"min_hold_cpu_s":60}},
  "refund_fee":{"permille":15,"fixed_micros":250000}}"#;

#[test]
fn the_settings_read_and_a_wrong_one_is_named() {
    let c = Config::parse(SETTINGS).expect("settings");
    assert_eq!(c.first_currency().map(|c| c.as_str().to_string()), Some("EUR".into()));
    for (from, to) in [("\"currency\":\"EUR\"", "\"currency\":\"USD\""), ("{\"EUR\":", "{\"GBP\":"), ("50000", "0"), ("\"min_hold_cpu_s\":60", "\"min_hold_cpu_s\":0"), ("20000", "0"), ("\"permille\":15", "\"permille\":1500"), ("\"refund_fee\"", "\"refundfee\"")] {
        assert!(SETTINGS.contains(from), "{from}");
        assert!(Config::parse(&SETTINGS.replace(from, to)).is_err(), "{from} -> {to}");
    }
}

#[test]
fn the_refund_fee_rounds_up_to_a_cent_and_is_at_most_the_refund() {
    let c = Config::parse(SETTINGS).expect("settings");
    // 1.5 % of 20.00 is 0.30, and 0.25
    assert_eq!(c.refund_fee.on(Micros(20_000_000), 2), Micros(550_000));
    assert_eq!(c.refund_fee.on(Micros(19_990_000), 2), Micros(550_000), "0.29985 and 0.25 is 0.55 rounded up");
    assert_eq!(c.refund_fee.on(Micros(100_000), 2), Micros(100_000));
}

#[test]
fn notices_say_what_happens_to_the_files_and_when() {
    let day = Day(20_806);
    let mut l = Ledger::new(Currency::parse("EUR").expect("EUR"));
    assert!(answer::notices(&l, &crate::STORAGE_RULE).is_empty());
    l.apply(Event::StorageDay { source: Source("s".into()), namespace: "cache".into(), project: "azul".into(), cost: Micros(10) }, day);
    let kinds = |l: &Ledger| answer::notices(l, &crate::STORAGE_RULE).into_iter().map(|n| (n.kind, n.days_left)).collect::<Vec<_>>();
    for i in 0..104 {
        l.count_unpaid_day(day.plus(i));
        let want = match i + 1 {
            104 => ("storage_archived", 0),
            n if n >= 30 => ("storage_reminder", 104 - n),
            n => ("storage_read_only", 104 - n),
        };
        assert_eq!(kinds(&l), vec![(want.0.to_string(), Some(want.1))]);
    }
}

#[test]
fn hex_reads_back_and_refuses_what_is_none() {
    assert_eq!(unhex(&hex(&[0, 15, 255]), 3), Some(vec![0, 15, 255]));
    assert_eq!(unhex("000102", 2), None);
    assert_eq!(unhex("0", 9), None);
    assert_eq!(unhex("é0", 9), None);
    assert_ne!(id_of(&[b"ab", b"c"]), id_of(&[b"a", b"bc"]));
}
