//! What the dispatcher asks before the file of an order is called.

use std::cell::Cell;

use azlin_contract::ReadOnlyWhy;
use azlin_erasure::{Erased, Went};
use azlin_regbase::{AccountId, DayStart, SignedBytes};
use azlin_teamlog::EntitlementVersion;

use super::support::{credential_key, entry, gets_a_key, refresh};
use crate::account::EntitlementPut;
use crate::apply::{refusal_defects, Applied, Refusal};
use crate::check::AccountSays;
use crate::dispatch::{
    apply, order, AccountNeeds, Answer, Command, Entry, Kind, Order, Reply, Stopped,
};
use crate::erase::{EraseCmd, EraseReply};
use crate::erase_rows::EraseRow;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::keys::KeyOutcome;
use crate::rows::{AccountState, Holds, KeyState};
use crate::session::RefreshOutcome;
use crate::store::{Change, RegistryRead};
use crate::testkit::{FaultyRead, Fixture};

const STATES: [AccountState; 5] = [
    AccountState::Writable,
    AccountState::ReadOnly,
    AccountState::Locked,
    AccountState::Deleting,
    AccountState::Archived,
];

/// An order that counts how often its file was called.
struct Counted {
    account: AccountId,
    needs: AccountNeeds,
    calls: Cell<usize>,
}

struct Done;

impl Reply for Done {
    fn refusal(&self) -> Option<&dyn Refusal> {
        None
    }
}

impl Order for Counted {
    type Reply = Done;

    fn kind(&self) -> Kind {
        Kind::LinkCreate
    }

    fn account(&self) -> AccountId {
        self.account
    }

    fn needs(&self) -> AccountNeeds {
        self.needs
    }

    fn apply(
        &self,
        _view: &impl RegistryRead,
        _entry: &Entry<'_>,
    ) -> Result<Applied<Done>, ApplyError> {
        self.calls.set(self.calls.get() + 1);
        Ok(Applied::nothing(Done))
    }
}

/// Sends the order and says the answer and how often its file was called.
fn send(
    view: &impl RegistryRead,
    fx: &Fixture,
    account: AccountId,
    needs: AccountNeeds,
) -> (Result<Answer, ApplyError>, usize) {
    let counted = Counted {
        account,
        needs,
        calls: Cell::new(0),
    };
    let done = order(view, &entry(fx, 10), &counted, |Done| {
        Answer::GroupKey(KeyOutcome::Done)
    });
    (done.map(|applied| applied.reply), counted.calls.get())
}

const NEEDS: [AccountNeeds; 5] = [
    AccountNeeds::Writes,
    AccountNeeds::Commits,
    AccountNeeds::Deletes,
    AccountNeeds::Open,
    AccountNeeds::LooksItself,
];

#[test]
fn an_account_takes_what_its_state_allows() {
    let mut fx = Fixture::personal();
    let expected = [
        (AccountState::Writable, [true, true, true, true, true]),
        // a row that is read-only and names no reason: the stricter table counts
        (AccountState::ReadOnly, [false, false, false, true, true]),
        (AccountState::Locked, [false, false, false, false, true]),
        // While an account is being closed no file of it changes. A lost phone still goes out.
        (AccountState::Deleting, [false, false, false, true, true]),
        (AccountState::Archived, [false, false, false, false, true]),
    ];
    assert_eq!(expected.map(|(state, _)| state), STATES);
    for (state, taken) in expected {
        assert!(fx.set_account(fx.account, |row| row.state = state));
        for (needs, taken) in NEEDS.into_iter().zip(taken) {
            let (answer, calls) = send(&fx.reg, &fx, fx.account, needs);
            let done = answer == Ok(Answer::GroupKey(KeyOutcome::Done));
            assert_eq!(done, taken, "{state:?}, {needs:?}: {answer:?}");
            assert_eq!(
                calls,
                usize::from(taken),
                "{state:?}, {needs:?}: was its file called?"
            );
        }
    }
}

#[test]
fn an_unpaid_account_deletes_and_takes_nothing_new() {
    let mut fx = Fixture::personal();
    assert!(fx.set_account(fx.account, |row| {
        row.state = AccountState::ReadOnly;
        row.holds = Holds::empty()
            .with(ReadOnlyWhy::Unpaid)
            .expect("a reason that can be held");
    }));
    let (answer, _) = send(&fx.reg, &fx, fx.account, AccountNeeds::Writes);
    let unpaid = Stopped::Account(AccountSays::ReadOnly(ReadOnlyWhy::Unpaid));
    assert_eq!(answer, Ok(Answer::Stopped(unpaid)));
    let (answer, _) = send(&fx.reg, &fx, fx.account, AccountNeeds::Deletes);
    assert_eq!(answer, Ok(Answer::GroupKey(KeyOutcome::Done)));
}

