use super::*;

use std::{collections::VecDeque, sync::Mutex};

use azul_storage::keyring::MemoryKeyring;

use crate::{
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec, Role},
    timing::CountingPace,
};

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "v1-rsa".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() },
            DkimKey { selector: "v1-ed".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn wanted() -> Wanted {
    Wanted::mail(&spec())
}

const SECRET: &str = "pk1_abcdef0123456789abcdef";

/// Answers from a queue and keeps what was asked.
struct Scripted {
    calls: Mutex<Vec<HttpCall>>,
    replies: Mutex<VecDeque<HttpReply>>,
}

impl Scripted {
    fn new(replies: Vec<HttpReply>) -> Scripted {
        Scripted { calls: Mutex::new(Vec::new()), replies: Mutex::new(replies.into()) }
    }

    fn urls(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().map(|c| c.url.clone()).collect()
    }
}

impl Transport for Scripted {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        self.replies.lock().unwrap().pop_front().ok_or_else(|| "nothing to answer".to_string())
    }
}

fn reply(status: u16, body: &str) -> HttpReply {
    HttpReply { status, headers: Vec::new(), body: body.as_bytes().to_vec() }
}

fn link<'a>(site: &Site, transport: &'a Scripted, pace: &'a CountingPace) -> Link<'a> {
    let secret = Secret::new(SECRET);
    Link::new(ProviderId::Porkbun, site, transport, pace, Limits::default(), &[&secret])
}

static RULES: Rules = Rules { message: common_message, denied: |_| false };

#[test]
fn a_name_is_cut_before_the_zone_and_put_back() {
    assert_eq!(relative_name("mail.example.org", "example.org"), "mail");
    assert_eq!(relative_name("Example.org.", "example.org"), "@");
    assert_eq!(relative_name("sel1._domainkey.example.org", "example.org"), "sel1._domainkey");
    assert_eq!(relative_name("example.net", "example.org"), "example.net");
    assert_eq!(whole_name("@", "example.org"), "example.org");
    assert_eq!(whole_name("mail", "example.org"), "mail.example.org");
    assert_eq!(whole_name("mail.example.org", "example.org"), "mail.example.org");
    assert_eq!(whole_name("", "example.org"), "example.org");
}

#[test]
fn a_txt_value_is_quoted_in_strings_of_at_most_255_bytes() {
    assert_eq!(txt_quoted("v=spf1 -all"), "\"v=spf1 -all\"");
    let long = "a".repeat(300);
    let quoted = txt_quoted(&long);
    let pieces: Vec<&str> = quoted.split("\" \"").collect();
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces[0].len(), 1 + 255);
    assert_eq!(pieces[1].len(), 45 + 1);
    assert_eq!(txt_quoted("say \"hi\" \\"), "\"say \\\"hi\\\" \\\\\"");
    // the text comes back as it was
    assert_eq!(crate::cloudflare::txt_text(&quoted), long);
}

#[test]
fn the_parts_of_a_record_are_what_every_form_asks_for_and_the_ttl_is_raised_to_the_minimum() {
    let records = mail_records(&spec());
    let mx = records.iter().find(|r| r.role == Role::MailExchanger).unwrap();
    let parts = parts_of(mx, "example.org", 600);
    assert_eq!((parts.kind, parts.name.as_str(), parts.content.as_str(), parts.priority), ("MX", "@", "mail.example.org", Some(10)));
    assert_eq!(parts.ttl, 3600);
    assert_eq!(parts_of(mx, "example.org", 7200).ttl, 7200);
    let srv = records.iter().find(|r| r.role == Role::Service).unwrap();
    let parts = parts_of(srv, "example.org", 60);
    assert_eq!(parts.kind, "SRV");
    let (weight, port, target) = parts.service.clone().unwrap();
    assert_eq!((weight, target.as_str()), (1, "mail.example.org"));
    assert!(port > 0);
    assert_eq!(parts.content, format!("{weight} {port} mail.example.org"));
    let txt = records.iter().find(|r| r.role == Role::Spf).unwrap();
    assert_eq!(parts_of(txt, "example.org", 60).content, txt.value);
}

