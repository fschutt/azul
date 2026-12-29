//! The records a domain has to hold and the check that they are there, against a resolver with
//! written-down answers. No network.

use std::sync::Mutex;

use crate::{
    dns::{DnsLookup, Kind, StaticDns, SRV_PRESENT},
    domain_connect::Service,
    dns_records::{
        checklist, conflicts, counts, dkim_public_key, first_host, mail_host, mail_records, mail_today, page_records, quote_txt, required_ready, spf_beside,
        to_have, verify, zone_text, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailMove, MailSpec, MailToday, Need, Role, State,
    },
    words::Outcome,
};

fn spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "rsa1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkq".to_string() },
            DkimKey { selector: "ed1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "11qYAYKxCrfV".to_string() },
        ],
        dmarc: DmarcPolicy::Quarantine,
    }
}

/// A resolver that holds exactly what the records want.
fn dns_with_everything(records: &[Expected]) -> StaticDns {
    let mut dns = StaticDns::new();
    for r in records {
        let value = if r.kind == Kind::Txt && r.role == Role::Spf { "v=spf1 mx ~all".to_string() } else { r.value.clone() };
        dns.set(&r.fqdn, r.kind, &[value.as_str()]);
    }
    dns
}

fn state_of(records: &[Expected], role: Role) -> State {
    records.iter().find(|r| r.role == role).unwrap().state.clone()
}

#[test]
fn the_mail_of_a_domain_needs_eleven_records_with_the_required_ones_first() {
    let records = mail_records(&spec());
    let shown: Vec<(Role, &str, Kind, Need)> = records.iter().map(|r| (r.role, r.name.as_str(), r.kind, r.need)).collect();
    assert_eq!(
        shown,
        vec![
            (Role::Address, "mail", Kind::A, Need::Required),
            (Role::MailExchanger, "@", Kind::Mx, Need::Required),
            (Role::Spf, "@", Kind::Txt, Need::Required),
            (Role::Dkim, "rsa1._domainkey", Kind::Txt, Need::Advised),
            (Role::Dkim, "ed1._domainkey", Kind::Txt, Need::Advised),
            (Role::Dmarc, "_dmarc", Kind::Txt, Need::Advised),
            (Role::TlsReport, "_smtp._tls", Kind::Txt, Need::Advised),
            (Role::Alias, "autoconfig", Kind::Cname, Need::Advised),
            (Role::Alias, "autodiscover", Kind::Cname, Need::Advised),
            (Role::Service, "_imaps._tcp", Kind::Srv, Need::Advised),
            (Role::Service, "_submissions._tcp", Kind::Srv, Need::Advised),
        ]
    );
    assert_eq!(records[0].value, "203.0.113.7");
    assert_eq!(records[0].fqdn, "mail.example.org");
    assert_eq!(records[1].value, "10 mail.example.org");
    assert_eq!(records[3].value, "v=DKIM1; k=rsa; h=sha256; p=MIIBIjANBgkq");
    assert_eq!(records[4].value, "v=DKIM1; k=ed25519; h=sha256; p=11qYAYKxCrfV");
    assert_eq!(records[5].value, "v=DMARC1; p=quarantine; rua=mailto:postmaster@example.org");
    assert_eq!(records[6].fqdn, "_smtp._tls.example.org");
    // what a mail program looks for: Thunderbird, Outlook, and the service names of RFC 6186
    assert_eq!((records[7].fqdn.as_str(), records[7].value.as_str()), ("autoconfig.example.org", "mail.example.org"));
    assert_eq!((records[8].fqdn.as_str(), records[8].value.as_str()), ("autodiscover.example.org", "mail.example.org"));
    assert_eq!((records[9].fqdn.as_str(), records[9].value.as_str()), ("_imaps._tcp.example.org", "0 1 993 mail.example.org"));
    assert_eq!((records[10].fqdn.as_str(), records[10].value.as_str()), ("_submissions._tcp.example.org", "0 1 465 mail.example.org"));
    assert!(records.iter().all(|r| r.state == State::Waiting));
}

