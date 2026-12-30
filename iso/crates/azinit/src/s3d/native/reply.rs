//! What a verb says when it is done, and the one way in which that, or a refusal, goes to the client.

use azlin_proto::contract4::native::Status;
use azlin_proto::units::ByteSize;
use azlin_wire::bad::{Bad, NotWritten};
use azlin_wire::head::Header;
use azlin_wire::question::{Answer, Answered};
use azlin_wire::values::List;
use azlin_wire::verbs::{PackReceipt, PackReceipts};
use bytes::Bytes;
use tokio::sync::mpsc;

use super::allowed::Free;
use super::answer::{Refused, Told};
use super::between::{Body, Broke, Gone, Out, Start};
use super::limits::Share;
use super::store::Store;
use crate::s3d::NodeError;

/// How much of a body is taken at a time, and how large the pieces of an answer are at most.
pub const PIECE: usize = 64 << 10;

/// The answer to a question that was done.
pub struct Reply<S: Store> {
    start: Start,
    rest: Rest<S>,
}

enum Rest<S: Store> {
    Nothing,
    Bytes(Bytes),
    Object(Object<S>),
}

/// A part of an object on its way to a client.
pub struct Object<S: Store> {
    /// For whom the bytes count.
    pub share: Share,
    /// It was read before the answer began. So a client whose object cannot be read hears that, and does not
    /// see an answer that breaks off.
    pub first: Bytes,
    pub rest: mpsc::Receiver<Result<Bytes, NodeError>>,
    /// The length of the part, `first` included.
    pub length: u64,
    /// The question still counts for its account while the object goes out, and so does the body.
    pub seat: S::Seat,
    pub turn: S::Turn,
}

impl<S: Store> Reply<S> {
    /// An answer that is all in its header.
    ///
    /// # Errors
    /// See [`start`].
    pub fn header<A: Answer>(answer: A) -> Result<Reply<S>, Refused> {
        Ok(Reply {
            start: start(answer)?,
            rest: Rest::Nothing,
        })
    }

    /// # Errors
    /// See [`start`].
    pub fn bytes<A: Answer>(answer: A, bytes: Bytes) -> Result<Reply<S>, Refused> {
        Ok(Reply {
            start: start(answer)?,
            rest: Rest::Bytes(bytes),
        })
    }

    /// # Errors
    /// See [`start`].
    pub fn object<A: Answer>(answer: A, object: Object<S>) -> Result<Reply<S>, Refused> {
        Ok(Reply {
            start: start(answer)?,
            rest: Rest::Object(object),
        })
    }
}

impl<S: Store> Reply<S> {
    /// An answer with a document behind it. `what` is for the log: "a list of objects".
    ///
    /// # Errors
    /// The document or the header cannot be written.
    pub fn document<A: Answer>(
        answer: A,
        what: &'static str,
        document: &impl Header,
    ) -> Result<Reply<S>, Refused> {
        let written = document.encode().map_err(|why| ours(what, &why))?;
        Reply::bytes(answer, Bytes::from(written))
    }

    /// The same for a document whose fields say something about each other. The client refuses one in which they do not
    /// fit together, so this node does not send it.
    ///
    /// # Errors
    /// See [`Reply::document`].
    pub fn checked<A: Answer>(
        answer: A,
        what: &'static str,
        document: &impl azlin_wire::body::Body,
    ) -> Result<Reply<S>, Refused> {
        let written = document.write().map_err(|why| ours(what, &why))?;
        Reply::bytes(answer, Bytes::from(written))
    }
}

/// The receipts of the servers for one object, in the order of the servers and one for each. `None`: no server has given
/// one.
///
/// # Errors
/// There are more than an answer can carry.
pub fn receipts(mut all: Vec<PackReceipt>) -> Result<Option<PackReceipts>, Refused> {
    all.sort_by(|one, next| one.text.node.cmp(&next.text.node));
    all.dedup_by(|next, one| next.text.node == one.text.node);
    if all.is_empty() {
        return Ok(None);
    }
    let receipts = List::new(all).ok_or_else(|| {
        log::error!(target: "azlin::native", "azlin/1: more servers gave a receipt than an answer can carry");
        Refused::NotReadable
    })?;
    Ok(Some(PackReceipts { receipts }))
}

/// The first bytes of an answer.
///
/// # Errors
/// Its fields contradict each other. That is a fault of this node, and the client is told to try another one.
fn start<A: Answer>(answer: A) -> Result<Start, Refused> {
    Start::of(&Answered::Done(answer)).map_err(|why| ours("an answer", &why))
}

/// Something that this node made itself is wrong.
#[must_use]
pub fn ours(what: &'static str, why: &NotWritten) -> Refused {
    not_written(what, why);
    Refused::NotReadable
}