#[test]
fn every_provider_has_a_name_a_help_a_hint_and_fields_and_a_slug_that_reads_back() {
    for id in ALL_PROVIDERS {
        assert_eq!(ProviderId::from_slug(id.slug()), Some(id));
        assert!(!id.name().is_empty() && id.api_base().starts_with("https://") && !id.api_base().ends_with('/'));
        assert!(id.help().key.starts_with("azworkspace-prov-help-") && id.hint().key.starts_with("azworkspace-prov-hint-"));
        assert!(!id.key_fields().is_empty());
        assert!(id.key_fields().iter().any(|f| f.secret));
        assert!(id.min_ttl() >= 60);
        assert_eq!(id.entry_name(), format!("azworkspace.provider.{}", id.slug()));
    }
    assert_eq!(ProviderId::from_slug("nobody"), None);
}

#[test]
fn a_saved_key_needs_every_field_and_cleans_and_caps_what_was_pasted() {
    let key = SavedKey::new(ProviderId::Porkbun, &[("api_key", "  pk1_abc  "), ("secret_key", "sk1_def")]).unwrap();
    assert_eq!((key.get("api_key"), key.get("secret_key")), (Some("pk1_abc"), Some("sk1_def")));
    assert_eq!(SavedKey::new(ProviderId::Porkbun, &[("api_key", "pk1")]).unwrap_err().get("field"), Some("secret_key"));
    assert_eq!(SavedKey::new(ProviderId::Gandi, &[("token", "   ")]).unwrap_err().key, "azworkspace-prov-key-missing");
    assert_eq!(SavedKey::new(ProviderId::Gandi, &[("token", "a\nb")]).unwrap_err().key, "azworkspace-prov-key-invalid");
    assert_eq!(SavedKey::new(ProviderId::Gandi, &[("token", &"x".repeat(MAX_KEY_CHARS + 1))]).unwrap_err().key, "azworkspace-prov-key-invalid");
    assert!(SavedKey::new(ProviderId::Gandi, &[("token", &"x".repeat(MAX_KEY_CHARS))]).is_ok());
    assert_eq!(key.secret("api_key").unwrap().expose(), "pk1_abc");
    assert_eq!(key.secret("nothing").unwrap_err().key, "azworkspace-prov-key-missing");
    // an extra field that the provider does not ask for is not kept
    let gandi = SavedKey::new(ProviderId::Gandi, &[("token", "t0k3n-value"), ("extra", "x")]).unwrap();
    assert_eq!(gandi.fields.len(), 1);
}

#[test]
fn a_saved_key_goes_into_the_key_store_under_a_versioned_header_and_comes_back() {
    let keyring = MemoryKeyring::new();
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap(), None);
    let key = SavedKey::new(ProviderId::Gandi, &[("token", "t0k3n-value")]).unwrap();
    key.save(&keyring).unwrap();
    assert_eq!(keyring.names(), ["azworkspace.provider.gandi"]);
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap(), Some(key.clone()));
    assert_eq!((key.header.magic.as_str(), key.header.fmt_ver), ("AZX6", SAVED_KEY_VERSION));
    SavedKey::forget(ProviderId::Gandi, &keyring).unwrap();
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap(), None);
    SavedKey::forget(ProviderId::Gandi, &keyring).unwrap();
}

