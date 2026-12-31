//! How a change of a member list is taken: one signed entry, its wrapped keys, and every row that follows from it.

use std::sync::Arc;

use azlin_regbase::{AccountId, AccountKind, Again, Place, SpaceId};
use azlin_seams::ChainSeq;
use azlin_spaces::{
    admit, apply, verify_entry, AccountView as _, Grantee, SpaceEntry, SpaceKind, SpaceOp,
    SpaceOpName, SpaceRefusal, SpaceState,
};
use azlin_teamlog::TeamState;
use azlin_wire::body::Body as _;
use azlin_wire::head::Header as _;

use super::account::{Account, RootSpace};
use super::ends;
use super::heads::{self, NotEnough};
use super::keys::{self, KeyRefused};
use super::refused::{by_the_rules, Refused};
use super::sent::{self, NotAnEntry};
use super::writes::{self, next_due, next_end};
use super::{lists, message_of, Added, Message, Sent, SpacesReply};
use crate::apply::{settles_to, Applied};
use crate::check::Places;
use crate::dispatch::sync::shares::one_more_space;
use crate::dispatch::team_log::{policy_of, team_now, NoTeam};
use crate::dispatch::{account_takes, Entry, Halt, Stopped};
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::space_rows::{SpaceFact, SpaceRowKey, SpaceRowOf, Took};
use crate::store::{Change, RegistryRead};

/// Why a change ends early.
pub(super) enum Stop {
    Refused(Refused),
    /// The store did not answer, or its rows contradict each other.
    Failed(ApplyError),
}

impl From<Refused> for Stop {
    fn from(why: Refused) -> Stop {
        Stop::Refused(why)
    }
}

impl From<NotAnEntry> for Stop {
    fn from(why: NotAnEntry) -> Stop {
        Stop::Refused(why.into())
    }
}

impl From<ApplyError> for Stop {
    fn from(why: ApplyError) -> Stop {
        Stop::Failed(why)
    }
}

/// The account takes no change now.
impl From<Halt> for Stop {
    fn from(why: Halt) -> Stop {
        match why {
            Halt::Stopped(Stopped::Account(says)) => Stop::Refused(Refused::Account(says)),
            Halt::Stopped(Stopped::NoSuchAccount) => Stop::Refused(Refused::NoTeam),
            // Other orders hear these three.
            Halt::Stopped(
                Stopped::AnotherKeyIsActive | Stopped::Contradiction(_) | Stopped::TimeNotAgreed,
            ) => broken("an_account_that_says_something_else"),
            Halt::Failed(why) => failed(why),
        }
    }
}

impl From<NotEnough> for Stop {
    fn from(why: NotEnough) -> Stop {
        match why {
            NotEnough::Refused(why) => Stop::Refused(why),
            NotEnough::Failed(why) => failed(why),
        }
    }
}

pub(super) fn failed(why: StoreError) -> Stop {
    Stop::Failed(why.into())
}

