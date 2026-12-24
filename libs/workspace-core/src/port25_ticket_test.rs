//! The ticket call: what is previewed is what is sent, one call and never a second, the key is in
//! the headers only, every failure has words, and the key store keeps the ticket key apart from the
//! one an earlier version kept for servers. The transport records the calls; nothing here reaches a real provider.

use std::sync::Mutex;

use azul_crypto::compat::ovh_request_signature;
use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::vm::{
    token::TokenVault,
    unblock::{of, ticket, TicketFields},
};

/// A transport that records every call and answers from a list, in order.
struct Recorded {
    calls: Mutex<Vec<HttpCall>>,
    answers: Mutex<Vec<Result<HttpReply, String>>>,
}

impl Recorded {
    fn new(answers: Vec<Result<HttpReply, String>>) -> Recorded {
        Recorded { calls: Mutex::new(Vec::new()), answers: Mutex::new(answers.into_iter().rev().collect()) }
    }

    fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Recorded {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        self.answers.lock().unwrap().pop().unwrap_or_else(|| Err("no answer left".to_string()))
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn reply_headers(status: u16, headers: &[(&str, &str)], body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: headers.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(), body: body.to_string().into_bytes() })
}

fn header<'a>(call: &'a HttpCall, name: &str) -> Option<&'a str> {
    call.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
}

fn body(call: &HttpCall) -> Value {
    serde_json::from_slice(&call.body).unwrap_or(Value::Null)
}

fn ticket_of(id: &str) -> (&'static Unblock, Ticket) {
    let entry = of(id).expect("the row is there");
    let fields = TicketFields { domain: "example.org", server_address: "203.0.113.10", purpose: "Mail server of a small business", contact_name: Some("Ada Lovelace"), volume_per_day: Some(200), auth_ready: true };
    (entry, ticket(entry, &fields).expect("the ticket is written"))
}

const TOKEN: &str = "tok-Zq83LmVx0pQ7aRt5BnYc2";

fn token() -> TicketKey {
    token_key(TOKEN).expect("a token")
}

fn ovh(region: &str) -> TicketKey {
    ovh_key("app-key-1234", "app-secret-5678", "consumer-key-9012", region).expect("an OVHcloud key")
}

#[test]
fn only_linode_vultr_and_ovhcloud_have_a_ticket_call() {
    let ways: Vec<(&str, Option<Way>)> = crate::vm::unblock::TABLE.iter().map(|row| (row.id, Way::of(row))).collect();
    let with: Vec<&str> = ways.iter().filter(|(_, w)| w.is_some()).map(|(id, _)| *id).collect();
    assert_eq!(with, vec!["linode", "vultr", "ovhcloud"], "{ways:?}");
    // a row whose API has no call: nothing to preview, nothing to send
    let (_, ticket) = ticket_of("linode");
    let entry = of("hetzner").expect("a row");
    let error = preview(entry, &ticket).expect_err("hetzner has no ticket call");
    assert_eq!(error.key, "azworkspace-port25-send-none");
    let recorded = Recorded::new(vec![]);
    let error = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect_err("hetzner has no ticket call");
    assert_eq!(error.key, "azworkspace-port25-send-none");
    assert!(recorded.calls().is_empty());
}

#[test]
fn the_preview_is_the_text_that_is_sent_cut_to_the_cap_of_the_provider() {
    for id in ["linode", "vultr", "ovhcloud"] {
        let (entry, ticket) = ticket_of(id);
        let shown = preview(entry, &ticket).expect("a preview");
        let api = entry.ticket_api.value.expect("a call");
        assert_eq!((shown.provider, shown.method, shown.url.as_str(), shown.scope), (entry.name, "POST", api.url, api.scope), "{id}");
        assert_eq!(shown.own_key, api.own_key);
        assert!(shown.subject.chars().count() <= api.summary_max as usize, "{id}");
        assert!(shown.body.chars().count() <= api.description_max as usize, "{id}");
        assert!(shown.body.contains("port 25") && shown.body.contains("example.org"), "{id}");
        // the call carries what the preview shows
        let (key, answers) = if id == "ovhcloud" { (ovh("eu"), vec![reply(200, &json!(1_700_000_000)), reply(200, &json!({ "ticketId": 5 }))]) } else { (token(), vec![reply(200, &json!({ "id": 1 }))]) };
        let recorded = Recorded::new(answers);
        send(entry, &ticket, &key, &recorded, &Limits::default()).expect("sent");
        let sent = body(recorded.calls().last().expect("a call"));
        let texts: Vec<&str> = sent.as_object().expect("an object").values().filter_map(Value::as_str).collect();
        assert!(texts.contains(&shown.subject.as_str()) && texts.contains(&shown.body.as_str()), "{id}: {sent}");
    }
}

