//! What the metadata group does with a change of the member list of a space.
//!
//! The rules who may sign what stand in `azlin_spaces`, and none of them is written a second time here. This file puts
//! together what the rules ask for (the team as it is now, the newest key, who moved the head of the space), and says
//! which rows a change writes. The keys that come with a change and the keys that somebody may fetch are in [`keys`],
//! the view of the team is in [`account`].
//!
//! [`take`] is a pure function, because every server of the group runs it on the same entry and has to come to the same
//! end. `now` is the time that the leader wrote into the entry of the group. The changed list is in [`Taken::state`];
//! the old one stays as it is until the rows are stored. So a step that fails halfway leaves nothing behind.
//!
//! Example: Alice makes the space "photos" and lets Bob in. The first change writes the entry, the row of the space,
//! her own right and the first key, wrapped to her. The second one writes its entry, Bob's right and the same key,
//! wrapped to him. When the answer to the second change gets lost and her laptop sends it again, the group finds the
//! entry in its place and says [`Outcome::Already`]. Nothing is written twice.

pub mod account;
pub mod keys;

use azlin_chain::{ChainEntry as _, ChainRefusal};
use azlin_contract::native::Verb;
use azlin_known::Read;
use azlin_seams::{
    AccountId, ChainSeq, DeviceId, Epoch, Hash48, MemberId, SignatureVerifier, SpaceId, Stamp,
};
use azlin_space_log::{
    may_name, Author, EntryNumber, HeadMove, LogPoint, Moves, NameAnother, UpTo, WithTheKey,
};
use azlin_spaces::{
    admit, apply, verify_entry, AccountView as _, Actor, Authority, Grant, Grantee, Obligation,
    SpaceDelta, SpaceEntry, SpaceNotice, SpaceOp, SpaceOpName, SpaceRefusal, SpaceRow, SpaceState,
    Writers,
};
use azlin_teamlog::TeamState;
use azlin_wire::verbs::WrappedKey;

use self::account::{Account, NoTeam, RootSpace};
use self::keys::{Envelopes, KeyRefused, KeyRow, Recipients};
use crate::apply::{Code, Refusal};

/// Who shows a credential on the connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asker {
    pub account: AccountId,
    pub member: MemberId,
    pub with: With,
}

/// With what he asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum With {
    Device(DeviceId),
    /// The credential of an app names no device.
    App,
}

/// A change as it came in: the message, and what its body says.
#[derive(Clone, Copy, Debug)]
pub struct Order<'a> {
    pub by: Asker,
    pub verb: Verb,
    /// The space in the header of the message.
    pub space: SpaceId,
    pub entry: &'a SpaceEntry,
    pub keys: &'a [WrappedKey],
}

/// Somebody moved the head of a space to an entry of its log. The group writes this down with the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    pub entry: LogPoint,
    pub author: Author,
}

/// The moves of the head that the group remembers.
#[derive(Clone, Copy, Debug)]
pub struct HeadMoves<'a> {
    /// See [`Moves::all_from`].
    pub all_from: EntryNumber,
    pub list: &'a [Moved],
}

/// What the group knows at the moment of the change.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    /// The member list. A list that cannot be read never gets here: the caller answers "try again".
    pub space: &'a SpaceState,
    pub team: &'a TeamState,
    pub root: RootSpace,
    pub moves: HeadMoves<'a>,
    pub recipients: &'a dyn Recipients,
    pub envelopes: &'a dyn Envelopes,
    pub signatures: &'a dyn SignatureVerifier,
}

/// The entry stands in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Added {
    pub seq: ChainSeq,
    pub hash: Hash48,
    pub time: Stamp,
}

#[derive(Debug)]
pub enum Outcome {
    Taken(Box<Taken>),
    /// This very entry was taken before. Nothing is written.
    Already(Added),
}

/// A change that counts as soon as all its rows are stored. They are stored together or not at all.
#[derive(Debug)]
pub struct Taken {
    pub added: Added,
    pub state: SpaceState,
    pub writes: Vec<Write>,
    pub notices: Vec<SpaceNotice>,
    pub obligations: Vec<Obligation>,
}

/// One row that a change writes or deletes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Write {
    /// The entry itself. Beside its bytes the row says who signed it and by which right, because that was judged by the
    /// team and the policy of that moment. Whoever reads the row later does not judge again.
    Entry {
        added: Added,
        actor: Actor,
        authority: Authority,
        /// The newest place of the team log when the entry was taken.
        team: ChainSeq,
    },
    Space(SpaceRow),
    Grant(Grant),
    Key(KeyRow),
    /// The keys up to this one are no longer given to him.
    DropKeys {
        to: Grantee,
        through: Epoch,
    },
}

