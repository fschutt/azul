use super::*;
use crate::{dns::StaticDns, record::Header};

fn session() -> MoveSession {
    MoveSession {
        header: Header::plain(RecordKind::File, MOVE_VERSION),
        domain: "example.org".to_string(),
        account_id: "a".repeat(32),
        zone_id: "b".repeat(32),
        zone_status: "pending".to_string(),
        new_name_servers: vec!["matteo.ns.cloudflare.com".to_string(), "ruth.ns.cloudflare.com".to_string()],
        old_name_servers: vec!["ns1.old-host.example".to_string(), "ns2.old-host.example".to_string()],
        step: Step::Copy,
        found: Vec::new(),
        pasted: Vec::new(),
        cannot: Vec::new(),
        refused: Vec::new(),
        started_at: 1_000,
        switched_at: None,
        last_activation_check: None,
        last_zone_poll: None,
    }
}

fn line(name: &str, kind: &str, value: &str) -> ZoneRecord {
    ZoneRecord { name: name.to_string(), ttl: None, kind: kind.to_string(), value: value.to_string(), alias: false }
}

fn held(kind: &str, name: &str, content: &str, priority: Option<u16>, comment: Option<&str>) -> CfRecord {
    CfRecord { id: format!("{kind}{name}{content}"), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 1, priority, proxied: false, comment: comment.map(str::to_string) }
}

fn row<'a>(review: &'a Review, name: &str, kind: &str, old: &str) -> &'a Row {
    review.rows.iter().find(|r| r.name == name && r.kind == kind && r.old == old).unwrap_or_else(|| panic!("no row {name} {kind} {old}: {:?}", review.rows))
}

#[test]
fn values_are_compared_in_one_form() {
    assert_eq!(canon("A", "203.0.113.7"), canon("A", " 203.0.113.7 "));
    assert_eq!(canon("AAAA", "2001:DB8:0:0:0:0:0:7"), canon("AAAA", "2001:db8::7"));
    assert_eq!(canon("CNAME", "Target.Example.ORG."), "target.example.org");
    assert_eq!(canon("MX", "10   Mail.Example.org."), "10 mail.example.org");
    assert_eq!(canon("SRV", "0 1 587 Mail.example.org."), "0 1 587 mail.example.org");
    assert_eq!(canon("CAA", "0 ISSUE \"letsencrypt.org\""), canon("CAA", "0 issue letsencrypt.org"));
    assert_eq!(canon("TXT", "v=spf1 mx ~all"), "v=spf1 mx ~all");
}

#[test]
fn what_cloudflare_holds_is_read_in_the_form_of_the_file() {
    assert_eq!(cloudflare_value(&held("MX", "example.org", "mail.example.org", Some(10), None)), "10 mail.example.org");
    assert_eq!(cloudflare_value(&held("SRV", "_imap._tcp.example.org", "1 993 mail.example.org", Some(0), None)), "0 1 993 mail.example.org");
    assert_eq!(cloudflare_value(&held("TXT", "example.org", "\"v=spf1 \" \"mx ~all\"", None, None)), "v=spf1 mx ~all");
    assert_eq!(cloudflare_value(&held("A", "example.org", "203.0.113.7", None, None)), "203.0.113.7");
}

#[test]
fn a_line_cloudflare_holds_is_copied_and_one_it_does_not_is_to_copy() {
    let mut s = session();
    s.found = vec![line("example.org", "A", "203.0.113.7"), line("example.org", "MX", "10 mail.example.org"), line("_dmarc.example.org", "TXT", "v=DMARC1; p=none")];
    let review = review_of(&s, &[held("A", "example.org", "203.0.113.7", None, None), held("MX", "example.org", "mail.example.org", Some(10), None)]);
    assert_eq!(row(&review, "example.org", "A", "203.0.113.7").state, RowState::Copied);
    assert_eq!(row(&review, "example.org", "MX", "10 mail.example.org").state, RowState::Copied);
    assert_eq!(row(&review, "_dmarc.example.org", "TXT", "v=DMARC1; p=none").state, RowState::ToCopy);
    assert_eq!(review.count(RowState::ToCopy), 1);
    assert_eq!(review.to_copy().len(), 1);
}

