//! What the dispatcher asks before the file of an order is called.

use std::cell::Cell;

use azlin_regbase::AccountId;

use super::support::{credential_key, entry, refresh};
use crate::apply::{refusal_defects, Applied, Refusal};
use crate::check::{NoRow, Which};
use crate::dispatch::{
    apply, order, takes, AccountNeeds, Answer, Entry, Kind, Order, Reply, Stopped,
};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::keys::KeyOutcome;
use crate::rows::{AccountState, KeyState};
use crate::session::RefreshOutcome;
use crate::store::{Change, RegistryRead};
use crate::testkit::{FaultyRead, Fixture, TestToken};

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

#[test]
fn an_account_takes_what_its_state_allows() {
    let allowed = |needs| STATES.map(|state| takes(state, needs));
    assert_eq!(
        allowed(AccountNeeds::Writes),
        [true, false, false, false, false]
    );
    // a lost phone goes out of a team also when nobody has paid
    assert_eq!(
        allowed(AccountNeeds::Open),
        [true, true, false, false, false]
    );
    assert_eq!(allowed(AccountNeeds::LooksItself), [true; 5]);
}

#[test]
fn a_closed_account_takes_no_order() {
    let mut fx = Fixture::personal();
    for state in STATES {
        assert!(fx.set_account(fx.account, |row| row.state = state));
        for needs in [AccountNeeds::Writes, AccountNeeds::Open] {
            let (answer, calls) = send(&fx.reg, &fx, fx.account, needs);
            if takes(state, needs) {
                assert_eq!(answer, Ok(Answer::GroupKey(KeyOutcome::Done)));
                assert_eq!(calls, 1);
            } else {
                assert_eq!(answer, Ok(Answer::Stopped(Stopped::AccountIs(state))));
                assert_eq!(calls, 0, "{state:?}: the file of the order was called");
            }
        }
    }
}

#[test]
fn an_account_that_is_not_there_takes_no_order() {
    let fx = Fixture::personal();
    let nobody = AccountId::from_bytes([0xee; 16]);
    let missing = Answer::Stopped(Stopped::NoRow(NoRow::Missing(Which::Account)));
    for needs in [AccountNeeds::Writes, AccountNeeds::Open] {
        assert_eq!(send(&fx.reg, &fx, nobody, needs), (Ok(missing.clone()), 0));
    }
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
    let new = TestToken::from_bytes([7; 32]);
    for key in [old, next] {
        let cmd = refresh(&fx, fx.token.hash, &new, key);
        let applied = apply(&fx.reg, &entry(&fx, 10), &cmd).expect("the store answers");
        // no change: the device's token is still good for the next try
        assert_eq!(
            applied,
            Applied::nothing(Answer::Stopped(Stopped::AnotherKeyIsActive))
        );
    }
    let cmd = refresh(&fx, fx.token.hash, &new, now);
    let applied = apply(&fx.reg, &entry(&fx, 10), &cmd).expect("the store answers");
    assert!(matches!(
        applied.reply,
        Answer::Refresh(RefreshOutcome::Granted(_))
    ));
    assert!(applied
        .changes
        .iter()
        .any(|change| matches!(change, Change::PutFamily(_))));
}

#[test]
fn whatever_stops_an_order_has_a_code_and_a_word() {
    let mut stopped = vec![
        Stopped::NoRow(NoRow::Missing(Which::Account)),
        Stopped::AnotherKeyIsActive,
        Stopped::Contradiction(Invariant::new("two_owners")),
    ];
    stopped.extend(STATES.map(Stopped::AccountIs));
    for why in stopped {
        assert!(refusal_defects(&why).is_empty(), "{why:?}");
        assert!(why.spent_nothing(), "{why:?}");
        assert!(Answer::Stopped(why).refusal().is_some());
    }
}
