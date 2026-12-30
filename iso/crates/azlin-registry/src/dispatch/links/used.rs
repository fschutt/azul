//! Somebody opens a link, and the servers count what went out.

use std::collections::BTreeSet;

use azlin_links::counters::{
    count_bytes_served, count_download_complete, count_open, Completed, OpenRefusal,
};
use azlin_links::credential::CredentialSpec;
use azlin_links::notify::LinkUsed;
use azlin_links::{DeviceToken, LinkRecord, PublicLinkId};
use azlin_regbase::{AccountId, LeaderTime};
use azlin_seams::ByteCount;
use azlin_wire::values::Setting;
use azlin_wire::verbs::{LinkOpened, LinkResolveAnswer, LinkStep};

use super::change::ended;
use super::files::Files;
use super::look::{self, Closed, Door, Opens, Today, UnderId, Visit};
use super::make::put;
use super::{
    unwritten, Counted, Done, LinksReply, NoLink, Open, Stop, Went, When, COUNTED_MOST,
    DOWNLOADS_MOST,
};
use crate::apply::Applied;
use crate::dispatch::team_log::TeamStates;
use crate::dispatch::Entry;
use crate::error::{ApplyError, StoreError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::said::Said;
use crate::share_rows::{LinkNow, ShareFact};
use crate::store::RegistryRead;

/// Everything about an opening, before anything of it is written.
struct Opening {
    door: Door,
    /// The link after it.
    record: LinkRecord,
    /// What the one who made the link hears of it.
    heard: Option<LinkUsed>,
}

/// Asks the link, its account and the one who made it whether it opens for this visitor now. It writes nothing.
fn opening<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    cmd: &Open,
    now: LeaderTime,
) -> Result<Opening, Stop> {
    let ask = cmd.ask.header();
    let told = match ask.step {
        LinkStep::Open => false,
        LinkStep::OpenAndBeNamed => true,
        // these two count nothing, so no server gives an order for them
        LinkStep::Look | LinkStep::GoOn => return Err(NoLink::BadForm.into()),
    };
    let door = Door::find(view, teams, &ask.asked, cmd.by.as_ref(), now)?
        // a name can have come to another account since the server looked
        .filter(|door| door.account == cmd.account)
        .ok_or(NoLink::NoSuchLink)?;
    let nothing_blocked = BTreeSet::new();
    let visit = cmd.visit(&nothing_blocked);
    let question = door.question(&visit, now, Opens::ByAPerson);
    let mut record = door.record.clone();
    let opened = match count_open(&mut record, &question, told) {
        Ok(opened) => opened,
        Err(OpenRefusal::Link(why)) => return Err(shut(door.closed(why))),
        Err(OpenRefusal::OpenLogNotAcknowledged) => return Err(says(LinkOpened::WillBeNamed)),
        Err(OpenRefusal::NotTheHumanStep) => return Err(NoLink::BadForm.into()),
    };
    door.maker_allows().map_err(shut)?;
    Ok(Opening {
        door,
        record,
        heard: opened.notify,
    })
}

impl Open {
    fn visit<'a>(&'a self, blocked: &'a BTreeSet<PublicLinkId>) -> Visit<'a> {
        let ask = self.ask.header();
        Visit {
            asked: &ask.asked,
            by: self.by.as_ref(),
            device: match &ask.device {
                Setting::Is(token) => Some(DeviceToken::from_bytes(*token.as_bytes())),
                Setting::Unset => None,
            },
            password: self.password,
            blocked,
            today: Today::NOT_ASKED,
        }
    }
}

/// What a visitor would hear who presses the button now.
pub enum Would {
    /// The link opens, and this is what its credential may do.
    Open(Box<Door>, CredentialSpec),
    /// The word for him.
    Hear(LinkOpened),
    /// There is no such link.
    NotThere,
}