#[test]
fn another_value_where_only_one_fits_is_different_and_a_name_that_may_hold_several_is_to_copy() {
    let mut s = session();
    s.found = vec![
        line("www.example.org", "CNAME", "example.org"),
        line("example.org", "TXT", "v=spf1 mx ~all"),
        line("example.org", "TXT", "site-verification=abc"),
        line("example.org", "A", "203.0.113.7"),
        line("example.org", "MX", "20 backup.example.org"),
    ];
    let cloudflare = [
        held("CNAME", "www.example.org", "other.example.net", None, None),
        held("TXT", "example.org", "\"v=spf1 a ~all\"", None, None),
        held("A", "example.org", "198.51.100.1", None, None),
        held("MX", "example.org", "mail.example.org", Some(10), None),
        held("MX", "example.org", "backup.example.org", Some(20), None),
    ];
    let review = review_of(&s, &cloudflare);
    assert_eq!(row(&review, "www.example.org", "CNAME", "example.org").state, RowState::Different);
    assert_eq!(row(&review, "example.org", "TXT", "v=spf1 mx ~all").state, RowState::Different, "two SPF texts are not one SPF text");
    assert_eq!(row(&review, "example.org", "TXT", "site-verification=abc").state, RowState::ToCopy, "another text is added next to the others");
    assert_eq!(row(&review, "example.org", "A", "203.0.113.7").state, RowState::Different, "Cloudflare holds only another address");
    assert_eq!(row(&review, "example.org", "MX", "20 backup.example.org").state, RowState::Copied);
    let other = row(&review, "example.org", "MX", "");
    assert_eq!(other.state, RowState::OnlyCloudflare);
    assert_eq!(other.cloudflare, vec!["10 mail.example.org"]);
    assert_eq!(row(&review, "example.org", "A", "203.0.113.7").cloudflare, vec!["198.51.100.1"]);
}

#[test]
fn a_record_of_ours_is_not_a_line_only_cloudflare_holds() {
    let s = session();
    let review = review_of(&s, &[held("A", "mail.example.org", "203.0.113.7", None, Some("azlin")), held("A", "shop.example.org", "203.0.113.9", None, None)]);
    assert_eq!(review.rows.len(), 1);
    assert_eq!(review.rows[0].name, "shop.example.org");
    assert_eq!(review.rows[0].state, RowState::OnlyCloudflare);
}

#[test]
fn a_line_cloudflare_did_not_take_is_shown_as_one_that_cannot_be_copied() {
    let mut s = session();
    s.found = vec![line("example.org", "A", "203.0.113.7")];
    s.refused = vec![line("example.org", "A", "203.0.113.7")];
    let review = review_of(&s, &[]);
    let refused = row(&review, "example.org", "A", "203.0.113.7");
    assert_eq!(refused.state, RowState::CannotCopy);
    assert_eq!(refused.why, Some(CannotWhy::Refused));
    assert_eq!(review.count(RowState::ToCopy), 0, "it is not sent again until the user presses copy again");
}

#[test]
fn an_srv_line_the_scan_could_not_read_is_listed_until_the_file_or_cloudflare_has_it() {
    let mut s = session();
    s.cannot = vec![CannotCopy { name: "_imaps._tcp.example.org".to_string(), kind: "SRV".to_string(), why: CannotWhy::Unreadable, line: None }];
    let review = review_of(&s, &[]);
    assert_eq!(row(&review, "_imaps._tcp.example.org", "SRV", "").why, Some(CannotWhy::Unreadable));
    s.pasted = vec![line("_imaps._tcp.example.org", "SRV", "0 1 993 mail.example.org")];
    let review = review_of(&s, &[]);
    assert!(review.rows.iter().all(|r| r.why.is_none()), "the file brought the value: {:?}", review.rows);
    s.pasted.clear();
    let review = review_of(&s, &[held("SRV", "_imaps._tcp.example.org", "1 993 mail.example.org", Some(0), None)]);
    assert!(review.rows.iter().all(|r| r.state != RowState::CannotCopy), "Cloudflare's own scan found it");
}

#[test]
fn the_file_comes_first_and_a_line_in_both_is_one_row() {
    let mut s = session();
    s.found = vec![line("example.org", "MX", "10 Mail.example.org.")];
    s.pasted = vec![ZoneRecord { ttl: Some(600), ..line("example.org", "MX", "10 mail.example.org") }];
    let lines = s.old_lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].ttl, Some(600));
}

#[test]
fn the_table_has_the_apex_first_and_a_stable_order() {
    let mut s = session();
    s.found = vec![line("www.example.org", "CNAME", "example.org"), line("example.org", "TXT", "b"), line("example.org", "A", "203.0.113.7"), line("a.b.example.org", "A", "203.0.113.8")];
    let review = review_of(&s, &[]);
    let names: Vec<&str> = review.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, vec!["example.org", "example.org", "www.example.org", "a.b.example.org"]);
    assert_eq!(review.rows[0].kind, "A");
}