/// Why a change is not taken.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the entry belongs to another space than the message")]
    OtherSpace,
    #[error("an entry {0} does not come with this message")]
    OtherMessage(SpaceOpName),
    #[error("somebody else signed the entry")]
    OtherSigner,
    #[error("there is no such space")]
    NoSpace,
    /// The list has gone on. The device reads it and signs its change once more.
    #[error("the newest entry of the list is {seq}")]
    OtherEntry { seq: ChainSeq, hash: Hash48 },
    #[error("nobody of another account is let in yet")]
    OtherAccount,
    #[error(transparent)]
    List(#[from] SpaceRefusal),
    #[error(transparent)]
    Names(#[from] NameAnother),
    #[error(transparent)]
    Key(#[from] KeyRefused),
    #[error("{0} cannot be read now")]
    NotKnown(Missing),
}

/// What could not be read. It is never taken for "there is none".
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Missing {
    #[error("the log of the team")]
    Team,
    #[error("who wrote an entry of the space")]
    Writer,
    #[error("the public key of a member or a group")]
    Recipient,
}

impl From<NoTeam> for Refused {
    fn from(_: NoTeam) -> Refused {
        Refused::NotKnown(Missing::Team)
    }
}

impl Refusal for Refused {
    fn code(&self) -> Code {
        match self {
            Refused::OtherSpace | Refused::OtherMessage(_) | Refused::Key(_) => Code::BadRequest,
            Refused::OtherSigner | Refused::OtherAccount => Code::Forbidden,
            Refused::NoSpace => Code::NotFound,
            Refused::OtherEntry { .. } | Refused::Names(_) => Code::Conflict,
            Refused::NotKnown(_) => Code::RetryAfter,
            Refused::List(why) => code_of(why),
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            Refused::OtherSpace => "other_space",
            Refused::OtherMessage(_) => "other_message",
            Refused::OtherSigner => "other_signer",
            Refused::NoSpace => "no_space",
            Refused::OtherEntry { .. } => "other_entry",
            Refused::OtherAccount => "other_account",
            Refused::List(_) => "member_list",
            Refused::Names(_) => "name_another_entry",
            Refused::Key(_) => "wrapped_key",
            Refused::NotKnown(_) => "not_known",
        }
    }

    fn spent_nothing(&self) -> bool {
        true
    }
}

/// Whether the device may try again, and with what.
fn code_of(why: &SpaceRefusal) -> Code {
    match why {
        SpaceRefusal::KeyUnavailable => Code::RetryAfter,
        SpaceRefusal::Chain(ChainRefusal::Corrupt) => Code::BadRequest,
        // The device reads the lists again and signs once more.
        SpaceRefusal::Chain(_)
        | SpaceRefusal::RootExists
        | SpaceRefusal::NoSuchGrant
        | SpaceRefusal::EpochNotNext { .. }
        | SpaceRefusal::EntryBeforeTheLastKey { .. }
        | SpaceRefusal::TeamLogNotRead { .. }
        | SpaceRefusal::TakenOutAfterThePlace { .. } => Code::Conflict,
        SpaceRefusal::TooBig(_)
        | SpaceRefusal::FactsOfAnotherDevice
        | SpaceRefusal::BadSignature
        | SpaceRefusal::CapabilityCannotManage
        | SpaceRefusal::CapabilityPaidByOwner
        | SpaceRefusal::CapNeedsWriteRole
        | SpaceRefusal::CapIsZero
        | SpaceRefusal::KeyIdReused => Code::BadRequest,
        SpaceRefusal::WrongAccount
        | SpaceRefusal::Archived
        | SpaceRefusal::SignerUnknown
        | SpaceRefusal::OnlyClassicKey
        | SpaceRefusal::SignerNotActive
        | SpaceRefusal::MemberNotActive
        | SpaceRefusal::NotAManager { .. }
        | SpaceRefusal::AppMayOnlyRekey { .. }
        | SpaceRefusal::QuorumShort { .. }
        | SpaceRefusal::CreateNotAllowed { .. }
        | SpaceRefusal::PrivateSpaceNeedsFamily
        | SpaceRefusal::AuditLevelNone
        | SpaceRefusal::FirstManagerUnknown
        | SpaceRefusal::GranteeNotAMember
        | SpaceRefusal::GranteeGroupUnknown
        | SpaceRefusal::ExternalIsInternal
        | SpaceRefusal::ExternalSharingForbidden
        | SpaceRefusal::TooManyGrants
        | SpaceRefusal::TooManyCapabilities
        | SpaceRefusal::LastManager
        | SpaceRefusal::EpochExhausted => Code::Forbidden,
    }
}

/// The one message with which an entry of this kind comes.
///
/// An app may be allowed to give a space a new key and nothing else. That is asked by the name of the message, so an
/// entry that lets somebody in must not travel under the name of a new key.
#[must_use]
pub const fn message_of(op: SpaceOpName) -> Verb {
    match op {
        SpaceOpName::Create => Verb::SpaceCreate,
        SpaceOpName::Grant => Verb::GrantSet,
        SpaceOpName::Revoke => Verb::GrantRevoke,
        SpaceOpName::Rekey => Verb::SpaceKeyRotate,
        SpaceOpName::History => Verb::SpaceHistorySet,
    }
}

/// Checks a change and says what it writes.
///
/// # Errors
///
/// See [`Refused`]. Nothing is written then.
pub fn take(order: &Order<'_>, facts: &Facts<'_>, now: Stamp) -> Result<Outcome, Refused> {
    let Order { entry, .. } = *order;
    names_the_same(order, facts)?;
    if let Some(added) = before(entry, facts.space)? {
        return Ok(Outcome::Already(added));
    }
    from_this_account(&entry.op)?;
    let account = Account::new(facts.team, &entry.signer, facts.root, now)?;
    let proposal = verify_entry(entry, &account, facts.signatures, now)?;
    let who = account.signer_facts(entry.signer);
    let who = who.ok_or(SpaceRefusal::SignerUnknown)?;
    let admitted = admit(facts.space, &proposal, &who, &account, now)?;
    names_enough(entry, facts, now)?;
    let actor = Actor {
        account: who.account,
        member: who.member,
    };
    let authority = admitted.authority();
    let mut state = facts.space.clone();
    let effects = apply(&mut state, admitted);
    if !effects.applied {
        // `admit` has just looked at the same list, so this is never reached. Were it reached, a change without its
        // rows would be worse than none.
        return Err(other_entry(facts.space).unwrap_or(Refused::NoSpace));
    }
    let added = Added {
        seq: entry.seq,
        hash: entry.hash,
        time: now,
    };
    let mut writes = vec![Write::Entry {
        added,
        actor,
        authority,
        team: account.team_log(),
    }];
    writes.extend(effects.rows.into_iter().map(|row| match row {
        SpaceDelta::Space(row) => Write::Space(row),
        SpaceDelta::Grant(grant) => Write::Grant(grant),
    }));
    // First the old keys go, then the new ones come: somebody who is let in with less gets nothing back.
    let ended = effects.stop_serving.into_iter();
    writes.extend(ended.map(|stop| Write::DropKeys {
        to: stop.to,
        through: stop.through,
    }));
    let needs = keys::Needs {
        wraps: &effects.wraps,
        links: &effects.chain_wraps,
    };
    let rows = keys::check(order, &needs, &account, facts, now)?;
    writes.extend(rows.into_iter().map(Write::Key));
    Ok(Outcome::Taken(Box::new(Taken {
        added,
        state,
        writes,
        notices: effects.notices,
        obligations: effects.obligations,
    })))
}

/// The message, the entry in it and the credential speak of the same space, the same change and the same person.
///
/// Without this somebody could send the entry of a manager that he found elsewhere, or an entry for one space under the
/// name of another one in which he has more rights.
fn names_the_same(order: &Order<'_>, facts: &Facts<'_>) -> Result<(), Refused> {
    let Order {
        by,
        verb,
        space,
        entry,
        ..
    } = *order;
    if entry.space != space || facts.space.id() != space {
        return Err(Refused::OtherSpace);
    }
    // A space of another account is the same as none. Whoever tries ids learns nothing about them.
    if by.account != facts.space.account() {
        return Err(Refused::NoSpace);
    }
    let op = entry.op.name();
    if message_of(op) != verb {
        return Err(Refused::OtherMessage(op));
    }
    let signer = facts.team.device(&entry.signer);
    let is_his = by.account == facts.team.account()
        && signer.is_some_and(|device| device.member == by.member)
        && match by.with {
            With::Device(device) => device == entry.signer,
            With::App => true,
        };
    if is_his {
        Ok(())
    } else {
        Err(Refused::OtherSigner)
    }
}

/// Whether the entry was taken before.
///
/// # Errors
///
/// The list has another entry at this place, or has not come to it yet.
fn before(entry: &SpaceEntry, list: &SpaceState) -> Result<Option<Added>, Refused> {
    let Some(head) = list.chain_head() else {
        return match entry.op.name() {
            SpaceOpName::Create => Ok(None),
            SpaceOpName::Grant
            | SpaceOpName::Revoke
            | SpaceOpName::Rekey
            | SpaceOpName::History => Err(Refused::NoSpace),
        };
    };
    if let Some(there) = list.chain().get(entry.seq) {
        // The hash in the entry counts only when it is the hash of its bytes.
        if entry.is_intact() && there.hash() == entry.hash {
            return Ok(Some(Added {
                seq: there.seq(),
                hash: there.hash(),
                time: there.at(),
            }));
        }
    } else if entry.prev == head.hash {
        return Ok(None);
    }
    Err(Refused::OtherEntry {
        seq: head.seq,
        hash: head.hash,
    })
}

fn other_entry(list: &SpaceState) -> Option<Refused> {
    list.chain_head().map(|head| Refused::OtherEntry {
        seq: head.seq,
        hash: head.hash,
    })
}

/// Nobody of another account is let in as long as the group cannot see when he leaves that account. The list itself
/// would allow it, so it is asked before the list.
fn from_this_account(op: &SpaceOp) -> Result<(), Refused> {
    match op {
        SpaceOp::Grant { grantee, .. } => match grantee {
            Grantee::External { .. } => Err(Refused::OtherAccount),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => Ok(()),
        },
        // A right that somebody has can always be taken back.
        SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. } => Ok(()),
    }
}

/// Whether a new key names an entry of the space's log after which no honest work is lost.
///
/// Only a new key is asked this. A removal is not, so it works at once, also while nobody can write in the space or the
/// newest key is long out of date.
///
/// It runs in the same step that takes the key. Example: Carol wrote entry 101 and is taken out while the manager's
/// laptop still makes the new key, which names entry 100. A look a second earlier would have said "she may write", and
/// after the key every device would refuse her entry and all that came after it. Here the laptop hears that it has to
/// name entry 101.
fn names_enough(entry: &SpaceEntry, facts: &Facts<'_>, now: Stamp) -> Result<(), Refused> {
    let (after, team_log): (&UpTo, ChainSeq) = match &entry.op {
        SpaceOp::Rekey {
            after, team_log, ..
        } => (after, *team_log),
        SpaceOp::Create { .. }
        | SpaceOp::Grant { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::History { .. } => return Ok(()),
    };
    let teams = [facts.team];
    let writers = Writers::new(facts.space, &teams, now);
    let moves = facts.moves.list.iter().map(|moved| {
        let with_the_key = match writers.with_a_new_key(&moved.author, team_log) {
            Read::Known(with) => with,
            // Every device looks for him in the same lists and refuses his entry.
            Read::NotThere => WithTheKey::Falls,
            Read::NotKnown(_) => return Err(Refused::NotKnown(Missing::Writer)),
        };
        Ok(HeadMove {
            entry: moved.entry,
            with_the_key,
        })
    });
    let list = moves.collect::<Result<Vec<HeadMove>, Refused>>()?;
    let moves = Moves {
        all_from: facts.moves.all_from,
        list: &list,
    };
    may_name(after, facts.space.key_changes(), &moves)?;
    Ok(())
}

/// Whether a new head of the space may be written with this key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOfHead {
    Newest,
    /// Another key counts. The device reads the member list, seals its entry with this key and tries again.
    Other {
        newest: Epoch,
    },
    NoSpace,
}

/// The step that takes a head asks this in the same transaction, after it has compared the head itself. A device whose
/// head is old needs the newer one in any case, and then learns of the key when it reads it.
#[must_use]
pub fn key_of_head(list: &SpaceState, named: Epoch) -> KeyOfHead {
    match list.key_epoch() {
        None => KeyOfHead::NoSpace,
        Some(newest) if newest == named => KeyOfHead::Newest,
        Some(newest) => KeyOfHead::Other { newest },
    }
}

#[cfg(test)]
#[path = "spaces/bed_test.rs"]
mod bed;
#[cfg(test)]
#[path = "spaces_test.rs"]
mod tests;
