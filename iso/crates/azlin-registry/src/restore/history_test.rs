//! The lists of people go on after the storage came back from a copy.

use azlin_chain::{ChainId, LogEnd, RestoreNotice, RestoreRows, RowName};
use azlin_regbase::{Fits, Kept, Place, ReadList};
use azlin_seams::{ChainSeq, RestoreEpoch};
use azlin_space_log::UpTo;
use azlin_spaces::{GrantRole, HistoryMode};
use azlin_teamlog::TeamState;
use azlin_wire::head::Header;
use azlin_wire::verbs::{KeyOf, SignedRestore};

use super::{kept_since, Floors};
use crate::dispatch::spaces::bed::{
    account, change, create, person, point, revoke, Bed, ALICE, BOB, CAROL, OTHER_SPACE, SPACE,
};
use crate::dispatch::spaces::{Message, Refused, Sent, SpacesCmd};
use crate::dispatch::team_log::RecentTeams;
use crate::error::StoreError;
use crate::restore::bed::{after_a_restore, at, number, record_for, signs, DAY};
use crate::restore::newest_of_storage;
use crate::store::{Change, RegistryStore};
use crate::sync_rows::{NewestRestores, SignedRow, SyncFact, SyncRow, SyncRowKey, CLUSTER};

const FRIDAY: u64 = 1_900_000_000;

/// Bob and Carol may write in the space, and Carol wrote its newest file.
fn on_thursday() -> Bed {
    let mut bed = Bed::new(HistoryMode::Full);
    for one in [BOB, CAROL] {
        bed.lets_in(person(one), GrantRole::Editor);
    }
    bed.moves_the_head(CAROL, 3);
    bed
}

fn length(bed: &Bed) -> ChainSeq {
    bed.team_place().seq
}

/// The storage burnt down on Friday and came back from the copy of Thursday. Then Bob is taken out. The space needs a new key, or he goes on
/// reading what is written after that. The key names the entry that Carol wrote before the restore, and the group finds out from the record of the
/// restore that she could write then.
#[test]
fn after_a_restore_of_the_storage_a_space_gets_a_new_key() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let (mut bed, restore) = after_a_restore(&on_thursday(), FRIDAY, &TEAMS);
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
    bed.gets_a_key(UpTo::Entry(point(3)));
    let list = bed.list();
    assert_eq!(list.key_epoch().map(|key| key.get()), Some(2));
    assert_eq!(list.chain().epoch(), restore);
}

/// The same when he is gone from the whole account, and when the storage came back twice.
#[test]
fn a_member_who_leaves_after_two_restores_has_no_way_back_to_the_files() {
    static ONE: RecentTeams = RecentTeams::new(100);
    static TWO: RecentTeams = RecentTeams::new(100);
    let (mut friday, _) = after_a_restore(&on_thursday(), FRIDAY, &ONE);
    friday.moves_the_head(CAROL, 4);
    let (mut monday, second) = after_a_restore(&friday, FRIDAY + 3 * DAY, &TWO);
    monday.leaves(BOB);
    assert_eq!(monday.team().tip().epoch(), second);
    monday.gets_a_key(UpTo::Entry(point(4)));
    assert_eq!(monday.list().key_epoch().map(|key| key.get()), Some(2));
}

/// The log of the team goes on, and another server works out the same state from the rows, with the entries from before and after.
#[test]
fn a_team_log_goes_on_with_the_number_of_the_restore() {
    static ONE: RecentTeams = RecentTeams::new(100);
    static OTHER: RecentTeams = RecentTeams::new(100);
    let copy = on_thursday();
    let (mut bed, restore) = after_a_restore(&copy, FRIDAY, &ONE);
    assert_eq!(length(&bed), length(&copy));
    assert_eq!(bed.team_place().restores, restore);
    bed.leaves(CAROL);
    assert_eq!(length(&bed), length(&copy).next().expect("a short log"));
    let here = bed.team();
    bed.teams = &OTHER;
    assert_eq!(bed.team().state_hash(), here.state_hash());
}

/// Bob's laptop was off on Friday, and it sends what it signed on Thursday evening, after the copy was made.
#[test]
fn an_entry_from_before_the_restore_is_not_taken_after_it() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let copy = on_thursday();
    let old = copy.entry(ALICE, revoke(person(BOB)));
    let (mut bed, _) = after_a_restore(&copy, FRIDAY, &TEAMS);
    let refused = bed.sends(&revoke(person(BOB)), old, Vec::new());
    assert_eq!(refused, Err(Refused::ReadOn(bed.places())));
}

/// Without this a manager could write one entry with an invented number. The list would refuse everything that honest people send, for ever, and
/// also the entry that takes him out.
#[test]
fn nobody_names_a_restore_that_never_was() {
    let mut bed = on_thursday();
    for invented in [1, FRIDAY, u64::MAX] {
        let op = revoke(person(BOB));
        let team = bed.team_place();
        let entry = bed.entry_after(number(invented), SPACE, ALICE, op.clone(), team);
        let refused = bed.sends(&op, entry, Vec::new());
        assert_eq!(refused, Err(Refused::ReadOn(bed.places())), "{invented}");
    }
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
}

/// An account that opens on Saturday has no row about the restore of Friday, and its first entry names it.
#[test]
fn a_new_account_begins_with_the_newest_restore() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let (bed, restore) = after_a_restore(&on_thursday(), FRIDAY, &TEAMS);
    let mut state = TeamState::empty(account());
    let floors = Floors::read(&bed.reg).expect("a registry that answers");
    assert_eq!(floors.raise_to_the_newest(&mut state), Ok(()));
    assert_eq!(state.tip().epoch(), restore);
}

