//! The pieces of a file on their way to somebody who came over a link.
//!
//! The leader of the metadata group counts what goes out over a link ([`crate::s3d::meta::registry::visitors`]), and a server tells him:
//!
//! - of most links after a piece has gone out. When the leader does not answer, the visitor gets his file all the same.
//! - of a link for a number of downloads, or of bytes, before the last piece goes out. When the leader says no, or does not answer, that piece stays
//!   here. So of two people who read a link for one download at the same time, one gets the end of it.
//!
//! A large file is told in parts, so a link that is ended while somebody reads ten gigabytes of it ends for him too.

use std::time::Duration;

use azlin_regbase::ObjectName;
use azlin_registry::dispatch::links::sent::{limits, Piece, Told};
use azlin_registry::dispatch::links::shown::link_in;
use azlin_seams::ByteCount;
use bytes::Bytes;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use super::{may, About, Allowed, Asker, Free, Known};
use crate::s3d::meta::registry::visitors::{AskedVisit, Visited};
use crate::s3d::native::answer::Refused;
use crate::s3d::native::store::Store;
use crate::s3d::NodeError;

/// The leader hears of a file after so many bytes, and not only at its end (est.).
const TOLD_AFTER: u64 = 64 << 20;
/// The longest that a server waits before it comes back to the leader for what waits there.
const COMES_BACK: u64 = 60;

type Read = Result<Bytes, NodeError>;

/// Why a piece does not go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum No {
    /// The link was shut, or it has no download and no bytes left.
    Shut,
    /// The leader did not answer.
    NotNow,
}

impl From<No> for Refused {
    fn from(why: No) -> Refused {
        match why {
            // he asks for a new credential of the link, and hears there what happened
            No::Shut => Refused::OutOfScope,
            No::NotNow => Refused::NotNow,
        }
    }
}

impl From<No> for NodeError {
    fn from(why: No) -> NodeError {
        NodeError::Unavailable(
            match why {
                No::Shut => "the link opens no more",
                No::NotNow => "nobody counts the downloads of a link now",
            }
            .to_string(),
        )
    }
}

/// An object, or a part of it, on its way.
struct Way<S: Store> {
    free: Free<S>,
    known: Box<Known>,
    limit: Duration,
    object: ObjectName,
    whole: u64,
    /// When the leader hears of a piece.
    when: Told,
    /// The first byte of which the leader has not heard.
    told: u64,
    /// The byte behind the last one that went out.
    at: u64,
    /// The byte behind the last one that he asked for.
    to: u64,
}

impl<S: Store> Allowed<S, may::Open> {
    /// The bytes of an object from `from` up to and without `to`, on their way to the one who asked. When he came over a link they are counted.
    ///
    /// # Errors
    /// The link has no download or no bytes left for them, or nobody can count them now.
    pub async fn on_the_way(
        &self,
        (from, to): (u64, u64),
        whole: u64,
        mut pieces: mpsc::Receiver<Read>,
    ) -> Result<mpsc::Receiver<Read>, Refused> {
        let Asker::Known(known) = &self.whether.asker else {
            return Ok(pieces);
        };
        let Some(link) = link_in(known) else {
            return Ok(pieces);
        };
        let (About::Object(_, object) | About::Part(_, object, _)) = self.about() else {
            return Err(Refused::OutOfScope);
        };
        let account = known.who.account;
        let limits = self.look(move |rows| limits(rows, &account, &link)).await?;
        let mut way = Way {
            free: self.free().clone(),
            known: known.clone(),
            limit: self.rules().answer,
            object: object.clone(),
            whole,
            // no row: it got a new key since he was let in
            when: limits.ok_or(Refused::OutOfScope)?.told(),
            told: from,
            at: from,
            to,
        };
        let first = pieces.recv().await;
        if let (Told::Before, Some(Ok(piece))) = (way.when, &first) {
            // It can be the last one too. The answer has not begun, so a no still has a word of its own.
            if way.behind(piece) >= to {
                way.tell(to).await?;
            }
        }
        let (out, rest) = mpsc::channel(1);
        tokio::spawn(way.pass(first, pieces, out));
        Ok(rest)
    }
}

