//! Where the restores of the storage have cut a list, and what a device takes of it after them.

use azlin_chain::{
    verify_record, ChainId, LogEnd, RestoreNotice, RestoreRecord, RestoreRow, RestoreRows,
    RestoreSig, RestoreSigVerifier, RestoreSigner, StrictTrust, VerifiedRestore,
};
use azlin_guest_proof::testkit::{device, group, Company};
use azlin_known::Read;
use azlin_regbase::Fits;
use azlin_seams::{AccountId, Hash48, SpaceId, Stamp, VerifyError};
use azlin_teamlog::{DecodedEntry, Op, Signer, TrustedKeys};
use azlin_wire::verbs::TeamRow;

use super::*;
use crate::signed_in::TeamLog;

const PLANS: SpaceId = SpaceId::from_bytes([3; 16]);

/// Who has signed a record is not asked here: tests/heads.rs does that.
struct AllSigned;

impl RestoreSigVerifier for AllSigned {
    fn verify_signature(&self, _: &RestoreRecord, _: &RestoreSig) -> Result<(), VerifyError> {
        Ok(())
    }
}

fn log() -> ChainId {
    ChainId::team_log(AccountId::from_bytes([1; 16]))
}

fn seq(n: u64) -> ChainSeq {
    ChainSeq::new(n)
}

/// Entry `n` of the log as it was written first.
fn entry(n: u64) -> Head {
    Head {
        chain: log(),
        seq: seq(n),
        hash: Hash48::from_bytes([n as u8; 48]),
    }
}

/// The restore `number`, from a copy that was made after the restore `before` and ends with entry `end` of the log.
fn back_to(number: u64, before: u64, end: u64) -> VerifiedRestore {
    let head = entry(end);
    let before = RestoreEpoch::new(before);
    signed(number, &rows_of([RestoreRow::Chain { head, before }]))
}

pub(in crate::signed_in) fn rows_of(rows: impl IntoIterator<Item = RestoreRow>) -> RestoreRows {
    RestoreRows::new(rows).unwrap()
}

pub(in crate::signed_in) fn signed(number: u64, rows: &RestoreRows) -> VerifiedRestore {
    let at = Stamp::from_secs(1_800_000_000);
    let mut record = rows.record(RestoreEpoch::new(number), at).unwrap();
    record.signatures = vec![RestoreSig {
        by: RestoreSigner::MapKey,
        key: Hash48::from_bytes([7; 48]),
        sig: vec![1],
    }];
    let rows = rows.show(|_| true).unwrap();
    verify_record(
        &RestoreNotice { record, rows },
        &StrictTrust::new(&AllSigned),
    )
    .unwrap()
}

pub(in crate::signed_in) fn read(
    records: impl IntoIterator<Item = VerifiedRestore>,
) -> Arc<Restores> {
    let mut restores = Restores::new();
    for record in records {
        restores.add(record).unwrap();
    }
    Arc::new(restores)
}

/// Which restore each of the entries `0..entries` has to name.
fn numbers(history: &History, entries: u64) -> Vec<u64> {
    let named = |at| history.number_at(seq(at)).get();
    (0..entries).map(named).collect()
}

fn shown(restores: u64) -> Place {
    Place {
        seq: seq(4),
        hash: Hash48::from_bytes([4; 48]),
        restores: RestoreEpoch::new(restores),
    }
}

/// The storage was set back twice, and the second copy was made after the first restore.
#[test]
fn an_entry_names_the_last_restore_that_has_cut_the_list_before_it() {
    let restores = read([back_to(100, 0, 2), back_to(200, 100, 4)]);
    let history = History::by(log(), restores).unwrap();
    assert_eq!(numbers(&history, 7), [0, 0, 0, 100, 100, 200, 200]);
    assert_eq!(history.newest(), RestoreEpoch::new(200));

    // The entries of one answer are taken in parts, so that each part names one restore.
    let part = |read: Option<u64>, from: u64| {
        history.up_to_the_next_cut(read.map(seq), (from..7).map(seq))
    };
    assert_eq!(part(None, 0), 3);
    assert_eq!(part(Some(2), 3), 2);
    assert_eq!(part(Some(4), 5), 2);
}

