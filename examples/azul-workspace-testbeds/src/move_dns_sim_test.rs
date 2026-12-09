//! The move of a domain's DNS to Cloudflare, end to end: the app's code against the account of the
//! simulators on the virtual network and against real DNS servers of the loopback (the old
//! provider's, Cloudflare's, and the parent that holds the DS record). Time is a counting clock, so
//! a wait of an hour takes no time. Nothing leaves the machine.

use std::{net::Ipv4Addr, sync::Arc};

use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    dns_records::State,
    limits::Limits,
    move_dns::{go_back, ready_to_switch, CannotWhy, Dnssec, Mover, RowState, Step, Wait, MAX_WAIT_SECS},
    stalwart_plan::Secret,
};

use super::*;
use crate::{
    cloudflare_account::{CloudflareAccount, Rights},
    dns_server::{DnsServer, Rdata, Zone},
    net::VirtualNet,
};

const TOKEN: &str = "cf-test-token-not-real-0123456789abcdef";
const DOMAIN: &str = "example.org";
const OLD: [&str; 2] = ["ns1.old-host.example", "ns2.old-host.example"];
const NEW: [&str; 2] = ["matteo.ns.cloudflare.com", "ruth.ns.cloudflare.com"];

struct World {
    net: VirtualNet,
    account: CloudflareAccount,
    clock: Arc<CountingPace>,
    play: PlayNet,
    new_zone: Zone,
    parent_zone: Zone,
    _servers: Vec<DnsServer>,
}

fn long_key() -> String {
    format!("v=DKIM1; k=rsa; p=MIIBIjANBgkq{}", "A".repeat(380))
}

fn world() -> World {
    let net = VirtualNet::new();
    let account = CloudflareAccount::new();
    account.add_token(TOKEN, Rights::ALL);
    account.install(&net);
    let clock = Arc::new(CountingPace::at(1_800_000_000));
    account.desk.set_clock(clock.clone());
    let play = PlayNet::new(account.desk.delegations());

    // the old provider's zone
    let old = Zone::new(&[DOMAIN]);
    old.add(DOMAIN, Rdata::A(Ipv4Addr::new(203, 0, 113, 7)));
    old.add(DOMAIN, Rdata::Mx(10, "mail.example.org".to_string()));
    old.add_txt(DOMAIN, "v=spf1 mx ~all");
    old.add(DOMAIN, Rdata::Caa(0, "issue".to_string(), "letsencrypt.org".to_string()));
    old.add(DOMAIN, Rdata::Ns("ns1.old-host.example".to_string()));
    old.add("mail.example.org", Rdata::A(Ipv4Addr::new(203, 0, 113, 7)));
    old.add("www.example.org", Rdata::Cname(DOMAIN.to_string()));
    old.add_txt("_dmarc.example.org", "v=DMARC1; p=none");
    old.add_txt("default._domainkey.example.org", &long_key());
    old.add("_submission._tcp.example.org", Rdata::Srv(0, 1, 587, "mail.example.org".to_string()));
    let old_server = DnsServer::start(old).unwrap();

    // Cloudflare's servers hold what the API holds
    let new_zone = Zone::new(&[DOMAIN]);
    account.dns.mirror_into(new_zone.clone(), 0);
    let new_server = DnsServer::start(new_zone.clone()).unwrap();

    // the parent: here it holds the DS record of a signed zone
    let parent_zone = Zone::new(&[DOMAIN]);
    parent_zone.add(DOMAIN, Rdata::Ds(12345, 13, 2, vec![0xab; 32]));
    let parent_server = DnsServer::start(parent_zone.clone()).unwrap();

    for host in OLD {
        play.host(host, old_server.address());
    }
    for host in NEW {
        play.host(host, new_server.address());
    }
    play.public(parent_server.address());
    account.desk.delegations().set(DOMAIN, &OLD);
    // what Cloudflare's own scan finds when the zone is made: the two lines everybody has
    account.desk.quick_scan(DOMAIN, &[("A", DOMAIN, "203.0.113.7", None), ("MX", DOMAIN, "mail.example.org", Some(10))]);
    World { net, account, clock, play, new_zone, parent_zone, _servers: vec![old_server, new_server, parent_server] }
}

fn cloudflare(w: &World) -> Cloudflare<'_> {
    Cloudflare::new(&w.net, Secret::new(TOKEN), Endpoints::production(), Limits::default())
}

fn account_id(w: &World) -> String {
    w.account.registrar.account_id()
}

fn switch_to(w: &World, hosts: &[&str]) {
    w.account.desk.delegations().set(DOMAIN, hosts);
}

