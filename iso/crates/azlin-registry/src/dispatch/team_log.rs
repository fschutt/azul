//! The team log: members, devices, groups and rules of an account.
//!
//! A change has one to four signed entries, and everything that follows from them. All of it counts together, or none of it:
//!
//! ```text
//!  entries ──► is this the next place of the log? ──► the rules (libs/teamlog) ──► rows, events ──┐
//!                                                                                                 ├──► one list of changes
//!  wrapped keys ──► does each belong to an entry of this change? ─────────────────────────────────┘
//! ```
//!
//! Who may do what is not decided here. The rules are in `libs/teamlog`, the same that every device runs, and this file calls them:
//! `check_change`, `verify_signatures`, `admit`, `apply`. A server that lets something in which they refuse is found by every device.
//!
//! | file | what |
//! |---|---|
//! | [`state`] | the state of a team, from its entries or from the memory of this server |
//! | [`recent`] | that memory |
//! | `rows` | what an entry changes in the tables, and who hears of it |
//! | [`keys`] | the wrapped keys that come with a change |
//! | [`outside`] | what has to stand on the outside of a wrapped key |
//! | [`door`] | what a server looks at before the group hears of a change: new accounts, and the signatures of the wrapped keys |
//! | `later` | wrapped keys that come without an entry (`keys_add`) |
//! | `new_account` | where the row of an account comes from that begins with this change |
//! | [`due`] | orders that waited and count now: the regular work |
//! | [`refused`] | why a change does not stand in the log |

pub mod door;
pub mod due;
pub mod keys;
pub(crate) mod later;
mod new_account;
pub mod outside;
pub mod recent;
pub mod refused;
mod rows;
pub mod state;

use std::sync::Arc;

use azlin_regbase::{AccountId, Again, LeaderTime, MemberId};
use azlin_seams::{ChainSeq, Epoch, Hash48};
use azlin_teamlog as log;
use azlin_teamlog::{
    admit, apply, check_change, next_end, verify_signatures, EntryCodec, Op, RawEntry, Signer,
    TeamState, TrustedKeys,
};
use azlin_wire::head::Header;
use azlin_wire::ids::Voucher;
use azlin_wire::verbs::{EntryAdded, TeamChange, TeamEntry};

pub use new_account::lies_under;
pub use recent::RecentTeams;
pub use refused::NotAdded;
pub use state::{
    locked_at, member_policy, policy_of, team_as_it_stands, team_now, NoTeam, TeamStates,
};

use super::{account_takes, AccountNeeds, Checks, Entry, Halt, Kind, Order, Reply, Stopped};
use crate::apply::{settles_to, Applied, Refusal};
use crate::canon::{Canon, Reader, Writer};
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf, ENTRY_LENGTH_MOST};
use crate::error::{ApplyError, CanonError, StoreError};
use crate::restore::out::needs_somebody_out;
use crate::store::{Overlay, RegistryRead};

use keys::NotKept;
use refused::RuleSays;
use rows::{broken, waits, Cause, NotTaken, Rows};

const _: () = assert!(
    <TeamEntry as Header>::MOST <= ENTRY_LENGTH_MOST as u64,
    "the longest entry of a message does not fit into a row"
);

/// As whom somebody writes into the log: `Adding` of the message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddsAs {
    /// He has a credential of the account.
    Member,
    /// He has an open invitation, and this is his first change.
    Invited {
        /// The one who was invited.
        member: MemberId,
    },
    /// The account has no entry yet.
    First {
        /// The secret, when the operator has invited somebody to open an account. `None`: somebody has paid for this one.
        ///
        /// Every server of the group hashes it and looks for the invitation. The hash alone would not do: it stands in the row of each open
        /// invitation, so a leader that somebody has broken into could take all of them for accounts of his own.
        invitation: Option<Voucher>,
    },
    /// He came back with his paper or with two of his contacts, and this change brings his new device.
    Recovering,
}

/// A change of the team log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Append {
    /// The account whose log it is: that of the credential, or the one that a new device names.
    pub account: AccountId,
    /// As whom somebody sent it.
    pub by: AddsAs,
    /// The entries, the wrapped keys, the note.
    pub change: TeamChange,
}

