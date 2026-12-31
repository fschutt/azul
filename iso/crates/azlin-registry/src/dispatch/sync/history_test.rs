//! Whoever deleted everything has it again.

use azlin_chain::{
    ChainId, Common, Head, LogEnd, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows,
    RestoreSig, RestoreSigner,
};
use azlin_cluster_map::fixture::{issuer, map_key, map_key_of, root_of, vouched};
use azlin_cluster_map::keys::MapKey;
use azlin_regbase::{Again, LogName, Named};
use azlin_seams::{ChainSeq, Epoch, Hash48, RestoreEpoch, Span};
use azlin_space_log::{EntryNumber, EntryRef, LogPoint, Replaced};
use azlin_sync_node::{Order, WhichLog};
use azlin_wire::head::Header;
use azlin_wire::ids::HeadNumber;
use azlin_wire::values::{Amount, List, Setting, Switch};
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{Deleted, Needed, NeededBy, Restored, Restoring, Returned};

use super::bed::{Bed, Who, With};
use super::read;
use super::refused::{BadRecord, HeadIs, NoSync};
use super::restore::{restores, AT_ONCE};
use super::step::HIDDEN_LEAST;
use super::{OrderWay, RestoreAsOf};
use crate::space_rows::{Moved, SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{Change, RegistryRead};
use crate::sync_rows::{ByHead, HeadPlace, SetsBackRow, SignedRow, SyncFact, SyncPart, SyncRow};
use Who::{Anna, Bob};

fn days(days: u32) -> Span {
    Span::days(days)
}

fn head(number: u64) -> HeadNumber {
    HeadNumber::new(number).expect("a number from 1 on")
}

/// The numbers of the heads that the space still has.
fn heads(bed: &Bed) -> Vec<u64> {
    let account = &bed.account.account;
    let page = read::heads_page(
        &bed.reg,
        account,
        &bed.space.space,
        HeadNumber::FIRST,
        1_000,
    );
    let page = page.expect("rows that fit");
    let heads = page.heads.heads.as_slice().iter();
    heads.map(|head| head.number.get()).collect()
}

/// Friday, half past five: a program on Bob's laptop takes every file out of the space and deletes all packs. Nobody looks until Monday.
#[test]
fn everything_deleted_comes_back() {
    let mut bed = Bed::new();
    let letters = bed.sends_pack(b"the letters");
    let pictures = bed.sends_pack(b"the pictures");
    let full = bed.changes(Anna, &[letters.clone(), pictures.clone()], &[]);
    let all = [letters.clone(), pictures.clone()];

    bed.later(days(100));
    bed.changes(Bob, &[], &all);
    assert_eq!(
        bed.deletes(Bob, &all),
        Ok(vec![Deleted::Gone, Deleted::Gone])
    );
    for pack in &all {
        assert!(!bed.is_served(pack), "a deleted pack is served");
        assert!(bed.has_bytes(pack), "its bytes went at once");
    }

    // The regular work does not take them on the way, not even on the last day.
    bed.later(days(29));
    bed.works();
    assert_eq!(heads(&bed), [1, 2], "the state of before is not there");
    let account = &bed.account.account;
    let was = read::heads_page(&bed.reg, account, &bed.space.space, full.number, 1);
    let was = was.expect("rows that fit").heads.heads.into_vec();
    let value = was.into_iter().next().expect("the first head").value;

    // Anna's device takes the packs back, and puts a new head there that says what the first one said.
    assert_eq!(
        bed.brings_back(Anna, &all),
        Ok(vec![Returned::There, Returned::There])
    );
    bed.changes(Anna, &all, &[]);
    assert!(!value.as_bytes().is_empty());
    bed.later(days(4_000));
    bed.works();
    for pack in &all {
        assert!(bed.is_served(pack), "it came back and went again");
    }
    assert_eq!(heads(&bed), [3]);
}

#[test]
fn what_nobody_brings_back_goes_with_the_last_day_of_the_history() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[pack.clone()], &[]);
    bed.changes(Anna, &[], &[pack.clone()]);
    let friday = bed.now;
    bed.deletes(Anna, &[pack.clone()]).expect("she may");

    bed.later(days(30));
    bed.now = bed
        .now
        .checked_sub(Span::secs(1))
        .expect("a time after 1970");
    let swept = bed.works();
    assert_eq!((swept.objects, swept.heads), (0, 0), "a second too early");
    assert!(bed.has_bytes(&pack));

    bed.later(Span::secs(1));
    assert_eq!(bed.now, friday.checked_add(days(30)).expect("a near time"));
    let swept = bed.works();
    assert_eq!((swept.objects, swept.heads), (1, 1));
    assert!(!bed.has_bytes(&pack));
    assert_eq!(
        bed.brings_back(Anna, &[pack.clone()]),
        Ok(vec![Returned::NotThere])
    );
    assert_eq!(bed.deletes(Anna, &[pack]), Ok(vec![Deleted::NotThere]));
}

