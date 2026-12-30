//! A mail server that keeps its routes, its rules for connections and its rules for the mail.

use std::{cell::RefCell, num::NonZeroU16, rc::Rc};

use azlin_orders::{Ended, SecretText};
use zeroize::Zeroizing;

use super::*;
use crate::{
    names::{DnsName, Host},
    server::{bed::Bed, mail::Posted},
    No as RootNo, Order as RootOrder,
};

/// The change at which something goes wrong, and what.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
    Nothing,
    Refuses(&'static str),
    /// It does what was asked, and the connection ends before the answer.
    Silent(&'static str),
}

struct Stalwart {
    fails: RefCell<Fails>,
    /// What is there: which kind, its id, and what it holds.
    there: RefCell<Vec<(String, String, Value)>>,
    rules: RefCell<Value>,
    /// The changes in their order.
    changes: RefCell<Vec<String>>,
}

impl Stalwart {
    fn names(&self, kind: &str) -> Vec<String> {
        self.there.borrow().iter().filter(|(of, _, _)| of == kind).map(|(_, _, what)| what["name"].as_str().unwrap().to_string()).collect()
    }

    fn change(&self, kind: &str, asked: &Value) -> Value {
        if let Some(gone) = asked["destroy"].as_array() {
            self.there.borrow_mut().retain(|(_, id, _)| !gone.contains(&json!(id)));
            return json!({ "destroyed": gone });
        }
        if kind == "x:MtaOutboundStrategy" {
            *self.rules.borrow_mut() = asked["update"]["singleton"].clone();
            return json!({ "updated": { "singleton": null } });
        }
        let id = format!("i{}", self.changes.borrow().len());
        if kind != "x:Action" {
            self.there.borrow_mut().push((kind.to_string(), id.clone(), asked["create"]["new"].clone()));
        }
        json!({ "created": { "new": { "id": id } } })
    }
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, _user: u32, _login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        let mut answers = Vec::new();
        for call in request["methodCalls"].as_array().unwrap() {
            let method = call[0].as_str().unwrap();
            let (kind, what) = method.split_once('/').unwrap();
            let answer = if what == "get" {
                let list: Vec<Value> = self.there.borrow().iter().filter(|(of, _, _)| of == kind).map(|(_, id, what)| json!({ "id": id, "description": what["description"] })).collect();
                json!({ "list": list })
            } else {
                self.changes.borrow_mut().push(method.to_string());
                match *self.fails.borrow() {
                    Fails::Refuses(at) if at == method => json!({ "notCreated": { "new": { "type": "forbidden" } }, "notUpdated": { "singleton": { "type": "forbidden" } } }),
                    Fails::Silent(at) if at == method => {
                        self.change(kind, &call[1]);
                        return Posted::NotKnown;
                    }
                    Fails::Nothing | Fails::Refuses(_) | Fails::Silent(_) => self.change(kind, &call[1]),
                }
            };
            answers.push(json!([method, answer, call[2]]));
        }
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }
}

/// A server whose owner made a route by hand.
fn bed(name: &str) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let own = json!({ "name": "relay-by-hand", "description": "to the old office" });
    let stalwart = Rc::new(Stalwart {
        fails: RefCell::new(Fails::Nothing),
        there: RefCell::new(vec![(ROUTES.to_string(), "h".to_string(), own)]),
        rules: RefCell::new(Value::Null),
        changes: RefCell::default(),
    });
    crate::server::mail::mail_test::with(&bed, Box::new(stalwart.clone()));
    (bed, stalwart)
}

fn relay(domain: &str, tls: Tls, password: &str) -> Relay {
    Relay {
        domain: DnsName::try_from(domain.to_string()).unwrap(),
        host: Host::try_from("smtp.example.net").unwrap(),
        port: NonZeroU16::new(587).unwrap(),
        tls,
        user: "sender".to_string(),
        password: SecretText::new(password.to_string()),
    }
}

fn give(bed: &Bed, relays: Vec<Relay>) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(crate::mail::Order::SetRelays { relays: Relays::try_from(relays).unwrap() }))
}

fn done(old: OldRelays) -> Ended<crate::Done, RootNo> {
    Ended::Done(crate::Done::Mail(Done::Relays(old)))
}

