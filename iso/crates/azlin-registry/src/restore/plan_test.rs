use azlin_chain::{ChainId, LogEnd, RestoreRow, RowName};
use azlin_seams::RestoreEpoch;
use azlin_spaces::HistoryMode;

use super::{Files, NotReadable, Plan, WhyLeftOut};
use crate::dispatch::spaces::bed::{account, Bed, SPACE};
use crate::restore::bed::{
    at, comes_back, entry, head, number, plan, storage, writes_a_head, writes_up_to, DAY,
};
use crate::store::{Change, MemRegistry, RegistryStore};
use crate::sync_rows::{SyncRowKey, CLUSTER};

const FRIDAY: u64 = 1_900_000_000;

/// Why there is no table.
fn why(copy: &MemRegistry, restore: RestoreEpoch) -> NotReadable {
    match Plan::read(copy, restore, at(FRIDAY)) {
        Ok(_) => panic!("there is a table"),
        Err(why) => why,
    }
}

fn row(plan: &Plan, name: RowName) -> Option<RestoreRow> {
    let shown = plan.rows().show(|row| *row == name).expect("a tree");
    shown.first().map(|shown| shown.row)
}

#[test]
fn a_space_has_three_rows_and_a_space_without_files_too() {
    let mut copy = storage();
    let empty = plan(&copy, number(FRIDAY), FRIDAY);
    assert_eq!(empty.record().rows.0, 3);
    assert_eq!((empty.accounts(), empty.spaces().len()), (1, 1));
    assert_eq!(empty.spaces()[0].files, Files::Never);
    let Some(RestoreRow::Log { end, before, .. }) = row(&empty, RowName::Log(SPACE)) else {
        panic!("no row for the files");
    };
    assert_eq!((end, before), (LogEnd::Empty, RestoreEpoch::ZERO));

    writes_up_to(&mut copy, SPACE, 9, 1);
    let full = plan(&copy, number(FRIDAY), FRIDAY);
    let (from, to) = (head(9), head(10));
    assert_eq!(full.spaces()[0].files, Files::Head { from, to });
    let Some(RestoreRow::Log { end, .. }) = row(&full, RowName::Log(SPACE)) else {
        panic!("no row for the files");
    };
    let last = entry(9, 1);
    assert_eq!(end.number(), 9);
    assert!(matches!(end, LogEnd::Entry { hash, .. } if hash == last.hash()));
    for name in [
        RowName::Chain(ChainId::team_log(account())),
        RowName::Chain(ChainId::space(SPACE)),
    ] {
        assert!(row(&full, name).is_some(), "{name}");
    }
}

/// The operator and the first server read the copy on two computers.
#[test]
fn the_same_copy_gives_the_same_table_on_every_computer() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    let one = plan(&copy, number(FRIDAY), FRIDAY);
    let other = plan(&copy.clone(), number(FRIDAY), FRIDAY);
    assert!(one.agrees(other.record()));

    // one more head, another number, another time: each is another table
    let mut later = copy.clone();
    writes_up_to(&mut later, SPACE, 10, 1);
    for other in [
        plan(&later, number(FRIDAY), FRIDAY),
        plan(&copy, number(FRIDAY + 1), FRIDAY),
        plan(&copy, number(FRIDAY), FRIDAY + 1),
    ] {
        assert!(!one.agrees(other.record()));
    }
}

/// The highest number in the copy is the lowest one that is too low.
#[test]
fn a_number_that_the_copy_knows_is_refused() {
    let (copy, first) = comes_back(&storage(), FRIDAY);
    let refused = NotReadable::NumberTaken { highest: first };
    assert_eq!(why(&copy, first), refused);
    assert_eq!(why(&copy, number(first.get() - 1)), refused);
    let next = first.next().expect("a higher number");
    assert_eq!(plan(&copy, next, FRIDAY).record().epoch, next);
}

/// The storage was set back on Friday. A copy of Saturday without the record of Friday would lock every device out: each asks for the record that
/// a row names, and nobody has it.
#[test]
fn a_restore_without_an_older_record_does_not_open() {
    let mut old = storage();
    writes_up_to(&mut old, SPACE, 9, 1);
    let (mut copy, friday) = comes_back(&old, FRIDAY);
    let saturday = number(FRIDAY + DAY);
    // with the record it opens
    plan(&copy, saturday, FRIDAY + DAY);

    let gone = Change::DropSyncRow {
        account: CLUSTER,
        key: SyncRowKey::Signed(friday),
    };
    copy.commit(&[gone]).expect("a row less");
    let refused = NotReadable::OlderRecord { number: friday };
    assert_eq!(why(&copy, saturday), refused);
}

#[test]
fn an_empty_copy_is_no_copy() {
    assert_eq!(why(&MemRegistry::new(), number(1)), NotReadable::NoAccount);
}

/// Somebody who may write put a head there that names entry 9,000,000. No device follows it. The other spaces come back all the same, and the
/// operator sees which one he has to set back himself.
#[test]
fn a_head_that_no_device_follows_leaves_only_these_files_out() {
    let mut copy = storage();
    writes_up_to(&mut copy, SPACE, 9, 1);
    writes_a_head(&mut copy, SPACE, 10, entry(9_000_000, 1));
    let plan = plan(&copy, number(FRIDAY), FRIDAY);
    assert_eq!(plan.spaces()[0].files, Files::LeftOut);
    let [left_out] = plan.left_out() else {
        panic!("one space: {:?}", plan.left_out());
    };
    assert_eq!(
        (left_out.space, left_out.why),
        (SPACE, WhyLeftOut::NoGoodHead)
    );
    // The people in the space are known all the same.
    assert_eq!(plan.record().rows.0, 2);
    assert!(row(&plan, RowName::Log(SPACE)).is_none());
}

/// A new key names an entry of the files. A copy in which the space has no files at all was not made at one moment.
#[test]
fn a_member_list_that_names_a_head_that_is_gone_is_told() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.moves_the_head(crate::dispatch::spaces::bed::ALICE, 4);
    bed.gets_a_key(azlin_space_log::UpTo::Entry(
        crate::dispatch::spaces::bed::point(4),
    ));
    let plan = plan(&bed.reg, number(FRIDAY), FRIDAY);
    assert_eq!(plan.left_out()[0].why, WhyLeftOut::HeadIsGone);
}

/// The space at the highest number of all is the last one, and the walk ends there.
#[test]
fn the_walk_over_the_spaces_ends() {
    let last = azlin_regbase::SpaceId::from_bytes([0xff; 16]);
    assert_eq!(super::behind(last), None);
    let first = azlin_regbase::SpaceId::from_bytes([0; 16]);
    let mut second = [0; 16];
    second[15] = 1;
    assert_eq!(
        super::behind(first).map(|space| *space.as_bytes()),
        Some(second)
    );
}
