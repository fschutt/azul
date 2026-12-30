use std::{
    cell::{Cell, RefCell},
    fs,
    os::unix::fs::PermissionsExt as _,
    rc::Rc,
};

use azlin_orders::Ended;
use serde_json::Value;

use super::*;
use crate::{
    mail::Order,
    server::{
        bed::{Bed, Server},
        mail::{basic, mail_test, Posted},
    },
    No as RootNo, Order as RootOrder,
};

const RESTART: &str = "systemctl restart stalwart.service";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fails {
    Nothing,
    /// It does not take another password than the first one, for example because its own settings name one.
    Password,
    /// It takes no new key.
    Key,
    /// It does not come up any more.
    Up,
}

/// A mail server that reads its environment when it starts, and knows the hash of its administrator's password from there.
struct Stalwart {
    fails: Fails,
    system: Rc<Server>,
    /// How often it was started when it read its environment, and what was in it.
    started: RefCell<(usize, String)>,
    keys: RefCell<Vec<String>>,
    /// How often it was asked before it listened.
    waited: Cell<u32>,
}

fn environment(system: &Server) -> String {
    let place = system.place.borrow();
    let text = fs::read_to_string(place.as_ref().unwrap().at(Path::new(ENVIRONMENT))).unwrap();
    text.lines().find_map(|line| line.strip_prefix("STALWART_RECOVERY_ADMIN=")).unwrap().to_string()
}

impl MailServer for Rc<Stalwart> {
    fn post(&self, _user: u32, login: &str, body: &[u8]) -> Posted {
        let starts = self.system.calls.borrow().iter().filter(|call| *call == RESTART).count();
        if self.started.borrow().0 != starts {
            // it listens a moment after its start
            if self.waited.get() < 2 || self.fails == Fails::Up {
                return Posted::No(No::NotUp);
            }
            self.waited.set(0);
            let read = environment(&self.system);
            let mut started = self.started.borrow_mut();
            started.0 = starts;
            if self.fails != Fails::Password {
                started.1 = read;
            }
        }
        let password = |login: &str| {
            let pair = STANDARD.decode(login.strip_prefix("Basic ").unwrap()).unwrap();
            String::from_utf8(pair).unwrap().strip_prefix("admin:").unwrap().to_string()
        };
        let hashed = format!("admin:{{SHA256}}{}", STANDARD.encode(sha256(password(login).as_bytes())));
        if self.started.borrow().1 != hashed {
            return Posted::No(No::NotLetIn);
        }
        let request: Value = serde_json::from_slice(body).unwrap();
        let call = &request["methodCalls"][0];
        let answer = match call[0].as_str().unwrap() {
            "x:Domain/get" => json!({ "list": [{ "id": "d1", "name": "example.org" }] }),
            "x:OidcProvider/set" if self.fails == Fails::Key => json!({ "notUpdated": { "singleton": { "type": "forbidden" } } }),
            "x:OidcProvider/set" => {
                let key = &call[1]["update"]["singleton"]["encryptionKey"];
                assert_eq!(key["@type"], "Value");
                self.keys.borrow_mut().push(key["secret"].as_str().unwrap().to_string());
                json!({ "updated": { "singleton": null } })
            }
            other => panic!("{other} was not expected"),
        };
        Posted::Answer(Zeroizing::new(json!({ "methodResponses": [[call[0], answer, call[2]]] }).to_string().into_bytes()))
    }

    fn wait(&self) {
        self.waited.set(self.waited.get() + 1);
    }
}

fn bed(name: &str, fails: Fails) -> (Bed, Rc<Stalwart>) {
    let bed = Bed::new(name);
    let stalwart = Rc::new(Stalwart { fails, system: bed.server.clone(), started: RefCell::default(), keys: RefCell::default(), waited: Cell::new(0) });
    mail_test::with(&bed, Box::new(stalwart.clone()));
    let hash = STANDARD.encode(sha256(mail_test::PASSWORD.as_bytes()));
    bed.owned.bed.put(ENVIRONMENT, &format!("STALWART_RECOVERY_ADMIN=admin:{{SHA256}}{hash}\nSTALWART_PUBLIC_URL=https://mail.example.org\n"));
    stalwart.started.borrow_mut().1 = environment(&bed.server);
    (bed, stalwart)
}

fn renew(bed: &Bed) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::NewAdministrator))
}

/// What both files hold, and their modes.
fn files(bed: &Bed) -> [(String, u32); 2] {
    [ENVIRONMENT, ADMINISTRATOR].map(|path| (bed.owned.bed.text(path), fs::metadata(bed.owned.bed.at(path)).unwrap().permissions().mode() & 0o7777))
}