/// Whoever wants the files to be gone for good makes the history as short as he can first.
#[test]
fn a_short_history_does_not_shorten_the_two_weeks() {
    let mut bed = Bed::new();
    bed.keeps_for(14);
    let pack = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[pack.clone()], &[]);
    bed.changes(Bob, &[], &[pack.clone()]);
    bed.deletes(Bob, &[pack.clone()]).expect("he may");
    bed.later(days(13));
    bed.works();
    assert_eq!(bed.brings_back(Anna, &[pack]), Ok(vec![Returned::There]));
    assert_eq!(HIDDEN_LEAST, days(14));
}

#[test]
fn a_history_that_gets_shorter_counts_for_what_goes_from_then_on() {
    let mut bed = Bed::new();
    let (old, new) = (bed.sends_pack(b"old"), bed.sends_pack(b"new"));
    bed.changes(Anna, &[old.clone(), new.clone()], &[]);
    bed.changes(Bob, &[], &[old.clone(), new.clone()]);
    bed.deletes(Bob, &[old.clone()]).expect("he may");
    bed.keeps_for(14);
    bed.deletes(Bob, &[new.clone()]).expect("he may");
    bed.later(days(20));
    bed.works();
    assert!(bed.has_bytes(&old), "the time that it was told got shorter");
    assert!(!bed.has_bytes(&new));
}

#[test]
fn a_history_that_gets_longer_keeps_also_what_is_deleted_already() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[pack.clone()], &[]);
    bed.changes(Bob, &[], &[pack.clone()]);
    bed.deletes(Bob, &[pack.clone()]).expect("he may");
    bed.later(days(29));
    bed.keeps_for(365);
    bed.later(days(300));
    bed.works();
    assert_eq!(heads(&bed), [1, 2]);
    assert_eq!(bed.brings_back(Anna, &[pack]), Ok(vec![Returned::There]));
}

#[test]
fn what_the_newest_state_needs_cannot_be_deleted() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    bed.changes(Anna, &[pack.clone()], &[]);
    let by = NeededBy::Head;
    assert_eq!(
        bed.deletes(Anna, &[pack.clone()]),
        Ok(vec![Deleted::StillNeeded { by }])
    );
    assert!(bed.is_served(&pack));
    bed.changes(Anna, &[], &[pack.clone()]);
    assert_eq!(bed.deletes(Anna, &[pack]), Ok(vec![Deleted::Gone]));
}

/// A laptop sends a pack and loses the network before it sends the state that needs it. The next cleaning of another device finds an object that
/// nobody needs.
#[test]
fn a_pack_that_no_state_has_named_stays_for_two_weeks() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    let until = bed.now.checked_add(days(14)).expect("a near time");
    bed.later(days(13));
    assert_eq!(
        bed.deletes(Bob, &[pack.clone()]),
        Ok(vec![Deleted::TooFresh { until }])
    );
    bed.later(days(1));
    assert_eq!(bed.deletes(Bob, &[pack]), Ok(vec![Deleted::Gone]));
}

/// The order names the bytes. Somebody else's file with the same name is another object.
#[test]
fn an_order_is_about_the_bytes_that_it_names() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    let other = bed.sends_pack(b"another one");
    bed.later(days(20));
    let mut wrong = pack.clone();
    wrong.hash = other.hash;
    let is = Deleted::Changed { hash: pack.hash };
    assert_eq!(bed.deletes(Bob, &[wrong.clone()]), Ok(vec![is]));
    bed.deletes(Bob, &[pack]).expect("he may");
    assert_eq!(
        bed.deletes(Bob, &[wrong.clone()]),
        Ok(vec![Deleted::NotThere])
    );
    assert_eq!(bed.brings_back(Bob, &[wrong]), Ok(vec![Returned::NotThere]));
}

/// The answer got lost, and the device sends the same order again.
#[test]
fn the_same_order_a_second_time_changes_nothing_more() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    let order = Order::Delete {
        names: vec![pack.clone()],
    };
    let way = OrderWay::Delete;
    let given = bed.order(Bob, With::Device, way, order);
    let first = bed.orders(given.clone()).expect("he may");
    assert_eq!(first.again, Again::Now);

    let second = bed.orders(given.clone()).expect("the same answer");
    assert_eq!(second.again, Again::Already);
    assert_eq!(second.says, first.says);

    // Anna has brought it back in between. The old order must not take it away a second time.
    bed.brings_back(Anna, &[pack.clone()]).expect("she may");
    let third = bed.orders(given).expect("an answer");
    assert_eq!(third.again, Again::Already);
    assert!(bed.is_served(&pack));
}

/// Example: a program deletes the same names every minute. The log of orders has a row for what happened, and none for a minute in which nothing did.
#[test]
fn an_order_that_changes_no_object_leaves_no_record() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    bed.deletes(Bob, &[pack.clone()]).expect("he may");
    let end = bed.end_of(WhichLog::Orders);
    for _ in 0..3 {
        let outcome = bed.deletes(Bob, &[pack.clone()]);
        assert_eq!(outcome, Ok(vec![Deleted::Gone]));
    }
    assert_eq!(bed.end_of(WhichLog::Orders), end);
}

