//! The Advanced page: the rows and their dots, the copy texts, the zone-file text, the conflict
//! rows, the reverse name, and the choice of who is asked.

use crate::{
    advanced::{advanced, bind_zone, check_ptr, copy_all_text, relative_name, zone_file_name, AdvancedRequest, Dot, PtrSpec, RowKind, AUTO_CHECK_SECS},
    dns::{Kind, StaticDns},
    dns_records::{mail_records, page_records, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec, Need, Role, State},
    dns_writer::Wanted,
    zone_net::CheckSource,
    zone_net_tests::{addr, entry, spec, zone_with, StaticNet},
};

fn request(source: CheckSource) -> AdvancedRequest {
    AdvancedRequest { zone: "example.org".to_string(), records: mail_records(&spec()), source, ptr: None }
}

fn net_with(zone: StaticDns) -> StaticNet {
    let mut net = StaticNet::new();
    net.delegation = Ok(vec![entry("ns1.example.org", "192.0.2.1:53")]);
    net.servers.insert(addr("192.0.2.1:53"), zone);
    net
}

#[test]
fn a_zone_with_every_line_is_all_green_and_ready() {
    let records = mail_records(&spec());
    let view = advanced(&net_with(zone_with(&records)), &request(CheckSource::ZoneServers), 1_000);
    assert_eq!(view.zone, "example.org");
    assert_eq!(view.rows.len(), records.len());
    assert!(view.rows.iter().all(|r| r.dot == Dot::Green), "{:?}", view.rows.iter().map(|r| r.dot).collect::<Vec<_>>());
    assert!(view.ready);
    assert_eq!(view.counts.found, records.len());
    assert_eq!(view.summary.key, "azworkspace-adv-summary");
    assert_eq!(view.summary.get("found"), Some("11"));
    assert_eq!(view.summary.get("total"), Some("11"));
    assert_eq!(view.checked_at, 1_000);
    assert_eq!(view.next_check_secs, AUTO_CHECK_SECS);
    assert_eq!(view.servers.len(), 1);
    assert_eq!(view.servers[0].host, "ns1.example.org");
    assert!(view.problem.is_none());
}

#[test]
fn a_row_has_the_name_a_providers_form_wants_and_what_each_copy_button_copies() {
    let records = mail_records(&spec());
    let view = advanced(&net_with(zone_with(&records)), &request(CheckSource::ZoneServers), 0);
    let by = |role: Role| view.rows.iter().find(|r| r.role == Some(role)).unwrap();
    let mx = by(Role::MailExchanger);
    assert_eq!((mx.name.as_str(), mx.type_label, mx.priority), ("@", "MX", Some(10)));
    assert_eq!(mx.value, "10 mail.example.org");
    assert_eq!(mx.copy_value, "mail.example.org", "the priority has a field of its own");
    assert_eq!(mx.copy_name, "@");
    let a = by(Role::Address);
    assert_eq!((a.name.as_str(), a.type_label, a.copy_value.as_str()), ("mail", "A", "203.0.113.7"));
    let dkim: Vec<_> = view.rows.iter().filter(|r| r.role == Some(Role::Dkim)).collect();
    assert_eq!(dkim.len(), 2);
    assert_eq!(dkim[0].copy_name, "v1-rsa._domainkey");
    assert!(dkim[0].copy_value.starts_with("v=DKIM1; k=rsa;"));
    assert_eq!(by(Role::Spf).need, Need::Required);
    assert_eq!(by(Role::Dmarc).need, Need::Advised);
}

#[test]
fn a_missing_required_line_is_red_a_missing_advised_line_is_yellow_and_the_page_is_not_ready() {
    let records = mail_records(&spec());
    let mut zone = zone_with(&records);
    zone.set("example.org", Kind::Mx, &[]);
    zone.set("_dmarc.example.org", Kind::Txt, &[]);
    let view = advanced(&net_with(zone), &request(CheckSource::ZoneServers), 0);
    let by = |role: Role| view.rows.iter().find(|r| r.role == Some(role)).unwrap();
    assert_eq!(by(Role::MailExchanger).dot, Dot::Red);
    assert_eq!(by(Role::MailExchanger).state.key, "azworkspace-adv-state-missing");
    assert_eq!(by(Role::Dmarc).dot, Dot::Yellow);
    assert_eq!(by(Role::Address).dot, Dot::Green);
    assert!(!view.ready);
    assert_eq!(view.counts.found, 9);
}

