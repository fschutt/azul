//! The app's Cloudflare client and writers against the Cloudflare simulator on the virtual network,
//! with the records mirrored into the test DNS server: write through the API, then read the zone's
//! own name servers with the app's DNS client. Nothing leaves the machine.

use std::sync::Arc;

use azul_storage::transport::Method;
use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints, InTheWay},
    dns::MicroDns,
    dns_records::{self, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec, State},
    dns_writer::{CloudflareWriter, DnsWriter, Wanted},
    limits::Limits,
    stalwart_plan::Secret,
};

use crate::{
    cloudflare_sim::{CloudflareSim, Token, TxtStyle},
    dns_server::{DnsServer, Zone},
    net::VirtualNet,
};

const TOKEN: &str = "sim-token-0123456789abcdef";

struct World {
    net: VirtualNet,
    sim: CloudflareSim,
    zone_id: String,
    dns_zone: Zone,
    _server: DnsServer,
    resolver: MicroDns,
}

fn world(propagation_questions: u32) -> World {
    let net = VirtualNet::new();
    let sim = CloudflareSim::new();
    sim.add_token(TOKEN);
    let zone_id = sim.add_zone("example.org", "active");
    let dns_zone = Zone::new(&["example.org"]);
    sim.mirror_into(dns_zone.clone(), propagation_questions);
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    let server = DnsServer::start(dns_zone.clone()).unwrap();
    let resolver = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    World { net, sim, zone_id, dns_zone, _server: server, resolver }
}

fn client(world: &World) -> Cloudflare<'_> {
    Cloudflare::new(&world.net, Secret::new(TOKEN), Endpoints::production(), Limits::default())
}

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: format!("MIIBIjANBgkq{}", "A".repeat(380)) },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn posts(world: &World) -> usize {
    world.net.seen_for("api.cloudflare.com").iter().filter(|s| s.method == Method::Post).count()
}

#[test]
fn the_records_written_through_the_api_are_in_the_zone_when_its_own_servers_are_asked() {
    let w = world(0);
    let cf = client(&w);
    let wanted = Wanted::mail(&spec());
    let report = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    assert_eq!(report.written.created.len(), wanted.records.len());
    let mut records = wanted.records.clone();
    dns_records::verify(&w.resolver, &mut records);
    for record in &records {
        assert_eq!(record.state, State::Found, "{} {}", record.kind.label(), record.fqdn);
    }
    assert!(dns_records::required_ready(&records));
    // every record of ours carries the comment, and the long DKIM key is whole at both ends
    assert!(w.sim.records(&w.zone_id).iter().all(|(_, _, _, _, comment)| comment.as_deref() == Some("azlin")));
    assert_eq!(posts(&w), 1, "the whole list is one batch");
}

#[test]
fn a_second_run_writes_nothing_with_either_way_cloudflare_shows_a_txt_value() {
    for style in [TxtStyle::Quoted, TxtStyle::Plain] {
        let w = world(0);
        w.sim.set_txt_style(style);
        let cf = client(&w);
        let wanted = Wanted::mail(&spec());
        let writer = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave };
        writer.write(&wanted).unwrap();
        let after_first = posts(&w);
        let again = writer.write(&wanted).unwrap();
        assert!(again.written.created.is_empty(), "{style:?}");
        assert_eq!(again.written.kept.len(), wanted.records.len(), "{style:?}");
        assert_eq!(posts(&w), after_first, "{style:?}: nothing was written the second time");
    }
}

#[test]
fn a_record_of_the_user_in_the_way_is_left_alone_until_the_user_says_replace() {
    let w = world(0);
    let theirs = w.sim.put_record(&w.zone_id, "MX", "example.org", "aspmx.l.google.com", Some(1), None);
    let cf = client(&w);
    let wanted = Wanted::mail(&spec());
    let left = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    assert!(left.written.held.contains(&"MX example.org".to_string()) && left.written.held.contains(&"TXT example.org".to_string()), "the mail waits, with the line that says who may send: {:?}", left.written);
    assert!(left.written.conflicts.is_empty(), "{:?}", left.written);
    assert!(w.sim.records(&w.zone_id).iter().any(|(k, _, c, _, _)| k == "MX" && c == "aspmx.l.google.com"), "{theirs}: still there");
    assert_eq!(w.dns_zone.texts("example.org", 15), vec!["1 aspmx.l.google.com"], "and in DNS");
    let replaced = CloudflareWriter { client: &cf, in_the_way: InTheWay::ReplaceAndMoveMail }.write(&wanted).unwrap();
    assert_eq!(replaced.written.replaced, vec!["MX example.org"]);
    assert_eq!(w.dns_zone.texts("example.org", 15), vec!["10 mail.example.org"], "the old MX is gone and ours is the only one");
}

#[test]
fn a_batch_with_one_record_that_cloudflare_refuses_writes_none_of_them() {
    let w = world(0);
    // a CNAME at the mail host: an address record may not stand next to it
    w.sim.put_record(&w.zone_id, "CNAME", "mail.example.org", "elsewhere.example.net", None, None);
    let cf = client(&w);
    let before = w.sim.records(&w.zone_id).len();
    let error = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&Wanted::mail(&spec())).unwrap_err();
    assert_eq!(error.key, "azworkspace-cf-error");
    assert_eq!(error.get("code"), Some("81054"));
    assert_eq!(w.sim.records(&w.zone_id).len(), before, "the other records of the batch were not written either");
}

