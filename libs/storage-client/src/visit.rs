//! The connection of a visitor: somebody who opens a link, with an account or without one.
//!
//! What is asked in which order is in `azlin_linkkit::visit`, for the apps and for the page in a browser. An app gives each of its questions
//! to a [`Visitor`].
//!
//! All questions of a visit that has no credential of the link yet go over one connection. A server remembers there that the password was
//! right, and it tells nobody else. When the storage has given a credential for the link, a second visitor begins with it.

use azlin_wire::{
    claimed::Claimed,
    head::Header,
    limits::OBJECT_MOST,
    question::{Answered, Ask},
    values::CredentialBytes,
    verbs::{LinkLogin, LinkResolve, ObjectGet, OpenLink},
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;

use crate::{
    client::{unwritable, Client},
    fault::{Lost, NotDone},
    link::{Broke, Link, Sending},
    nodes::Whom,
    settings::Limits,
};

/// As whom somebody visits a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VisitsAs {
    /// As nobody. The server says what stands in front of the link, and checks its password. When the link is for people with an account, it
    /// says `SignIn`.
    Nobody,
    /// As the person of this program, with the credential of [`Client::sign_in`]. A link for the members of a team, for a group or for people
    /// with names opens only this way.
    Person,
    /// With the credential that the storage has given for this link. It reads what the link shows, for a quarter of an hour.
    Link(CredentialBytes),
}

/// The questions of a visit.
pub trait AsksOnAVisit: Ask + Send + Sync + 'static {
    /// The most bytes of the answer, for the time that it may take.
    fn bytes(&self) -> u64 {
        0
    }
}

impl AsksOnAVisit for LinkResolve {
    fn bytes(&self) -> u64 {
        OpenLink::MOST
    }
}
impl AsksOnAVisit for LinkLogin {}
impl AsksOnAVisit for ObjectGet {
    fn bytes(&self) -> u64 {
        u64::from(OBJECT_MOST)
    }
}

/// One connection to one server, for a visit. It ends when this is dropped.
pub struct Visitor {
    link: Link,
    limits: Limits,
}

impl Client {
    /// Begins a visit, on a connection of its own. This program speaks for its account as before. The server hears who that is on this
    /// connection only with [`VisitsAs::Person`].
    ///
    /// # Errors
    ///
    /// No server could be reached, or it did not take the credential. For [`VisitsAs::Person`] while nobody is signed in:
    /// [`NoLink::NoCredential`](crate::NoLink::NoCredential).
    pub async fn visit(&self, visits_as: VisitsAs) -> Result<Visitor, NotDone> {
        self.until_stopped(Box::pin(async {
            let tour = self.nodes.tour(Whom::Anybody, &mut OsRng);
            let to = tour.and_then(|tour| tour.from_here(&self.limits));
            let to = to.map_err(NotDone::NoNode)?;
            let reached = Box::pin(self.pool.stranger(to, &self.nodes)).await;
            let (_, node) = reached.map_err(|(_, why)| NotDone::NoNode(why))?;
            let map = self.chart.has();
            let link = Box::pin(self.pool.greet_on_a_visit(node, map, visits_as)).await;
            Ok(Visitor {
                link: link.map_err(NotDone::NoNode)?,
                limits: self.limits,
            })
        }))
        .await
    }
}

impl Visitor {
    /// Asks one question of the visit. `body` is the proof of a password, and empty for the others.
    ///
    /// # Errors
    ///
    /// The connection is gone, or no answer came. The visit begins anew then, with another [`Client::visit`]: another server does not know
    /// whether the password was right.
    pub async fn ask<Q: AsksOnAVisit>(
        &self,
        question: Q,
        body: Bytes,
    ) -> Result<(Claimed<Answered<Q::Answer>>, Vec<u8>), NotDone>
    where
        Q::Answer: Send,
    {
        let time = self.limits.time_for(question.bytes());
        let sending = Sending::new(question, body).ok_or_else(unwritable)?;
        match Box::pin(self.link.ask(&sending, time)).await {
            Ok((Ok(said), body)) => Ok((Claimed::of(Answered::Done(said.to_check())), body)),
            Ok((Err(why), body)) => Ok((Claimed::of(Answered::Refused(why.to_check())), body)),
            Err(Broke::NotSent) => Err(NotDone::NoAnswer(Lost::Ended)),
            Err(Broke::Lost(lost)) => Err(NotDone::NoAnswer(lost)),
        }
    }
}

impl Drop for Visitor {
    fn drop(&mut self) {
        self.link.close();
    }
}
