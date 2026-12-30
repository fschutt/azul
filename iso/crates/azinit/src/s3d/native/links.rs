//! Links that somebody sends to others.
//!
//! ```text
//!  the one who makes a link ──► link_create, link_update, link_revoke ──► one order for the metadata group
//!                           ──► link_list ──► the rows, read here
//!
//!  whoever has its address  ──► link_resolve, link_login ──► the leader of the group answers (`meta/registry/visitors.rs`)
//! ```
//!
//! What a link can be, who may change it, and what a visitor gets of it stands in `libs/links` and in the registry
//! ([`azlin_registry::dispatch::links`]). This file reads the messages, takes the right, and passes both on.
//!
//! An example of the way back. Bob makes a link, and another device has deleted one of its files a second ago. The group says "one of the files is not
//! there", and this server looks which one it is, so that Bob's program can send that file again and not all of them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use azlin_proto::contract4::native::Verb;
use azlin_proto::raft::{RaftRequest, RaftResponse, Sure};
use azlin_regbase::{AccountId, LogIndex, MetaGroupId};
use azlin_registry::dispatch::links::list::{by_owner, list};
use azlin_registry::dispatch::links::{
    Body as Sent, End, LinksCmd, LinksReply, Make, NoLink, Update,
};
use azlin_registry::dispatch::sync::NoSync;
use azlin_registry::dispatch::{Answer as Said, Command, Entry, Order as _};
use azlin_registry::error::ApplyError;
use azlin_registry::said::{Fits, Said as Written};
use azlin_registry::sync_rows::{ObjectAt, ObjectSeen};
use azlin_registry::{ApplyCtx, StoreError};
use azlin_wire::bad::Bad;
use azlin_wire::frame::frame;
use azlin_wire::head::Header as _;
use azlin_wire::ids::{LinkRevision, ObjectName};
use azlin_wire::limits::LOGIN_PROOF;
use azlin_wire::question::Answer;
use azlin_wire::refuse::{Lost, Missing, WhyForbidden};
use azlin_wire::values::{List, Rows};
use azlin_wire::verbs::{
    LinkChanges, LinkCreate, LinkEnded, LinkGrant, LinkGrants, LinkList, LinkListAnswer, LinkLogin,
    LinkLoginAnswer, LinkParts, LinkResolve, LinkResolveAnswer, LinkRevoke, LinkRevokeAnswer,
    LinkUpdate, LinkUpdating, LinksOf, LoginStep, Rest,
};
use bytes::Bytes;

use super::allowed::orders::{Gives, Order};
use super::allowed::{may, About, Allowed, Asked, Asker, Kind, Known, OfSpace};
use super::answer::Refused;
use super::between::Body;
use super::limit::in_time;
use super::reply::{document, ours, read, whole, Reply};
use super::session::Guest;
use super::store::Store;
use super::verbs::Inner;
use crate::s3d::meta::registry::order;
use crate::s3d::meta::registry::visitors::{AskedVisit, Stands, Visited};

/// So many bytes of a list go out in one answer (est.). The rest comes with the next question.
const LIST_MOST: usize = 4 << 20;

