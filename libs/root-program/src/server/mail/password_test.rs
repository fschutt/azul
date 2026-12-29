use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};

use azlin_orders::{Ended, Unsure};
use serde_json::Value;
use zeroize::Zeroizing;

use super::*;
use crate::{
    mail::{DriveCopy, Order},
    server::{
        bed::Bed,
        mail::{mail_test, Posted, SECRETS},
    },
    No as RootNo, Order as RootOrder,
};

const ANNA: &str = "/etc/azlin/mailboxes/anna@one.example.secret";
/// `Basic admin:...`
const ADMIN: &str = "Basic YWRtaW46";

/// What goes wrong at the mail server.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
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
    Rules,
}

/// A mail server with `anna` at two domains.
struct Stalwart {
    fails: Cell<Fails>,
    ways: RefCell<Vec<&'static str>>,
    programs: RefCell<Vec<&'static str>>,
    notices: Cell<usize>,
    /// Whether the programs end with the password by themselves.
    ends_programs: Cell<bool>,
    changes: RefCell<Vec<Value>>,
    /// Who signed in and what was called.
    calls: RefCell<Vec<(String, String)>>,
}

fn numbered(ways: &[&str]) -> Value {
    Value::Object(ways.iter().enumerate().map(|(number, kind)| (number.to_string(), json!({ "@type": kind, "credentialId": number, "secret": "***" }))).collect())
}