#[test]
fn the_switch_is_off_while_dnssec_is_on_and_while_lines_are_left_to_copy() {
    let mut s = session();
    s.found = vec![line("example.org", "A", "203.0.113.7")];
    let todo = review_of(&s, &[]);
    let done = review_of(&s, &[held("A", "example.org", "203.0.113.7", None, None)]);
    assert_eq!(ready_to_switch(&todo, &Dnssec::Off).unwrap_err().key, "azworkspace-move-not-copied");
    assert_eq!(ready_to_switch(&done, &Dnssec::On(1)).unwrap_err().key, "azworkspace-move-dnssec-on");
    assert_eq!(ready_to_switch(&todo, &Dnssec::On(2)).unwrap_err().key, "azworkspace-move-dnssec-on", "DNSSEC is said first");
    assert!(ready_to_switch(&done, &Dnssec::Off).is_ok());
    assert!(ready_to_switch(&done, &Dnssec::Unknown(Words::new("azworkspace-dns-unreachable"))).is_ok(), "no answer is no block");
    assert!(Dnssec::On(1).blocks() && !Dnssec::Off.blocks());
}

#[test]
fn a_session_goes_to_bytes_and_back_and_holds_no_token() {
    let mut s = session();
    s.found = vec![line("example.org", "A", "203.0.113.7")];
    s.cannot = vec![CannotCopy { name: "x.example.org".to_string(), kind: "URL".to_string(), why: CannotWhy::Redirect, line: Some(4) }];
    let bytes = s.to_bytes().unwrap();
    assert_eq!(MoveSession::from_bytes(&bytes).unwrap(), s);
    assert!(String::from_utf8_lossy(&bytes).contains("AZX3"), "the header of a file record");
    assert_eq!(MoveSession::from_bytes(b"not json").unwrap_err().key, "azworkspace-move-session-unreadable");
    let mut newer = s.clone();
    newer.header.fmt_ver = MOVE_VERSION + 1;
    assert_eq!(MoveSession::from_bytes(&newer.to_bytes().unwrap()).unwrap_err().key, "azworkspace-move-session-unreadable");
}

#[test]
fn go_back_names_the_old_servers_and_touches_nothing_else() {
    let mut s = session();
    let before = s.clone();
    let servers = go_back(&mut s);
    assert_eq!(servers, vec!["ns1.old-host.example", "ns2.old-host.example"]);
    assert_eq!(s.step, Step::GoneBack);
    assert_eq!(s.zone_id, before.zone_id);
}

#[test]
fn the_scan_asks_the_usual_names_and_only_the_usual_ones() {
    let tasks = tasks_of("example.org");
    let names: Vec<&str> = tasks.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names[0], "example.org");
    for wanted in ["www.example.org", "mail.example.org", "autoconfig.example.org", "autodiscover.example.org", "_dmarc.example.org", "default._domainkey.example.org", "selector2._domainkey.example.org", "_submission._tcp.example.org"] {
        assert!(names.contains(&wanted), "{wanted}");
    }
    assert_eq!(tasks.len(), 1 + SCAN_NAMES.len() + 1 + DKIM_SELECTORS.len() + SRV_NAMES.len());
    assert!(tasks[0].caa && !tasks[0].cname_first, "the apex may not be a CNAME and holds the CAA lines");
    assert!(tasks.iter().filter(|t| t.srv).all(|t| t.kinds.is_empty()));
}

struct Extra {
    caa: Vec<String>,
    srv: usize,
    down: bool,
}

impl ExtraLookup for Extra {
    fn caa(&self, _name: &str) -> Outcome<Vec<String>> {
        if self.down {
            return Err(Words::new("azworkspace-dns-unreachable"));
        }
        Ok(self.caa.clone())
    }

    fn count(&self, _name: &str, type_code: u16) -> Outcome<usize> {
        if self.down {
            return Err(Words::new("azworkspace-dns-unreachable"));
        }
        assert_eq!(type_code, SRV_TYPE);
        Ok(self.srv)
    }
}

