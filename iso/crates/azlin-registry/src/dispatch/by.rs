//! Who sends an order, and whether his right is the one that this order needs.
//!
//! [`may`](crate::check::may) says that Bob may change the files of "photos". It has not seen the
//! order that came with his question. So the two are compared in the step in which the order is
//! applied:
//!
//! ```text
//!  Bob may Change in "photos", which belongs to Anna's account. With it comes:
//!
//!    head_set in "photos"                              -> goes on
//!    grant_set                                         -> not_its_right
//!    head_set in a space of Carl's account             -> not_its_account
//!    a head_set that would write a row of "diary"      -> not_its_space
//!    link_create in the name of Dora                   -> not_its_sender
//! ```
//!
//! Our own servers never send such a pair. This is for the day on which one of them has a fault or
//! was broken into: a wrong pair changes nothing, on every server of the group.

use azlin_contract::native::Right;
use azlin_regbase::{AccountId, SpaceId};

use super::kinds::{Kind, Sender, Touches};
use super::Command;
use crate::check::{Asker, Whether, Yes};
use crate::entries::LogOf;
use crate::erase_rows::{EraseDrop, EraseRow, Taken};
use crate::error::Invariant;
use crate::share_rows::ShareFact;
use crate::space_rows::SpaceFact;
use crate::store::Change;
use crate::sync_rows::SyncRowKey;

/// Who sends the orders of an entry.
#[derive(Clone, Copy, Debug)]
pub enum By<'a> {
    /// Somebody asked a server, and [`may`](crate::check::may) has said yes to him in this step.
    Asked {
        /// The question for his right.
        whether: &'a Whether,
        /// The answer to it.
        yes: &'a Yes,
    },
    /// Nobody asked. The leader sends it himself, in a job of the cluster.
    Cluster,
}

impl By<'_> {
    /// Whether an order of this kind may come like this at all.
    ///
    /// # Errors
    /// It needs another right, or nobody may send it but the cluster.
    pub fn may_send(&self, kind: Kind) -> Result<(), Invariant> {
        let fits = match (self, kind.sender()) {
            (By::Asked { whether, .. }, Sender::People(right, _)) => whether.right == right,
            // The paper says who signed it, and the order checks that. So anybody may bring it, and
            // the leader too, who finds the papers of the operator in his own tables.
            (By::Asked { whether, .. }, Sender::Service(_)) => whether.right == Right::Service,
            (By::Cluster, Sender::Service(_) | Sender::Cluster(_)) => true,
            (By::Asked { .. }, Sender::Cluster(_)) | (By::Cluster, Sender::People(..)) => false,
        };
        if fits {
            Ok(())
        } else {
            Err(Invariant::new("not_its_right"))
        }
    }

    /// Whether this order may come like this: its kind, whoever it says that sent it, and its
    /// account.
    ///
    /// # Errors
    /// One of them is not the one of the right.
    pub fn may_give(&self, command: &Command) -> Result<(), Invariant> {
        let kind = command.kind();
        self.may_send(kind)?;
        let (By::Asked { whether, yes }, Sender::People(_, touches)) = (self, kind.sender()) else {
            return Ok(());
        };
        if let Some(said) = command.sent_by() {
            let asks = match &whether.asker {
                Asker::Known(known) => Some(known.who),
                Asker::Stranger | Asker::OtherNode => None,
            };
            if asks != Some(said) {
                return Err(Invariant::new("not_its_sender"));
            }
        }
        match touches {
            Touches::OneSpace | Touches::TheAccount => {
                if yes.owner.is_none() || yes.owner != command.account() {
                    return Err(Invariant::new("not_its_account"));
                }
            }
            Touches::WhatItLooksUp => {}
        }
        Ok(())
    }

    /// Whether the order may write what it wants to write. It is asked before anything is written.
    ///
    /// # Errors
    /// A row belongs to another account, or to a space for which nobody asked.
    pub fn may_write(&self, command: &Command, changes: &[Change]) -> Result<(), Invariant> {
        let (By::Asked { yes, .. }, Sender::People(_, touches)) = (self, command.kind().sender())
        else {
            return Ok(());
        };
        let account = command.account();
        for change in changes {
            let of = belongs(change);
            if of.account.is_some() && of.account != account {
                return Err(Invariant::new("not_its_account"));
            }
            let fits = match (touches, of.space) {
                (Touches::OneSpace, Some(space)) => yes.space == Some(space),
                (Touches::TheAccount, Some(_)) => false,
                (Touches::WhatItLooksUp, Some(_)) | (_, None) => true,
            };
            if !fits {
                return Err(Invariant::new("not_its_space"));
            }
        }
        Ok(())
    }
}

