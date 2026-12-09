use super::*;

use crate::{
    dns::StaticDns,
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
    rep_dnsbl::DNSBLS,
};

fn limits() -> Limits {
    Limits::default()
}

fn rows(state: State) -> Vec<Expected> {
    let spec = MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![DkimKey { selector: "s1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "AAAA".to_string() }],
        dmarc: DmarcPolicy::None,
    };
    mail_records(&spec)
        .into_iter()
        .map(|mut r| {
            r.state = state.clone();
            r
        })
        .collect()
}

fn inputs<'a>(records: &'a [Expected]) -> Inputs<'a> {
    Inputs { domain: "example.org", server_ip: Some("203.0.113.7"), relay: false, records, rdns: None, lists: &[], dmarc: None, delivery: None, age_days: None }
}

fn find<'a>(checks: &'a [Check], id: &str) -> &'a Check {
    checks.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("no row {id} in {:?}", checks.iter().map(|c| &c.id).collect::<Vec<_>>()))
}

#[test]
fn the_reverse_name_is_confirmed_only_when_the_host_gives_the_address_back() {
    let dns = StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["mail.example.org."]).with("mail.example.org", Kind::A, &["203.0.113.7"]);
    assert_eq!(fcrdns(&dns, "203.0.113.7"), Rdns::Confirmed("mail.example.org".to_string()));
    // the name is another address: a reverse name anyone can set for an address they do not hold
    let stolen = StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["mail.example.org"]).with("mail.example.org", Kind::A, &["198.51.100.1"]);
    assert_eq!(fcrdns(&stolen, "203.0.113.7"), Rdns::NotConfirmed(vec!["mail.example.org".to_string()]));
    assert_eq!(fcrdns(&StaticDns::new(), "203.0.113.7"), Rdns::Missing);
    assert_eq!(fcrdns(&StaticDns::new(), "not an address"), Rdns::CouldNotAsk);
    let mut down = StaticDns::new();
    down.down = true;
    assert_eq!(fcrdns(&down, "203.0.113.7"), Rdns::CouldNotAsk);
}

#[test]
fn the_second_name_of_a_reverse_record_may_be_the_confirmed_one() {
    let dns = StaticDns::new()
        .with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["old.example.net", "mail.example.org"])
        .with("old.example.net", Kind::A, &["198.51.100.9"])
        .with("mail.example.org", Kind::A, &["203.0.113.7"]);
    assert_eq!(fcrdns(&dns, "203.0.113.7"), Rdns::Confirmed("mail.example.org".to_string()));
}

#[test]
fn an_ipv6_address_is_confirmed_with_an_aaaa_record_whatever_its_spelling() {
    let ptr = microdns::reverse_name("2001:db8::25".parse::<IpAddr>().unwrap());
    let dns = StaticDns::new().with(&ptr, Kind::Ptr, &["mail.example.org"]).with("mail.example.org", Kind::Aaaa, &["2001:0db8:0:0:0:0:0:25"]);
    assert_eq!(fcrdns(&dns, "2001:db8::25"), Rdns::Confirmed("mail.example.org".to_string()));
}

#[test]
fn the_reverse_name_rows_say_what_to_do_and_who_does_it() {
    let rec = rows(State::Found);
    let case = |rdns: Rdns| {
        let mut i = inputs(&rec);
        let r = rdns;
        i.rdns = Some(&r);
        find(&findings(&i), "rep-rdns").clone()
    };
    let ok = case(Rdns::Confirmed("mail.example.org".to_string()));
    assert_eq!((ok.level, ok.words.key.as_str(), ok.fix), (Level::Ok, "azworkspace-rep-rdns-ok", None));
    let other = case(Rdns::Confirmed("vps123.host.example".to_string()));
    assert_eq!((other.level, other.words.key.as_str(), other.fix), (Level::Warn, "azworkspace-rep-rdns-other-name", Some(Fix::AtTheHost)));
    assert_eq!(other.words.get("wanted"), Some("mail.example.org"));
    let missing = case(Rdns::Missing);
    assert_eq!((missing.level, missing.fix), (Level::Fail, Some(Fix::AtTheHost)));
    let not = case(Rdns::NotConfirmed(vec!["a.example".to_string(), "b.example".to_string()]));
    assert_eq!((not.level, not.words.get("names")), (Level::Warn, Some("a.example, b.example")));
    let unknown = case(Rdns::CouldNotAsk);
    assert_eq!((unknown.level, unknown.fix), (Level::Warn, None), "no verdict is no fix");
}

