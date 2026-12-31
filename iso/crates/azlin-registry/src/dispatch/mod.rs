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
//! | [`bytes`] | their bytes in the log, and the macros to write them |
//! | [`kinds`] | the table of the orders: number, word, who sends it, which right he needs |
//! | [`by`] | whether the right of whoever asked is the one that his order needs |
//! | [`origin`] | the services and the jobs of the cluster |
//! | [`tick`] | the regular work |
//! | [`map`] | the signed map of the cluster: its keys and the servers that vote |
//! | [`enroll`], [`team_log`], [`spaces`], [`sync`], [`guests`], [`links`], [`requests`], [`watch`] | the orders of one part of azlin/1 each |
//!
//! # How a part adds its orders
//!
//! 1. In its own file it fills its two enums: the orders (`LinksCmd`) and the answers
//!    (`LinksReply`). A refusal is one of the answers and implements [`Refusal`].
//! 2. It implements [`Order`] and [`Reply`] for them. Neither has a default, so the compiler names
//!    what is missing. A message with two rights gives two kinds ([`kinds`]).
//! 3. It writes their bytes, with the macros of [`bytes`].
//! 4. [`command`] and this file know the two enums already.
//!
//! The dispatcher compares the order with the right of whoever asked ([`By`]), and it asks the state
//! of the account before it calls [`Order::apply`], by what [`Order::needs`] says.

// first, because the other files use its macros
#[macro_use]
pub mod bytes;

pub mod by;
pub mod command;
pub mod enroll;
pub mod guests;
pub mod kinds;
pub mod links;
pub mod map;
pub mod origin;
pub mod proof;
pub mod requests;
pub mod spaces;
pub mod sync;
pub mod team_log;
pub mod tick;
pub mod watch;

use std::borrow::Cow;

use azlin_contract::BucketOp;
use azlin_erasure::Standing;
use azlin_regbase::{AccountId, LeaderTime, SignerId};
use azlin_seams::SignatureVerifier;
use azlin_teamlog::PasskeyParty;

pub use by::By;
pub use command::{Answer, Command, Refresh};
pub use kinds::{Kind, Sender, Touches};

use self::origin::Job;
use self::spaces::SpaceStates;
use self::team_log::TeamStates;

use crate::account::{
    apply_entitlement, apply_invitation, apply_key_revocation, apply_operator, EntitlementVerifier,
    KeyRevocationVerifier, OperatorVerifier, PolicyDefaults,
};
use crate::apply::{Applied, ApplyCtx, Code, Refusal, Sure, TimeNotAgreed};
use crate::check::{rows, takes, AccountSays, NoRow, Which};
use crate::erase;
use crate::erase_rows::standing_of;
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::from_changes::from_changes;
use crate::events::keys::of_the_team;
use crate::events::{DerivedEvent, Effect};
use crate::keys::apply_key;
use crate::rows::{KeyKind, KeyState};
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
    /// The signatures of devices and ways back, in the entries of both kinds of lists.
    pub signatures: &'a dyn SignatureVerifier,
    /// For which domain and which programs the passkeys of our people are made.
    pub passkeys: &'a PasskeyParty,
    /// The teams that this server has in its memory. One that is not there is read again from its
    /// log, with the same result.
    pub teams: &'a dyn TeamStates,
    /// The member lists that this server has in its memory. One that is not there is read again from
    /// its log, with the same result.
    pub spaces: &'a dyn SpaceStates,
}

impl core::fmt::Debug for Checks<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Checks")
    }
}

/// What an order needs of its account. What an account allows in which state says
/// [`access`](crate::check::access) and nobody else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccountNeeds {
    /// The account takes writes. For whatever adds bytes or rows: a file, a link, a new member.
    Writes,
    /// The account takes heads and entries of a log, but maybe no files. On an encrypted drive somebody deletes a file with these.
    /// So whoever has not paid still writes them, and makes room.
    Commits,
    /// The owner may delete. For whatever makes files go. While the account is being closed
    /// or its recovery code was used, he may not.
    Deletes,
    /// The account serves reads. For whatever takes a right away: a lost phone has to go out also
    /// when nobody has paid.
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The registry has no such account.
    NoSuchAccount,
    /// The account does not take this order in its state.
    Account(AccountSays),
    /// The leader has another credential key open than the one that the group uses now. It opens
    /// the new one, and the device asks again.
    AnotherKeyIsActive,
    /// The order would make the registry contradict itself.
    Contradiction(Broken),
    /// It is the regular work, which ends what waited and deletes what is over, and the servers do not agree on the time now. The next
    /// run tries again.
    TimeNotAgreed,
}

/// The name of the rule of the registry that an order would have broken. It is for the log of the
/// server that was asked; the person hears only that the order was bad.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken(Cow<'static, str>);

impl Broken {
    /// The most bytes of a name that are read.
    pub const NAME_MOST: usize = 128;

    /// The name.
    pub fn name(&self) -> &str {
        &self.0
    }

