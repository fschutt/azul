//! Packs on their way in: `pack_put`, `pack_commit`, `pack_cancel`.
//!
//! A pack is on the disks before it has a name, and nobody sees it until then. So a client that dies in the
//! middle leaves nothing that anybody could take for a file.

use azlin_content::pack::{check_new_pack, PackHeader, SAMPLE_LEN};
use azlin_content::units::PackLen;
use azlin_content::PackName;
use azlin_proto::placement::SHARDS;
use azlin_proto::units::ByteSize;
use azlin_wire::bad::Bad;
use azlin_wire::ids::{ObjectName, UploadId};
use azlin_wire::refuse::Missing;
use azlin_wire::verbs::{
    Cancelled, Condition, Covers, Kept, PackCancel, PackCancelAnswer, PackCommit, PackCommitAnswer,
    PackPut, PackPutAnswer,
};
use bytes::{Bytes, BytesMut};
use futures::StreamExt;

use super::account::Writes;
use super::answer::Refused;
use super::between::{Body, Broke};
use super::commit::{version_of, Fate, Verdict, Version};
use super::mark::Mark;
use super::names::{Bucket, Place};
use super::reply::{Reply, PIECE};
use super::room::{Room, Used};
use super::session::{epoch, Entered, Guest, Need};
use super::store::{Moves, Store, Way};
use super::uploads::{Done, Once, OnlyIf, Open, State, Upload};
use super::verbs::Inner;
use crate::s3d::placed::BodyWritten;
use crate::s3d::NodeError;

/// How many bytes the check of a pack needs: its header, and enough behind it to tell random bytes from others.
const FIRST: usize = PackHeader::LEN + SAMPLE_LEN;

impl<S: Store> Inner<S> {
    pub(super) async fn pack_put(
        &self,
        guest: &Guest,
        ask: PackPut,
        body: &mut impl Body,
    ) -> Result<Reply<S>, Refused> {
        let entered = self.enter(guest, &ask.space, Need::Write, Moves::Bytes)?;
        let newest = epoch(self.store.map())?;
        if ask.map < newest {
            return Err(Refused::OldMap { newest });
        }
        let length = ask.length.get();
        let seat = self.uploads.room(&entered.who);
        let seat = seat.ok_or(Refused::TooManyUploads)?;
        // it has no name yet, but the client says of which class that will be, and the commit holds it to that
        let room = entered.account.room(Writes::of(ask.class))?;
        let size = ByteSize::new(length);
        self.fits(&entered.bucket, room, size).await?;
        let first = beginning(body, length).await?;
        sealed(&first, length)?;
        let turn = self.store.turn(&entered.bucket, Way::In).await;
        let _turn = turn.ok_or(Refused::Busy)?;
        let coming = Coming::new(&*self.store, &entered.bucket, first, body);
        let written = self.write(room, length, &ask.hash, coming).await?;
        let kept = kept(&written);
        let upload = Upload {
            id: new_id(),
            who: entered.who,
            space: ask.space,
            pack: ask.pack,
            class: ask.class,
            hash: ask.hash,
            state: State::Open(Box::new(Open::new(written, seat))).into(),
        };
        let answer = PackPutAnswer {
            upload: upload.id,
            kept,
        };
        match self.uploads.add(upload) {
            Ok(()) => Reply::header(answer),
            Err(left) => {
                if let Some(written) = left {
                    self.store.forget(&written).await;
                }
                Err(Refused::Busy)
            }
        }
    }

    /// Whether the account has room for so many bytes more. The leader of the metadata group decides it when the
    /// pack comes; this refuses before the client has sent its body.
    pub(super) async fn fits(
        &self,
        bucket: &Bucket,
        room: Room,
        bytes: ByteSize,
    ) -> Result<(), Refused> {
        let used = self.store.used(bucket).await;
        let used = used.map_err(|why| Refused::by_store(&why, "reading what an account has"))?;
        if room.takes(used, bytes) {
            Ok(())
        } else {
            Err(full(room, used))
        }
    }

    /// The refusal of a full account, with the numbers that the client shows.
    pub(super) async fn full(&self, bucket: &Bucket, room: Room) -> Refused {
        match self.store.used(bucket).await {
            Ok(used) => full(room, used),
            Err(why) => Refused::by_store(&why, "reading what an account has"),
        }
    }

