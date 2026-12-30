//! A mail server with one mailbox, whose password is `right`.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use azlin_orders::{testing::HOSTILE, Ended};
use serde_json::Value;
use zeroize::Zeroizing;

use super::*;
use crate::{
    mail::Order,
    server::{
        bed::Bed,
        mail::{mail_test, Posted},
    },
    Done as RootDone, No as RootNo, Order as RootOrder,
};

struct Stalwart {
    hands_in: Cell<HandedIn>,
    /// The look at which the message is there.
    arrives: Cell<usize>,
    looks: Cell<usize>,
    waits: Cell<usize>,
    messages: RefCell<Vec<String>>,
    deleted: RefCell<Vec<Value>>,
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, _user: u32, login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        let calls = request["methodCalls"].as_array().unwrap();
        let mut answers = Vec::new();
        for call in calls {
            let method = call[0].as_str().unwrap();
            if method.starts_with("Email/") {
                if login != &*basic("anna@example.org", "right") {
                    return Posted::No(No::NotLetIn);
                }
                assert_eq!(call[1]["accountId"], "a");
            }
            let answer = match method {
                "x:Domain/get" => json!({ "list": [{ "id": "d", "name": "example.org" }] }),
                "x:Account/query" => json!({ "ids": ["a"] }),
                "x:Account/get" => json!({ "list": [{ "id": "a", "@type": "User", "name": "anna", "domainId": "d" }] }),
                "Email/query" => {
                    // the first look only tries the password
                    let look = self.looks.replace(self.looks.get() + 1);
                    let mark = call[1]["filter"]["subject"].as_str().unwrap();
                    assert!(self.messages.borrow().iter().all(|message| message.contains(&format!("\r\nSubject: Azlin test mail {mark}\r\n"))));
                    let there = look > 0 && look >= self.arrives.get();
                    json!({ "ids": if there { vec!["m1"] } else { Vec::new() } })
                }
                "Email/set" => {
                    self.deleted.borrow_mut().push(call[1]["destroy"].clone());
                    json!({})
                }
                other => panic!("{other} was not expected"),
            };
            answers.push(json!([method, answer, call[2]]));
        }
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }

    fn hand_in(&self, _user: u32, to: &Address, message: &str) -> HandedIn {
        assert_eq!(to.to_string(), "anna@example.org");
        self.messages.borrow_mut().push(message.to_string());
        self.hands_in.get()
    }

    fn wait(&self) {
        self.waits.set(self.waits.get() + 1);
    }
}

fn tries(name: &str, hands_in: HandedIn, arrives: usize, password: &str) -> (Ended<RootDone, RootNo>, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart {
        hands_in: Cell::new(hands_in),
        arrives: Cell::new(arrives),
        looks: Cell::default(),
        waits: Cell::default(),
        messages: RefCell::default(),
        deleted: RefCell::default(),
    });
    mail_test::with(&bed, Box::new(stalwart.clone()));
    let address = Address::try_from("anna@example.org".to_string()).unwrap();
    let ended = bed.owned.own(RootOrder::Mail(Order::TryMailbox { address, password: SecretText::new(password.to_string()) }));
    (ended, stalwart)
}

fn done(tried: Tried) -> Ended<RootDone, RootNo> {
    Ended::Done(RootDone::Mail(Done::Tried(tried)))
}

#[test]
fn the_message_is_found_in_the_mailbox_and_deleted() {
    let (ended, stalwart) = tries("trial-arrives", HandedIn::Taken, 3, "right");
    assert_eq!(ended, done(Tried::Arrived { seconds: 0 }));
    assert_eq!((stalwart.waits.get(), stalwart.messages.borrow().len()), (2, 1));
    assert_eq!(*stalwart.deleted.borrow(), [json!(["m1"])]);
}

/// The connection ended before the mail server said whether it took the message. The mailbox knows.
#[test]
fn a_message_without_an_answer_is_looked_for_too() {
    assert_eq!(tries("trial-not-known", HandedIn::NotKnown, 1, "right").0, done(Tried::Arrived { seconds: 0 }));
}

#[test]
fn a_message_that_does_not_come_is_not_waited_for_without_an_end() {
    let (ended, stalwart) = tries("trial-late", HandedIn::Taken, usize::MAX, "right");
    assert_eq!(ended, done(Tried::Late { seconds: 0 }));
    assert_eq!((stalwart.waits.get(), stalwart.deleted.borrow().len()), (LOOKS, 0));
}

#[test]
fn a_mail_server_that_does_not_take_it_is_its_own_answer() {
    assert_eq!(tries("trial-refused", HandedIn::NotTaken, 1, "right").0, done(Tried::NotTaken));
    assert_eq!(tries("trial-no-listener", HandedIn::No(No::OtherProgram), 1, "right").0, Ended::No(RootNo::Mail(No::OtherProgram)));
}

#[test]
fn a_wrong_password_sends_nothing() {
    for (number, password) in ["wrong"].iter().chain(HOSTILE).enumerate() {
        let (ended, stalwart) = tries(&format!("trial-password-{number}"), HandedIn::Taken, 1, password);
        assert!(ended == done(Tried::NotLetIn) || ended == Ended::No(RootNo::Mail(No::NoPassword)), "{password:?}");
        assert!(stalwart.messages.borrow().is_empty());
    }
}