#[test]
fn when_the_zone_cannot_be_asked_every_row_is_grey_and_the_problem_is_said() {
    let mut net = StaticNet::new();
    net.delegation = Err(crate::words::Words::new("azworkspace-zone-not-delegated").arg("zone", "example.org"));
    let view = advanced(&net, &request(CheckSource::ZoneServers), 0);
    assert!(view.rows.iter().all(|r| r.dot == Dot::Grey && r.state.key == "azworkspace-adv-state-could-not-ask"));
    assert_eq!(view.problem.unwrap().key, "azworkspace-zone-not-delegated");
    assert!(!view.ready);
    // the texts to copy are there all the same: the user can paste them into the zone
    assert!(view.zone_text.starts_with("$ORIGIN example.org."));
    assert_eq!(view.copy_all.lines().count(), 11);
}

#[test]
fn a_different_line_in_the_way_is_shown_with_the_old_and_the_new_line() {
    let records = mail_records(&spec());
    let mut zone = zone_with(&records);
    zone.set("mail.example.org", Kind::A, &["198.51.100.9"]);
    zone.set("example.org", Kind::Mx, &["10 other.example.net"]);
    let view = advanced(&net_with(zone), &request(CheckSource::ZoneServers), 0);
    let a = view.rows.iter().find(|r| r.role == Some(Role::Address)).unwrap();
    assert_eq!(a.state.key, "azworkspace-adv-state-needs-change");
    assert_eq!(a.old_lines, vec!["198.51.100.9".to_string()]);
    assert_eq!(a.new_line.as_deref(), Some("203.0.113.7"));
    assert_eq!(a.dot, Dot::Red, "a required line that is wrong");
    let mx = view.rows.iter().find(|r| r.role == Some(Role::MailExchanger)).unwrap();
    assert_eq!(mx.state.key, "azworkspace-adv-state-needs-change");
    assert_eq!(mx.old_lines, vec!["10 other.example.net".to_string()]);
    // a row that is right shows no old line
    let spf = view.rows.iter().find(|r| r.role == Some(Role::Spf)).unwrap();
    assert!(spf.old_lines.is_empty() && spf.new_line.is_none());
}

#[test]
fn a_wrong_line_that_nothing_replaces_says_what_is_there() {
    let records = mail_records(&spec());
    let mut zone = zone_with(&records);
    zone.set("example.org", Kind::Txt, &["v=spf1 -all"]);
    let view = advanced(&net_with(zone), &request(CheckSource::ZoneServers), 0);
    let spf = view.rows.iter().find(|r| r.role == Some(Role::Spf)).unwrap();
    assert_eq!(spf.state.key, "azworkspace-adv-state-wrong");
    assert_eq!(spf.state.get("found"), Some("v=spf1 -all"));
    assert_eq!(spf.dot, Dot::Red);
}

#[test]
fn copy_all_is_one_line_per_record_with_tabs() {
    let records = mail_records(&spec());
    let text = copy_all_text("example.org", &records);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), records.len());
    assert!(lines.contains(&"@\tMX\t3600\t10 mail.example.org"));
    assert!(lines.contains(&"mail\tA\t3600\t203.0.113.7"));
    assert!(lines.contains(&"_dmarc\tTXT\t3600\tv=DMARC1; p=none; rua=mailto:postmaster@example.org"));
    assert!(lines.iter().all(|l| l.split('\t').count() == 4));
    assert!(text.ends_with('\n'));
}

#[test]
fn the_zone_text_has_the_origin_trailing_dots_and_quoted_text() {
    let text = bind_zone("Example.org.", &mail_records(&spec()));
    assert!(text.starts_with("$ORIGIN example.org.\n$TTL 3600\n"), "{text}");
    assert!(text.contains("\n@ 3600 IN MX 10 mail.example.org.\n"), "{text}");
    assert!(text.contains("\nmail 3600 IN A 203.0.113.7\n"));
    assert!(text.contains("\n@ 3600 IN TXT \"v=spf1 mx ~all\"\n"));
    assert!(text.contains("\n_dmarc 3600 IN TXT \"v=DMARC1; p=none; rua=mailto:postmaster@example.org\"\n"));
    // the names for mail programs: an alias and the two service records, with the dot after the target
    assert!(text.contains("\nautoconfig 3600 IN CNAME mail.example.org.\n"), "{text}");
    assert!(text.contains("\nautodiscover 3600 IN CNAME mail.example.org.\n"), "{text}");
    assert!(text.contains("\n_imaps._tcp 3600 IN SRV 0 1 993 mail.example.org.\n"), "{text}");
    assert!(text.contains("\n_submissions._tcp 3600 IN SRV 0 1 465 mail.example.org.\n"), "{text}");
}