#[test]
fn a_relay_has_no_reverse_name_to_check_and_no_address_list_to_ask() {
    let rec = rows(State::Found);
    let mut i = inputs(&rec);
    i.relay = true;
    let lists = [
        BlResult { id: "spamhaus-zen", name: "Spamhaus ZEN", target: Target::Address, status: BlStatus::Listed("127.0.0.2".to_string()) },
        BlResult { id: "spamhaus-dbl", name: "Spamhaus DBL", target: Target::Domain, status: BlStatus::Clear },
    ];
    i.lists = &lists;
    let out = findings(&i);
    assert_eq!(find(&out, "rep-rdns").words.key, "azworkspace-rep-rdns-relay");
    assert_eq!(find(&out, "rep-tls").words.key, "azworkspace-rep-tls-relay");
    assert_eq!(find(&out, "rep-warmup").words.key, "azworkspace-rep-warmup-relay");
    assert!(out.iter().all(|c| c.id != "rep-dnsbl-spamhaus-zen"), "the address of the server does not send the mail");
    assert_eq!(find(&out, "rep-dnsbl").level, Level::Ok);
}

#[test]
fn spf_dkim_and_dmarc_follow_the_dns_rows_and_only_dns_gets_a_fix_button() {
    let found = rows(State::Found);
    let out = findings(&inputs(&found));
    for id in ["rep-spf", "rep-dkim", "rep-dmarc"] {
        assert_eq!(find(&out, id).level, Level::Ok, "{id}");
    }
    assert_eq!(find(&out, "rep-dmarc").words.key, "azworkspace-rep-dmarc-ok-none", "the policy none gets the tip to tighten it later");
    let missing = rows(State::Missing);
    let out = findings(&inputs(&missing));
    let spf = find(&out, "rep-spf");
    assert_eq!((spf.level, spf.fix), (Level::Fail, Some(Fix::AddDnsRecords)));
    assert_eq!(find(&out, "rep-dkim").level, Level::Warn);
    assert_eq!(find(&out, "rep-dmarc").level, Level::Warn);
    let wrong = rows(State::Wrong("v=spf1 -all".to_string()));
    let spf = find(&findings(&inputs(&wrong)), "rep-spf").clone();
    assert_eq!((spf.level, spf.words.get("found")), (Level::Warn, Some("v=spf1 -all")));
    let unknown = rows(State::CouldNotAsk);
    let spf = find(&findings(&inputs(&unknown)), "rep-spf").clone();
    assert_eq!((spf.level, spf.fix), (Level::Warn, None));
}

#[test]
fn a_dns_row_that_was_not_asked_yet_makes_no_finding() {
    let waiting = rows(State::Waiting);
    assert!(findings(&inputs(&waiting)).is_empty());
}

#[test]
fn a_dmarc_policy_other_than_none_is_said_with_its_name() {
    let mut rec = rows(State::Found);
    for r in rec.iter_mut().filter(|r| r.role == Role::Dmarc) {
        r.value = r.value.replace("p=none", "p=quarantine");
    }
    let out = findings(&inputs(&rec));
    let dmarc = find(&out, "rep-dmarc");
    assert_eq!((dmarc.words.key.as_str(), dmarc.words.get("policy")), ("azworkspace-rep-dmarc-ok", Some("quarantine")));
}

#[test]
fn a_listing_is_a_failure_without_a_button_and_a_refusal_is_not_a_listing() {
    let rec = rows(State::Found);
    let lists = [
        BlResult { id: "spamhaus-zen", name: "Spamhaus ZEN", target: Target::Address, status: BlStatus::Listed("127.0.0.3".to_string()) },
        BlResult { id: "spamhaus-dbl", name: "Spamhaus DBL", target: Target::Domain, status: BlStatus::Refused },
        BlResult { id: "spamcop", name: "SpamCop", target: Target::Address, status: BlStatus::Clear },
        BlResult { id: "barracuda", name: "Barracuda", target: Target::Address, status: BlStatus::Unclear },
    ];
    let mut i = inputs(&rec);
    i.lists = &lists;
    let out = findings(&i);
    let listed = find(&out, "rep-dnsbl-spamhaus-zen");
    assert_eq!((listed.level, listed.fix, listed.words.get("subject"), listed.words.get("code")), (Level::Fail, None, Some("203.0.113.7"), Some("127.0.0.3")));
    assert_eq!(find(&out, "rep-dnsbl-spamhaus-dbl").words.key, "azworkspace-rep-dnsbl-refused");
    assert_eq!(find(&out, "rep-dnsbl-unclear").words.get("lists"), Some("Barracuda"));
    assert_eq!(find(&out, "rep-dnsbl-clear").words.get("count"), Some("1"));
}

#[test]
fn all_lists_clear_is_one_calm_row() {
    let rec = rows(State::Found);
    let lists: Vec<BlResult> = DNSBLS.iter().map(|l| BlResult { id: l.id, name: l.name, target: l.target, status: BlStatus::Clear }).collect();
    let mut i = inputs(&rec);
    i.lists = &lists;
    let out = findings(&i);
    let rows: Vec<&Check> = out.iter().filter(|c| c.id.starts_with("rep-dnsbl")).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].level, rows[0].words.get("count")), (Level::Ok, Some(DNSBLS.len().to_string().as_str())));
}

