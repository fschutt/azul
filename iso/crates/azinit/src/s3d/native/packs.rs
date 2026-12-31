//! Packs on their way in: `pack_put`, `pack_commit`, `pack_cancel`.
//!
//! A pack is on the disks before it has a name, and nobody sees it until then. So a client that dies in the
//! middle leaves nothing that anybody could take for a file.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use azlin_content::pack::{check_new_pack, NotSealed as NoSealedPack, PackHeader, SAMPLE_LEN};
use azlin_content::units::PackLen;
use azlin_content::PackName;
use azlin_proto::placement::SHARDS;
use azlin_proto::units::ByteSize;
use azlin_regbase::{LeaderTime, MapBeside};
use azlin_sync_node::{begins_like_a_record_pack, RECORD_PACK_MAX};
use azlin_wire::bad::Bad;
use azlin_wire::ids::{Again, ObjectClass, ObjectName, UploadId};
use azlin_wire::refuse::{Lost, Missing};
use azlin_wire::verbs::{
    Cancelled, Kept, PackCancel, PackCancelAnswer, PackCommit, PackCommitAnswer, PackPut,
    PackPutAnswer,
};
use bytes::{Bytes, BytesMut};
use futures::StreamExt;
use tokio::sync::mpsc;

use super::account::Writes;
use super::allowed::objects::WritesObjects;
use super::allowed::{may, About, Allowed, Asked, Who};
use super::answer::Refused;
use super::between::{Body, Broke};
use super::commit::{Fate, Verdict};
use super::counts::Counted;
use super::limit::{answer_of, BehindTheLine, Closing, Crossing, Line};
use super::mark::{Holds, Mark};
use super::reply::{receipts, Reply, PIECE};
use super::room::Room;
use super::session::mark;
use super::store::{Moves, Store, Way};
use super::uploads::{Done, Open, State, Upload};
use crate::s3d::placed::BodyWritten;
use crate::s3d::NodeError;

/// How many bytes the check of a pack needs: its header, and enough behind it to tell random bytes from others.
const FIRST: usize = PackHeader::LEN + SAMPLE_LEN;

/// How many pieces of a body wait for the disks at most.
const PIECES: usize = 4;

/// A pack that is allowed to come, and its places in the node. They are free again when this is dropped.
struct Arrival<S: Store> {
    allowed: Allowed<S, may::Change>,
    ask: PackPut,
    room: Room,
    seat: Counted<Who>,
    who: Who,
    _turn: S::Turn,
}

impl Asked for PackPut {
    fn about(&self) -> About {
        About::Space(self.space)
    }

    fn moves(&self) -> Moves {
        Moves::Bytes
    }
}

impl Asked for PackCommit {
    fn about(&self) -> About {
        About::Space(self.space)
    }
}

impl Asked for PackCancel {
    fn about(&self) -> About {
        About::Upload(self.upload)
    }
}

pub(super) async fn pack_put<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: PackPut,
    body: &mut impl Body,
) -> Result<Reply<S>, Refused> {
    let newest = mark(allowed.free().map())?;
    match ask.map.beside(&newest) {
        // the client can have read a newer map than this server. Where the pieces go is worked out here, by the map of
        // this server, and with the next poll it has the other one too
        MapBeside::Same | MapBeside::Newer => {}
        MapBeside::Older | MapBeside::AnotherWithThisNumber => {
            return Err(Refused::OldMap { newest });
        }
    }
    match ask.class {
        ObjectClass::Pack | ObjectClass::Records | ObjectClass::Repository => {}
        // only `request_upload` brings one. Under a name that came this way nobody could send the file of the request any more
        ObjectClass::Drop => return Err(Refused::Bad(Bad::NotAllowed { field: "class" })),
    }
    let length = ask.length.get();
    let who = allowed.who().ok_or(Refused::Stranger)?;
    let seat = allowed.uploads().room(&who);
    let seat = seat.ok_or(Refused::TooManyUploads)?;
    // it has no name yet, but the client says of which class that will be, and the commit holds it to that
    let room = allowed.room(Writes::of(ask.class))?;
    let size = ByteSize::new(length);
    allowed.fits(room, size).await?;
    let first = beginning(body, length).await?;
    sealed(ask.class, &first, length)?;
    let limit = allowed.rules().answer;
    let arrival = Arrival {
        _turn: allowed.turn(Way::In, size).await?,
        allowed,
        ask,
        room,
        seat,
        who,
    };
    let work = |coming, line| keep_pack(arrival, coming, line);
    bring(first, body, limit, BehindTheLine::IsDone, work).await
}

