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
fn the_server_is_asked_the_test_entry_and_the_subject_of_each_list() {
    let names = |address: &str| -> Vec<(String, String)> { questions(&DNSBLS, address, "example.org", &limits()).into_iter().map(|asked| (asked.test.into(), asked.subject.into())).collect() };
    let pair = |test: &str, subject: &str| (test.to_string(), subject.to_string());
    assert_eq!(
        names("203.0.113.7"),
        [
            pair("2.0.0.127.zen.spamhaus.org", "7.113.0.203.zen.spamhaus.org"),
            pair("test.dbl.spamhaus.org", "example.org.dbl.spamhaus.org"),
            pair("2.0.0.127.bl.spamcop.net", "7.113.0.203.bl.spamcop.net"),
            pair("2.0.0.127.b.barracudacentral.org", "7.113.0.203.b.barracudacentral.org"),
        ]
    );
    // two of the lists know no IPv6 address
    assert_eq!(names("2001:db8::1").len(), 2);
    assert_eq!(names("not an address").len(), 1);
    assert_eq!(questions(&[DNSBLS[1]; 20], "", "example.org", &limits()).len(), MAX_QUERIES / 2);
}

#[test]
fn the_answers_of_the_server_are_read_like_the_answers_of_the_check() {
    let asked = questions(&DNSBLS[..1], "203.0.113.7", "example.org", &limits()).remove(0);
    let found = |last: u8| Seen::Known(vec![Ipv4Addr::new(127, 0, 0, last)]);
    let none = || Seen::Known(Vec::new());
    assert_eq!(asked.judge(&found(2), &none()).status, BlStatus::Clear);
    assert_eq!(asked.judge(&found(2), &found(4)).status, BlStatus::Listed("127.0.0.4".to_string()));
    // a question without an answer is no clean address
    assert_eq!(asked.judge(&found(2), &Seen::NotKnown).status, BlStatus::Unclear);
    assert_eq!(asked.judge(&none(), &none()).status, BlStatus::Unclear);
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