impl Asked for LinkCreate {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for LinkUpdate {
    fn about(&self) -> About {
        About::Link(*self.link.as_bytes())
    }
}

impl Asked for LinkRevoke {
    /// The links can lie in several spaces, and the group looks at each of them.
    fn about(&self) -> About {
        About::Account
    }
}

impl Asked for LinkList {
    fn about(&self) -> About {
        match self.of {
            LinksOf::Everything => About::Account,
            LinksOf::Space { space } => About::Space(space),
            LinksOf::One { link } => About::Link(*link.as_bytes()),
        }
    }
}

/// Whoever has the address of a link may ask about it. What he gets says the link.
macro_rules! about_the_link_itself {
    ($($message:ident)+) => {
        $(impl Asked for $message {
            fn about(&self) -> About {
                About::Account
            }
        })+
    };
}

about_the_link_itself!(LinkResolve LinkLogin);

/// The orders about links. Which of them somebody may give with which right says the registry once more, when it applies the order.
macro_rules! gives_link_orders {
    ($($right:ident)+) => {
        $(impl Order<may::$right> for LinksCmd {
            /// With the refusals: some of them need a second look at the rows.
            type Done = LinksReply;

            const DOING: &'static str = "changing a link";

            fn request(self) -> Result<RaftRequest, Refused> {
                Ok(order::request(&Command::Links(self)))
            }

            fn done(said: RaftResponse) -> Result<LinksReply, Refused> {
                match order::answer(said)? {
                    Said::Links(reply) => Ok(reply),
                    other => Err(order::another(&other)),
                }
            }
        })+
    };
}

gives_link_orders!(Read Change Manage Own);

impl From<NoLink> for Refused {
    fn from(why: NoLink) -> Refused {
        match why {
            NoLink::NoSuchLink => Refused::Missing(Missing::Link),
            NoLink::NoSuchSpace => Refused::Missing(Missing::Space),
            NoLink::NoSuchRequest => Refused::Missing(Missing::Request),
            // whoever knows the files names them ([`gone`])
            NoLink::NoSuchObject => Refused::NotNow,
            // the storage was lost and comes back out of its copy: the file is not here yet, and nobody says that it is gone
            NoLink::ObjectOnItsWay => NoSync::OnTheWay.into(),
            NoLink::NotAllowed => Refused::OutOfScope,
            NoLink::Archived => Refused::Forbidden(WhyForbidden::ReadOnly),
            NoLink::ChangedSince { changed } => match LinkRevision::new(changed) {
                Some(changed) => Refused::Lost(Lost::Link { changed }),
                None => {
                    log::error!(target: "azlin::native", "azlin/1: a link has the number {changed}, which none has");
                    Refused::NotReadable
                }
            },
            NoLink::BadForm => Refused::Bad(Bad::NotAllowed { field: "link" }),
        }
    }
}

/// The registry has done an order about links, and its answer belongs to another one. That is a fault of the program.
fn other_reply(said: &LinksReply) -> Refused {
    match said {
        LinksReply::Refused(why) => (*why).into(),
        LinksReply::Made(_)
        | LinksReply::Updated(_)
        | LinksReply::Ended(_)
        | LinksReply::Opened(_)
        | LinksReply::Counted(_) => {
            log::error!(target: "azlin::native", "azlin/1: the registry gave the answer to another order about links: {said:?}");
            Refused::NotReadable
        }
    }
}

/// The one who asks, with the credential that he has shown.
pub(super) fn known(asker: &Asker) -> Result<Known, Refused> {
    match asker {
        Asker::Known(known) => Ok(Known::clone(known)),
        Asker::Stranger | Asker::OtherNode => Err(Refused::Stranger),
    }
}

/// A part of a message, as an order carries it. `what` is for the log.
fn written<H: Fits>(what: &'static str, header: H) -> Result<Written<H>, Refused> {
    Written::new(header).map_err(|why| ours(what, &why))
}

// ---- making and changing ----

/// The files that a link needs: its list, and what stands in it.
fn files(manifest: &ObjectName, grants: &[LinkGrant]) -> Vec<ObjectName> {
    let grants = grants.iter().map(|grant| grant.object.clone());
    std::iter::once(manifest.clone()).chain(grants).collect()
}

/// Which of the files are not there.
async fn gone<S: Store, R: Kind<Held = OfSpace>>(
    allowed: &Allowed<S, R>,
    files: Vec<ObjectName>,
) -> Refused {
    let (account, space) = (allowed.account(), allowed.space());
    let looked = allowed.look(move |rows| {
        let mut gone = BTreeSet::new();
        for name in files {
            let at = ObjectAt {
                account,
                space,
                name,
            };
            let there = rows.object(&at)?;
            if !there.is_some_and(|fact| matches!(fact.seen, ObjectSeen::There)) {
                gone.insert(at.name);
            }
        }
        Ok(gone)
    });
    match looked.await {
        // it came in this moment, or this server has not read of it that it went
        Ok(gone) if gone.is_empty() => Refused::NotNow,
        Ok(gone) => Refused::NoObjects(gone.into_iter().collect()),
        Err(refused) => refused,
    }
}

/// Makes a link.
pub(super) async fn link_create<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: LinkCreate,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let parts: LinkParts = read(body, LinkParts::MOST).await?;
    let files = files(&ask.manifest, parts.grants.as_slice());
    let make = LinksCmd::Make(Make {
        account: allowed.account(),
        by: known(allowed.asker())?,
        ask: written("a new link", ask)?,
        parts: written("the keys of a link", parts)?,
    });
    match allowed.order(make).await? {
        LinksReply::Made(answer) => Reply::header(answer.into_header()),
        LinksReply::Refused(NoLink::NoSuchObject) => Err(gone(&allowed, files).await),
        other => Err(other_reply(&other)),
    }
}

