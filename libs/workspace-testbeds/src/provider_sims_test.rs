use super::*;

use azul_storage::keyring::MemoryKeyring;
use azworkspace_core::{
    cloudflare::InTheWay,
    dns_records::{DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
    dns_writer::{DnsWriter, Handoff, Wanted, WriteReport, WriterKind},
    limits::Limits,
    providers::{connect, ProviderApi, ProviderRecord, ProviderWriter, SavedKey},
    timing::CountingPace,
    words::{Outcome, Words},
};

const ALL: [ProviderId; 8] = [ProviderId::Porkbun, ProviderId::Gandi, ProviderId::Hetzner, ProviderId::GoDaddy, ProviderId::Epik, ProviderId::Hostinger, ProviderId::Ionos, ProviderId::Ovh];
const ZONE: &str = "example.org";

fn fields(id: ProviderId) -> Vec<(&'static str, &'static str)> {
    match id {
        ProviderId::Porkbun => vec![("api_key", "pk1_7c1d0e5a9b3f4a62"), ("secret_key", "sk1_41b8f0d2c6e9a375")],
        ProviderId::Epik => vec![("api_key", "e1p2-k3a4-b5c6-d7e8")],
        ProviderId::Ionos => vec![("api_key", "ab12cd34.9f8e7d6c5b4a39281706")],
        ProviderId::Ovh => vec![("app_key", "ak_3f9a1c07d2b8"), ("app_secret", "as_71c0e49b5d3a8f26"), ("consumer_key", "ck_a8d5f2e093b7c614"), ("region", "eu")],
        _ => vec![("token", "tok_5e0a7b13c9d84f2e61a0")],
    }
}

fn spec() -> MailSpec {
    MailSpec {
        domain: ZONE.to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            // 448 characters: the TXT value is longer than one string of 255 bytes
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8A".repeat(14) },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn wanted() -> Wanted {
    Wanted::mail(&spec())
}

struct Bed {
    id: ProviderId,
    net: VirtualNet,
    sim: Arc<ProviderSim>,
    pace: CountingPace,
    key: SavedKey,
}

fn bed(id: ProviderId) -> Bed {
    let sim = ProviderSim::new(id, &fields(id));
    sim.add_zone(ZONE);
    let net = VirtualNet::new();
    sim.mount(&net);
    Bed { id, net, sim, pace: CountingPace::at(1_000), key: SavedKey::new(id, &fields(id)).unwrap() }
}

impl Bed {
    fn api(&self) -> Box<dyn ProviderApi + '_> {
        connect(self.id, &self.key, &self.sim.site(), &self.net, &self.pace, Limits::default()).unwrap()
    }

    fn write_with(&self, wanted: &Wanted, in_the_way: InTheWay) -> Outcome<WriteReport> {
        let api = self.api();
        ProviderWriter { api: &*api, in_the_way }.write(wanted)
    }

    fn write(&self) -> Outcome<WriteReport> {
        self.write_with(&wanted(), InTheWay::Leave)
    }

    /// The rows that are not the provider's own name servers and start of authority.
    fn rows(&self) -> Vec<Row> {
        self.sim.rows(ZONE).into_iter().filter(|r| !matches!(r.kind.as_str(), "NS" | "SOA")).collect()
    }

    /// Every value of the key that is a secret (the region is no secret).
    fn secrets(&self) -> Vec<&'static str> {
        fields(self.id).iter().filter(|(name, _)| *name != "region").map(|(_, v)| *v).collect()
    }
}

/// A TXT value as `id` spells it.
fn native_txt(id: ProviderId, text: &str) -> String {
    match id {
        ProviderId::Gandi | ProviderId::Hetzner | ProviderId::Hostinger => format!("\"{text}\""),
        _ => text.to_string(),
    }
}

/// An MX value as `id` holds it: `(value, priority)`.
fn native_mx(id: ProviderId, host: &str, priority: u16) -> (String, Option<u16>) {
    match id {
        ProviderId::Gandi | ProviderId::Hetzner | ProviderId::Hostinger | ProviderId::Ovh => (format!("{priority} {host}."), None),
        // the service adds the final dot to an MX value
        ProviderId::Epik => (format!("{host}."), Some(priority)),
        _ => (host.to_string(), Some(priority)),
    }
}

