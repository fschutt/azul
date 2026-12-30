//! Locks, erasing and holds, and the 48 hours in which somebody can stop an order.

use azlin_contract::ReadOnlyWhy;
use azlin_erasure::{Erased, Erasing, Kept, Stage};
use azlin_regbase::{DayStart, LeaderTime, Named, RecordPlace};
use azlin_seams::Span;
use azlin_sync_node::{BeforeRecord, HoldOn, LockKind, Order, WhichLog};
use azlin_teamlog::EntitlementVersion;
use azlin_wire::values::Setting;
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{Deleted, Held, HeldThing, LockNow, Ordered, Returned};

use super::bed::{in_order, Bed, Who, With};
use super::read;
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::after;
use super::OrderWay;
use crate::check::AccountSays;
use crate::erase_rows::EraseRow;
use crate::rows::{AccountRow, Holds};
use crate::store::Change;
use Who::{Anna, Bob, Carol, Erik, Robot};
use With::{Device, Finger};

const HOURS_48: Span = Span::hours(48);
const HOUR: Span = Span::hours(1);

fn days(days: u32) -> Span {
    Span::days(days)
}

fn less(time: Span, by: Span) -> Span {
    time.checked_sub(by).expect("a longer time than that")
}

fn not_his<T>(why: NotHis) -> Result<T, NoSync> {
    Err(NoSync::NotHis(why))
}

/// A space with a letter in it that the files do not need any more, so only a lock or a hold keeps it.
fn with_a_letter() -> (Bed, Named) {
    let mut bed = Bed::new();
    let letter = bed.sends_pack(b"a letter");
    bed.changes(Anna, &[letter.clone()], &[]);
    bed.changes(Anna, &[], &[letter.clone()]);
    (bed, letter)
}

impl Bed {
    /// The place of the newest order, as another order names it.
    fn newest_order(&self) -> RecordPlace {
        match self.end_of(WhichLog::Orders) {
            BeforeRecord::At { place } => place,
            BeforeRecord::First => panic!("nobody has ordered anything"),
        }
    }

    fn in_48_hours(&self) -> LeaderTime {
        after(self.now, HOURS_48)
    }

    fn erases(&mut self, who: Who, with: With, names: &[Named]) -> Result<Vec<Ordered>, NoSync> {
        let names = in_order(names);
        self.tells(who, with, OrderWay::Lock, Order::Erase { names })
    }

    fn locks(
        &mut self,
        who: Who,
        with: With,
        name: &Named,
        kind: LockKind,
        until: LeaderTime,
    ) -> Result<Ordered, NoSync> {
        let names = vec![name.clone()];
        let order = Order::Lock { names, kind, until };
        let outcomes = self.tells(who, with, OrderWay::Lock, order)?;
        Ok(*outcomes.first().expect("one name"))
    }

    fn holds(&mut self, who: Who, on: HoldOn) -> Result<Vec<Ordered>, NoSync> {
        let why = b"the lawsuit of Mueller".to_vec();
        self.tells(who, Device, OrderWay::Hold, Order::Hold { on, why })
    }

    fn ends_hold(
        &mut self,
        who: Who,
        with: With,
        hold: RecordPlace,
    ) -> Result<Vec<Ordered>, NoSync> {
        self.tells(who, with, OrderWay::Hold, Order::HoldEnd { hold })
    }

    fn stops(&mut self, who: Who, order: RecordPlace) -> Result<Vec<Ordered>, NoSync> {
        self.tells(who, Device, OrderWay::Lock, Order::Stop { order })
    }

    fn one_deleted(&mut self, name: &Named) -> Deleted {
        let outcomes = self.deletes(Bob, &[name.clone()]).expect("he may");
        *outcomes.first().expect("one name")
    }