/// Whose row a change writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Belongs {
    /// `None`: the change does not name an account, for example the end of one credential.
    account: Option<AccountId>,
    /// `None`: it is no row of a space, or it does not name one, for example the counts of a link.
    space: Option<SpaceId>,
}

fn belongs(change: &Change) -> Belongs {
    let home = |account: AccountId| Belongs {
        account: Some(account),
        space: None,
    };
    let inside = |account: AccountId, space: Option<SpaceId>| Belongs {
        account: Some(account),
        space,
    };
    let of_log = |log: &LogOf| match log {
        LogOf::Team => None,
        LogOf::Space(space) => Some(*space),
    };
    match change {
        Change::PutAccount(row) => home(row.account),
        Change::PutMember(row) => home(row.account),
        Change::PutDevice(row) => home(row.account),
        Change::AppendLog(line) => home(line.account),
        Change::PutGroup(row) => home(row.account),
        Change::PutGroupMember(row) => home(row.account),
        Change::PutGroupPolicy(row) => home(row.account),
        Change::DeleteGroupMember { account, .. }
        | Change::DeleteGroupPolicy { account, .. }
        | Change::DropTeamRow { account, .. }
        | Change::DropShareRow { account, .. } => home(*account),
        Change::PutTeamRow(row) => home(row.account),
        Change::AddEntry(row) => inside(row.account, of_log(&row.key.log)),
        Change::PutLogMark(mark) => inside(mark.account, of_log(&mark.log)),
        Change::PutSpaceRow(row) => {
            let space = match &row.fact {
                SpaceFact::Now(now) => now.space,
                SpaceFact::Root(space)
                | SpaceFact::Grant(space, _)
                | SpaceFact::Key(space, _)
                | SpaceFact::Took(space, _)
                | SpaceFact::Moved(space, _) => *space,
            };
            inside(row.account, Some(space))
        }
        Change::DropSpaceRow { account, space, .. } => inside(*account, Some(*space)),
        Change::PutShareRow(row) => {
            let space = match &row.fact {
                ShareFact::Link(link) => Some(link.space()),
                ShareFact::Request(request) => Some(request.space),
                ShareFact::Used(..)
                | ShareFact::Block(_)
                | ShareFact::Replaced(_)
                | ShareFact::Name(_)
                | ShareFact::Here(_)
                | ShareFact::Gone(_) => None,
            };
            inside(row.account, space)
        }
        Change::PutSyncRow(row) => inside(row.account, of_sync(&row.key())),
        Change::DropSyncRow { account, key } => inside(*account, of_sync(key)),
        Change::ChangeObject(change) => inside(change.at.account, Some(change.at.space)),
        // Until somebody has shown its secret, an invitation belongs to no account.
        Change::PutInvitation(row) => Belongs {
            account: row.used_by,
            space: None,
        },
        Change::PutEraseRow(row) => match row {
            EraseRow::Line(line) => home(line.account),
            EraseRow::Under(erasing) => home(erasing.account),
            EraseRow::Kept(account, kept) => inside(*account, Some(kept.space)),
        },
        Change::DropEraseRow { account, which } => match which {
            EraseDrop::Under => home(*account),
            EraseDrop::Kept(space) => inside(*account, Some(*space)),
        },
        Change::TakeOut(out) => match out.what() {
            Taken::Account
            | Taken::AccountLog
            | Taken::Member(_)
            | Taken::Device(_)
            | Taken::Group(_)
            | Taken::ShareRow(_) => home(out.account()),
            Taken::SpaceRow(key) => inside(out.account(), key.space()),
            Taken::Entries { space, .. } | Taken::Mark(space) => {
                inside(out.account(), Some(*space))
            }
        },
        Change::PutRevocation(_)
        | Change::DeleteRevocation(_)
        | Change::DeleteInvitation(_)
        | Change::PutAnchors(_)
        | Change::PutVoters(_)
        | Change::PutIssuer(_)
        | Change::PutTakenMap(_)
        | Change::AddMapKey(_)
        | Change::PutKeyEpoch(_)
        | Change::DeleteKeyEpoch(_) => Belongs::default(),
    }
}

const fn of_sync(key: &SyncRowKey) -> Option<SpaceId> {
    match key {
        SyncRowKey::Account
        | SyncRowKey::Person(_)
        | SyncRowKey::Restores
        | SyncRowKey::Signed(_)
        | SyncRowKey::OfTeam(_) => None,
        SyncRowKey::Of(space, _) => Some(*space),
    }
}