#[test]
fn the_undo_takes_away_what_azlin_wrote_and_nothing_else() {
    let w = world(0);
    w.sim.put_record(&w.zone_id, "TXT", "example.org", "google-site-verification=abc", None, Some("mine"));
    let cf = client(&w);
    let wanted = Wanted::mail(&spec());
    CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    let removed = cf.remove_ours(&w.zone_id).unwrap();
    assert_eq!(removed, wanted.records.len());
    let left = w.sim.records(&w.zone_id);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].2, "google-site-verification=abc");
    assert!(w.dns_zone.texts("_dmarc.example.org", 16).is_empty());
}

#[test]
fn a_record_that_has_not_reached_the_name_servers_yet_shows_as_missing_and_then_as_found() {
    let w = world(3);
    let cf = client(&w);
    let wanted = Wanted::mail(&spec());
    CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    let mut records = wanted.records.clone();
    dns_records::verify(&w.resolver, &mut records);
    assert!(!dns_records::required_ready(&records), "the first look comes before the record is everywhere");
    for _ in 0..8 {
        dns_records::verify(&w.resolver, &mut records);
        if dns_records::required_ready(&records) {
            break;
        }
    }
    assert!(dns_records::required_ready(&records));
}

#[test]
fn a_token_that_is_wrong_expired_or_may_not_edit_is_told_apart() {
    let w = world(0);
    w.sim.add_token_with(Token { value: "old".to_string(), status: "expired".to_string(), can_read: true, can_edit: true });
    w.sim.add_token_with(Token { value: "readonly".to_string(), status: "active".to_string(), can_read: true, can_edit: false });
    let with = |token: &str| Cloudflare::new(&w.net, Secret::new(token), Endpoints::production(), Limits::default());
    assert_eq!(with("nobody").verify_token().unwrap_err().key, "azworkspace-cf-token-denied");
    assert_eq!(with("old").verify_token().unwrap_err().key, "azworkspace-cf-token-inactive");
    assert!(with(TOKEN).verify_token().is_ok());
    // a token that belongs to the account is known at the account only
    w.sim.add_zone_token("account", &["example.org"], true);
    w.sim.token_of_account("account");
    assert_eq!(with("account").verify_token().unwrap().status, "active");
    let read_only = with("readonly");
    assert!(read_only.verify_token().is_ok());
    assert_eq!(read_only.zones(None).unwrap().len(), 1, "it can read");
    let wanted = Wanted::mail(&spec());
    let error = CloudflareWriter { client: &read_only, in_the_way: InTheWay::Leave }.write(&wanted).unwrap_err();
    assert_eq!(error.key, "azworkspace-cf-token-denied", "and cannot write");
    assert!(w.sim.records(&w.zone_id).is_empty());
}

#[test]
fn a_rate_limit_and_a_server_error_are_answers_and_the_next_call_works() {
    let w = world(0);
    let cf = client(&w);
    w.sim.rate_limit_next(1);
    let error = cf.zones(None).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("seconds")), ("azworkspace-cf-rate-limited", Some("5")));
    w.sim.fail_next(1);
    assert_eq!(cf.zones(None).unwrap_err().key, "azworkspace-cf-error");
    assert_eq!(cf.zones(None).unwrap().len(), 1);
}

#[test]
fn a_zone_that_is_not_active_yet_is_not_written_to() {
    let w = world(0);
    w.sim.add_zone("pending.org", "pending");
    let cf = client(&w);
    let wanted = Wanted::mail(&MailSpec { domain: "pending.org".to_string(), ..spec() });
    let error = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap_err();
    assert_eq!(error.key, "azworkspace-cf-zone-pending");
    let elsewhere = Wanted::mail(&MailSpec { domain: "not-mine.org".to_string(), ..spec() });
    assert_eq!(CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&elsewhere).unwrap_err().key, "azworkspace-cf-no-zone");
}

#[test]
fn a_host_nobody_serves_is_an_unreachable_service_not_a_panic() {
    let net = VirtualNet::new();
    let cf = Cloudflare::new(&net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
    assert_eq!(cf.verify_token().unwrap_err().key, "azworkspace-cf-unreachable");
}

#[test]
fn a_page_on_two_servers_writes_two_address_records_that_both_answer() {
    let w = world(0);
    let cf = client(&w);
    let wanted = Wanted::page("example.org", "docs.example.org", &["203.0.113.1".to_string(), "203.0.113.2".to_string()]);
    CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    let mut texts = w.dns_zone.texts("docs.example.org", 1);
    texts.sort();
    assert_eq!(texts, vec!["203.0.113.1", "203.0.113.2"]);
    let again = CloudflareWriter { client: &cf, in_the_way: InTheWay::Leave }.write(&wanted).unwrap();
    assert!(again.written.created.is_empty());
}
