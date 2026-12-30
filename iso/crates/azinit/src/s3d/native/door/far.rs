//! The store and the keys, as the door sees them when it is a program of its own.
//!
//! [`Far`] passes each question on over a wire of its own, and the answer back. It understands neither. The other half stands in
//! `native/served.rs`, and the words between them in `words.rs`.
//!
//! The first question of a connection opens a line for this connection, so the store knows which questions come from the same client. When
//! the store ends, all these lines end, and each client that asks once more is sent to another server.

use std::convert::Infallible;
use std::io;
use std::time::Duration;

use azlin_proto::contract4::native::Status;
use azlin_wire::body::BodyLength;
use azlin_wire::question::Question;
use bytes::Bytes;
use tokio::io::{split, ReadHalf, WriteHalf};
use tokio::sync::OnceCell;
use tokio::time::timeout;

use super::words::{self, read_after, Asks, Lost, Proof, Reader, Says, Seldom};
use crate::s3d::native::between::{
    After, Behind, Body, ExporterValue, Link, NotProved, Out, Prove, Start,
};
use crate::util::line::{Line, Wire};

/// How long the store has until it begins with a question. When it starts anew it needs longer than that, and the client is better off with
/// another server.
const TAKES: Duration = Duration::from_secs(10);

/// So much of a body or of an answer is in the hands of the door at one time.
const PIECE: usize = 64 << 10;

/// So many bytes wait on the line to the store: each new connection needs less than 1 KiB of it.
const WAITING: usize = 208 << 10;

/// The longest proof: two signatures and their names.
const PROOF_MOST: usize = 16 << 10;

/// The store in the other program.
#[derive(Debug)]
pub struct Far {
    store: Line,
    /// A store that is not there.
    gone: Seldom,
}

/// What the door remembers of a connection: only the store knows who it is.
#[derive(Debug)]
pub struct FarGuest {
    exporter: ExporterValue,
    /// Opened with the first question.
    line: OnceCell<Line>,
}

/// The keys in the other program.
#[derive(Debug)]
pub struct FarKeys {
    keys: Line,
}