const FILE: &str = "$ORIGIN example.org.\n$TTL 3600\n@ IN SOA ns1.old-host.example. hostmaster.example.org. 1 7200 3600 1209600 300\n@ IN NS ns1.old-host.example.\n_submission._tcp IN SRV 0 1 587 mail.example.org.\nshop IN ALIAS example.org.\nblog IN URL \"https://blog.example.net\"\n";

#[test]
fn a_whole_move_from_an_old_provider_to_cloudflare() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());

    // 1. the zone is made, and Cloudflare gave it two name servers
    let mut session = mover.start("Example.ORG.", &account_id(&w)).unwrap();
    assert_eq!(session.domain, DOMAIN);
    assert_eq!(session.new_name_servers, NEW);
    assert_eq!(session.old_name_servers, OLD);
    assert_eq!(session.zone_status, "pending");
    assert_eq!(w.account.desk.creates(), 1);

    // 2. the scan asks the OLD servers for the usual names
    let report = mover.scan(&mut session).unwrap();
    assert_eq!((report.found, report.unreadable, report.could_not_ask), (8, 1, 0), "{report:?}");
    assert!(!report.via_resolvers);
    let review = mover.review(&session).unwrap();
    assert_eq!(review.count(RowState::Copied), 2, "Cloudflare's own scan found the address and the mail exchanger");
    assert_eq!(review.count(RowState::ToCopy), 6, "{:?}", review.rows);
    assert_eq!(review.count(RowState::CannotCopy), 1, "the service line the app cannot read");
    assert_eq!(review.count(RowState::OnlyCloudflare), 0);

    // 3. a pasted zone file brings the service line, an alias, and a redirect that cannot be copied
    let file = mover.add_file(&mut session, FILE);
    assert_eq!((file.lines, file.cannot), (2, 1), "{file:?}");
    assert!(file.cap.is_none());
    let review = mover.review(&session).unwrap();
    assert_eq!(review.count(RowState::ToCopy), 8);
    let blog = review.rows.iter().find(|r| r.name == "blog.example.org").unwrap();
    assert_eq!((blog.state, blog.why.clone()), (RowState::CannotCopy, Some(CannotWhy::Redirect)));
    let shop = review.rows.iter().find(|r| r.name == "shop.example.org").unwrap();
    assert!(shop.alias && shop.kind == "CNAME" && shop.state == RowState::ToCopy);

    // 4. DNSSEC: the parent holds a DS record, so the switch is off until it is gone
    let dnssec = mover.dnssec(&session);
    assert_eq!(dnssec, Dnssec::On(1));
    assert_eq!(ready_to_switch(&review, &dnssec).unwrap_err().key, "azworkspace-move-dnssec-on");
    w.parent_zone.remove(DOMAIN, 43);
    let dnssec = mover.dnssec(&session);
    assert_eq!(dnssec, Dnssec::Off);
    assert_eq!(ready_to_switch(&review, &dnssec).unwrap_err().key, "azworkspace-move-not-copied", "lines are left to copy");

    // 5. the copy: one import, every line "DNS only", none of them marked as ours
    let copied = mover.copy(&mut session).unwrap();
    assert_eq!((copied.sent, copied.added, copied.refused), (8, 8, 0));
    assert_eq!(w.account.desk.imports(), vec![8]);
    let zone_id = session.zone_id.clone();
    let held = w.account.dns.records(&zone_id);
    assert_eq!(held.len(), 10);
    assert!(held.iter().all(|(_, _, _, _, comment)| comment.is_none()), "copied lines are the user's, not ours");
    assert!(held.iter().any(|(kind, name, content, _, _)| kind == "TXT" && name == "default._domainkey.example.org" && *content == long_key()), "the long key went over whole");
    assert!(held.iter().any(|(kind, name, content, _, _)| kind == "CNAME" && name == "shop.example.org" && content == DOMAIN));
    let review = mover.review(&session).unwrap();
    assert_eq!((review.count(RowState::Copied), review.count(RowState::ToCopy), review.count(RowState::CannotCopy)), (10, 0, 1));
    assert!(ready_to_switch(&review, &Dnssec::Off).is_ok());
    assert_eq!(session.step, Step::Review);

    // the move survives a restart of the app, and the token is in no saved byte
    let bytes = session.to_bytes().unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains(TOKEN));
    let mut session = azworkspace_core::move_dns::MoveSession::from_bytes(&bytes).unwrap();

    // 6. the user changes the name servers at the seller; the registry shows it a little at a time
    mover.mark_switched(&mut session);
    assert_eq!(session.step, Step::Wait);
    assert_eq!(mover.wait_once(&mut session), Wait::Old { seen: OLD.map(String::from).to_vec() });
    switch_to(&w, &["matteo.ns.cloudflare.com", "ns1.old-host.example"]);
    assert!(matches!(mover.wait_once(&mut session), Wait::Mixed { .. }));
    assert_eq!(w.account.desk.checks(), 0, "Cloudflare is not asked while the registry still shows old servers");
    switch_to(&w, &NEW);
    assert_eq!(mover.wait_once(&mut session), Wait::Active);
    assert_eq!(w.account.desk.checks(), 1);
    assert_eq!(session.step, Step::Verify);

    // 7. the new servers are asked, directly, for every line
    let verified = mover.verify(&mut session).unwrap();
    assert_eq!(verified.rows.len(), 10);
    assert!(verified.all_found(), "{:?}", verified.rows.iter().filter(|r| r.state != State::Found).collect::<Vec<_>>());
    assert_eq!(session.step, Step::Done);

    // 8. going back is the old name servers, and Cloudflare's zone is left where it is
    assert_eq!(go_back(&mut session), OLD);
    assert!(w.account.dns.zone_info(DOMAIN).is_some());
}

