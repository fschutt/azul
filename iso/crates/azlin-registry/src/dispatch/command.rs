//! Every order that the registry takes, and every answer.

use azlin_regbase::{AccountId, SignerId};

use super::enroll::{EnrollCmd, EnrollReply};
use super::guests::{GuestsCmd, GuestsReply};
use super::kinds::Kind;
use super::links::{self, LinksCmd, LinksReply};
use super::map::{MapCmd, MapReply};
use super::requests::{RequestsCmd, RequestsReply};
use super::spaces::{SpacesCmd, SpacesReply};
use super::sync::{SyncCmd, SyncReply};
use super::team_log::{TeamLogCmd, TeamLogReply};
use super::tick::{TickCmd, Ticked};
use super::watch::{WatchCmd, WatchReply};
use super::{Order, Reply, Stopped};
use crate::account::{
    AccountOutcome, EntitlementPut, InvitationOutcome, InvitationPut, KeyRevocationCmd,
    KeyRevocationOutcome, OperatorRowCmd,
};
use crate::apply::Refusal;
use crate::check::Who;
use crate::erase::{EraseCmd, EraseReply};
use crate::keys::{KeyCmd, KeyOutcome};
use crate::session::{RefreshCmd, RefreshOutcome};

/// A new credential, and the key that the leader is going to sign it with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refresh {
    /// Who asks, and his proof.
    pub cmd: RefreshCmd,
    /// The id of the credential key that this leader has open. It is the id and not the number,
    /// because two keys can have one number: a leader that still has the first one open would give
    /// out credentials that every server refuses.
    pub signs_with: SignerId,
}

/// One order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// A new credential.
    Refresh(Refresh),
    /// New devices, and the ways back into an account.
    Enroll(EnrollCmd),
    /// The team log: members, devices, groups, rules.
    TeamLog(TeamLogCmd),
    /// The member lists of the spaces, and their keys.
    Spaces(SpacesCmd),
    /// Files, logs, locks and holds.
    Sync(SyncCmd),
    /// People of other accounts.
    Guests(GuestsCmd),
    /// Links.
    Links(LinksCmd),
    /// File requests.
    Requests(RequestsCmd),
    /// Where a device is reached, and what it wants to hear.
    Watch(WatchCmd),
    /// What an account has paid for.
    Entitlement(EntitlementPut),
    /// An order of the operator about an account.
    Operator(OperatorRowCmd),
    /// The operator's word that a key is over: a payments key, or a key of the metadata group.
    KeyRevocation(KeyRevocationCmd),
    /// A step in the life of a key of the metadata group. None of them ends a key before its time.
    GroupKey(KeyCmd),
    /// The regular work.
    Tick(TickCmd),
    /// A signed map of the cluster.
    Map(MapCmd),
    /// A plan for the first who shows a secret. It comes with the same question as [`Command::Entitlement`].
    Invitation(InvitationPut),
    /// One step of the deletion of an account.
    Erase(EraseCmd),
}

impl Command {
    /// The row of the order in the table.
    pub fn kind(&self) -> Kind {
        match self {
            Command::Refresh(_) => Kind::SessionRefresh,
            Command::Enroll(cmd) => cmd.kind(),
            Command::TeamLog(cmd) => cmd.kind(),
            Command::Spaces(cmd) => cmd.kind(),
            Command::Sync(cmd) => cmd.kind(),
            Command::Guests(cmd) => cmd.kind(),
            Command::Links(cmd) => cmd.kind(),
            Command::Requests(cmd) => cmd.kind(),
            Command::Watch(cmd) => cmd.kind(),
            Command::Entitlement(_) => Kind::EntitlementPut,
            Command::Operator(_) => Kind::OperatorRow,
            Command::KeyRevocation(_) => Kind::KeyRevocation,
            Command::GroupKey(_) => Kind::GroupKey,
            Command::Tick(_) => Kind::Tick,
            Command::Map(_) => Kind::Map,
            Command::Invitation(_) => Kind::EntitlementPut,
            Command::Erase(_) => Kind::AccountErase,
        }
    }

    /// The account that the order is about, by what the order says itself.
    ///
    /// `None` for the orders of the cluster, for the end of a key of the payments service, for an
    /// invitation, which has no account yet, and for an order of the operator: that one names its account under the signature, which nobody has
    /// checked yet.
    pub fn account(&self) -> Option<AccountId> {
        match self {
            Command::Refresh(refresh) => Some(refresh.cmd.account),
            Command::Enroll(cmd) => Some(cmd.account()),
            Command::TeamLog(cmd) => Some(cmd.account()),
            Command::Spaces(cmd) => Some(cmd.account()),
            Command::Sync(cmd) => Some(cmd.account()),
            Command::Guests(cmd) => Some(cmd.account()),
            Command::Links(cmd) => Some(cmd.account()),
            Command::Requests(cmd) => Some(cmd.account()),
            Command::Watch(cmd) => Some(cmd.account()),
            Command::Entitlement(cmd) => Some(cmd.account),
            Command::Erase(cmd) => Some(cmd.account()),
            Command::Operator(_)
            | Command::KeyRevocation(_)
            | Command::GroupKey(_)
            | Command::Tick(_)
            | Command::Map(_)
            | Command::Invitation(_) => None,
        }
    }
}