    /// Writes a body to the disks and compares it with the hash in the header.
    async fn write<B: Body>(
        &self,
        room: Room,
        length: u64,
        hash: &PackName,
        mut coming: Coming<'_, S, B>,
    ) -> Result<BodyWritten, Refused> {
        let bucket = coming.bucket;
        let stream = futures::stream::unfold(&mut coming, |coming| async move {
            let piece = coming.next().await?;
            Some((piece, coming))
        });
        let stream = Box::pin(stream.fuse());
        let line = room.proposed();
        let written = self.store.write(bucket, line, length, stream).await;
        let Coming { hasher, broke, .. } = coming;
        let written = match (written, broke) {
            // the store gave up because the body broke off, and that is what counts
            (Err(_), Some(broke)) => return Err(broke.into()),
            (Err(NodeError::QuotaExceeded), None) => return Err(self.full(bucket, room).await),
            (Err(why), None) => return Err(Refused::by_store(&why, "writing a pack")),
            (Ok(written), Some(broke)) => {
                self.store.forget(&written).await;
                return Err(broke.into());
            }
            (Ok(written), None) => written,
        };
        if hasher.finalize().as_bytes() == hash.as_bytes() && written.size.get() == length {
            Ok(written)
        } else {
            self.store.forget(&written).await;
            Err(Refused::OtherHash)
        }
    }

    pub(super) async fn pack_commit(
        &self,
        guest: &Guest,
        ask: PackCommit,
    ) -> Result<Reply<S>, Refused> {
        let entered = self.enter(guest, &ask.space, Need::Write, Moves::Little)?;
        match ask.covers {
            Covers::Nothing => {}
            // it is about the logs of a space, which this node does not have yet
            Covers::Log { .. } => return Err(Refused::NotBuilt),
        }
        let class = ask.name.class();
        let room = entered.account.room(Writes::of(class))?;
        let upload = self.uploads.find(&ask.upload, &entered.who);
        let upload = upload.filter(|upload| upload.space == ask.space);
        let upload = upload.ok_or(Refused::Missing(Missing::Upload))?;
        if class != upload.class {
            // it got its room as another thing than it is to be now
            return Err(Refused::Bad(Bad::NotAllowed { field: "name" }));
        }
        match &ask.name {
            ObjectName::Pack { id } if *id != upload.pack => {
                return Err(Refused::Bad(Bad::NotAllowed { field: "name" }));
            }
            ObjectName::Pack { .. } | ObjectName::Repository { .. } | ObjectName::Drop { .. } => {}
        }

        let mut state = upload.state.lock().await;
        let open = match &mut *state {
            State::Open(open) => open,
            // it hears once more what it did not hear the first time
            State::Done(done) if done.name == ask.name => {
                return Reply::header(done.answer.clone());
            }
            State::Done(_) | State::Over => return Err(Refused::Missing(Missing::Upload)),
        };
        let once = match &open.asked {
            Some(once) if once.name == ask.name => once.clone(),
            // it may stand under the other name by now, so it cannot get this one
            Some(_) => return Err(Refused::Missing(Missing::Upload)),
            None => {
                let once = self.once(&entered, &ask).await?;
                open.asked = Some(once.clone());
                once
            }
        };
        let mark = Mark::Pack {
            hash: upload.hash,
            upload: upload.id,
        };
        let verdict = self.commit(&open.written, &once.place, &mark, &once.only_if);
        match verdict.await? {
            Verdict::Counts(version) => {
                let answer = PackCommitAnswer {
                    version: version.number,
                    time: version.time,
                };
                *state = State::Done(Done::now(ask.name, answer.clone()));
                Reply::header(answer)
            }
            Verdict::NotMet => {
                *state = State::Over;
                Err(self.not_met(&ask.condition, &once.place).await)
            }
            Verdict::Full => {
                *state = State::Over;
                Err(self.full(&entered.bucket, room).await)
            }
            Verdict::NoUpload => {
                *state = State::Over;
                Err(Refused::Missing(Missing::Upload))
            }
        }
    }

    /// What the metadata group is to be asked for. The client names a version; the group compares marks, and two
    /// versions never have the same one.
    async fn once(&self, entered: &Entered<S>, ask: &PackCommit) -> Result<Once, Refused> {
        let place = Place::object(&entered.who.account, &ask.space, &ask.name);
        let only_if = match ask.condition {
            Condition::New => OnlyIf::Nothing,
            Condition::Any => OnlyIf::Always,
            Condition::Replaces { version } => {
                let row = self.store.row(&place).await;
                let row = row.map_err(|why| Refused::by_store(&why, "looking for an object"))?;
                let row = row.ok_or(Refused::NothingToReplace)?;
                let now = version_of(row.version, row.created_at)?.number;
                if now != version {
                    return Err(Refused::OtherVersion { now });
                }
                OnlyIf::Mark(row.etag)
            }
        };
        Ok(Once {
            name: ask.name.clone(),
            place,
            only_if,
        })
    }

    /// The refusal of a commit whose condition did not hold: what is there instead.
    async fn not_met(&self, condition: &Condition, place: &Place) -> Refused {
        match self.store.row(place).await {
            Err(why) => Refused::by_store(&why, "looking for an object"),
            Ok(Some(row)) => match version_of(row.version, row.created_at) {
                Ok(Version { number, .. }) => Refused::OtherVersion { now: number },
                Err(refused) => refused,
            },
            Ok(None) => match condition {
                Condition::Replaces { .. } => Refused::NothingToReplace,
                // something was there, and somebody deleted it meanwhile: the client sends the pack again
                Condition::New | Condition::Any => Refused::Missing(Missing::Upload),
            },
        }
    }