#[test]
fn the_delivery_rates_say_too_early_below_the_sample_and_judge_above_it() {
    let rec = rows(State::Found);
    let check = |d: Delivery| {
        let mut i = inputs(&rec);
        i.delivery = Some(&d);
        findings(&i).into_iter().find(|c| c.id == "rep-delivery").unwrap()
    };
    let early = check(Delivery { delivered: 3, bounced: 9, ..Delivery::default() });
    assert_eq!((early.level, early.words.key.as_str()), (Level::Ok, "azworkspace-rep-delivery-early"), "12 mails: too few to call it");
    assert_eq!(check(Delivery { delivered: 99, bounced: 1, ..Delivery::default() }).level, Level::Ok);
    let some = check(Delivery { delivered: 96, bounced: 4, ..Delivery::default() });
    assert_eq!((some.level, some.words.key.as_str()), (Level::Warn, "azworkspace-rep-delivery-some-bounces"));
    let bad = check(Delivery { delivered: 90, bounced: 10, ..Delivery::default() });
    assert_eq!((bad.level, bad.words.key.as_str()), (Level::Fail, "azworkspace-rep-delivery-bounces"));
    let later = check(Delivery { delivered: 100, deferred: 30, ..Delivery::default() });
    assert_eq!((later.level, later.words.key.as_str()), (Level::Warn, "azworkspace-rep-delivery-deferred"));
}

#[test]
fn mail_sent_without_tls_is_said_only_with_a_sample() {
    let rec = rows(State::Found);
    let tls = |d: Delivery| {
        let mut i = inputs(&rec);
        i.delivery = Some(&d);
        findings(&i).into_iter().find(|c| c.id == "rep-tls")
    };
    assert!(tls(Delivery { delivered: 5, plain: 5, ..Delivery::default() }).is_none());
    assert_eq!(tls(Delivery { delivered: 100, plain: 2, ..Delivery::default() }).unwrap().level, Level::Ok);
    let warn = tls(Delivery { delivered: 100, plain: 40, ..Delivery::default() }).unwrap();
    assert_eq!((warn.level, warn.words.get("percent")), (Level::Warn, Some("40")));
}

#[test]
fn the_warm_up_advice_is_advice_not_a_failure() {
    let rec = rows(State::Found);
    let advice = |days| {
        let mut i = inputs(&rec);
        i.age_days = Some(days);
        findings(&i).into_iter().find(|c| c.id == "rep-warmup")
    };
    assert_eq!(advice(3).unwrap().words.key, "azworkspace-rep-warmup-new");
    assert_eq!(advice(20).unwrap().words.key, "azworkspace-rep-warmup-growing");
    assert!(advice(40).is_none());
    assert!(advice(3).unwrap().level == Level::Ok && advice(20).unwrap().level == Level::Ok);
}

#[test]
fn the_dmarc_reports_join_the_same_list() {
    let rec = rows(State::Found);
    let summary = rep_dmarc::summarise(&[]);
    let mut i = inputs(&rec);
    i.dmarc = Some(&summary);
    assert_eq!(find(&findings(&i), "rep-dmarc-reports").words.key, "azworkspace-rep-dmarc-none-yet");
}

#[test]
fn the_script_counts_the_log_and_its_answer_is_read_back() {
    let script = delivery_script(24);
    assert!(script.contains("journalctl -u stalwart.service --since \"24 hours ago\""));
    assert!(script.contains("AZ-DELIVERY="));
    assert!(delivery_script(0).contains("\"1 hours ago\"") && delivery_script(1_000_000).contains("336 hours ago"));
    assert_eq!(parse_delivery("noise\nAZ-DELIVERY=120 3 7 2\n", &limits()), Some(Delivery { delivered: 120, plain: 3, deferred: 7, bounced: 2 }));
    assert_eq!(parse_delivery("AZ-DELIVERY=10 50 0 0\n", &limits()).unwrap().plain, 10, "plain cannot exceed delivered");
    for bad in ["", "AZ-DELIVERY=", "AZ-DELIVERY=1 2 3", "AZ-DELIVERY=a b c d", "AZ-DELIVERY=1 2 3 4 5", "AZ-DELIVERY=-1 0 0 0"] {
        assert_eq!(parse_delivery(bad, &limits()), None, "{bad:?}");
    }
}

#[test]
fn the_two_cards_only_explain_and_say_what_is_not_confirmed() {
    assert_eq!(CARDS.len(), 2);
    for card in &CARDS {
        assert!(card.url.starts_with("https://") && card.title.starts_with("azworkspace-rep-card-") && card.body.starts_with("azworkspace-rep-card-"));
        assert!(!card.verified, "{} was not read on its page", card.id);
    }
}

#[test]
fn nothing_measured_is_no_findings() {
    let none: Vec<Expected> = Vec::new();
    assert!(findings(&inputs(&none)).is_empty());
}