    /// What everybody who reads here hears about the locks.
    fn locked(&self, of: &HeldThing) -> LockNow {
        let account = &self.account.account;
        let now = read::lock_now(&self.reg, account, &self.space.space, of, self.now);
        now.expect("rows that fit").expect("a space")
    }
}

const fn locked_until(time: LeaderTime) -> Deleted {
    Deleted::Locked {
        held: Held::Until { time },
    }
}

const HELD: Deleted = Deleted::Locked {
    held: Held::LegalHold,
};

// ---- erase ----

/// A court orders that a picture goes. The files still show it, and nobody can open it from the first second on.
#[test]
fn an_erased_file_is_hidden_at_once_and_its_bytes_go_after_two_days() {
    let mut bed = Bed::new();
    let picture = bed.sends_pack(b"the picture");
    bed.changes(Anna, &[picture.clone()], &[]);
    let names = [picture.clone()];
    let until = bed.in_48_hours();
    assert_eq!(
        bed.erases(Anna, Finger, &names),
        Ok(vec![Ordered::Waits { until }])
    );
    assert!(!bed.is_served(&picture));
    assert_eq!(bed.brings_back(Anna, &names), Ok(vec![Returned::Erased]));

    bed.later(less(HOURS_48, Span::secs(1)));
    assert_eq!(bed.works().orders, 0, "a second too early");
    assert!(bed.has_bytes(&picture));
    bed.later(Span::secs(1));
    assert_eq!(bed.works().orders, 1);
    assert!(!bed.has_bytes(&picture));
    assert_eq!(bed.brings_back(Anna, &names), Ok(vec![Returned::Erased]));
}

/// Somebody has the laptop of Anna and her passkey, and erases everything. Erik gets a message and stops it.
#[test]
fn an_order_to_erase_can_be_stopped_for_two_days() {
    let mut bed = Bed::new();
    let all = [bed.sends_pack(b"the letters"), bed.sends_pack(b"the plans")];
    bed.changes(Anna, &all, &[]);
    bed.erases(Anna, Finger, &all).expect("she may");
    let order = bed.newest_order();
    bed.later(less(HOURS_48, HOUR));

    assert_eq!(bed.stops(Bob, order), not_his(NotHis::Role));
    assert_eq!(bed.stops(Robot, order), not_his(NotHis::Role));
    let another = RecordPlace {
        running: azlin_seams::Hash48::from_bytes([1; 48]),
        ..order
    };
    assert_eq!(bed.stops(Erik, another), Ok(vec![Ordered::NotThere]));
    assert!(!bed.is_served(&all[0]), "an order that nobody named ended");

    assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::Now]));
    for pack in &all {
        assert!(bed.is_served(pack));
    }
    bed.later(days(100));
    assert_eq!(bed.works().orders, 0);
    for pack in &all {
        assert!(bed.is_served(pack), "a stopped order counted after all");
    }
    assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::NotThere]));
}

#[test]
fn an_order_that_counts_already_is_not_stopped_any_more() {
    let (mut bed, letter) = with_a_letter();
    bed.erases(Anna, Finger, &[letter.clone()])
        .expect("she may");
    let order = bed.newest_order();
    bed.later(HOURS_48);
    bed.works();
    assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::NotThere]));
    assert!(!bed.has_bytes(&letter));
}

/// The letter was deleted on Monday and could come back for a month. On Friday somebody orders to erase it, and the order is stopped.
#[test]
fn a_deleted_file_is_deleted_as_before_when_nobody_erases_it_after_all() {
    let (mut bed, letter) = with_a_letter();
    let monday = bed.now;
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
    bed.later(days(4));
    bed.erases(Anna, Finger, &[letter.clone()])
        .expect("she may");
    let order = bed.newest_order();
    bed.stops(Anna, order).expect("she may");
    assert!(
        !bed.is_served(&letter),
        "it is there again, and was deleted"
    );

    bed.now = after(monday, days(30));
    bed.now = bed.now.checked_sub(HOUR).expect("a time after 1970");
    bed.works();
    assert!(bed.has_bytes(&letter), "it went before its time");
    let back = bed.brings_back(Bob, &[letter.clone()]);
    assert_eq!(back, Ok(vec![Returned::There]));
}