#[test]
fn a_service_row_has_its_priority_apart_and_the_rest_to_copy() {
    let records = mail_records(&spec());
    let view = advanced(&net_with(zone_with(&records)), &request(CheckSource::ZoneServers), 0);
    let row = view.rows.iter().find(|r| r.type_label == "SRV" && r.name == "_imaps._tcp").unwrap();
    assert_eq!((row.priority, row.copy_value.as_str(), row.fqdn.as_str()), (Some(0), "1 993 mail.example.org", "_imaps._tcp.example.org"));
    assert_eq!(row.need, Need::Advised);
    let alias = view.rows.iter().find(|r| r.type_label == "CNAME" && r.name == "autoconfig").unwrap();
    assert_eq!((alias.priority, alias.copy_value.as_str()), (None, "mail.example.org"));
}

#[test]
fn a_long_txt_value_is_cut_into_strings_of_at_most_255_bytes_and_nothing_is_lost() {
    let key = "A".repeat(720);
    let spec = MailSpec {
        domain: "example.org".to_string(),
        server_ip: None,
        dkim: vec![DkimKey { selector: "s1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: key.clone() }],
        dmarc: DmarcPolicy::None,
    };
    let records = mail_records(&spec);
    let text = bind_zone("example.org", &records);
    let line = text.lines().find(|l| l.starts_with("s1._domainkey ")).unwrap();
    let value = line.split(" IN TXT ").nth(1).unwrap();
    let pieces: Vec<&str> = value.split("\" \"").map(|p| p.trim_matches('"')).collect();
    assert!(pieces.len() >= 3, "{} pieces", pieces.len());
    assert!(pieces.iter().all(|p| p.len() <= 255), "{:?}", pieces.iter().map(|p| p.len()).collect::<Vec<_>>());
    let joined: String = pieces.concat();
    assert_eq!(joined, format!("v=DKIM1; k=rsa; h=sha256; p={key}"));
}

#[test]
fn the_names_of_a_page_are_relative_to_the_zone_and_a_name_outside_it_has_a_dot() {
    let page = page_records("docs.example.org", &["203.0.113.7".to_string(), "2001:db8::7".to_string()]);
    let text = bind_zone("example.org", &page);
    assert!(text.contains("\ndocs 300 IN A 203.0.113.7\n"), "{text}");
    assert!(text.contains("\ndocs 300 IN AAAA 2001:db8::7\n"));
    let apex = page_records("example.org", &["203.0.113.7".to_string()]);
    assert!(bind_zone("example.org", &apex).contains("\n@ 300 IN A 203.0.113.7\n"));
    let outside = page_records("other.example.net", &["203.0.113.7".to_string()]);
    assert!(bind_zone("example.org", &outside).contains("\nother.example.net. 300 IN A 203.0.113.7\n"));
    assert_eq!(relative_name("example.org", "docs.example.org"), "docs");
    assert_eq!(relative_name("example.org", "a.b.example.org"), "a.b");
    assert_eq!(relative_name("example.org", "EXAMPLE.org."), "@");
    assert_eq!(relative_name("example.org", "notexample.org"), "notexample.org");
    assert_eq!(relative_name("example.org", "other.net"), "other.net");
}

#[test]
fn the_file_name_keeps_only_what_a_file_name_can_hold() {
    assert_eq!(zone_file_name("Example.ORG."), "example.org.zone");
    assert_eq!(zone_file_name("../../etc/passwd"), "etcpasswd.zone");
    assert_eq!(zone_file_name("a b/c\\d.org"), "abcd.org.zone");
    assert_eq!(zone_file_name(""), "zone.txt");
    assert_eq!(zone_file_name("///"), "zone.txt");
}

#[test]
fn the_reverse_name_is_a_yellow_row_with_the_exact_line_for_the_server_company() {
    let records = mail_records(&spec());
    let mut net = net_with(zone_with(&records));
    net.public_list = vec![entry("1.1.1.1", "1.1.1.1:53")];
    let mut req = request(CheckSource::ZoneServers);
    req.ptr = Some(PtrSpec::new("203.0.113.7", "Mail.Example.org."));
    // the world has no reverse name yet
    net.resolvers.insert(addr("1.1.1.1:53"), StaticDns::new());
    let view = advanced(&net, &req, 0);
    let ptr = view.rows.last().unwrap();
    assert_eq!(ptr.kind, RowKind::Reverse);
    assert_eq!(ptr.dot, Dot::Yellow);
    assert_eq!(ptr.state.key, "azworkspace-adv-ptr-set-at-server-company");
    assert_eq!(ptr.exact_line.as_deref(), Some("7.113.0.203.in-addr.arpa. IN PTR mail.example.org."));
    assert_eq!(ptr.name, "7.113.0.203.in-addr.arpa");
    assert!(view.ready, "the reverse name never holds the page back");
    assert_eq!(view.counts.total, records.len(), "it is not a line of the zone");
    assert!(!view.copy_all.contains("in-addr.arpa") && !view.zone_text.contains("in-addr.arpa"));
    // the server company sets it: green
    net.resolvers.insert(addr("1.1.1.1:53"), StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["mail.example.org"]));
    assert_eq!(advanced(&net, &req, 0).rows.last().unwrap().dot, Dot::Green);
    // it names another host: yellow, and it says which
    net.resolvers.insert(addr("1.1.1.1:53"), StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["static.hoster.example"]));
    let view = advanced(&net, &req, 0);
    assert_eq!(view.rows.last().unwrap().state.key, "azworkspace-adv-ptr-wrong");
    assert_eq!(view.rows.last().unwrap().dot, Dot::Yellow);
}

