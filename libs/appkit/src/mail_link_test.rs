//! A link to a mail address has one receiver, whoever wrote the address.

use super::*;

fn to(link: &str) -> MailLink {
    MailLink::To(link.to_string())
}

#[test]
fn an_address_is_a_link() {
    assert_eq!(mail_link(" anna.berg+news@example.org "), to("mailto:anna.berg%2Bnews@example.org"));
    assert_eq!(mail_link("m\u{fc}ller@example.org"), to("mailto:m%C3%BCller@example.org"));
}

/// The contact card of a stranger: everything after the address is part of its name, no field of the mail.
#[test]
fn an_address_adds_no_receiver_and_no_text() {
    assert_eq!(mail_link("service@bank.example?bcc=evil"), to("mailto:service@bank.example%3Fbcc%3Devil"));
    assert_eq!(mail_link("service@bank.example&body=pay#now%0A"), to("mailto:service@bank.example%26body%3Dpay%23now%250A"));
    for text in [
        "service@bank.example?bcc=evil@evil.example",
        "service@bank.example,evil@evil.example",
        "service@bank.example,evil",
        "service@bank.example;evil",
        "Bank <service@bank.example>",
        "service@bank.example\r\nbcc:evil",
        "\u{202e}service@bank.example",
        "service",
        "@bank.example",
        "service@",
        "",
    ] {
        assert_eq!(mail_link(text), MailLink::NotOneAddress, "{text:?}");
    }
}