#[test]
fn a_long_text_is_cut_to_the_cap_and_the_preview_says_so() {
    let (entry, mut ticket) = ticket_of("linode");
    ticket.body = "x".repeat(70_000);
    let shown = preview(entry, &ticket).expect("a preview");
    assert_eq!(shown.body.chars().count(), 65_000);
    assert!(shown.notes.iter().any(|n| n.key == "azworkspace-port25-send-cut-text"), "{:?}", shown.notes);
}

#[test]
fn linode_gets_one_post_with_the_token_in_the_header_only() {
    let (entry, ticket) = ticket_of("linode");
    let recorded = Recorded::new(vec![reply(200, &json!({ "id": 12345, "summary": "x" }))]);
    let sent = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect("sent");
    assert_eq!(sent, Sent { id: "12345".to_string() });
    let calls = recorded.calls();
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!((call.method, call.url.as_str()), (Method::Post, "https://api.linode.com/v4/support/tickets"));
    assert_eq!(header(call, "Authorization"), Some(format!("Bearer {TOKEN}").as_str()));
    let sent = body(call);
    assert_eq!(sent["summary"].as_str(), Some(ticket.subject.as_str()));
    assert_eq!(sent["description"].as_str(), Some(ticket.body.as_str()));
    assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN));
}

#[test]
fn vultr_gets_subject_and_description_and_the_id_is_read_under_ticket() {
    let (entry, ticket) = ticket_of("vultr");
    let recorded = Recorded::new(vec![reply(201, &json!({ "ticket": { "id": "ab-12" } }))]);
    let sent = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect("sent");
    assert_eq!(sent.id, "ab-12");
    let call = &recorded.calls()[0];
    assert_eq!(call.url, "https://api.vultr.com/v2/tickets");
    let sent = body(call);
    assert_eq!(sent["subject"].as_str(), Some(ticket.subject.as_str()));
    assert_eq!(sent["description"].as_str(), Some(ticket.body.as_str()));
}

#[test]
fn a_good_answer_without_an_id_is_a_ticket_without_a_number() {
    let (entry, ticket) = ticket_of("vultr");
    let recorded = Recorded::new(vec![reply(200, &json!({}))]);
    assert_eq!(send(entry, &ticket, &token(), &recorded, &Limits::default()).expect("sent").id, "");
}

#[test]
fn ovhcloud_asks_the_time_of_the_server_and_signs_the_post_with_it() {
    let (entry, ticket) = ticket_of("ovhcloud");
    let recorded = Recorded::new(vec![reply(200, &json!(1_700_000_123)), reply(200, &json!({ "ticketId": 5, "ticketNumber": 77, "messageId": 9 }))]);
    let sent = send(entry, &ticket, &ovh("eu"), &recorded, &Limits::default()).expect("sent");
    assert_eq!(sent.id, "77");
    let calls = recorded.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!((calls[0].method, calls[0].url.as_str()), (Method::Get, "https://eu.api.ovh.com/v1/auth/time"));
    let post = &calls[1];
    assert_eq!((post.method, post.url.as_str()), (Method::Post, "https://eu.api.ovh.com/v1/support/tickets/create"));
    assert_eq!(header(post, "X-Ovh-Application"), Some("app-key-1234"));
    assert_eq!(header(post, "X-Ovh-Consumer"), Some("consumer-key-9012"));
    assert_eq!(header(post, "X-Ovh-Timestamp"), Some("1700000123"));
    let want = ovh_request_signature("app-secret-5678", "consumer-key-9012", "POST", &post.url, &String::from_utf8_lossy(&post.body), 1_700_000_123);
    assert_eq!(header(post, "X-Ovh-Signature"), Some(want.as_str()));
    assert!(want.starts_with("$1$"));
    assert!(header(post, "Authorization").is_none());
    let sent = body(post);
    assert_eq!((sent["subject"].as_str(), sent["category"].as_str()), (Some(ticket.subject.as_str()), Some("assistance")));
    assert_eq!(sent["body"].as_str(), Some(ticket.body.as_str()));
    // the secret of the application is never in a header or the body
    for (_, value) in &post.headers {
        assert!(!value.contains("app-secret-5678"));
    }
    assert!(!String::from_utf8_lossy(&post.body).contains("app-secret-5678"));
}