#[test]
fn every_provider_checks_the_key_and_the_domain() {
    for id in ALL {
        let bed = bed(id);
        assert!(bed.api().check(ZONE).is_ok(), "{id:?}");
        assert_eq!(bed.api().check("other.example").unwrap_err().key, "azworkspace-prov-no-zone", "{id:?}");
        bed.sim.deny_key(true);
        assert_eq!(bed.api().check(ZONE).unwrap_err().key, "azworkspace-prov-key-denied", "{id:?}");
        assert_eq!(bed.api().records(ZONE).unwrap_err().key, "azworkspace-prov-key-denied", "{id:?}");
        assert_eq!(bed.write().unwrap_err().key, "azworkspace-prov-key-denied", "{id:?}");
        assert_eq!(bed.sim.writes(), 0, "{id:?}");
    }
}

#[test]
fn a_key_that_is_not_the_users_is_refused() {
    for id in ALL {
        let bed = bed(id);
        let wrong: Vec<(&str, &str)> = fields(id).iter().map(|(name, _)| (*name, if *name == "region" { "eu" } else { "zz_not_the_key_000000" })).collect();
        let key = SavedKey::new(id, &wrong).unwrap();
        let api = connect(id, &key, &bed.sim.site(), &bed.net, &bed.pace, Limits::default()).unwrap();
        assert_eq!(api.check(ZONE).unwrap_err().key, "azworkspace-prov-key-denied", "{id:?}");
    }
}

#[test]
fn a_name_that_is_not_a_domain_makes_no_call() {
    for id in ALL {
        let bed = bed(id);
        assert_eq!(bed.api().check("exa mple.org/../x").unwrap_err().key, "azworkspace-prov-name-refused", "{id:?}");
        assert!(bed.sim.requests().is_empty(), "{id:?}");
    }
}

#[test]
fn the_mail_records_are_written_once_and_a_second_write_changes_nothing() {
    for id in ALL {
        let bed = bed(id);
        let wanted = wanted();
        let first = bed.write().unwrap();
        assert_eq!(first.kind, WriterKind::Provider, "{id:?}");
        assert_eq!(first.written.created.len(), wanted.records.len(), "{id:?}");
        assert!(first.written.conflicts.is_empty() && first.written.kept.is_empty(), "{id:?}");
        assert_eq!(first.handoff, Handoff::Nothing, "{id:?}");
        let writes = bed.sim.writes();
        assert_eq!(writes, wanted.records.len(), "{id:?}: one write for each record");
        let second = bed.write().unwrap();
        assert!(second.written.created.is_empty(), "{id:?}");
        assert_eq!(second.written.kept.len(), wanted.records.len(), "{id:?}");
        assert_eq!(bed.sim.writes(), writes, "{id:?}: nothing was written twice");
        // what the app reads back is what it wrote
        let read = bed.api().records(ZONE).unwrap();
        let mx = read.iter().find(|r| r.kind == "MX").unwrap();
        assert_eq!((mx.name.as_str(), mx.content.as_str(), mx.priority), (ZONE, "mail.example.org", Some(10)), "{id:?}");
    }
}

