//! The awkward cases of DNS that decide whether a signup works, run against the simulators:
//!
//! - a DKIM value longer than 255 bytes (strings of at most 255 bytes, and a provider that cuts it
//!   short);
//! - a provider that adds the domain to the name field by itself (`mail.example.org.example.org`),
//!   and a host typed without its final dot;
//! - a TXT value with and without quote marks;
//! - an alias (CNAME) at a name, at the apex too;
//! - trailing dots;
//! - Cloudflare's proxy (the orange cloud);
//! - the order of the fields of a service record;
//! - the smallest TTL of each provider.
//!
//! Two ways are tested. The API way writes through each provider's simulator. The checklist way
//! (the Advanced page: copy buttons, the zone-file text, "Check now") reads the zone's own name
//! server with the app's DNS client. Nothing leaves the machine.

use super::*;

use azworkspace_core::{
    advanced::{advanced, bind_zone, AdvancedRequest, AdvancedView, Dot, SrvFields},
    cloudflare::{Cloudflare, Endpoints, InTheWay},
    dns::{Kind, MicroDns},
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailSpec, Role},
    dns_writer::{CloudflareWriter, DnsWriter, Wanted, WriteReport},
    limits::Limits,
    providers::{connect, ProviderApi, ProviderWriter, SavedKey},
    stalwart_plan::Secret,
    timing::CountingPace,
    words::Outcome,
    zone_net::{CheckSource, MicroNet},
};

use crate::{
    cloudflare_sim::CloudflareSim,
    dns_server::{DnsServer, Rdata, Zone},
};

const ZONE: &str = "example.org";
const ALL: [ProviderId; 8] = [ProviderId::Porkbun, ProviderId::Gandi, ProviderId::Hetzner, ProviderId::GoDaddy, ProviderId::Epik, ProviderId::Hostinger, ProviderId::Ionos, ProviderId::Ovh];

/// A 2048-bit RSA key as base64 is about 392 characters: the TXT value is longer than 255 bytes.
fn long_key() -> String {
    format!("MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA{}IDAQAB", "x7Qe3Lm9".repeat(43))
}

fn spec() -> MailSpec {
    MailSpec {
        domain: ZONE.to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: long_key() },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn wanted() -> Wanted {
    Wanted::mail(&spec())
}

fn record_of(role: Role) -> Expected {
    wanted().records.into_iter().find(|r| r.role == role).unwrap()
}

// ---- the checklist way: the zone's own name server --------------------------------------------

/// A name server with a zone of its own, and the app's DNS client pointed at it.
struct Dns {
    zone: Zone,
    server: DnsServer,
    net: MicroNet,
}

fn dns() -> Dns {
    let zone = Zone::new(&[ZONE]);
    let server = DnsServer::start(zone.clone()).unwrap();
    let resolver = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
    Dns { zone, server, net: MicroNet { resolver, port: None } }
}

/// One record of the app's list as the zone holds it.
fn put(zone: &Zone, name: &str, record: &Expected) {
    let data = match record.kind {
        Kind::A => Rdata::A(record.value.parse().unwrap()),
        Kind::Aaaa => Rdata::Aaaa(record.value.parse().unwrap()),
        Kind::Txt => Rdata::txt(&record.value),
        Kind::Cname => Rdata::Cname(record.value.clone()),
        Kind::Mx => {
            let (priority, host) = record.value.split_once(' ').unwrap();
            Rdata::Mx(priority.parse().unwrap(), host.to_string())
        }
        Kind::Srv => {
            let fields: Vec<&str> = record.value.split_whitespace().collect();
            Rdata::Srv(fields[0].parse().unwrap(), fields[1].parse().unwrap(), fields[2].parse().unwrap(), fields[3].to_string())
        }
        _ => return,
    };
    zone.add(name, data);
}

impl Dns {
    fn fill(&self, records: &[Expected]) {
        for record in records {
            put(&self.zone, &record.fqdn, record);
        }
    }

    fn view(&self, records: Vec<Expected>) -> AdvancedView {
        advanced(&self.net, &AdvancedRequest { zone: ZONE.to_string(), records, source: CheckSource::Named(vec![self.server.address()]), ptr: None }, 0)
    }
}

fn row<'a>(view: &'a AdvancedView, role: Role, kind: &str) -> &'a azworkspace_core::advanced::AdvancedRow {
    view.rows.iter().find(|r| r.role == Some(role) && r.type_label == kind).unwrap_or_else(|| panic!("no row {role:?} {kind}"))
}

