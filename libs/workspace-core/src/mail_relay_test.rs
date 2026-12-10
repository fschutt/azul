use super::*;

use azul_storage::keyring::MemoryKeyring;

use crate::{
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
    stalwart_plan::mailbox_script,
};

fn limits() -> Limits {
    Limits::default()
}

fn mailgun() -> RelayEntry {
    RelayEntry::new("example.org", Some("mailgun"), "smtp.mailgun.org", 587, "postmaster@example.org", &limits()).unwrap()
}

fn own() -> RelayEntry {
    RelayEntry::new("example.net", None, "relay.example.net", 465, "sender", &limits()).unwrap()
}

fn field(result: Outcome<RelayEntry>) -> String {
    let words = result.unwrap_err();
    assert_eq!(words.key, "azworkspace-relay-setup-invalid");
    words.get("field").unwrap().to_string()
}

fn json_lines(text: &str) -> Vec<serde_json::Value> {
    text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

#[test]
fn the_eight_services_are_there_with_the_page_of_every_fact() {
    let ids: Vec<&str> = RELAY_PRESETS.iter().map(|p| p.id).collect();
    assert_eq!(ids, ["ses", "mailgun", "postmark", "sendgrid", "brevo", "mailjet", "smtp2go", "resend"]);
    for p in &RELAY_PRESETS {
        assert!(!p.hosts.is_empty() && !p.ports.is_empty(), "{}", p.id);
        assert!(p.ports.iter().all(|o| o.port != 25 && o.security == security_of(o.port)), "{}", p.id);
        assert!(p.signup_url.starts_with("https://") && p.docs_url.starts_with("https://"), "{}", p.id);
        assert!(p.get_key.starts_with("azworkspace-relay-get-"), "{}", p.id);
        assert!(!p.facts.is_empty() && p.facts.iter().all(|f| f.url.starts_with("https://")), "{}", p.id);
        let unverified: Vec<&str> = p.facts.iter().filter(|f| !f.verified).map(|f| f.what).collect();
        assert_eq!(p.unverified(), unverified);
        for h in p.hosts {
            assert_eq!(h.host, h.host.to_ascii_lowercase());
            assert!(valid_host(h.host, &limits()).is_ok(), "{}", h.host);
        }
    }
    assert_eq!(preset("mailgun").unwrap().name, "Mailgun");
    assert!(preset("nobody").is_none());
    // the regions of SES are the nineteen of the page
    assert_eq!(preset("ses").unwrap().hosts.len(), 19);
    // what nobody read on the page is said, per service
    assert!(preset("smtp2go").unwrap().unverified().contains(&"host"));
    assert!(preset("resend").unwrap().unverified().contains(&"spf"));
}

#[test]
fn every_preset_makes_an_entry_on_each_of_its_hosts_and_ports() {
    for p in &RELAY_PRESETS {
        for h in p.hosts {
            for o in p.ports {
                let entry = RelayEntry::new("example.org", Some(p.id), h.host, o.port, "typed-user", &limits()).unwrap_or_else(|e| panic!("{} {} {}: {e:?}", p.id, h.host, o.port));
                assert_eq!((entry.host.as_str(), entry.port, entry.security), (h.host, o.port, o.security));
                match p.user {
                    UserIs::Fixed(fixed) => assert_eq!(entry.username, fixed, "the service fixes the user name"),
                    UserIs::Typed => assert_eq!(entry.username, "typed-user"),
                }
            }
        }
    }
}

#[test]
fn a_service_entry_refuses_a_host_or_a_port_the_service_does_not_have() {
    let make = |id: &str, host: &str, port: u16| RelayEntry::new("example.org", Some(id), host, port, "u", &limits());
    assert_eq!(field(make("mailgun", "smtp.evil.example", 587)), "host");
    assert_eq!(field(make("mailgun", "smtp.mailgun.org", 25)), "port");
    assert_eq!(field(make("postmark", "smtp.postmarkapp.com", 465)), "port");
    assert_eq!(field(make("nobody", "smtp.mailgun.org", 587)), "preset");
    assert!(make("mailgun", "SMTP.MAILGUN.ORG", 587).is_ok(), "the host is read in lower case");
    assert!(make("mailgun", "smtp.eu.mailgun.org", 2525).is_ok());
    // an empty user name is refused for a service that has no fixed one, but not for one that has
    assert_eq!(field(RelayEntry::new("example.org", Some("mailgun"), "smtp.mailgun.org", 587, "  ", &limits())), "username");
    assert!(RelayEntry::new("example.org", Some("sendgrid"), "smtp.sendgrid.net", 587, "", &limits()).is_ok());
}

#[test]
fn my_own_relay_takes_a_host_and_one_of_three_ports() {
    let make = |host: &str, port: u16| RelayEntry::new("example.net", None, host, port, "u", &limits());
    for (host, port) in [("relay.example.net", 587), ("relay.example.net", 465), ("relay.example.net", 2525), ("10.1.2.3", 587), ("2001:db8::1", 587), ("[2001:db8::1]", 587)] {
        assert!(make(host, port).is_ok(), "{host} {port}");
    }
    assert_eq!(make("[2001:db8::1]", 587).unwrap().host, "2001:db8::1");
    for port in [25, 2587, 80, 0, 8025] {
        assert_eq!(field(make("relay.example.net", port)), "port", "{port}");
    }
    for host in ["localhost", "127.0.0.1", "0.0.0.0", "224.0.0.1", "169.254.1.1", "fe80::1", "::1", "relay", "re lay.example.net", "a_b.example.net", "", "bad..example.net"] {
        assert_eq!(field(make(host, 587)), "host", "{host:?}");
    }
    assert_eq!(make("relay.example.net", 465).unwrap().security, Security::Tls);
    assert_eq!(make("relay.example.net", 587).unwrap().security, Security::Starttls);
    assert_eq!(make("relay.example.net", 2525).unwrap().security, Security::Starttls);
}

#[test]
fn the_fields_have_their_caps_and_refuse_control_characters() {
    let long = "u".repeat(MAX_USER_CHARS + 1);
    assert_eq!(field(RelayEntry::new("example.org", None, "relay.example.org", 587, &long, &limits())), "username");
    assert_eq!(field(RelayEntry::new("example.org", None, "relay.example.org", 587, "a\nb", &limits())), "username");
    assert_eq!(field(RelayEntry::new("bad domain", None, "relay.example.org", 587, "u", &limits())), "domain");
    assert_eq!(field(RelayEntry::new("", None, "relay.example.org", 587, "u", &limits())), "domain");
    let ok = RelayEntry::new("Example.ORG.", None, "relay.example.org", 587, &"u".repeat(MAX_USER_CHARS), &limits()).unwrap();
    assert_eq!(ok.domain, "example.org");
}

#[test]
fn the_name_of_the_route_follows_the_domain() {
    assert_eq!(mailgun().route_name(), "relay-example-org");
    let e = RelayEntry::new("mail.a_b.org", None, "relay.example.org", 587, "u", &limits()).unwrap();
    assert_eq!(e.route_name(), "relay-mail-a-b-org");
}

#[test]
fn a_domain_has_one_relay_and_the_default_is_none() {
    let mut s = RelaySettings::default();
    assert!(s.for_domain("example.org").is_none(), "the default is to send directly");
    s.set(mailgun()).unwrap();
    assert_eq!(s.for_domain("Example.ORG.").unwrap().host, "smtp.mailgun.org");
    // the same domain again replaces the relay
    let other = RelayEntry::new("example.org", Some("resend"), "smtp.resend.com", 465, "", &limits()).unwrap();
    s.set(other).unwrap();
    assert_eq!((s.entries.len(), s.for_domain("example.org").unwrap().host.as_str()), (1, "smtp.resend.com"));
    assert!(s.remove("example.org"));
    assert!(!s.remove("example.org"));
    assert!(s.entries.is_empty());
}

#[test]
fn the_list_of_relays_has_a_cap_and_a_replace_still_works_at_it() {
    let mut s = RelaySettings::default();
    for n in 0..MAX_RELAYS {
        let e = RelayEntry::new(&format!("d{n}.example.org"), None, "relay.example.org", 587, "u", &limits()).unwrap();
        s.set(e).unwrap();
    }
    let extra = RelayEntry::new("extra.example.org", None, "relay.example.org", 587, "u", &limits()).unwrap();
    let said = s.set(extra).unwrap_err();
    assert_eq!((said.key.as_str(), said.get("max")), ("azworkspace-relay-too-many", Some("64")));
    let again = RelayEntry::new("d3.example.org", None, "relay2.example.org", 587, "u", &limits()).unwrap();
    s.set(again).unwrap();
    assert_eq!(s.entries.len(), MAX_RELAYS);
}

#[test]
fn the_settings_are_text_that_holds_no_secret_and_is_checked_again_on_reading() {
    let mut s = RelaySettings::default();
    s.set(mailgun()).unwrap();
    s.set(own()).unwrap();
    let text = s.to_json();
    assert!(!text.to_ascii_lowercase().contains("secret"));
    assert_eq!(RelaySettings::from_json(&text, &limits()).unwrap(), s);
    let unreadable = |t: &str| RelaySettings::from_json(t, &limits()).unwrap_err().key;
    assert_eq!(unreadable("not json"), "azworkspace-relay-settings-unreadable");
    assert_eq!(unreadable(&text.replace("\"fmt_ver\": 1", "\"fmt_ver\": 2")), "azworkspace-relay-settings-unreadable");
    assert_eq!(unreadable(&text.replace("\"fmt_ver\": 1", "\"fmt_ver\": 0")), "azworkspace-relay-settings-unreadable");
    // a host that is not the service's, and a security that does not follow the port
    assert_eq!(unreadable(&text.replace("smtp.mailgun.org", "smtp.evil.example")), "azworkspace-relay-settings-unreadable");
    assert_eq!(unreadable(&text.replace("\"tls\"", "\"starttls\"")), "azworkspace-relay-settings-unreadable");
}

#[test]
fn the_secret_is_a_versioned_record_in_the_key_store() {
    let keyring = MemoryKeyring::new();
    assert!(RelaySecret::load(&keyring, "example.org").unwrap().is_none());
    RelaySecret::save(&keyring, "example.org", &Secret::new("s3cret-one")).unwrap();
    assert_eq!(RelaySecret::load(&keyring, "example.org").unwrap().unwrap().expose(), "s3cret-one");
    assert!(RelaySecret::load(&keyring, "example.net").unwrap().is_none(), "one secret per domain");
    let text = keyring.get("azworkspace.relay.example.org").unwrap().unwrap();
    assert!(text.contains("\"fmt_ver\":1"), "{text}");
    // a record for another domain under this name, and one of a newer layout
    let other = text.replace("\"domain\":\"example.org\"", "\"domain\":\"example.net\"");
    keyring.set("azworkspace.relay.example.org", &other).unwrap();
    assert_eq!(RelaySecret::load(&keyring, "example.org").unwrap_err().key, "azworkspace-relay-secret-unreadable");
    keyring.set("azworkspace.relay.example.org", &text.replace("\"fmt_ver\":1", "\"fmt_ver\":2")).unwrap();
    assert_eq!(RelaySecret::load(&keyring, "example.org").unwrap_err().key, "azworkspace-relay-secret-unreadable");
    keyring.set("azworkspace.relay.example.org", "not json").unwrap();
    assert_eq!(RelaySecret::load(&keyring, "example.org").unwrap_err().key, "azworkspace-relay-secret-unreadable");
    RelaySecret::forget(&keyring, "example.org").unwrap();
    RelaySecret::forget(&keyring, "example.org").unwrap();
    assert!(RelaySecret::load(&keyring, "example.org").unwrap().is_none());
}

#[test]
fn a_secret_that_is_empty_too_long_or_has_a_line_break_is_not_kept() {
    let keyring = MemoryKeyring::new();
    for bad in ["", "   ", "a\nb", "a\u{7}b"] {
        assert_eq!(RelaySecret::save(&keyring, "example.org", &Secret::new(bad)).unwrap_err().key, "azworkspace-relay-secret-invalid", "{bad:?}");
    }
    let long = "k".repeat(MAX_SECRET_CHARS + 1);
    assert_eq!(RelaySecret::save(&keyring, "example.org", &Secret::new(&long)).unwrap_err().key, "azworkspace-relay-secret-invalid");
    assert!(keyring.get("azworkspace.relay.example.org").unwrap().is_none());
    RelaySecret::save(&keyring, "example.org", &Secret::new(&"k".repeat(MAX_SECRET_CHARS))).unwrap();
}

#[test]
fn a_debug_print_never_shows_a_secret() {
    let keyring = MemoryKeyring::new();
    RelaySecret::save(&keyring, "example.org", &Secret::new("s3cret-one")).unwrap();
    let record: RelaySecret = serde_json::from_str(&keyring.get("azworkspace.relay.example.org").unwrap().unwrap()).unwrap();
    let (a, secret) = (mailgun(), Secret::new("s3cret-two"));
    let plan = relay_plan(&[RelayPair { entry: &a, secret: &secret }]);
    let shown = format!("{record:?} {plan:?} {secret:?}");
    assert!(!shown.contains("s3cret"), "{shown}");
}

#[test]
fn the_plan_makes_a_route_per_domain_and_picks_it_by_the_sender() {
    let (a, b) = (mailgun(), own());
    let (s1, s2) = (Secret::new("s3cret-one"), Secret::new("s3cret-two"));
    let plan = relay_plan(&[RelayPair { entry: &a, secret: &s1 }, RelayPair { entry: &b, secret: &s2 }]);
    let lines = json_lines(&plan.text);
    assert_eq!(lines.len(), 5, "two TLS strategies, two routes, the strategy");
    assert!(lines.iter().all(|l| matches!(l["@type"].as_str(), Some("upsert" | "update"))));
    // the TLS strategies: STARTTLS is required, the certificate is always checked
    assert_eq!(lines[0]["object"], "MtaTlsStrategy");
    assert_eq!(lines[0]["value"]["relay-tls"]["startTls"], "require");
    assert_eq!(lines[1]["value"]["relay-implicit"]["startTls"], "optional");
    assert!(lines[..2].iter().all(|l| l["value"].as_object().unwrap().values().all(|v| v["allowInvalidCerts"] == false)));
    // the routes
    let route_a = &lines[2]["value"]["relay-example-org"];
    assert_eq!((route_a["@type"].as_str(), route_a["host"].as_str(), route_a["port"].as_u64()), (Some("Relay"), Some("smtp.mailgun.org"), Some(587)));
    assert_eq!((route_a["implicitTls"].as_bool(), route_a["allowInvalidCerts"].as_bool()), (Some(false), Some(false)));
    assert_eq!(route_a["auth"]["@type"], "Basic");
    assert_eq!(route_a["auth"]["username"], "postmaster@example.org");
    assert_eq!(route_a["auth"]["secret"]["secret"], "s3cret-one");
    let route_b = &lines[3]["value"]["relay-example-net"];
    assert_eq!(route_b["implicitTls"], true);
    assert_eq!(route_b["auth"]["secret"]["secret"], "s3cret-two");
    // the strategy: local mail stays local, the relayed senders go to their routes, the rest direct
    assert_eq!(lines[4]["object"], "MtaOutboundStrategy");
    let route = &lines[4]["value"]["route"];
    assert_eq!(route["match"]["0"]["if"], "is_local_domain(rcpt_domain)");
    assert_eq!(route["match"]["0"]["then"], "'local'");
    assert_eq!(route["match"]["1"]["if"], "!is_local_domain(rcpt_domain) && sender_domain == 'example.org'");
    assert_eq!(route["match"]["1"]["then"], "'relay-example-org'");
    assert_eq!(route["match"]["2"]["then"], "'relay-example-net'");
    assert_eq!(route["else"], "'mx'");
    let tls = &lines[4]["value"]["tls"];
    assert_eq!(tls["match"]["0"]["then"], "'relay-tls'");
    assert_eq!(tls["match"]["1"]["then"], "'relay-implicit'");
    assert_eq!(tls["match"]["2"]["then"], "'invalid-tls'");
    assert_eq!(tls["match"]["2"]["if"], "retry_num > 0 && last_error == 'tls' && sender_domain != 'example.org' && sender_domain != 'example.net'");
    assert_eq!(tls["else"], "'default'");
}

#[test]
fn the_shown_plan_has_no_secret_and_the_plan_is_what_the_mailbox_script_takes() {
    let a = mailgun();
    let secret = Secret::new("it's-a-s3cret");
    let plan = relay_plan(&[RelayPair { entry: &a, secret: &secret }]);
    assert!(plan.text.contains("it's-a-s3cret"));
    assert!(!plan.shown.contains("s3cret") && plan.shown.contains("***"));
    assert_eq!(json_lines(&plan.shown).len(), json_lines(&plan.text).len());
    let script = mailbox_script(&plan.text).unwrap();
    assert!(script.contains("cli apply --file"));
    assert!(!script.contains("***"));
}

#[test]
fn with_no_relay_the_plan_puts_the_default_route_back() {
    let lines = json_lines(&relay_plan(&[]).text);
    assert_eq!(lines.len(), 1);
    let strategy = &lines[0]["value"];
    assert_eq!(strategy["route"]["match"].as_object().unwrap().len(), 1);
    assert_eq!(strategy["route"]["else"], "'mx'");
    assert_eq!(strategy["tls"]["match"]["0"]["if"], "retry_num > 0 && last_error == 'tls'");
}

#[test]
fn the_spf_record_gets_the_includes_and_the_row_is_the_one_the_dns_flow_writes() {
    assert_eq!(spf_value(&[]), "v=spf1 mx ~all");
    assert_eq!(spf_value(&["mailgun.org", "spf.mailjet.com"]), "v=spf1 mx include:mailgun.org include:spf.mailjet.com ~all");
    let spec = MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![DkimKey { selector: "v1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() }],
        dmarc: DmarcPolicy::None,
    };
    let mut records = mail_records(&spec);
    let before = records.clone();
    with_relay_spf(&mut records, &[]);
    assert_eq!(records, before);
    with_relay_spf(&mut records, &["mailgun.org"]);
    let spf = records.iter().find(|r| r.role == Role::Spf).unwrap();
    assert_eq!(spf.value, "v=spf1 mx include:mailgun.org ~all");
    assert_eq!(records.iter().filter(|r| r.value != before.iter().find(|b| b.fqdn == r.fqdn && b.kind == r.kind).unwrap().value).count(), 1, "only the SPF row changed");
}

#[test]
fn the_check_list_says_whether_the_spf_include_is_there_and_that_the_reverse_name_does_not_matter() {
    let entry = mailgun();
    let level = |checks: &[Check], id: &str| checks.iter().find(|c| c.id == id).map(|c| (c.level, c.words.key.clone(), c.fix));
    let missing = relay_checks(&entry, Some("v=spf1 mx ~all"));
    assert_eq!(level(&missing, "relay-spf"), Some((Level::Warn, "azworkspace-relay-check-spf-missing".to_string(), Some(Fix::AddDnsRecords))));
    assert_eq!(missing.iter().find(|c| c.id == "relay-spf").unwrap().words.get("include"), Some("include:mailgun.org"));
    assert_eq!(level(&relay_checks(&entry, None), "relay-spf").unwrap().0, Level::Warn);
    for there in ["v=spf1 mx include:mailgun.org ~all", "v=spf1 +include:MAILGUN.org -all", "v=spf1 include:other.example include:mailgun.org ~all"] {
        let ok = relay_checks(&entry, Some(there));
        assert_eq!(level(&ok, "relay-spf"), Some((Level::Ok, "azworkspace-relay-check-spf-ok".to_string(), None)), "{there}");
    }
    // an include of a service with a similar name is not the include
    assert_eq!(level(&relay_checks(&entry, Some("v=spf1 include:notmailgun.org ~all")), "relay-spf").unwrap().0, Level::Warn);
    // the reverse name is not needed on this path, and the row says so with the host
    let rdns = missing.iter().find(|c| c.id == "reverse-dns").unwrap();
    assert_eq!((rdns.level, rdns.words.key.as_str(), rdns.words.get("host")), (Level::Ok, "azworkspace-relay-check-rdns-not-needed", Some("smtp.mailgun.org")));
    // a service that wants no include at the domain, and a relay of the user's own
    let postmark = RelayEntry::new("example.org", Some("postmark"), "smtp.postmarkapp.com", 587, "token", &limits()).unwrap();
    assert_eq!(level(&relay_checks(&postmark, None), "relay-spf"), Some((Level::Ok, "azworkspace-relay-check-spf-none".to_string(), None)));
    assert_eq!(level(&relay_checks(&own(), None), "relay-spf"), Some((Level::Warn, "azworkspace-relay-check-spf-own".to_string(), None)));
}

#[test]
fn the_include_to_copy_is_the_include_of_the_service() {
    assert_eq!(include_to_copy(&mailgun()).as_deref(), Some("include:mailgun.org"));
    assert_eq!(include_to_copy(&own()), None);
    let postmark = RelayEntry::new("example.org", Some("postmark"), "smtp.postmarkapp.com", 587, "t", &limits()).unwrap();
    assert_eq!(include_to_copy(&postmark), None);
}

#[test]
fn the_plain_words_never_say_that_nothing_leaves_the_server() {
    assert_eq!(PLAIN_TRUTH, "azworkspace-relay-plain-truth");
    let en = include_str!("../../../apps/workspace/resources/en.ftl");
    let de = include_str!("../../../apps/workspace/resources/de.ftl");
    for (text, must) in [(en, ["sees every message", "costs money", "own signup"]), (de, ["sieht jede Nachricht", "kostet Geld", "eigene Anmeldung"])] {
        let line = text.lines().find(|l| l.starts_with("azworkspace-relay-plain-truth")).unwrap();
        for part in must {
            assert!(line.contains(part), "{line}");
        }
        assert!(!line.to_lowercase().contains("nothing leaves") && !line.contains("verlässt nichts"));
    }
}