#[test]
fn the_wait_asks_cloudflare_once_an_hour_and_the_zone_every_five_minutes() {
    let w = world();
    w.account.desk.activate_at_check(2);
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.mark_switched(&mut session);
    switch_to(&w, &NEW);
    let mut looks = 0;
    let last = mover.wait_until(&mut session, MAX_WAIT_SECS, &mut |_, wait| {
        looks += 1;
        assert!(!matches!(wait, Wait::Trouble(_) | Wait::CouldNotAsk(_)), "{wait:?}");
        true
    });
    assert_eq!(last, Wait::Active);
    assert_eq!(w.account.desk.checks(), 2, "the first check did not make it active, the one an hour later did");
    assert_eq!(w.account.desk.too_soon(), 0, "the app never asked before the hour was over");
    assert_eq!(w.clock.slept(), 3600);
    assert_eq!(looks, 121);
}

#[test]
fn a_wait_that_is_never_answered_ends_at_its_limit() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.mark_switched(&mut session);
    let last = mover.wait_until(&mut session, 600, &mut |_, _| true);
    assert!(matches!(last, Wait::Old { .. }), "{last:?}");
    assert!(w.clock.slept() >= 600 && w.clock.slept() < 700);
    assert_eq!(w.account.desk.checks(), 0);
}

#[test]
fn a_check_somebody_else_just_asked_for_is_not_a_failure() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    w.account.desk.note_check_now(&session.zone_id);
    switch_to(&w, &NEW);
    let wait = mover.wait_once(&mut session);
    assert_eq!(wait, Wait::New { asked: true });
    assert_eq!((w.account.desk.too_soon(), w.account.desk.checks()), (1, 0));
}

#[test]
fn a_zone_that_is_in_the_account_already_is_used_and_not_made_again() {
    let w = world();
    let id = w.account.dns.add_zone_with(DOMAIN, "pending", &NAME_SERVER_PAIRS[1], &account_id(&w));
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    assert_eq!(session.zone_id, id);
    assert_eq!(session.new_name_servers, NAME_SERVER_PAIRS[1]);
    assert_eq!(w.account.desk.creates(), 0);
}

#[test]
fn a_zone_made_a_moment_ago_by_somebody_else_is_found_after_the_error_that_says_so() {
    let w = world();
    w.account.desk.race_on_create(DOMAIN);
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    assert_eq!(w.account.desk.creates(), 1);
    assert_eq!(session.zone_id, w.account.dns.zone_info(DOMAIN).unwrap().id);
}

#[test]
fn a_domain_that_is_at_cloudflare_already_is_not_moved() {
    let w = world();
    switch_to(&w, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"]);
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    assert_eq!(mover.start(DOMAIN, &account_id(&w)).unwrap_err().key, "azworkspace-move-already-cloudflare");
    assert_eq!(w.account.desk.creates(), 0, "no zone was made");
}

#[test]
fn a_name_that_is_no_domain_and_an_account_that_is_no_id_are_refused_before_any_call() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    for bad in ["", "nodot", "_dmarc.example.org", "a b.org", "-.org"] {
        assert!(mover.start(bad, &account_id(&w)).is_err(), "{bad:?}");
    }
    assert_eq!(mover.start(DOMAIN, "../zones").unwrap_err().key, "azworkspace-reg-account-invalid");
    assert!(w.net.seen_for("api.cloudflare.com").is_empty(), "nothing was asked");
}

#[test]
fn the_old_servers_are_not_asked_after_the_switch() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    switch_to(&w, &NEW);
    assert_eq!(mover.scan(&mut session).unwrap_err().key, "azworkspace-move-scan-after-switch");
    assert!(session.found.is_empty());
}

#[test]
fn old_servers_without_an_address_are_asked_through_the_resolvers() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    switch_to(&w, &["ns9.nowhere.example"]);
    let report = mover.scan(&mut session).unwrap();
    assert!(report.via_resolvers);
}