    pub(super) async fn pack_cancel(
        &self,
        guest: &Guest,
        ask: PackCancel,
    ) -> Result<Reply<S>, Refused> {
        let session = self.caller(guest)?;
        let outcome = match self.uploads.find(&ask.upload, &session.who) {
            None => Cancelled::NotThere,
            Some(upload) => self.cancelled(&upload).await?,
        };
        Reply::header(PackCancelAnswer { outcome })
    }

    async fn cancelled(&self, upload: &Upload) -> Result<Cancelled, Refused> {
        let mut state = upload.state.lock().await;
        let open = match &*state {
            State::Open(open) => open,
            State::Done(_) => return Ok(Cancelled::Committed),
            State::Over => return Ok(Cancelled::NotThere),
        };
        let Some(once) = &open.asked else {
            self.store.forget(&open.written).await;
            *state = State::Over;
            return Ok(Cancelled::Now);
        };
        let mark = Mark::Pack {
            hash: upload.hash,
            upload: upload.id,
        };
        let fate = self.settle(&open.written, &once.place, &mark).await?;
        match fate {
            Fate::Counted(version) => {
                let answer = PackCommitAnswer {
                    version: version.number,
                    time: version.time,
                };
                let done = Done::now(once.name.clone(), answer);
                *state = State::Done(done);
                Ok(Cancelled::Committed)
            }
            Fate::Never => {
                *state = State::Over;
                Ok(Cancelled::Now)
            }
        }
    }
}

/// A body on its way to the disks.
struct Coming<'a, S, B> {
    store: &'a S,
    bucket: &'a Bucket,
    /// What was taken from the body already, to look at it.
    first: Option<Bytes>,
    body: &'a mut B,
    hasher: blake3::Hasher,
    /// Why the rest did not come.
    broke: Option<Broke>,
}

impl<'a, S: Store, B: Body> Coming<'a, S, B> {
    fn new(store: &'a S, bucket: &'a Bucket, first: Bytes, body: &'a mut B) -> Coming<'a, S, B> {
        Coming {
            store,
            bucket,
            first: Some(first),
            body,
            hasher: blake3::Hasher::new(),
            broke: None,
        }
    }

    async fn next(&mut self) -> Option<Result<Bytes, NodeError>> {
        let piece = match self.first.take() {
            Some(first) => first,
            None => match self.body.next(PIECE).await {
                Ok(Some(piece)) => piece,
                Ok(None) => return None,
                Err(broke) => {
                    self.broke = Some(broke);
                    return Some(Err(NodeError::Body("it broke off".to_string())));
                }
            },
        };
        self.hasher.update(&piece);
        let size = ByteSize::of_len(piece.len());
        self.store.charge(self.bucket, size);
        Some(Ok(piece))
    }
}

/// The first bytes of a pack, as many as its check needs.
async fn beginning(body: &mut impl Body, length: u64) -> Result<Bytes, Broke> {
    let wanted = usize::try_from(length).unwrap_or(FIRST).min(FIRST);
    let mut first = BytesMut::with_capacity(wanted);
    while first.len() < wanted {
        match body.next(wanted.saturating_sub(first.len())).await? {
            Some(piece) => first.extend_from_slice(&piece),
            // a body that ends too early is `Broke::Wrong`, so this does not come
            None => break,
        }
    }
    Ok(first.freeze())
}

/// Only sealed bytes are stored here. Whoever runs this node must not be able to read a file, not even one that a
/// broken program sent as it was.
fn sealed(first: &[u8], length: u64) -> Result<(), Refused> {
    let length =
        u32::try_from(length).map_err(|_| Refused::Bad(Bad::OverLimit { field: "length" }))?;
    match check_new_pack(first, PackLen::new(length)) {
        Ok(_) => Ok(()),
        Err(why) => Err(Refused::NotSealed(why)),
    }
}

/// Whether all shards of a pack are on the disks, or only as many as it needs.
fn kept(written: &BodyWritten) -> Kept {
    let all = written.chunks.len().saturating_mul(SHARDS);
    if written.session.is_some() && written.receipts.len() >= all {
        Kept::All
    } else {
        Kept::Enough
    }
}

fn full(room: Room, used: Used) -> Refused {
    Refused::Full {
        used: used.all(),
        limit: room.plan().get(),
    }
}

fn new_id() -> UploadId {
    let mut id = [0; 16];
    azlin_proto::random_bytes(&mut id);
    UploadId::from_bytes(id)
}

#[cfg(test)]
#[path = "packs_test.rs"]
mod tests;