/// Emil has not paid, and deletes a film from his encrypted drive to make room. His laptop writes an entry and a new head for that, and
/// no file. RED when an unpaid account takes neither of them: he can never make room. An account that moves, that waits for its owner
/// after a paper code was used, or that is banned takes no change at all.
#[test]
fn whoever_has_not_paid_still_deletes_on_an_encrypted_drive() {
    for (why, commits) in [
        (ReadOnlyWhy::Unpaid, true),
        (ReadOnlyWhy::Operator, true),
        (ReadOnlyWhy::Moving, false),
        (ReadOnlyWhy::LockdownPending, false),
    ] {
        let mut fx = Fixture::personal();
        assert!(fx.set_account(fx.account, |row| {
            row.state = AccountState::ReadOnly;
            row.holds = Holds::empty().with(why).expect("a reason that can be held");
        }));
        let done = Ok(Answer::GroupKey(KeyOutcome::Done));
        let (answer, _) = send(&fx.reg, &fx, fx.account, AccountNeeds::Commits);
        assert_eq!(answer == done, commits, "{why:?}: {answer:?}");
        let (answer, _) = send(&fx.reg, &fx, fx.account, AccountNeeds::Writes);
        let refused = Stopped::Account(AccountSays::ReadOnly(why));
        assert_eq!(answer, Ok(Answer::Stopped(refused)), "a file");
    }

    let mut fx = Fixture::personal();
    let next_day = DayStart::of(entry(&fx, 10).ctx.now).next();
    assert!(fx.set_account(fx.account, |row| row.ban_until = next_day));
    let banned = Ok(Answer::Stopped(Stopped::Account(AccountSays::Banned)));
    for needs in [AccountNeeds::Writes, AccountNeeds::Commits] {
        let (answer, _) = send(&fx.reg, &fx, fx.account, needs);
        assert_eq!(answer, banned, "{needs:?}");
    }
}

#[test]
fn an_account_that_is_not_there_takes_no_order() {
    let fx = Fixture::personal();
    let nobody = AccountId::from_bytes([0xee; 16]);
    let missing = Answer::Stopped(Stopped::NoSuchAccount);
    for needs in [AccountNeeds::Writes, AccountNeeds::Open] {
        assert_eq!(send(&fx.reg, &fx, nobody, needs), (Ok(missing.clone()), 0));
    }
}

/// Somebody brings a paper of the payments service once more, for an account that was erased last year. It must
/// not make the account again.
#[test]
fn an_erased_account_takes_no_order() {
    let mut fx = Fixture::personal();
    let paper = Command::Entitlement(EntitlementPut {
        account: fx.account,
        signed: SignedBytes::new(vec![1; 90]).expect("a paper"),
    });
    let gone = Applied::nothing(Answer::Stopped(Stopped::NoSuchAccount));
    let before = apply(&fx.reg, &entry(&fx, 10), &paper).expect("the store answers");
    assert_ne!(before, gone);
    fx.reg.seed(&[Change::PutEraseRow(EraseRow::Line(Erased {
        account: fx.account,
        paper: EntitlementVersion(7),
        day: DayStart::of(entry(&fx, 10).ctx.now),
    }))]);
    let after = apply(&fx.reg, &entry(&fx, 10), &paper);
    assert_eq!(after, Ok(gone));
    // the work itself goes on, also when it comes once more
    let step = Command::Erase(EraseCmd::GoOn {
        account: fx.account,
    });
    let step = apply(&fx.reg, &entry(&fx, 10), &step).expect("the store answers");
    assert_eq!(
        step.reply,
        Answer::Erase(EraseReply::Went(Went::NotUnderWay))
    );
}

#[test]
fn a_store_that_fails_is_no_refusal() {
    // One voter's disk fails. A refusal would be an answer that the other voters do not give, and
    // from then on their registries would differ.
    let fx = Fixture::personal();
    let failing = FaultyRead::new(&fx.reg, 1);
    assert_eq!(
        send(&failing, &fx, fx.account, AccountNeeds::Open),
        (Err(ApplyError::Store(StoreError::Unavailable)), 0)
    );
}

#[test]
fn a_credential_is_signed_only_by_the_key_of_now() {
    let mut fx = Fixture::personal();
    let old = credential_key(&mut fx, 1, KeyState::Previous);
    let now = credential_key(&mut fx, 2, KeyState::Active);
    let next = credential_key(&mut fx, 3, KeyState::Staged);
    let key = gets_a_key(&mut fx);
    for signs_with in [old, next] {
        let cmd = refresh(&fx, &key, None, 7, signs_with);
        let applied = apply(&fx.reg, &entry(&fx, 10), &cmd).expect("the store answers");
        // no change: the row of the device does not know a credential that nobody got
        assert_eq!(
            applied,
            Applied::nothing(Answer::Stopped(Stopped::AnotherKeyIsActive))
        );
    }
    let cmd = refresh(&fx, &key, None, 7, now);
    let applied = apply(&fx.reg, &entry(&fx, 10), &cmd).expect("the store answers");
    assert!(matches!(
        applied.reply,
        Answer::Refresh(RefreshOutcome::Granted(_))
    ));
    assert!(applied
        .changes
        .iter()
        .any(|change| matches!(change, Change::PutDevice(_))));
}

#[test]
fn whatever_stops_an_order_has_a_code_and_a_word() {
    let mut stopped = vec![
        Stopped::NoSuchAccount,
        Stopped::AnotherKeyIsActive,
        Stopped::Contradiction(Invariant::new("two_owners").into()),
        Stopped::TimeNotAgreed,
    ];
    let whys = ReadOnlyWhy::ALL.into_iter().map(AccountSays::ReadOnly);
    let says = whys.chain([AccountSays::Banned, AccountSays::Closed]);
    stopped.extend(says.map(Stopped::Account));
    for why in stopped {
        assert!(refusal_defects(&why).is_empty(), "{why:?}");
        assert!(why.spent_nothing(), "{why:?}");
        assert!(Answer::Stopped(why).refusal().is_some());
    }
}