#[test]
fn the_region_of_an_ovhcloud_key_picks_one_of_three_known_hosts() {
    let (entry, ticket) = ticket_of("ovhcloud");
    for (region, host) in [("ca", "https://ca.api.ovh.com/v1"), ("us", "https://api.us.ovhcloud.com/v1"), ("", "https://eu.api.ovh.com/v1"), ("evil.example", "https://eu.api.ovh.com/v1")] {
        let key = ovh_key("a", "b", "c", region);
        let Ok(key) = key else {
            assert_eq!(region, "evil.example", "only an unknown region is refused");
            continue;
        };
        let recorded = Recorded::new(vec![reply(200, &json!(1)), reply(200, &json!({}))]);
        send(entry, &ticket, &key, &recorded, &Limits::default()).expect("sent");
        assert_eq!(recorded.calls()[1].url, format!("{host}/support/tickets/create"), "{region}");
    }
}

#[test]
fn ovhcloud_without_the_time_of_its_server_sends_nothing() {
    let (entry, ticket) = ticket_of("ovhcloud");
    for first in [Err("down".to_string()), reply(500, &json!({})), reply(200, &json!("soon"))] {
        let recorded = Recorded::new(vec![first]);
        let error = send(entry, &ticket, &ovh("eu"), &recorded, &Limits::default()).expect_err("not sent");
        assert_eq!(error.key, "azworkspace-port25-send-not-sent");
        assert!(recorded.calls().iter().all(|c| c.method == Method::Get), "no ticket was sent");
    }
}

#[test]
fn a_key_of_the_wrong_kind_sends_nothing() {
    for (id, key) in [("linode", ovh("eu")), ("ovhcloud", token())] {
        let (entry, ticket) = ticket_of(id);
        let recorded = Recorded::new(vec![]);
        let error = send(entry, &ticket, &key, &recorded, &Limits::default()).expect_err("wrong key");
        assert_eq!(error.key, "azworkspace-port25-key-wrong", "{id}");
        assert!(recorded.calls().is_empty(), "{id}");
        assert_eq!(save_key(entry, &key, &MemoryKeyring::new()).expect_err("not saved").key, "azworkspace-port25-key-wrong");
    }
}

#[test]
fn every_failure_has_its_own_words_and_the_call_is_never_repeated() {
    let (entry, ticket) = ticket_of("linode");
    let cases: Vec<(Result<HttpReply, String>, &str)> = vec![
        (reply(401, &json!({ "errors": [{ "reason": "Invalid Token" }] })), "azworkspace-port25-send-err-key"),
        (reply(403, &json!({ "errors": [{ "reason": "Unauthorized" }] })), "azworkspace-port25-send-err-permission"),
        (reply_headers(429, &[("Retry-After", "42")], &json!({ "errors": [{ "reason": "slow down" }] })), "azworkspace-port25-send-err-rate"),
        (reply(500, &json!({})), "azworkspace-port25-send-err-maybe"),
        (reply(400, &json!({ "errors": [{ "field": "summary", "reason": "too short" }] })), "azworkspace-port25-send-err-other"),
        (Err("reset".to_string()), "azworkspace-port25-send-lost"),
    ];
    for (answer, key) in cases {
        let recorded = Recorded::new(vec![answer, reply(200, &json!({ "id": 1 }))]);
        let error = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect_err("a failure");
        assert_eq!(error.key, key);
        assert_eq!(recorded.calls().len(), 1, "{key}: one call, no retry");
    }
    let recorded = Recorded::new(vec![reply_headers(429, &[("Retry-After", "42")], &json!({}))]);
    let error = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect_err("rate limit");
    assert_eq!(error.get("seconds"), Some("42"));
    let recorded = Recorded::new(vec![reply(403, &json!({}))]);
    let error = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect_err("no permission");
    assert_eq!(error.get("scope"), Some("account:read_write"));
}

#[test]
fn a_message_that_repeats_the_key_is_blanked() {
    let (entry, ticket) = ticket_of("linode");
    let recorded = Recorded::new(vec![reply(400, &json!({ "errors": [{ "reason": format!("bad token {TOKEN} given") }] }))]);
    let error = send(entry, &ticket, &token(), &recorded, &Limits::default()).expect_err("a failure");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(TOKEN), "{shown}");
    assert!(shown.contains("***"));
    let (entry, ticket) = ticket_of("ovhcloud");
    let recorded = Recorded::new(vec![reply(200, &json!(1)), reply(400, &json!({ "class": "Client::BadRequest", "message": "consumer-key-9012 and app-secret-5678 are wrong" }))]);
    let error = send(entry, &ticket, &ovh("eu"), &recorded, &Limits::default()).expect_err("a failure");
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains("consumer-key-9012") && !shown.contains("app-secret-5678"), "{shown}");
}