/// The first restore took a copy with a fault. Somebody finds an older one that is whole, and it ends later. What was written
/// between the two restores is gone, and no entry of the list names the first one.
#[test]
fn a_restore_that_the_newest_copy_does_not_know_has_cut_nothing() {
    let restores = read([back_to(200, 0, 5)]);
    let history = History::by(log(), restores).unwrap();
    assert_eq!(numbers(&history, 8), [0, 0, 0, 0, 0, 0, 200, 200]);

    // Another device has followed the first restore. For it the record of that one is needed, too.
    let known = Some(RestoreEpoch::new(100));
    let first = Some(RestoreEpoch::new(100));
    assert_eq!(missing(history.restores(), &log(), known), first);
    let both = read([back_to(100, 0, 2), back_to(200, 0, 5)]);
    assert_eq!(missing(&both, &log(), known), None);
    let history = History::by(log(), both).unwrap();
    assert_eq!(
        history.kept_since(RestoreEpoch::new(100)),
        Kept::UpTo(seq(2))
    );
    assert_eq!(history.kept_since(RestoreEpoch::ZERO), Kept::UpTo(seq(5)));
}

/// The copy was made after a restore of which this device has no record. Without it nobody can say which entries name it.
#[test]
fn an_earlier_restore_that_the_copy_knows_is_asked_for() {
    let second = read([back_to(200, 100, 4)]);
    let first = RestoreEpoch::new(100);
    assert_eq!(History::by(log(), Arc::clone(&second)).unwrap_err(), first);
    assert_eq!(missing(&second, &log(), None), Some(first));
}

/// Bob opens his account in April, and the storage was set back in March. Nothing of his log was in the copy.
#[test]
fn a_list_that_is_younger_than_the_copy_names_the_restore_from_its_first_entry() {
    let head = Head {
        chain: ChainId::space(PLANS),
        ..entry(9)
    };
    let before = RestoreEpoch::ZERO;
    let of_another_list = rows_of([RestoreRow::Chain { head, before }]);
    let history = History::by(log(), read([signed(100, &of_another_list)])).unwrap();
    assert_eq!(numbers(&history, 2), [100, 100]);

    // Whoever has seen an entry of the log from before March is not told in this way that all of it is gone.
    assert_eq!(history.kept_since(before), Kept::NotKnown);
}

/// The files of one space were set back to a copy. That changes no signed list.
#[test]
fn a_restore_of_the_files_of_one_space_cuts_no_list() {
    let rows = RestoreRows::of_space(PLANS, LogEnd::Empty, RestoreEpoch::ZERO).unwrap();
    let history = History::by(ChainId::space(PLANS), read([signed(100, &rows)])).unwrap();
    assert_eq!(numbers(&history, 2), [0, 0]);
    assert_eq!(history.newest(), RestoreEpoch::ZERO);
}

/// The operator has signed with which entry the list ended in the copy. A server shows another one there.
#[test]
fn another_entry_at_the_cut_is_an_alarm() {
    let history = History::by(log(), read([back_to(100, 0, 2)])).unwrap();
    assert_eq!(history.is_cut_at(&entry(2)), Ok(()));
    assert_eq!(history.is_cut_at(&entry(1)), Ok(()));
    let other = Head {
        hash: Hash48::from_bytes([0xee; 48]),
        ..entry(2)
    };
    let refused = history.is_cut_at(&other).unwrap_err();
    assert_eq!(refused, BadList::TwoHistories { at: seq(2) });
    assert!(refused.is_alarm());
}

