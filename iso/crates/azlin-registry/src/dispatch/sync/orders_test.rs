//! Locks, erasing and holds, and the 48 hours in which somebody can stop an order.

use azlin_contract::ReadOnlyWhy;
use azlin_erasure::{Erased, Erasing, Kept, Stage};
use azlin_regbase::{Again, DayStart, LeaderTime, Named, ObjectName, RecordPlace};
use azlin_requests::{Coming, Counted, Counts, DropRow};
use azlin_seams::{ByteCount, Span};
use azlin_sync_node::{BeforeRecord, HoldOn, LockKind, Order, WhichLog};
use azlin_teamlog::EntitlementVersion;
use azlin_wire::values::Setting;
use azlin_wire::verbs as wire;
use azlin_wire::verbs::{Deleted, Held, HeldThing, LockNow, Ordered, Returned};

use super::bed::{in_order, Became, Bed, Who, With};
use super::read;
use super::refused::{BadRecord, NoSync, NotHis};
use super::step::after;
use super::OrderWay;
use crate::check::AccountSays;
use crate::dispatch::links::look::request;
use crate::dispatch::requests::{here, take, NotTaken, Upload};
use crate::dispatch::tests::support::CHECKS;
use crate::erase_rows::EraseRow;
use crate::rows::{AccountRow, AccountState, Holds};
use crate::share_rows::example::{coming, request_row, REQUEST};
use crate::share_rows::{Here, RequestNow, ShareFact, ShareRowOf};
use crate::store::{Change, RegistryRead};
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

    /// What the row of the account says about the bytes that it holds.
    fn now_held(&self) -> Option<ByteCount> {
        let row = self.reg.account(&self.account.account);
        row.expect("a registry that answers")
            .expect("an account")
            .held
    }

    fn one_deleted(&mut self, name: &Named) -> Deleted {
        let outcomes = self.deletes(Bob, &[name.clone()]).expect("he may");
        *outcomes.first().expect("one name")
    }

    /// Which orders had no effect, by their numbers in the log, and when that was found.
    fn without_effect(&self) -> Vec<(u64, LeaderTime)> {
        let read::LogRead::Records { records, .. } = self.reads(WhichLog::Orders, 1) else {
            panic!("nobody packs the orders");
        };
        let records = records.records.into_vec().into_iter();
        let ended = records.filter_map(|logged| match logged.without_effect {
            Setting::Is(time) => Some((logged.number.get(), time)),
            Setting::Unset => None,
        });
        ended.collect()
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

// ---- an account that takes no files ----

/// The account holds 400 bytes and takes no files any more. Bob deletes a letter of 100. RED when the account holds 400 after that: somebody could fill
/// the 100 again with entries and heads. RED also when it holds more again because the letter came back.
#[test]
fn whoever_deletes_holds_less_from_the_same_step_on() {
    let bytes = |count: u64| Some(ByteCount::new(count));
    let unpaid = (AccountState::ReadOnly, 1_000);
    // His new plan has room for 350. With 300 he is below it, and the account takes files again.
    let smaller_plan = (AccountState::Writable, 350);
    for ((state, quota), after) in [(unpaid, bytes(300)), (smaller_plan, None)] {
        let mut bed = Bed::new();
        let letter = bed.sends_pack(&[7; 100]);
        bed.changes(Bob, &[letter.clone()], &[]);
        bed.changes(Bob, &[], &[letter.clone()]);
        bed.has_account(AccountRow {
            state,
            quota: ByteCount::new(quota),
            held: bytes(400),
            ..bed.account.clone()
        });
        let of = bed.account.account;
        bed.reg.store_bytes(of, ByteCount::new(400));
        assert_eq!(bed.now_held(), bytes(400));

        assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
        assert_eq!(bed.now_held(), after, "{state:?}");

        bed.reg.store_bytes(of, ByteCount::new(300));
        let back = bed.brings_back(Bob, &[letter]);
        assert!(back.is_ok(), "{back:?}");
        assert_eq!(bed.now_held(), after, "{state:?}: the letter is back");
    }
}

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

/// On Friday Anna orders that all files are erased, and somebody takes her out on Sunday, one second before the order counts. Nobody has seen it, so nobody
/// stops it. RED when the bytes go, or when the owner sees no line about it.
#[test]
fn an_order_to_erase_ends_without_effect_when_its_author_is_out() {
    for became in [Became::Out, Became::AReader] {
        let (mut bed, letter) = with_a_letter();
        let plans = bed.sends_pack(b"the plans");
        bed.changes(Anna, &[plans.clone()], &[]);
        assert_eq!(bed.one_deleted(&letter), Deleted::Gone);
        let (gone, names) = (bed.row_of(&letter).gone, [letter.clone(), plans.clone()]);
        bed.erases(Anna, Finger, &names).expect("she may");
        let order = bed.newest_order();
        bed.later(less(HOURS_48, Span::secs(1)));
        assert_eq!(bed.works().without_effect, 0, "{became:?}: too early");
        assert!(bed.without_effect().is_empty());

        bed.people.became.push((Anna, became));
        bed.later(Span::secs(1));
        let swept = bed.works();
        assert_eq!((swept.orders, swept.without_effect), (0, 1), "{became:?}");
        assert!(bed.is_served(&plans), "{became:?}: nobody can read it");
        assert_eq!(bed.row_of(&letter).gone, gone, "{became:?}: as before");
        let line = (order.number.get(), bed.now);
        assert_eq!(bed.without_effect(), [line], "{became:?}");
        assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::WithoutEffect]));

        // It does not count later either, not even when she is there again.
        bed.people.became.clear();
        bed.later(days(5));
        assert_eq!(bed.works().orders, 0, "{became:?}");
        assert!(bed.is_served(&plans), "{became:?}: it counted after all");
    }
}