#[test]
fn a_key_prints_no_value() {
    assert_eq!(format!("{:?}", token()), "TicketKey::Token(***)");
    assert_eq!(format!("{:?}", ovh("eu")), "TicketKey::Ovh(***)");
}

#[test]
fn the_urls_of_the_code_are_the_urls_of_the_table() {
    for id in ["linode", "vultr"] {
        let entry = of(id).expect("a row");
        assert_eq!(url_for(entry, &token()).as_deref(), entry.ticket_api.value.map(|a| a.url), "{id}");
    }
    let entry = of("ovhcloud").expect("a row");
    assert_eq!(url_for(entry, &ovh("eu")).as_deref(), entry.ticket_api.value.map(|a| a.url));
}

#[test]
fn the_key_store_keeps_the_ticket_key_apart_from_the_one_an_earlier_version_kept_for_servers() {
    let keyring = MemoryKeyring::new();
    let entry = of("linode").expect("a row");
    assert!(load_key(entry, &keyring).expect("reads").is_none());
    // the token of an earlier version is found and said to be that
    keyring.set(&crate::vm::token::entry_name(ProviderId::Linode), "servers-token-AAAA1111").expect("set");
    let (found, source) = load_key(entry, &keyring).expect("reads").expect("a key");
    assert_eq!(source, Source::Servers);
    assert!(matches!(&found, TicketKey::Token(t) if t.expose() == "servers-token-AAAA1111"));
    // a key saved for tickets wins and leaves the other token alone
    save_key(entry, &token(), &keyring).expect("saved");
    let (found, source) = load_key(entry, &keyring).expect("reads").expect("a key");
    assert_eq!(source, Source::Ticket);
    assert!(matches!(&found, TicketKey::Token(t) if t.expose() == TOKEN));
    assert_eq!(TokenVault::new(&keyring).load(ProviderId::Linode).expect("reads").expect("kept").expose(), "servers-token-AAAA1111");
    // forgetting it brings the other token back
    forget_key(entry, &keyring).expect("forgotten");
    assert_eq!(load_key(entry, &keyring).expect("reads").expect("a key").1, Source::Servers);
    forget_key(entry, &keyring).expect("a missing entry is no error");
}

#[test]
fn an_ovhcloud_key_is_kept_whole_and_never_shared_with_the_dns_key() {
    let keyring = MemoryKeyring::new();
    let entry = of("ovhcloud").expect("a row");
    assert!(load_key(entry, &keyring).expect("reads").is_none());
    save_key(entry, &ovh("ca"), &keyring).expect("saved");
    let (found, source) = load_key(entry, &keyring).expect("reads").expect("a key");
    assert_eq!(source, Source::Ticket);
    match found {
        TicketKey::Ovh(saved) => assert_eq!((saved.get("app_key"), saved.get("region")), (Some("app-key-1234"), Some("ca"))),
        TicketKey::Token(_) => panic!("an OVHcloud key was expected"),
    }
    assert_eq!(keyring.names(), vec!["azworkspace/ticket-key/ovhcloud".to_string()]);
    // the key of the DNS zones of the same provider is another entry
    assert!(SavedKey::load(DnsProviderId::Ovh, &keyring).expect("reads").is_none());
    // text that is not a key of OVHcloud is said to be unreadable, not used
    keyring.set("azworkspace/ticket-key/ovhcloud", "not json").expect("set");
    assert_eq!(load_key(entry, &keyring).expect_err("unreadable").key, "azworkspace-port25-key-unreadable");
}

#[test]
fn what_is_typed_for_a_key_is_checked() {
    assert_eq!(token_key("has a space").expect_err("a space").key, "azworkspace-vm-token-shape");
    let long = "a".repeat(TOKEN_MAX + 1);
    for bad in ["", "   ", "tab\there", "new\nline", "bell\u{7}", "\u{fc}ber", "token\u{200b}", long.as_str()] {
        let refused = token_key(bad).expect_err("no token");
        assert_eq!((refused.key.as_str(), refused.get("max")), ("azworkspace-vm-token-shape", Some(TOKEN_MAX.to_string().as_str())), "{bad:?}");
    }
    let pasted = token_key("  a-token-0123456789\r\n").expect("the spaces and the line end of a paste are dropped");
    assert!(matches!(pasted, TicketKey::Token(token) if token.expose() == "a-token-0123456789"));
    assert_eq!(ovh_key("", "s", "c", "eu").expect_err("no application key").key, "azworkspace-prov-key-missing");
    assert_eq!(ovh_key("a", "", "c", "eu").expect_err("no secret").key, "azworkspace-prov-key-missing");
    assert_eq!(ovh_key("a", "s", "", "eu").expect_err("no consumer key").key, "azworkspace-prov-key-missing");
}