#[test]
fn only_a_manager_who_is_there_erases() {
    let (mut bed, letter) = with_a_letter();
    let names = [letter.clone()];
    let no_person = not_his(NotHis::NoPerson);
    assert_eq!(bed.erases(Anna, Device, &names), no_person);
    // An admin of the account keeps things. He does not take the files of a space away that he is not in.
    for who in [Bob, Carol, Erik, Robot] {
        let refused = not_his(NotHis::Role);
        assert_eq!(bed.erases(who, Finger, &names), refused, "{who:?}");
    }
    assert!(bed.is_served(&letter));
}

/// Somebody took the account back with a printed code. Until the others have looked at it, no file goes for good.
#[test]
fn an_account_that_was_just_taken_back_erases_no_file() {
    let (mut bed, letter) = with_a_letter();
    let holds = Holds::empty().with(ReadOnlyWhy::LockdownPending);
    let account = AccountRow {
        holds: holds.expect("a reason that a row can have"),
        ..bed.account.clone()
    };
    bed.has_account(account);
    let says = AccountSays::ReadOnly(ReadOnlyWhy::LockdownPending);
    assert_eq!(
        bed.erases(Anna, Finger, &[letter.clone()]),
        Err(NoSync::Account(says))
    );
    assert!(bed.is_served(&letter));
}

// ---- locks ----

#[test]
fn a_locked_file_is_not_deleted_before_its_time() {
    let (mut bed, letter) = with_a_letter();
    let end = after(bed.now, days(365));
    let lock = |bed: &mut Bed, who| bed.locks(who, Device, &letter, LockKind::Governance, end);
    assert_eq!(lock(&mut bed, Bob), not_his(NotHis::Role));
    assert_eq!(lock(&mut bed, Anna), Ok(Ordered::Now));
    assert_eq!(bed.one_deleted(&letter), locked_until(end));
    let of = HeldThing::Object {
        name: letter.name.clone(),
    };
    assert_eq!(bed.locked(&of).until, Setting::Is(end));

    bed.later(less(days(365), Span::secs(1)));
    assert_eq!(bed.one_deleted(&letter), locked_until(end));
    bed.later(Span::secs(1));
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
}

/// A program with the grant of a manager was stolen, and wants the lock away to delete the files.
#[test]
fn a_shorter_lock_needs_a_manager_who_is_there_and_two_days() {
    let (mut bed, letter) = with_a_letter();
    let kind = LockKind::Governance;
    let (long, short) = (after(bed.now, days(365)), after(bed.now, days(1)));
    bed.locks(Anna, Device, &letter, kind, long)
        .expect("she may");
    let stolen = bed.locks(Robot, Device, &letter, kind, short);
    assert_eq!(stolen, not_his(NotHis::Role));
    let stolen = bed.locks(Anna, Device, &letter, kind, short);
    assert_eq!(stolen, not_his(NotHis::NoPerson));

    let until = bed.in_48_hours();
    let waits = Ok(Ordered::Waits { until });
    assert_eq!(bed.locks(Anna, Finger, &letter, kind, short), waits);
    bed.later(less(HOURS_48, Span::secs(1)));
    bed.works();
    assert_eq!(bed.one_deleted(&letter), locked_until(long));
    bed.later(Span::secs(1));
    bed.works();
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
}