/// A head after a restore that this device does not know: the record is read first. A head from before one that it knows: the
/// server has not come as far, or it shows on purpose what was taken away.
#[test]
fn a_head_of_another_restore_is_not_judged_with_these_entries() {
    let history = History::by(log(), read([back_to(100, 0, 6)])).unwrap();
    assert_eq!(history.knows_restore_of(&shown(100)), Ok(()));
    let restores = RestoreEpoch::new(200);
    assert_eq!(
        history.knows_restore_of(&shown(200)),
        Err(BadList::SetBack { restores })
    );
    let ends_before = history.knows_restore_of(&shown(0)).unwrap_err();
    assert!(
        matches!(ends_before, BadList::EndsBefore { .. }),
        "{ends_before}"
    );
}

/// The person who opened the company, and her first device.
const ANNA: u8 = 1;
/// The restore that brings the storage back from the copy of Thursday.
const THURSDAY: u64 = 1_767_052_800;

/// The log of a company. On Thursday, when the copy was made, it had one group. On Friday Anna made a second one, and that
/// entry burned with the servers.
struct Burned {
    in_the_copy: Company,
    on_friday: Company,
}

impl Burned {
    fn new() -> Burned {
        let mut in_the_copy = Company::new(1);
        in_the_copy.makes_group(1, None);
        let mut on_friday = in_the_copy.clone();
        on_friday.makes_group(2, None);
        Burned {
            in_the_copy,
            on_friday,
        }
    }

    /// The word of the operator: the log ends as in the copy.
    fn announced(&self) -> Arc<Restores> {
        let place = self.in_the_copy.place();
        let head = Head {
            chain: ChainId::team_log(self.in_the_copy.account()),
            seq: place.seq,
            hash: place.hash,
        };
        let before = RestoreEpoch::ZERO;
        read([signed(
            THURSDAY,
            &rows_of([RestoreRow::Chain { head, before }]),
        )])
    }

    /// What Anna does first after the restore: she makes a third group. The entry names this restore.
    fn first_after(&self, number: u64) -> TeamRow {
        let last = self.in_the_copy.place();
        let entry = DecodedEntry {
            account: self.in_the_copy.account(),
            seq: last.seq.next().unwrap(),
            prev: last.hash,
            at: self.on_friday.now(),
            epoch: RestoreEpoch::new(number),
            signer: Signer::Device(device(ANNA)),
            op: Op::GroupCreate {
                group: group(3),
                parent: None,
            },
            names: None,
        };
        TeamRow {
            seq: entry.seq,
            time: entry.at,
            entry: self.in_the_copy.signed(&entry, &device(ANNA), &[]),
        }
    }

    /// Anna's laptop, which has read the log on Friday.
    fn laptop(&self) -> TeamLog {
        let mut log = TeamLog::new(self.on_friday.account(), TrustedKeys::none());
        log.take(&rows(&self.on_friday), self.on_friday.now())
            .unwrap();
        log
    }
}

fn rows(company: &Company) -> Vec<TeamRow> {
    let row = |(sent, entry): (&_, &azlin_teamlog::RawEntry)| TeamRow {
        seq: entry.seq,
        time: entry.at,
        entry: azlin_wire::verbs::TeamEntry::clone(sent),
    };
    company.log().map(row).collect()
}

/// RED when the laptop keeps the entry of Friday, which nobody else has any more, or when it refuses what comes after the
/// restore.
#[test]
fn a_log_is_read_anew_by_the_record_and_goes_on_behind_the_cut() {
    let burned = Burned::new();
    let laptop = burned.laptop();
    let of_friday = laptop.place().unwrap();
    let mut log = laptop.by(burned.announced()).unwrap();
    assert!(log.place().is_none());

    let mut now = rows(&burned.in_the_copy);
    now.push(burned.first_after(THURSDAY));
    log.take(&now, burned.on_friday.now()).unwrap();
    let last = log.place().unwrap();
    assert_eq!(last.seq, of_friday.seq);
    assert_ne!(last.hash, of_friday.hash);
    assert_eq!(last.restores, RestoreEpoch::new(THURSDAY));
    let team = log.at(burned.on_friday.now());
    assert!(team.groups().contains(&group(3)));
    assert!(!team.groups().contains(&group(2)));

    // The laptop remembers the place of Friday, and by the record that is no alarm.
    assert_eq!(of_friday.fits(&log), Fits::LostWithRestore);
    assert_eq!(log.check_end(&last, Some(&of_friday)), Ok(()));
    let cut = burned.in_the_copy.place().seq;
    assert_eq!(log.last_common(&of_friday), Read::Known(cut));
}