impl Command {
    /// Who sent the order, by what it says itself. `None`: it does not say so.
    ///
    /// Some orders have the name of their sender in them, because a row keeps it or an answer
    /// depends on it. It has to be the one who asked ([`By::may_give`](super::By::may_give)).
    pub fn sent_by(&self) -> Option<Who> {
        match self {
            Command::Links(cmd) => match cmd {
                LinksCmd::Make(links::Make { by, .. })
                | LinksCmd::Update(links::Update { by, .. })
                | LinksCmd::End(links::End { by, .. }) => Some(by.who),
                LinksCmd::Open(open) => open.by.as_ref().map(|by| by.who),
                LinksCmd::Count { .. } => None,
            },
            Command::Watch(WatchCmd::Reach {
                account,
                member,
                device,
                way: _,
            }) => Some(Who {
                account: *account,
                member: *member,
                device: Some(*device),
            }),
            Command::Sync(cmd) => match cmd {
                SyncCmd::HeadSet(set) => Some(Who {
                    account: set.by.account,
                    member: set.by.member,
                    device: Some(set.by.device),
                }),
                // these are signed, and the order looks up who signed them
                SyncCmd::LogAppend(_) | SyncCmd::Order(_) | SyncCmd::RestoreAsOf(_) => None,
                // the cluster itself says it
                SyncCmd::FilesBack(_) => None,
            },
            Command::Spaces(cmd) => match cmd {
                SpacesCmd::KeysAdd(new) => Some(new.sent_by()),
                // it is signed, and the order looks up who signed it
                SpacesCmd::Change(_) => None,
            },
            Command::Refresh(_)
            | Command::Enroll(_)
            | Command::TeamLog(_)
            | Command::Guests(_)
            | Command::Requests(_)
            | Command::Entitlement(_)
            | Command::Invitation(_)
            | Command::Operator(_)
            | Command::KeyRevocation(_)
            | Command::GroupKey(_)
            | Command::Tick(_)
            | Command::Map(_)
            | Command::Erase(_) => None,
        }
    }
}

/// The answer to one order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The order did not get as far as its own file. Nothing was written.
    Stopped(Stopped),
    /// See [`Command::Refresh`].
    Refresh(RefreshOutcome),
    /// See [`Command::Enroll`].
    Enroll(EnrollReply),
    /// See [`Command::TeamLog`].
    TeamLog(TeamLogReply),
    /// See [`Command::Spaces`].
    Spaces(SpacesReply),
    /// See [`Command::Sync`].
    Sync(SyncReply),
    /// See [`Command::Guests`].
    Guests(GuestsReply),
    /// See [`Command::Links`].
    Links(LinksReply),
    /// See [`Command::Requests`].
    Requests(RequestsReply),
    /// See [`Command::Watch`].
    Watch(WatchReply),
    /// See [`Command::Entitlement`] and [`Command::Operator`].
    Account(AccountOutcome),
    /// See [`Command::KeyRevocation`].
    KeyRevocation(KeyRevocationOutcome),
    /// See [`Command::GroupKey`].
    GroupKey(KeyOutcome),
    /// See [`Command::Tick`].
    Tick(Ticked),
    /// See [`Command::Map`].
    Map(MapReply),
    /// See [`Command::Invitation`].
    Invitation(InvitationOutcome),
    /// See [`Command::Erase`].
    Erase(EraseReply),
}

impl Answer {
    /// The refusal in this answer, for its status code and its word. `None`: the order was carried
    /// out, or was a repeat of one that was.
    pub fn refusal(&self) -> Option<&dyn Refusal> {
        match self {
            Answer::Stopped(stopped) => Some(stopped),
            Answer::Refresh(outcome) => match outcome {
                RefreshOutcome::Granted(_) | RefreshOutcome::NotTheNewest { .. } => None,
                RefreshOutcome::Refused(refusal) => Some(refusal),
            },
            Answer::Enroll(reply) => reply.refusal(),
            Answer::TeamLog(reply) => reply.refusal(),
            Answer::Spaces(reply) => reply.refusal(),
            Answer::Sync(reply) => reply.refusal(),
            Answer::Guests(reply) => reply.refusal(),
            Answer::Links(reply) => reply.refusal(),
            Answer::Requests(reply) => reply.refusal(),
            Answer::Watch(reply) => reply.refusal(),
            Answer::Account(outcome) => match outcome {
                AccountOutcome::Done(_) | AccountOutcome::Stale { .. } => None,
                AccountOutcome::Refused(refusal) => Some(refusal),
            },
            Answer::KeyRevocation(outcome) => match outcome {
                KeyRevocationOutcome::Done(_) => None,
                KeyRevocationOutcome::Refused(refusal) => Some(refusal),
            },
            Answer::GroupKey(outcome) => match outcome {
                KeyOutcome::Done | KeyOutcome::Stale => None,
                KeyOutcome::Refused(refusal) => Some(refusal),
            },
            Answer::Tick(_) => None,
            Answer::Map(reply) => match reply {
                MapReply::Taken | MapReply::Settled | MapReply::Same | MapReply::KeysTaken => None,
                MapReply::Refused(refusal) => Some(refusal),
            },
            Answer::Invitation(outcome) => match outcome {
                InvitationOutcome::Open | InvitationOutcome::Already => None,
                InvitationOutcome::Refused(refusal) => Some(refusal),
            },
            Answer::Erase(reply) => match reply {
                EraseReply::Begun | EraseReply::Went(_) => None,
                EraseReply::Refused(refusal) => Some(refusal),
            },
        }
    }
}