#[test]
fn each_domain_goes_through_its_relay_and_every_other_directly() {
    let (bed, stalwart) = bed("relays-set");
    // two domains that were one name for a route when their dots became hyphens
    assert_eq!(give(&bed, vec![relay("a-b.example", Tls::StartTls, "it's \"one\""), relay("a.b.example", Tls::FromTheStart, "two")]), done(OldRelays::Gone));
    let there = stalwart.there.borrow();
    let find = |name: &Value| {
        let name = name.as_str().unwrap().trim_matches('\'');
        there.iter().find(|(_, _, what)| what["name"] == name).map(|(_, _, what)| what.clone()).unwrap_or_else(|| panic!("no {name}"))
    };
    let rules = stalwart.rules.borrow();
    let (route, tls) = (&rules["route"], &rules["tls"]);
    assert_eq!(route["else"], "'mx'");
    assert_eq!(route["match"]["0"], json!({ "if": "is_local_domain(rcpt_domain)", "then": "'local'" }));
    assert_eq!(route["match"]["1"]["if"], "!is_local_domain(rcpt_domain) && sender_domain == 'a-b.example'");
    let (first, second) = (find(&route["match"]["1"]["then"]), find(&route["match"]["2"]["then"]));
    assert_eq!(first["auth"], json!({ "@type": "Basic", "username": "sender", "secret": { "@type": "Value", "secret": "it's \"one\"" } }));
    assert_eq!((&first["host"], &first["port"], &first["implicitTls"], &first["allowInvalidCerts"]), (&json!("smtp.example.net"), &json!(587), &json!(false), &json!(false)));
    assert_eq!((&second["auth"]["secret"]["secret"], &second["implicitTls"]), (&json!("two"), &json!(true)));
    // no connection to a relay without a valid certificate
    assert_eq!(find(&tls["match"]["0"]["then"])["startTls"], "require");
    assert_eq!(find(&tls["match"]["1"]["then"])["allowInvalidCerts"], false);
    assert_eq!(tls["match"]["2"], json!({
        "if": "retry_num > 0 && last_error == 'tls' && sender_domain != 'a-b.example' && sender_domain != 'a.b.example'",
        "then": "'invalid-tls'",
    }));
    assert_eq!(stalwart.changes.borrow().last().map(String::as_str), Some("x:Action/set"));
}

#[test]
fn a_new_list_takes_the_old_relays_out_with_their_passwords_and_leaves_what_a_person_made() {
    let (bed, stalwart) = bed("relays-again");
    assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "one")]), done(OldRelays::Gone));
    let first = stalwart.names(ROUTES);
    assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "two")]), done(OldRelays::Gone));
    let second = stalwart.names(ROUTES);
    assert_eq!((first.len(), second.len(), stalwart.names(STRATEGIES).len()), (2, 2, 1));
    assert_ne!(first, second);
    assert!(!format!("{:?}", stalwart.there.borrow()).contains("\"one\""));
    assert_eq!(give(&bed, Vec::new()), done(OldRelays::Gone));
    assert_eq!((stalwart.names(ROUTES), stalwart.names(STRATEGIES)), (vec!["relay-by-hand".to_string()], Vec::new()));
    assert_eq!(stalwart.rules.borrow()["route"]["match"].as_object().unwrap().len(), 1);
}

#[test]
fn an_order_that_stops_before_the_mail_is_turned_over_leaves_everything_as_it_was() {
    for (at, left) in [("x:MtaTlsStrategy/set", None), ("x:MtaRoute/set", Some(Left::AsBefore)), ("x:MtaOutboundStrategy/set", Some(Left::AsBefore))] {
        let (bed, stalwart) = bed("relays-refused");
        *stalwart.fails.borrow_mut() = Fails::Refuses(at);
        let why = RootNo::Mail(No::Refused);
        let expected = left.map_or(Ended::No(why), |left| Ended::Stopped { why, left });
        assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "one")]), expected, "{at}");
        assert_eq!((stalwart.names(ROUTES), stalwart.names(STRATEGIES)), (vec!["relay-by-hand".to_string()], Vec::new()), "{at}");
        assert_eq!(*stalwart.rules.borrow(), Value::Null, "{at}");
    }
}

#[test]
fn after_a_lost_answer_nobody_says_what_holds_and_the_next_order_puts_it_right() {
    for at in ["x:MtaTlsStrategy/set", "x:MtaRoute/set", "x:MtaOutboundStrategy/set"] {
        let (bed, stalwart) = bed("relays-silent");
        *stalwart.fails.borrow_mut() = Fails::Silent(at);
        assert!(matches!(give(&bed, vec![relay("a.example", Tls::StartTls, "one")]), Ended::NotKnown(_)), "{at}");
        *stalwart.fails.borrow_mut() = Fails::Nothing;
        assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "two")]), done(OldRelays::Gone), "{at}");
        assert_eq!((stalwart.names(ROUTES).len(), stalwart.names(STRATEGIES).len()), (2, 1), "{at}");
        assert!(!format!("{:?}", stalwart.there.borrow()).contains("\"one\""), "{at}");
    }
}

#[test]
fn rules_that_are_not_taken_up_keep_the_routes_of_before() {
    let (bed, stalwart) = bed("relays-not-reloaded");
    assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "one")]), done(OldRelays::Gone));
    *stalwart.fails.borrow_mut() = Fails::Refuses("x:Action/set");
    assert_eq!(give(&bed, Vec::new()), Ended::Stopped { why: RootNo::Mail(No::NotReloaded), left: Left::Changed });
    assert_eq!(stalwart.names(ROUTES).len(), 2, "the mail still goes through the relay of before");
}

#[test]
fn an_old_relay_that_does_not_go_is_told() {
    let (bed, stalwart) = bed("relays-stay");
    assert_eq!(give(&bed, vec![relay("a.example", Tls::StartTls, "one")]), done(OldRelays::Gone));
    *stalwart.fails.borrow_mut() = Fails::Refuses("x:MtaRoute/set");
    assert_eq!(give(&bed, Vec::new()), done(OldRelays::Stay));
}
