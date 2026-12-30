//! Packs on their way in: `pack_put`, `pack_commit`, `pack_cancel`.
//!
//! A pack is on the disks before it has a name, and nobody sees it until then. So a client that dies in the
//! middle leaves nothing that anybody could take for a file.

use std::sync::Arc;
use std::time::Duration;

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
use tokio::sync::mpsc;

use super::account::Writes;
use super::answer::Refused;
use super::between::{Body, Broke};
use super::commit::{version_of, Fate, Verdict, Version};
use super::counts::Counted;
use super::limit::{answer_of, BehindTheLine, Closing, Crossing, Line};
use super::mark::Mark;
use super::names::{Bucket, Place};
use super::reply::{Reply, PIECE};
use super::room::{Room, Used};
use super::session::{epoch, Entered, Guest, Need, Who};
use super::store::{Moves, Store, Way};
use super::uploads::{Done, Once, OnlyIf, Open, State, Upload};
use super::verbs::Inner;
use crate::s3d::placed::BodyWritten;
use crate::s3d::NodeError;

/// How many bytes the check of a pack needs: its header, and enough behind it to tell random bytes from others.
const FIRST: usize = PackHeader::LEN + SAMPLE_LEN;

/// How many pieces of a body wait for the disks at most.
const PIECES: usize = 4;

/// A pack that is allowed to come, and its places in the node. They are free again when this is dropped.
struct Arrival<S: Store> {
    entered: Entered<S>,
    ask: PackPut,
    room: Room,
    seat: Counted<Who>,
    _turn: S::Turn,
}

impl<S: Store> Inner<S> {
    pub(super) async fn pack_put(
        self: &Arc<Self>,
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
        let arrival = Arrival {
            _turn: turn.ok_or(Refused::Busy)?,
            entered,
            ask,
            room,
            seat,
        };
        let limit = self.rules.answer;
        let line = Line::default();
        let (pieces, coming) = mpsc::channel(PIECES);
        let task = tokio::spawn(Arc::clone(self).keep_pack(arrival, coming, line.clone()));
        let passed = pass_on(first, body, &pieces, limit).await;
        // without its end the body has broken off, and the task gives up what is on the disks
        drop(pieces);
        let said = answer_of(task, &line, limit, BehindTheLine::IsDone);
        match passed {
            PassedOn::Whole | PassedOn::NobodyTakesIt => said.await,
            PassedOn::Broke(broke) => {
                // the node has cleaned up when the client hears that, as far as its time allows it
                let _ = said.await;
                Err(broke.into())
            }
            PassedOn::Stuck => match line.close() {
                Closing::NothingDone => Err(Refused::TooFew),
                Closing::TooLate => said.await,
            },
        }
    }

