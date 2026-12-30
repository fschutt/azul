use azlin_chain::{ChainId, Common, LogEnd, Restores, RowName};
use azlin_seams::RestoreEpoch;
use azlin_wire::verbs::Survived;

use super::NotWritten;
use crate::dispatch::spaces::bed::{account, OTHER_SPACE, SPACE};
use crate::dispatch::sync::restore::newest as newest_restore;
use crate::restore::bed::{
    comes_back, entry, head, newest, number, plan, record_for, signs, storage, writes_up_to, DAY,
};
use crate::restore::{newest_of_storage, paper, ReadBy};
use crate::sync_rows::{HeadStays, HeadWriter};

const FRIDAY: u64 = 1_900_000_000;

/// The number of a restore as the logs of a space have it.
fn of(restore: RestoreEpoch) -> u32 {
    u32::try_from(restore.get()).expect("a time before 2106")
}

/// The copy is of Thursday. It comes back on Friday, the new server breaks as well, and the same copy comes back on Saturday. The copy knows
/// nothing of Friday, so a number out of the copy alone would be the same both times: a laptop that wrote on Friday would take Saturday for
/// Friday, and keep what is gone.
#[test]
fn the_same_copy_restored_twice_gives_two_numbers() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    let (mut friday, first) = comes_back(&copy, FRIDAY);
    writes_up_to(&mut friday, SPACE, 14, 2);
    let (saturday, second) = comes_back(&copy, FRIDAY + DAY);
    assert!(second > first);

    // The laptop has both records, and finds out that its entries of Friday are gone and Thursday's are not.
    let mut known = Restores::new();
    known
        .add(record_for(&friday, SPACE, first))
        .expect("Friday");
    known
        .add(record_for(&saturday, SPACE, second))
        .expect("Saturday");
    let common = known.common_log(&SPACE, first, second);
    assert!(
        matches!(common, Common::UpTo(LogEnd::Entry { number, .. }) if number.get() == 9),
        "{common:?}"
    );
    let chain = known.common_chain(&ChainId::space(SPACE), first, second);
    assert!(matches!(chain, Common::UpTo(_)), "{chain:?}");
}

#[test]
fn the_head_of_the_copy_comes_back_with_a_new_number() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    let (store, restore) = comes_back(&copy, FRIDAY);
    let (sync, row) = newest(&store, SPACE);
    let row = row.expect("a head");
    assert_eq!((row.at.number, row.restored), (head(10), Some(head(9))));
    assert_eq!((row.restores, sync.restores), (restore, restore));
    assert_eq!(row.writer, HeadWriter::Operator);
    assert_eq!(row.stays, HeadStays::Newest);
    assert_eq!(row.value, entry(9, 1).to_head_value());
    assert_eq!(row.at.time.as_secs(), FRIDAY);
    // The next records of the logs carry the number of this restore.
    let copies = (newest(&copy, SPACE).0.copies, sync.copies);
    assert_eq!(copies, (0, of(restore)));

    // Head 9 is an old one now, and stays as long as the history does.
    let old = crate::store::RegistryRead::sync_row(
        &store,
        &account(),
        &crate::sync_rows::SyncRowKey::Of(SPACE, crate::sync_rows::SyncPart::Head(head(9))),
    );
    let old = old.expect("a registry that answers").expect("head 9").fact;
    let crate::sync_rows::SyncFact::Head(_, old) = old else {
        panic!("no head: {old:?}");
    };
    assert!(matches!(old.stays, HeadStays::Until(until) if until.as_secs() >= FRIDAY + 14 * DAY));
}

#[test]
fn a_space_without_files_begins_at_1_again_and_says_that_it_was_set_back() {
    let (store, restore) = comes_back(&storage(), FRIDAY);
    let (sync, row) = newest(&store, SPACE);
    assert!(row.is_none());
    assert_eq!(
        (sync.heads, sync.restores, sync.copies),
        (None, restore, of(restore))
    );
    let record = record_for(&store, SPACE, restore);
    assert_eq!(record.log(&SPACE), Some(LogEnd::Empty));
}