/// Anna takes the lock away. Before the two days are over she locks the file again, for longer: the first order does not count any more.
#[test]
fn a_newer_longer_lock_takes_a_waiting_shorter_one_back() {
    let (mut bed, letter) = with_a_letter();
    let kind = LockKind::Governance;
    let now = bed.now;
    let (year, years) = (after(now, days(365)), after(now, days(700)));
    bed.locks(Anna, Device, &letter, kind, year)
        .expect("she may");
    bed.locks(Anna, Finger, &letter, kind, now)
        .expect("a person was there");
    bed.later(HOUR);
    let longer = bed.locks(Anna, Device, &letter, kind, years);
    assert_eq!(longer, Ok(Ordered::Now));
    bed.later(HOURS_48);
    bed.works();
    assert_eq!(bed.one_deleted(&letter), locked_until(years));
}

/// Nobody can take it back, so a thief must not be able to order it in a minute.
#[test]
fn a_lock_that_nobody_can_shorten_waits_and_then_counts_for_everybody() {
    let (mut bed, letter) = with_a_letter();
    let kind = LockKind::Compliance;
    let start = bed.now;
    let end = after(start, days(1_000));
    let no_person = bed.locks(Anna, Device, &letter, kind, end);
    assert_eq!(no_person, not_his(NotHis::NoPerson));
    let until = bed.in_48_hours();
    let waits = Ok(Ordered::Waits { until });
    assert_eq!(bed.locks(Anna, Finger, &letter, kind, end), waits);
    bed.later(HOURS_48);
    bed.works();

    let held = Held::Until { time: end };
    assert_eq!(bed.one_deleted(&letter), Deleted::Locked { held });
    let erased = bed.erases(Anna, Finger, &[letter.clone()]);
    assert_eq!(erased, Ok(vec![Ordered::Locked { held }]));
    let shorter = after(start, days(999));
    let shorter = bed.locks(Anna, Finger, &letter, kind, shorter);
    assert_eq!(shorter, Ok(Ordered::Locked { held }));
    assert!(bed.is_served(&letter));
}

#[test]
fn a_lock_that_nobody_can_shorten_is_stopped_in_time() {
    let (mut bed, letter) = with_a_letter();
    let end = after(bed.now, days(3_000));
    bed.locks(Anna, Finger, &letter, LockKind::Compliance, end)
        .expect("a person was there");
    let order = bed.newest_order();
    bed.later(HOUR);
    assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::Now]));
    bed.later(HOURS_48);
    bed.works();
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
}

/// A date with a typing error: 2126 in the place of 2026. Nobody could take it back for a hundred years.
#[test]
fn no_lock_goes_on_for_a_hundred_years() {
    let (mut bed, letter) = with_a_letter();
    let bad = Err(NoSync::Record(BadRecord::LockTime));
    let ten_years = after(bed.now, days(3_650));
    let too_long = after(ten_years, Span::secs(1));
    for kind in [LockKind::Governance, LockKind::Compliance] {
        let refused = bed.locks(Anna, Finger, &letter, kind, too_long);
        assert_eq!(refused, bad, "{kind:?}");
    }
    let over = bed.now;
    let refused = bed.locks(Anna, Finger, &letter, LockKind::Compliance, over);
    assert_eq!(refused, bad);
    let kind = LockKind::Governance;
    let longest = bed.locks(Anna, Finger, &letter, kind, ten_years);
    assert_eq!(longest, Ok(Ordered::Now));
}

/// A manager can take this lock away, with a passkey and after two days. For an order to erase he and a person are there anyway.
#[test]
fn a_lock_that_a_manager_can_shorten_does_not_stop_an_order_to_erase() {
    let (mut bed, letter) = with_a_letter();
    let end = after(bed.now, days(365));
    bed.locks(Anna, Device, &letter, LockKind::Governance, end)
        .expect("she may");
    let until = bed.in_48_hours();
    let erased = bed.erases(Anna, Finger, &[letter.clone()]);
    assert_eq!(erased, Ok(vec![Ordered::Waits { until }]));
    bed.later(HOURS_48);
    bed.works();
    assert!(!bed.has_bytes(&letter));
}

