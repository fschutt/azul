//! `link_create`.

use azlin_contract::native::Right;
use azlin_links::{
    apply_policy, inside, rules_for, validate, Audience, Changed, Facts, LinkRecord, Maker,
    NewLink, NotAMaker, OptionError, OptionName, Pauses, PublicLinkId, Slug, Standing,
};
use azlin_policy::{ExternalSharing, LinkPolicy, Policy};
use azlin_regbase::{AccountId, Again, LeaderTime, MemberId, RequestId, SpaceId};
use azlin_spaces::SpaceRow;
use azlin_wire::ids::LinkRevision;
use azlin_wire::values::{List, Setting};
use azlin_wire::verbs::{LinkCreateAnswer, LinkMade};

use super::files::Files;
use super::look::{self, UnderId};
use super::{
    contradicting, mark, named, stored, unwritten, Done, LinksReply, Make, NoLink, Stop, When,
};
use crate::apply::Applied;
use crate::check::{rows, Known, NoRow};
use crate::dispatch::team_log::{member_policy, NoTeam, TeamStates};
use crate::dispatch::Entry;
use crate::error::StoreError;
use crate::rows::MemberState;
use crate::said::Said;
use crate::share_rows::{
    forms, LinkNow, NameNow, RequestNow, ShareFact, ShareRowKey, ShareRowOf, SharedId,
};
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey};
use crate::store::{Change, RegistryRead};

pub(super) fn make(view: &impl RegistryRead, entry: &Entry<'_>, cmd: &Make) -> Done {
    let When { now, .. } = When::of(entry);
    let teams = entry.checks.teams;
    let (ask, parts) = (cmd.ask.header(), cmd.parts.header());
    let asked = mark(&cmd.by, &[cmd.ask.bytes(), cmd.parts.bytes()]);

    // the same message a second time, or an id that somebody else has drawn
    if let Some(owner) = view.share_owner(&SharedId::Link(ask.link))? {
        if owner.is(&cmd.account) {
            if let Some(UnderId::Link(row)) = look::under_id(view, &cmd.account, &ask.link)? {
                if row.asked == asked {
                    return made(&row, Again::Already);
                }
            }
        }
        return Err(says(LinkMade::IdTaken));
    }

    let space = space_now(view, &cmd.account, &ask.space)?;
    let standing = standing(view, teams, &cmd.by, &space, now)?;
    if space.archived_at.is_some_and(|archived| archived <= now) {
        return Err(NoLink::Archived.into());
    }
    let maker = if cmd.by.who.account == cmd.account {
        Maker::AtHome(standing)
    } else {
        Maker::Guest
    };
    let rules = match &maker {
        Maker::AtHome(_) => policy(view, teams, &cmd.account, &cmd.by.who.member, now)?,
        // nobody has written rules for a guest, and he makes no link anyway
        Maker::Guest => return Err(NoLink::NotAllowed.into()),
    };
    let bounds = rules_for(maker, &rules.link_policy, rules.external_sharing)
        .map_err(|_: NotAMaker| Stop::from(NoLink::NotAllowed))?;

    let password = forms::password(&parts.password)?;
    let wraps = forms::wraps(parts.wraps.as_slice())?;
    let grants = forms::grants(parts.grants.as_slice())?;
    let options = forms::options(&ask.options, ask.kind, password.is_some())?;
    let facts = Facts {
        paired_request: matches!(ask.request, Setting::Is(_)),
        comment_log: matches!(ask.comments, Setting::Is(_)),
        opaque_record: password.is_some(),
        wraps: wraps.len(),
        grants: grants.len(),
        now,
    };
    let validated = validate(&options, &facts)
        .map_err(|errors| contradicts(errors.iter().map(OptionError::option).collect()))?;
    let bounded = apply_policy(validated, &bounds, now)
        .map_err(|found| forbids(found.iter().flat_map(|one| one.options()).collect()))?;
    if !stays_inside(view, &cmd.account, &options.audience, &rules)? {
        return Err(forbids(vec![OptionName::Audience]));
    }
    let forced = bounded.forced().to_vec();
    let new = NewLink {
        space: ask.space,
        created_by: cmd.by.who.member,
        manifest_object: forms::object_ref(&ask.manifest)?,
        grants,
        opaque_record: password,
        wraps,
        request_id: match &ask.request {
            Setting::Is(request) => Some(forms::request(&request.id)),
            Setting::Unset => None,
        },
        comment_log: match &ask.comments {
            Setting::Is(name) => Some(forms::log(name)),
            Setting::Unset => None,
        },
    };
    let record = LinkRecord::create(bounded, new, ask.link, now)
        .map_err(|why| contradicts(contradicting(&why)))?;

    stored(
        view,
        cmd.account,
        ask.space,
        &ask.manifest,
        parts.grants.as_slice(),
    )?;
    let mut files = Files::default();
    files.opens(ask.space, &ask.manifest, parts.grants.as_slice());
    let mut changes = files.changes(view, cmd.account)?;
    if let Setting::Is(request) = &ask.request {
        let paired = pair(view, &cmd.account, &ask.space, &request.id, &ask.link)?;
        let paired = paired.ok_or_else(|| contradicts(vec![OptionName::AllowUpload]))?;
        changes.push(put(cmd.account, ShareFact::Request(paired)));
    }
    if let Setting::Is(slug) = &ask.options.slug {
        if !is_free(view, &cmd.account, slug, &ask.link)? {
            return Err(says(LinkMade::SlugTaken));
        }
        let name = NameNow {
            name: slug.clone(),
            link: Some(ask.link),
        };
        changes.push(put(cmd.account, ShareFact::Name(name)));
    }
    // The policy may have made options stricter, so what is kept is not always what was asked.
    let names = forms::Named {
        manifest: ask.manifest.clone(),
        request: ask.request.clone(),
    };
    let what = forms::what_of(record.row(), names)?;
    let row = LinkNow {
        what: Said::new(what).map_err(|_| NoLink::BadForm)?,
        parts: cmd.parts.clone(),
        by: cmd.by.who.member,
        made: now,
        keyed: now,
        pauses: Pauses::NONE,
        resumed: now,
        ended: None,
        changed: Changed::first(),
        asked,
        forced,
    };
    let answer = made(&row, Again::Now)?;
    changes.push(put(cmd.account, ShareFact::Link(row)));
    Ok(Applied { changes, ..answer })
}