#[test]
fn the_reverse_name_of_an_ipv6_address_and_of_text_that_is_no_address() {
    let ptr = PtrSpec::new("2001:db8::7", "mail.example.org");
    let name = ptr.reverse_name().unwrap();
    assert!(name.ends_with(".ip6.arpa") && name.starts_with("7.0.0.0."), "{name}");
    assert_eq!(PtrSpec::new("not an address", "mail.example.org").reverse_name(), None);
    assert_eq!(PtrSpec::new("not an address", "mail.example.org").line(), None);
    let mut broken = PtrSpec::new("not an address", "mail.example.org");
    check_ptr(&StaticDns::new(), &mut broken);
    assert_eq!(broken.state, State::CouldNotAsk);
    let mut down = StaticDns::new();
    down.down = true;
    let mut ptr = PtrSpec::new("203.0.113.7", "mail.example.org");
    check_ptr(&down, &mut ptr);
    assert_eq!(ptr.state, State::CouldNotAsk);
}

#[test]
fn the_choice_of_who_is_asked_changes_what_the_rows_say() {
    let records = mail_records(&spec());
    let mut net = net_with(zone_with(&records));
    net.public_list = vec![entry("1.1.1.1", "1.1.1.1:53"), entry("9.9.9.9", "9.9.9.9:53")];
    // the first public resolver has the lines, the second has a stale cache
    net.resolvers.insert(addr("1.1.1.1:53"), zone_with(&records));
    net.resolvers.insert(addr("9.9.9.9:53"), StaticDns::new());
    let public = advanced(&net, &request(CheckSource::PublicResolvers), 0);
    assert_eq!(public.servers.len(), 2);
    assert!(public.rows.iter().all(|r| r.dot == Dot::Red || r.dot == Dot::Yellow), "one resolver does not have them yet");
    let named = advanced(&net, &request(CheckSource::Named(vec![addr("192.0.2.1:53")])), 0);
    assert!(named.rows.iter().all(|r| r.dot == Dot::Green));
    assert_eq!(named.source, CheckSource::Named(vec![addr("192.0.2.1:53")]));
}

#[test]
fn a_request_can_be_made_from_what_a_writer_would_write() {
    let wanted = Wanted::mail(&spec());
    let req = AdvancedRequest::from_wanted(&wanted, CheckSource::ZoneServers);
    assert_eq!(req.zone, "example.org");
    assert_eq!(req.records, wanted.records);
    assert!(req.ptr.is_none());
}