/// Only orders that delete need their author at the end. A lock that he made is there to keep something, and it does not fall because he is gone.
#[test]
fn a_lock_counts_also_when_its_author_is_out() {
    let (mut bed, letter) = with_a_letter();
    let end = after(bed.now, days(365));
    bed.locks(Anna, Finger, &letter, LockKind::Compliance, end)
        .expect("a person was there");
    bed.people.became.push((Anna, Became::Out));
    bed.later(HOURS_48);
    assert_eq!(bed.works().orders, 1);
    assert_eq!(bed.one_deleted(&letter), locked_until(end));
}

/// Anna orders to erase A, and then A and B. Erik stops one of the two orders. RED when A stays although nobody stopped the other one, or when A goes
/// although both were stopped.
#[test]
fn two_orders_about_one_file_do_not_hang_on_each_other() {
    for (stopped, a_goes, b_goes) in [
        (vec![0], true, true),
        (vec![1], true, false),
        (vec![0, 1], false, false),
        (vec![1, 0], false, false),
    ] {
        let mut bed = Bed::new();
        let (a, b) = (bed.sends_pack(b"a"), bed.sends_pack(b"b"));
        let both = [a.clone(), b.clone()];
        bed.changes(Anna, &both, &[]);
        let mut orders = Vec::new();
        for names in [&both[..1], &both[..]] {
            let until = bed.in_48_hours();
            let says = bed.erases(Anna, Finger, names).expect("she may");
            assert!(says.iter().all(|one| *one == Ordered::Waits { until }));
            orders.push(bed.newest_order());
            bed.later(HOUR);
        }
        for which in &stopped {
            let stop = bed.stops(Erik, orders[*which]);
            assert_eq!(stop, Ok(vec![Ordered::Now]), "{stopped:?}");
        }
        for (file, goes) in [(&a, a_goes), (&b, b_goes)] {
            assert_eq!(bed.is_served(file), !goes, "{stopped:?}: from now on");
        }
        bed.later(HOURS_48);
        bed.works();
        for (file, goes) in [(&a, a_goes), (&b, b_goes)] {
            assert_eq!(bed.has_bytes(file), !goes, "{stopped:?}: after two days");
        }
    }
}

