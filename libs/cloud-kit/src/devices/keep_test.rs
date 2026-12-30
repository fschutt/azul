//! What a program hears when no new key can be made now. The team log is a real one, signed with real keys, and no server is asked.

use azlin_client::{
    enroll::{Inside, NewAccount},
    new_keys::names::{EntryNames, Name},
    signed_in::TeamLog,
    NoTime,
};
use azlin_keys::strong::recovery::WayForm;
use azlin_seams::{AccountKind, ChainSeq, Stamp};
use azlin_teamlog::TrustedKeys;
use azlin_wire::verbs::TeamRow;

use super::*;

fn at(second: u64) -> Stamp {
    Stamp::from_secs(1_800_000_000 + second)
}

/// Anna's account as her laptop has read it. The servers have signed the end of the log at the first second, and say the same second ever since.
fn anna() -> (NewAccount, TeamLog) {
    let names = EntryNames::Person {
        name: Name::new("Anna").unwrap(),
        mail: None,
        device: None,
    };
    let new = NewAccount::draw(AccountKind::Personal, &names, at(0), &mut OsEntropy).unwrap();
    let opens = new.first_change(WayForm::ForTests, &mut OsEntropy).unwrap();
    let mut seq = ChainSeq::MIN;
    let rows = opens.entries.as_slice().iter().map(|entry| {
        let row = TeamRow {
            seq,
            time: at(0),
            entry: entry.clone(),
        };
        seq = seq.next().unwrap();
        row
    });
    let rows: Vec<TeamRow> = rows.collect();
    let mut log = TeamLog::new(new.account(), TrustedKeys::none());
    log.take(&rows, at(0)).unwrap();
    (new, log)
}

/// The servers have no signed time for hours. RED when a program that asks before it writes hears a fault, because then Anna saves nothing until
/// evening, and when a computer gives keys to anybody by a list from this morning.
#[test]
fn without_signed_time_files_are_still_saved() {
    let (anna, log) = anna();
    let me = anna.first_device();
    let keeps = |now: Stamp| {
        let lists = TeamJustRead::of(&log, me, now).map_err(Fault::NoNewKey);
        or_no_time(lists.map(|_| KeysNow::Good), KeysNow::NoSignedTime)
    };
    assert_eq!(keeps(at(60)), Ok(KeysNow::Good));
    assert_eq!(keeps(at(3 * 3600)), Ok(KeysNow::NoSignedTime));

    let signs = |now: Stamp| {
        let inside = Inside::of(&log, me, now).map_err(Fault::NotOpened);
        or_no_time(inside.map(|_| KeysNow::Good), KeysNow::NoSignedTime)
    };
    assert_eq!(signs(at(60)), Ok(KeysNow::Good));
    assert_eq!(signs(at(3 * 3600)), Ok(KeysNow::NoSignedTime));

    let no_time = Err(Fault::NoTime(NoTime::NotSigned));
    let space = or_no_time(no_time, SpaceKeyNow::NoSignedTime);
    assert_eq!(space, Ok(SpaceKeyNow::NoSignedTime));
}

/// RED when another reason is taken for the missing time: this computer was taken out, and nobody would hear of it.
#[test]
fn every_other_reason_is_still_a_fault() {
    for why in [
        Fault::NoNewKey(NoNewKey::NotIn),
        Fault::NotOpened(NoEntry::NotIn),
        Fault::TooManyTries,
    ] {
        let heard = or_no_time(Err(why.clone()), KeysNow::NoSignedTime);
        assert_eq!(heard, Err(why));
    }
}
