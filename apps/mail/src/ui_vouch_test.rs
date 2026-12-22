//! The mark beside a sender: whose it is, and when there is none.

use azcontacts_core::contact::{Contact, Labeled};

use super::*;

fn book(people: &[(&str, &[&str])]) -> Book {
    let contacts = people
        .iter()
        .enumerate()
        .map(|(n, (name, emails))| Contact {
            uid: n.to_string(),
            given: (*name).to_string(),
            emails: emails.iter().map(|email| Labeled::new("home", email)).collect(),
            ..Contact::default()
        })
        .collect();
    Book::of(contacts, &["mygarden.example"])
}

fn sent(domain: &str) -> Vouch {
    Vouch::Sent(domain.to_string())
}

#[test]
fn the_mark_is_for_the_domain_that_is_shown_and_no_other() {
    let nobody = book(&[]);
    let mark = |vouch: Option<Vouch>, from: &str| mark_of(&nobody, vouch.as_ref(), from);
    assert_eq!(mark(Some(sent("shop.example")), "News <news@shop.example>"), Mark::Sent(String::from("shop.example")));
    assert_eq!(mark(Some(sent("shop.example")), "News <News@SHOP.example>"), Mark::Sent(String::from("shop.example")));
    for from in ["Boss <boss@bank.example>", "news@mail.shop.example", "\"news@shop.example\" <boss@bank.example>", "boss@bank.example, news@shop.example", ""] {
        assert_eq!(mark(Some(sent("shop.example")), from), Mark::None, "{from:?}");
        assert_eq!(mark(Some(Vouch::Denied(String::from("shop.example"))), from), Mark::None, "{from:?}");
    }
    assert_eq!(mark(Some(Vouch::Denied(String::from("bank.example"))), "boss@bank.example"), Mark::Denied(String::from("bank.example")));
    assert_eq!((mark(None, "news@shop.example"), mark(Some(Vouch::Nothing), "news@shop.example")), (Mark::None, Mark::None));
    // Until the contacts were read nobody can say that it is not somebody the person knows under another address.
    assert_eq!(mark_of(&Book::default(), Some(&sent("shop.example")), "news@shop.example"), Mark::None);
}

#[test]
fn a_known_name_with_another_address_gets_no_mark() {
    let known = book(&[("Anna Berg", &["anna@example.org", "berg@work.example"]), ("Anna Berg", &["other.anna@example.net"]), ("Shop", &[])]);
    let mark = |from: &str, domain: &str| mark_of(&known, Some(&sent(domain)), from);
    for (from, domain) in [
        ("Anna Berg <anna@example.org>", "example.org"),
        ("Anna Berg <BERG@work.example>", "work.example"),
        ("Anna Berg <other.anna@example.net>", "example.net"),
        ("Anna <anna.x@free.example>", "free.example"),
        // A contact without an address says nothing about addresses.
        ("Shop <news@shop.example>", "shop.example"),
    ] {
        assert_eq!(mark(from, domain), Mark::Sent(domain.to_string()), "{from}");
    }
    for (from, domain) in [
        ("Anna Berg <anna.berg@free.example>", "free.example"),
        ("\"Berg, Anna\" <anna.berg@free.example>", "free.example"),
        ("ANNA  BERG <x@example.org>", "example.org"),
        ("\"Ánna Berg.\" <x@free.example>", "free.example"),
    ] {
        assert_eq!(mark(from, domain), Mark::OtherAddress, "{from}");
    }
    assert_eq!(mark_of(&known, None, "Anna Berg <x@free.example>"), Mark::OtherAddress, "also for mail nobody looked at");
}

#[test]
fn a_domain_that_only_looks_like_a_known_one_gets_no_mark() {
    let known = book(&[("Anna Berg", &["anna@bergwerk-harz.de"])]);
    let mark = |domain: &str| mark_of(&known, Some(&sent(domain)), &format!("Somebody <x@{domain}>"));
    for domain in ["paypa1.com", "paypal.com.evil.example", "bergwerk-harz.de.evil.example", "xn--pypal-4ve.com"] {
        assert_eq!(mark(domain), Mark::OtherAddress, "{domain}");
    }
    for domain in ["paypal.com", "bergwerk-harz.de", "mail.bergwerk-harz.de", "mygarden.example", "shop.example"] {
        assert_eq!(mark(domain), Mark::Sent(domain.to_string()), "{domain}");
        assert_eq!(mark(domain), Mark::Sent(domain.to_string()), "{domain}, asked again");
    }
}