/// One change of a member list, with everything that follows from it.
pub(super) fn take(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    sent: &Sent,
) -> Result<Applied<SpacesReply>, Stop> {
    let checks = entry.checks;
    let (account, space) = (sent.account, sent.space);
    let signed = read(sent)?;

    let log = LogOf::Space(space);
    let before = view.log_mark(&account, &log).map_err(failed)?;
    let list = match &before {
        Some(mark) => lists::list_at(view, checks.spaces, &space, mark).map_err(failed)?,
        None => Arc::new(SpaceState::new(space, account)),
    };
    // As long as the servers are not sure of the time, this is before the end of each open wait of the list. A stop then stands before the end of
    // what it stops, for everybody who reads the list later.
    let until = settles_to(view, entry.ctx.now).map_err(failed)?;
    let now = entry.ctx.time_in_log(next_end(&list, until));
    // A device that sends again because the answer got lost hears that the entry stands there, also when the account takes no change any more.
    if let Some(added) = stands_there(&signed, &list)? {
        return Ok(Applied::nothing(SpacesReply::Added(added)));
    }
    account_takes(view, &account, sent.message.needs_when_new(), now)?;
    from_this_account(&signed.text.op)?;
    if let SpaceOp::Create { kind, .. } = &signed.text.op {
        may_begin(view, &account, &space, *kind)?;
    }

    let team = team_now(view, checks.teams, &account, now).map_err(|why| match why {
        NoTeam::NotBegun => Stop::Refused(Refused::NoTeam),
        NoTeam::Unreadable(why) => failed(why),
    })?;
    let root = view.space_row(&account, &SpaceRowKey::Root);
    let root = match root.map_err(failed)? {
        Some(_) => RootSpace::There,
        None => RootSpace::NotYet,
    };
    let signer = signed.text.signer;
    let policy = match team.device(&signer) {
        Some(device) => policy_of(&team, &device.member, now),
        // Nobody knows the signer, so the entry is refused before a rule asks for his policy.
        None => team.policy().clone(),
    };
    let people = Account::new(view, &team, checks.passkeys, policy, root, now)
        .map_err(|_| Refused::NoTeam)?;
    let places = Places {
        team: newest_place_of(&team),
        space: list.chain_head().map(|head| Place {
            seq: head.seq,
            hash: head.hash,
            restores: team.tip().epoch(),
        }),
    };
    // An entry says after which restore of the storage it was written, and the list goes on from there. Whoever could name one that never was
    // would lift the list above every honest entry, and nobody could take him out of the space any more.
    if signed.text.epoch != team.tip().epoch() {
        return Err(Refused::ReadOn(places).into());
    }
    // A rule that hears "not known" refuses. When the store was the reason, it is no refusal: another server may have read the row.
    let refused = |why: SpaceRefusal| match people.failure() {
        Some(why) => failed(why),
        None => Stop::Refused(by_the_rules(&why, places)),
    };
    let proposal = verify_entry(&signed, &people, checks.signatures, now).map_err(refused)?;
    let who = people.signer_facts(signer);
    let who = who.ok_or(SpaceRefusal::SignerUnknown).map_err(refused)?;
    let admitted = admit(&list, &proposal, &who, &people, now).map_err(refused)?;
    heads::names_enough(view, &list, &team, &signed.text, now)?;

    let judged = admitted.judged();
    if judged.counts_from > now {
        entry.ctx.waits_begin().map_err(Refused::from)?;
    }
    let mut state = SpaceState::clone(&list);
    let effects = apply(&mut state, admitted);
    if !effects.applied {
        return Err(broken("admitted_entry_not_applied"));
    }
    let by = ends::Now {
        list: &state,
        team: &team,
        places,
        now,
        group: entry.ctx.group,
        signatures: checks.signatures,
    };
    let table = ends::check(view, &by, &signed.text.op, &sent.change)?;
    let team_keys = team
        .keys_now(now)
        .map_err(|_| broken("team_not_read_so_far"))?;
    let newest = state
        .key_epoch()
        .ok_or_else(|| broken("space_without_a_key"))?;
    let keys = sent.change.keys.as_slice();
    let keys = keys::check(&state, &signer, keys, &effects, newest, &team, &team_keys);
    let keys = keys.map_err(|why| match why {
        // The laptop made the key at 23:59, and Bob's time in the group ended at midnight. No entry says so, and it could not know it.
        KeyRefused::NotAnyMore(_) => Refused::ReadOn(places),
        // Reading on does not change what the envelope says.
        why @ KeyRefused::Envelope(_) => Refused::Key(why),
        // Whoever has read the newest entry of the team log knows for whom he makes a key. Everybody else reads on first: Bob may have a new
        // key of his own since then.
        why if places.team == Some(signed.text.team) => Refused::Key(why),
        KeyRefused::NotThere { .. }
        | KeyRefused::NotNeeded { .. }
        | KeyRefused::OfSomethingElse { .. }
        | KeyRefused::NobodyOpens { .. }
        | KeyRefused::NoPublicKey(_) => Refused::ReadOn(places),
    })?;

    let whole = sent.change.entry.encode();
    let row = EntryRow {
        account,
        key: EntryKey {
            log,
            seq: signed.text.seq,
        },
        time: now,
        hash: signed.hash,
        entry: whole.map_err(|_| NotAnEntry::Text)?,
    };
    let mark = LogMark::after(before.as_ref(), &row, next_due(&state));
    let added = Added {
        seq: row.key.seq,
        hash: row.hash,
        time: now,
        again: Again::Now,
    };
    let mut changes = writes::follows(view, &state, &effects)?;
    if let SpaceOp::Create { .. } = &signed.text.op {
        let counted = one_more_space(view, account, who.member).map_err(failed)?;
        changes.extend(counted.map_err(Refused::from)?);
    }
    let put = |fact| Change::PutSpaceRow(SpaceRowOf { account, fact });
    if let SpaceOp::Create {
        kind: SpaceKind::Root,
        ..
    } = &signed.text.op
    {
        changes.push(put(SpaceFact::Root(space)));
    }
    changes.push(Change::AddEntry(row));
    changes.push(Change::PutLogMark(mark.clone()));
    let took = Took {
        entry: signed.text.seq,
        judged,
    };
    changes.push(put(SpaceFact::Took(space, took)));
    // The old keys of somebody who is let in with less went before, and he gets back only what comes with this change.
    changes.extend(keys.into_iter().map(|key| put(SpaceFact::Key(space, key))));
    changes.extend(table);
    checks.spaces.keep(&mark, Arc::new(state));
    Ok(Applied {
        changes,
        // They follow from the rows (`events::from_changes`).
        events: Vec::new(),
        effects: Vec::new(),
        reply: SpacesReply::Added(added),
    })
}