#[test]
fn lines_cloudflare_does_not_take_are_listed_and_sent_again_only_when_the_user_says_so() {
    let w = world();
    w.account.desk.refuse_type("CAA");
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.scan(&mut session).unwrap();
    let copied = mover.copy(&mut session).unwrap();
    assert_eq!((copied.sent, copied.added, copied.refused), (6, 5, 1));
    let review = mover.review(&session).unwrap();
    let caa = review.rows.iter().find(|r| r.kind == "CAA").unwrap();
    assert_eq!((caa.state, caa.why.clone()), (RowState::CannotCopy, Some(CannotWhy::Refused)));
    assert!(ready_to_switch(&review, &Dnssec::Off).is_ok(), "a refused line is told, it does not stop the move");
    assert_eq!(w.account.desk.imports(), vec![6]);
    // pressing "copy" again sends the refused line again, and only that one
    let again = mover.copy(&mut session).unwrap();
    assert_eq!((again.sent, again.added, again.refused), (1, 0, 1));
    assert_eq!(w.account.desk.imports(), vec![6, 1]);
    // forgetting the refusal makes the line "to copy" again
    session.refused.clear();
    assert_eq!(mover.review(&session).unwrap().count(RowState::ToCopy), 1);
}

#[test]
fn a_copy_with_nothing_to_copy_sends_nothing() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.scan(&mut session).unwrap();
    mover.copy(&mut session).unwrap();
    let again = mover.copy(&mut session).unwrap();
    assert_eq!((again.sent, again.added), (0, 0));
    assert_eq!(w.account.desk.imports().len(), 1, "one import call in all");
}

#[test]
fn the_check_at_the_new_servers_finds_what_is_missing_there() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.scan(&mut session).unwrap();
    mover.copy(&mut session).unwrap();
    switch_to(&w, &NEW);
    assert_eq!(mover.wait_once(&mut session), Wait::Active);
    w.new_zone.remove("mail.example.org", 1);
    let verified = mover.verify(&mut session).unwrap();
    assert!(!verified.all_found());
    let missing: Vec<&str> = verified.rows.iter().filter(|r| r.state == State::Missing).map(|r| r.name.as_str()).collect();
    assert_eq!(missing, vec!["mail.example.org"]);
    assert_eq!(session.step, Step::Verify, "not done while a line is missing");
}

#[test]
fn a_value_that_differs_at_the_new_servers_is_shown_with_what_they_hold() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    mover.scan(&mut session).unwrap();
    mover.copy(&mut session).unwrap();
    w.new_zone.remove("mail.example.org", 1);
    w.new_zone.add("mail.example.org", Rdata::A(Ipv4Addr::new(198, 51, 100, 9)));
    let verified = mover.verify(&mut session).unwrap();
    let row = verified.rows.iter().find(|r| r.name == "mail.example.org").unwrap();
    assert_eq!(row.state, State::Wrong("198.51.100.9".to_string()));
}

#[test]
fn new_servers_nobody_can_find_are_an_error_and_not_a_green_table() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    session.new_name_servers = vec!["unknown.ns.cloudflare.com".to_string()];
    assert_eq!(mover.verify(&mut session).unwrap_err().key, "azworkspace-move-new-servers-unreachable");
}

#[test]
fn a_token_that_may_only_read_cannot_make_a_zone_and_says_so() {
    let w = world();
    w.account.add_token("read-only-token-0123456789", Rights { dns_read: true, dns_edit: false, registrar: false });
    let cf = Cloudflare::new(&w.net, Secret::new("read-only-token-0123456789"), Endpoints::production(), Limits::default());
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let why = mover.start(DOMAIN, &account_id(&w)).unwrap_err();
    assert_eq!(why.key, "azworkspace-cf-token-denied");
    assert!(!why.to_string().contains("read-only-token"));
}

#[test]
fn the_parent_that_cannot_be_asked_is_not_a_green_light() {
    let w = world();
    let cf = cloudflare(&w);
    let mover = Mover::new(&cf, &w.play, w.clock.as_ref());
    let mut session = mover.start(DOMAIN, &account_id(&w)).unwrap();
    // no public resolver at all: DNSSEC cannot be checked, and the app says so
    let silent = PlayNet::new(w.account.desk.delegations());
    let lonely = Mover::new(&cf, &silent, w.clock.as_ref());
    let dnssec = lonely.dnssec(&session);
    assert!(matches!(dnssec, Dnssec::Unknown(_)), "{dnssec:?}");
    assert!(!dnssec.blocks());
    // the parent of the move does not name the domain any more
    switch_to(&w, &[]);
    assert!(matches!(mover.wait_once(&mut session), Wait::CouldNotAsk(_)));
}