#[test]
fn a_value_is_spelled_the_way_each_provider_wants_it() {
    for id in ALL {
        let bed = bed(id);
        bed.write().unwrap();
        let rows = bed.rows();
        let txt = rows.iter().filter(|r| r.kind == "TXT").collect::<Vec<_>>();
        let rsa = txt.iter().find(|r| r.name == "v1-rsa._domainkey").unwrap();
        match id {
            ProviderId::Gandi | ProviderId::Hetzner | ProviderId::Hostinger => {
                assert!(txt.iter().all(|r| r.value.starts_with('"') && r.value.ends_with('"')), "{id:?}: quoted");
                assert_eq!(rsa.value.matches("\" \"").count(), 1, "{id:?}: the long key is cut into two strings");
                let cname = rows.iter().find(|r| r.kind == "CNAME").unwrap();
                assert_eq!(cname.value, "mail.example.org.", "{id:?}: with the final dot");
                let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
                assert_eq!((mx.value.as_str(), mx.priority), ("10 mail.example.org.", None), "{id:?}");
                let srv = rows.iter().find(|r| r.kind == "SRV" && r.name == "_imaps._tcp").unwrap();
                assert_eq!(srv.value, "0 1 993 mail.example.org.", "{id:?}");
            }
            ProviderId::Ovh => {
                let short = txt.iter().find(|r| r.name == "@").unwrap();
                assert_eq!(short.value, "v=spf1 mx ~all", "{id:?}: sent as it is");
                assert_eq!(rsa.value.matches("\" \"").count(), 1, "{id:?}: the long key is cut into two quoted strings");
                let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
                assert_eq!((mx.value.as_str(), mx.priority), ("10 mail.example.org.", None), "{id:?}");
                let cname = rows.iter().find(|r| r.kind == "CNAME").unwrap();
                assert_eq!(cname.value, "mail.example.org.", "{id:?}");
                let srv = rows.iter().find(|r| r.kind == "SRV" && r.name == "_imaps._tcp").unwrap();
                assert_eq!(srv.value, "0 1 993 mail.example.org.", "{id:?}");
            }
            ProviderId::Ionos => {
                let short = txt.iter().find(|r| r.name == "@").unwrap();
                assert_eq!(short.value, "v=spf1 mx ~all", "{id:?}: sent as it is");
                assert_eq!(rsa.value.matches("\" \"").count(), 1, "{id:?}: the long key is cut into two quoted strings");
                let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
                assert_eq!((mx.value.as_str(), mx.priority), ("mail.example.org", Some(10)), "{id:?}");
            }
            ProviderId::Epik => {
                assert!(txt.iter().all(|r| !r.value.starts_with('"')), "{id:?}: plain text");
                assert_eq!(rsa.value.len(), "v=DKIM1; k=rsa; h=sha256; p=".len() + 448, "{id:?}: one string, as it is");
                let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
                assert_eq!((mx.value.as_str(), mx.priority), ("mail.example.org.", Some(10)), "{id:?}: the dot is the service's");
            }
            _ => {
                assert!(txt.iter().all(|r| !r.value.starts_with('"')), "{id:?}: plain text");
                assert_eq!(rsa.value.matches('"').count(), 0, "{id:?}");
                let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
                assert_eq!((mx.value.as_str(), mx.priority), ("mail.example.org", Some(10)), "{id:?}: the priority is apart");
                let cname = rows.iter().find(|r| r.kind == "CNAME").unwrap();
                assert_eq!(cname.value, "mail.example.org", "{id:?}");
            }
        }
        assert!(rows.iter().all(|r| r.ttl >= id.min_ttl()), "{id:?}");
    }
}

#[test]
fn porkbun_takes_the_apex_as_an_empty_name_and_the_keys_in_the_headers() {
    let bed = bed(ProviderId::Porkbun);
    bed.write().unwrap();
    let creates: Vec<Value> = bed.sim.requests().iter().filter(|r| r.path.contains("/dns/create/")).map(|r| serde_json::from_str(&r.body).unwrap()).collect();
    assert_eq!(creates.len(), 11);
    let mx = creates.iter().find(|b| b["type"] == "MX").unwrap();
    assert_eq!(mx["name"], "");
    assert_eq!(mx["content"], "mail.example.org");
    assert_eq!(mx["prio"], 10);
    let alias = creates.iter().find(|b| b["name"] == "autoconfig").unwrap();
    assert_eq!(alias["type"], "CNAME");
    assert!(creates.iter().all(|b| b.get("apikey").is_none() && b.get("secretapikey").is_none()), "the keys are in the headers, not in the body");
}

#[test]
fn godaddy_takes_a_service_record_as_service_protocol_and_name() {
    let bed = bed(ProviderId::GoDaddy);
    bed.write().unwrap();
    let bodies: Vec<Value> = bed.sim.requests().iter().filter(|r| r.method == Method::Post).map(|r| serde_json::from_str(&r.body).unwrap()).collect();
    let imaps = bodies.iter().find(|b| b["service"] == "_imaps").unwrap();
    assert_eq!((imaps["protocol"].as_str(), imaps["name"].as_str(), imaps["data"].as_str()), (Some("_tcp"), Some("@"), Some("mail.example.org")));
    assert_eq!((imaps["port"].as_u64(), imaps["weight"].as_u64(), imaps["priority"].as_u64()), (Some(993), Some(1), Some(0)));
    let rows = bed.rows();
    let srv = rows.iter().find(|r| r.kind == "SRV" && r.name == "_imaps._tcp").unwrap();
    assert_eq!(srv.value, "1 993 mail.example.org");
    // the name servers of GoDaddy are not ours and are left as they are
    assert_eq!(bed.sim.rows(ZONE).iter().filter(|r| r.kind == "NS").count(), 2);
}

