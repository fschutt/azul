//! `link_update` and `link_revoke`.

use std::collections::BTreeSet;

use azlin_contract::native::Right;
use azlin_links::{
    pause, repoint, revoke, rotate_to, unpause, update_all, Actor, Changed, Counters, KeyBound,
    LinkRecord, OptionName, PausedBy, PublicLinkId, Turn, UpdateRefusal,
};
use azlin_links::{Change as OptionChange, RotationReason};
use azlin_regbase::{AccountId, Again, LeaderTime};
use azlin_wire::ids::LinkRevision;
use azlin_wire::values::{List, Setting, Switch};
use azlin_wire::verbs::{
    LinkChange, LinkChanges, LinkEnded, LinkGrants, LinkParts, LinkRevokeAnswer, LinkUpdateAnswer,
    LinkUpdated, LinkUpdating,
};

use super::files::Files;
use super::look::{self, UnderId};
use super::make::{bounds, is_free, pair, policy, put, stays_inside};
use super::{
    contradicting, mark, named, stored, unwritten, Body, Done, End, LinksReply, NoLink, Stop,
    Update, When,
};
use crate::apply::Applied;
use crate::check::{Known, Reach};
use crate::dispatch::Entry;
use crate::said::Said;
use crate::share_rows::forms::Named;
use crate::share_rows::{forms, record, LinkNow, NameNow, Replaced, ShareFact, SharedId};
use crate::store::RegistryRead;

impl Body {
    fn changes(&self) -> Result<&LinkChanges, NoLink> {
        match self {
            Body::Changes(said) => Ok(said.header()),
            Body::None | Body::Grants(_) | Body::Parts(_) => Err(NoLink::BadForm),
        }
    }

    fn grants(&self) -> Result<&LinkGrants, NoLink> {
        match self {
            Body::Grants(said) => Ok(said.header()),
            Body::None | Body::Changes(_) | Body::Parts(_) => Err(NoLink::BadForm),
        }
    }

    fn parts(&self) -> Result<&LinkParts, NoLink> {
        match self {
            Body::Parts(said) => Ok(said.header()),
            Body::None | Body::Changes(_) | Body::Grants(_) => Err(NoLink::BadForm),
        }
    }

    fn bytes(&self) -> &[u8] {
        match self {
            Body::None => &[],
            Body::Changes(said) => said.bytes(),
            Body::Grants(said) => said.bytes(),
            Body::Parts(said) => said.bytes(),
        }
    }
}

/// What a change leaves behind, besides the record of libs/links.
struct New {
    names: Named,
    parts: LinkParts,
    rows: Vec<ShareFact>,
}