#[test]
fn a_dkim_key_over_255_bytes_is_cut_in_the_zone_text_and_offered_in_pieces_and_whole() {
    let records = mail_records(&spec());
    let dkim = records.iter().find(|r| r.role == Role::Dkim && r.value.len() > 255).unwrap();
    assert!(dkim.value.len() > 255, "the case is a value that does not fit one string");
    let dns = dns();
    let view = dns.view(records.clone());
    let long = view.rows.iter().find(|r| r.role == Some(Role::Dkim) && r.value.len() > 255).unwrap();
    // the Copy button copies the whole text; the pieces are for a form that does not cut it
    assert_eq!(long.copy_value, dkim.value);
    let pieces = long.copy_pieces.as_deref().unwrap();
    let strings: Vec<&str> = pieces.split("\" \"").map(|p| p.trim_matches('"')).collect();
    assert!(strings.len() >= 2 && strings.iter().all(|s| s.len() <= 255), "{} strings", strings.len());
    assert_eq!(strings.concat(), dkim.value, "the pieces say the same text");
    let short = view.rows.iter().find(|r| r.role == Some(Role::Dkim) && r.value.len() <= 255).unwrap();
    assert_eq!(short.copy_pieces, None, "a short value needs no pieces");
    // the zone-file text has the same strings on one line
    let line = bind_zone(ZONE, &records).lines().find(|l| l.starts_with("v1-rsa._domainkey")).unwrap().to_string();
    assert!(line.contains("\" \""), "{line}");
    assert_eq!(line.matches('"').count() % 2, 0);
}

#[test]
fn a_dkim_key_is_found_in_the_shapes_a_provider_stores_it_and_not_when_it_was_cut_short() {
    let records = mail_records(&spec());
    let dkim = records.iter().find(|r| r.role == Role::Dkim && r.value.len() > 255).unwrap().clone();
    let name = dkim.fqdn.clone();
    let dns = dns();
    dns.fill(&records);
    let state = |dns: &Dns| row(&dns.view(records.clone()), Role::Dkim, "TXT").clone_state();
    assert_eq!(state(&dns), (Dot::Green, "azworkspace-adv-state-found".to_string()), "two strings, as the zone file has them");

    // a provider that kept the cut and put a space between the strings: white space is no part of the key
    dns.zone.remove(&name, 16);
    let (head, tail) = dkim.value.split_at(255);
    dns.zone.add(&name, Rdata::Txt(vec![head.to_string(), format!(" {tail}")]));
    assert_eq!(state(&dns).0, Dot::Green);

    // a provider that kept only the first 255 bytes: the key is wrong, and the page says what is there
    dns.zone.remove(&name, 16);
    dns.zone.add(&name, Rdata::txt(head));
    let (dot, key) = state(&dns);
    assert_eq!(dot, Dot::Yellow, "a DKIM line only warns");
    assert!(matches!(key.as_str(), "azworkspace-adv-state-wrong" | "azworkspace-adv-state-needs-change"), "{key}");
}

trait StateOf {
    fn clone_state(&self) -> (Dot, String);
}

impl StateOf for azworkspace_core::advanced::AdvancedRow {
    fn clone_state(&self) -> (Dot, String) {
        (self.dot, self.state.key.clone())
    }
}

