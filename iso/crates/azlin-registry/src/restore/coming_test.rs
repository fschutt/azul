use azlin_content::PackId;
use azlin_content::PackName;
use azlin_erasure::{Erased, Erasing, Kept, Stage};
use azlin_regbase::{DayStart, ObjectName, RecordNumber};
use azlin_teamlog::EntitlementVersion;

use super::*;
use crate::dispatch::spaces::bed::{account, OTHER_SPACE, SPACE};
use crate::erase_rows::EraseRow;
use crate::restore::bed::{at, comes_back, commits, storage, DAY};
use crate::store::{Change, MemRegistry, RegistryStore};
use crate::sync_rows::{ObjectRow, RestoreRow, SyncFact, SyncPart, SyncRowKey};

const FRIDAY: u64 = 1_900_000_000;
const NOW: LeaderTime = LeaderTime::from_secs(FRIDAY + 60);

fn file() -> Named {
    Named {
        name: ObjectName::Pack {
            id: PackId::from_bytes([5; 16]),
        },
        hash: PackName::from_bytes([5; 32]),
    }
}

fn place(space: SpaceId) -> ObjectAt {
    ObjectAt {
        account: account(),
        space,
        name: file().name,
    }
}

/// The new storage, in which the row about the file says this.
fn with(gone: Gone) -> MemRegistry {
    let mut copy = storage();
    let row = ObjectRow {
        gone,
        ..ObjectRow::new(file())
    };
    commits(&mut copy, vec![SyncFact::Object(SPACE, row)]);
    comes_back(&copy, FRIDAY).0
}

fn what_comes(store: &MemRegistry, hidden: Option<LeaderTime>) -> Comes {
    comes(store, &place(SPACE), &file(), hidden, NOW).expect("a registry that answers")
}

/// RED when the mark comes later than the rows: in between somebody hears that his files are gone.
#[test]
fn the_files_are_on_their_way_from_the_first_entry_on() {
    let copy = storage();
    assert_eq!(all_back(&copy, &account(), &SPACE), Ok(ComesBack::Whole));
    let (mut store, restore) = comes_back(&copy, FRIDAY);
    let coming = Ok(ComesBack::StillComing);
    assert_eq!(all_back(&store, &account(), &SPACE), coming);
    assert_eq!(still_coming(&store, &account()), Ok(vec![SPACE]));
    // Somebody makes this one on Sunday. Nothing of it is in the copy.
    assert_eq!(
        all_back(&store, &account(), &OTHER_SPACE),
        Ok(ComesBack::Whole)
    );

    let key = SyncRowKey::Of(SPACE, SyncPart::Restore(restore));
    let row = store.sync_row(&account(), &key).expect("a registry");
    let Some(SyncFact::Restore(_, row)) = row.map(|row| row.fact) else {
        panic!("no row about the restore");
    };
    let files = FilesBack::All;
    let row = RestoreRow { files, ..row };
    commits(&mut store, vec![SyncFact::Restore(SPACE, row)]);
    assert_eq!(all_back(&store, &account(), &SPACE), Ok(ComesBack::Whole));
    assert_eq!(still_coming(&store, &account()), Ok(Vec::new()));

    // The new servers are lost as well, and the same files come once more.
    let (again, _) = comes_back(&store, FRIDAY + DAY);
    assert_eq!(all_back(&again, &account(), &SPACE), coming);
}

#[test]
fn what_was_deleted_comes_back_deleted_and_what_was_erased_does_not() {
    let since = at(FRIDAY - 5 * DAY);
    let until = at(FRIDAY + 25 * DAY);
    let by = RecordNumber::FIRST;
    let hidden = Gone::Hidden { since, until };
    let deleted = Comes::Hidden { since };
    // What the row says, what the copy says about the file, and what becomes of it.
    let all = [
        (Gone::No, None, Comes::There),
        // hidden without a row about it: somebody took it out of a file request
        (Gone::No, Some(since), deleted),
        (hidden, Some(since), deleted),
        (hidden, None, deleted),
        (
            Gone::Erasing {
                by,
                hidden: Some((since, until)),
            },
            None,
            deleted,
        ),
        (
            Gone::Erasing { by, hidden: None },
            None,
            Comes::Hidden { since: NOW },
        ),
        (Gone::Purged { at: since }, Some(since), Comes::Not),
        (Gone::Purged { at: since }, None, Comes::Not),
        (Gone::Erased { at: since }, None, Comes::Not),
    ];
    for (gone, says, expected) in all {
        let store = with(gone);
        assert_eq!(what_comes(&store, says), expected, "{gone:?}, {says:?}");
    }
}

/// The picture of last year was erased, and somebody has put another one under the same name since. RED when the row about the first one takes the
/// second one away.
#[test]
fn a_row_about_another_file_with_this_name_says_nothing() {
    let store = with(Gone::Erased { at: at(FRIDAY) });
    let another = Named {
        hash: PackName::from_bytes([6; 32]),
        ..file()
    };
    let says = comes(&store, &place(SPACE), &another, None, NOW);
    assert_eq!(says, Ok(Comes::There));
}

#[test]
fn a_file_of_a_space_that_nobody_has_does_not_come_back() {
    let store = with(Gone::No);
    let says = comes(&store, &place(OTHER_SPACE), &file(), None, NOW);
    assert_eq!(says, Ok(Comes::Not));
}

/// Alice wants to be forgotten. Her files stay in the copy for some weeks. RED when a restore brings them back: only a space on which a court has
/// put a hold comes.
#[test]
fn nothing_of_an_erased_account_comes_back_but_what_a_hold_keeps() {
    let mut store = with(Gone::No);
    let line = Erased {
        account: account(),
        paper: EntitlementVersion(3),
        day: DayStart::of(NOW),
    };
    let erasing = Erasing {
        account: account(),
        stage: Stage::NextSpace { after: None },
    };
    let erased = [
        Change::PutEraseRow(EraseRow::Line(line)),
        Change::PutEraseRow(EraseRow::Under(erasing)),
    ];
    store.commit(&erased).expect("rows that fit");
    assert_eq!(what_comes(&store, None), Comes::Not);

    let kept = EraseRow::Kept(account(), Kept::by_hold(SPACE, NOW));
    store
        .commit(&[Change::PutEraseRow(kept)])
        .expect("a row that fits");
    assert_eq!(what_comes(&store, None), Comes::There);
}