#[test]
fn a_saved_key_of_a_newer_layout_or_of_another_provider_is_not_read() {
    let keyring = MemoryKeyring::new();
    let key = SavedKey::new(ProviderId::Gandi, &[("token", "t0k3n-value")]).unwrap();
    let mut newer = key.clone();
    newer.header.fmt_ver = SAVED_KEY_VERSION + 1;
    keyring.set(&ProviderId::Gandi.entry_name(), &serde_json::to_string(&newer).unwrap()).unwrap();
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap_err().key, "azworkspace-prov-key-unreadable");
    keyring.set(&ProviderId::Gandi.entry_name(), &serde_json::to_string(&key).unwrap().replace("\"gandi\"", "\"hetzner\"")).unwrap();
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap_err().key, "azworkspace-prov-key-unreadable");
    keyring.set(&ProviderId::Gandi.entry_name(), "not json").unwrap();
    assert_eq!(SavedKey::load(ProviderId::Gandi, &keyring).unwrap_err().key, "azworkspace-prov-key-unreadable");
}

#[test]
fn production_calls_only_https_and_a_local_stack_may_call_the_loopback() {
    let stub = Scripted::new(vec![reply(200, "{}")]);
    let pace = CountingPace::at(0);
    let production = link(&Site::Production, &stub, &pace);
    assert!(production.allows("https://api.porkbun.com/x"));
    assert!(!production.allows("http://api.porkbun.com/x"));
    assert!(!production.allows("http://127.0.0.1:9/x"));
    let local = link(&Site::Local("http://127.0.0.1:9/".to_string()), &stub, &pace);
    assert!(local.allows("http://127.0.0.1:9/x"));
    assert!(!local.allows("http://example.org/x"));
    assert!(!local.allows("ftp://127.0.0.1/x"));
    // a local base that is not the loopback is refused when it is called
    let wrong = link(&Site::Local("http://example.org".to_string()), &stub, &pace);
    assert_eq!(wrong.send(Method::Get, "/x", &[], &[], None).unwrap_err().key, "azworkspace-prov-url-refused");
    assert!(stub.urls().is_empty());
}

#[test]
fn the_key_is_in_a_header_never_in_the_address_and_every_text_from_outside_is_blanked() {
    let stub = Scripted::new(vec![reply(500, &format!("{{\"message\":\"the key {SECRET} is bad, and so is 0123456789abcdef0123456789abcdef0123456789abcdef\"}}"))]);
    let pace = CountingPace::at(0);
    let link = link(&Site::Local("http://127.0.0.1:9".to_string()), &stub, &pace);
    let got = link.send(Method::Post, "/dns/retrieve/example.org", &[("page", "1".to_string())], &[("X-Secret-API-Key", SECRET.to_string())], None).unwrap();
    let words = link.expect(&got, &RULES).unwrap_err();
    assert_eq!(words.key, "azworkspace-prov-error");
    let text = words.to_string();
    assert!(!text.contains(SECRET) && !text.contains("0123456789abcdef0123456789abcdef"), "{text}");
    assert!(text.contains("***"));
    let calls = stub.calls.lock().unwrap();
    assert_eq!(calls[0].url, "http://127.0.0.1:9/dns/retrieve/example.org?page=1");
    assert!(!calls[0].url.contains(SECRET));
    assert!(calls[0].headers.iter().any(|(k, v)| k == "X-Secret-API-Key" && v == SECRET));
}