#[test]
fn a_provider_that_added_the_domain_to_every_name_is_named_in_a_hint_on_every_row() {
    let records = mail_records(&spec());
    let dns = dns();
    for record in &records {
        // what the provider stores when the user typed the whole name into the name field
        put(&dns.zone, &format!("{}.{ZONE}", record.fqdn), record);
    }
    let view = dns.view(records.clone());
    assert!(!view.ready);
    let mail = row(&view, Role::Address, "A");
    assert_eq!(mail.state.key, "azworkspace-adv-state-missing");
    let hint = mail.hint.as_ref().unwrap();
    assert_eq!((hint.key.as_str(), hint.get("found"), hint.get("name")), ("azworkspace-adv-hint-doubled-name", Some("mail.example.org.example.org"), Some("mail")));
    let apex = row(&view, Role::MailExchanger, "MX").hint.as_ref().unwrap();
    assert_eq!((apex.get("found"), apex.get("name")), (Some("example.org.example.org"), Some("@")));
    for r in &view.rows {
        assert_eq!(r.hint.as_ref().map(|h| h.key.as_str()), Some("azworkspace-adv-hint-doubled-name"), "{:?} {}", r.role, r.type_label);
    }
}

#[test]
fn a_zone_with_the_right_names_has_no_hint_and_a_missing_line_with_nothing_near_it_has_none_either() {
    let records = mail_records(&spec());
    let dns = dns();
    dns.fill(&records);
    assert!(dns.view(records.clone()).rows.iter().all(|r| r.hint.is_none() && r.dot == Dot::Green));
    let empty = self::dns().view(records);
    assert!(empty.rows.iter().all(|r| r.hint.is_none() && r.dot == Dot::Red || r.dot == Dot::Yellow), "missing, and no reason to name");
    assert!(empty.rows.iter().all(|r| r.hint.is_none()));
}

#[test]
fn a_host_typed_without_its_final_dot_is_named_because_the_zone_added_its_own_name() {
    let records = mail_records(&spec());
    let dns = dns();
    dns.fill(&records);
    // the MX host and the alias target as a zone file reads them when the dot is missing
    dns.zone.remove(ZONE, 15);
    dns.zone.add(ZONE, Rdata::Mx(10, "mail.example.org.example.org".to_string()));
    dns.zone.remove("autoconfig.example.org", 5);
    dns.zone.add("autoconfig.example.org", Rdata::Cname("mail.example.org.example.org".to_string()));
    let view = dns.view(records);
    for (role, kind) in [(Role::MailExchanger, "MX"), (Role::Alias, "CNAME")] {
        let r = row(&view, role, kind);
        // an MX line that is there with another host is "in the way": the row shows the old and the new line
        assert!(matches!(r.state.key.as_str(), "azworkspace-adv-state-wrong" | "azworkspace-adv-state-needs-change"), "{kind}: {}", r.state.key);
        let hint = r.hint.as_ref().unwrap_or_else(|| panic!("no hint for {kind}"));
        assert_eq!((hint.key.as_str(), hint.get("host")), ("azworkspace-adv-hint-missing-dot", Some("mail.example.org.")), "{kind}");
    }
}

#[test]
fn quote_marks_typed_into_a_form_that_adds_its_own_are_named_and_a_quoted_zone_file_text_is_right() {
    let records = mail_records(&spec());
    let spf = record_of(Role::Spf);
    // a form that stores what was typed: the quote marks are part of the text
    let dns = dns();
    dns.fill(&records);
    dns.zone.remove(ZONE, 16);
    dns.zone.add(ZONE, Rdata::txt(&format!("\"{}\"", spf.value)));
    let view = dns.view(records.clone());
    let r = row(&view, Role::Spf, "TXT");
    assert_eq!(r.state.key, "azworkspace-adv-state-missing");
    assert_eq!(r.hint.as_ref().map(|h| h.key.as_str()), Some("azworkspace-adv-hint-quotes"));
    // the same, for the key: the value of the DKIM line carries the quote marks
    let dkim = records.iter().find(|r| r.role == Role::Dkim && r.value.len() > 255).unwrap();
    dns.zone.remove(&dkim.fqdn, 16);
    dns.zone.add(&dkim.fqdn, Rdata::txt(&format!("\"{}\"", dkim.value)));
    let view = dns.view(records.clone());
    let long = view.rows.iter().find(|r| r.role == Some(Role::Dkim) && r.value.len() > 255).unwrap();
    assert_eq!(long.hint.as_ref().map(|h| h.key.as_str()), Some("azworkspace-adv-hint-quotes"));
    // what the zone-file text has is quoted: it is the zone file's own spelling, and it is right there
    let text = bind_zone(ZONE, &records);
    assert!(text.contains(&format!("\"{}\"", spf.value)), "{text}");
    // the Copy button copies the text without quote marks: a form adds its own
    assert_eq!(row(&view, Role::Spf, "TXT").copy_value, spf.value);
}