#[test]
fn the_address_of_the_mail_host_waits_for_the_server_and_follows_its_kind() {
    let mut without = spec();
    without.server_ip = None;
    assert!(mail_records(&without).iter().all(|r| r.role != Role::Address));
    let mut six = spec();
    six.server_ip = Some("2001:db8::7".to_string());
    assert_eq!(mail_records(&six)[0].kind, Kind::Aaaa);
    assert_eq!(mail_host("example.org"), "mail.example.org");
}

#[test]
fn a_domain_with_everything_in_place_is_ready() {
    let mut records = mail_records(&spec());
    verify(&dns_with_everything(&records), &mut records);
    assert!(records.iter().all(|r| r.state == State::Found), "{records:#?}");
    let c = counts(&records);
    assert_eq!((c.found, c.total, c.required_found, c.required_total), (11, 11, 3, 3));
    assert!(required_ready(&records));
}

#[test]
fn a_domain_with_nothing_has_every_record_missing_and_is_not_ready() {
    let mut records = mail_records(&spec());
    verify(&StaticDns::new(), &mut records);
    assert!(records.iter().all(|r| r.state == State::Missing));
    assert!(!required_ready(&records));
}

#[test]
fn only_the_advised_records_missing_still_lets_the_step_go_on() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("_dmarc.example.org", Kind::Txt, &[]);
    dns.set("rsa1._domainkey.example.org", Kind::Txt, &[]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Dmarc), State::Missing);
    assert!(required_ready(&records));
    let c = counts(&records);
    assert_eq!((c.found, c.total), (9, 11));
}

#[test]
fn a_dns_that_cannot_be_asked_gives_no_verdict_and_is_not_ready() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.down = true;
    verify(&dns, &mut records);
    assert!(records.iter().all(|r| r.state == State::CouldNotAsk));
    assert!(!required_ready(&records));
}

#[test]
fn an_mx_record_that_names_another_host_is_wrong_and_shows_what_is_there() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("example.org", Kind::Mx, &["5 mx.old-provider.net"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::MailExchanger), State::Wrong("5 mx.old-provider.net".to_string()));
}

#[test]
fn the_priority_of_the_mx_record_does_not_matter_only_the_host() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("example.org", Kind::Mx, &["20 MAIL.example.org", "5 other.example.net"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::MailExchanger), State::Found);
}

#[test]
fn a_wrong_address_is_wrong_and_the_same_address_written_another_way_is_right() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("mail.example.org", Kind::A, &["198.51.100.9"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Address), State::Wrong("198.51.100.9".to_string()));

    let mut six = spec();
    six.server_ip = Some("2001:db8::7".to_string());
    let mut records = mail_records(&six);
    let dns = StaticDns::new().with("mail.example.org", Kind::Aaaa, &["2001:0db8:0000:0000:0000:0000:0000:0007"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Address), State::Found);
}

#[test]
fn an_spf_record_that_lets_the_mail_server_send_is_right_in_every_usual_form() {
    for good in ["v=spf1 mx ~all", "v=spf1 mx -all", "v=spf1 a mx include:_spf.example.net ~all", "v=spf1 +mx ?all", "v=spf1 ip4:203.0.113.7 -all", "V=SPF1 include:spf.example.net ~all"] {
        let mut records = mail_records(&spec());
        let mut dns = dns_with_everything(&records);
        dns.set("example.org", Kind::Txt, &["google-site-verification=abc", good]);
        verify(&dns, &mut records);
        assert_eq!(state_of(&records, Role::Spf), State::Found, "{good}");
    }
}

#[test]
fn the_part_of_a_relay_has_to_be_in_the_spf_record_too() {
    let mut records = mail_records(&spec());
    crate::mail_relay::with_relay_spf(&mut records, &["mailgun.org"]);
    let mut dns = dns_with_everything(&records);
    for (found, right) in [("v=spf1 mx ~all", false), ("v=spf1 mx include:notmailgun.org ~all", false), ("v=spf1 a +include:Mailgun.org -all", true)] {
        dns.set("example.org", Kind::Txt, &[found]);
        verify(&dns, &mut records);
        assert_eq!(state_of(&records, Role::Spf), if right { State::Found } else { State::Wrong(found.to_string()) }, "{found}");
    }
}

