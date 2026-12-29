use std::collections::BTreeSet;

use azlin_orders::{Ended, Unsure};
use serde_json::json;

use super::*;
use crate::{
    mail::{DriveCopy, Order, WaysIn},
    server::{
        bed::Bed,
        mail::fake::{bed, Fails, ADMIN},
    },
    No as RootNo, Order as RootOrder, Seen,
};

const ANNA: &str = "/etc/azlin/mailboxes/anna@one.example.secret";

fn lock_anna(bed: &Bed) -> Ended<crate::Done, RootNo> {
    bed.owned.own(RootOrder::Mail(Order::LockMailbox { address: "anna@one.example".to_string().try_into().unwrap() }))
}

fn locked(bed: &Bed) -> Locked {
    match lock_anna(bed) {
        Ended::Done(crate::Done::Mail(Done::Locked(locked))) => locked,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_locked_mailbox_has_no_way_in_and_sends_nothing() {
    let (bed, stalwart) = bed("mail-lock", Fails::Nothing);
    *stalwart.sends.borrow_mut() = BTreeSet::from(["r1", "r3", "script", "vacation"]);
    let done = locked(&bed);
    let mark = done.mark.clone();
    assert_eq!(
        done,
        Locked {
            mark: mark.clone(),
            ways_in: Seen::Known(WaysIn { app_passwords: 2, api_keys: 1, passkeys: 0, kept: 0 }),
            programs: Seen::Known(2),
            notices: Seen::Known(3),
            sends: Seen::Known(4),
            copy: DriveCopy::Written,
        }
    );
    assert!(stalwart.sends.borrow().is_empty());
    // the copy into the drive has the new password. No other place has it, also not the answer
    let password = bed.owned.bed.text(ANNA);
    assert_eq!(password.len(), 48);
    assert!(!serde_json::to_string(&done).unwrap().contains(&password));
    let change = json!({ "description": format!("{} Anna Berg", mark.as_str()), "credentials": { "0": { "@type": "Password", "secret": password } } });
    assert_eq!(*stalwart.changes.borrow(), [change]);
}

#[test]
fn a_second_lock_has_another_mark_in_the_place_of_the_first() {
    let mark = |random: u8| Mark::made(&[random; 8]);
    let (one, two) = (mark(1), mark(2));
    assert_eq!(one.as_str(), "azlin-locked-0101010101010101");
    assert_eq!(description(&one, " Anna  Berg "), "azlin-locked-0101010101010101 Anna  Berg");
    assert_eq!(description(&two, &description(&one, "Anna Berg")), "azlin-locked-0202020202020202 Anna Berg");
    assert_eq!(description(&two, &description(&one, "")), two.as_str());
    // something that only looks like a mark is a part of the name
    assert_eq!(description(&two, "azlin-locked-x Anna"), "azlin-locked-0202020202020202 azlin-locked-x Anna");
}

#[test]
fn what_is_still_open_after_a_lock_is_not_called_closed() {
    for (at, fails) in [Fails::WaysIn, Fails::Programs, Fails::ProgramList, Fails::Notices, Fails::Rules].into_iter().enumerate() {
        let (bed, stalwart) = bed("mail-lock-part", fails);
        stalwart.ends_programs.set(fails != Fails::Programs);
        *stalwart.sends.borrow_mut() = BTreeSet::from(["vacation"]);
        let done = locked(&bed);
        assert_eq!(done.ways_in == Seen::NotKnown, fails == Fails::WaysIn, "{at}");
        assert_eq!(done.programs == Seen::NotKnown, [Fails::Programs, Fails::ProgramList].contains(&fails), "{at}");
        assert_eq!(done.notices == Seen::NotKnown, fails == Fails::Notices, "{at}");
        assert_eq!(done.sends, if fails == Fails::Rules { Seen::NotKnown } else { Seen::Known(1) }, "{at}");
    }
}

#[test]
fn a_lock_that_the_mail_server_did_not_take_changes_nothing() {
    for (fails, ended) in [
        (Fails::Group, Ended::No(RootNo::Mail(No::NotAMailbox))),
        (Fails::Change, Ended::No(RootNo::Mail(No::Refused))),
        (Fails::Line, Ended::NotKnown(Unsure::NotSeen)),
    ] {
        let (bed, stalwart) = bed("mail-lock-refused", fails);
        *stalwart.sends.borrow_mut() = BTreeSet::from(["r1"]);
        assert_eq!(lock_anna(&bed), ended);
        assert!(!bed.has(ANNA) && stalwart.sends.borrow().contains("r1"));
        assert!(stalwart.calls.borrow().iter().all(|(login, _)| login.starts_with(ADMIN)));
    }
}
