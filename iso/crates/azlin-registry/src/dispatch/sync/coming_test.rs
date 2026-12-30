//! Orders about files that are still on their way out of a copy.

use azlin_regbase::Named;
use azlin_seams::{RestoreEpoch, Span};
use azlin_sync_node::{HoldOn, LockKind, Order};
use azlin_wire::refuse::{Refusal as WireRefusal, WhyWait};
use azlin_wire::verbs::{Deleted, Ordered, Returned};

use super::bed::{Bed, Who, With, SPACE};
use super::refused::NoSync;
use super::{FilesAreBack, OrderWay, SyncCmd, SyncReply};
use crate::store::Change;
use crate::sync_rows::{
    FilesBack, Gone, ObjectChange, ObjectFact, ObjectMove, RestoreRow, SyncFact, SyncRow,
};
use Who::{Anna, Bob, Erik};
use With::{Device, Finger};

/// The restore of these tests.
const RESTORE: u64 = 7;

impl Bed {
    /// The servers are lost, and the storage comes back: every row is there again at once, and these files are still on their way.
    fn only_its_rows_come_back(&mut self, files: &[Named]) -> Vec<(Named, ObjectFact)> {
        let mut coming = Vec::new();
        for file in files {
            let was = self.object(file).expect("a file of the copy");
            self.commits(&[Change::ChangeObject(ObjectChange {
                at: self.at(&file.name),
                was,
                to: ObjectMove::Purge,
            })]);
            coming.push((file.clone(), was));
        }
        self.comes_back_by(RESTORE);
        let row = RestoreRow {
            number: RestoreEpoch::new(RESTORE),
            document: Vec::new(),
            head: None,
            files: FilesBack::OnTheWay,
        };
        self.commits(&[Change::PutSyncRow(SyncRow {
            account: self.account.account,
            fact: SyncFact::Restore(SPACE, row),
        })]);
        coming
    }

    /// The leader writes these back as they were.
    fn come(&mut self, files: Vec<(Named, ObjectFact)>) {
        for (file, fact) in files {
            self.reg.put_object(self.at(&file.name), fact);
        }
    }

    fn all_are_back(&mut self, restore: u64) -> Result<SyncReply, NoSync> {
        self.gives(SyncCmd::FilesBack(FilesAreBack {
            account: self.account.account,
            space: SPACE,
            restore: RestoreEpoch::new(restore),
        }))
    }
}

/// RED when a server says that a file is gone which comes an hour later: the device takes the folder for damaged.
#[test]
fn an_order_about_a_file_that_is_still_on_its_way_waits() {
    let mut bed = Bed::new();
    let (picture, letter) = (bed.sends_pack(b"the picture"), bed.sends_pack(b"a letter"));
    let both = [picture.clone(), letter.clone()];
    bed.changes(Anna, &both, &[]);
    bed.changes(Anna, &[], &both);
    let coming = bed.only_its_rows_come_back(&[picture.clone()]);

    let waits = NoSync::OnTheWay;
    let names = vec![picture.clone()];
    let until = bed.now.checked_add(Span::days(9)).expect("next week");
    let kind = LockKind::Governance;
    assert_eq!(bed.deletes(Bob, &names), Err(waits.clone()));
    assert_eq!(bed.brings_back(Bob, &names), Err(waits.clone()));
    let orders = [
        (
            OrderWay::Lock,
            Order::Erase {
                names: names.clone(),
            },
        ),
        (
            OrderWay::Lock,
            Order::Lock {
                names: names.clone(),
                kind,
                until,
            },
        ),
        (
            OrderWay::Hold,
            Order::Hold {
                on: HoldOn::Objects { names },
                why: b"the lawsuit".to_vec(),
            },
        ),
    ];
    for (way, order) in orders {
        let what = format!("{order:?}");
        assert_eq!(
            bed.tells(Anna, Finger, way, order),
            Err(waits.clone()),
            "{what}"
        );
    }
    // One of two files is missing, so the whole order waits, and the other one stays.
    assert_eq!(bed.deletes(Bob, &both), Err(waits.clone()));
    assert!(bed.is_served(&letter));
    let WireRefusal::RetryAfter(says) = waits.told().0 else {
        panic!("another answer: {waits:?}");
    };
    assert_eq!(says.why, WhyWait::SetBack);

    bed.come(coming);
    assert_eq!(bed.deletes(Bob, &both), Ok(vec![Deleted::Gone; 2]));
}