/// Every order that did something can be read later, with its author.
#[test]
fn who_deleted_what_stands_in_the_log_of_orders() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    let names = vec![pack.clone()];
    let order = Order::Delete { names };
    let way = OrderWay::Delete;
    let given = bed.order(Bob, With::Device, way, order);
    bed.orders(given.clone()).expect("he may");
    let read::LogRead::Records { records, .. } = bed.reads(WhichLog::Orders, 1) else {
        panic!("nobody packs the orders");
    };
    let records = records.records.into_vec();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].record, given.record);
    assert_eq!(records[0].time, bed.now);
}

#[test]
fn a_new_state_names_no_object_that_is_not_there() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    bed.deletes(Bob, &[pack.clone()]).expect("he may");
    let (entry, object) = bed.writes_entry(1);
    let needs = [pack.clone(), object];
    let set = bed.head_set(Bob, wire::Expected::Never, &entry, &needs, &[]);
    assert_eq!(
        bed.sets_head(set.clone()),
        Err(NoSync::MissingObjects(vec![pack.name.clone()]))
    );
    bed.brings_back(Bob, &[pack]).expect("he may");
    assert!(bed.sets_head(set).is_ok());
}

/// Otherwise somebody could delete the newest state as an object that nobody needs.
#[test]
fn a_new_state_names_its_own_entry_among_what_it_needs() {
    let mut bed = Bed::new();
    let (entry, _) = bed.writes_entry(1);
    let (_, other) = bed.writes_entry(1);
    for needs in [vec![], vec![other]] {
        let set = bed.head_set(Bob, wire::Expected::Never, &entry, &needs, &[]);
        assert_eq!(bed.sets_head(set), Err(NoSync::BadHead));
    }
}

/// Bob and Anna save at the same moment. One of them is first, and the other one gets the newer state to put his change on.
#[test]
fn of_two_new_states_at_once_one_wins() {
    let mut bed = Bed::new();
    bed.changes(Anna, &[], &[]);
    let expected = bed.expected();
    let (hers, object) = bed.writes_entry(2);
    let annas = bed.head_set(Anna, expected.clone(), &hers, &[object], &[]);
    let (his, object) = bed.writes_entry(2);
    let bobs = bed.head_set(Bob, expected, &his, &[object], &[]);

    let won = bed.sets_head(annas.clone()).expect("the first one");
    assert_eq!(won.at.number, head(2));
    let is = HeadIs {
        restores: RestoreEpoch::ZERO,
        at: Some((won.at.number, won.at.hash)),
        value: hers.to_head_value(),
    };
    assert_eq!(bed.sets_head(bobs), Err(NoSync::OtherHead(is)));

    // The answer to Anna got lost. She asks again, also after others have saved.
    bed.changes(Bob, &[], &[]);
    let again = bed.sets_head(annas).expect("her own state");
    assert_eq!((again.again, again.at), (Again::Already, won.at));
}

/// RED when a head is taken whose entry names another head than the one that it replaces, or has another number than the head gets.
#[test]
fn a_head_that_does_not_name_the_one_it_replaces_is_refused() {
    let mut bed = Bed::new();
    let another = Replaced::Head(Hash48::from_bytes([0x77; 48]));
    let refused = |bed: &mut Bed, number: u64, replaced: Option<Replaced>| {
        let (entry, object) = bed.writes_entry(number);
        let replaced = replaced.unwrap_or(entry.replaced);
        let entry = EntryRef { replaced, ..entry };
        let set = bed.head_set(Bob, bed.expected(), &entry, &[object], &[]);
        let before = bed.newest();
        assert_eq!(bed.sets_head(set), Err(NoSync::BadHead), "{entry:?}");
        assert_eq!(bed.newest(), before);
    };
    refused(&mut bed, 1, Some(another));
    refused(&mut bed, 2, None);
    let first = bed.changes(Anna, &[], &[]);
    refused(&mut bed, 2, Some(another));
    refused(&mut bed, 2, Some(Replaced::Nothing));
    refused(&mut bed, 1, None);
    refused(&mut bed, 3, None);
    let second = bed.changes(Bob, &[], &[]);
    refused(&mut bed, 3, Some(Replaced::Head(first.hash)));
    assert_eq!(second.number, head(2));
}

#[test]
fn a_new_state_with_an_old_key_is_refused() {
    let mut bed = Bed::new();
    let (entry, object) = bed.writes_entry(1);
    let set = bed.head_set(Bob, wire::Expected::Never, &entry, &[object], &[]);
    let old = bed.space.clone();
    let newest = Epoch::new(2).expect("a second key");
    bed.has_space(azlin_spaces::SpaceRow {
        key_epoch: newest,
        ..old
    });
    assert_eq!(bed.sets_head(set), Err(NoSync::OtherKey { newest }));
}