/// The operator set the files of another space back. No list of people went back, so no list waits for that number.
#[test]
fn a_restore_of_one_space_does_not_touch_the_team_log() {
    let mut bed = on_thursday();
    let rows = RestoreRows::of_space(SPACE, LogEnd::Empty, RestoreEpoch::ZERO).expect("a tree");
    let mut record = rows.record(number(FRIDAY), at(FRIDAY)).expect("a record");
    record.signatures = signs(&record);
    let notice = RestoreNotice {
        record,
        rows: Vec::new(),
    };
    let sent = SignedRestore::try_from(notice).expect("a record that can be sent");
    let row = SignedRow {
        number: number(FRIDAY),
        document: sent.encode().expect("a short record"),
    };
    let put = |fact| {
        Change::PutSyncRow(SyncRow {
            account: CLUSTER,
            fact,
        })
    };
    let changes = [
        put(SyncFact::Signed(row)),
        put(SyncFact::Restores(NewestRestores {
            any: number(FRIDAY),
            of_storage: RestoreEpoch::ZERO,
        })),
    ];
    bed.reg.commit(&changes).expect("rows that fit");
    assert_eq!(newest_of_storage(&bed.reg), Ok(RestoreEpoch::ZERO));
    bed.does(ALICE, revoke(person(BOB)), Vec::new());
}

/// Restore 1 brought the copy back, two people left, and restore 2 brought the same copy back once more.
#[test]
fn the_records_say_how_much_of_a_log_is_left() {
    static ONE: RecentTeams = RecentTeams::new(100);
    static TWO: RecentTeams = RecentTeams::new(100);
    let copy = on_thursday();
    let left = length(&copy);
    let (friday, first) = after_a_restore(&copy, FRIDAY, &ONE);
    let (monday, second) = after_a_restore(&friday, FRIDAY + 3 * DAY, &TWO);
    let team = monday.team();
    for since in [RestoreEpoch::ZERO, first] {
        let kept = kept_since(&monday.reg, &team, since);
        assert_eq!(kept, Ok(Kept::UpTo(left)), "{since:?}");
    }
    let invented = kept_since(&monday.reg, &team, number(5));
    assert_eq!(invented, Ok(Kept::NotKnown));
    assert_eq!(team.tip().epoch(), second);
}

/// "I cannot read it" is not "there was none": an entry after the restore stands there, and the record is damaged.
#[test]
fn a_damaged_record_is_not_no_restore() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let (mut bed, restore) = after_a_restore(&on_thursday(), FRIDAY, &TEAMS);
    let gone = Change::DropSyncRow {
        account: CLUSTER,
        key: SyncRowKey::Signed(restore),
    };
    bed.leaves(BOB);
    bed.reg.commit(&[gone]).expect("a row that can go");
    let floors = Floors::read(&bed.reg).expect("a registry that answers");
    let raised = floors.raise(&mut TeamState::empty(account()), restore);
    assert!(matches!(raised, Err(StoreError::Corrupt(_))), "{raised:?}");
}

/// What Alice signed on Thursday still fits when the restore kept the entry.
#[test]
fn a_place_from_before_the_restore_fits_when_its_entry_is_still_there() {
    static TEAMS: RecentTeams = RecentTeams::new(100);
    let copy = on_thursday();
    let old = copy.team_place();
    let (bed, _) = after_a_restore(&copy, FRIDAY, &TEAMS);
    struct Log<'a>(&'a Bed);
    impl ReadList for Log<'_> {
        fn restores(&self) -> RestoreEpoch {
            self.0.team_place().restores
        }

        fn entry(&self, seq: ChainSeq) -> azlin_regbase::EntryRead {
            let place = self.0.team_place();
            assert_eq!(seq, place.seq);
            azlin_regbase::EntryRead::Hash(place.hash)
        }

        fn kept_since(&self, since: RestoreEpoch) -> Kept {
            kept_since(&self.0.reg, &self.0.team(), since).expect("rows that can be read")
        }
    }
    assert_eq!(old.fits(&Log(&bed)), Fits::Same);
    let later = Place {
        seq: old.seq.next().expect("a short log"),
        ..old
    };
    assert_eq!(later.fits(&Log(&bed)), Fits::LostWithRestore);
}

/// The messages of a space that was made after a restore have the number of this restore, so a phone looks for it on the way back from the next one.
/// The record of the next one names it, also for this space, which was not in the first copy.
#[test]
fn a_space_that_is_made_after_a_restore_has_it_before_the_next_one() {
    static ONE: RecentTeams = RecentTeams::new(100);
    static TWO: RecentTeams = RecentTeams::new(100);
    let (mut bed, first) = after_a_restore(&on_thursday(), FRIDAY, &ONE);
    let mut key = bed.key_for(&person(ALICE), 1);
    key.of = KeyOf::Space { space: OTHER_SPACE };
    let entry = bed.entry_in(
        OTHER_SPACE,
        ALICE,
        create(HistoryMode::Full),
        bed.team_place(),
    );
    let made = bed.gives(&SpacesCmd::Change(Sent {
        message: Message::SpaceCreate,
        account: account(),
        space: OTHER_SPACE,
        change: change(entry, vec![key]),
    }));
    assert!(made.is_ok(), "{made:?}");

    let (bed, second) = after_a_restore(&bed, FRIDAY + DAY, &TWO);
    for space in [SPACE, OTHER_SPACE] {
        let record = record_for(&bed.reg, space, second);
        let row = record.row(&RowName::Chain(ChainId::space(space)));
        assert_eq!(row.expect("a row about the space").before(), first);
    }
}
