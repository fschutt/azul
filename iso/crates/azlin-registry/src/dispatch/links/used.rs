//! Somebody opens a link, and the servers count what went out.

use std::collections::BTreeSet;

use azlin_links::counters::{
    count_bytes_served, count_download_complete, count_open, Completed, OpenRefusal,
};
use azlin_links::notify::LinkUsed;
use azlin_links::{DeviceToken, LinkRecord, PublicLinkId};
use azlin_regbase::AccountId;
use azlin_seams::ByteCount;
use azlin_wire::values::Setting;
use azlin_wire::verbs::{LinkOpened, LinkResolveAnswer, LinkStep};

use super::change::ended;
use super::look::{self, Closed, Door, Opens, Today, UnderId, Visit};
use super::make::put;
use super::{
    unwritten, Counted, Done, LinksReply, NoLink, Open, Stop, Went, When, COUNTED_MOST,
    DOWNLOADS_MOST,
};
use crate::apply::Applied;
use crate::dispatch::Entry;
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::said::Said;
use crate::share_rows::{LinkNow, ShareFact};
use crate::store::RegistryRead;

/// The step of a person who has pressed the button. The server has asked the same question a moment before and looked at what only it knows: the
/// links that the operator has blocked, and the bytes of the day.
pub(super) fn open(view: &impl RegistryRead, entry: &Entry<'_>, cmd: &Open) -> Done {
    let When { now, index } = When::of(entry);
    let ask = cmd.ask.header();
    let told = match ask.step {
        LinkStep::Open => false,
        LinkStep::OpenAndBeNamed => true,
        // these two count nothing, so no server gives an order for them
        LinkStep::Look | LinkStep::GoOn => return Err(NoLink::BadForm.into()),
    };
    let teams = entry.checks.teams;
    let door = Door::find(view, teams, &ask.asked, cmd.by.as_ref(), now)?
        // a name can have come to another account since the server looked
        .filter(|door| door.account == cmd.account)
        .ok_or(NoLink::NoSuchLink)?;
    let nothing_blocked = BTreeSet::new();
    let visit = Visit {
        asked: &ask.asked,
        by: cmd.by.as_ref(),
        device: match &ask.device {
            Setting::Is(token) => Some(DeviceToken::from_bytes(*token.as_bytes())),
            Setting::Unset => None,
        },
        password: cmd.password,
        blocked: &nothing_blocked,
        today: Today::NOT_ASKED,
    };
    let question = door.question(&visit, now, Opens::ByAPerson);
    let mut record = door.record.clone();
    let opened = match count_open(&mut record, &question, told) {
        Ok(opened) => opened,
        Err(OpenRefusal::Link(why)) => return Err(shut(door.closed(why))),
        Err(OpenRefusal::OpenLogNotAcknowledged) => return Err(says(LinkOpened::WillBeNamed)),
        Err(OpenRefusal::NotTheHumanStep) => return Err(NoLink::BadForm.into()),
    };
    door.maker_allows().map_err(shut)?;
    let link = door.now.link();
    let used = record.counters().clone();
    let heard = opened
        .notify
        .map(|LinkUsed { downloads, .. }| DerivedEvent {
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
            changes.push(put(*account, ShareFact::Link(over)));
        }
    }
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