/// The orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamLogCmd {
    /// `team_log_append`.
    Append(Append),
    /// `device_remove`. Its entries take a device out and do nothing else ([`takes_out_only`]).
    DeviceRemove(Append),
}

/// The answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TeamLogReply {
    /// The change stands in the log. These are the values of its last entry.
    Added(EntryAdded),
    /// It does not stand there, and nothing of it was written.
    Refused(NotAdded),
}

variants_in_bytes! { TeamLogCmd {
    1 => Append(change),
    2 => DeviceRemove(change),
} }

variants_in_bytes! { AddsAs {
    1 => Member,
    2 => Invited { member },
    3 => First { invitation },
    4 => Recovering,
} }

fields_in_bytes! { Append { account, by, change } }

impl Canon for Voucher {
    fn put(&self, w: &mut Writer) {
        self.as_bytes().put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Voucher, CanonError> {
        <[u8; 32]>::get(r).map(Voucher::from_bytes)
    }
}

variants_in_bytes! { TeamLogReply {
    1 => Added(added),
    2 => Refused(why),
} }

messages_in_bytes! { TeamChange, EntryAdded }

impl Order for TeamLogCmd {
    type Reply = TeamLogReply;

    fn kind(&self) -> Kind {
        match self {
            TeamLogCmd::Append(change) => match change.by {
                AddsAs::Member => Kind::TeamLogAppend,
                AddsAs::Invited { .. } | AddsAs::First { .. } => Kind::TeamLogJoin,
                AddsAs::Recovering => Kind::TeamLogRecover,
            },
            TeamLogCmd::DeviceRemove(_) => Kind::DeviceRemove,
        }
    }

    fn account(&self) -> AccountId {
        self.change().account
    }

    /// One change can have several entries, and each of them needs something else of the account ([`needs_of`]).
    fn needs(&self) -> AccountNeeds {
        AccountNeeds::LooksItself
    }

    fn apply(
        &self,
        view: &impl RegistryRead,
        entry: &Entry<'_>,
    ) -> Result<Applied<TeamLogReply>, ApplyError> {
        match open_and_append(view, entry, self) {
            Ok(applied) => Ok(applied),
            Err(Stop::Refused(why)) => Ok(Applied::nothing(TeamLogReply::Refused(why))),
            Err(Stop::Failed(why)) => Err(why),
        }
    }
}

impl TeamLogCmd {
    /// The change, whichever message brought it.
    #[must_use]
    pub const fn change(&self) -> &Append {
        match self {
            TeamLogCmd::Append(change) | TeamLogCmd::DeviceRemove(change) => change,
        }
    }

    /// Whether the entries are what the message says. The door asks it too, so that such an order never comes to the group.
    ///
    /// # Errors
    ///
    /// They are something else, or the bytes are no entries of this account.
    ///
    /// Caller: the server that somebody sends the message to.
    pub fn says_what_it_is(&self) -> Result<(), NotAdded> {
        says_what_it_is(self, &read(self.change())?)
    }

