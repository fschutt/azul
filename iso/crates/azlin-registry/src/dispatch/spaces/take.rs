//! How a change of a member list is taken: one signed entry, its wrapped keys, and every row that follows from it.

use std::sync::Arc;

use azlin_regbase::{AccountId, AccountKind, Again, Place, SpaceId};
use azlin_seams::ChainSeq;
use azlin_spaces::{
    admit, apply, verify_entry, AccountView as _, Grantee, Judged, SpaceDelta, SpaceEffects, SpaceEntry,
    SpaceKind, SpaceNotice, SpaceOp, SpaceOpName, SpaceRefusal, SpaceState, StopServing,
};
use azlin_teamlog::TeamState;
use azlin_wire::head::Header as _;
use azlin_wire::values::Setting;
use azlin_wire::verbs::SpaceChange;

use super::account::{Account, RootSpace};
use super::heads::{self, NotEnough};
use super::keys::{self, Needs};
use super::refused::{told, Refused};
use super::sent::{self, NotAnEntry};
use super::{lists, message_of, Added, Sent, SpacesReply};
use crate::apply::{Applied, ApplyCtx};
use crate::check::Places;
use crate::dispatch::team_log::{team_now, NoTeam};
use crate::dispatch::{Entry, Kind};
use crate::entries::{EntryKey, EntryRow, LogMark, LogOf};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::space_rows::{
    each_space_row, Droppable, Further, KeyFor, KeyRow, SpaceFact, SpacePart, SpaceRowKey,
    SpaceRowOf, Took,
};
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

impl From<NotEnough> for Stop {
    fn from(why: NotEnough) -> Stop {
        match why {
            NotEnough::Refused(why) => Stop::Refused(why),
            NotEnough::Failed(why) => failed(why),
        }
    }
}

fn failed(why: StoreError) -> Stop {
    Stop::Failed(why.into())
}