/// `object_list` says what a device may clean up, so it must not say "free" about what is needed.
#[test]
fn the_list_says_what_needs_an_object() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    let since = bed.now;
    let needed = |bed: &Bed| {
        let fact = bed.object(&pack).expect("an object");
        let at = bed.at(&pack.name);
        let listed = read::listed(&bed.reg, &at, &fact).expect("a row that can be read");
        (listed.needed, listed.hidden_until)
    };
    let unset = Setting::Unset;
    assert_eq!(needed(&bed), (Needed::Unnamed { since }, unset));
    bed.changes(Anna, &[pack.clone()], &[]);
    let by = NeededBy::Head;
    assert_eq!(needed(&bed), (Needed::Needed { by }, unset));
    bed.changes(Anna, &[], &[pack.clone()]);
    assert_eq!(needed(&bed), (Needed::Free, unset));
    let until = bed.now.checked_add(days(30)).expect("a near time");
    bed.deletes(Anna, &[pack.clone()]).expect("she may");
    assert_eq!(needed(&bed), (Needed::Free, Setting::Is(until)));
}

// ---- the operator sets the files back ----

/// A storage whose map is signed with [`map_key`] 1.
fn under_an_operator() -> Bed {
    let mut bed = Bed::new();
    bed.commits(&[Change::PutIssuer(issuer())]);
    gets_a_map_key(&mut bed, 1);
    bed
}

/// The operator makes the next key for the map. The one before it counts for one more day.
fn gets_a_map_key(bed: &mut Bed, gen: u32) {
    let now = i64::try_from(bed.now.as_secs()).expect("a time of today");
    bed.commits(&[Change::AddMapKey(vouched(&map_key(gen), now))]);
}

fn restore(bed: &Bed, number: u64, from: HeadNumber, entry: LogPoint) -> RestoreAsOf {
    let newest = bed.newest().expect("a head");
    RestoreAsOf {
        account: bed.account.account,
        ask: wire::RestoreAsOf {
            space: bed.space.space,
            what: Restoring::SetBack {
                now: newest.number,
                hash: newest.hash,
                from,
                without_the_gone: Switch::Off,
            },
        },
        record: record(bed, number, entry),
    }
}

/// The record of a restore, signed with the first key of the map.
fn record(bed: &Bed, number: u64, entry: LogPoint) -> wire::SignedRestore {
    let end = LogEnd::Entry {
        number: head(entry.number.get()).non_zero(),
        hash: entry.hash,
    };
    let rows = RestoreRows::of_space(bed.space.space, end, RestoreEpoch::ZERO);
    let rows = rows.expect("a tree with one row");
    let record = rows.record(RestoreEpoch::new(number), bed.now);
    let record = record.expect("a restore after the first history");
    let rows = rows.show(|_| true).expect("the row");
    signed_by(RestoreNotice { record, rows }, &map_key(1))
}

/// The record with the signature of this key and no other.
fn signed_by(notice: RestoreNotice, key: &MapKey) -> wire::SignedRestore {
    let signature = key.sign_restore(&notice.record.signed_bytes());
    let by = RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::from_bytes(*key.public().map_key_id().bytes()),
        sig: signature.expect("a signature"),
    };
    let record = RestoreRecord {
        signatures: vec![by],
        ..notice.record
    };
    let sent = wire::SignedRestore::try_from(RestoreNotice { record, ..notice });
    sent.expect("a record of the operator")
}

/// The entry that a head names.
fn entry_of(bed: &Bed, number: HeadNumber) -> LogPoint {
    let Some(SyncFact::Head(_, row)) = bed.row(SyncPart::Head(number)) else {
        panic!("no head {number:?}");
    };
    let entry = EntryRef::from_head_value(&row.value);
    entry.expect("the value of a head").point
}

fn moves(bed: &Bed) -> Vec<Moved> {
    let mut moves = Vec::new();
    for number in 1..10 {
        let number = EntryNumber::new(number).expect("a number from 1 on");
        let key = SpaceRowKey::Of(bed.space.space, SpacePart::Moved(number));
        let row = bed.reg.space_row(&bed.account.account, &key);
        match row.expect("a registry that answers").map(|row| row.fact) {
            Some(SpaceFact::Moved(_, moved)) => moves.push(moved),
            Some(other) => panic!("another row: {other:?}"),
            None => {}
        }
    }
    moves
}

