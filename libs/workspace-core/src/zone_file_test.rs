use super::*;

const FILE: &str = r#"
$ORIGIN example-test.invalid.
$TTL 1h
; the old provider's export
@        IN SOA ns1.old.invalid. hostmaster.example-test.invalid. (
            2026010101 ; serial
            7200 3600 1209600 300 )
@        IN NS  ns1.old.invalid.
@   300  IN A   203.0.113.7
         IN AAAA 2001:db8::7
@        IN MX  10 mail
@        IN MX  20 backup.example-other.invalid.
@        IN TXT "v=spf1 mx ~all"
www      IN CNAME @
mail     IN A   203.0.113.8
_dmarc   IN TXT "v=DMARC1; p=none; rua=mailto:dmarc@example-test.invalid"
default._domainkey IN TXT ( "v=DKIM1; k=rsa; "
                            "p=MIIBIjANBgkq" )
alias-test 30m IN ALIAS target.example-other.invalid.
go       IN URL "https://example-test.invalid/shop"
@        IN CAA 0 issue "letsencrypt.org"
_sip._tcp IN SRV 10 5 5060 sip
@        IN DS 12345 8 2 ABCDEF
odd      IN LOC 1 2 3 N 4 5 6 E 7m
other.example-else.invalid. IN A 192.0.2.1
chaos    CH TXT "nope"
$INCLUDE other.zone
"#;

fn parsed() -> ParsedZone {
    parse(FILE, "example-test.invalid", &Limits::default())
}

fn find<'a>(zone: &'a ParsedZone, name: &str, kind: &str) -> Vec<&'a ZoneRecord> {
    zone.records.iter().filter(|r| r.name == name && r.kind == kind).collect()
}

#[test]
fn the_records_of_a_zone_file_are_read_with_their_values() {
    let zone = parsed();
    assert_eq!(zone.origin, "example-test.invalid");
    let a = find(&zone, "example-test.invalid", "A");
    assert_eq!((a.len(), a[0].value.as_str(), a[0].ttl), (1, "203.0.113.7", Some(300)));
    // the owner left out is the owner of the line before
    let aaaa = find(&zone, "example-test.invalid", "AAAA");
    assert_eq!((aaaa.len(), aaaa[0].value.as_str(), aaaa[0].ttl), (1, "2001:db8::7", Some(3600)), "$TTL 1h applies");
    let mx: Vec<&str> = find(&zone, "example-test.invalid", "MX").iter().map(|r| r.value.as_str()).collect();
    assert_eq!(mx, vec!["10 mail.example-test.invalid", "20 backup.example-other.invalid"]);
    assert_eq!(find(&zone, "example-test.invalid", "TXT")[0].value, "v=spf1 mx ~all");
    assert_eq!(find(&zone, "www.example-test.invalid", "CNAME")[0].value, "example-test.invalid", "@ is the origin");
    assert_eq!(find(&zone, "mail.example-test.invalid", "A")[0].value, "203.0.113.8");
    assert!(find(&zone, "_dmarc.example-test.invalid", "TXT")[0].value.contains("p=none; rua=mailto:"), "a ; inside quotes is no comment");
    assert_eq!(find(&zone, "default._domainkey.example-test.invalid", "TXT")[0].value, "v=DKIM1; k=rsa; p=MIIBIjANBgkq", "strings in parentheses are joined");
    assert_eq!(find(&zone, "example-test.invalid", "CAA")[0].value, "0 issue \"letsencrypt.org\"");
    assert_eq!(find(&zone, "_sip._tcp.example-test.invalid", "SRV")[0].value, "10 5 5060 sip.example-test.invalid");
    assert_eq!(find(&zone, "example-test.invalid", "NS")[0].value, "ns1.old.invalid", "the NS record is read; the app leaves the apex ones out later");
}

#[test]
fn an_alias_becomes_a_cname_and_says_so() {
    let zone = parsed();
    let alias = find(&zone, "alias-test.example-test.invalid", "CNAME");
    assert_eq!(alias.len(), 1);
    assert!(alias[0].alias);
    assert_eq!((alias[0].value.as_str(), alias[0].ttl), ("target.example-other.invalid", Some(1800)), "30m is 1800 seconds");
    assert!(!find(&zone, "www.example-test.invalid", "CNAME")[0].alias);
}