pub(super) fn update(view: &impl RegistryRead, entry: &Entry<'_>, cmd: &Update) -> Done {
    let ask = cmd.ask.header();
    let asked = mark(&cmd.by, &[cmd.ask.bytes(), cmd.body.bytes()]);
    let row = match look::under_id(view, &cmd.account, &ask.link)? {
        Some(UnderId::Link(row)) => *row,
        Some(UnderId::Replaced(old)) => return rotated_before(view, entry, cmd, &old),
        None => return Err(NoLink::NoSuchLink.into()),
    };
    let actor = actor(view, entry, &cmd.account, &cmd.by, &row)?;
    match row.changed.turn(ask.seen.get(), &asked) {
        Turn::Do => {}
        Turn::Already => {
            return Ok(Applied::nothing(updated(LinkUpdated::Now {
                again: Again::Already,
                forced: List::new(Vec::new()).ok_or(NoLink::BadForm)?,
                changed: after(ask.seen)?,
            })?))
        }
        Turn::Behind { changed } => return Err(NoLink::ChangedSince { changed }.into()),
    }
    let now = entry.ctx.now;
    let mut record = look::record_of(view, entry.checks.teams, &cmd.account, &row, now)?;
    let new = change(view, entry, cmd, &row, &mut record, &actor)?;

    let mut changed = row.changed.clone();
    changed.made(ask.seen.get(), asked);
    let (pauses, resumed) = match ask.change {
        // Only what its people said stands in the row. That a lock or the operator stops it too is looked up each time ([`look::record_of`]): if it
        // came into the row here, the link would stay closed when the operator has opened it again.
        LinkUpdating::Resume => (row.pauses.without(PausedBy::Owner), now),
        LinkUpdating::Pause => (row.pauses.with(PausedBy::Owner), row.resumed),
        LinkUpdating::Options
        | LinkUpdating::Audience { .. }
        | LinkUpdating::Repoint { .. }
        | LinkUpdating::Rotate { .. } => (row.pauses, row.resumed),
    };
    let link = *record.id();
    let next = LinkNow {
        what: Said::new(forms::what_of(record.row(), new.names)?).map_err(|_| NoLink::BadForm)?,
        parts: Said::new(new.parts).map_err(|_| NoLink::BadForm)?,
        keyed: record.keyed_at(),
        pauses,
        resumed,
        changed,
        ..row.clone()
    };
    let mut facts = new.rows;
    facts.extend(names(view, &cmd.account, &row, &next)?);
    let again = Again::Now;
    let changed = after(ask.seen)?;
    let outcome = if link == ask.link {
        LinkUpdated::Now {
            again,
            forced: List::new(Vec::new()).ok_or(NoLink::BadForm)?,
            changed,
        }
    } else {
        LinkUpdated::Rotated { again, changed }
    };
    let mut files = Files::default();
    files.lets_go(&row);
    files.opens(
        next.space(),
        &next.what.header().manifest,
        next.parts.header().grants.as_slice(),
    );
    let mut changes = files.changes(view, cmd.account)?;
    facts.push(ShareFact::Link(next));
    changes.extend(facts.into_iter().map(|fact| put(cmd.account, fact)));
    Ok(Applied {
        changes,
        ..Applied::nothing(updated(outcome)?)
    })
}

/// The number that the next change names.
fn after(seen: LinkRevision) -> Result<LinkRevision, NoLink> {
    seen.next().ok_or(NoLink::BadForm)
}

fn updated(outcome: LinkUpdated) -> Result<LinksReply, Stop> {
    let answer = Said::new(LinkUpdateAnswer { outcome }).map_err(unwritten)?;
    Ok(LinksReply::Updated(answer))
}

fn says(outcome: LinkUpdated) -> Stop {
    match updated(outcome) {
        Ok(reply) => Stop::Says(Box::new(reply)),
        Err(why) => why,
    }
}

/// A message about a link that has a new id by now. It gets an answer only when it is the message that gave the link this id: the device did
/// not hear that it is done.
fn rotated_before(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &Update,
    old: &Replaced,
) -> Done {
    let ask = cmd.ask.header();
    let asked = mark(&cmd.by, &[cmd.ask.bytes(), cmd.body.bytes()]);
    let same_id = match &ask.change {
        LinkUpdating::Rotate { to, .. } => *to == old.to,
        LinkUpdating::Options
        | LinkUpdating::Audience { .. }
        | LinkUpdating::Repoint { .. }
        | LinkUpdating::Pause
        | LinkUpdating::Resume => false,
    };
    if !same_id {
        return Err(NoLink::NoSuchLink.into());
    }
    let Some(UnderId::Link(row)) = look::under_id(view, &cmd.account, &old.to)? else {
        return Err(NoLink::NoSuchLink.into());
    };
    actor(view, entry, &cmd.account, &cmd.by, &row)?;
    match row.changed.turn(ask.seen.get(), &asked) {
        Turn::Already => Ok(Applied::nothing(updated(LinkUpdated::Rotated {
            again: Again::Already,
            changed: after(ask.seen)?,
        })?)),
        Turn::Do | Turn::Behind { .. } => Err(NoLink::NoSuchLink.into()),
    }
}