#[test]
fn the_operator_brings_the_files_of_thursday_back() {
    let mut bed = under_an_operator();
    let letters = bed.sends_pack(b"the letters");
    let trash = bed.sends_pack(b"encrypted by somebody");
    let thursday = bed.changes(Anna, &[letters.clone()], &[]);
    bed.changes(Bob, &[trash.clone()], &[letters.clone()]);
    bed.deletes(Bob, &[letters.clone()]).expect("he may");
    bed.later(days(3));

    let entry = entry_of(&bed, thursday.number);
    let asked = restore(&bed, 1, thursday.number, entry);
    let Ok(Restored::SetBack {
        again: Again::Now,
        number,
        hash,
        time,
    }) = bed.restores(asked.clone())
    else {
        panic!("the files are not back");
    };
    assert_eq!((number, hash), (head(3), thursday.hash));
    assert_eq!(heads(&bed), [1, 2, 3], "a head was taken away");
    assert!(bed.is_served(&letters), "a deleted pack did not come back");
    let free = bed.row_of(&trash).by_head;
    assert!(matches!(free, ByHead::Freed { .. }), "{free:?}");
    assert_eq!(bed.newest(), Some(HeadPlace { number, hash, time }));
    let left: Vec<u64> = moves(&bed)
        .iter()
        .map(|moved| moved.entry.number.get())
        .collect();
    assert_eq!(
        left,
        [1],
        "a new key would have to name an entry that is gone"
    );

    // Every device of the space gets the record, and the answer to the same question is the same.
    let account = &bed.account.account;
    let number = RestoreEpoch::new(1);
    let document = read::restore_document(&bed.reg, account, &bed.space.space, number);
    let document = document.expect("rows that fit");
    assert_eq!(document.as_ref(), Some(&asked.record));
    let again = bed.restores(asked).expect("the same answer");
    let hash = thursday.hash;
    let is = Restored::SetBack {
        again: Again::Already,
        number: head(3),
        hash,
        time,
    };
    assert_eq!(again, is);
}

/// The state of Thursday was made by entry 1, and it comes back as head 3. RED when the next entry has to go by the number of that entry, or when it may
/// name the head that the restore has replaced.
#[test]
fn after_a_restore_the_next_entry_fits() {
    let mut bed = under_an_operator();
    let thursday = bed.changes(Anna, &[], &[]);
    let friday = bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, thursday.number);
    let asked = restore(&bed, 1, thursday.number, entry);
    bed.restores(asked).expect("the files of Thursday");
    let back = bed.newest().expect("a head");
    assert_eq!((back.number, back.hash), (head(3), thursday.hash));

    let (second, object) = bed.writes_entry(2);
    let set = bed.head_set(Anna, bed.expected(), &second, &[object], &[]);
    assert_eq!(bed.sets_head(set), Err(NoSync::BadHead));
    let (entry, object) = bed.writes_entry(4);
    let behind_friday = EntryRef {
        replaced: Replaced::Head(friday.hash),
        ..entry
    };
    let needs = [object];
    let set = bed.head_set(Anna, bed.expected(), &behind_friday, &needs, &[]);
    assert_eq!(bed.sets_head(set), Err(NoSync::BadHead));

    let set = bed.head_set(Anna, bed.expected(), &entry, &needs, &[]);
    let done = bed.sets_head(set).expect("the entry behind the restore");
    assert_eq!((done.again, done.at.number), (Again::Now, head(4)));
    let after = bed.changes(Bob, &[], &[]);
    assert_eq!(after.number, head(5));
}

/// Only the files go back to Thursday. What was written in the conversations since then is there, so their numbers go on.
#[test]
fn setting_the_files_back_leaves_the_logs_alone() {
    let mut bed = under_an_operator();
    // Restore number 1 brought the whole storage back, years ago.
    bed.comes_back_by(1);
    let chat = LogName::from_bytes([0x61; 16]);
    let letters = bed.sends_pack(b"the letters");
    let thursday = bed.changes(Anna, &[letters.clone()], &[]);
    bed.says(Anna, chat, b"who has the letters?");
    bed.changes(Bob, &[], &[letters]);
    let entry = entry_of(&bed, thursday.number);
    let asked = restore(&bed, 5, thursday.number, entry);
    bed.restores(asked).expect("a restore that fits");
    let next = bed.says(Bob, chat, b"they are back").number;
    assert_eq!((next.restore(), next.place()), (RestoreEpoch::new(1), 2));
    assert_eq!(bed.logged(chat).len(), 2);
}

/// Some packs of Thursday are gone for good. The operator reads how many and decides.
#[test]
fn setting_back_brings_the_deleted_packs_back_or_says_how_many_are_gone() {
    let mut bed = under_an_operator();
    bed.keeps_for(365);
    let (one, two) = (bed.sends_pack(b"one"), bed.sends_pack(b"two"));
    let thursday = bed.changes(Anna, &[one.clone(), two.clone()], &[]);
    bed.changes(Bob, &[], &[one.clone(), two.clone()]);
    bed.deletes(Bob, &[one.clone(), two.clone()])
        .expect("he may");
    let gone = bed.object(&one).expect("a hidden pack");
    let purge = crate::sync_rows::ObjectChange {
        at: bed.at(&one.name),
        was: gone,
        to: crate::sync_rows::ObjectMove::Purge,
    };
    bed.commits(&[Change::ChangeObject(purge)]);

    let entry = entry_of(&bed, thursday.number);
    let mut asked = restore(&bed, 1, thursday.number, entry);
    let count = Amount::of(1);
    let before = bed.newest();
    assert_eq!(bed.restores(asked.clone()), Ok(Restored::Missing { count }));
    assert_eq!(bed.newest(), before);
    assert!(!bed.is_served(&two), "the question alone changed something");

    if let Restoring::SetBack {
        without_the_gone, ..
    } = &mut asked.ask.what
    {
        *without_the_gone = Switch::On;
    }
    let done = bed.restores(asked);
    assert!(matches!(done, Ok(Restored::SetBack { .. })), "{done:?}");
    assert!(bed.is_served(&two));
}

