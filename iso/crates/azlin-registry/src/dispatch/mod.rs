//! The one place that takes the orders of the registry (planning/architecture.md section 2.4; build
//! unit S9i).
//!
//! An order is one [`Command`]. Every voter applies the same orders in the same sequence, so
//! everything here is a pure function of the registry, the entry and the order: no clock, no
//! randomness, no settings of one server.
//!
//! | file | what |
//! |---|---|
//! | [`command`] | every order, every answer |
//! | [`kinds`] | the table of the orders: number, word, who sends it |
//! | [`origin`] | the services and the jobs of the cluster |
//! | [`tick`] | the regular work |
//! | [`enroll`], [`team_log`], [`spaces`], [`sync`], [`guests`], [`links`], [`requests`], [`watch`], [`pay`] | the orders of one part of azlin/1 each |
//!
//! # How a part adds its orders
//!
//! 1. In its own file it fills its two enums: the orders (`LinksCmd`) and the answers
//!    (`LinksReply`). A refusal is one of the answers and implements [`Refusal`].
//! 2. It implements [`Order`] and [`Reply`] for them. Neither has a default, so the compiler names
//!    what is missing.
//! 3. [`command`] and this file know the two enums already.
//!
//! The dispatcher asks the state of the account before it calls [`Order::apply`], by what
//! [`Order::needs`] says.

pub mod command;
pub mod enroll;
pub mod guests;
pub mod kinds;
pub mod links;
pub mod origin;
pub mod pay;
pub mod requests;
pub mod spaces;
pub mod sync;
pub mod team_log;
pub mod tick;
pub mod watch;

use azlin_regbase::{AccountId, SignerId};

pub use command::{Answer, Command, Refresh};
pub use kinds::{Kind, Sender};

use crate::account::{
    apply_entitlement, apply_key_revocation, apply_operator, EntitlementVerifier,
    KeyRevocationVerifier, OperatorVerifier, PolicyDefaults,
};
use crate::apply::{Applied, ApplyCtx, Code, Refusal};
use crate::check::{rows, NoRow};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{DerivedEvent, Effect};
use crate::keys::apply_key;
use crate::rows::{AccountState, KeyKind, KeyState};
use crate::session::apply_refresh;
use crate::store::{RegistryRead, RegistryStore};

/// What an order knows about its entry in the log. It is a struct of its own so that something can
/// be added without a change in every file.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    /// The group, the number and the time of the entry.
    pub ctx: ApplyCtx,
    /// The checks of signatures that come from other crates.
    pub checks: &'a Checks<'a>,
}

/// The checks of signatures that the program hands in once at its start. They are the same on every
/// server.
#[derive(Clone, Copy)]
pub struct Checks<'a> {
    /// What an account has paid for, signed by the payments service.
    pub entitlement: &'a dyn EntitlementVerifier,
    /// The rules of a new account.
    pub defaults: &'a dyn PolicyDefaults,
    /// An order of the operator about an account.
    pub operator: &'a dyn OperatorVerifier,
    /// The operator's word that a key of the payments service no longer counts.
    pub key_revocation: &'a dyn KeyRevocationVerifier,
}

impl core::fmt::Debug for Checks<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Checks")
    }
}

/// What an order needs of its account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountNeeds {
    /// The account takes writes. For whatever adds bytes or rows: a file, a link, a new member.
    Writes,
    /// The account is read-only or takes writes. For whatever takes something away: a lost phone
    /// has to go out also when nobody has paid.
    Open,
    /// The order looks at the account itself. For the few that are about an account which is not
    /// there yet or is being deleted: its first entry, the word that stops its deletion, a payment.
    /// The file of the order says at the order why it is one of them.
    LooksItself,
}

/// One order of a part of azlin/1.
pub trait Order {
    /// Its answers.
    type Reply: Reply;

    /// Its row in the table.
    fn kind(&self) -> Kind;

    /// The account that it changes. For an order about a space it is the account that owns the
    /// space, not the one of a guest.
    fn account(&self) -> AccountId;

