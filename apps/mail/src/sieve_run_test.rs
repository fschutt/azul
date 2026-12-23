//! The rules on the server: when a script is put, when it is not, and what is left alone.

use std::{cell::RefCell, io::Cursor, io::Read, io::Write, rc::Rc};

use super::*;
use crate::{
    rules::{Action, Condition, Match, Rule},
    testutil::{LoopbackHttp, MailFolder, TempDir},
};

/// A server that says what was scripted for it and keeps what the client wrote.
struct Scripted {
    said: Cursor<Vec<u8>>,
    wrote: Rc<RefCell<Vec<u8>>>,
}

impl Read for Scripted {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.said.read(buf)
    }
}

impl Write for Scripted {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.wrote.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn client(said: &str) -> (ManageSieve<Scripted>, Rc<RefCell<Vec<u8>>>) {
    let wrote = Rc::new(RefCell::new(Vec::new()));
    let stream = Scripted {
        said: Cursor::new(said.as_bytes().to_vec()),
        wrote: wrote.clone(),
    };
    (ManageSieve::new(stream), wrote)
}

fn written(wrote: &Rc<RefCell<Vec<u8>>>) -> String {
    String::from_utf8_lossy(&wrote.borrow()).into_owned()
}

const SCRIPT: &str = "keep;";

#[test]
fn the_script_is_listed_around_checked_put_and_made_active() {
    let (mut sieve, wrote) = client("OK \"listed\"\r\nOK \"checked\"\r\nOK \"stored\"\r\nOK \"active\"\r\n");
    assert!(matches!(put_signed_in(&mut sieve, SCRIPT), Ok(Put::Done(Via::ManageSieve))));
    assert_eq!(
        written(&wrote),
        "LISTSCRIPTS\r\nCHECKSCRIPT {5+}\r\nkeep;\r\nPUTSCRIPT \"azmail\" {5+}\r\nkeep;\r\nSETACTIVE \"azmail\"\r\n"
    );
}

#[test]
fn our_own_script_that_is_active_is_replaced() {
    let (mut sieve, _) = client("\"azmail\" ACTIVE\r\n\"old\"\r\nOK\r\nOK\r\nOK\r\nOK\r\n");
    assert!(matches!(put_signed_in(&mut sieve, SCRIPT), Ok(Put::Done(Via::ManageSieve))));
}

#[test]
fn a_script_of_the_persons_own_that_is_active_is_never_replaced() {
    let (mut sieve, wrote) = client("\"azmail\"\r\n\"holiday\" ACTIVE\r\nOK \"listed\"\r\n");
    match put_signed_in(&mut sieve, SCRIPT) {
        Ok(Put::Declined(name)) => assert_eq!(name, "holiday"),
        other => panic!("{:?}", other.map(|_| ())),
    }
    assert_eq!(written(&wrote), "LISTSCRIPTS\r\n", "nothing was put");
}

#[test]
fn a_script_the_server_refuses_is_an_error_with_its_reason_and_nothing_is_put() {
    let (mut sieve, wrote) = client("OK \"listed\"\r\nNO (UNKNOWN-EXTENSION) \"unsupported extension: vacation\"\r\n");
    let refused = put_signed_in(&mut sieve, SCRIPT).map(|_| ()).unwrap_err();
    assert!(refused.contains("unsupported extension: vacation"), "{refused}");
    assert!(!written(&wrote).contains("PUTSCRIPT"), "{}", written(&wrote));
}

fn rule_on() -> RuleSet {
    RuleSet {
        rules: vec![Rule {
            id: String::from("r1"),
            name: String::from("Invoices"),
            enabled: true,
            all: true,
            conditions: vec![Condition::Subject { how: Match::Contains, value: String::from("Invoice") }],
            actions: vec![Action::MarkRead],
            stop: false,
        }],
        ..RuleSet::default()
    }
}

/// An IMAP account on this computer: the ManageSieve port the tests pass is one nothing listens at.
fn account_without_a_server() -> Account {
    let mut account = crate::sample::sample_account();
    account.imap.host = String::from("127.0.0.1");
    account
}

fn target<'a>(account: &'a Account, secret: &'a Secret, port: u16) -> Target<'a> {
    Target {
        account,
        secret,
        roots: None,
        extra_ca: None,
        port,
        transport: Arc::new(LoopbackHttp),
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

#[test]
fn no_rule_that_was_ever_on_puts_nothing_and_does_not_connect() {
    let dir = TempDir::new("sieve-none");
    let store = MailStore::new(dir.folder());
    let account = account_without_a_server();
    let secret = Secret::new(String::from("pw"));
    // The port is one nothing listens at, and a connection would be Unavailable and be written down.
    let outcome = after_sync(&target(&account, &secret, free_port()), &store, &RuleSet::default());
    assert_eq!(outcome, Ok(Outcome::Current));
    assert!(State::read(&store).is_none(), "nothing was noted");
}

#[test]
fn a_server_with_no_sieve_is_asked_once_for_the_same_rules_and_again_when_they_change() {
    let dir = TempDir::new("sieve-unavailable");
    let store = MailStore::new(dir.folder());
    let account = account_without_a_server();
    let secret = Secret::new(String::from("pw"));
    let port = free_port();
    let rules = rule_on();
    assert_eq!(after_sync(&target(&account, &secret, port), &store, &rules), Ok(Outcome::Unavailable));
    let state = State::read(&store).expect("what was tried is noted");
    assert_eq!(state.via, "unavailable");
    assert!(!is_on_the_server(&store, &rules), "the rules run here");
    // one that took the script forwards and tags the mail itself: nobody has to be told that it was not done here
    let taken = State { via: String::from("managesieve"), ..state.clone() };
    taken.write(&store).unwrap();
    assert!(is_on_the_server(&store, &rules) && !is_on_the_server(&store, &RuleSet::default()));
    state.write(&store).unwrap();
    assert_eq!(state.script, rules::to_sieve(&rules));
    // The same rules: no connection is made, whatever listens now.
    assert_eq!(after_sync(&target(&account, &secret, port), &store, &rules), Ok(Outcome::Current));
    // A rule is switched off: another script, another try.
    let mut changed = rules.clone();
    changed.rules[0].enabled = false;
    assert_eq!(after_sync(&target(&account, &secret, port), &store, &changed), Ok(Outcome::Unavailable));
    assert_eq!(State::read(&store).unwrap().script, rules::to_sieve(&changed));
}

#[test]
fn only_accounts_with_folders_on_a_server_have_rules_there() {
    let imap = crate::sample::sample_account();
    assert!(applies_to(&imap));
    let pop3 = Account {
        protocol: Protocol::Pop3 { delete_after_download: false },
        ..imap.clone()
    };
    assert!(!applies_to(&pop3));
    let jmap = Account {
        protocol: Protocol::Jmap { session_url: String::new() },
        ..imap
    };
    assert!(applies_to(&jmap));
    // A POP3 account is never asked, whatever its rules.
    let dir = TempDir::new("sieve-pop3");
    let store = MailStore::new(dir.folder());
    let secret = Secret::new(String::from("pw"));
    assert_eq!(after_sync(&target(&pop3, &secret, free_port()), &store, &rule_on()), Ok(Outcome::Current));
}