/// So many packs of Thursday that no order looks at all of them.
fn many_packs_of_thursday(bed: &mut Bed) -> (Vec<Named>, RestoreAsOf) {
    let send = |n: usize| bed.sends_pack(format!("pack {n}").as_bytes());
    let packs: Vec<Named> = (0..AT_ONCE + 200).map(send).collect();
    let thursday = bed.changes(Anna, &packs, &[]);
    bed.changes(Bob, &[], &packs);
    let gone = bed.deletes(Bob, &packs).expect("he may");
    assert!(gone.iter().all(|one| *one == Deleted::Gone));
    let entry = entry_of(bed, thursday.number);
    let asked = restore(bed, 1, thursday.number, entry);
    (packs, asked)
}

/// RED when somebody sees the files of Thursday before the last step, when a new head comes in between, or when a pack is forgotten.
#[test]
fn a_restore_in_many_steps_counts_with_the_last_one() {
    let mut bed = under_an_operator();
    let (packs, asked) = many_packs_of_thursday(&mut bed);
    let before = bed.newest().expect("a head");
    let mut steps = 0;
    let done = loop {
        steps += 1;
        assert!(steps < 20, "it has no end");
        if let Some(done) = bed.goes_a_step(asked.clone()).expect("a step") {
            break done;
        }
        assert_eq!(bed.newest(), Some(before), "after step {steps}");
        assert_eq!(heads(&bed), [1, 2]);
        let account = &bed.account.account;
        let number = RestoreEpoch::new(1);
        let paper = read::restore_document(&bed.reg, account, &bed.space.space, number);
        assert_eq!(paper, Ok(None), "after step {steps}");
        // Nobody writes a new head in this minute: the restore would begin again.
        let (entry, object) = bed.writes_entry(3);
        let set = bed.head_set(Bob, bed.expected(), &entry, &[object], &[]);
        let wait = SetsBackRow::QUIET;
        assert_eq!(bed.sets_head(set), Err(NoSync::BeingSetBack { wait }));
    };
    assert!(steps > 1, "one order looked at {} objects", packs.len());
    assert!(matches!(done, Restored::SetBack { .. }), "{done:?}");
    assert_eq!(heads(&bed), [1, 2, 3]);

    // Every pack is there, and it stays: nobody can delete it, and time does not take it away.
    let by = NeededBy::Head;
    let refused = vec![Deleted::StillNeeded { by }; packs.len()];
    assert_eq!(bed.deletes(Bob, &packs), Ok(refused));
    bed.later(days(400));
    bed.works();
    for pack in &packs {
        assert!(bed.is_served(pack));
        let row = bed.row_of(pack);
        assert_eq!(row.prepared, None, "the row still speaks of the restore");
        let since = head(1);
        assert_eq!(row.by_head, ByHead::Needs { since });
    }
}

/// The server that sends the steps breaks down after some of them. RED when the space takes no new head for longer than a minute, when a pack stays there
/// that was deleted, or when the same record does not bring everything back later.
#[test]
fn a_restore_that_stops_in_the_middle_changes_no_file() {
    let mut bed = under_an_operator();
    let (packs, asked) = many_packs_of_thursday(&mut bed);
    let rows = |bed: &Bed| {
        packs
            .iter()
            .map(|pack| bed.row_of(pack))
            .collect::<Vec<_>>()
    };
    let before = rows(&bed);
    for _ in 0..2 {
        assert_eq!(bed.goes_a_step(asked.clone()), Ok(None));
    }
    assert!(packs.iter().any(|pack| bed.is_served(pack)));

    bed.later(SetsBackRow::GIVEN_UP);
    bed.works();
    assert_eq!(rows(&bed), before);
    assert!(packs.iter().all(|pack| !bed.is_served(pack)));
    assert_eq!(bed.row(SyncPart::SetsBack), None);

    let done = bed.restores(asked);
    assert!(matches!(done, Ok(Restored::SetBack { .. })), "{done:?}");
    assert!(packs.iter().all(|pack| bed.is_served(pack)));
}