/// Hands a body to the task that writes it, and answers in the time that a client waits.
///
/// `work` gets the pieces of the body and its line ([`super::limit`]). `behind` says what a client hears whose time runs out behind that line.
pub(super) async fn bring<S, W>(
    first: Bytes,
    body: &mut impl Body,
    limit: Duration,
    behind: BehindTheLine,
    work: impl FnOnce(mpsc::Receiver<Piece>, Line) -> W,
) -> Result<Reply<S>, Refused>
where
    S: Store,
    W: Future<Output = Result<Reply<S>, Refused>> + Send + 'static,
{
    let line = Line::default();
    let (pieces, coming) = mpsc::channel(PIECES);
    let task = tokio::spawn(work(coming, line.clone()));
    let passed = pass_on(first, body, &pieces, limit).await;
    // without its end the body has broken off, and the task gives up what is on the disks
    drop(pieces);
    let said = answer_of(task, &line, limit, behind);
    match passed {
        PassedOn::Whole | PassedOn::NobodyTakesIt => said.await,
        PassedOn::Broke(broke) => {
            // drop: the node has cleaned up when the client hears that, as far as its time allows it. What the task
            // says is that the body broke off, and that is said here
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
async fn keep_pack<S: Store>(
    arrival: Arrival<S>,
    pieces: mpsc::Receiver<Piece>,
    line: Line,
) -> Result<Reply<S>, Refused> {
    let Arrival {
        allowed,
        ask,
        room,
        seat,
        who,
        _turn,
    } = arrival;
    let length = ask.length.get();
    let coming = Coming::new(&allowed, pieces);
    let written = write(room, length, &ask.hash, coming).await?;
    match line.cross() {
        Crossing::Goes => {}
        Crossing::Closed => {
            allowed.forget(&written).await;
            return Err(Refused::TooFew);
        }
    }
    let kept = kept(&written);
    let upload = Upload {
        id: new_id(),
        who,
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
    match allowed.uploads().add(upload) {
        Ok(()) => Reply::header(answer),
        Err(left) => {
            if let Some(written) = left {
                allowed.forget(&written).await;
            }
            Err(Refused::Busy)
        }
    }
}

/// Writes a body to the disks and compares it with the hash in the header. What does not fit is given up again.
pub(super) async fn write<S: Store, R: WritesObjects>(
    room: Room,
    length: u64,
    hash: &PackName,
    mut coming: Coming<'_, S, R>,
) -> Result<BodyWritten, Refused> {
    let allowed = coming.allowed;
    let stream = futures::stream::unfold(&mut coming, |coming| async move {
        let piece = coming.next().await?;
        Some((piece, coming))
    });
    // without its type the compiler does not have to compare the borrows in the closure
    let stream = stream.fuse().boxed();
    let written = allowed.write(room, length, stream).await;
    let Coming { hasher, ends, .. } = coming;
    let written = match (written, ends) {
        // the store gave up because the body broke off, and nobody waits for this answer
        (Err(_), Ends::BrokeOff) => return Err(Refused::Left),
        (Err(NodeError::QuotaExceeded), Ends::Whole) => return Err(allowed.full(room).await),
        (Err(why), Ends::Whole) => return Err(Refused::by_store(&why, "writing a pack")),
        (Ok(written), Ends::BrokeOff) => {
            allowed.forget(&written).await;
            return Err(Refused::Left);
        }
        (Ok(written), Ends::Whole) => written,
    };
    if hasher.finalize().as_bytes() == hash.as_bytes() && written.size.get() == length {
        Ok(written)
    } else {
        allowed.forget(&written).await;
        Err(Refused::OtherHash)
    }
}

pub(super) async fn pack_commit<S: Store>(
    allowed: Allowed<S, may::Change>,
    ask: PackCommit,
) -> Result<Reply<S>, Refused> {
    let who = allowed.who().ok_or(Refused::Stranger)?;
    let upload = allowed.uploads().find(&ask.upload, &who);
    let upload = upload.filter(|upload| upload.space == ask.space);
    let upload = upload.ok_or(Refused::Missing(Missing::Upload))?;
    if !is_for(&upload, &ask.name) {
        return Err(Refused::Bad(Bad::NotAllowed { field: "name" }));
    }
    let room = allowed.room(Writes::of(upload.class))?;
    let line = Line::default();
    let limit = allowed.rules().answer;
    let work = name_pack(allowed, room, ask, upload, line.clone());
    answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await
}

/// Whether an upload can get this name. It got its room as one thing, and it cannot become another. A pack with the
/// records of a conversation has the name of a pack.
fn is_for(upload: &Upload, name: &ObjectName) -> bool {
    match (upload.class, name) {
        (ObjectClass::Pack | ObjectClass::Records, ObjectName::Pack { id }) => *id == upload.pack,
        (ObjectClass::Repository, ObjectName::Repository { .. }) => true,
        // a file of a request has its name from `request_upload`, which counts it and puts it into the list
        (
            ObjectClass::Pack | ObjectClass::Records | ObjectClass::Repository | ObjectClass::Drop,
            ObjectName::Pack { .. } | ObjectName::Repository { .. } | ObjectName::Drop { .. },
        ) => false,
    }
}

/// The mark that the object of an upload gets.
fn mark_of(upload: &Upload) -> Mark {
    Mark {
        holds: Holds::of(upload.class),
        hash: upload.hash,
    }
}

/// Gives an upload its name and asks the servers what they have of it. A client whose answer got lost asks for the same
/// once more, and hears where the pieces are now.
async fn name_pack<S: Store>(
    allowed: Allowed<S, may::Change>,
    room: Room,
    ask: PackCommit,
    upload: Arc<Upload>,
    line: Line,
) -> Result<Reply<S>, Refused> {
    let (again, time) = named(&allowed, room, &ask, &upload, line).await?;
    let stored = allowed.stored(&ask.name, &mark_of(&upload)).await?;
    let answer = PackCommitAnswer {
        again,
        time,
        pieces: stored.pieces,
    };
    let receipts = receipts(stored.receipts)?;
    // The pack is there. No server has said yet that it has its pieces, so the client asks once more.
    let receipts = receipts.ok_or(Refused::NotNow)?;
    Reply::checked(answer, "the receipts of a pack", &receipts)
}

/// Asks for the commit of an upload. The line is the commit. A client that hears "it may have been done" asks for
/// the same once more, waits here until the first one has its answer, and gets that.
async fn named<S: Store>(
    allowed: &Allowed<S, may::Change>,
    room: Room,
    ask: &PackCommit,
    upload: &Upload,
    line: Line,
) -> Result<(Again, LeaderTime), Refused> {
    let mut state = upload.state.lock().await;
    let open = match &mut *state {
        State::Open(open) => open,
        // it hears once more what it did not hear the first time
        State::Done(done) if done.name == ask.name => return Ok((Again::Already, done.time)),
        State::Done(_) | State::Over => return Err(Refused::Missing(Missing::Upload)),
    };
    let once = match &open.asked {
        Some(once) if once.name == ask.name => once.clone(),
        // it may stand under the other name by now, so it cannot get this one
        Some(_) => return Err(Refused::Missing(Missing::Upload)),
        None => allowed.once(ask.name.clone()),
    };
    match line.cross() {
        Crossing::Goes => {}
        // the upload stays as it was, and the next commit of it is the first one
        Crossing::Closed => return Err(Refused::TooFew),
    }
    open.asked = Some(once.clone());
    let mark = mark_of(upload);
    match allowed.commit(&open.written, &once.name, &mark).await? {
        Verdict::Counts { again, time } => {
            *state = State::Done(Done::now(once.name, time));
            Ok((again, time))
        }
        Verdict::OtherBytes(hash) => {
            *state = State::Over;
            Err(Refused::OtherBytes { hash })
        }
        Verdict::Hidden => {
            *state = State::Over;
            Err(Refused::Lost(Lost::NoObject))
        }
        Verdict::Full => {
            *state = State::Over;
            Err(allowed.full(room).await)
        }
        Verdict::NoUpload => {
            *state = State::Over;
            Err(Refused::Missing(Missing::Upload))
        }
        Verdict::NoRight(refused) => {
            *state = State::Over;
            Err(refused)
        }
    }
}

/// The cancel is a task of its own and holds the upload until it is through, also when its client waits no longer.
/// A server without sessions gives the pieces up one by one. If that stopped after 3 of 40 and the upload were
/// open again, a commit could count whose object has lost 3 pieces.
pub(super) async fn pack_cancel<S: Store>(
    allowed: Allowed<S, may::OwnUpload>,
) -> Result<Reply<S>, Refused> {
    let outcome = match allowed.upload() {
        None => Cancelled::NotThere,
        Some(upload) => {
            let (line, limit) = (Line::behind(), allowed.rules().answer);
            let work = async move { cancelled(&allowed, &upload).await };
            answer_of(tokio::spawn(work), &line, limit, BehindTheLine::MayBeDone).await?
        }
    };
    Reply::header(PackCancelAnswer { outcome })
}

async fn cancelled<S: Store>(
    allowed: &Allowed<S, may::OwnUpload>,
    upload: &Upload,
) -> Result<Cancelled, Refused> {
    let mut state = upload.state.lock().await;
    let open = match &*state {
        State::Open(open) => open,
        State::Done(_) => return Ok(Cancelled::Committed),
        State::Over => return Ok(Cancelled::NotThere),
    };
    let Some(once) = &open.asked else {
        allowed.free().forget(&open.written).await;
        *state = State::Over;
        return Ok(Cancelled::Now);
    };
    let mark = mark_of(upload);
    let fate = allowed.settle_upload(&open.written, once, &mark).await?;
    match fate {
        Fate::Counted(time) => {
            let done = Done::now(once.name.clone(), time);
            *state = State::Done(done);
            Ok(Cancelled::Committed)
        }
        Fate::Never => {
            *state = State::Over;
            Ok(Cancelled::Now)
        }
    }
}

/// What the one who reads a body hands to the one who writes it.
pub(super) enum Piece {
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
pub(super) struct Coming<'a, S: Store, R: WritesObjects> {
    allowed: &'a Allowed<S, R>,
    pieces: mpsc::Receiver<Piece>,
    hasher: blake3::Hasher,
    ends: Ends,
}

impl<'a, S: Store, R: WritesObjects> Coming<'a, S, R> {
    pub fn new(allowed: &'a Allowed<S, R>, pieces: mpsc::Receiver<Piece>) -> Coming<'a, S, R> {
        Coming {
            allowed,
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
        self.allowed.charge(size);
        Some(Ok(piece))
    }
}

/// The first bytes of a pack, as many as its check needs. A file for a request begins with as many.
pub(super) async fn beginning(body: &mut impl Body, length: u64) -> Result<Bytes, Broke> {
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
///
/// A pack of a log is no pack of files. Its frames are open, and what somebody wrote stays sealed in them. So it has a mark
/// of its own at its beginning, and the node reads it whole when it takes the place of the rows ([`super::log`]).
fn sealed(class: ObjectClass, first: &[u8], length: u64) -> Result<(), Refused> {
    let too_long = Refused::Bad(Bad::OverLimit { field: "length" });
    match class {
        ObjectClass::Records if length > RECORD_PACK_MAX.get() => return Err(too_long),
        ObjectClass::Records if begins_like_a_record_pack(first) => return Ok(()),
        ObjectClass::Records => return Err(Refused::NotSealed(NoSealedPack::BadMagic)),
        ObjectClass::Pack | ObjectClass::Repository | ObjectClass::Drop => {}
    }
    let length = u32::try_from(length).map_err(|_| too_long)?;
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

fn new_id() -> UploadId {
    let mut id = [0; 16];
    azlin_proto::random_bytes(&mut id);
    UploadId::from_bytes(id)
}

#[cfg(test)]
#[path = "packs_test.rs"]
mod tests;