    /// What it needs of that account.
    fn needs(&self) -> AccountNeeds;

    /// The changes, the events and the answer. A refusal is an answer and changes nothing; an `Err`
    /// says that the store failed or that the registry contradicts itself.
    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<Self::Reply>, ApplyError>;
}

/// The answers of one part of azlin/1.
pub trait Reply {
    /// The refusal in it, if it is one.
    fn refusal(&self) -> Option<&dyn Refusal>;
}

/// Why an order did not get as far as its own file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// There is no account to go by.
    NoRow(NoRow),
    /// The account does not take this order in its state.
    AccountIs(AccountState),
    /// The leader has another credential key open than the one that the group uses now. It opens
    /// the new one, and the device asks again.
    AnotherKeyIsActive,
    /// The order would make the registry contradict itself.
    Contradiction(Invariant),
}

impl Refusal for Stopped {
    fn code(&self) -> Code {
        match self {
            Stopped::NoRow(why) => why.code(),
            Stopped::AccountIs(_) => Code::Locked,
            Stopped::AnotherKeyIsActive => Code::NotReady,
            Stopped::Contradiction(_) => Code::BadRequest,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            Stopped::NoRow(why) => why.reason(),
            Stopped::AccountIs(state) => match state {
                AccountState::Writable => "account_writable",
                AccountState::ReadOnly => "account_read_only",
                AccountState::Locked => "account_locked",
                AccountState::Deleting => "account_deleting",
                AccountState::Archived => "account_archived",
            },
            Stopped::AnotherKeyIsActive => "another_key_is_active",
            Stopped::Contradiction(_) => "contradiction",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// Why an order ends before its own file is asked.
enum Halt {
    /// It is refused.
    Stopped(Stopped),
    /// The store did not answer. That is no refusal: another voter may have read the row, and all
    /// have to come to one result.
    Failed(StoreError),
}

/// Whether an account in `state` takes an order that needs this much.
pub(crate) const fn takes(state: AccountState, needs: AccountNeeds) -> bool {
    match (needs, state) {
        (AccountNeeds::LooksItself, _) => true,
        (AccountNeeds::Writes, AccountState::Writable)
        | (AccountNeeds::Open, AccountState::Writable | AccountState::ReadOnly) => true,
        (
            AccountNeeds::Writes,
            AccountState::ReadOnly
            | AccountState::Locked
            | AccountState::Deleting
            | AccountState::Archived,
        )
        | (
            AccountNeeds::Open,
            AccountState::Locked | AccountState::Deleting | AccountState::Archived,
        ) => false,
    }
}

/// Looks at the account of an order.
fn account_takes(
    view: &impl RegistryRead,
    account: &AccountId,
    needs: AccountNeeds,
) -> Result<(), Halt> {
    if needs == AccountNeeds::LooksItself {
        return Ok(());
    }
    let row = match rows::account(view, account) {
        Ok(row) => row,
        Err(NoRow::Unreadable(_, why)) => return Err(Halt::Failed(why)),
        Err(why @ (NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_))) => {
            return Err(Halt::Stopped(Stopped::NoRow(why)))
        }
    };
    if takes(row.state, needs) {
        Ok(())
    } else {
        Err(Halt::Stopped(Stopped::AccountIs(row.state)))
    }
}

/// One order of a part of azlin/1: the account first, then the part's own file.
fn order<O: Order>(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    order: &O,
    answer: impl FnOnce(O::Reply) -> Answer,
) -> Result<Applied<Answer>, ApplyError> {
    match account_takes(view, &order.account(), order.needs()) {
        Ok(()) => Ok(order.apply(view, entry)?.map(answer)),
        Err(Halt::Stopped(why)) => Ok(Applied::nothing(Answer::Stopped(why))),
        Err(Halt::Failed(why)) => Err(why.into()),
    }
}

/// Whether the group signs credentials with `key` now.
fn is_active(view: &impl RegistryRead, ctx: &ApplyCtx, key: &SignerId) -> Result<bool, StoreError> {
    let rows = view.key_epochs(ctx.group)?;
    Ok(rows.iter().any(|row| {
        row.kind == KeyKind::Credential && row.state == KeyState::Active && row.public.id() == *key
    }))
}

/// Applies one order: its changes, its events and its answer. Whoever calls it commits the changes.
///
/// # Errors
/// The store did not answer, or the registry contradicts itself. Nothing may be committed then.
pub fn apply(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    command: &Command,
) -> Result<Applied<Answer>, ApplyError> {
    let ctx = &entry.ctx;
    match command {
        Command::Refresh(Refresh { cmd, signs_with }) => {
            if !is_active(view, ctx, signs_with)? {
                let stopped = Answer::Stopped(Stopped::AnotherKeyIsActive);
                return Ok(Applied::nothing(stopped));
            }
            Ok(apply_refresh(view, ctx, cmd)?.map(Answer::Refresh))
        }
        Command::Enroll(cmd) => order(view, entry, cmd, Answer::Enroll),
        Command::TeamLog(cmd) => order(view, entry, cmd, Answer::TeamLog),
        Command::Spaces(cmd) => order(view, entry, cmd, Answer::Spaces),
        Command::Sync(cmd) => order(view, entry, cmd, Answer::Sync),
        Command::Guests(cmd) => order(view, entry, cmd, Answer::Guests),
        Command::Links(cmd) => order(view, entry, cmd, Answer::Links),
        Command::Requests(cmd) => order(view, entry, cmd, Answer::Requests),
        Command::Watch(cmd) => order(view, entry, cmd, Answer::Watch),
        Command::Pay(cmd) => order(view, entry, cmd, Answer::Pay),
        Command::Entitlement(cmd) => {
            let checks = entry.checks;
            let applied = apply_entitlement(view, checks.entitlement, checks.defaults, ctx, cmd)?;
            Ok(applied.map(Answer::Account))
        }
        Command::Operator(cmd) => {
            Ok(apply_operator(view, entry.checks.operator, ctx, cmd)?.map(Answer::Account))
        }
        Command::KeyRevocation(cmd) => {
            let applied = apply_key_revocation(view, entry.checks.key_revocation, ctx, cmd)?;
            Ok(applied.map(Answer::KeyRevocation))
        }
        Command::GroupKey(cmd) => Ok(apply_key(view, ctx, cmd)?.map(Answer::GroupKey)),
        Command::Tick(cmd) => Ok(tick::tick(view, ctx, cmd)?.map(Answer::Tick)),
    }
}

/// An order that was applied, without its changes: those are committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    /// The answer for whoever asked.
    pub answer: Answer,
    /// What the watchers hear.
    pub events: Vec<DerivedEvent>,
    /// What other parts of the node do now.
    pub effects: Vec<Effect>,
}

/// Applies the orders of one entry, one after the other. Each sees what the ones before it wrote,
/// and each gets its own answer: an order that would make the registry contradict itself is
/// refused, and the others count.
///
/// `store` is inside the one transaction of the entry.
///
/// # Errors
/// The store failed. The caller gives the whole transaction up and applies the entry again.
pub fn apply_batch(
    store: &mut impl RegistryStore,
    entry: &Entry<'_>,
    commands: &[Command],
) -> Result<Vec<Answered>, StoreError> {
    let mut answers = Vec::with_capacity(commands.len());
    for command in commands {
        let applied = match apply(&*store, entry, command) {
            Ok(applied) => applied,
            Err(ApplyError::Store(why)) => return Err(why),
            Err(ApplyError::Invariant(broken)) => {
                Applied::nothing(Answer::Stopped(Stopped::Contradiction(broken)))
            }
        };
        store.commit(&applied.changes)?;
        answers.push(Answered {
            answer: applied.reply,
            events: applied.events,
            effects: applied.effects,
        });
    }
    Ok(answers)
}

#[cfg(test)]
mod tests;
