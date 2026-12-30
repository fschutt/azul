//! One look at the reputation of a mail server: what it asks, what it asks from where, and what it
//! says when the server cannot be asked. The server is a stand-in that keeps the orders.

use std::net::Ipv4Addr;

use super::*;
use crate::{
    dns::{Kind, StaticDns},
    metrics::testkit::Server,
    rep_dnsbl::BlStatus,
    server_orders::watch::{Done, Order},
};

const IP: &str = "203.0.113.7";
const DOMAIN: &str = "example.org";

/// What the first list says about the address.
#[derive(Clone, Copy, PartialEq, Eq)]
enum First {
    Listed,
    Clear,
}

/// A server that says this about the mail and the reports. Every list answers its test entry.
fn server(first: First, deliveries: Seen<Deliveries>, reports: Seen<Reports>) -> Server {
    Server::new(move |order| {
        let Order::LookReputation { names, .. } = order else { panic!("{order:?}") };
        let answer = |at: usize| match at {
            1 if first == First::Listed => Seen::Known(vec![Ipv4Addr::new(127, 0, 0, 4)]),
            at if at % 2 == 0 => Seen::Known(vec![Ipv4Addr::new(127, 0, 0, 2)]),
            _ => Seen::Known(Vec::new()),
        };
        Ok(Done::Reputation(Reputation { names: (0..names.len()).map(answer).collect(), deliveries: deliveries.clone(), reports: reports.clone() }))
    })
}

static MAIL: Deliveries = Deliveries { delivered: 120, plain: 6, deferred: 5, bounced: 2 };

fn quiet() -> Server {
    server(First::Clear, Seen::Known(MAIL), Seen::Known(Reports::default()))
}

fn dns() -> StaticDns {
    StaticDns::new().with("7.113.0.203.in-addr.arpa", Kind::Ptr, &["mail.example.org."]).with("mail.example.org", Kind::A, &[IP])
}

fn found(server: &Server, ip: Option<&str>, relay: bool) -> Found {
    look(server, &dns(), DOMAIN, ip.map(str::to_string), relay, &Limits::default())
}

#[test]
fn a_look_asks_the_server_once_for_the_lists_the_mail_and_the_reports() {
    let server = quiet();
    let seen = found(&server, Some(IP), false);
    let [Order::LookReputation { names, domain }] = &server.orders()[..] else { panic!("one question") };
    assert_eq!((names.len(), domain.as_str()), (2 * DNSBLS.len(), DOMAIN));
    assert_eq!((names[0].as_str(), names[1].as_str()), ("2.0.0.127.zen.spamhaus.org", "7.113.0.203.zen.spamhaus.org"));
    assert_eq!(seen.ip.as_deref(), Some(IP));
    assert_eq!(seen.rdns, Some(Rdns::Confirmed("mail.example.org".to_string())));
    assert_eq!(seen.lists.len(), DNSBLS.len());
    assert!(seen.lists.iter().all(|l| l.status == BlStatus::Clear), "{:?}", seen.lists);
    assert_eq!((seen.delivery, seen.dmarc, seen.server), (Some(MAIL), Some(Reports::default()), None));
}

#[test]
fn a_listing_belongs_to_the_list_that_said_it() {
    let seen = found(&server(First::Listed, Seen::Known(MAIL), Seen::NotKnown), Some(IP), false);
    assert_eq!((seen.lists[0].id, &seen.lists[0].status), (DNSBLS[0].id, &BlStatus::Listed("127.0.0.4".to_string())));
    assert!(seen.lists[1..].iter().all(|l| l.status == BlStatus::Clear), "{:?}", seen.lists);
}

#[test]
fn with_a_relay_the_reverse_name_is_not_asked_and_only_the_lists_about_the_domain_are() {
    let seen = found(&quiet(), Some(IP), true);
    assert_eq!(seen.rdns, None);
    assert!(!seen.lists.is_empty());
    assert!(seen.lists.iter().all(|l| l.target == rep_dnsbl::Target::Domain), "{:?}", seen.lists);
    assert!(lists_for(true).iter().all(|l| l.target == rep_dnsbl::Target::Domain));
    assert_eq!(lists_for(false).len(), DNSBLS.len());
    assert!(lists_for(true).len() < DNSBLS.len());
}

#[test]
fn a_server_that_cannot_be_reached_leaves_the_lists_empty_and_says_why() {
    let seen = found(&Server::down(), Some(IP), false);
    assert_eq!(seen.server.as_ref().map(|w| w.key.as_str()), Some("azworkspace-ssh-timeout"));
    assert!(seen.lists.is_empty() && seen.delivery.is_none() && seen.dmarc.is_none());
    assert_eq!(seen.rdns, Some(Rdns::Confirmed("mail.example.org".to_string())), "the reverse name does not need the server");
}

/// Fewer answers than names: nobody can say which list an answer is from.
#[test]
fn an_answer_that_does_not_fit_the_question_is_told_in_words_and_nothing_is_made_up() {
    let short = Server::says(Done::Reputation(Reputation { names: vec![Seen::Known(Vec::new())], deliveries: Seen::Known(MAIL), reports: Seen::NotKnown }));
    for server in [short, Server::says(Done::TimerSet)] {
        let seen = found(&server, Some(IP), false);
        assert_eq!(seen.server.as_ref().map(|w| w.key.as_str()), Some("azworkspace-gap-answer-unreadable"));
        assert!(seen.lists.is_empty() && seen.delivery.is_none() && seen.dmarc.is_none());
    }
}

#[test]
fn a_part_that_is_not_known_leaves_the_rest_of_the_look_alone() {
    let seen = found(&server(First::Clear, Seen::Known(MAIL), Seen::NotKnown), Some(IP), false);
    assert_eq!(seen.dmarc, None, "nothing is said about the reports, not even none yet");
    assert_eq!((seen.lists.len(), seen.delivery, seen.server), (DNSBLS.len(), Some(MAIL), None));
    assert_eq!(found(&server(First::Clear, Seen::NotKnown, Seen::NotKnown), Some(IP), false).delivery, None);
}

#[test]
fn a_server_with_no_address_has_no_reverse_name_and_the_domain_is_still_looked_at() {
    let seen = found(&quiet(), None, false);
    assert_eq!((seen.ip, seen.rdns, seen.lists.len()), (None, None, 1));
    assert!(seen.delivery.is_some() && seen.dmarc.is_some());
}

#[test]
fn a_domain_that_is_none_asks_nobody() {
    let server = quiet();
    let seen = look(&server, &dns(), "$(reboot)", Some(IP.to_string()), false, &Limits::default());
    assert_eq!(seen.server.map(|w| w.key), Some("azworkspace-rep-look-failed".to_string()));
    assert!(server.orders().is_empty());
}