#[test]
fn whoever_sends_for_a_domain_today_goes_on_sending_when_a_relay_comes_in() {
    let line = |found: &str| {
        let mut records = mail_records(&spec());
        crate::mail_relay::with_relay_spf(&mut records, &["mailgun.org"]);
        let mut dns = dns_with_everything(&records);
        dns.set("example.org", Kind::Txt, &[found]);
        verify(&dns, &mut records);
        to_have(&records, MailMove::NotYet).into_iter().find(|r| r.role == Role::Spf).map(|r| r.value).expect("a line")
    };
    assert_eq!(line("v=spf1 include:_spf.google.com ~all"), "v=spf1 include:_spf.google.com include:mailgun.org ~all");
    assert_eq!(line("v=spf1 ip4:203.0.113.7 -ALL"), "v=spf1 ip4:203.0.113.7 include:mailgun.org -ALL");
    assert_eq!(line("v=spf1 mx redirect=_spf.example.net"), "v=spf1 mx include:mailgun.org redirect=_spf.example.net");
    assert_eq!(line("v=spf1 a"), "v=spf1 a include:mailgun.org");
    // nothing to keep, nothing to add
    assert_eq!(line("v=spf1 -all"), "v=spf1 mx include:mailgun.org ~all");
    assert_eq!(line("v=spf1 a include:mailgun.org -all"), "v=spf1 mx include:mailgun.org ~all");
}

/// Setting up the lines took the mail away from the old provider: from the change of the mail exchanger on, new mail came to a server on which
/// nobody had a mailbox.
#[test]
fn while_the_mail_arrives_at_somebody_else_no_line_takes_it_away() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    assert_eq!(mail_today(&records), MailToday::NotKnown, "nobody asked");
    dns.set("example.org", Kind::Mx, &["1 aspmx.l.google.com", "5 alt1.aspmx.l.google.com"]);
    dns.set("example.org", Kind::Txt, &["v=spf1 include:_spf.google.com ~all"]);
    dns.set("_dmarc.example.org", Kind::Txt, &[]);
    dns.set("mail.example.org", Kind::A, &[]);
    verify(&dns, &mut records);
    assert!(matches!(mail_today(&records), MailToday::Elsewhere(found) if first_host(&found) == "aspmx.l.google.com"));
    let roles = |mail: MailMove, records: &[Expected]| to_have(records, mail).iter().map(|line| line.role).collect::<Vec<Role>>();
    assert_eq!(roles(MailMove::NotYet, &records), vec![Role::Address, Role::Dkim, Role::Dkim, Role::TlsReport]);
    assert_eq!(to_have(&records, MailMove::Now).len(), records.len(), "a person said so");
    // our mail exchanger's name is there already, and it is the machine of the old provider
    dns.set("example.org", Kind::Mx, &["10 mail.example.org"]);
    dns.set("mail.example.org", Kind::A, &["198.51.100.9"]);
    verify(&dns, &mut records);
    assert_eq!(mail_today(&records), MailToday::Elsewhere("198.51.100.9".to_string()));
    assert_eq!(roles(MailMove::NotYet, &records), vec![Role::Dkim, Role::Dkim, Role::TlsReport]);
    dns.set("example.org", Kind::Mx, &[]);
    verify(&dns, &mut records);
    assert_eq!((mail_today(&records), to_have(&records, MailMove::NotYet).len()), (MailToday::Nowhere, records.len()), "there is no mail to lose");
}

#[test]
fn on_the_day_of_the_move_whoever_sent_for_the_domain_goes_on_sending() {
    let beside = |there: &[&str]| spf_beside("v=spf1 mx include:mailgun.org ~all", &there.iter().map(|line| (*line).to_string()).collect::<Vec<_>>());
    assert_eq!(beside(&["v=spf1 include:news.example.net -all"]).as_deref(), Some("v=spf1 include:news.example.net mx include:mailgun.org -all"));
    assert_eq!(beside(&["v=spf1 +mx include:mailgun.org ~all"]).as_deref(), Some("v=spf1 +mx include:mailgun.org ~all"));
    assert_eq!((beside(&["v=spf1 -all"]), beside(&["v=spf1 a ~all", "v=spf1 mx ~all"]), beside(&[])), (None, None, None));
}