fn made(row: &LinkNow, again: Again) -> Done {
    let outcome = LinkMade::Now {
        again,
        time: row.made,
        forced: List::new(forms::option_names(row.forced.iter().copied()))
            .ok_or(StoreError::Corrupt("the options of a link"))?,
        changed: LinkRevision::FIRST,
    };
    let answer = Said::new(LinkCreateAnswer { outcome }).map_err(unwritten)?;
    Ok(Applied::nothing(LinksReply::Made(answer)))
}

/// An answer that says why there is no link.
fn says(outcome: LinkMade) -> Stop {
    match Said::new(LinkCreateAnswer { outcome }) {
        Ok(answer) => Stop::Says(Box::new(LinksReply::Made(answer))),
        Err(why) => unwritten(why),
    }
}

fn contradicts(options: Vec<OptionName>) -> Stop {
    match named(options) {
        Some(options) => says(LinkMade::Contradicts { options }),
        None => Stop::No(NoLink::BadForm),
    }
}

fn forbids(options: Vec<OptionName>) -> Stop {
    match named(options) {
        Some(options) => says(LinkMade::PolicyForbids { options }),
        None => Stop::No(NoLink::NotAllowed),
    }
}

/// The write of one row.
pub(super) fn put(account: AccountId, fact: ShareFact) -> Change {
    Change::PutShareRow(ShareRowOf { account, fact })
}

fn space_now(
    view: &impl RegistryRead,
    account: &AccountId,
    space: &SpaceId,
) -> Result<SpaceRow, Stop> {
    let row = view.space_row(account, &SpaceRowKey::Of(*space, SpacePart::Now))?;
    match row.map(|row| row.fact) {
        Some(SpaceFact::Now(row)) => Ok(row),
        Some(_) => Err(StoreError::Corrupt("a space with the row of something else").into()),
        None => Err(NoLink::NoSuchSpace.into()),
    }
}

/// What he may do in the space. Somebody who may do nothing there hears that there is no such space.
fn standing(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    by: &Known,
    space: &SpaceRow,
    now: LeaderTime,
) -> Result<Standing, Stop> {
    let table = [
        (Right::Manage, Standing::Manages),
        (Right::Change, Standing::Edits),
        (Right::Read, Standing::Reads),
    ];
    for (right, standing) in table {
        if look::has(view, teams, by, right, space.space, now)? {
            return Ok(standing);
        }
    }
    Err(NoLink::NoSuchSpace.into())
}

