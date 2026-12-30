//! The head of a space: `head_get` and `head_set`.
//!
//! The head says which files a space has. Each new one names the one it was built on, by its number and its hash,
//! and it counts only when that one is still there. So when two devices change the same space at the same time, one
//! of them hears `conflict` and builds its change once more on the head of the other.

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
use super::allowed::objects::Reads;
use super::allowed::{may, About, Allowed, Asked};
use super::answer::Refused;
use super::between::Body;
use super::commit::{Fate, Verdict, Version};
use super::limit::{answer_of, BehindTheLine, Crossing, Line};
use super::mark::Mark;
use super::names::Lies;
use super::objects::small;
use super::reply::{whole, Reply};
use super::room::Room;
use super::store::{Store, Way};
use super::uploads::OnlyIf;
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

impl Asked for HeadGet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for HeadSet {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

pub(super) async fn head_get<S: Store>(
    allowed: Allowed<S, may::Read>,
    ask: HeadGet,
) -> Result<Reply<S>, Refused> {
    let there = head(&allowed).await?;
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
async fn head<S: Store, R: Reads>(allowed: &Allowed<S, R>) -> Result<Option<There>, Refused> {
    match allowed.row(&Lies::Head, "looking for a head").await? {
        None => Ok(None),
        Some(row) => head_of(allowed, row).await.map(Some),
    }
}

async fn head_of<S: Store, R: Reads>(
    allowed: &Allowed<S, R>,
    row: ObjectMeta,
) -> Result<There, Refused> {
    let mark = Mark::parse(&row.etag);
    let (Some(Mark::Head { number, hash }), true) = (mark, row.size.get() <= HEAD_MOST) else {
        log::error!(target: "azlin::native", "azlin/1: something is in the place of a head that is none");
        return Err(Refused::NotReadable);
    };
    let value = HeadValue::new(small(allowed, &Lies::Head, &row).await?);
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

pub(super) async fn head_set<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: HeadSet,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let room = allowed.room(Writes::Index)?;
    let bytes = whole(body, HEAD_MOST).await?;
    if bytes.is_empty() {
        // whoever read it could not tell it from a space without a head
        return Err(Refused::Bad(Bad::Body));
    }
    let line = Line::default();
    let limit = allowed.rules().answer;
    let work = new_head(allowed, room, ask, HeadValue::new(bytes), line.clone());
    answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await
}

/// Writes a head and asks for its commit. The line is the commit: before it nothing was done.
async fn new_head<S: Store>(
    allowed: Allowed<S, may::Change>,
    room: Room,
    ask: HeadSet,
    value: HeadValue,
    line: Line,
) -> Result<Reply<S>, Refused> {
    let there = head(&allowed).await?;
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
    let length = value.as_bytes().len() as u64;
    let size = ByteSize::new(length);
    allowed.fits(room, size).await?;
    let _turn = allowed.turn(Way::In).await?;
    let mark = Mark::Head {
        number,
        hash: value.hash(),
    };
    let bytes: Result<Bytes, NodeError> = Ok(Bytes::copy_from_slice(value.as_bytes()));
    let body = futures::stream::iter([bytes]);
    let written = match allowed.write(room, length, body).await {
        Ok(written) => written,
        Err(NodeError::QuotaExceeded) => return Err(allowed.full(room).await),
        Err(why) => return Err(Refused::by_store(&why, "writing a head")),
    };
    allowed.charge(size);
    match line.cross() {
        Crossing::Goes => {}
        Crossing::Closed => {
            allowed.forget(&written).await;
            return Err(Refused::TooFew);
        }
    }
    let version = match allowed.commit(&written, &Lies::Head, &mark, &only_if).await {
        Ok(Verdict::Counts(version)) => version,
        // another device was faster
        Ok(Verdict::NotMet) => return Err(other_head(&head(&allowed).await?)),
        Ok(Verdict::Full) => return Err(allowed.full(room).await),
        Ok(Verdict::NoUpload) => return Err(Refused::NotNow),
        Ok(Verdict::NoRight(refused)) => return Err(refused),
        Err(Refused::TooFew) => {
            // the commit was never logged; the bytes give their room back
            allowed.forget(&written).await;
            return Err(Refused::TooFew);
        }
        // Nobody knows whether it counted. The client could find out, and this node can do it sooner.
        Err(_) => match allowed.settle(&written, &Lies::Head, &mark).await? {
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

fn other_head(there: &Option<There>) -> Refused {
    let (now, value) = now(there);
    Refused::OtherHead { now, value }
}

#[cfg(test)]
#[path = "heads_test.rs"]
mod tests;