#[test]
fn an_spf_record_that_does_not_let_us_send_or_a_second_one_is_wrong() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("example.org", Kind::Txt, &["v=spf1 -all"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Spf), State::Wrong("v=spf1 -all".to_string()));

    dns.set("example.org", Kind::Txt, &["v=spf1 mx ~all", "v=spf1 include:other.example.net ~all"]);
    verify(&dns, &mut records);
    match state_of(&records, Role::Spf) {
        State::Wrong(text) => assert!(text.starts_with("more than one SPF record"), "{text}"),
        other => panic!("{other:?}"),
    }

    dns.set("example.org", Kind::Txt, &["unrelated text"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Spf), State::Missing);
}

#[test]
fn a_dkim_record_is_right_when_its_key_is_the_one_the_server_made() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    // the provider may have split or spaced the key; the key itself is what counts
    dns.set("rsa1._domainkey.example.org", Kind::Txt, &["v=DKIM1; k=rsa; p=MIIB IjAN Bgkq"]);
    dns.set("ed1._domainkey.example.org", Kind::Txt, &["v=DKIM1; k=ed25519; p=OTHERKEY"]);
    verify(&dns, &mut records);
    let states: Vec<State> = records.iter().filter(|r| r.role == Role::Dkim).map(|r| r.state.clone()).collect();
    assert_eq!(states, vec![State::Found, State::Wrong("v=DKIM1; k=ed25519; p=OTHERKEY".to_string())]);
    dns.set("ed1._domainkey.example.org", Kind::Txt, &["something else"]);
    verify(&dns, &mut records);
    assert_eq!(records.iter().rfind(|r| r.role == Role::Dkim).unwrap().state, State::Missing);
}

#[test]
fn the_key_of_a_dkim_record_is_read_with_its_spaces_and_quotes_taken_out() {
    assert_eq!(dkim_public_key("v=DKIM1; k=rsa; p=AB CD\"EF").as_deref(), Some("ABCDEF"));
    assert_eq!(dkim_public_key("v=DKIM1;k=rsa;P=XY").as_deref(), Some("XY"));
    assert_eq!(dkim_public_key("v=DKIM1; k=rsa"), None);
}

#[test]
fn any_dmarc_policy_and_any_report_address_count_as_found() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("_dmarc.example.org", Kind::Txt, &["v=DMARC1; p=reject; rua=mailto:dmarc@elsewhere.example"]);
    dns.set("_smtp._tls.example.org", Kind::Txt, &["v=TLSRPTv1; rua=mailto:tls@elsewhere.example"]);
    verify(&dns, &mut records);
    assert_eq!(state_of(&records, Role::Dmarc), State::Found);
    assert_eq!(state_of(&records, Role::TlsReport), State::Found);
}

/// Counts what is asked.
struct Counting {
    inner: StaticDns,
    asked: Mutex<Vec<(String, Kind)>>,
}

impl DnsLookup for Counting {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        self.asked.lock().unwrap().push((name.to_string(), kind));
        self.inner.lookup(name, kind)
    }
}

#[test]
fn a_name_and_type_is_asked_once_however_many_records_share_it() {
    let mut records = page_records("docs.example.org", &["198.51.100.1".to_string(), "198.51.100.2".to_string()]);
    let counting = Counting {
        inner: StaticDns::new().with("docs.example.org", Kind::A, &["198.51.100.2"]),
        asked: Mutex::new(Vec::new()),
    };
    verify(&counting, &mut records);
    assert_eq!(counting.asked.lock().unwrap().len(), 1);
    // the first server's address is not there yet; the second's is, and that is not "wrong"
    assert_eq!(records[0].state, State::Missing);
    assert_eq!(records[1].state, State::Found);
}

