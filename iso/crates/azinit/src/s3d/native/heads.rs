//! The head of a space: `head_get` and `head_set`.
//!
//! The head says which files a space has. Each new one names the one it was built on, by its number and its hash,
//! and it counts only when that one is still there. So when two devices change the same space at the same time, one
//! of them hears `conflict` and builds its change once more on the head of the other.

use std::sync::Arc;

use azlin_proto::raft::ObjectMeta;
use azlin_proto::units::ByteSize;
use azlin_seams::RestoreEpoch;
use azlin_sync_node::HeadValue;
use azlin_wire::bad::Bad;
use azlin_wire::ids::{HeadHash, HeadNumber};
use azlin_wire::limits::HEAD_MOST;
use azlin_wire::verbs::{
    Expected, HeadGet, HeadGetAnswer, HeadNow, HeadSet, HeadSetAnswer, Newest, Seen,
};
use bytes::Bytes;

use super::account::Writes;
use super::answer::Refused;
use super::between::Body;
use super::commit::{Fate, Verdict, Version};
use super::limit::{answer_of, BehindTheLine, Crossing, Line};
use super::mark::Mark;
use super::names::Place;
use super::reply::{whole, Reply};
use super::room::Room;
use super::session::{Entered, Guest, Need};
use super::store::{Moves, Store, Way};
use super::uploads::OnlyIf;
use super::verbs::Inner;
use crate::s3d::NodeError;

/// The newest restore that touched a space. It is a number of the space and not of the cluster: that of the newest
/// restore whose signed record has a row for this space, and 0 when there is none. A device that reads a higher one
/// than it remembers waits for the row, so the number of a restore that has none for this space would make it wait for
/// good. As long as no restore writes its number into the heads that it brings back, there is none.
const RESTORES: RestoreEpoch = RestoreEpoch::ZERO;

/// The head that is there.
struct There {
    number: HeadNumber,
    hash: HeadHash,
    /// Its mark, as the metadata group compares it.
    mark: String,
    value: Bytes,
}

fn now(there: &Option<There>) -> (HeadNow, Bytes) {
    match there {
        None => (HeadNow::Never { restores: RESTORES }, Bytes::new()),
        Some(there) => {
            let head = HeadNow::At {
                number: there.number,
                hash: there.hash,
                restores: RESTORES,
            };
            (head, there.value.clone())
        }
    }
}

impl<S: Store> Inner<S> {
    pub(super) async fn head_get(&self, guest: &Guest, ask: HeadGet) -> Result<Reply<S>, Refused> {
        let entered = self.enter(guest, &ask.space, Need::Read, Moves::Little)?;
        entered.account.may_read()?;
        let place = Place::head(&entered.who.account, &ask.space);
        let there = self.head(&place).await?;
        let number = there.as_ref().map(|there| there.number);
        match ask.newest {
            Newest::Head { number: seen } if number.is_none_or(|number| number < seen) => {
                // The leader has read it, so no other server has a newer one and `lagging` would be wrong. The
                // device judges what it means that a head went back.
                log::error!(target: "azlin::native", "azlin/1: a device has seen a newer head than the one that is here");
            }
            Newest::Head { .. } | Newest::Never => {}
        }
        let (head, value) = now(&there);
        let seen = Seen::Leader;
        Reply::bytes(HeadGetAnswer { head, seen }, value)
    }

    /// The head of a space, checked against the hash in its row.
    async fn head(&self, place: &Place) -> Result<Option<There>, Refused> {
        let row = self.store.row(place).await;
        let row = row.map_err(|why| Refused::by_store(&why, "looking for a head"))?;
        match row {
            None => Ok(None),
            Some(row) => self.head_of(place, row).await.map(Some),
        }
    }

    async fn head_of(&self, place: &Place, row: ObjectMeta) -> Result<There, Refused> {
        let mark = Mark::parse(&row.etag);
        let (Some(Mark::Head { number, hash }), true) = (mark, row.size.get() <= HEAD_MOST) else {
            log::error!(target: "azlin::native", "azlin/1: something is in the place of a head that is none");
            return Err(Refused::NotReadable);
        };
        let value = HeadValue::new(self.small(place, &row).await?);
        if value.hash() != hash {
            log::error!(target: "azlin::native", "azlin/1: the bytes of a head do not have the hash of its row");
            return Err(Refused::NotReadable);
        }
        Ok(There {
            number,
            hash,
            mark: row.etag,
            value: Bytes::copy_from_slice(value.as_bytes()),
        })
    }

