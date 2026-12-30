//! When AzDrive reads a drive's keys from the keychain: the start reads nothing (the keyring's gate
//! is closed and the drive waits for the user's Unlock); after the person opened the gate a timer or
//! a poll reads quietly (no read of theirs can show a prompt), all the drives they want in one round;
//! a drive whose keys only a prompt hands over waits for the user's Unlock; "Unlock drives" asks
//! in one round, which the user's first "No" ends. A drive's keys are kept for the session and
//! wiped when it is locked or the window closes.

use std::sync::Arc;

use azul_storage::{
    config::{self, DriveAuth, DriveEntry, DriveLocation},
    keyring::{Asking, CountingKeyring, KeyringError, KeyringGate, KeyringStore},
    testing::TempDir,
};

use crate::{
    keyrings::Keyrings,
    unlock::{read_round, KeysRound, Read, Unlocks},
};

fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_string()).collect()
}

fn s3_slot(id: &str) -> crate::Slot {
    crate::Slot::new(DriveEntry {
        id: id.to_string(),
        name: String::from("Archive"),
        location: DriveLocation::S3 {
            endpoint: String::from("https://s3.example"),
            region: String::from("eu-central-1"),
            bucket: String::from("archive"),
            path_style: false,
            auth: DriveAuth::Keyring,
        },
    })
}

/// The window's start (and a timer's poll) asks for several drives at once: their reads are
/// gathered while it runs and, once the gate is open, read in one quiet round when it ends - never one
/// read each.
#[test]
fn the_wanted_drives_are_read_in_one_quiet_round_when_the_start_ends() {
    let mut unlocks = Unlocks::default();
    unlocks.gathering = true;
    unlocks.want("a");
    unlocks.want("b");
    unlocks.want("a");
    assert_eq!(unlocks.next_round(), None, "nothing is read while the start gathers");
    unlocks.gathering = false;
    assert_eq!(unlocks.next_round(), Some(ids(&["a", "b"])));
    assert!(unlocks.is_reading("a") && unlocks.is_reading("b"));
    assert_eq!(unlocks.next_round(), None, "one round at a time");
}

/// A poll that asks again for a drive being read adds nothing; another drive waits for the
/// next round.
#[test]
fn a_drive_wanted_while_a_round_runs_is_read_by_the_next_one() {
    let mut unlocks = Unlocks::default();
    unlocks.want("a");
    assert_eq!(unlocks.next_round(), Some(ids(&["a"])));
    unlocks.want("a");
    unlocks.want("b");
    assert_eq!(unlocks.next_round(), None);
    unlocks.round_ended();
    assert_eq!(unlocks.next_round(), Some(ids(&["b"])));
}

/// A drive whose keys the keychain gives only after asking waits for the user: no start, timer
/// or poll reads it again, so no prompt ever comes from a timer.
#[test]
fn a_drive_whose_keys_need_the_user_is_not_read_again_by_a_timer() {
    let mut unlocks = Unlocks::default();
    unlocks.want("a");
    assert_eq!(unlocks.next_round(), Some(ids(&["a"])));
    unlocks.round_ended();
    unlocks.needs_user("a");
    assert!(unlocks.waits_for_user("a"));
    for _ in 0..10 {
        unlocks.want("a");
    }
    assert_eq!(unlocks.next_round(), None, "no read on a timer, so no prompt");
    assert_eq!(unlocks.waiting(), ids(&["a"]));
}

/// "Unlock drives": every drive waiting for the user in one round that may ask; pressed again
/// while it runs, still one round. A drive that opened waits no more.
#[test]
fn unlock_drives_reads_every_waiting_drive_in_one_round() {
    let mut unlocks = Unlocks::default();
    unlocks.needs_user("b");
    unlocks.needs_user("a");
    assert_eq!(unlocks.user_round(), Some(ids(&["a", "b"])));
    assert_eq!(unlocks.user_round(), None, "pressed again while it runs");
    unlocks.round_ended();
    unlocks.unlocked("a");
    assert!(!unlocks.waits_for_user("a"));
    assert!(unlocks.waits_for_user("b"));
    assert_eq!(unlocks.user_round(), Some(ids(&["b"])));
}

/// The user's Lock: the drive waits for Unlock, and no quiet round reads it back behind their
/// back.
#[test]
fn a_locked_drive_waits_for_the_user_until_unlocked() {
    let mut unlocks = Unlocks::default();
    unlocks.lock("a");
    assert!(unlocks.waits_for_user("a"));
    unlocks.want("a");
    assert_eq!(unlocks.next_round(), None);
}

/// A quiet read that met a prompt waits for the user; the user's own "No" is a refusal; an
/// entry that is not there, or no keyring, says so.
#[test]
fn a_reads_answer_says_whether_the_drive_opens_waits_or_cannot_be_opened() {
    match Read::of_answer(Ok(Some(String::from("keys"))), Asking::Never) {
        Read::Secret(secret) => assert_eq!(secret.as_str(), "keys"),
        _ => panic!("the keys were read"),
    }
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Denied), Asking::Never),
        Read::NeedsUser
    ));
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Denied), Asking::User),
        Read::Refused
    ));
    assert!(matches!(Read::of_answer(Ok(None), Asking::User), Read::Missing));
    // A gate that is closed is a keychain that would have to ask: the drive waits for the user,
    // whoever read.
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Deferred), Asking::Never),
        Read::NeedsUser
    ));
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Deferred), Asking::User),
        Read::NeedsUser
    ));
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Unavailable), Asking::Never),
        Read::Unavailable
    ));
    assert!(matches!(
        Read::of_answer(Err(KeyringError::Failed(String::from("locked"))), Asking::Never),
        Read::Failed
    ));
    assert_eq!(Read::Missing.problem(), "azdrive-keyring-not-found");
    assert_eq!(Read::Refused.problem(), "azdrive-keyring-denied");
}