#[test]
fn a_ttl_below_the_providers_least_is_raised_to_it() {
    for id in ALL {
        let bed = bed(id);
        let mut wanted = wanted();
        for record in &mut wanted.records {
            record.ttl = 30;
        }
        bed.write_with(&wanted, InTheWay::Leave).unwrap();
        let rows = bed.rows();
        assert_eq!(rows.len(), wanted.records.len(), "{id:?}");
        assert!(rows.iter().all(|r| r.ttl == id.min_ttl()), "{id:?}: {:?}", rows.iter().map(|r| r.ttl).collect::<Vec<_>>());
        // and a second write does not see a difference in the TTL
        assert_eq!(bed.write_with(&wanted, InTheWay::Leave).unwrap().written.kept.len(), wanted.records.len(), "{id:?}");
    }
}

#[test]
fn a_record_of_the_user_in_the_way_stays_unless_the_user_says_replace() {
    for id in ALL {
        let bed = bed(id);
        let (value, priority) = native_mx(id, "mx.old-host.example", 10);
        let mine = bed.sim.put_row(ZONE, "@", "MX", &value, 3600, priority);
        let first = bed.write().unwrap();
        // The mail stays where it is, and so do the lines that say who sends for the domain; the address of our server harms nobody.
        assert!(["MX example.org", "TXT example.org"].iter().all(|label| first.written.held.contains(&label.to_string())), "{id:?}: {:?}", first.written);
        assert!(first.written.created.contains(&"A mail.example.org".to_string()) && first.written.conflicts.is_empty(), "{id:?}: {:?}", first.written);
        let mx: Vec<Row> = bed.rows().into_iter().filter(|r| r.kind == "MX").collect();
        assert_eq!(mx.len(), 1, "{id:?}: the user's record is still the only MX");
        assert_eq!(mx[0].value, value, "{id:?}");
        // the user says replace: the record is taken away and ours put in
        let second = bed.write_with(&wanted(), InTheWay::ReplaceAndMoveMail).unwrap();
        assert_eq!(second.written.replaced.len(), 1, "{id:?}");
        let mx: Vec<Row> = bed.rows().into_iter().filter(|r| r.kind == "MX").collect();
        assert_eq!(mx.len(), 1, "{id:?}");
        assert!(mx[0].value.contains("mail.example.org"), "{id:?}");
        assert!(bed.sim.rows(ZONE).iter().all(|r| r.id != mine), "{id:?}");
    }
}

#[test]
fn another_text_record_of_the_apex_is_kept_next_to_ours() {
    for id in ALL {
        let bed = bed(id);
        let proof = native_txt(id, "google-site-verification=abc123");
        bed.sim.put_row(ZONE, "@", "TXT", &proof, 900, None);
        let report = bed.write().unwrap();
        assert!(report.written.conflicts.is_empty(), "{id:?}");
        let apex: Vec<Row> = bed.rows().into_iter().filter(|r| r.kind == "TXT" && r.name == "@").collect();
        assert_eq!(apex.len(), 2, "{id:?}");
        assert!(apex.iter().any(|r| r.value == proof), "{id:?}: the user's text is still there");
        assert!(apex.iter().any(|r| r.value.contains("v=spf1")), "{id:?}");
        // a provider that holds the texts as one set gives both one TTL, the TTL the set had
        if matches!(id, ProviderId::Gandi | ProviderId::Hetzner | ProviderId::Hostinger) {
            assert!(apex.iter().all(|r| r.ttl == apex[0].ttl && r.ttl == 900), "{id:?}");
        }
    }
}

#[test]
fn a_write_that_stops_halfway_goes_on_where_it_stopped() {
    for id in ALL {
        let bed = bed(id);
        bed.sim.fail_writes_after(4);
        let error = bed.write().unwrap_err();
        assert_eq!(error.key, "azworkspace-prov-partial", "{id:?}");
        assert_eq!((error.get("done"), error.get("total")), (Some("4"), Some("11")), "{id:?}");
        assert_eq!(bed.rows().len(), 4, "{id:?}");
        bed.sim.heal();
        let report = bed.write().unwrap();
        assert_eq!((report.written.kept.len(), report.written.created.len()), (4, 7), "{id:?}");
        assert_eq!(bed.rows().len(), 11, "{id:?}: no record twice");
    }
}