#[test]
fn an_order_locks_only_the_bytes_that_it_names() {
    let (mut bed, letter) = with_a_letter();
    let other = Named {
        hash: azlin_content::pack::pack_name(b"another letter"),
        ..letter.clone()
    };
    let end = after(bed.now, days(10));
    let hash = letter.hash;
    let changed = bed.locks(Anna, Device, &other, LockKind::Governance, end);
    assert_eq!(changed, Ok(Ordered::Changed { hash }));
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
}

// ---- holds ----

/// The lawyers write a letter: from now on nothing of this may go. Erik is not in the space, and he must be able to keep it.
#[test]
fn what_is_under_a_hold_stays_until_the_hold_ends() {
    let (mut bed, letter) = with_a_letter();
    let plans = bed.sends_pack(b"the plans");
    bed.changes(Anna, &[plans.clone()], &[]);
    bed.changes(Anna, &[], &[plans.clone()]);
    // this one was deleted before, and its time is over while the hold lasts
    assert_eq!(bed.one_deleted(&plans), Deleted::Gone);

    assert_eq!(bed.holds(Bob, HoldOn::Space), not_his(NotHis::Role));
    assert_eq!(bed.holds(Erik, HoldOn::Space), Ok(vec![Ordered::Now]));
    let hold = bed.newest_order();
    assert_eq!(bed.one_deleted(&letter), HELD);
    let held = Held::LegalHold;
    let erased = bed.erases(Anna, Finger, &[letter.clone()]);
    assert_eq!(erased, Ok(vec![Ordered::Locked { held }]));
    bed.later(days(400));
    bed.works();
    assert!(bed.has_bytes(&plans), "its time was over, and the hold not");

    // A program cannot say that the lawsuit is over, and neither can the laptop of Erik alone.
    let robot = bed.ends_hold(Robot, Device, hold);
    assert_eq!(robot, not_his(NotHis::Role));
    let alone = bed.ends_hold(Erik, Device, hold);
    assert_eq!(alone, not_his(NotHis::NoPerson));
    let until = bed.in_48_hours();
    let waits = Ok(vec![Ordered::Waits { until }]);
    assert_eq!(bed.ends_hold(Erik, Finger, hold), waits);
    assert_eq!(bed.one_deleted(&letter), HELD, "the end still waits");

    bed.later(HOURS_48);
    bed.works();
    assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
    bed.later(days(1));
    bed.works();
    assert!(!bed.has_bytes(&plans), "it is kept without a reason");
}

#[test]
fn the_end_of_a_hold_can_be_stopped() {
    let (mut bed, letter) = with_a_letter();
    let names = vec![letter.clone()];
    bed.holds(Erik, HoldOn::Objects { names })
        .expect("an admin may");
    let hold = bed.newest_order();
    bed.ends_hold(Erik, Finger, hold)
        .expect("a person was there");
    let end = bed.newest_order();
    // The same end once more waits as long as the first one, and is no order of its own.
    let until = bed.in_48_hours();
    bed.later(HOUR);
    let again = bed.ends_hold(Erik, Finger, hold);
    assert_eq!(again, Ok(vec![Ordered::Waits { until }]));
    assert_eq!(bed.newest_order(), end);

    assert_eq!(bed.stops(Anna, end), Ok(vec![Ordered::Now]));
    bed.later(days(10));
    bed.works();
    assert_eq!(bed.one_deleted(&letter), HELD);
    // and it can be ended later
    let until = bed.in_48_hours();
    let later = bed.ends_hold(Erik, Finger, hold);
    assert_eq!(later, Ok(vec![Ordered::Waits { until }]));
}