#[test]
fn a_page_on_two_servers_has_one_address_record_per_server_and_never_a_cname() {
    let records = page_records(" Docs.Example.org. ", &["198.51.100.1".to_string(), "".to_string(), "2001:db8::2".to_string()]);
    assert_eq!(records.len(), 2);
    assert_eq!((records[0].kind, records[0].fqdn.as_str(), records[0].value.as_str()), (Kind::A, "docs.example.org", "198.51.100.1"));
    assert_eq!(records[1].kind, Kind::Aaaa);
    assert!(records.iter().all(|r| r.need == Need::Required && r.ttl == 300));
}

#[test]
fn the_checklist_gives_the_mx_priority_and_host_apart() {
    let rows = checklist(&mail_records(&spec()));
    let mx = rows.iter().find(|r| r.kind == "MX").unwrap();
    assert_eq!((mx.priority, mx.value.as_str(), mx.name.as_str()), (Some(10), "mail.example.org", "@"));
    let a = &rows[0];
    assert_eq!((a.kind, a.priority, a.value.as_str()), ("A", None, "203.0.113.7"));
    // a service record has its priority apart too, and the weight, the port and the target together
    let imaps = rows.iter().find(|r| r.name == "_imaps._tcp").unwrap();
    assert_eq!((imaps.kind, imaps.priority, imaps.value.as_str()), ("SRV", Some(0), "1 993 mail.example.org"));
    let alias = rows.iter().find(|r| r.name == "autoconfig").unwrap();
    assert_eq!((alias.kind, alias.priority, alias.value.as_str()), ("CNAME", None, "mail.example.org"));
}

#[test]
fn a_long_txt_value_is_written_as_strings_of_at_most_255_bytes() {
    let value = format!("v=DKIM1; k=rsa; p={}", "A".repeat(400));
    let quoted = quote_txt(&value);
    let pieces: Vec<&str> = quoted.split("\" \"").collect();
    assert_eq!(pieces.len(), 2);
    assert!(pieces[0].trim_start_matches('"').len() <= 255);
    assert!(quoted.starts_with('"') && quoted.ends_with('"'));
    assert_eq!(quote_txt("say \"hi\""), "\"say \\\"hi\\\"\"");
}

#[test]
fn the_zone_text_has_one_line_per_record() {
    let text = zone_text(&mail_records(&spec()));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 11);
    assert_eq!(lines[0], "mail 3600 IN A 203.0.113.7");
    assert_eq!(lines[1], "@ 3600 IN MX 10 mail.example.org");
    assert_eq!(lines[2], "@ 3600 IN TXT \"v=spf1 mx ~all\"");
}

#[test]
fn a_dmarc_policy_is_read_from_its_word() {
    assert_eq!(DmarcPolicy::parse(" Reject "), Some(DmarcPolicy::Reject));
    assert_eq!(DmarcPolicy::parse("none"), Some(DmarcPolicy::None));
    assert_eq!(DmarcPolicy::parse("strict"), None);
}

#[test]
fn two_dmarc_records_are_wrong_because_a_receiver_then_reads_none_of_them() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("_dmarc.example.org", Kind::Txt, &["v=DMARC1; p=none", "v=DMARC1; p=quarantine"]);
    dns.set("_smtp._tls.example.org", Kind::Txt, &["v=TLSRPTv1; rua=mailto:a@example.org", "v=TLSRPTv1; rua=mailto:b@example.org"]);
    verify(&dns, &mut records);
    assert!(matches!(state_of(&records, Role::Dmarc), State::Wrong(text) if text.starts_with("more than one DMARC record")));
    assert!(matches!(state_of(&records, Role::TlsReport), State::Wrong(text) if text.starts_with("more than one TLS report record")));
}

#[test]
fn nothing_in_the_way_when_the_zone_is_empty_or_already_holds_our_records() {
    let records = mail_records(&spec());
    assert_eq!(conflicts(&StaticDns::new(), &records), Default::default());
    assert_eq!(conflicts(&dns_with_everything(&records), &records), Default::default());
}