/// The answer got lost, and the laptop sends the same bytes again. RED when it hears "waits" about a file that is locked, or "done" about one that is
/// there.
#[test]
fn the_same_order_to_erase_gets_the_same_answer() {
    let (mut bed, letter) = with_a_letter();
    let plans = bed.sends_pack(b"the plans");
    let time = after(bed.now, days(365));
    bed.locks(Anna, Finger, &letter, LockKind::Compliance, time)
        .expect("a person was there");
    bed.later(HOURS_48);
    bed.works();

    let names = in_order(&[letter.clone(), plans.clone()]);
    let way = OrderWay::Lock;
    let given = bed.order(
        Anna,
        Finger,
        way,
        Order::Erase {
            names: names.clone(),
        },
    );
    let until = bed.in_48_hours();
    let held = Held::Until { time };
    let says = |bed: &mut Bed, of_the_plans: Ordered, again| {
        let done = bed.orders(given.clone()).expect("an answer");
        assert_eq!(done.again, again);
        let is = |named: &Named| {
            if *named == letter {
                Ordered::Locked { held }
            } else {
                of_the_plans
            }
        };
        let outcomes = azlin_wire::values::List::new(names.iter().map(is).collect());
        let outcomes = outcomes.expect("two outcomes");
        let right = super::OrderSays::Ordered(wire::Outcomes { outcomes });
        assert_eq!(done.says, right);
    };
    let waits = Ordered::Waits { until };
    says(&mut bed, waits, Again::Now);
    says(&mut bed, waits, Again::Already);
    let order = bed.newest_order();
    bed.stops(Erik, order).expect("an admin may");
    says(&mut bed, Ordered::WithoutEffect, Again::Already);
    assert!(bed.is_served(&plans));
}

/// Anna held her finger on the key, and a hold was there. Months later the hold is over, and a program on her laptop sends the same bytes again. RED
/// when they count without her.
#[test]
fn an_order_with_a_finger_counts_once_also_when_it_changed_no_file() {
    let (mut bed, letter) = with_a_letter();
    bed.holds(Erik, HoldOn::Space).expect("an admin may");
    let hold = bed.newest_order();
    let names = vec![letter.clone()];
    let given = bed.order(Anna, Finger, OrderWay::Lock, Order::Erase { names });
    let first = bed.orders(given.clone()).expect("she may");
    assert_eq!(first.again, Again::Now);
    bed.ends_hold(Erik, Finger, hold)
        .expect("a person was there");
    bed.later(HOURS_48);
    bed.works();

    let second = bed.orders(given).expect("an answer");
    assert_eq!(second.again, Again::Already);
    assert!(bed.is_served(&letter));
    bed.later(days(3));
    bed.works();
    assert!(bed.has_bytes(&letter));
}

/// A thief orders on Thursday that the files are erased, and Erik stops it on Friday. Then the storage burns and comes back on Monday as it was on
/// Thursday night: the order is there, and the word that stopped it is lost. RED when it counts before Erik had two days to say it again.
#[test]
fn an_order_that_waited_while_the_storage_was_away_waits_again() {
    let mut bed = Bed::new();
    let plans = bed.sends_pack(b"the plans");
    bed.changes(Anna, &[plans.clone()], &[]);
    bed.erases(Anna, Finger, &[plans.clone()]).expect("she may");
    let order = bed.newest_order();
    bed.later(days(4));
    bed.comes_back_by(bed.now.as_secs());
    bed.later(HOUR);
    let swept = bed.works();
    assert_eq!((swept.orders, swept.later), (0, 1));
    assert!(bed.has_bytes(&plans));
    bed.later(less(HOURS_48, Span::secs(1)));
    bed.works();
    assert!(bed.has_bytes(&plans), "a second too early");
    assert_eq!(bed.stops(Erik, order), Ok(vec![Ordered::Now]));
    assert!(bed.is_served(&plans));

    // An order that somebody gives after that waits once.
    bed.erases(Anna, Finger, &[plans.clone()]).expect("she may");
    bed.later(HOURS_48);
    assert_eq!(bed.works().orders, 1);
    assert!(!bed.has_bytes(&plans));
}