/// Anna wants to be forgotten. The space with the lawsuit stays, and its hold can still end. A new one would keep her files for ever.
#[test]
fn an_account_that_is_being_erased_ends_its_holds_and_takes_no_new_one() {
    let (mut bed, letter) = with_a_letter();
    bed.holds(Erik, HoldOn::Space).expect("an admin may");
    let hold = bed.newest_order();
    let (account, space) = (bed.account.account, bed.space.space);
    let line = Erased {
        account,
        paper: EntitlementVersion(3),
        day: DayStart::of(bed.now),
    };
    let erasing = Erasing {
        account,
        stage: Stage::NextSpace { after: None },
    };
    let kept = Kept::by_hold(space, bed.now);
    bed.commits(&[
        Change::PutEraseRow(EraseRow::Line(line)),
        Change::PutEraseRow(EraseRow::Under(erasing)),
        Change::PutEraseRow(EraseRow::Kept(account, kept)),
    ]);

    let closing = NoSync::Account(AccountSays::ReadOnly(ReadOnlyWhy::Closing));
    let names = vec![letter.clone()];
    for on in [HoldOn::Space, HoldOn::Objects { names }] {
        assert_eq!(bed.holds(Erik, on), Err(closing.clone()));
    }
    let until = bed.in_48_hours();
    let ends = bed.ends_hold(Erik, Finger, hold);
    assert_eq!(ends, Ok(vec![Ordered::Waits { until }]));
    bed.later(HOURS_48);
    bed.works();
    assert_eq!(bed.locked(&HeldThing::Space).hold, Setting::Unset);
}

/// Two lawsuits about one letter. The end of the first one does not let it go.
#[test]
fn a_file_under_two_holds_waits_for_the_end_of_both() {
    let (mut bed, letter) = with_a_letter();
    let names = vec![letter.clone()];
    let mut holds = Vec::new();
    for on in [HoldOn::Objects { names }, HoldOn::Space] {
        bed.holds(Erik, on).expect("an admin may");
        holds.push(bed.newest_order());
        bed.later(HOUR);
    }
    for (hold, then) in holds.into_iter().zip([HELD, Deleted::Gone]) {
        bed.ends_hold(Erik, Finger, hold)
            .expect("a person was there");
        bed.later(HOURS_48);
        bed.works();
        assert_eq!(bed.one_deleted(&letter), then);
    }
}

/// Anna orders to erase the letter. An hour later the lawyers write. The hold wins, and the order counts when it is over.
#[test]
fn a_hold_that_comes_after_an_order_to_erase_keeps_the_bytes() {
    let (mut bed, letter) = with_a_letter();
    let names = vec![letter.clone()];
    bed.erases(Anna, Finger, &names).expect("she may");
    bed.later(HOUR);
    assert_eq!(
        bed.holds(Erik, HoldOn::Objects { names }),
        Ok(vec![Ordered::Now])
    );
    let hold = bed.newest_order();
    bed.later(days(30));
    bed.works();
    assert!(bed.has_bytes(&letter));
    assert!(!bed.is_served(&letter), "somebody reads it after all");

    bed.ends_hold(Erik, Finger, hold)
        .expect("a person was there");
    bed.later(days(3));
    bed.works();
    bed.later(days(1));
    bed.works();
    assert!(!bed.has_bytes(&letter));
}

/// Somebody from outside was let into the space to read. He finds out that a hold lies there, for example because a file cannot be deleted, and not
/// that there is a lawsuit and with whom.
#[test]
fn a_guest_sees_that_a_hold_lies_there_and_not_why() {
    let (mut bed, letter) = with_a_letter();
    let of = HeldThing::Object {
        name: letter.name.clone(),
    };
    let since = bed.now;
    bed.holds(Erik, HoldOn::Space).expect("an admin may");
    bed.later(days(3));
    bed.holds(
        Erik,
        HoldOn::Objects {
            names: vec![letter.clone()],
        },
    )
    .expect("an admin may");
    let says = LockNow {
        rule: wire::LockRule::None,
        until: Setting::Unset,
        hold: Setting::Is(since),
    };
    assert_eq!(bed.locked(&of), says);
    assert_eq!(bed.locked(&HeldThing::Space), says);
}