#[test]
fn a_failure_at_the_first_write_is_the_plain_error() {
    for id in ALL {
        let bed = bed(id);
        bed.sim.fail_writes_after(0);
        let error = bed.write().unwrap_err();
        assert_eq!(error.key, "azworkspace-prov-error", "{id:?}");
        assert_eq!(error.get("status"), Some("500"), "{id:?}");
        assert!(bed.rows().is_empty(), "{id:?}");
    }
}

#[test]
fn a_short_rate_limit_is_waited_for_and_a_long_one_is_told() {
    for id in ALL {
        let bed = bed(id);
        bed.sim.rate_limit_next(1, 3);
        assert!(bed.api().check(ZONE).is_ok(), "{id:?}");
        assert_eq!(bed.pace.slept(), 3, "{id:?}");
        bed.sim.rate_limit_next(5, 120);
        let error = bed.api().check(ZONE).unwrap_err();
        assert_eq!(error.key, "azworkspace-prov-rate-limited", "{id:?}");
        assert_eq!(error.get("seconds"), Some("120"), "{id:?}");
        assert_eq!(bed.pace.slept(), 3, "{id:?}: it did not wait for two minutes");
    }
}

#[test]
fn a_key_is_never_in_an_address_or_a_body_and_never_in_what_the_app_says() {
    for id in ALL {
        let bed = bed(id);
        bed.write().unwrap();
        bed.sim.leak_keys_in_errors();
        bed.sim.fail_writes_after(0);
        let mut wanted = wanted();
        wanted.records.truncate(1);
        wanted.records[0].value = "203.0.113.99".to_string();
        let error = bed.write_with(&wanted, InTheWay::ReplaceAndMoveMail).unwrap_err();
        let said = format!("{error:?}");
        for secret in bed.secrets() {
            assert!(!bed.sim.leaked(secret), "{id:?}: the key was sent in an address or a body");
            assert!(!said.contains(secret), "{id:?}: the key is in the words: {said}");
        }
        // the error did reach the app: the text was there, with the key blanked
        assert!(error.get("message").is_some_and(|m| m.contains("the service failed")), "{id:?}: {said}");
    }
}

#[test]
fn a_zone_of_hundreds_of_records_is_read_page_by_page() {
    for id in ALL {
        let bed = bed(id);
        for n in 0..230 {
            bed.sim.put_row(ZONE, &format!("host{n}"), "A", "198.51.100.5", 3600, None);
        }
        let read = bed.api().records(ZONE).unwrap();
        assert_eq!(read.iter().filter(|r| r.name.starts_with("host")).count(), 230, "{id:?}");
        let lists = bed.sim.requests().iter().filter(|r| r.method == Method::Get).count();
        if matches!(id, ProviderId::Gandi | ProviderId::Hetzner | ProviderId::GoDaddy) {
            assert!(lists >= 3, "{id:?}: {lists} pages");
        }
    }
}

#[test]
fn porkbun_says_once_that_the_name_servers_are_not_its_own() {
    let bed = bed(ProviderId::Porkbun);
    bed.sim.delegate_elsewhere();
    let report = bed.write().unwrap();
    assert_eq!(report.written.created.len(), 11);
    assert_eq!(report.notes.len(), 1);
    assert_eq!(report.notes[0].key, "azworkspace-prov-delegated");
    assert_eq!(report.notes[0].get("domain"), Some(ZONE));
}

#[test]
fn a_record_that_is_already_there_is_not_made_twice() {
    for id in [ProviderId::Porkbun, ProviderId::Gandi, ProviderId::Hetzner, ProviderId::Hostinger] {
        let bed = bed(id);
        let record = wanted().records.into_iter().find(|r| r.name == "@" && r.value.starts_with("v=spf1")).unwrap();
        let api = bed.api();
        api.add(ZONE, &record).unwrap();
        api.add(ZONE, &record).unwrap();
        assert_eq!(bed.rows().len(), 1, "{id:?}");
    }
}

#[test]
fn hetzner_waits_for_an_action_and_the_change_is_there_only_when_it_is_done() {
    let bed = bed(ProviderId::Hetzner);
    bed.sim.slow_actions(3);
    let report = bed.write().unwrap();
    assert_eq!(report.written.created.len(), 11);
    assert_eq!(bed.rows().len(), 11);
    assert_eq!(bed.pace.slept(), 33, "three polls, a second apart, for each of the 11 actions");
}