pub(super) fn broken(name: &'static str) -> Stop {
    Stop::Failed(Invariant::new(name).into())
}

/// The newest entry of the team log.
fn newest_place_of(team: &TeamState) -> Option<Place> {
    team.head().map(|head| Place {
        seq: head.seq,
        hash: head.hash,
        restores: team.tip().epoch(),
    })
}

/// The entry in the message ([`Sent::entry`]).
pub(super) fn read(sent: &Sent) -> Result<SpaceEntry, Refused> {
    sent.change.check().map_err(|_| NotAnEntry::Text)?;
    let signed = sent::read(&sent.change.entry)?;
    names_the_same(&signed, &sent.space, sent.message)?;
    Ok(signed)
}

/// The message and the entry in it speak of the same space and of the same change.
///
/// Without this somebody could send the entry for one space under the name of another one in which he has more rights.
fn names_the_same(entry: &SpaceEntry, space: &SpaceId, message: Message) -> Result<(), Refused> {
    if entry.text.space != *space {
        return Err(Refused::OtherSpace);
    }
    let op = entry.text.op.name();
    if message_of(op) == message {
        Ok(())
    } else {
        Err(Refused::OtherMessage)
    }
}

/// Whether the entry was taken before.
///
/// # Errors
///
/// The list has another entry at this place, or has not come to it yet.
fn stands_there(entry: &SpaceEntry, list: &SpaceState) -> Result<Option<Added>, Refused> {
    use azlin_chain::ChainEntry as _;

    let Some(head) = list.chain_head() else {
        return match entry.text.op.name() {
            SpaceOpName::Create => Ok(None),
            SpaceOpName::Grant
            | SpaceOpName::Revoke
            | SpaceOpName::Rekey
            | SpaceOpName::History
            | SpaceOpName::Keep
            | SpaceOpName::RequestSet
            | SpaceOpName::RequestEnd
            | SpaceOpName::LogEndAdd
            | SpaceOpName::Stop => Err(Refused::NoSpace),
        };
    };
    if let Some(there) = list.chain().get(entry.text.seq) {
        if there.hash() == entry.hash {
            return Ok(Some(Added {
                seq: there.seq(),
                hash: there.hash(),
                time: there.at(),
                again: Again::Already,
            }));
        }
    } else if entry.text.prev == head.hash {
        return Ok(None);
    }
    Err(Refused::NotNewest {
        seq: head.seq,
        hash: head.hash,
    })
}

/// Nobody of another account is let in as long as the group cannot see when he leaves that account. The list itself would allow it, so it is asked
/// before the list.
fn from_this_account(op: &SpaceOp) -> Result<(), Refused> {
    match op {
        SpaceOp::Grant { to, .. } => match to.grantee() {
            Grantee::External { .. } => Err(Refused::OtherAccount),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => Ok(()),
        },
        // A right that somebody has can always be taken back.
        SpaceOp::Create { .. }
        | SpaceOp::Revoke { .. }
        | SpaceOp::Rekey { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestSet(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => Ok(()),
    }
}

/// Whether the account may begin a space with this number and of this kind.
///
/// That a private space needs a family is asked here and not in the rules of the list. An account can change its kind, and whoever reads the list
/// years later cannot know which one it had on that day.
fn may_begin(
    view: &impl RegistryRead,
    account: &AccountId,
    space: &SpaceId,
    kind: SpaceKind,
) -> Result<(), Stop> {
    if view.space_owner(space).map_err(failed)?.is_some() {
        return Err(Refused::NumberTaken.into());
    }
    match kind {
        SpaceKind::PrivateMember => {}
        SpaceKind::Root
        | SpaceKind::Shared
        | SpaceKind::Team
        | SpaceKind::Inbox
        | SpaceKind::Conversation
        | SpaceKind::SystemAudit => return Ok(()),
    }
    let row = view.account(account).map_err(failed)?;
    let row = row.ok_or_else(|| broken("space_without_an_account"))?;
    match row.kind {
        AccountKind::Family => Ok(()),
        AccountKind::Personal | AccountKind::Team | AccountKind::Business => {
            Err(Refused::NotAFamily.into())
        }
    }
}