#[test]
fn an_old_dmarc_record_with_another_policy_is_a_conflict_with_what_is_there_and_what_comes() {
    let records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("_dmarc.example.org", Kind::Txt, &["v=DMARC1; p=reject"]);
    let scan = conflicts(&dns, &records);
    assert_eq!(scan.found.len(), 1, "{scan:?}");
    let conflict = &scan.found[0];
    assert_eq!((conflict.role, conflict.fqdn.as_str(), conflict.kind), (Role::Dmarc, "_dmarc.example.org", Kind::Txt));
    assert_eq!(conflict.existing, vec!["v=DMARC1; p=reject".to_string()]);
    let words = conflict.words();
    assert_eq!(words.key, "azworkspace-conflict-dmarc");
    assert_eq!(words.get("found"), Some("v=DMARC1; p=reject"));
}

#[test]
fn the_same_text_with_other_spaces_or_quotes_is_no_conflict() {
    let records = mail_records(&spec());
    let ours = records.iter().find(|r| r.role == Role::Dmarc).unwrap().value.clone();
    let mut dns = dns_with_everything(&records);
    dns.set("_dmarc.example.org", Kind::Txt, &[format!("\"{}\"", ours.replace("; ", ";")).as_str()]);
    assert_eq!(conflicts(&dns, &records), Default::default());
}

#[test]
fn another_mail_exchanger_another_address_and_another_key_are_conflicts_and_spf_is_not() {
    let records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("example.org", Kind::Mx, &["10 old-mail.example.net"]);
    dns.set("mail.example.org", Kind::A, &["198.51.100.9"]);
    dns.set("rsa1._domainkey.example.org", Kind::Txt, &["v=DKIM1; k=rsa; p=OTHERKEY"]);
    dns.set("example.org", Kind::Txt, &["v=spf1 include:_spf.example.net ~all"]);
    let scan = conflicts(&dns, &records);
    let mut roles: Vec<Role> = scan.found.iter().map(|c| c.role).collect();
    roles.sort_by_key(|r| format!("{r:?}"));
    assert_eq!(roles, vec![Role::Address, Role::Dkim, Role::MailExchanger]);
    assert!(scan.could_not_ask.is_empty());
}

#[test]
fn the_other_servers_address_at_a_shared_name_is_no_conflict() {
    let mut two = page_records("docs.example.org", &["203.0.113.7".to_string(), "203.0.113.8".to_string()]);
    let mut dns = StaticDns::new();
    dns.set("docs.example.org", Kind::A, &["203.0.113.8"]);
    assert_eq!(conflicts(&dns, &two), Default::default());
    dns.set("docs.example.org", Kind::A, &["203.0.113.8", "192.0.2.50"]);
    let scan = conflicts(&dns, &two);
    assert_eq!(scan.found.len(), 1, "one row for the name, not one per record: {scan:?}");
    two.clear();
    assert_eq!(conflicts(&dns, &two), Default::default());
}

#[test]
fn a_name_dns_cannot_be_asked_about_is_said_so_once_and_is_no_conflict() {
    let records = mail_records(&spec());
    let mut down = StaticDns::new();
    down.down = true;
    let scan = conflicts(&down, &records);
    assert!(scan.found.is_empty());
    assert!(!scan.could_not_ask.is_empty());
    let mut names = scan.could_not_ask.clone();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), scan.could_not_ask.len(), "{:?}", scan.could_not_ask);
}

fn clients(records: &[Expected]) -> Vec<&Expected> {
    records.iter().filter(|r| matches!(r.role, Role::Alias | Role::Service)).collect()
}

#[test]
fn the_names_a_mail_program_asks_are_found_when_they_point_to_the_mail_host() {
    let mut records = mail_records(&spec());
    verify(&dns_with_everything(&records), &mut records);
    assert!(clients(&records).iter().all(|r| r.state == State::Found), "{:?}", clients(&records));
    // the names are advised: a domain without them is still ready
    let mut dns = dns_with_everything(&records);
    for name in ["autoconfig", "autodiscover"] {
        dns.set(&format!("{name}.example.org"), Kind::Cname, &[]);
    }
    for name in ["_imaps._tcp", "_submissions._tcp"] {
        dns.set(&format!("{name}.example.org"), Kind::Srv, &[]);
    }
    let mut records = mail_records(&spec());
    verify(&dns, &mut records);
    assert!(clients(&records).iter().all(|r| r.state == State::Missing));
    assert!(clients(&records).iter().all(|r| r.need == Need::Advised));
    assert!(required_ready(&records), "the three required rows decide, not these");
    assert_eq!(counts(&records).required_total, 3);
}