#[test]
fn a_rate_limit_that_asks_for_a_short_wait_is_waited_for_once_and_a_long_one_is_told() {
    let mut limited = reply(429, "{}");
    limited.headers.push(("Retry-After".to_string(), "7".to_string()));
    let stub = Scripted::new(vec![limited, reply(200, "{\"ok\":true}")]);
    let pace = CountingPace::at(100);
    let link = link(&Site::Production, &stub, &pace);
    let got = link.send(Method::Get, "/x", &[], &[], None).unwrap();
    assert_eq!(got.status, 200);
    assert_eq!(stub.urls().len(), 2);
    assert_eq!(pace.slept(), 7);

    let mut long = reply(429, "{}");
    long.headers.push(("retry-after".to_string(), "120".to_string()));
    let stub = Scripted::new(vec![long]);
    let pace = CountingPace::at(100);
    let link = self::link(&Site::Production, &stub, &pace);
    let got = link.send(Method::Get, "/x", &[], &[], None).unwrap();
    assert_eq!((stub.urls().len(), pace.slept()), (1, 0));
    let words = link.expect(&got, &RULES).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("seconds")), ("azworkspace-prov-rate-limited", Some("120")));

    // no header: the longest wait
    let stub = Scripted::new(vec![reply(429, "{}"), reply(429, "{}")]);
    let pace = CountingPace::at(100);
    let link = self::link(&Site::Production, &stub, &pace);
    let got = link.send(Method::Get, "/x", &[], &[], None).unwrap();
    assert_eq!((got.status, pace.slept(), stub.urls().len()), (429, MAX_RATE_WAIT_SECS, 2));
}

#[test]
fn an_answer_is_read_by_its_status_a_refused_key_is_named_and_a_body_may_be_empty() {
    let stub = Scripted::new(Vec::new());
    let pace = CountingPace::at(0);
    let link = link(&Site::Production, &stub, &pace);
    assert_eq!(link.expect(&reply(204, ""), &RULES).unwrap(), Value::Null);
    assert_eq!(link.expect(&reply(200, "{\"a\":1}"), &RULES).unwrap()["a"], 1);
    for status in [401, 403] {
        assert_eq!(link.expect(&reply(status, "{}"), &RULES).unwrap_err().key, "azworkspace-prov-key-denied");
    }
    let by_code = Rules { message: common_message, denied: |v| v.get("code").and_then(Value::as_str) == Some("BAD_KEY") };
    assert_eq!(link.expect(&reply(400, "{\"code\":\"BAD_KEY\"}"), &by_code).unwrap_err().key, "azworkspace-prov-key-denied");
    let other = link.expect(&reply(404, "not json at all"), &RULES).unwrap_err();
    assert_eq!((other.key.as_str(), other.get("status")), ("azworkspace-prov-error", Some("404")));
    // a message is cut
    let long = format!("{{\"message\":\"{}\"}}", "w".repeat(500));
    assert!(link.expect(&reply(500, &long), &RULES).unwrap_err().get("message").unwrap().chars().count() <= 160);
}

#[test]
fn a_call_that_gets_no_answer_says_the_provider_cannot_be_reached() {
    let stub = Scripted::new(Vec::new());
    let pace = CountingPace::at(0);
    let words = link(&Site::Production, &stub, &pace).send(Method::Get, "/x", &[], &[], None).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("provider")), ("azworkspace-prov-unreachable", Some("Porkbun")));
}

#[test]
fn a_name_that_goes_into_a_path_is_checked_and_a_number_is_read_from_a_text() {
    assert_eq!(safe_segment("sel1._domainkey").unwrap(), "sel1._domainkey");
    assert_eq!(safe_segment("@").unwrap(), "@");
    for bad in ["", "a/b", "a b", "a%2fb", "a?b", "a#b", "..;x", "é"] {
        assert!(safe_segment(bad).is_err(), "{bad:?}");
    }
    assert!(safe_segment("a.b").is_ok());
    assert_eq!(number_of(&Value::String("600".to_string())), Some(600));
    assert_eq!(number_of(&serde_json::json!(600)), Some(600));
    assert_eq!(number_of(&serde_json::json!("x")), None);
    assert_eq!(with_dot("mail.example.org"), "mail.example.org.");
    assert_eq!(with_dot("mail.example.org."), "mail.example.org.");
}

/// A provider in memory, for the writer's own rules.
struct Memory {
    records: Mutex<Vec<ProviderRecord>>,
    calls: Mutex<Vec<String>>,
    /// The call (counting from 0) that fails.
    fail_at: Option<usize>,
    notes: Vec<Words>,
}