/// Anna orders to erase the letter, and a day later somebody takes the account back with the recovery code. RED when the bytes go before that is cleared
/// up, or when they never go.
#[test]
fn an_order_to_erase_waits_while_the_account_lets_no_file_go() {
    let (mut bed, letter) = with_a_letter();
    bed.erases(Anna, Finger, &[letter.clone()])
        .expect("she may");
    let account = bed.account.clone();
    let holds = Holds::empty().with(ReadOnlyWhy::LockdownPending);
    bed.has_account(AccountRow {
        holds: holds.expect("a reason that a row can have"),
        ..account.clone()
    });
    bed.later(days(3));
    bed.works();
    assert!(bed.has_bytes(&letter));
    bed.has_account(account);
    bed.later(days(1));
    bed.works();
    assert!(!bed.has_bytes(&letter));
}

// ---- while the servers do not agree on the time ----

// ---- files that came through a file request ----

impl Bed {
    /// Two files of 10 bytes come through a file request, as `request_upload` writes them. Their sender signs them, so they count as long as they lie
    /// there.
    fn gets_two_files(&mut self) -> [(Named, Coming); 2] {
        let account = self.account.account;
        let mut facts = vec![ShareFact::Request(RequestNow {
            space: self.space.space,
            row: request_row(self.now.as_secs() + 3_600),
            counted: Counted {
                files: 2,
                bytes: ByteCount::new(20),
            },
            link: None,
        })];
        let files = [7, 8].map(|number| {
            let what = coming(number, 10, None);
            let row = DropRow {
                what,
                at: self.now,
                counts: Counts::WhileItLies,
            };
            facts.push(ShareFact::Here(Here { row, sender: None }));
            let name = ObjectName::Drop {
                request: what.sent.request,
                drop: what.sent.drop,
            };
            let hash = what.sent.hash;
            (self.sends(Named { name, hash }, 10), what)
        });
        let rows = facts
            .into_iter()
            .map(|fact| Change::PutShareRow(ShareRowOf { account, fact }));
        let rows: Vec<Change> = rows.collect();
        self.commits(&rows);
        files
    }

    /// Whether the list of the request shows the file.
    fn waits_in_the_inbox(&self, what: &Coming) -> bool {
        let sent = &what.sent;
        let row = here(&self.reg, &self.account.account, &sent.request, &sent.drop);
        row.expect("a registry that answers").is_some()
    }

    /// What the request has received by its own count.
    fn request_counts(&self) -> Counted {
        let row = request(&self.reg, &self.account.account, &REQUEST);
        let row = row.expect("a registry that answers");
        row.expect("the request is there").counted
    }
}

/// RED when a file that a device took out stays in the list of the request, when only one of two is counted off, or when the same file comes in again.
#[test]
fn files_that_are_deleted_are_out_of_their_request() {
    let mut bed = Bed::new();
    let [(one, first), (two, second)] = bed.gets_two_files();
    assert!(bed.waits_in_the_inbox(&first) && bed.waits_in_the_inbox(&second));

    let names = in_order(&[one, two]);
    let answer = bed.deletes(Bob, &names);
    assert_eq!(answer, Ok(vec![Deleted::Gone, Deleted::Gone]));
    assert!(!bed.waits_in_the_inbox(&first), "the list still shows it");
    assert!(!bed.waits_in_the_inbox(&second), "the list still shows it");
    assert_eq!(bed.request_counts(), Counted::default());

    // the sender got no answer and asks once more
    for coming in [first, second] {
        let upload = Upload {
            account: bed.account.account,
            coming,
            sender: None,
        };
        let again = take(&bed.reg, CHECKS.teams, &upload, bed.now);
        let again = again.expect("a registry that answers");
        assert_eq!(again.map(|_| ()), Err(NotTaken::ThereAlready));
    }
}