/// Asks what an opening would do. The leader does that before he gives the order, and a visitor who only hears "not for you" costs no entry of
/// the log. Example: a program that opens a link of somebody else ten thousand times.
///
/// # Errors
/// The store did not answer, or contradicts itself.
pub fn would_open<R: RegistryRead + ?Sized>(
    view: &R,
    teams: &dyn TeamStates,
    cmd: &Open,
    now: LeaderTime,
) -> Result<Would, StoreError> {
    let door = match opening(view, teams, cmd, now) {
        Ok(opening) => opening.door,
        Err(Stop::Says(reply)) => {
            return Ok(match *reply {
                LinksReply::Opened(answer) => Would::Hear(answer.into_header().outcome),
                LinksReply::Refused(_)
                | LinksReply::Made(_)
                | LinksReply::Updated(_)
                | LinksReply::Ended(_)
                | LinksReply::Counted(_) => Would::NotThere,
            })
        }
        Err(Stop::No(_)) => return Ok(Would::NotThere),
        Err(Stop::Failed(ApplyError::Store(why))) => return Err(why),
        Err(Stop::Failed(ApplyError::Invariant(broken))) => {
            return Err(StoreError::Corrupt(broken.name))
        }
    };
    let nothing_blocked = BTreeSet::new();
    Ok(match door.opens(&cmd.visit(&nothing_blocked), now) {
        Ok(resolved) => Would::Open(Box::new(door), resolved.credential),
        Err(Closed::NotThere) => Would::NotThere,
        Err(Closed::Says(outcome)) => Would::Hear(outcome),
    })
}

/// The step of a person who has pressed the button. The server has asked the same question a moment before and looked at what only it knows: the
/// links that the operator has blocked, and the bytes of the day.
pub(super) fn open(view: &impl RegistryRead, entry: &Entry<'_>, cmd: &Open) -> Done {
    let When { now, index } = When::of(entry);
    let Opening {
        door,
        record,
        heard,
    } = opening(view, entry.checks.teams, cmd, now)?;
    let link = door.now.link();
    let used = record.counters().clone();
    let heard = heard.map(|LinkUsed { downloads, .. }| DerivedEvent {
        kind: EventKind::LinkUsed,
        account: door.account,
        subject: EventSubject::Link {
            space: door.now.space(),
            link,
            downloads,
        },
        audience: Audience::MemberDevices(door.now.by),
        index,
    });
    Ok(Applied {
        changes: vec![put(door.account, ShareFact::Used(link, used))],
        events: heard.into_iter().collect(),
        ..Applied::nothing(answer(LinkOpened::Open)?)
    })
}

fn answer(outcome: LinkOpened) -> Result<LinksReply, Stop> {
    let answer = Said::new(LinkResolveAnswer { outcome }).map_err(unwritten)?;
    Ok(LinksReply::Opened(answer))
}

fn says(outcome: LinkOpened) -> Stop {
    match answer(outcome) {
        Ok(reply) => Stop::Says(Box::new(reply)),
        Err(why) => why,
    }
}

fn shut(why: Closed) -> Stop {
    match why {
        Closed::NotThere => NoLink::NoSuchLink.into(),
        Closed::Says(outcome) => says(outcome),
    }
}

// ---- what went out ----

pub(super) fn count(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    went: &[Went],
) -> Done {
    // A link that stands there twice would count once: both times the counts from before are read.
    let links: BTreeSet<PublicLinkId> = went.iter().map(|went| went.link).collect();
    let too_much = went.iter().any(|went| went.downloads > DOWNLOADS_MOST);
    if links.len() != went.len() || went.len() > COUNTED_MOST || too_much {
        return Err(NoLink::BadForm.into());
    }
    let mut changes = Vec::new();
    let mut files = Files::default();
    let mut said = Vec::with_capacity(went.len());
    for went in went {
        let Some(UnderId::Link(row)) = look::under_id(view, account, &went.link)? else {
            // It got a new key while the last piece was on its way, and the counts began again.
            said.push(Counted::NotThere);
            continue;
        };
        let mut record = look::record_of(view, entry.checks.teams, account, &row, entry.ctx.now)?;
        let before = record.counters().clone();
        said.push(count_one(&mut record, went, entry));
        let after = record.counters();
        if *after != before {
            changes.push(put(*account, ShareFact::Used(went.link, after.clone())));
        }
        if let Some(over) = used_up(&row, &record, entry) {
            files.lets_go(&row);
            changes.push(put(*account, ShareFact::Link(over)));
        }
    }
    changes.extend(files.changes(view, *account)?);
    Ok(Applied {
        changes,
        ..Applied::nothing(LinksReply::Counted(said))
    })
}

fn count_one(record: &mut LinkRecord, went: &Went, entry: &Entry<'_>) -> Counted {
    count_bytes_served(record, went.bytes);
    for _ in 0..went.downloads {
        match count_download_complete(record, ByteCount::ZERO, entry.ctx.now) {
            Completed::Counted { .. } => {}
            Completed::Refused(_) => return Counted::NoMore,
        }
    }
    Counted::Yes
}

/// The row of a link for one download that has had it.
fn used_up(row: &LinkNow, record: &LinkRecord, entry: &Entry<'_>) -> Option<LinkNow> {
    (row.ended.is_none() && record.is_revoked()).then(|| ended(row.clone(), entry.ctx.now))
}