/// Who changes the link, in the words of libs/links, which say whether he may.
///
/// The row names the one who made the link and not his account, because a guest makes none. A guest with the same number of a person would pass
/// for him, and every account draws its numbers itself. So a guest changes a link only as somebody who manages the space or writes there.
fn actor(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    by: &Known,
    row: &LinkNow,
) -> Result<Actor, Stop> {
    let (teams, now) = (entry.checks.teams, entry.ctx.now);
    let has = |right| look::has(view, teams, by, right, row.space(), now);
    let (reads, write) = (has(Right::Read)?, has(Right::Change)?);
    let manage = look::may_change(view, teams, by, &row.link(), now)?;
    if !(reads || write || manage) {
        return Err(NoLink::NoSuchLink.into());
    }
    let at_home = by.who.account == *account;
    if !at_home && !manage && by.who.member == row.by {
        return Err(NoLink::NotAllowed.into());
    }
    Ok(Actor::Member {
        member: by.who.member,
        write,
        manage,
    })
}

/// Makes the change in the record, or says why not.
fn change(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &Update,
    row: &LinkNow,
    record: &mut LinkRecord,
    actor: &Actor,
) -> Result<New, Stop> {
    let When { now, .. } = When::of(entry);
    let (account, space) = (&cmd.account, row.space());
    let rules = policy(view, entry.checks.teams, account, &row.by, now)?;
    let bounds = bounds(&rules);
    let mut new = New {
        names: Named {
            manifest: row.what.header().manifest.clone(),
            request: row.what.header().request.clone(),
        },
        parts: row.parts.header().clone(),
        rows: Vec::new(),
    };
    match &cmd.ask.header().change {
        LinkUpdating::Options => {
            let changes = cmd.body.changes()?.changes.as_slice();
            let each = changes
                .iter()
                .map(forms::change)
                .collect::<Result<Vec<_>, _>>()?;
            update_all(record, each, actor, &bounds, now).map_err(refused)?;
            for change in changes {
                if let LinkChange::Request { to } = change {
                    let paired = pair(view, account, &space, &to.id, &row.link())?;
                    let paired = paired.ok_or_else(|| says(LinkUpdated::HasOne))?;
                    new.rows.push(ShareFact::Request(paired));
                    new.names.request = Setting::Is(to.clone());
                }
            }
            new.parts = forms::parts_of(record.row(), &new.parts)?;
        }
        LinkUpdating::Audience { to } => {
            let to = OptionChange::Audience(forms::audience(to));
            update_all(record, vec![to], actor, &bounds, now).map_err(refused)?;
        }
        LinkUpdating::Repoint { manifest } => {
            let grants = &cmd.body.grants()?.grants;
            repoint(
                record,
                forms::object_ref(manifest)?,
                forms::grants(grants.as_slice())?,
                actor,
            )
            .map_err(refused)?;
            stored(view, *account, space, manifest, grants.as_slice())?;
            new.names.manifest = manifest.clone();
            new.parts.grants = grants.clone();
        }
        LinkUpdating::Rotate {
            to,
            kind,
            subfolders,
            audience,
            manifest,
            request,
            title,
            message,
        } => {
            let parts = cmd.body.parts()?;
            if view.share_owner(&SharedId::Link(*to))?.is_some() {
                return Err(says(LinkUpdated::IdTaken));
            }
            let bound = KeyBound {
                audience: forms::audience(audience),
                kind: forms::kind(*kind),
                subfolders: *subfolders == Switch::On,
                manifest_object: forms::object_ref(manifest)?,
                grants: forms::grants(parts.grants.as_slice())?,
                opaque_record: forms::password(&parts.password)?,
                wraps: forms::wraps(parts.wraps.as_slice())?,
                request: match request {
                    Setting::Is(request) => Some(forms::request(&request.id)),
                    Setting::Unset => None,
                },
                title: forms::title(title)?,
                message: forms::message(message)?,
            };
            rotate_to(record, *to, bound, actor, &bounds, now).map_err(refused)?;
            stored(view, *account, space, manifest, parts.grants.as_slice())?;
            if let Setting::Is(request) = request {
                let paired = pair(view, account, &space, &request.id, to)?;
                let paired = paired.ok_or_else(|| says(LinkUpdated::HasOne))?;
                new.rows.push(ShareFact::Request(paired));
            }
            new.rows.push(ShareFact::Replaced(Replaced {
                link: row.link(),
                to: *to,
                at: now,
            }));
            // the key of the request is sealed with the key of the link, so it comes anew with it, like the parts
            new.names = Named {
                manifest: manifest.clone(),
                request: request.clone(),
            };
            new.parts = parts.clone();
        }
        LinkUpdating::Pause => {
            pause(record, actor).map_err(refused)?;
        }
        LinkUpdating::Resume => {
            unpause(record, actor).map_err(refused)?;
        }
    }
    // Only a change that says for whom the link is meets this rule. An account that began to share only inside yesterday can still pause the
    // links that it has.
    if says_for_whom(cmd)? && !stays_inside(view, account, &record.options().audience, &rules)? {
        return Err(forbids(vec![OptionName::Audience]));
    }
    Ok(new)
}