#[test]
fn the_administrator_gets_a_new_password_and_every_token_ends() {
    let (bed, stalwart) = bed("mail-administrator-new", Fails::Nothing);
    let place = || bed.owned.bed.home.place().clone();
    let before = current(&place()).unwrap();
    assert_eq!((before.as_str().len(), current(&place())), (16, Ok(before.clone())));
    assert_eq!(renew(&bed), Ended::Done(crate::Done::Mail(Done::NewAdministrator)));
    // the app sees by the digits that it is another one, and they are not a part of the hash
    let after = current(&place()).unwrap();
    assert!(after != before && !environment(&bed.server).contains(after.as_str()));
    let [(environment, for_the_server), (administrator, for_root)] = files(&bed);
    let password = administrator.lines().find_map(|line| line.strip_prefix("STALWART_PASSWORD=")).unwrap().to_string();
    assert!(password.len() == 48 && password != mail_test::PASSWORD);
    // the mail server gets the hash, and what else was in the files is still there
    assert_eq!(environment, format!("STALWART_RECOVERY_ADMIN=admin:{{SHA256}}{}\nSTALWART_PUBLIC_URL=https://mail.example.org\n", STANDARD.encode(sha256(password.as_bytes()))));
    assert_eq!(administrator, format!("STALWART_URL=http://127.0.0.1:8080\nSTALWART_USER=admin\nSTALWART_PASSWORD={password}\n"));
    assert_eq!((for_the_server, for_root), (0o600, 0o600));
    // once for the password and once for the key
    assert_eq!((bed.called(RESTART), stalwart.keys.borrow().len()), (2, 1));
    assert_eq!(STANDARD.decode(&stalwart.keys.borrow()[0]).unwrap().len(), 32);
    // the old one is out
    let old = basic("admin", mail_test::PASSWORD);
    assert_eq!(stalwart.post(0, &old, b"{}"), Posted::No(No::NotLetIn));
}

#[test]
fn a_password_that_the_mail_server_does_not_take_goes_back() {
    let (bed, stalwart) = bed("mail-administrator-back", Fails::Password);
    let before = files(&bed);
    assert_eq!(renew(&bed), Ended::Stopped { why: RootNo::Mail(No::NotLetIn), left: Left::AsBefore });
    assert_eq!(files(&bed).map(|(text, _)| text), before.map(|(text, _)| text));
    assert!(stalwart.keys.borrow().is_empty());
}

#[test]
fn a_mail_server_that_does_not_come_up_is_no_success() {
    let (bed, _) = bed("mail-administrator-down", Fails::Up);
    let before = files(&bed);
    assert_eq!(renew(&bed), Ended::Stopped { why: RootNo::Mail(No::NotUp), left: Left::NotKnown });
    assert_eq!(files(&bed).map(|(text, _)| text), before.map(|(text, _)| text));

    let (bed, _) = self::bed("mail-administrator-systemd", Fails::Nothing);
    bed.fail(RESTART);
    assert_eq!(renew(&bed), Ended::Stopped { why: RootNo::Mail(No::NotStarted), left: Left::NotKnown });
}

#[test]
fn tokens_that_may_still_be_good_are_told() {
    let (bed, _) = bed("mail-administrator-key", Fails::Key);
    assert_eq!(renew(&bed), Ended::Stopped { why: RootNo::Mail(No::OldTokens), left: Left::Changed });
    // the new password is in force and written down, so the next order works
    let [_, (administrator, _)] = files(&bed);
    assert!(!administrator.contains(mail_test::PASSWORD));
}

#[test]
fn files_that_are_not_as_the_set_up_wrote_them_stay_as_they_are() {
    for (environment, administrator) in [
        ("STALWART_PUBLIC_URL=x\n", "STALWART_USER=admin\nSTALWART_PASSWORD=a\n"),
        ("STALWART_RECOVERY_ADMIN=a\nSTALWART_RECOVERY_ADMIN=b\n", "STALWART_USER=admin\nSTALWART_PASSWORD=a\n"),
        ("STALWART_RECOVERY_ADMIN=a\n", "STALWART_PASSWORD=a\n"),
        ("STALWART_RECOVERY_ADMIN=a\n", "STALWART_USER=admin\n#STALWART_PASSWORD=a\n"),
    ] {
        let (bed, _) = bed("mail-administrator-files", Fails::Nothing);
        bed.owned.bed.put(ENVIRONMENT, environment);
        bed.owned.bed.put(ADMINISTRATOR, administrator);
        assert_eq!(renew(&bed), Ended::No(RootNo::Mail(No::Administrator)), "{environment}{administrator}");
        assert_eq!((bed.owned.bed.text(ENVIRONMENT).as_str(), bed.owned.bed.text(ADMINISTRATOR).as_str()), (environment, administrator));
        assert_eq!(bed.called(RESTART), 0);
    }
}
