//! The fields of one record: what a person types and what goes to Cloudflare.

use super::*;

fn draft(kind: RecordKind, name: &str, value: &str) -> RecordDraft {
    RecordDraft { kind, name: name.to_string(), value: value.to_string(), priority: String::new() }
}

fn there(kind: &str, name: &str, content: &str, priority: Option<u16>) -> ZoneRecord {
    ZoneRecord {
        record: CfRecord { id: "1".to_string(), kind: kind.to_string(), name: name.to_string(), content: content.to_string(), ttl: 300, priority, proxied: false, comment: None },
        keeper: Keeper::Person,
    }
}

#[test]
fn a_name_is_the_front_part_the_whole_name_or_the_sign_for_the_domain() {
    for (typed, full) in [("wp", "wp.example.org"), (" WP.example.org ", "wp.example.org"), ("wp.example.org.", "wp.example.org"), ("@", "example.org"), ("example.org", "example.org"), ("a.b", "a.b.example.org"), ("*", "*.example.org"), ("_dmarc", "_dmarc.example.org")] {
        let read = draft(RecordKind::A, typed, "203.0.113.7").read("example.org");
        assert_eq!(read.map(|r| r.name), Ok(full.to_string()), "{typed}");
    }
    for (typed, fault) in [("", DraftFault::NameEmpty), ("wp.example.com.", DraftFault::NameOutside), ("a b", DraftFault::NameInvalid), ("a..b", DraftFault::NameInvalid), ("-a", DraftFault::NameInvalid), ("a/b", DraftFault::NameInvalid), ("a.*", DraftFault::NameInvalid)] {
        assert_eq!(full_name(typed, "example.org"), Err(fault), "{typed}");
    }
    assert_eq!(full_name("notexample.org", "example.org"), Ok("notexample.org.example.org".to_string()), "the end of another name is not the zone");
}

#[test]
fn a_value_fits_its_kind() {
    let read = |kind, value: &str| draft(kind, "wp", value).read("example.org").map(|r| r.value);
    assert_eq!(read(RecordKind::A, " 203.0.113.7 "), Ok("203.0.113.7".to_string()));
    assert_eq!(read(RecordKind::A, "2001:db8::1"), Err(DraftFault::NotIpv4));
    assert_eq!(read(RecordKind::A, "wp.example.org"), Err(DraftFault::NotIpv4));
    assert_eq!(read(RecordKind::Aaaa, "2001:DB8:0::1"), Ok("2001:db8::1".to_string()));
    assert_eq!(read(RecordKind::Aaaa, "203.0.113.7"), Err(DraftFault::NotIpv6));
    assert_eq!(read(RecordKind::Cname, "Shop.Example.com."), Ok("shop.example.com".to_string()));
    assert_eq!(read(RecordKind::Cname, "203.0.113.7"), Err(DraftFault::NotHost));
    assert_eq!(read(RecordKind::Cname, "https://example.com"), Err(DraftFault::NotHost));
    assert_eq!(read(RecordKind::Cname, "wp.example.org"), Err(DraftFault::PointsToItself));
    assert_eq!(read(RecordKind::Txt, "\"v=spf1 -all\""), Ok("v=spf1 -all".to_string()));
    assert_eq!(read(RecordKind::Txt, "a\nb"), Err(DraftFault::TextUnreadable));
    assert_eq!(read(RecordKind::Txt, "  "), Err(DraftFault::ValueEmpty));
    assert_eq!(read(RecordKind::Txt, &"a".repeat(MAX_TXT_BYTES + 1)), Err(DraftFault::TextTooLong));
    let mail = |priority: &str| RecordDraft { priority: priority.to_string(), ..draft(RecordKind::Mx, "@", "mail.example.org") }.read("example.org").map(|r| r.priority);
    assert_eq!((mail(""), mail(" 5 "), mail("70000"), mail("x")), (Ok(Some(10)), Ok(Some(5)), Err(DraftFault::PriorityInvalid), Err(DraftFault::PriorityInvalid)));
}

#[test]
fn a_text_goes_out_in_quotes_and_comes_back_the_same() {
    for text in ["v=spf1 -all".to_string(), "a \"b\" \\c".to_string(), "x".repeat(600), "\u{e4}".repeat(300)] {
        let wanted = NewRecord { kind: RecordKind::Txt, name: "example.org".to_string(), value: text.clone(), priority: None };
        let sent = wanted.content();
        assert!(sent.starts_with('"') && sent.ends_with('"'));
        assert_eq!(txt_text(&sent), text);
        assert!(wanted.is(&there("TXT", "example.org", &sent, None)));
    }
    let long = NewRecord { kind: RecordKind::Txt, name: "example.org".to_string(), value: "x".repeat(300), priority: None };
    assert_eq!(long.content(), format!("\"{}\" \"{}\"", "x".repeat(255), "x".repeat(45)));
}

#[test]
fn an_alias_stands_beside_no_address() {
    let list = [there("A", "wp.example.org", "203.0.113.7", None), there("TXT", "wp.example.org", "\"x\"", None), there("CNAME", "www.example.org", "example.org", None)];
    let blocked = |kind, name: &str| NewRecord { kind, name: name.to_string(), value: "x.example.com".to_string(), priority: None }.blocked_by(list.iter()).len();
    assert_eq!(blocked(RecordKind::Cname, "wp.example.org"), 1);
    assert_eq!(blocked(RecordKind::A, "wp.example.org"), 0, "a second address is allowed");
    assert_eq!(blocked(RecordKind::Aaaa, "www.example.org"), 1);
    assert_eq!(blocked(RecordKind::Cname, "www.example.org"), 1);
    assert_eq!(blocked(RecordKind::Cname, "new.example.org"), 0);
}