#[test]
fn an_alias_at_the_mail_host_or_at_the_apex_is_named() {
    let records = mail_records(&spec());
    let dns = dns();
    dns.fill(&records);
    // the user's alias at the mail host, pointing at a name that has no address
    dns.zone.remove("mail.example.org", 1);
    dns.zone.add("mail.example.org", Rdata::Cname("web.example.org".to_string()));
    let view = dns.view(records.clone());
    let mail = row(&view, Role::Address, "A");
    assert_eq!(mail.state.key, "azworkspace-adv-state-missing");
    let hint = mail.hint.as_ref().unwrap();
    assert_eq!((hint.key.as_str(), hint.get("name"), hint.get("target")), ("azworkspace-adv-hint-alias-in-the-way", Some("mail.example.org"), Some("web.example.org")));
    // an alias that a server shows at the apex (a flattened one is not shown, see the matrix)
    dns.zone.remove(ZONE, 15);
    dns.zone.add(ZONE, Rdata::Cname("site.example.org".to_string()));
    let view = dns.view(records);
    let mx = row(&view, Role::MailExchanger, "MX");
    assert_eq!(mx.hint.as_ref().map(|h| h.key.as_str()), Some("azworkspace-adv-hint-alias-in-the-way"), "{:?}", mx.state);
}

#[test]
fn the_four_fields_of_a_service_line_are_in_the_order_of_the_zone_file_and_a_line_with_swapped_fields_is_wrong() {
    let records = mail_records(&spec());
    let dns = dns();
    dns.fill(&records);
    let view = dns.view(records.clone());
    let srv = view.rows.iter().find(|r| r.type_label == "SRV" && r.fqdn.starts_with("_imaps._tcp")).unwrap();
    assert_eq!(srv.srv, Some(SrvFields { priority: 0, weight: 1, port: 993, target: "mail.example.org".to_string() }));
    assert_eq!((srv.priority, srv.copy_value.as_str()), (Some(0), "1 993 mail.example.org"), "the priority has a box of its own");
    assert_eq!(srv.dot, Dot::Green, "the line the app wrote is read back and is ours");
    let line = bind_zone(ZONE, &records).lines().find(|l| l.starts_with("_imaps._tcp")).unwrap().to_string();
    assert!(line.ends_with("IN SRV 0 1 993 mail.example.org."), "{line}");
    // microdns 0.2.1 reads the data of a service line: a line with its fields in the wrong order
    // (the port where the priority belongs) is not ours. It is in the way, and the row lists it
    dns.zone.remove("_imaps._tcp.example.org", 33);
    dns.zone.add("_imaps._tcp.example.org", Rdata::Srv(993, 1, 0, "mail.example.org".to_string()));
    let swapped = dns.view(records);
    let row = swapped.rows.iter().find(|r| r.type_label == "SRV" && r.fqdn.starts_with("_imaps._tcp")).unwrap();
    assert_eq!(row.dot, Dot::Yellow);
    assert_eq!(row.state.key, "azworkspace-adv-state-needs-change");
    assert_eq!(row.old_lines, vec!["993 1 0 mail.example.org".to_string()]);
}

#[test]
fn the_zone_file_text_has_the_dots_a_zone_file_needs_and_the_copy_buttons_have_none() {
    let records = mail_records(&spec());
    let text = bind_zone(ZONE, &records);
    assert!(text.starts_with("$ORIGIN example.org.\n"));
    assert!(text.contains(" IN MX 10 mail.example.org.\n"), "{text}");
    assert!(text.contains("autoconfig 3600 IN CNAME mail.example.org.\n"), "{text}");
    assert!(text.lines().any(|l| l.starts_with("@ 3600 IN MX")), "names are relative to the origin and have no dot");
    let dns = dns();
    let view = dns.view(records);
    assert_eq!(row(&view, Role::MailExchanger, "MX").copy_value, "mail.example.org");
    assert_eq!(row(&view, Role::Alias, "CNAME").copy_value, "mail.example.org");
}