    pub(super) async fn head_set(
        self: &Arc<Self>,
        guest: &Guest,
        ask: HeadSet,
        body: &mut impl Body,
    ) -> Result<Reply<S>, Refused> {
        let entered = self.enter(guest, &ask.space, Need::Write, Moves::Little)?;
        let room = entered.account.room(Writes::Index)?;
        let bytes = whole(body, HEAD_MOST).await?;
        if bytes.is_empty() {
            // whoever read it could not tell it from a space without a head
            return Err(Refused::Bad(Bad::Body));
        }
        let line = Line::default();
        let work = Arc::clone(self).new_head(entered, room, ask, bytes, line.clone());
        let limit = self.rules.answer;
        answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await
    }

    /// Writes a head and asks for its commit. The line is the commit: before it nothing was done.
    async fn new_head(
        self: Arc<Self>,
        entered: Entered<S>,
        room: Room,
        ask: HeadSet,
        bytes: Vec<u8>,
        line: Line,
    ) -> Result<Reply<S>, Refused> {
        let place = Place::head(&entered.who.account, &ask.space);
        let there = self.head(&place).await?;
        let (number, only_if) = match (ask.expected, &there) {
            (Expected::Never, None) => (HeadNumber::FIRST, OnlyIf::Nothing),
            (Expected::Head { number, hash }, Some(there))
                if there.number == number && there.hash == hash =>
            {
                let next = number.next().ok_or(Refused::NotReadable)?;
                (next, OnlyIf::Mark(there.mark.clone()))
            }
            (Expected::Never | Expected::Head { .. }, _) => return Err(other_head(&there)),
        };
        let length = bytes.len() as u64;
        let size = ByteSize::new(length);
        self.fits(&entered.bucket, room, size).await?;
        let turn = self.store.turn(&entered.bucket, Way::In).await;
        let _turn = turn.ok_or(Refused::Busy)?;
        let value = HeadValue::new(bytes);
        let mark = Mark::Head {
            number,
            hash: value.hash(),
        };
        let bytes: Result<Bytes, NodeError> = Ok(Bytes::copy_from_slice(value.as_bytes()));
        let body = futures::stream::iter([bytes]);
        let quota = room.proposed();
        let written = self.store.write(&entered.bucket, quota, length, body).await;
        let written = match written {
            Ok(written) => written,
            Err(NodeError::QuotaExceeded) => return Err(self.full(&entered.bucket, room).await),
            Err(why) => return Err(Refused::by_store(&why, "writing a head")),
        };
        self.store.charge(&entered.bucket, size);
        match line.cross() {
            Crossing::Goes => {}
            Crossing::Closed => {
                self.store.forget(&written).await;
                return Err(Refused::TooFew);
            }
        }
        let version = match self.commit(&written, &place, &mark, &only_if).await {
            Ok(Verdict::Counts(version)) => version,
            // another device was faster
            Ok(Verdict::NotMet) => return Err(other_head(&self.head(&place).await?)),
            Ok(Verdict::Full) => return Err(self.full(&entered.bucket, room).await),
            Ok(Verdict::NoUpload) => return Err(Refused::NotNow),
            Err(Refused::TooFew) => {
                // the commit was never logged; the bytes give their room back
                self.store.forget(&written).await;
                return Err(Refused::TooFew);
            }
            // Nobody knows whether it counted. The client could find out, and this node can do it sooner.
            Err(_) => match self.settle(&written, &place, &mark).await? {
                Fate::Counted(version) => version,
                // the head there is not this one. It may have counted for a moment, and another device was faster
                // with the next one than this node with its look
                Fate::Never => return Err(Refused::NotNow),
            },
        };
        let Version { time, .. } = version;
        Reply::header(HeadSetAnswer {
            number,
            hash: value.hash(),
            restores: RESTORES,
            time,
        })
    }
}

fn other_head(there: &Option<There>) -> Refused {
    let (now, value) = now(there);
    Refused::OtherHead { now, value }
}

#[cfg(test)]
#[path = "heads_test.rs"]
mod tests;