/// Whether the change says for whom the link is.
fn says_for_whom(cmd: &Update) -> Result<bool, NoLink> {
    Ok(match &cmd.ask.header().change {
        LinkUpdating::Audience { .. } | LinkUpdating::Rotate { .. } => true,
        LinkUpdating::Options => {
            let changes = cmd.body.changes()?.changes.as_slice();
            changes
                .iter()
                .any(|change| matches!(change, LinkChange::Person { .. }))
        }
        LinkUpdating::Repoint { .. } | LinkUpdating::Pause | LinkUpdating::Resume => false,
    })
}

/// What libs/links refuses, in the words of the answer.
fn refused(why: UpdateRefusal) -> Stop {
    match why {
        UpdateRefusal::NotPermitted => NoLink::NotAllowed.into(),
        UpdateRefusal::Revoked => says(LinkUpdated::Over),
        UpdateRefusal::Frozen(by) => says(LinkUpdated::Frozen {
            by: forms::paused_by(by),
        }),
        UpdateRefusal::RotationRequired(reason) => {
            let option = match reason {
                RotationReason::Audience | RotationReason::WrapRemoved => OptionName::Audience,
                RotationReason::Password => OptionName::Password,
                RotationReason::Kind | RotationReason::Grants => OptionName::Kind,
                RotationReason::Subfolders => OptionName::Subfolders,
            };
            match named([option]) {
                Some(options) => says(LinkUpdated::NeedsNewKey { options }),
                None => NoLink::BadForm.into(),
            }
        }
        UpdateRefusal::Invalid(why) => match named(contradicting(&why)) {
            Some(options) => says(LinkUpdated::Contradicts { options }),
            None => NoLink::BadForm.into(),
        },
        UpdateRefusal::Policy(found) => {
            forbids(found.iter().flat_map(|one| one.options()).collect())
        }
        UpdateRefusal::NotLive => says(LinkUpdated::NotLive),
        UpdateRefusal::AlreadyPaired | UpdateRefusal::AlreadyWrapped => says(LinkUpdated::HasOne),
        UpdateRefusal::SameId => says(LinkUpdated::IdTaken),
        // neither of the two comes from a message
        UpdateRefusal::NoSuchWrap | UpdateRefusal::Entropy(_) => NoLink::BadForm.into(),
    }
}

fn forbids(options: Vec<OptionName>) -> Stop {
    match named(options) {
        Some(options) => says(LinkUpdated::PolicyForbids { options }),
        None => NoLink::NotAllowed.into(),
    }
}