// ---- Cloudflare's proxy -------------------------------------------------------------------------

const TOKEN: &str = "sim-token-0123456789abcdef";

struct Cf {
    net: VirtualNet,
    sim: CloudflareSim,
    zone_id: String,
    dns: Dns,
}

fn cloudflare() -> Cf {
    let net = VirtualNet::new();
    let sim = CloudflareSim::new();
    sim.add_token(TOKEN);
    let zone_id = sim.add_zone(ZONE, "active");
    let dns = dns();
    sim.mirror_into(dns.zone.clone(), 0);
    net.add("api.cloudflare.com", Arc::new(sim.clone()));
    Cf { net, sim, zone_id, dns }
}

#[test]
fn a_mail_host_behind_the_orange_cloud_is_named_kept_when_the_user_says_nothing_and_set_to_dns_only_when_asked() {
    let cf = cloudflare();
    let id = cf.sim.put_proxied_record(&cf.zone_id, "A", "mail.example.org", "203.0.113.7");
    assert!(cf.sim.is_proxied(&cf.zone_id, &id));
    let records = wanted().records;
    // the checklist: the name servers answer with an address of Cloudflare
    let view = cf.dns.view(records.clone());
    let mail = row(&view, Role::Address, "A");
    assert_eq!(mail.dot, Dot::Red);
    assert_eq!(mail.old_lines, vec!["104.21.7.7".to_string()], "what the name servers say");
    assert_eq!(mail.hint.as_ref().map(|h| h.key.as_str()), Some("azworkspace-adv-hint-proxied"));

    // the API: the record has the right address, and it is still in the way (not a match)
    let client = Cloudflare::new(&cf.net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
    let report = CloudflareWriter { client: &client, in_the_way: InTheWay::Leave }.write(&wanted()).unwrap();
    assert!(report.written.conflicts.contains(&"A mail.example.org".to_string()), "{:?}", report.written);
    assert!(cf.sim.is_proxied(&cf.zone_id, &id), "the user's record was left alone");

    // the user says replace: the record becomes a grey one and the name servers answer with the server
    let report = CloudflareWriter { client: &client, in_the_way: InTheWay::ReplaceAndMoveMail }.write(&wanted()).unwrap();
    assert!(report.written.replaced.contains(&"A mail.example.org".to_string()), "{:?}", report.written);
    assert!(!cf.sim.is_proxied(&cf.zone_id, &id));
    let after = cf.dns.view(records);
    let mail = row(&after, Role::Address, "A");
    assert_eq!((mail.dot, mail.hint.is_none()), (Dot::Green, true));
}

#[test]
fn a_page_behind_the_orange_cloud_is_left_alone_and_the_write_adds_only_the_second_server() {
    let cf = cloudflare();
    let id = cf.sim.put_proxied_record(&cf.zone_id, "A", "docs.example.org", "203.0.113.9");
    let client = Cloudflare::new(&cf.net, Secret::new(TOKEN), Endpoints::production(), Limits::default());
    let page = Wanted::page(ZONE, "docs.example.org", &["203.0.113.9".to_string(), "203.0.113.10".to_string()]);
    let report = CloudflareWriter { client: &client, in_the_way: InTheWay::Leave }.write(&page).unwrap();
    assert_eq!((report.written.kept.len(), report.written.created.len(), report.written.conflicts.len()), (1, 1, 0), "{:?}", report.written);
    assert!(cf.sim.is_proxied(&cf.zone_id, &id));
}

// ---- the API way, at every provider ------------------------------------------------------------

fn fields(id: ProviderId) -> Vec<(&'static str, &'static str)> {
    match id {
        ProviderId::Porkbun => vec![("api_key", "pk1_7c1d0e5a9b3f4a62"), ("secret_key", "sk1_41b8f0d2c6e9a375")],
        ProviderId::Epik => vec![("api_key", "e1p2-k3a4-b5c6-d7e8")],
        ProviderId::Ionos => vec![("api_key", "ab12cd34.9f8e7d6c5b4a39281706")],
        ProviderId::Ovh => vec![("app_key", "ak_3f9a1c07d2b8"), ("app_secret", "as_71c0e49b5d3a8f26"), ("consumer_key", "ck_a8d5f2e093b7c614"), ("region", "eu")],
        _ => vec![("token", "tok_5e0a7b13c9d84f2e61a0")],
    }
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

    /// The name of the zone itself as the simulators hold it: relative to the zone, `@`.
    fn apex(&self) -> &'static str {
        "@"
    }

    fn rows(&self) -> Vec<Row> {
        self.sim.rows(ZONE).into_iter().filter(|r| !matches!(r.kind.as_str(), "NS" | "SOA")).collect()
    }
}