    /// The name that another server says. `None`: no rule has a name like this.
    pub fn heard(name: &str) -> Option<Broken> {
        let of_a_name =
            |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_';
        if name.is_empty() || !name.bytes().all(of_a_name) {
            return None;
        }
        Some(Broken(Cow::Owned(name.to_owned())))
    }
}

impl From<Invariant> for Broken {
    fn from(broken: Invariant) -> Broken {
        Broken(Cow::Borrowed(broken.name))
    }
}

impl Refusal for Stopped {
    fn code(&self) -> Code {
        match self {
            Stopped::NoSuchAccount => NoRow::Missing(Which::Account).code(),
            Stopped::Account(why) => why.code(),
            Stopped::AnotherKeyIsActive => Code::NotReady,
            Stopped::Contradiction(_) => Code::BadRequest,
            Stopped::TimeNotAgreed => TimeNotAgreed.code(),
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            Stopped::NoSuchAccount => NoRow::Missing(Which::Account).reason(),
            Stopped::Account(why) => why.reason(),
            Stopped::AnotherKeyIsActive => "another_key_is_active",
            Stopped::Contradiction(_) => "contradiction",
            Stopped::TimeNotAgreed => TimeNotAgreed.reason(),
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

/// Looks at the account of an order.
fn account_takes(
    view: &impl RegistryRead,
    account: &AccountId,
    needs: AccountNeeds,
    now: LeaderTime,
) -> Result<(), Halt> {
    let op = match needs {
        AccountNeeds::Writes => BucketOp::Write,
        AccountNeeds::Commits => BucketOp::IndexCommit,
        AccountNeeds::Deletes => BucketOp::Delete,
        AccountNeeds::Open => BucketOp::Read,
        AccountNeeds::LooksItself => return Ok(()),
    };
    match rows::account(view, account) {
        Ok(row) => takes(&row, now, op).map_err(|why| Halt::Stopped(Stopped::Account(why))),
        Err(NoRow::Unreadable(_, why)) => Err(Halt::Failed(why)),
        Err(NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_)) => {
            Err(Halt::Stopped(Stopped::NoSuchAccount))
        }
    }
}

/// One order of a part of azlin/1: the account first, then the part's own file.
fn order<O: Order>(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    order: &O,
    answer: impl FnOnce(O::Reply) -> Answer,
) -> Result<Applied<Answer>, ApplyError> {
    match account_takes(view, &order.account(), order.needs(), entry.ctx.now) {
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

/// Whether the account of an order still takes it when somebody has deleted the account.
///
/// Example: Anna has deleted hers last year, and somebody brings the paper once more that says what she had
/// paid for. Without this question the paper would make the account again.
fn still_takes(view: &impl RegistryRead, command: &Command) -> Result<bool, StoreError> {
    // A refresh asks this itself, and only behind the signature: a stranger does not hear what has become of an
    // account. The other one is the work itself, and it can come once more when the account is gone already.
    if matches!(command, Command::Refresh(_) | Command::Erase(_)) {
        return Ok(true);
    }
    let Some(account) = command.account() else {
        return Ok(true);
    };
    Ok(match standing_of(view, account)? {
        Standing::NotErased => true,
        // A space with a hold on it stays until somebody ends the hold. After a restore its files come back too.
        Standing::Erasing => matches!(command.kind(), Kind::HoldSet | Kind::FilesBack),
        // The registry was restored from a backup that is older than the deletion. The account is closed until
        // the operator has said it again, and that order names no account here.
        Standing::SetAside | Standing::Gone => false,
    })
}

/// Whether an order is the regular work: it ends what waited, and deletes what is over.
fn goes_by_time(kind: Kind) -> bool {
    match kind.sender() {
        Sender::Cluster(Job::Tick) => true,
        Sender::Cluster(Job::Keys | Job::LinkCounts | Job::Map | Job::Restore)
        | Sender::People(..)
        | Sender::Service(_) => false,
    }
}

/// Applies one order, whoever sent it: its changes, its events and its answer. Nobody outside of this
/// crate calls it, because who sent an order has to be asked first: [`apply_batch`] does.
///
/// # Errors
/// The store did not answer, or the registry contradicts itself. Nothing may be committed then.
pub(crate) fn apply(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    command: &Command,
) -> Result<Applied<Answer>, ApplyError> {
    let ctx = &entry.ctx;
    if goes_by_time(command.kind()) && ctx.sure == Sure::NotAgreed {
        return Ok(Applied::nothing(Answer::Stopped(Stopped::TimeNotAgreed)));
    }
    if !still_takes(view, command)? {
        let stopped = Answer::Stopped(Stopped::NoSuchAccount);
        return Ok(Applied::nothing(stopped));
    }
    match command {
        Command::Refresh(Refresh { cmd, signs_with }) => {
            if !is_active(view, ctx, signs_with)? {
                let stopped = Answer::Stopped(Stopped::AnotherKeyIsActive);
                return Ok(Applied::nothing(stopped));
            }
            Ok(apply_refresh(view, entry.checks.teams, ctx, cmd)?.map(Answer::Refresh))
        }
        Command::Enroll(cmd) => order(view, entry, cmd, Answer::Enroll),
        Command::TeamLog(cmd) => order(view, entry, cmd, Answer::TeamLog),
        Command::Spaces(cmd) => order(view, entry, cmd, Answer::Spaces),
        Command::Sync(cmd) => order(view, entry, cmd, Answer::Sync),
        Command::Guests(cmd) => order(view, entry, cmd, Answer::Guests),
        Command::Links(cmd) => order(view, entry, cmd, Answer::Links),
        Command::Requests(cmd) => order(view, entry, cmd, Answer::Requests),
        Command::Watch(cmd) => order(view, entry, cmd, Answer::Watch),
        Command::Entitlement(cmd) => {
            let checks = entry.checks;
            let applied = apply_entitlement(view, checks.entitlement, checks.defaults, ctx, cmd)?;
            Ok(applied.map(Answer::Account))
        }
        Command::Invitation(cmd) => {
            let applied = apply_invitation(view, entry.checks.entitlement, ctx, cmd)?;
            Ok(applied.map(Answer::Invitation))
        }
        Command::Operator(cmd) => {
            Ok(apply_operator(view, entry.checks.operator, ctx, cmd)?.map(Answer::Account))
        }
        Command::KeyRevocation(cmd) => {
            let applied = apply_key_revocation(view, entry.checks.key_revocation, ctx, cmd)?;
            Ok(applied.map(Answer::KeyRevocation))
        }
        Command::GroupKey(cmd) => Ok(apply_key(view, ctx, cmd)?.map(Answer::GroupKey)),
        Command::Tick(cmd) => Ok(tick::tick(view, entry, cmd)?.map(Answer::Tick)),
        Command::Map(cmd) => Ok(map::apply_map(view, ctx, cmd)?.map(Answer::Map)),
        Command::Erase(cmd) => {
            Ok(erase::apply(view, entry.checks.teams, ctx, cmd)?.map(Answer::Erase))
        }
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
/// refused, and the others count. The same holds for an order that needs another right than the one
/// of `by`.
///
/// `store` is inside the one transaction of the entry, and the right in `by` was looked up in it.
///
/// # Errors
/// The store failed. The caller gives the whole transaction up and applies the entry again.
pub fn apply_batch(
    store: &mut impl RegistryStore,
    entry: &Entry<'_>,
    by: By<'_>,
    commands: &[Command],
) -> Result<Vec<Answered>, StoreError> {
    let mut answers = Vec::with_capacity(commands.len());
    for command in commands {
        let applied = match given(&*store, entry, by, command) {
            Ok(applied) => applied,
            Err(ApplyError::Store(why)) => contradiction(fault_of_the_order(why)?),
            Err(ApplyError::Invariant(broken)) => contradiction(broken),
        };
        let applied = match store.commit(&applied.changes) {
            Ok(()) => applied,
            Err(why) => contradiction(fault_of_the_order(why)?),
        };
        answers.push(Answered {
            answer: applied.reply,
            events: applied.events,
            effects: applied.effects,
        });
    }
    Ok(answers)
}

/// Applies one order of somebody, if his right is the one for it. What he may not write is known
/// only when the order says what it wants to write, so that is asked behind it. Nothing is written by
/// then.
///
/// Some events follow from the rows, whichever order writes them: a space has a new head, somebody
/// was let in, the key of a group has come for somebody. They are made here, so no order can forget them.
fn given(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    by: By<'_>,
    command: &Command,
) -> Result<Applied<Answer>, ApplyError> {
    by.may_give(command)?;
    let mut applied = apply(view, entry, command)?;
    by.may_write(command, &applied.changes)?;
    let follows = from_changes(view, &applied.changes, entry.ctx.index)?;
    applied.events.extend(follows);
    let ctx = &entry.ctx;
    let keys = of_the_team(
        view,
        entry.checks.teams,
        &applied.changes,
        ctx.now,
        ctx.index,
    )?;
    applied.events.extend(keys);
    Ok(applied)
}

fn contradiction(broken: Invariant) -> Applied<Answer> {
    Applied::nothing(Answer::Stopped(Stopped::Contradiction(broken.into())))
}

/// Whether the store said no because of the order, and not because of the disk. It has written
/// nothing in both cases.
///
/// Example: a list has 57 entries, and an order wants to put one at place 60. It finds the same
/// list on every server and at every try. Were that a failure of the store, the group would apply
/// the same entry again and again, and nobody could change anything any more. The same holds for a
/// list that is longer than anybody reads.
fn fault_of_the_order(why: StoreError) -> Result<Invariant, StoreError> {
    match why {
        StoreError::NotNext => Ok(Invariant::new("entry_not_next")),
        StoreError::NotItsSpace => Ok(Invariant::new("space_of_another_account")),
        StoreError::NotItsShare => Ok(Invariant::new("share_of_another_account")),
        StoreError::TooLarge(_) => Ok(Invariant::new("change_too_large")),
        StoreError::Unavailable
        | StoreError::BadPage
        | StoreError::Corrupt(_)
        | StoreError::NeedsUpdate => Err(why),
    }
}

#[cfg(test)]
pub(crate) mod tests;
