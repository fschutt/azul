use std::fs;

use super::super::bed::{claras_number, login, print, Bed, APP, CLARA};
use super::*;
use crate::accounts::{Accounts, Done, Order, SessionsOf};
use crate::Seen;

const LIST: &str = "/var/lib/azlin-root/taken.json";
const FILE: &str = "/home/clara/.ssh/authorized_keys";

fn take(ends: SessionsOf) -> Order {
    Order::TakeKeys { keys: BTreeSet::from([print(CLARA)]), keep: print(APP), ends }
}

fn looked(bed: &Bed) -> Accounts {
    match bed.done(Order::Look) {
        Done::Accounts(accounts) => accounts,
        other => panic!("{other:?}"),
    }
}

fn names(old: Seen<Vec<OldSession>>) -> Vec<String> {
    match old {
        Seen::Known(old) => old.iter().map(|session| session.name.as_str().to_string()).collect(),
        Seen::NotKnown => panic!("not known"),
    }
}

fn one(login: &str, user: u32, old: &str) -> String {
    format!(r#"{{"login":"{login}","user":{user},"keys":["{}"],"old":{old}}}"#, print(CLARA).as_str())
}

fn list(boot: &str, accounts: &[String]) -> String {
    format!(r#"{{"boot":"{boot}","accounts":[{}]}}"#, accounts.join(","))
}

fn has_list(bed: &Bed, text: &str) {
    bed.place().make_folder(Path::new("/var/lib/azlin-root"), 0o700).unwrap();
    bed.owned.bed.put(LIST, text);
}

/// The server ended in the middle, or the answer was lost. The key is in no file any more, and the list says what is still to do.
#[test]
fn after_an_order_that_was_cut_off_every_session_of_the_account_is_old() {
    let bed = Bed::new("taken-cut-off");
    has_list(&bed, &list("first", &[one("clara", claras_number(), r#""all""#)]));
    let found = looked(&bed);
    assert_eq!(names(found.old), ["session-4800.scope"]);
    let clara = found.accounts.iter().find(|account| account.login == login("clara")).unwrap();
    assert_eq!(clara.taken, BTreeSet::from([print(CLARA)]));

    // the number of an account that was deleted, or its name, went to a new one
    for text in [one("anna", claras_number(), r#""all""#), one("clara", claras_number() + 1, r#""all""#)] {
        has_list(&bed, &list("first", &[text]));
        let found = looked(&bed);
        assert_eq!(names(found.old), Vec::<String>::new());
        assert!(found.accounts.iter().all(|account| account.taken.is_empty()));
    }
}

/// No session outlives a start of the server. What somebody left in the account does.
#[test]
fn a_start_of_the_server_ends_the_sessions_and_the_keys_stay_in_the_list() {
    let bed = Bed::new("taken-start");
    bed.server.stubborn.borrow_mut().insert(4802);
    bed.done(take(SessionsOf::TheirAccounts));
    assert_eq!(names(looked(&bed).old), ["session-4800.scope"]);
    // the first session of the new start can have the name of an old one
    *bed.owned.bed.machine.boot.borrow_mut() = Read::Known(Boot("second".into()));
    let found = looked(&bed);
    assert_eq!(names(found.old), Vec::<String>::new());
    assert!(found.accounts.iter().any(|account| account.taken.contains(&print(CLARA))));
}

#[test]
fn without_the_list_no_key_goes_out() {
    let bed = Bed::new("taken-not-read");
    let before = bed.text(FILE);
    let refused = || {
        assert_eq!(bed.no(take(SessionsOf::TheirAccounts)), No::NotRecorded);
        assert_eq!((bed.text(FILE), bed.has("/proc/4802"), bed.called("End")), (before.clone(), true, 0));
        assert_eq!(looked(&bed).old, Seen::NotKnown);
    };
    for text in ["{}", "", r#"{"boot":"first","accounts":[{"login":"clara"}]}"#] {
        has_list(&bed, text);
        refused();
        assert_eq!(bed.text(LIST), text);
    }
    fs::remove_file(bed.at(LIST)).unwrap();
    *bed.owned.bed.machine.boot.borrow_mut() = Read::NotKnown(azlin_known::Why::NoAnswer);
    refused();
    // the new key of a computer that nobody left needs no list
    *bed.owned.bed.machine.boot.borrow_mut() = Read::Known(Boot("first".into()));
    has_list(&bed, "{}");
    bed.done(take(SessionsOf::TheseKeys));
    assert_ne!(bed.text(FILE), before);
}

#[test]
fn a_full_list_forgets_no_account_that_has_a_session_to_end() {
    let bed = Bed::new("taken-full");
    let of = |old: fn(usize) -> &'static str| (0..ACCOUNTS_MOST).map(|at| one(&format!("a{at}"), 2000, old(at))).collect::<Vec<String>>();
    has_list(&bed, &list("first", &of(|_| r#""all""#)));
    let before = bed.text(FILE);
    assert_eq!(bed.no(take(SessionsOf::TheirAccounts)), No::NotRecorded);
    assert_eq!(bed.text(FILE), before);
    has_list(&bed, &list("first", &of(|at| if at == 0 { r#""all""# } else { r#""none""# })));
    bed.done(take(SessionsOf::TheirAccounts));
    let kept: List = serde_json::from_str(&bed.text(LIST)).unwrap();
    let logins: Vec<&str> = kept.accounts.iter().map(|one| one.login.as_str()).collect();
    assert_eq!((logins.len(), logins[0], logins[1], logins[ACCOUNTS_MOST - 1]), (ACCOUNTS_MOST, "a0", "a2", "clara"));
}