/// Changes a link. All of the question counts, or nothing of it.
///
/// Whoever writes into the space gives a live folder its new version, and everything else is for whoever manages the space or has made the link. So
/// `verbs.rs` calls this with one of two rights, by what the header says.
pub(super) async fn link_update<S, R>(
    allowed: Allowed<S, R>,
    ask: LinkUpdate,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused>
where
    S: Store,
    R: Gives + Kind<Held = OfSpace>,
    LinksCmd: Order<R, Done = LinksReply>,
{
    let (body, files) = match &ask.change {
        LinkUpdating::Options => {
            let changes: LinkChanges = document(body).await?;
            let changes = written("the changes of a link", changes)?;
            (Sent::Changes(changes), Vec::new())
        }
        LinkUpdating::Repoint { manifest } => {
            let grants: LinkGrants = read(body, LinkGrants::MOST).await?;
            let files = files(manifest, grants.grants.as_slice());
            let grants = written("what a live folder shows", grants)?;
            (Sent::Grants(grants), files)
        }
        LinkUpdating::Rotate { manifest, .. } => {
            let parts: LinkParts = read(body, LinkParts::MOST).await?;
            let files = files(manifest, parts.grants.as_slice());
            let parts = written("the keys of a link", parts)?;
            (Sent::Parts(parts), files)
        }
        LinkUpdating::Audience { .. } | LinkUpdating::Pause | LinkUpdating::Resume => {
            (Sent::None, Vec::new())
        }
    };
    let update = LinksCmd::Update(Update {
        account: allowed.account(),
        by: known(allowed.asker())?,
        ask: written("a change of a link", ask)?,
        body,
    });
    match allowed.order(update).await? {
        LinksReply::Updated(answer) => Reply::header(answer.into_header()),
        LinksReply::Refused(NoLink::NoSuchObject) => Err(gone(&allowed, files).await),
        other => Err(other_reply(&other)),
    }
}

// ---- ending ----

/// What the registry would say to an order for the links of one account.
enum Before {
    /// It would end one of them, so it is given.
    Give(End),
    /// Nothing would change, and this is the answer.
    Answered(End, LinkRevokeAnswer),
}

/// Ends links, one or many at once. Each has an answer of its own.
///
/// They can belong to several accounts, and an order is about one. When the second of two orders fails, the client hears that and sends the same
/// question once more, and the links of the first one are "already" ended then.
///
/// An order that would change nothing is not given: somebody who names the links of a thousand strangers writes no entry.
pub(super) async fn link_revoke<S: Store>(
    allowed: Allowed<S, may::Own>,
    ask: LinkRevoke,
) -> Result<Reply<S>, Refused> {
    let by = known(allowed.asker())?;
    // a link that was made a moment ago at another server is there
    allowed.catch_up().await?;
    let (links, now) = (ask.links.as_slice().to_vec(), allowed.free().now());
    let looked = allowed.look_with(move |rows, checks| {
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(0), now, Sure::NotAgreed);
        let entry = Entry { ctx, checks };
        let mut orders = Vec::new();
        for (account, links) in by_owner(rows, &links)? {
            let end = End {
                account,
                by: by.clone(),
                links,
            };
            let applied = LinksCmd::End(end.clone()).apply(&rows, &entry);
            let applied = applied.map_err(|why| match why {
                ApplyError::Store(why) => why,
                ApplyError::Invariant(broken) => StoreError::Corrupt(broken.name),
            })?;
            orders.push(match applied.reply {
                LinksReply::Ended(answer) if applied.changes.is_empty() => {
                    Before::Answered(end, answer.into_header())
                }
                _ => Before::Give(end),
            });
        }
        Ok(orders)
    });
    let mut outcomes = BTreeMap::new();
    for order in looked.await? {
        let (links, answer) = match order {
            Before::Answered(end, answer) => (end.links, answer),
            Before::Give(end) => {
                let links = end.links.clone();
                match allowed.order(LinksCmd::End(end)).await? {
                    LinksReply::Ended(answer) => (links, answer.into_header()),
                    other => return Err(other_reply(&other)),
                }
            }
        };
        let one_for_each = answer.outcomes.as_slice().iter().copied();
        for (link, outcome) in links.into_iter().zip(one_for_each) {
            // for a link that stands twice in the question the first word counts
            outcomes.entry(link).or_insert(outcome);
        }
    }
    let outcomes = ask.links.as_slice().iter().map(|link| {
        let outcome = outcomes.get(link).copied();
        outcome.unwrap_or(LinkEnded::NotThere)
    });
    let outcomes = List::new(outcomes.collect()).ok_or(Refused::NotReadable)?;
    Reply::header(LinkRevokeAnswer { outcomes })
}

// ---- the list ----