#[test]
fn an_alias_that_points_somewhere_else_is_wrong_and_names_what_it_points_to() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("autoconfig.example.org", Kind::Cname, &["other.example.net"]);
    verify(&dns, &mut records);
    let alias = records.iter().find(|r| r.name == "autoconfig").unwrap();
    assert_eq!(alias.state, State::Wrong("other.example.net".to_string()));
    let ok = records.iter().find(|r| r.name == "autodiscover").unwrap();
    assert_eq!(ok.state, State::Found);
}

#[test]
fn a_service_record_whose_data_cannot_be_read_counts_as_found_and_one_with_data_is_compared() {
    let mut records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    // microdns 0.2 says only that an SRV record is there
    dns.set("_imaps._tcp.example.org", Kind::Srv, &[SRV_PRESENT]);
    // a lookup that gives the data: the port and the target must be ours
    dns.set("_submissions._tcp.example.org", Kind::Srv, &["0 1 587 mail.example.org"]);
    verify(&dns, &mut records);
    let state = |name: &str| records.iter().find(|r| r.name == name).unwrap().state.clone();
    assert_eq!(state("_imaps._tcp"), State::Found);
    assert_eq!(state("_submissions._tcp"), State::Wrong("0 1 587 mail.example.org".to_string()));
    // the same data with the target written with a trailing dot and in capitals is ours
    let mut again = mail_records(&spec());
    let mut dns = dns_with_everything(&again);
    dns.set("_submissions._tcp.example.org", Kind::Srv, &["0 1 465 MAIL.example.org."]);
    verify(&dns, &mut again);
    assert_eq!(again.iter().find(|r| r.name == "_submissions._tcp").unwrap().state, State::Found);
}

#[test]
fn a_service_record_that_is_there_is_no_conflict_and_an_alias_to_another_host_is() {
    let records = mail_records(&spec());
    let mut dns = dns_with_everything(&records);
    dns.set("_imaps._tcp.example.org", Kind::Srv, &[SRV_PRESENT]);
    assert!(conflicts(&dns, &records).found.is_empty(), "{:?}", conflicts(&dns, &records).found);
    dns.set("autodiscover.example.org", Kind::Cname, &["autodiscover.outlook.com"]);
    let scan = conflicts(&dns, &records);
    assert_eq!(scan.found.len(), 1);
    assert_eq!(scan.found[0].role, Role::Alias);
    assert_eq!(scan.found[0].words().key, "azworkspace-conflict-alias");
    assert_eq!(scan.found[0].existing, vec!["autodiscover.outlook.com".to_string()]);
}

#[test]
fn the_template_of_the_mail_writes_every_name_a_mail_program_asks() {
    let json: serde_json::Value = serde_json::from_str(Service::MailStalwart.template()).unwrap();
    let records = json["records"].as_array().unwrap();
    for name in ["autoconfig", "autodiscover"] {
        let found = records.iter().any(|r| r["type"] == "CNAME" && r["host"] == name && r["pointsTo"] == "mail.%fqdn%");
        assert!(found, "no CNAME for {name} in the template");
    }
    for (service, port) in [("_imaps", 993), ("_submissions", 465)] {
        let found = records.iter().any(|r| {
            r["type"] == "SRV" && r["service"] == service && r["protocol"] == "_tcp" && r["name"] == "@" && r["target"] == "mail.%fqdn%" && r["port"] == port && r["priority"] == 0 && r["weight"] == 1
        });
        assert!(found, "no SRV for {service} in the template");
    }
    // and the rows of the app agree with the template about the ports
    let rows = mail_records(&spec());
    for row in rows.iter().filter(|r| r.role == Role::Service) {
        let port: u64 = row.value.split_whitespace().nth(2).unwrap().parse().unwrap();
        assert!(records.iter().any(|r| r["type"] == "SRV" && r["port"] == port), "{}", row.value);
    }
}