/// A second restore names the first one, and a head that was set back twice still points to its old entry.
#[test]
fn a_restore_after_a_restore_names_the_one_before() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    let (friday, first) = comes_back(&copy, FRIDAY);
    let (monday, second) = comes_back(&friday, FRIDAY + 3 * DAY);
    let (sync, row) = newest(&monday, SPACE);
    assert_eq!(row.expect("a head").at.number, head(11));
    assert_eq!(sync.copies, of(second));
    let record = record_for(&monday, SPACE, second);
    for name in [
        RowName::Log(SPACE),
        RowName::Chain(ChainId::space(SPACE)),
        RowName::Chain(ChainId::team_log(account())),
    ] {
        assert_eq!(record.row(&name).expect("a row").before(), first, "{name}");
    }
    // Both records are there: a device that was away for a week reads one after the other.
    record_for(&monday, SPACE, first);
    assert_eq!(newest_of_storage(&monday), Ok(second));
    assert_eq!(newest_restore(&monday), Ok(second));
    assert_eq!(newest_of_storage(&copy), Ok(RestoreEpoch::ZERO));
}

/// Somebody makes a space on Sunday. The head of its member list carries the number of Friday, so his laptop asks for that record. It gets the
/// signed record without a row.
#[test]
fn a_space_that_is_younger_than_the_copy_has_the_record_without_a_row() {
    let (store, restore) = comes_back(&storage(), FRIDAY);
    let young = paper(&store, &account(), &OTHER_SPACE, restore, ReadBy::Team);
    let young = young.expect("a registry that answers").expect("a record");
    assert!(young.shown.as_slice().is_empty());
    super::super::bed::believes(young).expect("a signed record");
    let none = paper(&store, &account(), &SPACE, number(3), ReadBy::Team);
    assert_eq!(none, Ok(None));
}

#[test]
fn a_guest_does_not_see_how_far_the_team_log_goes() {
    let (store, restore) = comes_back(&storage(), FRIDAY);
    let read = |by| {
        let paper = paper(&store, &account(), &SPACE, restore, by);
        paper.expect("a registry that answers").expect("a record")
    };
    let is_team = |row: &Survived| matches!(row, Survived::TeamLog { .. });
    let team = read(ReadBy::Team);
    let guest = read(ReadBy::Guest);
    let team_rows = team
        .shown
        .as_slice()
        .iter()
        .filter(|shown| is_team(&shown.row));
    assert_eq!((team_rows.count(), team.shown.as_slice().len()), (1, 3));
    assert_eq!(guest.shown.as_slice().len(), 2);
    assert!(!guest
        .shown
        .as_slice()
        .iter()
        .any(|shown| is_team(&shown.row)));
    super::super::bed::believes(guest).expect("a signed record");
}

#[test]
fn nobody_brings_a_storage_back_without_a_signature() {
    let copy = storage();
    let plan = plan(&copy, number(FRIDAY), FRIDAY);
    let mut store = copy.clone();
    let refused = plan.write(&mut store, Vec::new());
    assert!(
        matches!(refused, Err(NotWritten::NotSendable(_))),
        "{refused:?}"
    );
    // A store that was thrown away in the middle is made out of the copy again.
    let mut store = copy.clone();
    assert_eq!(plan.write(&mut store, signs(plan.record())), Ok(()));
}

/// A store that has the rows of the restore already is not the copy any more.
#[test]
fn a_second_try_on_the_same_store_is_refused() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    let plan = plan(&copy, number(FRIDAY), FRIDAY);
    let mut store = copy.clone();
    assert_eq!(plan.write(&mut store, signs(plan.record())), Ok(()));
    let again = plan.write(&mut store, signs(plan.record()));
    assert!(matches!(again, Err(NotWritten::Store(_))), "{again:?}");
}