#[test]
fn a_name_that_is_a_cname_is_one_line_and_nothing_else_is_asked() {
    let dns = StaticDns::new().with("www.example.org", Kind::Cname, &["example.org"]).with("www.example.org", Kind::A, &["203.0.113.7"]);
    let task = Task { name: "www.example.org".to_string(), cname_first: true, kinds: &ADDRESS_KINDS, caa: false, srv: false };
    let result = run_task(&task, &dns, &Extra { caa: Vec::new(), srv: 0, down: false });
    assert_eq!(result.records, vec![line("www.example.org", "CNAME", "example.org")]);
    assert_eq!(result.asked, 1);
}

#[test]
fn the_apex_gives_its_addresses_mail_exchangers_texts_and_caa_lines() {
    let dns = StaticDns::new()
        .with("example.org", Kind::A, &["203.0.113.7"])
        .with("example.org", Kind::Mx, &["10 mail.example.org"])
        .with("example.org", Kind::Txt, &["v=spf1 mx ~all"]);
    let task = Task { name: "example.org".to_string(), cname_first: false, kinds: &ADDRESS_KINDS, caa: true, srv: false };
    let result = run_task(&task, &dns, &Extra { caa: vec!["0 issue \"letsencrypt.org\"".to_string()], srv: 0, down: false });
    let kinds: Vec<&str> = result.records.iter().map(|r| r.kind.as_str()).collect();
    assert_eq!(kinds, vec!["A", "MX", "TXT", "CAA"]);
    assert_eq!(result.records[3].value, "0 issue \"letsencrypt.org\"");
    assert_eq!((result.asked, result.failed), (5, 0));
}

#[test]
fn an_srv_name_with_a_line_is_unreadable_and_one_without_is_nothing() {
    let dns = StaticDns::new();
    let task = Task { name: "_imaps._tcp.example.org".to_string(), cname_first: false, kinds: &[], caa: false, srv: true };
    let seen = run_task(&task, &dns, &Extra { caa: Vec::new(), srv: 2, down: false });
    assert_eq!(seen.unreadable, vec!["_imaps._tcp.example.org"]);
    assert!(seen.records.is_empty());
    let none = run_task(&task, &dns, &Extra { caa: Vec::new(), srv: 0, down: false });
    assert!(none.unreadable.is_empty());
}

#[test]
fn a_question_nobody_answers_is_counted_and_is_not_an_empty_answer() {
    let mut dns = StaticDns::new();
    dns.down = true;
    let task = Task { name: "example.org".to_string(), cname_first: false, kinds: &ADDRESS_KINDS, caa: true, srv: false };
    let result = run_task(&task, &dns, &Extra { caa: Vec::new(), srv: 0, down: true });
    assert_eq!((result.asked, result.failed), (5, 5));
    assert!(result.records.is_empty());
}

#[test]
fn the_import_form_holds_the_file_and_the_dns_only_switch_between_the_boundaries() {
    let body = String::from_utf8(import_form("BOUND", "example.org. 3600 IN A 203.0.113.7\n")).unwrap();
    assert!(body.starts_with("--BOUND\r\n"));
    assert!(body.contains("name=\"file\"; filename=\"zone.txt\""));
    assert!(body.contains("example.org. 3600 IN A 203.0.113.7\n\r\n--BOUND"));
    assert!(body.contains("name=\"proxied\"\r\n\r\nfalse\r\n"), "every imported line is DNS only");
    assert!(body.ends_with("--BOUND--\r\n"));
}

#[test]
fn the_words_of_a_wait_say_which_servers_were_seen() {
    let old = Wait::Old { seen: vec!["ns1.old-host.example".to_string(), "ns2.old-host.example".to_string()] };
    assert_eq!(old.words().key, "azworkspace-move-wait-old");
    assert_eq!(old.words().get("servers"), Some("ns1.old-host.example, ns2.old-host.example"));
    assert_eq!(Wait::New { asked: true }.words().key, "azworkspace-move-wait-new-asked");
    assert_eq!(Wait::Active.words().key, "azworkspace-move-wait-active");
    assert_eq!(Wait::Trouble(Words::new("azworkspace-cf-unreachable")).words().key, "azworkspace-cf-unreachable");
}

#[test]
fn a_new_zone_that_is_cloudflares_already_is_known_by_its_servers() {
    assert!(all_cloudflare(&["anna.ns.cloudflare.com".to_string(), "bob.ns.cloudflare.com".to_string()]));
    assert!(!all_cloudflare(&["anna.ns.cloudflare.com".to_string(), "ns1.old-host.example".to_string()]));
    assert!(!all_cloudflare(&[]));
}