fn not_written(what: &'static str, why: &NotWritten) {
    log::error!(target: "azlin::native", "azlin/1: {what} cannot be written: {why}");
}

/// Sends what came of a question, and says with which status.
///
/// # Errors
/// The client left before he had all of it.
pub async fn tell<S: Store>(
    store: &Free<S>,
    said: Result<Reply<S>, Refused>,
    out: &mut impl Out,
) -> Result<Status, Gone> {
    let Reply { start, rest } = match said {
        Ok(reply) => reply,
        Err(refused) => match with_its_body(refused.told()) {
            Told::Nothing => return Err(Gone::Left),
            Told::Refusal(refusal, body) => {
                let start = Start::refusal(refusal).map_err(|why| {
                    // without an answer the stream ends, and the client tries again
                    not_written("a refusal", &why);
                    Gone::Left
                })?;
                let rest = Rest::Bytes(body);
                Reply { start, rest }
            }
        },
    };
    let status = start.status;
    out.begin(start).await?;
    match rest {
        Rest::Nothing => {}
        Rest::Bytes(bytes) => pieces(bytes, out).await?,
        Rest::Object(object) => pour(store, object, out).await?,
    }
    out.end()?;
    Ok(status)
}

/// The refusal as it goes out. The header says whether a body follows, and a client takes an answer without it for a
/// broken one. So a refusal without the body that belongs to it is not sent: the client hears "another server can tell
/// you".
fn with_its_body(told: Told) -> Told {
    let (status, fits) = match &told {
        Told::Nothing => return Told::Nothing,
        Told::Refusal(refusal, body) => (refusal.status(), refusal.body().fits(body.len() as u64)),
    };
    match fits {
        Ok(()) => told,
        Err(why) => {
            log::error!(target: "azlin::native", "azlin/1: a refusal ({status:?}) has another body than its header says: {why}");
            Refused::NotReadable.told()
        }
    }
}

async fn pieces(mut bytes: Bytes, out: &mut impl Out) -> Result<(), Gone> {
    while !bytes.is_empty() {
        let piece = bytes.split_to(bytes.len().min(PIECE));
        out.piece(piece).await?;
    }
    Ok(())
}

/// Sends an object. When a piece of it cannot be read, the answer is cut: the client sees that it is not whole.
async fn pour<S: Store>(
    store: &Free<S>,
    object: Object<S>,
    out: &mut impl Out,
) -> Result<(), Gone> {
    let Object {
        share,
        first,
        mut rest,
        length,
        seat: _seat,
        turn: _turn,
    } = object;
    let mut left = length;
    let mut next = Some(Ok(first));
    while let Some(piece) = next {
        let piece = piece.map_err(|why| {
            log::warn!(target: "azlin::native", "azlin/1: an object broke off {left} bytes before its end: {why}");
            Gone::Left
        })?;
        let Some(after) = left.checked_sub(piece.len() as u64) else {
            log::error!(target: "azlin::native", "azlin/1: an object has more bytes than its row says");
            return Err(Gone::Left);
        };
        left = after;
        store.charge(&share, ByteSize::of_len(piece.len()));
        pieces(piece, out).await?;
        next = if left == 0 { None } else { rest.recv().await };
    }
    if left > 0 {
        log::warn!(target: "azlin::native", "azlin/1: an object ended {left} bytes early");
        return Err(Gone::Left);
    }
    Ok(())
}

/// Reads the document behind a header.
///
/// # Errors
/// It is longer than it may be, broke off, or says something that its fields do not allow.
pub async fn document<T: azlin_wire::body::Body>(body: &mut impl Body) -> Result<T, Refused> {
    let bytes = whole(body, T::MOST).await?;
    Ok(T::read(&bytes)?)
}

/// The same for a document whose fields say nothing about each other.
///
/// # Errors
/// See [`document`].
pub async fn read<T: Header>(body: &mut impl Body, most: u64) -> Result<T, Refused> {
    let bytes = whole(body, most).await?;
    Ok(T::decode(&bytes)?)
}

/// Reads a small body whole.
///
/// # Errors
/// It is longer than `most`, or broke off.
pub async fn whole(body: &mut impl Body, most: u64) -> Result<Vec<u8>, Broke> {
    let mut all = Vec::new();
    while let Some(piece) = body.next(PIECE).await? {
        all.extend_from_slice(&piece);
        let bytes = all.len() as u64;
        if bytes > most {
            return Err(Broke::Wrong(Bad::TooLong { bytes, most }));
        }
    }
    Ok(all)
}

#[cfg(test)]
#[path = "reply_test.rs"]
mod tests;