/// Entries that came one by one, and the cut lies between two answers.
#[test]
fn it_is_the_same_when_each_entry_comes_alone() {
    let burned = Burned::new();
    let mut log = burned.laptop().by(burned.announced()).unwrap();
    let mut now = rows(&burned.in_the_copy);
    now.push(burned.first_after(THURSDAY));
    for row in &now {
        log.take(std::slice::from_ref(row), burned.on_friday.now())
            .unwrap();
    }
    assert_eq!(log.place().unwrap().restores, RestoreEpoch::new(THURSDAY));
    // Whoever begins with the entries that lie here comes to the same team.
    let team = log.at(burned.on_friday.now());
    assert!(team.groups().contains(&group(3)));
}

/// The hostile acts. A server shows the entry of Friday again, after the operator has said that it is gone: it could bring a
/// phone back that was let in on Friday, or hide what came later. And somebody signs an entry with a restore that nobody has
/// announced. RED when one of them counts.
#[test]
fn an_entry_that_burned_and_one_of_a_restore_that_never_was_count_for_nothing() {
    let burned = Burned::new();
    let now = burned.on_friday.now();
    let refused = |log: &mut TeamLog, rows: &[TeamRow]| {
        let before = log.place();
        let refused = log.take(rows, now).unwrap_err();
        assert!(refused.is_alarm(), "{refused}");
        assert_eq!(log.place(), before);
        refused
    };
    let at = burned.first_after(THURSDAY).seq;

    let mut log = burned.laptop().by(burned.announced()).unwrap();
    let again = refused(&mut log, &rows(&burned.on_friday));
    assert!(
        matches!(again, BadList::Entry { at: seq, .. } if seq == at),
        "{again}"
    );

    let mut never = rows(&burned.in_the_copy);
    never.push(burned.first_after(THURSDAY + 1));
    let made_up = refused(&mut log, &never);
    assert!(
        matches!(made_up, BadList::Entry { at: seq, .. } if seq == at),
        "{made_up}"
    );

    // And without any record nothing that names a restore counts.
    let mut knows_nothing = TeamLog::new(burned.on_friday.account(), TrustedKeys::none());
    never.pop();
    never.push(burned.first_after(THURSDAY));
    refused(&mut knows_nothing, &never);
}

/// The hostile act. The order that took somebody out is the last one in the copy. A server leaves it out, and signs a head that
/// ends before it and names the restore. RED when a laptop that has read the log on Friday takes that, or one that is new.
#[test]
fn a_log_that_ends_before_the_cut_leaves_something_out() {
    let burned = Burned::new();
    let mut fewer = rows(&burned.in_the_copy);
    fewer.pop();
    let laptop = burned.laptop();
    let mut log = laptop.by(burned.announced()).unwrap();
    log.take(&fewer, burned.on_friday.now()).unwrap();
    let last = log.place().unwrap();
    for seen in [laptop.place(), None] {
        let refused = log.check_end(&last, seen.as_ref()).unwrap_err();
        let known = Place {
            restores: RestoreEpoch::new(THURSDAY),
            ..burned.in_the_copy.place()
        };
        let shown = Some(last.seq);
        assert_eq!(refused, BadList::EndsBefore { known, shown });
        assert!(refused.is_alarm());
    }

    // With the last entry of the copy it is all that is left.
    log.take(
        &rows(&burned.in_the_copy)[fewer.len()..],
        burned.on_friday.now(),
    )
    .unwrap();
    let last = log.place().unwrap();
    assert_eq!(log.check_end(&last, laptop.place().as_ref()), Ok(()));
}