impl<S: Store> Way<S> {
    /// The byte behind this piece.
    fn behind(&self, piece: &Bytes) -> u64 {
        self.at.saturating_add(piece.len() as u64)
    }

    async fn pass(
        mut self,
        first: Option<Read>,
        mut pieces: mpsc::Receiver<Read>,
        out: mpsc::Sender<Read>,
    ) {
        let mut next = first;
        while let Some(piece) = next {
            let sent = match piece {
                Ok(piece) => self.send(piece, &out).await,
                Err(why) => Err(why),
            };
            if let Err(why) = sent {
                // when he is gone himself, nobody hears it
                drop(out.send(Err(why)).await);
                break;
            }
            next = if self.at < self.to {
                pieces.recv().await
            } else {
                None
            };
        }
        // It broke off, and what went out counts all the same. Otherwise nobody who leaves before the end would ever use up a link.
        if self.told < self.at {
            let at = self.at;
            // nobody waits for the answer any more
            let _: Result<(), No> = self.tell(at).await;
        }
    }

    async fn send(&mut self, piece: Bytes, out: &mpsc::Sender<Read>) -> Result<(), NodeError> {
        let behind = self.behind(&piece);
        let is_due = behind >= self.to || behind.saturating_sub(self.told) >= TOLD_AFTER;
        if self.when == Told::Before && is_due && self.told < behind {
            self.tell(behind).await?;
        }
        let gone = |_| NodeError::Unavailable("whoever asked is gone".to_string());
        out.send(Ok(piece)).await.map_err(gone)?;
        self.at = behind;
        if self.when == Told::After && is_due {
            match self.tell(behind).await {
                Err(No::Shut) if behind < self.to => return Err(No::Shut.into()),
                Ok(()) | Err(No::Shut | No::NotNow) => {}
            }
        }
        Ok(())
    }

    /// Tells the leader of everything up to `to`. When his answer gets lost it is not told again, because it would count twice.
    async fn tell(&mut self, to: u64) -> Result<(), No> {
        let piece = Piece {
            object: self.object.clone(),
            from: ByteCount::new(self.told),
            to: ByteCount::new(to),
            whole: ByteCount::new(self.whole),
        };
        self.told = to;
        let asked = AskedVisit::sent(&piece, &self.known);
        // policy: a time that is over is an answer of its own
        let said = match timeout(self.limit, self.free.store.visit(asked)).await {
            Ok(Ok(said)) => said,
            Ok(Err(why)) => {
                log::info!(target: "azlin::native", "azlin/1: counting what goes out over a link: {why}");
                return Err(No::NotNow);
            }
            Err(_) => return Err(No::NotNow),
        };
        match said {
            Visited::GoesOn => Ok(()),
            Visited::Later { seconds } => {
                self.comes_back(seconds);
                Ok(())
            }
            Visited::NoMore | Visited::NotThere => Err(No::Shut),
            Visited::NotNow | Visited::Slower { .. } | Visited::Answer { .. } => Err(No::NotNow),
        }
    }

    /// Has the leader write what waits, after so many seconds. When this server stops before, the next visitor of a link of this account does it.
    fn comes_back(&self, seconds: u64) {
        let (free, known, limit) = (self.free.clone(), self.known.clone(), self.limit);
        tokio::spawn(async move {
            sleep(Duration::from_secs(seconds.min(COMES_BACK))).await;
            let asked = AskedVisit::write_what_waits(&known);
            // the leader has it or has lost it, and this server can do no more about it
            drop(timeout(limit, free.store.visit(asked)).await);
        });
    }
}

#[cfg(test)]
#[path = "sent_test.rs"]
mod tests;