    /// Whether somebody can be out after this. Then the server writes his line beside the off-site copies before it answers, so he stays out
    /// when the storage comes back from one ([`crate::restore::out`]).
    ///
    /// Caller: the server that somebody sends the message to.
    #[must_use]
    pub fn takes_somebody_out(&self) -> bool {
        read(self.change())
            .is_ok_and(|sent| sent.iter().any(|one| takes_out(one.raw.order_in_it().op)))
    }
}

fn takes_out(op: &Op) -> bool {
    match op {
        Op::DeviceRemove { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRemove { .. }
        // it can stop a new device that waits
        | Op::Stop { .. } => true,
        // A second set of ways back: the paper of the first one opens nothing any more.
        Op::RecoverySet { number, .. } => *number > Epoch::FIRST,
        // Without an order in it the key is out.
        Op::Delegate { ops, .. } => ops.is_empty(),
        Op::OrderCarry { order } => takes_out(&order.says().op),
        // The files of an erased account go two weeks later, and its line is written then.
        Op::AccountDelete
        | Op::Genesis { .. }
        | Op::DeviceAdd { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        | Op::MemberResume { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { .. }
        | Op::GroupMove { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::EscrowOpen { .. }
        | Op::Entitlement { .. }
        | Op::App { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::MemberRekey { .. }
        | Op::GroupRekey { .. }
        | Op::PasskeysSet { .. } => false,
    }
}

impl Reply for TeamLogReply {
    fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            TeamLogReply::Added(_) => None,
            TeamLogReply::Refused(why) => Some(why),
        }
    }
}

/// What an entry needs of the account.
///
/// Nobody has paid since May: then nobody new comes in, but a stolen phone has to go out, and a new one has to come in, or nobody could
/// fetch the files any more.
fn needs_of(op: &Op) -> AccountNeeds {
    match op {
        // What the account has paid for, its end, and the word that calls something off.
        Op::Entitlement { .. } | Op::AccountDelete | Op::Stop { .. } => AccountNeeds::LooksItself,
        Op::DeviceAdd { .. }
        | Op::DeviceRemove { .. }
        | Op::DeviceRefuse { .. }
        | Op::MemberRole { .. }
        | Op::MemberSuspend { .. }
        // It is the opposite of a suspension, and nobody new comes with it.
        | Op::MemberResume { .. }
        | Op::MemberRemove { .. }
        | Op::MemberRekey { .. }
        | Op::GroupMember { present: false, .. }
        | Op::GroupRekey { .. }
        | Op::EscrowOpen { .. }
        | Op::PasskeysSet { .. }
        | Op::RecoverySet { .. } => AccountNeeds::Open,
        // With an empty list the key loses its rights.
        Op::Delegate { ops, .. } if ops.is_empty() => AccountNeeds::Open,
        Op::OrderCarry { order } => needs_of(&order.says().op),
        Op::Genesis { .. }
        | Op::MemberInvite { .. }
        | Op::MemberJoin { .. }
        | Op::MemberManaged { .. }
        | Op::GroupCreate { .. }
        | Op::GroupMember { present: true, .. }
        | Op::GroupMove { .. }
        | Op::GroupKind { .. }
        | Op::GroupRename { .. }
        | Op::Rename { .. }
        | Op::GroupState { .. }
        | Op::GroupRole { .. }
        | Op::PolicySet { .. }
        | Op::EscrowSet { .. }
        | Op::AuditKeySet { .. }
        | Op::AdminQuorumSet { .. }
        | Op::Delegate { .. }
        | Op::App { .. } => AccountNeeds::Writes,
    }
}

/// Why a change ends early.
enum Stop {
    Refused(NotAdded),
    /// The store did not answer, or the tables contradict each other.
    Failed(ApplyError),
}

impl From<NotAdded> for Stop {
    fn from(why: NotAdded) -> Stop {
        Stop::Refused(why)
    }
}

impl From<ApplyError> for Stop {
    fn from(why: ApplyError) -> Stop {
        Stop::Failed(why)
    }
}

impl From<StoreError> for Stop {
    fn from(why: StoreError) -> Stop {
        Stop::Failed(why.into())
    }
}

impl From<log::Refusal> for Stop {
    fn from(why: log::Refusal) -> Stop {
        Stop::Refused(NotAdded::Rules(RuleSays::from(&why)))
    }
}

impl From<Halt> for Stop {
    fn from(why: Halt) -> Stop {
        match why {
            Halt::Stopped(Stopped::Account(says)) => Stop::Refused(NotAdded::Account(says)),
            Halt::Stopped(Stopped::NoSuchAccount) => Stop::Refused(NotAdded::NoAccount),
            Halt::Stopped(
                Stopped::AnotherKeyIsActive | Stopped::Contradiction(_) | Stopped::TimeNotAgreed,
            ) => Stop::Failed(broken("account_stopped_for_another_reason")),
            Halt::Failed(why) => Stop::Failed(why.into()),
        }
    }
}

impl From<NotTaken> for Stop {
    fn from(why: NotTaken) -> Stop {
        match why {
            NotTaken::Device(device) => Stop::Refused(NotAdded::DeviceTaken(device)),
            NotTaken::Account(why) => Stop::Refused(NotAdded::Deletion(why)),
            NotTaken::Failed(why) => Stop::Failed(why),
        }
    }
}

impl From<NotKept> for Stop {
    fn from(why: NotKept) -> Stop {
        match why {
            NotKept::Refused(why) => Stop::Refused(NotAdded::Key(why)),
            NotKept::LeftOut { member, place } => {
                Stop::Refused(NotAdded::LeftOut { member, place })
            }
            NotKept::Failed(why) => why.into(),
        }
    }
}

/// An entry of a change: as the rules read it, and the bytes that every device gets.
struct Sent {
    raw: RawEntry,
    bytes: Vec<u8>,
}

/// Reads the entries. Whether they are signed is not asked yet.
fn read(change: &Append) -> Result<Vec<Sent>, NotAdded> {
    let one = |entry: &TeamEntry| {
        let raw = state::raw(entry).map_err(|_| NotAdded::NoEntry)?;
        let bytes = entry.encode().map_err(|_| NotAdded::NoEntry)?;
        if raw.account == change.account {
            Ok(Sent { raw, bytes })
        } else {
            Err(NotAdded::OtherAccount)
        }
    };
    change.change.entries.as_slice().iter().map(one).collect()
}

/// Whether these orders do what the message `device_remove` is for: the first one takes devices out, and the next key of the person can come
/// behind it.
///
/// Anna locks her phone from her laptop. Both entries go in with one change, so there is no moment in which the phone is out and the newest
/// key is one that it has. When she signs out on the laptop itself, there is no second entry: the laptop would know the key that it makes.
///
/// Whose key it is and whether it is the next one says `admit`. A change that takes a device out and lets another one in goes through the
/// message for the whole log.
#[must_use]
pub fn takes_out_only(ops: &[&Op]) -> bool {
    matches!(
        ops,
        [Op::DeviceRemove { .. }] | [Op::DeviceRemove { .. }, Op::MemberRekey { .. }]
    )
}

/// The door has let somebody in because of what the message says, for example without a credential because he names an invitation. So the
/// entries have to say the same.
fn says_what_it_is(cmd: &TeamLogCmd, sent: &[Sent]) -> Result<(), NotAdded> {
    let is_so = match cmd {
        TeamLogCmd::Append(change) => signed_by_whom_it_says(&change.by, sent)?,
        TeamLogCmd::DeviceRemove(change) => {
            let ops: Vec<&Op> = sent.iter().map(|one| one.raw.order_in_it().op).collect();
            takes_out_only(&ops) && signed_by_whom_it_says(&change.by, sent)?
        }
    };
    if is_so {
        Ok(())
    } else {
        Err(NotAdded::NotWhatItSays)
    }
}

fn signed_by_whom_it_says(by: &AddsAs, sent: &[Sent]) -> Result<bool, NotAdded> {
    let first = sent.first().ok_or(NotAdded::NoEntry)?;
    let all_signed_by = |signer: Signer| sent.iter().all(|one| one.raw.signer == signer);
    Ok(match by {
        AddsAs::Member => sent.iter().all(|one| {
            let of_a_member = match one.raw.signer {
                Signer::Device(_) | Signer::DelegateKey(_) | Signer::PaymentsKey => true,
                Signer::Recovery { .. } => false,
            };
            let begins = matches!(one.raw.op, Op::Genesis { .. } | Op::MemberJoin { .. });
            of_a_member && !begins
        }),
        AddsAs::First { .. } => match first.raw.op {
            Op::Genesis { device, .. } => all_signed_by(Signer::Device(device)),
            _ => false,
        },
        AddsAs::Invited { member } => match first.raw.op {
            Op::MemberJoin {
                member: joins,
                device,
                ..
            } => joins == *member && all_signed_by(Signer::Device(device)),
            _ => false,
        },
        AddsAs::Recovering => match first.raw.signer {
            by @ Signer::Recovery { .. } => all_signed_by(by),
            Signer::Device(_) | Signer::DelegateKey(_) | Signer::PaymentsKey => false,
        },
    })
}

/// Where a change stands beside the newest entry of the log.
enum Stands {
    /// It is the next one.
    Next,
    /// It was taken before, and these are the values of its last entry.
    Already(EntryAdded),
}

/// Whether the change is the next one. When it is not, somebody without a credential hears where the log ends only when the change shows that he
/// belongs to the account ([`door::belongs_to_it`]): he may name any account that he likes.
fn place(
    view: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    change: &Append,
    sent: &[Sent],
    end: Option<&EntryRow>,
    now: LeaderTime,
) -> Result<Result<Stands, NotAdded>, StoreError> {
    let Some(first) = sent.first().map(|one| &one.raw) else {
        return Ok(Err(NotAdded::NoEntry));
    };
    let (next, before) = match end {
        Some(end) => (end.key.seq.next(), end.hash),
        None => (Some(ChainSeq::MIN), Hash48::from_bytes([0; 48])),
    };
    if next == Some(first.seq) && first.prev == before {
        return Ok(Ok(Stands::Next));
    }
    let mut last = None;
    for one in sent {
        let key = EntryKey {
            log: LogOf::Team,
            seq: one.raw.seq,
        };
        last = view
            .log_entry(&change.account, &key)?
            .filter(|row| row.hash == one.raw.hash);
        if last.is_none() {
            break;
        }
    }
    Ok(match (last, end) {
        (Some(last), _) => Ok(Stands::Already(EntryAdded {
            seq: last.key.seq,
            hash: last.hash,
            time: last.time,
            again: Again::Already,
        })),
        (None, None) => Err(NotAdded::NotBegun),
        (None, Some(end)) => {
            door::belongs_to_it(view, checks, change, sent, now)?.and(Err(NotAdded::NotNewest {
                seq: end.key.seq,
                hash: end.hash,
            }))
        }
    })
}

/// The state of the team before the change. An account without an entry has nobody in it.
fn begin(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    mark: Option<&LogMark>,
    end: Option<&EntryRow>,
) -> Result<TeamState, StoreError> {
    match (mark, end) {
        (Some(mark), Some(_)) => {
            let state = state::team_at(view, entry.checks.teams, mark)?;
            Ok(TeamState::clone(&state))
        }
        (None, None) => state::before_the_first(view, account),
        (Some(_), None) | (None, Some(_)) => {
            Err(StoreError::Corrupt("a team log without its mark"))
        }
    }
}

/// The keys that sign what an account has paid for. One that is known to be stolen signs nothing new, also when its own time is not over.
fn trusted_keys(view: &impl RegistryRead, entry: &Entry<'_>) -> Result<TrustedKeys, StoreError> {
    let anchors = view.anchors()?;
    let payments = anchors
        .payments_at(entry.ctx.now)
        .into_iter()
        .filter(|key| key.revoked_from.is_none())
        .map(|key| key.public.clone())
        .collect();
    Ok(TrustedKeys::new(payments).with_passkeys_of(entry.checks.passkeys.clone()))
}

/// Makes the row of a new account first when an invitation or the signed map says so, and then takes the change. Both count or neither.
fn open_and_append(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &TeamLogCmd,
) -> Result<Applied<TeamLogReply>, Stop> {
    let change = cmd.change();
    let Some(opened) = new_account::opened(view, entry, &change.account, &change.by)? else {
        return append(view, entry, cmd);
    };
    let mut seen = Overlay::new(view);
    seen.push(&opened.changes);
    let added = append(&seen, entry, cmd)?;
    let mut all = opened;
    all.changes.extend(added.changes);
    all.events.extend(added.events);
    all.effects.extend(added.effects);
    Ok(all.map(|()| added.reply))
}

fn append(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &TeamLogCmd,
) -> Result<Applied<TeamLogReply>, Stop> {
    let clock = entry.ctx.now;
    let change = cmd.change();
    let account = change.account;
    let sent = read(change)?;
    says_what_it_is(cmd, &sent)?;

    // A device that sends again because the answer got lost hears that it stands there, also when the account takes no change any more.
    let end = view.log_end(&account, &LogOf::Team)?;
    match place(view, entry.checks, change, &sent, end.as_ref(), clock)?? {
        Stands::Next => {}
        Stands::Already(added) => return Ok(Applied::nothing(TeamLogReply::Added(added))),
    }
    for one in &sent {
        account_takes(view, &account, needs_of(one.raw.order_in_it().op), clock)?;
    }

    if let Some(row) = view.account(&account)? {
        let first = sent.iter().map(|one| &one.raw.op);
        new_account::has_the_rules_of(row.kind, first)?;
    }

    let mut mark = view.log_mark(&account, &LogOf::Team)?;
    let mut state = begin(view, entry, &account, mark.as_ref(), end.as_ref())?;
    let mut rows = Rows::new(view, entry.ctx, account);
    // What waited until now counts first. Example: Bob was to be out from ten o'clock on. At eleven he sends an entry, and the regular
    // work has not come to this account yet. When one of these orders does not fit to the tables, that says nothing against the change here.
    let until = settles_to(view, clock)?;
    due::catch_up(&mut rows, &mut state, until).map_err(due::of_the_tables)?;
    // Sometimes the servers cannot agree how late it is. Then this entry gets a time before the end of the first wait that is open. Example: a
    // thief's phone waits until noon, and at three Alice stops it. The entry says 11:59:59. Every device works out from the times in the log
    // when something counts, so for none of them the phone was in for three hours.
    let now = entry.ctx.time_in_log(next_end(&state, until));
    rows.goes_on_at(now);

    let raw: Vec<RawEntry> = sent.iter().map(|one| one.raw.clone()).collect();
    if needs_somebody_out(rows.seen(), &account, &raw)? {
        return Err(NotAdded::Rules(RuleSays::SignerRevoked).into());
    }
    check_change(&state, &raw, now).map_err(NotAdded::from)?;
    let trusted = trusted_keys(view, entry)?;
    let mut last = None;
    for Sent { raw, bytes } in sent {
        let proposal =
            verify_signatures(&state, &raw, entry.checks.signatures, &trusted, &EntryCodec)?;
        let admitted = admit(&state, &proposal, now)?;
        let before = waits(&state);
        let roles = state::since_when_above(&state);
        let effects = apply(&mut state, admitted);
        if !effects.applied {
            return Err(broken("admitted_entry_not_applied").into());
        }
        let cause = Cause::Entry {
            seq: raw.seq,
            // Bob's laptop can carry the order that Anna signed first. The tables and the notices say "Anna".
            by: raw.order_in_it().signer,
            restore: raw.epoch,
        };
        let waits = state.waiting().any(|waiting| waiting.place.seq == raw.seq);
        if waits || !state::since_when_above(&state).is_subset(&roles) {
            entry.ctx.waits_begin().map_err(NotAdded::from)?;
        }
        rows.take(&effects, &before, &state, cause)?;
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq: raw.seq,
            },
            time: now,
            hash: raw.hash,
            entry: bytes,
        };
        mark = Some(LogMark::after(mark.as_ref(), &row, due::next(&state, now)));
        last = Some((raw.seq, raw.hash));
        rows.entry(row);
    }
    let (Some(mark), Some((seq, hash))) = (mark, last) else {
        return Err(NotAdded::NoEntry.into());
    };

    let sealer = outside::who_seals(&raw);
    let ops: Vec<Op> = raw.iter().map(|raw| raw.order_in_it().op.clone()).collect();
    keys::take(&mut rows, &change.change, &ops, sealer, &state, now)?;
    if let Some((device, note)) = keys::note(&change.change, &ops).map_err(NotAdded::Key)? {
        rows.note(device, note);
    }
    keys::tidy(&mut rows, &state, now)?;
    rows.mark(mark.clone());
    entry.checks.teams.keep(&mark, Arc::new(state));
    Ok(rows.finish(TeamLogReply::Added(EntryAdded {
        seq,
        hash,
        time: now,
        again: Again::Now,
    })))
}

#[cfg(test)]
#[path = "team_log/bed_test.rs"]
pub(crate) mod bed;
#[cfg(test)]
#[path = "team_log/carry_test.rs"]
mod carry_tests;
#[cfg(test)]
#[path = "team_log/tests.rs"]
mod tests;
#[cfg(test)]
#[path = "team_log/time_test.rs"]
mod time_tests;
