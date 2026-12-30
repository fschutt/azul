//! A mail server for the tests, with everything that can open a mailbox or send its mail elsewhere.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::{mail_test, MailServer, Posted};
use crate::server::bed::Bed;

/// `Basic admin:...`
pub(super) const ADMIN: &str = "Basic YWRtaW46";

/// What goes wrong at the mail server.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fails {
    Nothing,
    /// The address belongs to a group.
    Group,
    /// It refuses the change.
    Change,
    /// The connection ends before the answer to the change.
    Line,
    /// It says that it changed the password, and an app password is still there.
    WaysIn,
    /// Programs stay signed in, also when they are ended by their names.
    Programs,
    /// It does not list the programs.
    ProgramList,
    Notices,
    /// Rules and scripts stay on, also when they are switched off.
    Rules,
}

/// A mail server with `anna` at two domains.
pub(super) struct Stalwart {
    pub(super) fails: Cell<Fails>,
    pub(super) ways: RefCell<Vec<&'static str>>,
    pub(super) programs: RefCell<Vec<&'static str>>,
    pub(super) notices: Cell<usize>,
    /// What sends mail elsewhere: the rules `r1` and `r3`, the `script` and the `vacation`.
    pub(super) sends: RefCell<BTreeSet<&'static str>>,
    /// Whether the programs end with the password by themselves.
    pub(super) ends_programs: Cell<bool>,
    pub(super) description: RefCell<Option<String>>,
    pub(super) changes: RefCell<Vec<Value>>,
    /// Who signed in and what was called.
    pub(super) calls: RefCell<Vec<(String, String)>>,
}

fn numbered(ways: &[&str]) -> Value {
    Value::Object(ways.iter().enumerate().map(|(number, kind)| (number.to_string(), json!({ "@type": kind, "credentialId": number.to_string(), "secret": "***" }))).collect())
}

impl Stalwart {
    fn sends(&self, what: &str) -> bool {
        self.sends.borrow().contains(what)
    }

    fn stop(&self, what: &str) {
        if self.fails.get() != Fails::Rules {
            self.sends.borrow_mut().remove(what);
        }
    }

    fn answer(&self, method: &str, asked: &Value) -> Value {
        let fails = self.fails.get();
        match method {
            "x:Domain/get" => json!({ "list": [{ "id": "d1", "name": "one.example" }, { "id": "d2", "name": "two.example" }] }),
            "x:Account/query" => json!({ "ids": ["a", "b"] }),
            "x:Account/get" => json!({ "list": [
                { "id": "b", "@type": "User", "name": "anna", "domainId": "d2", "credentials": numbered(&["Password", "AppPassword"]) },
                { "id": "a", "@type": if fails == Fails::Group { "Group" } else { "User" }, "name": "anna", "domainId": "d1", "description": self.description.borrow().clone(), "credentials": numbered(&self.ways.borrow()) },
            ] }),
            "x:Account/set" if fails == Fails::Change => json!({ "notUpdated": { "a": { "type": "forbidden" } } }),
            "x:Account/set" => {
                let change = &asked["update"]["a"];
                self.changes.borrow_mut().push(change.clone());
                if change.get("credentials").is_none() {
                    let mut ways = self.ways.borrow_mut();
                    if !ways.contains(&"Password") {
                        ways.push("Password");
                    }
                } else if fails != Fails::WaysIn {
                    *self.ways.borrow_mut() = vec!["Password"];
                }
                if self.ends_programs.get() {
                    self.programs.borrow_mut().clear();
                }
                json!({ "updated": { "a": null } })
            }
            "x:OAuthGrant/get" => json!({ "list": self.programs.borrow().iter().map(|id| json!({ "id": id })).collect::<Vec<_>>() }),
            "x:OAuthGrant/set" => {
                if fails != Fails::Programs {
                    self.programs.borrow_mut().retain(|id| !asked["destroy"].as_array().unwrap().contains(&json!(id)));
                }
                json!({})
            }
            "PushSubscription/get" => json!({ "list": (0..self.notices.get()).map(|id| json!({ "id": id.to_string() })).collect::<Vec<_>>() }),
            "PushSubscription/set" => {
                if fails != Fails::Notices {
                    self.notices.set(0);
                }
                json!({})
            }
            // a rule that is on may leave it out
            "x:MailRule/get" => {
                let third = if self.sends("r3") { json!({ "id": "r3" }) } else { json!({ "id": "r3", "isEnabled": false }) };
                json!({ "list": [{ "id": "r1", "isEnabled": self.sends("r1") }, { "id": "r2", "isEnabled": false }, third] })
            }
            "SieveScript/get" => json!({ "list": [{ "id": "s1", "isActive": self.sends("script") }, { "id": "s2", "isActive": false }] }),
            "VacationResponse/get" => json!({ "list": [{ "id": "singleton", "isEnabled": self.sends("vacation") }] }),
            "x:MailRule/set" => {
                for (rule, change) in asked["update"].as_object().unwrap() {
                    assert_eq!(*change, json!({ "isEnabled": false }));
                    self.stop(rule);
                }
                json!({})
            }
            "SieveScript/set" => {
                assert_eq!(asked["onSuccessDeactivateScript"], true);
                self.stop("script");
                json!({})
            }
            "VacationResponse/set" => {
                assert_eq!(asked["update"], json!({ "singleton": { "isEnabled": false } }));
                self.stop("vacation");
                json!({})
            }
            other => panic!("{other} was not expected"),
        }
    }
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, _user: u32, login: &str, body: &[u8]) -> Posted {
        let request: Value = serde_json::from_slice(body).unwrap();
        let mut answers = Vec::new();
        for call in request["methodCalls"].as_array().unwrap() {
            let method = call[0].as_str().unwrap();
            self.calls.borrow_mut().push((login.to_string(), method.to_string()));
            // only the mailbox itself sees who is told about its mail
            assert_eq!(method.starts_with("PushSubscription"), !login.starts_with(ADMIN), "{method}");
            if method.ends_with("/set") && !["x:Account/set", "PushSubscription/set"].contains(&method) {
                assert_eq!(call[1]["accountId"], "a", "the mailbox at the other domain is not touched");
            }
            let answer = self.answer(method, &call[1]);
            if method == "x:Account/set" && self.fails.get() == Fails::Line {
                return Posted::NotKnown;
            }
            if method == "x:OAuthGrant/get" && self.fails.get() == Fails::ProgramList {
                answers.push(json!(["error", { "type": "forbidden" }, call[2]]));
            } else {
                answers.push(json!([method, answer, call[2]]));
            }
        }
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": answers }).to_string().into_bytes()))
    }
}

pub(super) fn bed(name: &str, fails: Fails) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart {
        fails: Cell::new(fails),
        ways: RefCell::new(vec!["Password", "AppPassword", "AppPassword", "ApiKey"]),
        programs: RefCell::new(vec!["g1", "g2"]),
        notices: Cell::new(3),
        sends: RefCell::default(),
        ends_programs: Cell::new(true),
        description: RefCell::new(Some("Anna Berg".to_string())),
        changes: RefCell::default(),
        calls: RefCell::default(),
    });
    mail_test::with(&bed, Box::new(stalwart.clone()));
    (bed, stalwart)
}