#[test]
fn hetzner_gives_up_on_an_action_that_never_ends() {
    let bed = bed(ProviderId::Hetzner);
    bed.sim.slow_actions(100);
    let error = bed.write().unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-error");
    assert_eq!(bed.pace.slept(), 30, "it asked 30 times and no more");
    assert!(bed.rows().is_empty());
}

#[test]
fn hetzner_reports_an_action_that_failed() {
    let bed = bed(ProviderId::Hetzner);
    bed.sim.failing_actions("the zone is locked");
    let error = bed.write().unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-error");
    assert!(bed.rows().is_empty());
}

#[test]
fn the_key_goes_through_the_key_store_and_works_from_there() {
    for id in ALL {
        let bed = bed(id);
        let keyring = MemoryKeyring::new();
        bed.key.save(&keyring).unwrap();
        let loaded = SavedKey::load(id, &keyring).unwrap().unwrap();
        assert_eq!(loaded, bed.key, "{id:?}");
        let api = connect(id, &loaded, &bed.sim.site(), &bed.net, &bed.pace, Limits::default()).unwrap();
        assert!(api.check(ZONE).is_ok(), "{id:?}");
        SavedKey::forget(id, &keyring).unwrap();
        assert!(SavedKey::load(id, &keyring).unwrap().is_none(), "{id:?}");
    }
}

#[test]
fn the_real_address_is_never_called_by_a_test() {
    for id in ALL {
        let bed = bed(id);
        let api = connect(id, &bed.key, &ProviderSite::Production, &bed.net, &bed.pace, Limits::default()).unwrap();
        let error: Words = api.check(ZONE).unwrap_err();
        assert_eq!(error.key, "azworkspace-prov-unreachable", "{id:?}: the net knows no such host");
        assert!(bed.net.seen().is_empty(), "{id:?}");
        assert!(bed.sim.requests().is_empty(), "{id:?}");
    }
}

#[test]
fn hostinger_asks_for_a_check_before_every_change_and_refuses_what_the_check_refuses() {
    let bed = bed(ProviderId::Hostinger);
    bed.write().unwrap();
    let calls: Vec<(Method, String)> = bed.sim.requests().into_iter().filter(|r| r.method != Method::Get).map(|r| (r.method, r.path)).collect();
    assert_eq!(calls.len(), 22);
    for pair in calls.chunks(2) {
        assert_eq!(pair[0].0, Method::Post);
        assert!(pair[0].1.ends_with("/validate"), "{pair:?}");
        assert_eq!(pair[1].0, Method::Put);
    }
    // a value the check refuses is not put in
    let mut bad = wanted().records.into_iter().find(|r| r.name == "mail").unwrap();
    bad.fqdn = "other.example.org".to_string();
    bad.name = "other".to_string();
    bad.value = "not an address".to_string();
    let writes = bed.sim.writes();
    let error = bed.api().add(ZONE, &bad).unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-error");
    assert!(error.get("message").is_some_and(|m| m.contains("IPv4")), "{error:?}");
    assert_eq!(bed.sim.writes(), writes);
}

#[test]
fn ionos_wants_the_whole_name_and_shows_a_text_in_quotes() {
    let bed = bed(ProviderId::Ionos);
    bed.write().unwrap();
    let posts: Vec<Value> = bed.sim.requests().iter().filter(|r| r.method == Method::Post).map(|r| serde_json::from_str(&r.body).unwrap()).collect();
    assert_eq!(posts.len(), 11);
    assert!(posts.iter().all(|b| b.as_array().is_some_and(|a| a.len() == 1)), "a list of one record each");
    let mx = &posts.iter().find(|b| b[0]["type"] == "MX").unwrap()[0];
    assert_eq!((mx["name"].as_str(), mx["content"].as_str(), mx["prio"].as_u64()), (Some(ZONE), Some("mail.example.org"), Some(10)));
    let alias = &posts.iter().find(|b| b[0]["type"] == "CNAME").unwrap()[0];
    assert_eq!(alias["name"], "autoconfig.example.org");
    // the zone is looked up once for the whole write
    let lists = bed.sim.requests().iter().filter(|r| r.method == Method::Get && r.path.ends_with("/zones")).count();
    assert_eq!(lists, 1);
    // the service answers a text in quotes; the app reads it as the text
    let read = bed.api().records(ZONE).unwrap();
    let spf = read.iter().find(|r| r.kind == "TXT" && r.name == ZONE).unwrap();
    assert_eq!(spf.content, "v=spf1 mx ~all");
}