/// The copy does not have a file: somebody saved it an hour before the fire. When all others are back, the storage says so.
#[test]
fn when_all_files_are_back_the_missing_one_is_gone() {
    let mut bed = Bed::new();
    let picture = bed.sends_pack(b"the picture");
    bed.changes(Anna, &[picture.clone()], &[]);
    bed.only_its_rows_come_back(&[picture.clone()]);
    let names = [picture];
    assert_eq!(bed.deletes(Bob, &names), Err(NoSync::OnTheWay));

    assert_eq!(bed.all_are_back(RESTORE - 1), Err(NoSync::NoSuchRestore));
    assert_eq!(bed.deletes(Bob, &names), Err(NoSync::OnTheWay));
    for _ in 0..2 {
        assert_eq!(bed.all_are_back(RESTORE), Ok(SyncReply::FilesBack));
        assert_eq!(bed.deletes(Bob, &names), Ok(vec![Deleted::NotThere]));
    }
    assert_eq!(bed.brings_back(Bob, &names), Ok(vec![Returned::NotThere]));
}

/// Bob's laptop has written a photo after the copy was made. The storage has never heard of it, so it has to ask for it: the photo comes from the
/// laptop and never out of the copy.
#[test]
fn a_head_waits_for_files_of_the_copy_and_asks_for_newer_ones() {
    let mut bed = Bed::new();
    let old = bed.sends_pack(b"a photo of May");
    bed.changes(Anna, &[old.clone()], &[]);
    let coming = bed.only_its_rows_come_back(&[old.clone()]);

    let (entry, object) = bed.writes_entry(2);
    let new = {
        let bytes = b"a photo of June";
        let new = bed.sends_pack(bytes);
        let was = bed.object(&new).expect("it was sent");
        bed.commits(&[Change::ChangeObject(ObjectChange {
            at: bed.at(&new.name),
            was,
            to: ObjectMove::Purge,
        })]);
        new
    };
    let set = |bed: &Bed, needs: &[Named]| {
        let mut needs = needs.to_vec();
        needs.push(object.clone());
        bed.head_set(Bob, bed.expected(), &entry, &needs, &[])
    };
    let needs_old = set(&bed, &[old]);
    assert_eq!(bed.sets_head(needs_old.clone()), Err(NoSync::OnTheWay));
    let needs_new = set(&bed, &[new.clone()]);
    let missing = NoSync::MissingObjects(vec![new.name]);
    assert_eq!(bed.sets_head(needs_new), Err(missing));

    bed.come(coming);
    bed.sets_head(needs_old).expect("all of them are there");
}

/// A letter was deleted in spring, and a court wants it kept. Its time is over on the day of the restore, and it is still in the copy. RED when
/// the regular work writes "its bytes are gone" because the store does not have it yet: the letter comes back an hour later, and nobody finds the
/// hold any more.
#[test]
fn a_deleted_file_under_a_hold_outlives_the_restore() {
    let mut bed = Bed::new();
    let letter = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[letter.clone()], &[]);
    bed.changes(Anna, &[], &[letter.clone()]);
    let names = vec![letter.clone()];
    assert_eq!(bed.deletes(Bob, &names), Ok(vec![Deleted::Gone]));
    let hold = Order::Hold {
        on: HoldOn::Objects {
            names: names.clone(),
        },
        why: b"the lawsuit".to_vec(),
    };
    let held = bed.tells(Erik, Device, OrderWay::Hold, hold);
    assert_eq!(held, Ok(vec![Ordered::Now]));

    let coming = bed.only_its_rows_come_back(&names);
    bed.later(Span::days(40));
    let swept = bed.works();
    assert_eq!((swept.objects, swept.later), (0, 1));
    let row = bed.row_of(&letter);
    assert_eq!(row.holds, 1);
    assert!(matches!(row.gone, Gone::Hidden { .. }), "{row:?}");

    bed.come(coming);
    assert_eq!(bed.all_are_back(RESTORE), Ok(SyncReply::FilesBack));
    bed.later(Span::days(2));
    assert_eq!(bed.works().objects, 0);
    assert!(bed.has_bytes(&letter), "the court wanted it");
    assert_eq!(bed.brings_back(Bob, &names), Ok(vec![Returned::There]));
}

/// An order to erase waits its 48 hours, and in between the servers burn down. RED when the order ends because the store does not have the file
/// yet: the file would come back, and stay.
#[test]
fn an_order_to_erase_waits_for_the_file() {
    let mut bed = Bed::new();
    let letter = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[letter.clone()], &[]);
    let names = vec![letter.clone()];
    let erase = Order::Erase {
        names: names.clone(),
    };
    bed.tells(Anna, Finger, OrderWay::Lock, erase)
        .expect("she may");

    let coming = bed.only_its_rows_come_back(&names);
    bed.later(Span::days(3));
    let swept = bed.works();
    assert_eq!((swept.orders, swept.later), (0, 1));

    bed.come(coming);
    assert!(!bed.is_served(&letter), "somebody ordered to erase it");
    assert_eq!(bed.all_are_back(RESTORE), Ok(SyncReply::FilesBack));
    bed.later(Span::days(2));
    assert_eq!(bed.works().orders, 1);
    assert!(!bed.has_bytes(&letter));
    assert_eq!(bed.brings_back(Bob, &names), Ok(vec![Returned::Erased]));
}