/// Shows links: the ones of a space, or all that somebody made or manages in his own account.
pub(super) async fn link_list<S: Store>(
    inner: &Arc<Inner<S>>,
    guest: &Guest,
    ask: LinkList,
) -> Result<Reply<S>, Refused> {
    match ask.of {
        LinksOf::Everything => {
            let allowed: Allowed<S, may::Own> = inner.enter(guest, &ask).await?;
            let account = allowed.owner().ok_or(Refused::NotReadable)?;
            listed(&allowed, account, ask).await
        }
        LinksOf::Space { .. } | LinksOf::One { .. } => {
            let allowed: Allowed<S, may::Read> = inner.enter(guest, &ask).await?;
            allowed.lets_read()?;
            listed(&allowed, allowed.account(), ask).await
        }
    }
}

async fn listed<S: Store, R: Kind>(
    allowed: &Allowed<S, R>,
    account: AccountId,
    ask: LinkList,
) -> Result<Reply<S>, Refused> {
    let by = known(allowed.asker())?;
    allowed.catch_up().await?;
    let now = allowed.free().now();
    let found = allowed
        .look_with(move |rows, checks| list(rows, checks.teams, &by, &account, &ask, now))
        .await?;
    let (mut body, mut rows, mut rest) = (Vec::new(), 0, found.rest);
    for link in &found.links {
        let link = frame(link).map_err(|why| ours("a link in a list", &why))?;
        if rows > 0 && body.len().saturating_add(link.len()) > LIST_MOST {
            rest = Rest::More;
            break;
        }
        body.extend_from_slice(&link);
        rows += 1;
    }
    let rows = Rows::new(rows).ok_or(Refused::NotReadable)?;
    Reply::bytes(LinkListAnswer { rows, rest }, Bytes::from(body))
}

// ---- visitors ----

/// The connection of a visitor, for the leader.
fn stands<'a, S: Store>(allowed: &'a Allowed<S, may::Anybody>, guest: &Guest) -> Stands<'a> {
    Stands {
        known: match allowed.asker() {
            Asker::Known(known) => Some(known),
            Asker::Stranger | Asker::OtherNode => None,
        },
        exporter: guest.exporter(),
        from: guest.comes_from().to_bytes(),
    }
}

/// Has the leader answer, and passes on what he says.
async fn visits<S: Store, A: Answer>(
    allowed: &Allowed<S, may::Anybody>,
    verb: Verb,
    asked: AskedVisit,
) -> Result<Reply<S>, Refused> {
    let limit = allowed.rules().answer;
    match in_time(limit, Refused::NotNow, allowed.visit(asked)).await? {
        Visited::Answer { header, body } => {
            let answer = A::decode(&header).map_err(|why| {
                log::error!(target: "azlin::native", "azlin/1: the leader's answer to {} does not read: {why}", verb.name());
                Refused::NotReadable
            })?;
            Reply::bytes(answer, Bytes::from(body))
        }
        Visited::NotThere => Err(Refused::Missing(Missing::Link)),
        Visited::Slower { seconds } => Err(Refused::TooFast { seconds }),
        Visited::NotNow => Err(Refused::NotNow),
        // these are for a server that has sent something
        said @ (Visited::GoesOn | Visited::Later { .. } | Visited::NoMore) => {
            log::error!(target: "azlin::native", "azlin/1: the leader gave the answer to another question than {}: {said:?}", verb.name());
            Err(Refused::NotReadable)
        }
    }
}

/// Looks at a link, opens it, or goes on with it.
pub(super) async fn link_resolve<S: Store>(
    allowed: Allowed<S, may::Anybody>,
    guest: &Guest,
    ask: LinkResolve,
) -> Result<Reply<S>, Refused> {
    let asked = AskedVisit::resolve(&ask, &stands(&allowed, guest));
    let asked = asked.map_err(|why| ours("a question about a link", &why))?;
    visits::<S, LinkResolveAnswer>(&allowed, Verb::LinkResolve, asked).await
}

/// Checks the password of a link. The password itself stays on the device.
pub(super) async fn link_login<S: Store>(
    allowed: Allowed<S, may::Anybody>,
    guest: &Guest,
    ask: LinkLogin,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let proof = match ask.step {
        LoginStep::First => Vec::new(),
        LoginStep::Second { .. } => whole(body, LOGIN_PROOF).await?,
    };
    let asked = AskedVisit::login(&ask, proof, &stands(&allowed, guest));
    let asked = asked.map_err(|why| ours("a question about a password", &why))?;
    visits::<S, LinkLoginAnswer>(&allowed, Verb::LinkLogin, asked).await
}

#[cfg(test)]
#[path = "links_test.rs"]
mod tests;