#[test]
fn no_provider_ever_gets_the_domain_in_the_name_field_twice() {
    for id in ALL {
        let bed = bed(id);
        bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        let rows = bed.rows();
        assert!(rows.len() >= 11, "{id:?}: {}", rows.len());
        for r in &rows {
            assert!(!r.name.contains("example.org.example.org"), "{id:?}: {}", r.name);
            // the name is relative to the zone: the zone is not in it (IONOS takes the whole name and keeps it relative)
            assert!(!r.name.ends_with(ZONE), "{id:?}: {}", r.name);
        }
    }
}

#[test]
fn a_second_write_changes_nothing_whatever_the_spelling_of_a_text_a_host_or_a_service_line() {
    for id in ALL {
        let bed = bed(id);
        let first = bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        assert!(first.written.created.len() >= 11, "{id:?}");
        let again = bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        assert!(again.written.created.is_empty() && again.written.replaced.is_empty() && again.written.conflicts.is_empty(), "{id:?}: {:?}", again.written);
        assert_eq!(again.written.kept.len(), first.written.created.len(), "{id:?}");
    }
}

#[test]
fn a_text_the_user_made_with_or_without_quote_marks_is_the_same_text() {
    let spf = record_of(Role::Spf);
    for id in ALL {
        for typed in [spf.value.clone(), format!("\"{}\"", spf.value)] {
            let bed = bed(id);
            bed.sim.put_row(ZONE, bed.apex(), "TXT", &typed, 3600, None);
            let report = bed.write_with(&wanted(), InTheWay::Leave).unwrap();
            assert!(report.written.kept.contains(&"TXT example.org".to_string()), "{id:?} {typed}: {:?}", report.written);
            assert!(!report.written.created.contains(&"TXT example.org".to_string()), "{id:?} {typed}");
            assert!(report.written.conflicts.is_empty(), "{id:?} {typed}: {:?}", report.written.conflicts);
        }
    }
}

#[test]
fn a_service_line_keeps_priority_weight_port_and_host_in_their_places_at_every_provider() {
    for id in ALL {
        let bed = bed(id);
        bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        let read = bed.api().records(ZONE).unwrap();
        for (service, port) in [("_imaps._tcp", 993), ("_submissions._tcp", 465)] {
            let name = format!("{service}.{ZONE}");
            let srv = read.iter().find(|r| r.kind == "SRV" && r.name == name).unwrap_or_else(|| panic!("{id:?}: no {name}"));
            assert_eq!(srv.priority, Some(0), "{id:?} {name}");
            assert_eq!(srv.content, format!("1 {port} mail.example.org"), "{id:?} {name}");
        }
    }
}

#[test]
fn an_alias_at_the_apex_is_left_alone_and_the_lines_of_the_apex_are_made_beside_it() {
    for id in ALL {
        let bed = bed(id);
        // the user's website: a flattened alias at Cloudflare, an ALIAS record elsewhere; in the list it is a CNAME
        bed.sim.put_row(ZONE, bed.apex(), "CNAME", "site.example.net.", 3600, None);
        let report = bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        assert!(report.written.conflicts.is_empty(), "{id:?}: {:?}", report.written);
        assert!(bed.rows().iter().any(|r| r.kind == "MX"), "{id:?}: the MX line was made");
        assert!(bed.rows().iter().any(|r| r.kind == "CNAME" && r.name == bed.apex()), "{id:?}: the alias of the user is still there");
    }
}