impl Stalwart {
    fn answer(&self, method: &str, asked: &Value) -> Value {
        let fails = self.fails.get();
        match method {
            "x:Domain/get" => json!({ "list": [{ "id": "d1", "name": "one.example" }, { "id": "d2", "name": "two.example" }] }),
            "x:Account/query" => json!({ "ids": ["a", "b"] }),
            "x:Account/get" => json!({ "list": [
                { "id": "b", "@type": "User", "name": "anna", "domainId": "d2", "credentials": numbered(&["Password", "AppPassword"]) },
                { "id": "a", "@type": if fails == Fails::Group { "Group" } else { "User" }, "name": "anna", "domainId": "d1", "credentials": numbered(&self.ways.borrow()) },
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
                assert_eq!(asked["accountId"], "a");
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
            "x:MailRule/get" if fails == Fails::Rules => json!({ "list": [{ "id": "r1", "isEnabled": true }, { "id": "r2", "isEnabled": false }, { "id": "r3" }] }),
            "SieveScript/get" if fails == Fails::Rules => json!({ "list": [{ "id": "s1", "isActive": true }, { "id": "s2", "isActive": false }] }),
            "x:MailRule/get" | "SieveScript/get" => json!({ "list": [] }),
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

fn bed(name: &str, fails: Fails) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart {
        fails: Cell::new(fails),
        ways: RefCell::new(vec!["Password", "AppPassword", "AppPassword", "ApiKey"]),
        programs: RefCell::new(vec!["g1", "g2"]),
        notices: Cell::new(3),
        ends_programs: Cell::new(true),
        changes: RefCell::default(),
        calls: RefCell::default(),
    });
    mail_test::with(&bed, Box::new(stalwart.clone()));
    (bed, stalwart)
}

fn renew(bed: &Bed, others: Others) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::NewPassword { address: "anna@one.example".to_string().try_into().unwrap(), others }))
}

fn renewed(bed: &Bed, others: Others) -> Renewed {
    match renew(bed, others) {
        Ended::Done(crate::Done::Mail(Done::Renewed(renewed))) => renewed,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_password_ends_everything_that_was_signed_in() {
    let (bed, stalwart) = bed("mail-renew", Fails::Nothing);
    let new = renewed(&bed, Others::End);
    let password = new.password.clone();
    assert_eq!(
        new,
        Renewed {
            password: password.clone(),
            ways_in: Seen::Known(WaysIn { app_passwords: 2, api_keys: 1, passkeys: 0, kept: 0 }),
            programs: Seen::Known(2),
            notices: Seen::Known(3),
            rules: Seen::Known(0),
            copy: DriveCopy::Written,
        }
    );
    assert_eq!(bed.owned.bed.text(ANNA), password.expose());
    // the mailbox at the other domain is not touched, and all other ways in go with the same change
    assert_eq!(*stalwart.changes.borrow(), [json!({ "credentials": { "0": { "@type": "Password", "secret": password.expose() } } })]);
}

#[test]
fn the_other_ways_in_stay_when_the_admin_wants_it() {
    let (bed, stalwart) = bed("mail-renew-keep", Fails::Nothing);
    let new = renewed(&bed, Others::Keep);
    assert_eq!(new.ways_in, Seen::Known(WaysIn { app_passwords: 0, api_keys: 0, passkeys: 0, kept: 3 }));
    // an account that had only an app password gets its password at a free number
    *stalwart.ways.borrow_mut() = vec!["AppPassword", "ApiKey"];
    let free = renewed(&bed, Others::Keep);
    assert_eq!(
        *stalwart.changes.borrow(),
        [
            json!({ "credentials/0/secret": new.password.expose(), "credentials/0/expiresAt": null }),
            json!({ "credentials/2": { "@type": "Password", "secret": free.password.expose() } }),
        ]
    );
}

#[test]
fn a_program_that_stays_signed_in_is_ended_by_its_name() {
    let (bed, stalwart) = bed("mail-renew-programs", Fails::Nothing);
    stalwart.ends_programs.set(false);
    assert_eq!(renewed(&bed, Others::End).programs, Seen::Known(2));
    assert!(stalwart.programs.borrow().is_empty());
}

#[test]
fn what_could_not_be_ended_is_said_beside_the_password() {
    for (at, fails) in [Fails::WaysIn, Fails::Programs, Fails::ProgramList, Fails::Notices, Fails::Rules].into_iter().enumerate() {
        let (bed, stalwart) = bed("mail-renew-part", fails);
        stalwart.ends_programs.set(fails != Fails::Programs);
        let new = renewed(&bed, Others::End);
        // the password is in force and is told in each of these cases
        assert_eq!((new.password.expose().len(), new.copy), (48, DriveCopy::Written), "{at}");
        assert_eq!(new.ways_in == Seen::NotKnown, fails == Fails::WaysIn, "{at}");
        assert_eq!(new.programs == Seen::NotKnown, [Fails::Programs, Fails::ProgramList].contains(&fails), "{at}");
        assert_eq!(new.notices == Seen::NotKnown, fails == Fails::Notices, "{at}");
        assert_eq!(new.rules, Seen::Known(if fails == Fails::Rules { 3 } else { 0 }), "{at}");
    }
    // the folder of the passwords is not only root's, so nothing is written there
    let (bed, _) = self::bed("mail-renew-folder", Fails::Nothing);
    let place = bed.owned.bed.home.place();
    place.make_folder(Path::new("/etc/azlin"), 0o755).unwrap();
    place.make_folder(Path::new(SECRETS), 0o777).unwrap();
    assert_eq!(renewed(&bed, Others::End).copy, DriveCopy::NotWritten);
}

#[test]
fn without_a_change_the_old_password_stays() {
    for (fails, ended) in [
        (Fails::Group, Ended::No(RootNo::Mail(No::NotAMailbox))),
        (Fails::Change, Ended::No(RootNo::Mail(No::Refused))),
        (Fails::Line, Ended::NotKnown(Unsure::NotSeen)),
    ] {
        let (bed, stalwart) = bed("mail-renew-refused", fails);
        assert_eq!(renew(&bed, Others::End), ended);
        assert!(!bed.has(ANNA));
        // no sign-in with a password that is not in force
        assert!(stalwart.calls.borrow().iter().all(|(login, _)| login.starts_with(ADMIN)));
    }
    let (bed, stalwart) = self::bed("mail-renew-nobody", Fails::Nothing);
    let order = Order::NewPassword { address: "bob@one.example".to_string().try_into().unwrap(), others: Others::End };
    assert_eq!(bed.owned.own(RootOrder::Mail(order)), Ended::No(RootNo::Mail(No::NoMailbox)));
    assert!(stalwart.changes.borrow().is_empty());
}

#[test]
fn a_name_from_the_mail_server_that_is_no_plain_word_goes_into_no_request() {
    for id in ["", "a/b", "a\"b", "../a", "a b", "ä", &"a".repeat(129)] {
        assert!(!plain(id), "{id:?}");
    }
    assert!(plain("Az09-_."));
}