/// Why a question did not get to the store.
#[derive(Debug, thiserror::Error)]
enum NoStore {
    #[error("the line to the store: {0}")]
    Line(#[from] io::Error),
    #[error("{0}")]
    Lost(#[from] Lost),
    #[error("it began with nothing for {} seconds", TAKES.as_secs())]
    Late,
    #[error("the question cannot be written")]
    Question,
}

impl Far {
    /// The store at the other end of the line.
    ///
    /// # Errors
    /// The kernel gives the line no room.
    pub fn new(store: Line) -> io::Result<Far> {
        store.holds(WAITING)?;
        Ok(Far {
            store,
            gone: Seldom::default(),
        })
    }

    fn did_not_get(&self, why: &NoStore) {
        self.gone.say(|| {
            log::warn!(target: "azlin::native", "azlin/1: a question got no answer from the store: {why}");
        });
    }

    /// Passes the question on. The wire with its answer, once the store begins with it.
    async fn ask(
        &self,
        guest: &FarGuest,
        question: &Question,
    ) -> Result<(Reader<ReadHalf<Wire>>, WriteHalf<Wire>), NoStore> {
        let line = guest.line.get_or_try_init(|| async {
            let (ours, theirs) = Line::pair()?;
            self.store.send(&guest.exporter, &theirs).await?;
            Line::of(ours)
        });
        let (from, mut to) = split(line.await?.open()?);
        let mut from = Reader::new(from);
        let text = question.start().map_err(|_| NoStore::Question)?;
        words::write(&mut to, Asks::Question, &text).await?;
        match from.kind().await? {
            Says::Taken => Ok((from, to)),
            Says::Begin | Says::Piece | Says::Whole | Says::Cut => {
                Err(Lost::Wrong("an answer before it took the question").into())
            }
        }
    }
}

/// Passes the body on until it ends, or until the store wants no more of it.
async fn pass_on(body: &mut impl Body, to: &mut WriteHalf<Wire>) {
    loop {
        let sent = match body.next(PIECE).await {
            Ok(Some(piece)) => words::write(to, Asks::Piece, &piece).await,
            Ok(None) => {
                // the store may have ended the question meanwhile
                let _ = words::write(to, Asks::End, b"").await;
                return;
            }
            Err(why) => {
                let _ = words::write(to, Asks::Broke, &words::broke(why)).await;
                return;
            }
        };
        if sent.is_err() {
            return;
        }
    }
}

/// Passes the answer to the client, up to the last word.
///
/// When the client has left, the wire is let go. The store hears that when it asks, or at its next word, and brings what it began to its end by
/// itself.
async fn pass_back(from: &mut Reader<ReadHalf<Wire>>, out: &mut impl Out) -> Result<After, Lost> {
    loop {
        let said = tokio::select! {
            biased;
            said = from.kind() => said?,
            () = out.left() => return Ok(After::Same),
        };
        let taken = match said {
            Says::Begin => out.begin(read_start(from).await?).await,
            Says::Piece => {
                let mut taken = Ok(());
                while taken.is_ok() {
                    match from.some(PIECE).await? {
                        Some(piece) => taken = out.piece(piece).await,
                        None => break,
                    }
                }
                taken
            }
            Says::Whole => {
                let after = read_after(&from.whole(3).await?)?;
                // the client may have left meanwhile
                let _ = out.end();
                return Ok(after);
            }
            Says::Cut => return read_after(&from.whole(3).await?),
            Says::Taken => return Err(Lost::Wrong("it took the question twice")),
        };
        if taken.is_err() {
            return Ok(After::Same);
        }
    }
}

async fn read_start(from: &mut Reader<ReadHalf<Wire>>) -> Result<Start, Lost> {
    let bytes = Bytes::from(from.whole(words::BEGIN_MOST).await?);
    match bytes.split_first_chunk::<2>() {
        Some((number, _)) => {
            let status = Status::from_number(u16::from_be_bytes(*number));
            Ok(Start {
                status: status.ok_or(Lost::Wrong("a status that nobody has"))?,
                bytes: bytes.slice(2..),
            })
        }
        None => Err(Lost::Wrong("an answer without a status")),
    }
}

impl Behind for Far {
    type Guest = FarGuest;

    fn enter(&self, link: Link) -> FarGuest {
        FarGuest {
            exporter: link.exporter,
            line: OnceCell::new(),
        }
    }

    async fn answer(
        &self,
        guest: &FarGuest,
        question: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> After {
        let asked = tokio::select! {
            biased;
            asked = timeout(TAKES, self.ask(guest, &question)) => asked,
            () = out.left() => return After::Same,
        };
        let (mut from, mut to) = match asked.unwrap_or(Err(NoStore::Late)) {
            Ok(wire) => wire,
            Err(why) => {
                self.did_not_get(&why);
                return After::End(Status::Overloaded);
            }
        };
        let has_body = question.body() != BodyLength::None;
        let body = async {
            if has_body {
                pass_on(body, &mut to).await;
            }
            // the answer ends the question, and not the body
            std::future::pending::<Infallible>().await
        };
        let answered = tokio::select! {
            biased;
            answered = pass_back(&mut from, out) => answered,
            never = body => match never {},
        };
        answered.unwrap_or_else(|why| {
            self.did_not_get(&why.into());
            // The answer has no end, so the client sees that it is cut. When the store itself is gone, the next question says it.
            After::Same
        })
    }
}

impl FarKeys {
    /// The program with the keys at the other end of the line.
    ///
    /// # Errors
    /// The kernel gives the line no room.
    pub fn new(keys: Line) -> io::Result<FarKeys> {
        keys.holds(WAITING)?;
        Ok(FarKeys { keys })
    }

    async fn ask(&self, exporter: ExporterValue) -> Result<Result<Vec<u8>, NotProved>, NoStore> {
        let (ours, theirs) = Wire::pair()?;
        self.keys.send(&exporter, &theirs).await?;
        // with our own end of it open, nobody would hear that the other program is gone
        drop(theirs);
        let mut from = Reader::new(ours);
        Ok(match from.kind().await? {
            Proof::Made => Ok(from.whole(PROOF_MOST).await?),
            Proof::Busy => Err(NotProved::Busy),
            Proof::Failed => {
                let why = from.whole(words::WHY_MOST).await?;
                Err(NotProved::Failed(
                    String::from_utf8_lossy(&why).into_owned(),
                ))
            }
        })
    }
}

impl Prove for FarKeys {
    async fn prove(&self, exporter: ExporterValue) -> Result<Vec<u8>, NotProved> {
        match self.ask(exporter).await {
            Ok(proof) => proof,
            Err(why) => Err(NotProved::Failed(why.to_string())),
        }
    }
}