impl Memory {
    fn new() -> Memory {
        Memory { records: Mutex::new(Vec::new()), calls: Mutex::new(Vec::new()), fail_at: None, notes: Vec::new() }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn step(&self, text: String) -> Outcome<()> {
        let mut calls = self.calls.lock().unwrap();
        if self.fail_at == Some(calls.len()) {
            return Err(Words::new("azworkspace-prov-unreachable").arg("provider", "Memory"));
        }
        calls.push(text);
        Ok(())
    }
}

impl ProviderApi for Memory {
    fn id(&self) -> ProviderId {
        ProviderId::Gandi
    }

    fn check(&self, zone: &str) -> Outcome<()> {
        if zone == "example.org" {
            Ok(())
        } else {
            Err(Words::new("azworkspace-prov-no-zone").arg("provider", "Memory").arg("domain", zone))
        }
    }

    fn records(&self, _zone: &str) -> Outcome<Vec<ProviderRecord>> {
        Ok(self.records.lock().unwrap().clone())
    }

    fn add(&self, zone: &str, record: &Expected) -> Outcome<()> {
        self.step(format!("add {} {}", record.kind.label(), record.fqdn))?;
        let parts = parts_of(record, zone, 0);
        let mut records = self.records.lock().unwrap();
        let id = format!("r{}", records.len() + 100);
        records.push(ProviderRecord { id, kind: parts.kind.to_string(), name: record.fqdn.clone(), content: parts.content, ttl: parts.ttl, priority: parts.priority });
        Ok(())
    }

    fn remove(&self, _zone: &str, record: &ProviderRecord) -> Outcome<()> {
        self.step(format!("remove {} {}", record.kind, record.name))?;
        self.records.lock().unwrap().retain(|r| r.id != record.id);
        Ok(())
    }