/// RED when an order that somebody stops has taken a file out of the list all the same: then it lies in the space and nobody finds it.
#[test]
fn an_erased_file_leaves_its_request_when_the_order_counts() {
    let mut bed = Bed::new();
    let [(one, first), (two, second)] = bed.gets_two_files();
    bed.erases(Anna, Finger, &[one.clone(), two.clone()])
        .expect("a person was there");
    let order = bed.newest_order();
    bed.stops(Anna, order).expect("nobody has erased it yet");
    bed.later(days(3));
    bed.works();
    assert!(bed.waits_in_the_inbox(&first) && bed.waits_in_the_inbox(&second));

    bed.erases(Anna, Finger, &[one.clone()])
        .expect("a person was there");
    bed.later(days(3));
    bed.works();
    assert!(!bed.has_bytes(&one));
    assert!(!bed.waits_in_the_inbox(&first), "its bytes are gone");
    assert!(bed.waits_in_the_inbox(&second), "nobody has erased it");
    let left = Counted {
        files: 1,
        bytes: ByteCount::new(10),
    };
    assert_eq!(bed.request_counts(), left);
}

/// One server believes that a year has gone by. RED when a lock is over because of that.
#[test]
fn a_false_clock_ends_no_lock() {
    let (mut bed, letter) = with_a_letter();
    let end = after(bed.now, days(30));
    bed.locks(Anna, Device, &letter, LockKind::Governance, end)
        .expect("she may");
    bed.clocks_part(days(365));
    assert_eq!(bed.one_deleted(&letter), locked_until(end));
    let of = HeldThing::Object {
        name: letter.name.clone(),
    };
    assert_eq!(bed.locked(&of).until, Setting::Is(end));
}

/// The time can stand still for a day and then go on, and an order that began to wait would count a day early. A lock counts at once, so it does not ask
/// for the time.
#[test]
fn no_order_begins_to_wait_while_nobody_knows_the_time() {
    let (mut bed, letter) = with_a_letter();
    bed.holds(Erik, HoldOn::Space).expect("an admin may");
    let hold = bed.newest_order();
    let plans = bed.sends_pack(b"the plans");
    bed.clocks_part(HOUR);
    let refused = Err(NoSync::TimeNotAgreed);
    assert_eq!(bed.ends_hold(Erik, Finger, hold), refused);
    let end = after(bed.now, days(30));
    let compliance = bed.locks(Anna, Finger, &plans, LockKind::Compliance, end);
    assert_eq!(compliance, Err(NoSync::TimeNotAgreed));
    let soft = bed.locks(Anna, Device, &letter, LockKind::Governance, end);
    assert_eq!(soft, Ok(Ordered::Now));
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
    bed.later(HOUR);
    assert_eq!(bed.stops(Anna, end), Ok(vec![Ordered::Now]));
    bed.later(days(10));
    bed.works();
    assert_eq!(bed.one_deleted(&letter), HELD);
    // and it can be ended later
    let until = bed.in_48_hours();
    let later = bed.ends_hold(Erik, Finger, hold);
    assert_eq!(later, Ok(vec![Ordered::Waits { until }]));
}

/// Two admins order the end of one hold. RED when the hold stays because the first of the two orders was stopped, or when it ends although both were.
#[test]
fn a_hold_ends_when_one_of_two_orders_was_not_stopped() {
    for (stopped, then) in [(1, Deleted::Gone), (2, HELD)] {
        let (mut bed, letter) = with_a_letter();
        bed.holds(Erik, HoldOn::Space).expect("an admin may");
        let hold = bed.newest_order();
        let mut ends = Vec::new();
        for who in [Erik, Anna] {
            let until = bed.in_48_hours();
            let waits = Ok(vec![Ordered::Waits { until }]);
            assert_eq!(bed.ends_hold(who, Finger, hold), waits);
            ends.push(bed.newest_order());
            bed.later(HOUR);
        }
        for end in ends.into_iter().take(stopped) {
            assert_eq!(bed.stops(Anna, end), Ok(vec![Ordered::Now]));
        }
        bed.later(HOURS_48);
        bed.works();
        assert_eq!(bed.one_deleted(&letter), then, "{stopped} stopped");
    }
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