/// A minute after the last step the space takes new heads again. The record names the head of before, so the operator looks and signs a new one.
#[test]
fn a_new_head_ends_a_restore_that_stands_still() {
    let mut bed = under_an_operator();
    let (packs, asked) = many_packs_of_thursday(&mut bed);
    for _ in 0..2 {
        assert_eq!(bed.goes_a_step(asked.clone()), Ok(None));
    }
    bed.later(SetsBackRow::QUIET);
    let newest = bed.changes(Bob, &[], &[]);
    let refused = bed.goes_a_step(asked);
    assert!(matches!(refused, Err(NoSync::OtherHead(_))), "{refused:?}");

    let thursday = head(1);
    let entry = entry_of(&bed, thursday);
    let next = restore(&bed, 2, thursday, entry);
    let done = bed.restores(next).expect("a new record");
    let Restored::SetBack { number, .. } = done else {
        panic!("the files are not back: {done:?}");
    };
    assert_eq!(number.get(), newest.number.get() + 1);
    assert!(packs.iter().all(|pack| bed.is_served(pack)));
}

/// Anna brings a pack back herself while the restore has only shown it. RED when it goes again because the restore stopped.
#[test]
fn what_somebody_brings_back_during_a_restore_stays() {
    let mut bed = under_an_operator();
    let (packs, asked) = many_packs_of_thursday(&mut bed);
    for _ in 0..2 {
        assert_eq!(bed.goes_a_step(asked.clone()), Ok(None));
    }
    let shown = packs.iter().find(|pack| bed.is_served(pack));
    let shown = shown.expect("a pack that the restore has shown").clone();
    let back = bed.brings_back(Anna, &[shown.clone()]);
    assert_eq!(back, Ok(vec![Returned::There]));
    bed.later(SetsBackRow::GIVEN_UP);
    bed.works();
    let served: Vec<&Named> = packs.iter().filter(|pack| bed.is_served(pack)).collect();
    assert_eq!(served, [&shown]);
}

/// A tool that signs milliseconds would leave no number for the next restore of the whole storage.
#[test]
fn the_number_of_a_restore_is_a_time_in_seconds() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, first.number);
    let milliseconds = bed.now.as_secs() * 1_000;
    let asked = restore(&bed, milliseconds, first.number, entry);
    assert_eq!(bed.restores(asked), Err(NoSync::BadRestore));
}

/// Both kinds of a restore count together: that of one space, and that of the whole storage.
#[test]
fn no_number_of_a_restore_is_given_twice() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, first.number);
    let one = restore(&bed, 1, first.number, entry);
    let newest = RestoreEpoch::new(4);
    bed.comes_back_by(4);
    let refused = Err(NoSync::OtherRestore { newest });
    assert_eq!(bed.restores(one), refused);
    let five = restore(&bed, 5, first.number, entry);
    assert!(bed.restores(five).is_ok());

    // The same number with another time is another restore.
    bed.later(days(1));
    let other = restore(&bed, 5, first.number, entry);
    let newest = RestoreEpoch::new(5);
    let refused = Err(NoSync::OtherRestore { newest });
    assert_eq!(bed.restores(other), refused);
}

#[test]
fn a_restore_names_the_entry_that_the_head_has() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    let second = bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, second.number);
    let wrong = restore(&bed, 1, first.number, entry);
    assert_eq!(bed.restores(wrong), Err(NoSync::BadRestore));
    let entry = entry_of(&bed, first.number);
    let nowhere = restore(&bed, 1, head(9), entry);
    assert_eq!(bed.restores(nowhere), Err(NoSync::NoSuchHead));
}

/// A leader that somebody has taken over can write whatever it likes into an order, and the other servers of the group look at the signature
/// themselves. Nobody goes back to Thursday because of it.
#[test]
fn nobody_sets_files_back_without_the_operator() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, first.number);
    let asked = restore(&bed, 1, first.number, entry);
    let refused = |bed: &mut Bed, record: wire::SignedRestore, what: &str| {
        let before = bed.newest();
        let forged = RestoreAsOf {
            record,
            ..asked.clone()
        };
        assert_eq!(bed.restores(forged), Err(NoSync::BadRestore), "{what}");
        assert_eq!(bed.newest(), before, "{what}");
    };

    let notice = RestoreNotice::from(asked.record.clone());
    let mallory = map_key_of(&root_of(2), 1, 1);
    let by_mallory = signed_by(notice.clone(), &mallory);
    refused(&mut bed, by_mallory.clone(), "a key of another root");
    let mut two = asked.record.clone();
    let both = [asked.record.signed.as_slice(), by_mallory.signed.as_slice()].concat();
    two.signed = List::new(both).expect("two signatures");
    refused(&mut bed, two, "one of two signatures is false");
    let mut later = asked.record.clone();
    later.number = RestoreEpoch::new(2);
    refused(&mut bed, later, "the signature is under another number");

    // The key was stolen, and the operator has a new one. A day later the old one signs no restore any more.
    gets_a_map_key(&mut bed, 2);
    bed.later(days(2));
    refused(&mut bed, asked.record.clone(), "a key that was replaced");
    let good = signed_by(notice, &map_key(2));
    let done = bed.restores(RestoreAsOf {
        record: good,
        ..asked.clone()
    });
    assert!(matches!(done, Ok(Restored::SetBack { .. })), "{done:?}");

    // A group that has not taken a map yet knows no operator.
    let mut young = Bed::new();
    young.changes(Anna, &[], &[]);
    refused(&mut young, asked.record.clone(), "no map");
}