/// The rules for the links of somebody: those of the account and of his groups.
pub(super) fn policy(
    view: &impl RegistryRead,
    teams: &dyn TeamStates,
    account: &AccountId,
    member: &MemberId,
    now: LeaderTime,
) -> Result<Policy, Stop> {
    match member_policy(view, teams, account, member, now) {
        Ok(policy) => Ok(policy),
        Err(NoTeam::NotBegun) => Err(NoLink::NotAllowed.into()),
        Err(NoTeam::Unreadable(why)) => Err(why.into()),
    }
}

/// The bounds for a change of a link: those of the one who made it, whoever changes it.
pub(super) fn bounds(rules: &Policy) -> LinkPolicy {
    inside(&rules.link_policy, rules.external_sharing)
}

/// Whether a link for people by name stays in the account, when the account shares only inside.
///
/// Example: a company does not share outside, and somebody names his neighbour. libs/links sees a link "for people", which the company allows.
/// Only the registry knows that the neighbour is not one of them.
pub(super) fn stays_inside(
    view: &impl RegistryRead,
    account: &AccountId,
    audience: &Audience,
    rules: &Policy,
) -> Result<bool, Stop> {
    match rules.external_sharing {
        ExternalSharing::Allowed => return Ok(true),
        ExternalSharing::SameWorkspaceOnly => {}
    }
    let people = match audience {
        Audience::People { people } => people,
        Audience::Anyone
        | Audience::SignedIn
        | Audience::Members
        | Audience::Groups { .. }
        | Audience::Approval => return Ok(true),
    };
    for member in people {
        if !is_in(view, account, member)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether somebody is in the account, or has been asked to come.
fn is_in(view: &impl RegistryRead, account: &AccountId, member: &MemberId) -> Result<bool, Stop> {
    match rows::member(view, account, member) {
        Ok(row) => Ok(match row.state {
            MemberState::Invited
            | MemberState::Pending
            | MemberState::Active
            | MemberState::Suspended => true,
            MemberState::Removed => false,
        }),
        Err(NoRow::Unreadable(_, why)) => Err(why.into()),
        Err(NoRow::Missing(_) | NoRow::Old(_) | NoRow::Foreign(_)) => Ok(false),
    }
}

/// The file request with the link that shows it. `None`: another link shows it already.
///
/// A file request ends with its link. With two links it would be open for the visitors of the first one after that one has ended.
pub(super) fn pair(
    view: &impl RegistryRead,
    account: &AccountId,
    space: &SpaceId,
    request: &RequestId,
    link: &PublicLinkId,
) -> Result<Option<RequestNow>, Stop> {
    let row = look::request(view, account, request)?
        .filter(|row| row.space == *space)
        .ok_or(NoLink::NoSuchRequest)?;
    match row.link {
        Some(other) if other != *link => Ok(None),
        Some(_) | None => Ok(Some(RequestNow {
            link: Some(*link),
            ..row
        })),
    }
}

/// Whether the link can have this readable name.
///
/// A name belongs to the first account that had it, for good, because it stands on posters and in mails. Inside the account the name of a link
/// that was ended is free again.
pub(super) fn is_free(
    view: &impl RegistryRead,
    account: &AccountId,
    slug: &Slug,
    link: &PublicLinkId,
) -> Result<bool, Stop> {
    match view.share_owner(&SharedId::Name(slug.clone()))? {
        None => return Ok(true),
        Some(owner) if !owner.is(account) => return Ok(false),
        Some(_) => {}
    }
    let row = view.share_row(account, &ShareRowKey::Name(slug.clone()))?;
    let has_it = match row.map(|row| row.fact) {
        Some(ShareFact::Name(name)) => name.link,
        Some(_) | None => {
            return Err(StoreError::Corrupt("a name of a link without its row").into())
        }
    };
    let Some(other) = has_it.filter(|other| other != link) else {
        return Ok(true);
    };
    Ok(match look::under_id(view, account, &other)? {
        Some(UnderId::Link(other)) => other.ended.is_some(),
        Some(UnderId::Replaced(_)) | None => true,
    })
}