/// The keys of a drive stay for the session; a lock or the window's close wipes them (the
/// text is zeroed when it is dropped), and the drive is locked again.
#[test]
fn a_drives_keys_are_wiped_when_it_is_locked() {
    let mut slot = s3_slot("s3-1");
    assert!(slot.locked());
    slot.secret = Some(azcloud_kit::Zeroizing::new(String::from("keys")));
    assert!(!slot.locked());
    crate::unlock::wipe(&mut slot);
    assert!(slot.secret.is_none());
    assert!(slot.drive.is_none());
    assert!(slot.locked());
}

/// The round of the start's reads, over a keyring that holds the drives' keys: with the gate closed
/// every drive waits for the user and the keyring is not touched; once the person opened it the same
/// round reads them.
#[test]
fn a_round_reads_nothing_while_the_gate_is_closed_and_the_keys_once_it_is_open() {
    let dir = TempDir::new("azdrive-unlock-round");
    let gate = KeyringGate::closed();
    let user = Arc::new(CountingKeyring::new());
    let background = Arc::new(CountingKeyring::new());
    for store in [&user, &background] {
        store.set(&config::keyring_key("a"), "keys-a").unwrap();
        store.set(&config::keyring_key("b"), "keys-b").unwrap();
    }
    let keyrings = Keyrings::over(
        &gate,
        Arc::clone(&user) as Arc<dyn KeyringStore>,
        Arc::clone(&background) as Arc<dyn KeyringStore>,
        dir.path(),
    );
    let round = |asking| KeysRound {
        asking,
        drives: ids(&["a", "b"]),
        #[cfg(feature = "encryption")]
        spaces: BTreeMap::new(),
    };

    let before = (user.counts().0, background.counts().0);
    for asking in [Asking::Never, Asking::User] {
        let read = read_round(round(asking), &keyrings);
        assert_eq!(read.reads.len(), 2);
        assert!(
            read.reads.iter().all(|(_, read)| matches!(read, Read::NeedsUser)),
            "a closed gate leaves every drive waiting for the user"
        );
    }
    assert_eq!((user.counts().0, background.counts().0), before, "no read reached a keyring");

    gate.open("unlock drives");
    let read = read_round(round(Asking::Never), &keyrings);
    assert!(
        read.reads.iter().all(|(_, read)| matches!(read, Read::Secret(_))),
        "the open gate reads the keys"
    );
    assert_eq!(background.counts().0, before.1 + 2, "one read each, on the quiet keyring");
    assert_eq!(user.counts().0, before.0, "the quiet round did not use the prompting one");
}

#[test]
fn a_drive_whose_keys_are_gone_says_so_until_it_opens() {
    let mut unlocks = Unlocks::default();
    unlocks.keys_gone("d_a");
    assert!(unlocks.are_keys_gone("d_a") && !unlocks.are_keys_gone("d_b"));
    assert!(!unlocks.waits_for_user("d_a"), "Unlock would not help");
    unlocks.unlocked("d_a");
    assert!(!unlocks.are_keys_gone("d_a"));
}

/// What an earlier look at the keyring said counts no more once the drive's keys are asked for again, or while the system asks the user.
#[test]
fn a_drive_whose_keys_were_gone_is_looked_at_anew() {
    let mut unlocks = Unlocks::default();
    unlocks.needs_user("d_a");
    unlocks.keys_gone("d_a");
    assert!(!unlocks.waits_for_user("d_a"), "no bar that offers Unlock beside the view");
    unlocks.needs_user("d_a");
    assert!(!unlocks.are_keys_gone("d_a"), "the keychain has them and asks");
    unlocks.keys_gone("d_b");
    unlocks.needs_user("d_b");
    assert_eq!(unlocks.user_round(), Some(ids(&["d_a", "d_b"])));
    assert!(!unlocks.are_keys_gone("d_b") && unlocks.is_reading("d_b"));
}

/// A drive stops when the card of its storage operator goes, and goes on by itself when the card is back - unless the
/// person locked it.
#[test]
fn a_drive_goes_on_when_the_card_of_its_operator_is_back() {
    let mut unlocks = Unlocks::default();
    unlocks.card_is_gone("d_a");
    assert!(unlocks.waits_for_user("d_a"));
    unlocks.want("d_a");
    assert_eq!(unlocks.next_round(), None, "it waits");
    unlocks.card_is_back("d_a");
    unlocks.want("d_a");
    assert_eq!(unlocks.next_round(), Some(ids(&["d_a"])));
    unlocks.round_ended();

    // Unlock pressed on a drive that has no card: it still goes on when the card is there.
    unlocks.needs_user("d_c");
    unlocks.card_is_gone("d_c");
    assert!(unlocks.waits_for_card("d_c"));
    unlocks.card_is_back("d_c");
    assert!(!unlocks.waits_for_user("d_c"));

    unlocks.card_is_gone("d_b");
    unlocks.lock("d_b");
    unlocks.card_is_back("d_b");
    assert!(unlocks.waits_for_user("d_b"), "the person locked it");
}
