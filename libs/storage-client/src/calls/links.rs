//! The links that this person has made, and those that he manages. What a visitor of a link asks is in `visit.rs`.
//!
//! The key of a link is made on this device and stands in its address. It is in no question here.

use azlin_wire::{
    body::Body,
    claimed::Claimed,
    values::Count,
    verbs::{
        AfterLink, Link, LinkChanges, LinkCreate, LinkEnded, LinkGrants, LinkList, LinkMade,
        LinkParts, LinkRevoke, LinkUpdate, LinkUpdated, LinkUpdating, LinksOf, Rest,
    },
};
use bytes::Bytes;

use super::{checked, most_of, odd, odd_after_a_write, row, written};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    nodes::Whom,
};

/// How many links one question asks for. A link has a sealed title and a sealed message, so a thousand of them could be some megabytes.
const LINKS: u64 = 64;

/// What stands beside a change of a link.
#[derive(Clone, Copy, Debug)]
pub enum Beside<'a> {
    /// [`LinkUpdating::Audience`], [`LinkUpdating::Pause`] and [`LinkUpdating::Resume`] say everything themselves.
    Nothing,
    /// For [`LinkUpdating::Options`].
    Changes(&'a LinkChanges),
    /// For [`LinkUpdating::Repoint`].
    Grants(&'a LinkGrants),
    /// For [`LinkUpdating::Rotate`].
    Parts(&'a LinkParts),
}

impl Beside<'_> {
    /// The body for this change. A change with something else beside it is refused here: a list of grants, read as a list of options, would
    /// say something that nobody meant.
    fn for_change(self, change: &LinkUpdating) -> Result<Bytes, NotDone> {
        match (change, self) {
            (LinkUpdating::Options, Beside::Changes(changes)) => checked(changes),
            (LinkUpdating::Repoint { .. }, Beside::Grants(grants)) => written(grants),
            (LinkUpdating::Rotate { .. }, Beside::Parts(parts)) => written(parts),
            (
                LinkUpdating::Audience { .. } | LinkUpdating::Pause | LinkUpdating::Resume,
                Beside::Nothing,
            ) => Ok(Bytes::new()),
            (
                LinkUpdating::Options
                | LinkUpdating::Repoint { .. }
                | LinkUpdating::Rotate { .. }
                | LinkUpdating::Audience { .. }
                | LinkUpdating::Pause
                | LinkUpdating::Resume,
                Beside::Nothing | Beside::Changes(_) | Beside::Grants(_) | Beside::Parts(_),
            ) => Err(unwritable()),
        }
    }
}

/// A part of the list of links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPage {
    pub links: Vec<Link>,
    /// Where the next page begins. `None`: this was the last one.
    pub next: Option<AfterLink>,
}

impl Client {
    /// Makes a link. The device has drawn its id, so the same call can be made again after a lost answer, and there is one link.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused. That the name is taken, or that the policy does not allow an option, is an answer.
    pub async fn link_create(
        &self,
        ask: LinkCreate,
        parts: &LinkParts,
    ) -> Result<Claimed<LinkMade>, NotDone> {
        let body = written(parts)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, body, 0, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_check().outcome))
        }))
        .await
    }

    /// Changes a link. `ask.seen` is the number that the last answer about this link had. When somebody has changed the link since then, the
    /// answer is a refusal, and the person sees the link as it is now before he says it again.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn link_update(
        &self,
        ask: LinkUpdate,
        beside: Beside<'_>,
    ) -> Result<Claimed<LinkUpdated>, NotDone> {
        let body = beside.for_change(&ask.change)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, body, 0, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_check().outcome))
        }))
        .await
    }

    /// Ends links, and says for each one what became of it, in the order of the question.
    ///
    /// # Errors
    ///
    /// The storage could not be asked. After [`NotDone::Unknown`] some of them may have ended; the same call again says which.
    pub async fn link_revoke(&self, ask: LinkRevoke) -> Result<Claimed<Vec<LinkEnded>>, NotDone> {
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, Bytes::new(), 0, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said.to_check();
            let pairs = said.pairs(&ask).map_err(odd_after_a_write)?;
            let outcomes = pairs.into_iter().map(|(_, outcome)| outcome);
            Ok(Claimed::of(outcomes.collect()))
        }))
        .await
    }

    /// Reads a page of the list of links.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent is no page of this list.
    pub async fn links(&self, of: LinksOf, after: AfterLink) -> Result<Claimed<LinkPage>, NotDone> {
        let most = Count::new(LINKS).ok_or_else(unwritable)?;
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(LinkList { of, after, most });
            let answer = self
                .ask(make, Bytes::new(), most_of::<Link>(LINKS), Whom::Anybody)
                .await
                .map_err(Unanswered::into_not_done)?;
            let said = answer.said.to_check();
            let links = row::<Link>(&answer.body, said.rows)?;
            let next = next_after(of, after, &links, said.rest).ok_or_else(|| odd(()))?;
            Ok(Claimed::of(LinkPage { links, next }))
        }))
        .await
    }
}

/// Where the next page begins. `None` for a page that belongs to another question, or that would let a caller ask for ever: a link of
/// another space, one that stood in the page before, or "more is to come" after a page without any.
fn next_after(
    of: LinksOf,
    after: AfterLink,
    links: &[Link],
    rest: Rest,
) -> Option<Option<AfterLink>> {
    let is_asked = |link: &Link| match of {
        LinksOf::Everything => true,
        LinksOf::Space { space } => link.space == space,
        LinksOf::One { link: one } => link.link == one,
    };
    let is_behind = |link: &Link| match after {
        AfterLink::Start => true,
        AfterLink::Link { link: before } => before < link.link,
    };
    let rises = links.is_sorted_by(|one, next| one.link < next.link);
    if !rises || !links.iter().all(is_asked) || !links.first().is_none_or(is_behind) {
        return None;
    }
    match rest {
        Rest::End => Some(None),
        Rest::More => links
            .last()
            .map(|last| Some(AfterLink::Link { link: last.link })),
    }
}

#[cfg(test)]
#[path = "links_test.rs"]
mod tests;