#[test]
fn epik_never_replaces_the_whole_zone_and_never_puts_the_key_in_an_address() {
    let bed = bed(ProviderId::Epik);
    let blog = bed.sim.put_row(ZONE, "blog", "A", "198.51.100.4", 3600, None);
    bed.write().unwrap();
    assert!(bed.sim.rows(ZONE).iter().any(|r| r.id == blog), "the record of the user is still there");
    let calls = bed.sim.requests();
    assert!(calls.iter().all(|r| r.method != Method::Put), "no call that replaces the zone");
    assert!(calls.iter().all(|r| !r.query.to_ascii_uppercase().contains("SIGNATURE")), "no key in the address");
    let read = bed.api().records(ZONE).unwrap();
    let mx = read.iter().find(|r| r.kind == "MX").unwrap();
    assert_eq!((mx.content.as_str(), mx.priority), ("mail.example.org", Some(10)), "the dot the service added is read away");
}

#[test]
fn epik_says_so_when_the_registry_refuses_inside_a_good_answer() {
    let bed = bed(ProviderId::Epik);
    bed.sim.registry_error("the domain is locked by the registry");
    let error = bed.api().check(ZONE).unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-error");
    assert!(error.get("message").is_some_and(|m| m.contains("locked by the registry")), "{error:?}");
}

#[test]
fn epik_delete_that_fails_is_an_error_though_its_answer_is_no_json() {
    let bed = bed(ProviderId::Epik);
    let record = ProviderRecord { id: "nope".to_string(), kind: "A".to_string(), name: "x.example.org".to_string(), content: "198.51.100.1".to_string(), ttl: 3600, priority: None };
    let error = bed.api().remove(ZONE, &record).unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-error");
    assert_eq!(error.get("message"), Some("Error API"));
}

#[test]
fn ovh_signs_with_the_servers_clock_asks_it_once_and_refreshes_once() {
    let bed = bed(ProviderId::Ovh);
    // the local clock of the test is 1000; the server's is far from it, and every call was signed with the server's
    bed.write().unwrap();
    let times = bed.sim.requests().iter().filter(|r| r.path.ends_with("/auth/time")).count();
    assert_eq!(times, 1, "the clock is asked once");
    assert_eq!(bed.sim.refreshes(), 1, "one refresh for the whole write");
    assert!(!bed.sim.has_unserved_changes());
    // a second write has nothing to change and so nothing to refresh
    bed.write().unwrap();
    assert_eq!(bed.sim.refreshes(), 1);
}

#[test]
fn ovh_refreshes_what_was_changed_even_when_a_later_change_failed() {
    let bed = bed(ProviderId::Ovh);
    bed.sim.fail_writes_after(3);
    let error = bed.write().unwrap_err();
    assert_eq!(error.key, "azworkspace-prov-partial");
    assert_eq!(bed.sim.refreshes(), 1);
    assert!(!bed.sim.has_unserved_changes());
}

#[test]
fn ovh_refuses_a_wrong_secret_by_its_signature_and_a_region_that_is_no_region() {
    let bed = bed(ProviderId::Ovh);
    let wrong = SavedKey::new(ProviderId::Ovh, &[("app_key", "ak_3f9a1c07d2b8"), ("app_secret", "as_not_the_secret_00"), ("consumer_key", "ck_a8d5f2e093b7c614"), ("region", "eu")]).unwrap();
    let api = connect(ProviderId::Ovh, &wrong, &bed.sim.site(), &bed.net, &bed.pace, Limits::default()).unwrap();
    assert_eq!(api.check(ZONE).unwrap_err().key, "azworkspace-prov-key-denied");
    let odd = SavedKey::new(ProviderId::Ovh, &[("app_key", "a"), ("app_secret", "b"), ("consumer_key", "c"), ("region", "evil.example")]);
    assert_eq!(odd.unwrap_err().key, "azworkspace-prov-key-invalid");
}

#[test]
fn ovh_reads_a_zone_one_record_at_a_time_and_refuses_one_that_is_too_big() {
    let bed = bed(ProviderId::Ovh);
    for n in 0..501 {
        bed.sim.put_row(ZONE, &format!("h{n}"), "A", "198.51.100.5", 3600, None);
    }
    assert_eq!(bed.api().records(ZONE).unwrap_err().key, "azworkspace-prov-too-many");
}