    fn notes(&self) -> Vec<Words> {
        self.notes.clone()
    }
}

#[test]
fn the_writer_creates_what_is_missing_and_a_second_write_changes_nothing() {
    let memory = Memory::new();
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let first = writer.write(&wanted()).unwrap();
    assert_eq!(first.kind, WriterKind::Provider);
    assert_eq!(first.handoff, Handoff::Nothing);
    let total = wanted().records.len();
    assert_eq!((first.written.created.len(), first.written.kept.len(), first.written.conflicts.len()), (total, 0, 0));
    assert_eq!(memory.calls().len(), total);
    let second = writer.write(&wanted()).unwrap();
    assert_eq!((second.written.created.len(), second.written.kept.len()), (0, total));
    assert_eq!(memory.calls().len(), total, "a second write must call nothing");
}

#[test]
fn a_record_of_the_user_that_is_in_the_way_is_left_alone_unless_the_user_said_replace() {
    let memory = Memory::new();
    let there = |id: &str, kind: &str, name: &str, content: &str| ProviderRecord { id: id.to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 3600, priority: None };
    memory.records.lock().unwrap().push(there("u1", "TXT", "_dmarc.example.org", "v=DMARC1; p=none"));
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let report = writer.write(&wanted()).unwrap();
    assert_eq!(report.written.conflicts, ["TXT _dmarc.example.org"]);
    assert!(memory.records.lock().unwrap().iter().any(|r| r.id == "u1"), "the user's record was touched");
    assert!(!memory.calls().iter().any(|c| c.starts_with("remove")));

    let replacing = ProviderWriter { api: &memory, in_the_way: InTheWay::Replace };
    let report = replacing.write(&wanted()).unwrap();
    assert!(report.written.conflicts.is_empty());
    assert_eq!(report.written.replaced, ["TXT _dmarc.example.org"]);
    assert!(!memory.records.lock().unwrap().iter().any(|r| r.id == "u1"));
    assert_eq!(memory.calls().iter().filter(|c| c.starts_with("remove")).count(), 1);
    // the removal comes before the creation
    let calls = memory.calls();
    let remove_at = calls.iter().position(|c| c.starts_with("remove")).unwrap();
    assert!(calls[..remove_at].iter().all(|c| !c.starts_with("add TXT _dmarc")));
}

/// "Replace DNS records" took the mail exchanger of the old provider along.
#[test]
fn replacing_records_does_not_move_the_mail_and_moving_it_keeps_who_sends() {
    let memory = Memory::new();
    let there = |id: &str, kind: &str, name: &str, content: &str, priority: Option<u16>| ProviderRecord { id: id.to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 3600, priority };
    let old = [there("m1", "MX", "example.org", "smtp.old.example", Some(5)), there("t1", "TXT", "example.org", "v=spf1 include:news.example.net ~all", None)];
    memory.records.lock().unwrap().extend(old.clone());
    let report = ProviderWriter { api: &memory, in_the_way: InTheWay::Replace }.write(&wanted()).unwrap();
    assert!(old.iter().all(|record| memory.records.lock().unwrap().contains(record)), "the mail still arrives where it did");
    assert!(report.written.held.contains(&"MX example.org".to_string()) && !report.written.created.iter().any(|label| label.starts_with("CNAME") || label.contains("_dmarc")), "{report:?}");
    assert!(report.written.created.contains(&"A mail.example.org".to_string()), "our server can be made ready");
    // the move was agreed and its write did not get through: what is in the way is named, and still nothing of the mail is changed
    let again = ProviderWriter { api: &memory, in_the_way: InTheWay::LeaveAndMoveMail }.write(&wanted()).unwrap().written;
    assert!(old.iter().all(|record| memory.records.lock().unwrap().contains(record)) && again.replaced.is_empty());
    assert!(again.conflicts.contains(&"MX example.org".to_string()) && !again.held.contains(&"MX example.org".to_string()), "{again:?}");
    assert!(!again.created.iter().any(|label| label.starts_with("CNAME") || label.contains("_dmarc")), "{again:?}");
    let moved = ProviderWriter { api: &memory, in_the_way: InTheWay::ReplaceAndMoveMail }.write(&wanted()).unwrap();
    assert!(moved.written.held.is_empty() && moved.written.conflicts.is_empty(), "{moved:?}");
    let records = memory.records.lock().unwrap();
    let of = |kind: &str| records.iter().filter(|r| r.kind == kind && r.name == "example.org").map(|r| crate::cloudflare::txt_text(&r.content)).collect::<Vec<_>>();
    assert_eq!(of("MX"), ["mail.example.org"]);
    assert_eq!(of("TXT"), ["v=spf1 include:news.example.net mx ~all"]);
}

/// "Connect" at another provider names the records that are there, not the ones it wants, and takes away these and no other.
#[test]
fn the_records_of_a_page_are_named_before_they_go() {
    use crate::connect::{provider_records, ConnectFix, Goes, OldRecord, Plan, Step};
    let memory = Memory::new();
    let there = |id: &str, kind: &str, name: &str, content: &str| ProviderRecord { id: id.to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 3600, priority: None };
    memory.records.lock().unwrap().extend([there("c1", "CNAME", "www.example.org", "old.host.example"), there("a1", "A", "example.org", "203.0.113.7")]);
    let plan = Plan::new("www.example.org", &["198.51.100.31".parse().unwrap(), "198.51.100.32".parse().unwrap()]).expect("a plan");
    let stop = provider_records(&memory, &plan, "example.org").unwrap_err();
    assert_eq!((stop.step, stop.fix, stop.words.get("records")), (Step::Records, ConnectFix::ReplaceRecords, Some("CNAME old.host.example")));
    let old = OldRecord { kind: "CNAME".to_string(), value: "old.host.example".to_string(), proxied: false };
    assert_eq!(stop.goes, Goes::Records(vec![old.clone()]));
    assert!(memory.calls().is_empty(), "nothing was written");
    // a yes to another record is none to this one
    let other = Plan { given_up: vec![OldRecord { value: "other.host.example".to_string(), ..old.clone() }], ..plan.clone() };
    assert!(provider_records(&memory, &other, "example.org").is_err() && memory.calls().is_empty());
    let done = provider_records(&memory, &Plan { given_up: vec![old], ..plan.clone() }, "example.org").expect("replaced");
    assert_eq!((done.deleted, done.created.len()), (vec!["CNAME old.host.example".to_string()], 2));
    assert!(memory.records.lock().unwrap().iter().any(|record| record.id == "a1"), "the record of another name stays");
    // an address of before stands beside the new ones: it is named too
    memory.records.lock().unwrap().push(there("a2", "A", "www.example.org", "203.0.113.8"));
    let stop = provider_records(&memory, &plan, "example.org").unwrap_err();
    assert_eq!(stop.words.get("records"), Some("A 203.0.113.8"));
}

#[test]
fn a_provider_that_stops_half_way_says_how_far_it_got_and_a_new_write_finishes() {
    let mut memory = Memory::new();
    memory.fail_at = Some(3);
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let words = writer.write(&wanted()).unwrap_err();
    assert_eq!(words.key, "azworkspace-prov-partial");
    assert_eq!(words.get("done"), Some("3"));
    assert_eq!(words.get("total"), Some(wanted().records.len().to_string().as_str()));
    // nothing was written twice when it is run again
    memory.fail_at = None;
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let report = writer.write(&wanted()).unwrap();
    assert_eq!(report.written.kept.len(), 3);
    assert_eq!(report.written.created.len(), wanted().records.len() - 3);
}

#[test]
fn the_first_call_that_fails_is_the_error_as_it_is() {
    let mut memory = Memory::new();
    memory.fail_at = Some(0);
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    assert_eq!(writer.write(&wanted()).unwrap_err().key, "azworkspace-prov-unreachable");
}

#[test]
fn a_domain_the_account_does_not_hold_is_refused_before_anything_is_read_or_written() {
    let memory = Memory::new();
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let mut other = wanted();
    other.zone = "example.net".to_string();
    assert_eq!(writer.write(&other).unwrap_err().key, "azworkspace-prov-no-zone");
    assert!(memory.calls().is_empty());
}

#[test]
fn a_plan_of_more_than_the_cap_is_refused_with_words_and_nothing_is_written() {
    let memory = Memory::new();
    let writer = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave };
    let mut many = wanted();
    let template = many.records.iter().find(|r| r.role == Role::Address).unwrap().clone();
    many.records = (0..=MAX_PROVIDER_CHANGES)
        .map(|n| Expected { fqdn: format!("h{n}.example.org"), name: format!("h{n}"), value: format!("203.0.113.{}", n % 250), ..template.clone() })
        .collect();
    let words = writer.write(&many).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("max")), ("azworkspace-prov-too-many", Some("200")));
    assert!(memory.calls().is_empty());
}

#[test]
fn what_the_provider_said_besides_done_goes_with_the_report() {
    let mut memory = Memory::new();
    memory.notes = vec![Words::new("azworkspace-prov-delegated").arg("provider", "Memory").arg("domain", "example.org")];
    let report = ProviderWriter { api: &memory, in_the_way: InTheWay::Leave }.write(&wanted()).unwrap();
    assert_eq!(report.notes.len(), 1);
}

#[test]
fn a_saved_key_without_the_field_the_provider_needs_is_refused_when_the_client_is_made() {
    let stub = Scripted::new(Vec::new());
    let pace = CountingPace::at(0);
    let key = SavedKey { header: crate::record::Header::plain(RecordKind::Token, SAVED_KEY_VERSION), provider: "nobody".to_string(), fields: Vec::new() };
    let words = connect(ProviderId::Gandi, &key, &Site::Production, &stub, &pace, Limits::default()).err().unwrap();
    assert_eq!(words.key, "azworkspace-prov-key-missing");
}
