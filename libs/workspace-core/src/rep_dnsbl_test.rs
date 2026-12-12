use super::*;

use crate::{dns::StaticDns, timing::CountingPace};

fn limits() -> Limits {
    Limits::default()
}

fn answers(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn zen() -> &'static Dnsbl {
    &DNSBLS[0]
}

fn dbl() -> &'static Dnsbl {
    &DNSBLS[1]
}

#[test]
fn an_address_is_asked_reversed_and_a_domain_as_it_is() {
    assert_eq!(reversed("203.0.113.7").unwrap(), "7.113.0.203");
    assert_eq!(reversed("2001:db8::1").unwrap(), "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.8.b.d.0.1.0.0.2");
    assert!(reversed("not an address").is_none());
    assert_eq!(query_name(zen(), "203.0.113.7", &limits()).unwrap(), "7.113.0.203.zen.spamhaus.org");
    assert_eq!(query_name(dbl(), "Example.ORG.", &limits()).unwrap(), "example.org.dbl.spamhaus.org");
    assert_eq!(test_name(zen()), "2.0.0.127.zen.spamhaus.org");
    assert_eq!(test_name(dbl()), "test.dbl.spamhaus.org");
}

#[test]
fn a_subject_that_does_not_fit_the_list_is_not_asked() {
    // an IPv6 address at an IPv4-only list, a domain at an address list, an address at a domain list, a name with no dot
    let spamcop = DNSBLS.iter().find(|l| l.id == "spamcop").unwrap();
    assert!(query_name(spamcop, "2001:db8::1", &limits()).is_none());
    assert!(query_name(zen(), "example.org", &limits()).is_none());
    assert!(query_name(dbl(), "localhost", &limits()).is_none());
    assert!(query_name(dbl(), "a b.example", &limits()).is_none());
}

#[test]
fn what_the_codes_of_a_list_mean() {
    assert_eq!(interpret(&[]), BlStatus::Clear);
    assert_eq!(interpret(&answers(&["127.0.0.2"])), BlStatus::Listed("127.0.0.2".to_string()));
    assert_eq!(interpret(&answers(&["127.0.0.2", "127.0.0.4"])), BlStatus::Listed("127.0.0.2".to_string()));
    // the three error codes of Spamhaus are errors, never "listed"
    for code in ["127.255.255.252", "127.255.255.254", "127.255.255.255"] {
        assert_eq!(interpret(&answers(&[code])), BlStatus::Refused, "{code}");
    }
    // an answer outside 127/8 is some resolver that rewrites misses (an ISP page), not a list
    assert_eq!(interpret(&answers(&["192.0.2.1"])), BlStatus::Unclear);
}

#[test]
fn a_list_that_does_not_answer_its_own_test_is_unclear_never_clear() {
    let listed = answers(&["127.0.0.2"]);
    assert_eq!(judge(Some(&listed), Some(&[])), BlStatus::Clear);
    assert_eq!(judge(Some(&listed), Some(&listed)), BlStatus::Listed("127.0.0.2".to_string()));
    assert_eq!(judge(Some(&[]), Some(&[])), BlStatus::Unclear, "no test answer: the list cannot be asked from here");
    assert_eq!(judge(None, Some(&[])), BlStatus::Unclear);
    assert_eq!(judge(Some(&listed), None), BlStatus::Unclear, "the subject query failed");
    assert_eq!(judge(Some(&answers(&["127.255.255.254"])), Some(&[])), BlStatus::Refused, "a public resolver is refused on the test too");
}

#[test]
fn the_check_asks_each_list_its_test_and_its_subject_one_a_second() {
    let dns = StaticDns::new()
        .with("2.0.0.127.zen.spamhaus.org", Kind::A, &["127.0.0.2"])
        .with("7.113.0.203.zen.spamhaus.org", Kind::A, &["127.0.0.3"])
        .with("test.dbl.spamhaus.org", Kind::A, &["127.0.1.2"]);
    let pace = CountingPace::at(0);
    let results = check(&dns, &pace, &DNSBLS[..2], "203.0.113.7", "example.org", &limits());
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].status, BlStatus::Listed("127.0.0.3".to_string()));
    assert_eq!(results[1].status, BlStatus::Clear);
    assert_eq!(pace.slept(), 3, "four queries, a second between each");
}

#[test]
fn a_failed_query_is_unclear() {
    struct Down;
    impl DnsLookup for Down {
        fn lookup(&self, _: &str, _: Kind) -> crate::words::Outcome<Vec<String>> {
            Err(crate::words::Words::new("azworkspace-dns-no-answer"))
        }
    }
    let results = check(&Down, &CountingPace::at(0), &DNSBLS, "203.0.113.7", "example.org", &limits());
    assert!(!results.is_empty() && results.iter().all(|r| r.status == BlStatus::Unclear));
}

#[test]
fn the_check_asks_no_more_than_the_cap() {
    let many: Vec<Dnsbl> = (0..20).map(|_| DNSBLS[0]).collect();
    let pace = CountingPace::at(0);
    let results = check(&StaticDns::new(), &pace, &many, "203.0.113.7", "example.org", &limits());
    assert_eq!(results.len(), MAX_QUERIES / 2);
    assert_eq!(pace.slept(), (MAX_QUERIES - 1) as u64);
}

#[test]
fn the_script_has_no_secret_and_quotes_every_name() {
    let script = dnsbl_script(&DNSBLS, "203.0.113.7", "example.org", &limits()).unwrap();
    assert!(script.contains("look 'spamhaus-zen-test' '2.0.0.127.zen.spamhaus.org'"));
    assert!(script.contains("look 'spamhaus-zen' '7.113.0.203.zen.spamhaus.org'"));
    assert!(script.contains("look 'spamhaus-dbl' 'example.org.dbl.spamhaus.org'"));
    assert!(script.contains("sleep 1"));
    // IPv6 is not asked of the IPv4-only lists
    let v6 = dnsbl_script(&DNSBLS, "2001:db8::1", "example.org", &limits()).unwrap();
    assert!(!v6.contains("bl.spamcop.net") && !v6.contains("barracudacentral"));
    assert!(dnsbl_script(&DNSBLS[..1], "not an address", "example.org", &limits()).is_none());
}

#[test]
fn the_answer_of_the_script_is_read_like_the_answer_of_the_check() {
    let out = "AZ-DNSBL=spamhaus-zen-test=127.0.0.2 \nAZ-DNSBL=spamhaus-zen=127.0.0.3 \nAZ-DNSBL=spamhaus-dbl-test=\nAZ-DNSBL=spamhaus-dbl=\nnoise\n";
    let results = parse_dnsbl(out, &DNSBLS, &limits());
    assert_eq!(results.len(), 2, "lists the script did not ask are not reported");
    assert_eq!(results[0].status, BlStatus::Listed("127.0.0.3".to_string()));
    assert_eq!(results[1].status, BlStatus::Unclear, "the DBL did not answer its test");
}

#[test]
fn the_free_terms_are_a_words_key_and_every_list_has_a_zone_and_a_source() {
    assert!(TERMS.starts_with("azworkspace-"));
    for list in &DNSBLS {
        assert!(list.zone.contains('.') && !list.facts.is_empty(), "{}", list.id);
        assert!(list.facts.iter().all(|f| f.url.starts_with("https://")), "{}", list.id);
    }
    // a fact that was not read on its page says so
    assert!(DNSBLS.iter().any(|l| l.facts.iter().any(|f| !f.verified)));
}