/// The operator has a new key of the map, and the devices believe only keys that count now.
#[test]
fn a_known_restore_gets_the_signature_of_a_new_key() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    bed.changes(Bob, &[], &[]);
    let entry = entry_of(&bed, first.number);
    let asked = restore(&bed, 1, first.number, entry);
    bed.restores(asked.clone()).expect("a restore");

    let sign = |bed: &mut Bed, gen: u32| {
        let mut again = asked.clone();
        again.ask.what = Restoring::SignAgain;
        again.record = signed_by(asked.record.clone().into(), &map_key(gen));
        bed.restores(again)
    };
    assert_eq!(sign(&mut bed, 2), Err(NoSync::BadRestore), "not known yet");
    gets_a_map_key(&mut bed, 2);
    let (now, already) = (Again::Now, Again::Already);
    assert_eq!(sign(&mut bed, 2), Ok(Restored::Signed { again: now }));
    assert_eq!(sign(&mut bed, 2), Ok(Restored::Signed { again: already }));
    let account = &bed.account.account;
    let document =
        read::restore_document(&bed.reg, account, &bed.space.space, RestoreEpoch::new(1));
    let document = document.expect("rows that fit").expect("the restore");
    assert_eq!(document.signed.as_slice().len(), 2);
    // Key 1 is ended after a day. It adds no signature any more, and the one that it made stays as long as there is room.
    bed.later(days(2));
    assert_eq!(sign(&mut bed, 1), Err(NoSync::BadRestore));
    assert_eq!(sign(&mut bed, 2), Ok(Restored::Signed { again: already }));
    let unknown = restore(&bed, 7, first.number, entry);
    let unknown = RestoreAsOf {
        ask: wire::RestoreAsOf {
            what: Restoring::SignAgain,
            ..unknown.ask
        },
        record: signed_by(unknown.record.into(), &map_key(2)),
        ..unknown
    };
    assert_eq!(bed.restores(unknown), Err(NoSync::NoSuchRestore));
}

/// The storage came back from a copy whose team log ends with entry 45. Somebody who names entry 75 of the time before has read the first 45, and only
/// the signed record says so. A record that cannot be read is a fault: "there was no restore" would be another answer about him.
#[test]
fn the_records_of_all_restores_say_what_is_left_of_a_list() {
    let mut bed = under_an_operator();
    let first = bed.changes(Anna, &[], &[]);
    bed.changes(Bob, &[], &[]);
    let (account, space) = (bed.account.account, bed.space.space);
    let files = entry_of(&bed, first.number);
    let asked = restore(&bed, 1, first.number, files);
    bed.restores(asked).expect("a restore of the files");

    let team = ChainId::team_log(account);
    let last = Head {
        chain: team,
        seq: ChainSeq::new(45),
        hash: Hash48::from_bytes([45; 48]),
    };
    let row = RestoreRow::Chain {
        head: last,
        before: RestoreEpoch::ZERO,
    };
    let rows = RestoreRows::new([row]).expect("a tree with one row");
    let (of_the_files, of_all) = (RestoreEpoch::new(1), RestoreEpoch::new(2));
    let record = rows.record(of_all, bed.now).expect("a later restore");
    let rows = rows.show(|_| true).expect("the row");
    let document = signed_by(RestoreNotice { record, rows }, &map_key(1)).encode();
    let mut puts = |document: Vec<u8>| {
        let number = of_all;
        let fact = SyncFact::OfTeam(SignedRow { number, document });
        bed.commits(&[Change::PutSyncRow(SyncRow { account, fact })]);
        restores(&bed.reg, &account, &space, &[account])
    };

    let known = puts(document.expect("a short document")).expect("rows that fit");
    let left = known.common_chain(&team, RestoreEpoch::ZERO, of_all);
    assert_eq!(left, Common::UpTo(last));
    let end = LogEnd::Entry {
        number: head(files.number.get()).non_zero(),
        hash: files.hash,
    };
    let left = known.common_log(&space, RestoreEpoch::ZERO, of_the_files);
    assert_eq!(left, Common::UpTo(end));

    assert!(puts(b"no document".to_vec()).is_err());
}

/// A record that somebody sends with the message of another order is not taken: a program may be allowed to delete and not to lift a hold.
#[test]
fn each_message_takes_only_its_own_orders() {
    let mut bed = Bed::new();
    let pack = bed.sends_pack(b"a letter");
    bed.later(days(20));
    let order = Order::Back { names: vec![pack] };
    let given = bed.order(Bob, With::Device, OrderWay::Delete, order);
    let refused = Err(NoSync::Record(BadRecord::OtherMessage));
    assert_eq!(bed.orders(given), refused);
}