/// One change of a member list, with everything that follows from it.
pub(super) fn take(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    sent: &Sent,
    message: Kind,
) -> Result<Applied<SpacesReply>, Stop> {
    let ApplyCtx { now, .. } = entry.ctx;
    let checks = entry.checks;
    let (account, space) = (sent.account, sent.space);
    let signed = sent::read(&sent.change.entry)?;
    names_the_same(&signed, &space, message)?;

    let log = LogOf::Space(space);
    let before = view.log_mark(&account, &log).map_err(failed)?;
    let list = match &before {
        Some(mark) => lists::list_at(view, checks.spaces, &space, mark).map_err(failed)?,
        None => Arc::new(SpaceState::new(space, account)),
    };
    if let Some(added) = stands_there(&signed, &list)? {
        return Ok(Applied::nothing(SpacesReply::Added(added)));
    }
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
    let people = Account::new(view, &team, &signer, root, now).map_err(|_| Refused::NoTeam)?;
    let places = Places {
        team: newest_place_of(&team),
        space: list.chain_head().map(|head| Place {
            seq: head.seq,
            hash: head.hash,
            restores: list.chain().epoch(),
        }),
    };
    // A rule that hears "not known" refuses. When the store was the reason, it is no refusal: another server may have read the row.
    let refused = |why: SpaceRefusal| match people.failure() {
        Some(why) => failed(why),
        None => Stop::Refused(told(&why, places)),
    };
    let proposal = verify_entry(&signed, &people, checks.signatures, now).map_err(refused)?;
    let who = people.signer_facts(signer);
    let who = who.ok_or(SpaceRefusal::SignerUnknown).map_err(refused)?;
    let admitted = admit(&list, &proposal, &who, &people, now).map_err(refused)?;
    takes_no_tables(&sent.change)?;
    heads::names_enough(view, &list, &team, &signed.text, now)?;

    let judged = admitted.judged();
    let mut state = SpaceState::clone(&list);
    let effects = apply(&mut state, admitted);
    if !effects.applied {
        return Err(broken("admitted_entry_not_applied"));
    }
    let team_keys = team.keys_now(now).map_err(|_| broken("team_not_read_so_far"))?;
    let needs = Needs {
        wraps: &effects.wraps,
        links: &effects.chain_wraps,
    };
    let gets_keys = |to: &Grantee| people.gets_keys(to);
    let keys = keys::check(
        space,
        sent.change.keys.as_slice(),
        &needs,
        gets_keys,
        &team_keys,
    );
    let keys = keys.map_err(|why| {
        // Whoever has read the newest entry of the team log knows for whom he makes a key. Everybody else reads on first: Bob may have a new
        // key of his own since then.
        if places.team == Some(signed.text.team) {
            Refused::Key(why)
        } else {
            Refused::ReadOn(places)
        }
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
    let due = state.waiting().map(|waiting| waiting.counts_from).min();
    let mark = LogMark::after(before.as_ref(), &row, due);
    let took = Took {
        entry: signed.text.seq,
        judged,
    };
    let added = Added {
        seq: row.key.seq,
        hash: row.hash,
        time: now,
        again: Again::Now,
    };
    let changes = changes(
        view,
        &state,
        Written {
            row,
            mark: mark.clone(),
            took,
            keys,
        },
        &effects,
    )?;
    let events = events(&entry.ctx, account, &effects);
    checks.spaces.keep(&mark, Arc::new(state));
    Ok(Applied {
        changes,
        events,
        effects: Vec::new(),
        reply: SpacesReply::Added(added),
    })
}

fn broken(name: &'static str) -> Stop {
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

/// The message and the entry in it speak of the same space and of the same change.
///
/// Without this somebody could send the entry for one space under the name of another one in which he has more rights.
fn names_the_same(entry: &SpaceEntry, space: &SpaceId, message: Kind) -> Result<(), Refused> {
    if entry.text.space != *space {
        return Err(Refused::OtherSpace);
    }
    let op = entry.text.op.name();
    if message_of(op) == Some(message) {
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
        AccountKind::Personal | AccountKind::Team | AccountKind::Business => Err(Refused::NotAFamily.into()),
    }
}

/// The tables that can come with a new key have no place to lie in yet. They are not dropped without a word: the entry names their hashes, and
/// every device would ask for them.
fn takes_no_tables(change: &SpaceChange) -> Result<(), Refused> {
    match (&change.ends, &change.guests) {
        (Setting::Unset, Setting::Unset) => Ok(()),
        (Setting::Is(_), _) | (_, Setting::Is(_)) => Err(Refused::TablesNotTaken),
    }
}

/// The rows that every change of a member list has.
struct Written {
    row: EntryRow,
    mark: LogMark,
    took: Took,
    keys: Vec<KeyRow>,
}

/// Everything that a change writes. The row that says what the space is comes first, because the store takes no other row of a new space before
/// it.
fn changes(
    view: &impl RegistryRead,
    state: &SpaceState,
    written: Written,
    effects: &SpaceEffects,
) -> Result<Vec<Change>, Stop> {
    let (account, space) = (state.account(), state.id());
    let put = |fact| Change::PutSpaceRow(SpaceRowOf { account, fact });
    let now = state.row().ok_or_else(|| broken("space_without_a_row"))?;
    let kind = now.kind;
    let mut changes = vec![put(SpaceFact::Now(now))];
    if kind == SpaceKind::Root && written.row.key.seq == ChainSeq::MIN {
        changes.push(put(SpaceFact::Root(space)));
    }
    changes.push(Change::AddEntry(written.row));
    changes.push(Change::PutLogMark(written.mark));
    changes.push(put(SpaceFact::Took(space, written.took)));
    for row in &effects.rows {
        match row {
            SpaceDelta::Grant(grant) => {
                changes.push(put(SpaceFact::Grant(space, grant.clone())));
            }
            // Whoever works the list out again has to know how it ended.
            SpaceDelta::WaitingOver { place, how } => {
                let took = lists::took(view, &account, &space, place.seq).map_err(failed)?;
                let judged = Judged {
                    wait: Some(*how),
                    ..took.judged
                };
                changes.push(put(SpaceFact::Took(space, Took { judged, ..took })));
            }
            // It is the first of these rows already.
            SpaceDelta::Space(_)
            // The state of the list has them, and nobody asks for them without it.
            | SpaceDelta::Request(_)
            | SpaceDelta::LogEnd(_)
            | SpaceDelta::Waiting(_) => {}
        }
    }
    // First the old keys go, then the new ones come: somebody who is let in with less gets nothing back.
    for stop in &effects.stop_serving {
        changes.extend(keys_that_go(view, &account, &space, stop).map_err(failed)?);
    }
    let keys = written.keys.into_iter();
    changes.extend(keys.map(|key| put(SpaceFact::Key(space, key))));
    Ok(changes)
}

/// The keys that somebody gets no more.
fn keys_that_go(
    view: &impl RegistryRead,
    account: &AccountId,
    space: &SpaceId,
    stop: &StopServing,
) -> Result<Vec<Change>, StoreError> {
    let to = KeyFor::Somebody(stop.to);
    let mut changes = Vec::new();
    let from = SpaceRowKey::Of(*space, SpacePart::first_key(to));
    each_space_row(view, account, from, |row| {
        let SpaceRowKey::Of(of, SpacePart::Key { to: whose, place }) = row.key() else {
            return Ok(Further::Enough);
        };
        if of != *space || whose != to || place.epoch > stop.through {
            return Ok::<Further, StoreError>(Further::Enough);
        }
        changes.push(Change::DropSpaceRow {
            account: *account,
            space: *space,
            which: Droppable::Key { to, place },
        });
        Ok(Further::Yes)
    })?;
    Ok(changes)
}

/// What the devices hear.
fn events(ctx: &ApplyCtx, account: AccountId, effects: &SpaceEffects) -> Vec<DerivedEvent> {
    let event = |kind, subject, audience| DerivedEvent {
        kind,
        account,
        subject,
        audience,
        index: ctx.index,
    };
    // Whoever may not read the space is left out by the server that he listens to.
    let readers = Audience::AllDevicesOfAccount;
    let mut events: Vec<DerivedEvent> = effects
        .notices
        .iter()
        .map(|notice| match *notice {
            SpaceNotice::LogAppended { space, op: _ } => event(
                EventKind::LogAppended,
                EventSubject::Space(space),
                readers,
            ),
            SpaceNotice::KeyEpoch { space, epoch } => event(
                EventKind::KeyEpoch,
                EventSubject::SpaceKey { space, epoch },
                readers,
            ),
        })
        .collect();
    // Whoever is out is no reader any more, and his devices have to hear that they are to forget the space.
    let spaces = effects.notices.iter().find_map(|notice| match *notice {
        SpaceNotice::LogAppended { space, op: _ } => Some(space),
        SpaceNotice::KeyEpoch { .. } => None,
    });
    let out = effects.stop_serving.iter().filter_map(|stop| match stop.to {
        Grantee::Member(member) => Some(member),
        Grantee::External { .. } | Grantee::Group(_) | Grantee::Capability(_) => None,
    });
    events.extend(spaces.into_iter().flat_map(|space| {
        out.clone().map(move |member| {
            event(
                EventKind::Revoked,
                EventSubject::Space(space),
                Audience::MemberDevices(member),
            )
        })
    }));
    events
}