#[test]
fn what_cannot_be_read_is_listed_with_its_reason_and_never_guessed() {
    let zone = parsed();
    let reasons: Vec<(String, SkipReason)> = zone.skipped.iter().map(|s| (s.kind.clone(), s.reason.clone())).collect();
    assert!(reasons.contains(&("SOA".to_string(), SkipReason::Soa)));
    assert!(reasons.contains(&("URL".to_string(), SkipReason::Redirect)));
    assert!(reasons.contains(&("DS".to_string(), SkipReason::Dnssec)));
    assert!(reasons.contains(&("LOC".to_string(), SkipReason::UnknownType("LOC".to_string()))));
    assert!(reasons.contains(&("A".to_string(), SkipReason::OutOfZone)), "a name of another zone");
    assert!(reasons.contains(&("TXT".to_string(), SkipReason::Class)), "the class CH");
    assert!(reasons.iter().any(|(_, r)| matches!(r, SkipReason::Directive(d) if d == "$INCLUDE")), "an include is never followed");
    // the line numbers point into the text
    let url = zone.skipped.iter().find(|s| s.reason == SkipReason::Redirect).unwrap();
    assert_eq!(FILE.lines().nth(url.line - 1).unwrap().split_whitespace().next(), Some("go"));
}

#[test]
fn a_ttl_is_a_number_or_a_run_of_units() {
    assert_eq!(parse_ttl("300"), Some(300));
    assert_eq!(parse_ttl("1h30m"), Some(5400));
    assert_eq!(parse_ttl("2d"), Some(172_800));
    assert_eq!(parse_ttl("1w"), Some(604_800));
    assert_eq!(parse_ttl("1x"), None);
    assert_eq!(parse_ttl("h"), None);
    assert_eq!(parse_ttl(""), None);
    assert_eq!(parse_ttl("99999999999"), None);
}

#[test]
fn escapes_in_a_quoted_string_are_read() {
    let zone = parse("@ IN TXT \"say \\\"hi\\\" \\065\\\\\"\n", "example-test.invalid", &Limits::default());
    assert_eq!(zone.records[0].value, "say \"hi\" A\\");
}

#[test]
fn a_line_with_a_missing_word_is_a_bad_line_not_a_crash() {
    let text = "@ IN A\n@ IN MX 10\n@ IN MX x mail\nwww IN CNAME\n@ IN TXT\n@ IN A 999.1.1.1\n@ IN CAA 0 issue\nsrv IN SRV 1 2 target\n";
    let zone = parse(text, "example-test.invalid", &Limits::default());
    assert!(zone.records.is_empty());
    assert_eq!(zone.skipped.len(), 8);
    assert!(zone.skipped.iter().all(|s| s.reason == SkipReason::BadLine), "{:?}", zone.skipped);
}

#[test]
fn garbage_and_huge_input_is_cut_and_never_a_crash() {
    for text in ["", "\n\n\n", "(((", ")))", "\"unterminated", "@ IN TXT \"a\\", "\\\\\\", "; only a comment", "\u{0}\u{1}\u{2}", "$ORIGIN", "$TTL", "@"] {
        let _ = parse(text, "example-test.invalid", &Limits::default());
    }
    let mut big = String::new();
    while big.len() < MAX_ZONE_FILE_BYTES + 1000 {
        big.push_str("host IN A 192.0.2.1\n");
    }
    let zone = parse(&big, "example-test.invalid", &Limits::default());
    assert!(zone.truncated);
    assert!(zone.records.len() <= MAX_RECORDS);
    assert_eq!(zone.truncated_words().unwrap().key, "azworkspace-move-file-capped");
    let long_name = format!("{}.example-test.invalid. IN A 192.0.2.1\n", "a".repeat(300));
    assert!(parse(&long_name, "example-test.invalid", &Limits::default()).records.is_empty(), "a name over the limit is left out");
}

#[test]
fn what_is_rendered_reads_back_the_same() {
    let zone = parsed();
    let supported: Vec<ZoneRecord> = zone.records.iter().filter(|r| r.kind != "NS").cloned().collect();
    let text = render(&supported);
    let again = parse(&text, "example-test.invalid", &Limits::default());
    assert!(again.skipped.is_empty(), "{:?}", again.skipped);
    let mut a: Vec<(String, String, String)> = supported.iter().map(|r| (r.name.clone(), r.kind.clone(), r.value.clone())).collect();
    let mut b: Vec<(String, String, String)> = again.records.iter().map(|r| (r.name.clone(), r.kind.clone(), r.value.clone())).collect();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    // a TXT value over 255 bytes is cut into strings and joins again
    let long = ZoneRecord { name: "t.example-test.invalid".to_string(), ttl: Some(60), kind: "TXT".to_string(), value: "x".repeat(600), alias: false };
    let back = parse(&render(std::slice::from_ref(&long)), "example-test.invalid", &Limits::default());
    assert_eq!(back.records[0].value, long.value);
}