    /// Writes a pack to the disks and notes it as an upload. The line is that note: a client that was told that
    /// nothing was done does not know the upload, so nobody could ever give it a name.
    async fn keep_pack(
        self: Arc<Self>,
        arrival: Arrival<S>,
        pieces: mpsc::Receiver<Piece>,
        line: Line,
    ) -> Result<Reply<S>, Refused> {
        let Arrival {
            entered,
            ask,
            room,
            seat,
            _turn,
        } = arrival;
        let length = ask.length.get();
        let coming = Coming::new(&*self.store, &entered.bucket, pieces);
        let written = self.write(room, length, &ask.hash, coming).await?;
        match line.cross() {
            Crossing::Goes => {}
            Crossing::Closed => {
                self.store.forget(&written).await;
                return Err(Refused::TooFew);
            }
        }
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
    async fn write(
        &self,
        room: Room,
        length: u64,
        hash: &PackName,
        mut coming: Coming<'_, S>,
    ) -> Result<BodyWritten, Refused> {
        let bucket = coming.bucket;
        let stream = futures::stream::unfold(&mut coming, |coming| async move {
            let piece = coming.next().await?;
            Some((piece, coming))
        });
        let stream = Box::pin(stream.fuse());
        let quota = room.proposed();
        let written = self.store.write(bucket, quota, length, stream).await;
        let Coming { hasher, ends, .. } = coming;
        let written = match (written, ends) {
            // the store gave up because the body broke off, and nobody waits for this answer
            (Err(_), Ends::BrokeOff) => return Err(Refused::Left),
            (Err(NodeError::QuotaExceeded), Ends::Whole) => {
                return Err(self.full(bucket, room).await)
            }
            (Err(why), Ends::Whole) => return Err(Refused::by_store(&why, "writing a pack")),
            (Ok(written), Ends::BrokeOff) => {
                self.store.forget(&written).await;
                return Err(Refused::Left);
            }
            (Ok(written), Ends::Whole) => written,
        };
        if hasher.finalize().as_bytes() == hash.as_bytes() && written.size.get() == length {
            Ok(written)
        } else {
            self.store.forget(&written).await;
            Err(Refused::OtherHash)
        }
    }

    pub(super) async fn pack_commit(
        self: &Arc<Self>,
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
        let line = Line::default();
        let work = Arc::clone(self).name_pack(entered, room, ask, upload, line.clone());
        let limit = self.rules.answer;
        answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await
    }

    /// Asks for the commit of an upload. The line is the commit. A client that hears "it may have been done" asks for
    /// the same once more, waits here until the first one has its answer, and gets that.
    async fn name_pack(
        self: Arc<Self>,
        entered: Entered<S>,
        room: Room,
        ask: PackCommit,
        upload: Arc<Upload>,
        line: Line,
    ) -> Result<Reply<S>, Refused> {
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
            None => self.once(&entered, &ask).await?,
        };
        match line.cross() {
            Crossing::Goes => {}
            // the upload stays as it was, and the next commit of it is the first one
            Crossing::Closed => return Err(Refused::TooFew),
        }
        open.asked = Some(once.clone());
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

    /// The cancel is a task of its own and holds the upload until it is through, also when its client waits no longer.
    /// A server without sessions gives the pieces up one by one. If that stopped after 3 of 40 and the upload were
    /// open again, a commit could count whose object has lost 3 pieces.
    pub(super) async fn pack_cancel(
        self: &Arc<Self>,
        guest: &Guest,
        ask: PackCancel,
    ) -> Result<Reply<S>, Refused> {
        let session = self.caller(guest)?;
        let outcome = match self.uploads.find(&ask.upload, &session.who) {
            None => Cancelled::NotThere,
            Some(upload) => {
                let inner = Arc::clone(self);
                let work = async move { inner.cancelled(&upload).await };
                let (line, limit) = (Line::behind(), self.rules.answer);
                answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await?
            }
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

/// What the one who reads a body hands to the one who writes it.
enum Piece {
    Bytes(Bytes),
    /// The body is whole. Without this it has broken off.
    End,
}

/// How far a body got to the one who writes it.
enum PassedOn {
    Whole,
    Broke(Broke),
    /// The writer has ended, and says why.
    NobodyTakesIt,
    /// The writer takes nothing for so long that the client gets its answer now.
    Stuck,
}

/// Hands a body on to the task that writes it.
async fn pass_on(
    first: Bytes,
    body: &mut impl Body,
    to: &mpsc::Sender<Piece>,
    limit: Duration,
) -> PassedOn {
    let mut next = Piece::Bytes(first);
    loop {
        let is_end = matches!(next, Piece::End);
        match tokio::time::timeout(limit, to.send(next)).await {
            Err(_) => return PassedOn::Stuck,
            Ok(Err(_)) => return PassedOn::NobodyTakesIt,
            Ok(Ok(())) if is_end => return PassedOn::Whole,
            Ok(Ok(())) => {}
        }
        next = match body.next(PIECE).await {
            Ok(Some(piece)) => Piece::Bytes(piece),
            Ok(None) => Piece::End,
            Err(broke) => return PassedOn::Broke(broke),
        };
    }
}

/// How a body ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// It has not broken off.
    Whole,
    BrokeOff,
}

/// A body on its way to the disks.
struct Coming<'a, S> {
    store: &'a S,
    bucket: &'a Bucket,
    pieces: mpsc::Receiver<Piece>,
    hasher: blake3::Hasher,
    ends: Ends,
}

impl<'a, S: Store> Coming<'a, S> {
    fn new(store: &'a S, bucket: &'a Bucket, pieces: mpsc::Receiver<Piece>) -> Coming<'a, S> {
        Coming {
            store,
            bucket,
            pieces,
            hasher: blake3::Hasher::new(),
            ends: Ends::Whole,
        }
    }

    async fn next(&mut self) -> Option<Result<Bytes, NodeError>> {
        let piece = match self.pieces.recv().await {
            Some(Piece::Bytes(piece)) => piece,
            Some(Piece::End) => return None,
            None => {
                self.ends = Ends::BrokeOff;
                return Some(Err(NodeError::Body("it broke off".to_string())));
            }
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