#[test]
fn a_page_at_the_apex_is_made_of_address_lines_never_of_an_alias() {
    let ips = ["203.0.113.9".to_string(), "2001:db8::9".to_string()];
    for id in ALL {
        let bed = bed(id);
        bed.write_with(&Wanted::page(ZONE, ZONE, &ips), InTheWay::Leave).unwrap();
        let kinds: Vec<String> = bed.rows().into_iter().map(|r| r.kind).collect();
        assert!(kinds.contains(&"A".to_string()) && kinds.contains(&"AAAA".to_string()), "{id:?}: {kinds:?}");
        assert!(!kinds.contains(&"CNAME".to_string()), "{id:?}: an apex cannot hold one");
    }
}

#[test]
fn an_alias_at_the_mail_host_stops_the_address_line_and_is_replaced_only_when_the_user_says_so() {
    for id in ALL {
        let bed = bed(id);
        let host = "mail";
        bed.sim.put_row(ZONE, host, "CNAME", "web.example.org.", 3600, None);
        let report = bed.write_with(&wanted(), InTheWay::Leave).unwrap();
        assert!(report.written.conflicts.iter().any(|c| c == "A mail.example.org"), "{id:?}: {:?}", report.written);
        assert!(bed.rows().iter().all(|r| r.kind != "A"), "{id:?}: no address was made beside the alias");
        assert!(bed.rows().iter().any(|r| r.kind == "CNAME" && r.name == host), "{id:?}: the alias is still there");
        // the user says replace
        let report = bed.write_with(&wanted(), InTheWay::ReplaceAndMoveMail).unwrap();
        assert!(report.written.replaced.iter().any(|c| c == "A mail.example.org"), "{id:?}: {:?}", report.written);
        assert!(bed.rows().iter().any(|r| r.kind == "A" && r.name == host), "{id:?}");
        assert!(bed.rows().iter().all(|r| !(r.kind == "CNAME" && r.name == host)), "{id:?}: the alias is gone");
    }
}

#[test]
fn a_provider_refuses_a_line_beside_an_alias_and_the_writer_does_not_ask_it_to() {
    for id in ALL {
        let bed = bed(id);
        let host = "mail";
        bed.sim.put_row(ZONE, host, "CNAME", "web.example.org.", 3600, None);
        let address = record_of(Role::Address);
        // a client that did not look first
        let refused = match bed.api().add(ZONE, &address) {
            Err(words) => words,
            Ok(()) => panic!("{id:?} took an address line beside an alias"),
        };
        assert!(refused.key.starts_with("azworkspace-prov-"), "{id:?}: {}", refused.key);
        assert!(bed.rows().iter().all(|r| r.kind != "A"), "{id:?}");
        // the writer looks first and makes no call for it
        let before = bed.sim.writes();
        bed.write_with(&Wanted { zone: ZONE.to_string(), records: vec![address], template: None }, InTheWay::Leave).unwrap();
        assert_eq!(bed.sim.writes(), before, "{id:?}: the writer made no write");
    }
}

#[test]
fn a_line_is_never_written_with_a_time_to_live_below_the_provider_minimum() {
    let page = Wanted::page(ZONE, "docs.example.org", &["203.0.113.9".to_string()]);
    assert!(page.records.iter().all(|r| r.ttl < 600), "the case: a short TTL that GoDaddy and Porkbun refuse");
    for id in ALL {
        let bed = bed(id);
        bed.write_with(&page, InTheWay::Leave).unwrap();
        let docs: Vec<Row> = bed.rows().into_iter().filter(|r| r.kind == "A").collect();
        assert_eq!(docs.len(), 1, "{id:?}");
        assert!(docs[0].ttl >= id.min_ttl(), "{id:?}: {} < {}", docs[0].ttl, id.min_ttl());
    }
}
