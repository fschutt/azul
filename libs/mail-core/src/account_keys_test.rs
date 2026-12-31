//! The rounds are not real here. What a round does is tested in `azlin-cloud-kit`.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::mpsc::sync_channel,
    time::Duration,
};

use azcloud_kit::devices::{Fault, KeysNow, SpaceKeyNow};
use azlin_client::NotDone;

use super::*;

const SPACE: SpaceId = SpaceId::from_bytes([7; 16]);

fn round(space: Result<SpaceKeyNow, Fault>) -> KeyRound {
    KeyRound {
        account: Ok(KeysNow::Good),
        spaces: BTreeMap::from([(SPACE, space)]),
    }
}

fn no_answer() -> KeyRound {
    KeyRound {
        account: Err(Fault::NoAnswer(NotDone::NoMapYet)),
        spaces: BTreeMap::new(),
    }
}

#[test]
fn a_round_without_an_answer_changes_nothing_that_she_has_heard() {
    let mut says = None;
    let mut hears = |done: KeyRound| {
        says = after(says.take(), done.left(SPACE));
        says.clone()
    };
    assert_eq!(hears(no_answer()), None, "nobody knows whether a key is due");
    assert_eq!(hears(round(Ok(SpaceKeyNow::OthersHaveIt))), Some(KeysSay::AManager));
    assert_eq!(hears(no_answer()), Some(KeysSay::AManager));
    assert_eq!(hears(round(Ok(SpaceKeyNow::Good))), None);
    let failed = hears(round(Err(Fault::NotConfirmed)));
    assert!(matches!(failed, Some(KeysSay::Failed(why)) if !why.is_empty()));
}

/// A mailbox is dropped when its device goes out of the account. A thread that went on would keep the keys of the account in the memory.
#[test]
fn the_rounds_begin_by_themselves_and_end_with_the_mailbox() {
    let mut clock = KeyClock::new(Instant::now(), &mut OsEntropy);
    clock.at_once(Instant::now());
    // Whoever waits at the other end sees each round, and the end of the thread.
    let (went, sees) = sync_channel(1);
    let mut rounds = VecDeque::from([round(Ok(SpaceKeyNow::OthersHaveIt))]);
    let keeper = Keeper::runs(clock, SPACE, move || {
        went.send(()).unwrap();
        rounds.pop_front().unwrap()
    });
    sees.recv_timeout(Duration::from_secs(20)).unwrap();
    let begun = Instant::now();
    while keeper.says().is_none() && begun.elapsed() < Duration::from_secs(20) {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(keeper.says(), Some(KeysSay::AManager));

    drop(keeper);
    assert_eq!(sees.recv_timeout(Duration::from_secs(20)), Err(RecvTimeoutError::Disconnected));
}

/// The clock says a quarter of an hour, and a colleague was taken out just now.
#[test]
fn whoever_takes_somebody_out_does_not_wait_for_the_clock() {
    let mut clock = KeyClock::new(Instant::now(), &mut OsEntropy);
    clock.went(&round(Ok(SpaceKeyNow::Good)), Instant::now());
    assert!(clock.wait(Instant::now()) > Duration::from_secs(60));
    let (went, sees) = sync_channel(1);
    let keeper = Keeper::runs(clock, SPACE, move || {
        went.send(()).unwrap();
        round(Ok(SpaceKeyNow::Good))
    });
    keeper.at_once();
    sees.recv_timeout(Duration::from_secs(20)).unwrap();
}