/// The rows of the readable name, before and after a change.
fn names(
    view: &impl RegistryRead,
    account: &AccountId,
    before: &LinkNow,
    next: &LinkNow,
) -> Result<Vec<ShareFact>, Stop> {
    let slug = |now: &LinkNow| match &now.what.header().options.slug {
        Setting::Is(slug) => Some(slug.clone()),
        Setting::Unset => None,
    };
    let (old, new) = (slug(before), slug(next));
    let same_link = before.link() == next.link();
    if old == new && same_link {
        return Ok(Vec::new());
    }
    let mut rows = Vec::new();
    if let Some(name) = old.filter(|old| Some(old) != new.as_ref()) {
        rows.push(ShareFact::Name(NameNow { name, link: None }));
    }
    if let Some(name) = new {
        if !is_free(view, account, &name, &before.link())? {
            return Err(says(LinkUpdated::SlugTaken));
        }
        rows.push(ShareFact::Name(NameNow {
            name,
            link: Some(next.link()),
        }));
    }
    Ok(rows)
}

// ---- link_revoke ----

pub(super) fn end(view: &impl RegistryRead, entry: &Entry<'_>, cmd: &End) -> Done {
    let mut changes = Vec::new();
    let mut files = Files::default();
    let mut outcomes = Vec::with_capacity(cmd.links.len());
    // a link that stands there twice ends once
    let mut seen = BTreeSet::new();
    for link in &cmd.links {
        let (outcome, row) = end_one(view, entry, cmd, link)?;
        let outcome = match (outcome, seen.insert(*link)) {
            (LinkEnded::Now, false) => LinkEnded::Already,
            (outcome, _) => outcome,
        };
        outcomes.push(outcome);
        if let (LinkEnded::Now, Some(row)) = (outcome, row) {
            files.lets_go(&row);
            changes.push(put(cmd.account, ShareFact::Link(row)));
        }
    }
    changes.extend(files.changes(view, cmd.account)?);
    let outcomes = List::new(outcomes).ok_or(NoLink::BadForm)?;
    let answer = Said::new(LinkRevokeAnswer { outcomes }).map_err(unwritten)?;
    Ok(Applied {
        changes,
        ..Applied::nothing(LinksReply::Ended(answer))
    })
}

fn end_one(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    cmd: &End,
    link: &PublicLinkId,
) -> Result<(LinkEnded, Option<LinkNow>), Stop> {
    let now = entry.ctx.now;
    let Some(UnderId::Link(row)) = look::under_id(view, &cmd.account, link)? else {
        return Ok((LinkEnded::NotThere, None));
    };
    let who = cmd.by.who;
    let made_it = who.account == cmd.account && who.member == row.by;
    // Whoever made a link ends it also when he may not read in the space any more: it takes a right away and gives none. That is for the devices of
    // people. An app can have a credential for the photos alone, and with it it ends no link that it made into another space.
    let actor = if made_it && cmd.by.reach == Reach::AllOfThePerson {
        Actor::Member {
            member: who.member,
            write: false,
            manage: false,
        }
    } else {
        match actor(view, entry, &cmd.account, &cmd.by, &row) {
            Ok(actor) => actor,
            Err(Stop::No(NoLink::NoSuchLink)) => return Ok((LinkEnded::NotThere, None)),
            Err(Stop::No(NoLink::NotAllowed)) => return Ok((LinkEnded::NotAllowed, None)),
            Err(why) => return Err(why),
        }
    };
    let mut record = record(&row, Counters::zero())?;
    match revoke(&mut record, &actor, now) {
        Ok(()) => {}
        Err(UpdateRefusal::NotPermitted) => return Ok((LinkEnded::NotAllowed, None)),
        Err(why) => return Err(refused(why)),
    }
    if row.ended.is_some() {
        return Ok((LinkEnded::Already, None));
    }
    Ok((LinkEnded::Now, Some(ended(*row, now))))
}

/// The row of a link that is over from now on.
pub(super) fn ended(row: LinkNow, now: LeaderTime) -> LinkNow {
    let mut changed: Changed = row.changed.clone();
    // nobody named the number of the link for this, so whoever looked at it before hears that it was changed
    changed.raise();
    LinkNow {
        ended: Some(now),
        changed,
        ..row
    }
}
