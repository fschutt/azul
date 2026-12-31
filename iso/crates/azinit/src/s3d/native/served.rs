//! The store's half when the door is another program, and the half of whoever has the keys.
//!
//! The door reads what strangers send, so it is the first program that somebody takes over. What comes from it is read here like the words
//! of a stranger: each question once more from its bytes, each body measured once more, and there are only so many connections and
//! questions at the same time ([`Most`]). It gets no key, no file, and no question that a client could not ask.
//!
//! What such a door can do is ask in the name of each client that has said `hello` through it since it was taken over. It does not have to let
//! go of the exporter with which that client proved himself, so it can go on after he has left: until his credential ends, at most 12 hours
//! later, or is revoked.
//!
//! The other half stands in `door/far.rs`, and the words between them in `door/words.rs`.

use std::fmt;
use std::io;
use std::mem::size_of;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::contract4::native::{
    RequestPrefix, REQUEST_HEADER_MAX_BYTES, REQUEST_PREFIX_BYTES,
};
use azlin_wire::body::BodyLength;
use azlin_wire::question::{room, Question};
use bytes::Bytes;
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{sleep, timeout};

use super::between::{
    After, Behind, Body, Broke, ExporterValue, Gone, Link, NotProved, Out, Prove, Start,
};
use super::door::length::Measure;
use super::door::words::{self, read_broke, Asks, Lost, Proof, Reader, Says, Seldom};
use super::settings::Limits;
use crate::util::line::{Line, Shared, Wire};

/// How long a door may take for the question itself. It has read it before it asks.
const ASKS_WITHIN: Duration = Duration::from_secs(10);

/// The bytes with which the door names a connection.
const LINK: usize = Link::LEN;

/// The bytes with which it asks for the proof of one.
const TO_PROVE: usize = size_of::<ExporterValue>();

/// How long the line is left alone after something on it that is no message of ours.
const PAUSE: Duration = Duration::from_millis(100);

/// So many proofs are made or wait at the same time. The keys themselves have a shorter line, and say that they are busy.
const PROOFS: usize = 4096;

/// The most questions at the same time, on however large a server.
const QUESTIONS: usize = 65_536;

/// How much a door may ask at the same time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Most {
    pub connections: usize,
    /// On all connections together.
    pub questions: usize,
    pub questions_of_one: usize,
}

impl Most {
    /// For a door with these limits.
    #[must_use]
    pub fn of(limits: &Limits) -> Most {
        Most {
            connections: limits.connections,
            questions: limits.connections.saturating_mul(4).min(QUESTIONS),
            questions_of_one: usize::try_from(limits.streams).unwrap_or(1).max(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Open,
    /// No new question is taken. Those that run get their answers.
    Closing,
}

/// The store at work for a door. It ends when this is dropped.
#[derive(Debug)]
pub struct Served {
    phase: watch::Sender<Phase>,
    ended: JoinHandle<()>,
}

impl Served {
    /// Takes no new question, and waits at most `within` for those that run.
    pub async fn close(self, within: Duration) {
        // nobody listens when the door has gone already
        let _ = self.phase.send(Phase::Closing);
        let stop = self.ended.abort_handle();
        if timeout(within, self.ended).await.is_err() {
            log::warn!(target: "azlin::native", "azlin/1: questions were given up in the middle of their work");
            stop.abort();
        }
    }
}

/// What a door says wrong.
#[derive(Debug, Default)]
struct Wrong(Seldom);

impl Wrong {
    fn said(&self, what: &dyn fmt::Display) {
        self.0.say(|| {
            log::error!(target: "azlin::native", "azlin/1: the door says something that it never says: {what}");
        });
    }
}

/// What every question needs.
struct Inside<B> {
    behind: B,
    most: Most,
    questions: Arc<Semaphore>,
    wrong: Wrong,
}

/// Answers the questions of the door at the other end of `line` out of `behind`. Call it in a runtime.
///
/// # Errors
/// `line` is the end of something else.
pub fn serve<B: Behind>(line: OwnedFd, behind: B, most: Most) -> io::Result<Served> {
    let line = Line::of(line)?;
    let (phase, looks) = watch::channel(Phase::Open);
    let inside = Arc::new(Inside {
        behind,
        most,
        questions: Arc::new(Semaphore::new(most.questions)),
        wrong: Wrong::default(),
    });
    Ok(Served {
        phase,
        ended: tokio::spawn(connections(inside, line, looks)),
    })
}

/// Takes each new connection of the door.
async fn connections<B: Behind>(
    inside: Arc<Inside<B>>,
    line: Line,
    mut phase: watch::Receiver<Phase>,
) {
    let mut open: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            came = line.receive::<LINK>(), if open.len() < inside.most.connections => {
                let came = came.and_then(|(link, end)| Ok((Link::from_bytes(&link), Line::of(end)?)));
                match came {
                    Ok((link, line)) => {
                        open.spawn(connection(Arc::clone(&inside), link, line, phase.clone()));
                    }
                    Err(why) => {
                        // init has this end too, for the next door, so the line itself never ends
                        inside.wrong.said(&why);
                        sleep(PAUSE).await;
                    }
                }
            }
            Some(_) = open.join_next(), if !open.is_empty() => {}
            () = closing(&mut phase) => break,
        }
    }
    drop(line);
    while open.join_next().await.is_some() {}
}

/// Returns when the store closes.
async fn closing(phase: &mut watch::Receiver<Phase>) {
    while *phase.borrow_and_update() == Phase::Open {
        if phase.changed().await.is_err() {
            return;
        }
    }
}

/// The questions of one client, until the door lets the line go.
async fn connection<B: Behind>(
    inside: Arc<Inside<B>>,
    link: Link,
    line: Line,
    mut phase: watch::Receiver<Phase>,
) {
    let guest = Arc::new(inside.behind.enter(link));
    let mut running: JoinSet<After> = JoinSet::new();
    loop {
        tokio::select! {
            opened = line.opened(), if running.len() < inside.most.questions_of_one => match opened {
                Ok(wire) => {
                    // When all places are taken, the client waits here. The door tells it after some seconds that this server has no time.
                    let Ok(place) = Arc::clone(&inside.questions).acquire_owned().await else {
                        break;
                    };
                    running.spawn(question(Arc::clone(&inside), Arc::clone(&guest), wire, place));
                }
                Err(why) => {
                    if why.kind() != io::ErrorKind::UnexpectedEof {
                        inside.wrong.said(&why);
                    }
                    break;
                }
            },
            Some(done) = running.join_next(), if !running.is_empty() => match done {
                Ok(After::Same | After::Known) => {}
                // the door ends the connection, and one that does not gets no further answer on it
                Ok(After::End(_)) => break,
                Err(broken) => {
                    log::error!(target: "azlin::native", "azlin/1: the answer to a question broke off: {broken}");
                }
            },
            () = closing(&mut phase) => break,
        }
    }
    drop(line);
    while running.join_next().await.is_some() {}
}

/// One question, up to the last word of its answer.
async fn question<B: Behind>(
    inside: Arc<Inside<B>>,
    guest: Arc<B::Guest>,
    wire: Wire,
    _place: OwnedSemaphorePermit,
) -> After {
    let mut to = Shared::new(wire);
    let mut from = Reader::new(to.clone());
    let question = match timeout(ASKS_WITHIN, read_question(&mut from)).await {
        Ok(Ok(question)) => question,
        // the client left before the store had begun
        Ok(Err(Lost::Gone)) => return After::Same,
        Ok(Err(why @ Lost::Wrong(_))) => {
            inside.wrong.said(&why);
            return After::Same;
        }
        Err(_) => {
            inside.wrong.said(&"a question without its words");
            return After::Same;
        }
    };
    if words::write(&mut to, Says::Taken, b"").await.is_err() {
        return After::Same;
    }
    let mut body = FarBody {
        from,
        length: question.body(),
        measure: Measure::new(question.body()),
        stands: Stands::BetweenFrames,
    };
    let mut out = FarOut {
        to,
        stage: Stage::Open,
    };
    let after = inside
        .behind
        .answer(&guest, question, &mut body, &mut out)
        .await;
    let last = match out.stage {
        Stage::Whole => Says::Whole,
        Stage::Open => Says::Cut,
        // nobody hears a last word
        Stage::Gone => return after,
    };
    let _ = words::write(&mut out.to, last, &words::after(after)).await;
    after
}

/// The question, read from its bytes in the same way as the door has read it.
async fn read_question(from: &mut Reader<Shared>) -> Result<Question, Lost> {
    const MOST: usize = REQUEST_PREFIX_BYTES + REQUEST_HEADER_MAX_BYTES as usize;
    match from.kind().await? {
        Asks::Question => {}
        Asks::Piece | Asks::End | Asks::Broke => {
            return Err(Lost::Wrong("a body before its question"));
        }
    }
    let text = from.whole(MOST).await?;
    let read = || {
        let prefix = RequestPrefix::parse(&text).ok()?;
        let header = text.get(REQUEST_PREFIX_BYTES..)?;
        let is_whole = room(&prefix).ok()? == header.len();
        is_whole.then(|| Question::decode(prefix.verb, header).ok())?
    };
    read().ok_or(Lost::Wrong("a question that is none"))
}

/// Where the body of a question stands.
#[derive(Debug, Clone, Copy)]
enum Stands {
    BetweenFrames,
    InAPiece,
    Over(Result<(), Broke>),
}

/// The body of a question, from the door.
struct FarBody {
    from: Reader<Shared>,
    length: BodyLength,
    measure: Measure,
    stands: Stands,
}

impl FarBody {
    /// The next bytes. None: it is over, and how stands in `stands`.
    async fn read(&mut self, most: usize) -> Result<Option<Bytes>, Lost> {
        loop {
            match self.stands {
                Stands::BetweenFrames => match self.from.kind().await? {
                    Asks::Piece => self.stands = Stands::InAPiece,
                    Asks::End => {
                        let whole = self.measure.end().map_err(Broke::Wrong);
                        self.stands = Stands::Over(whole);
                    }
                    Asks::Broke => {
                        let why = read_broke(&self.from.whole(words::BROKE_MOST).await?)?;
                        self.stands = Stands::Over(Err(why));
                    }
                    Asks::Question => return Err(Lost::Wrong("two questions on one wire")),
                },
                Stands::InAPiece => match self.from.some(most).await? {
                    Some(piece) => match self.measure.piece(&piece) {
                        Ok(()) => return Ok(Some(piece)),
                        Err(bad) => self.stands = Stands::Over(Err(Broke::Wrong(bad))),
                    },
                    None => self.stands = Stands::BetweenFrames,
                },
                Stands::Over(_) => return Ok(None),
            }
        }
    }
}

impl Body for FarBody {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        // the door sends nothing for a question without a body
        if self.length == BodyLength::None {
            return Ok(None);
        }
        match self.read(most).await {
            Ok(Some(piece)) => Ok(Some(piece)),
            Ok(None) => match self.stands {
                Stands::Over(how) => how.map(|()| None),
                Stands::BetweenFrames | Stands::InAPiece => Err(Broke::Gone(Gone::Left)),
            },
            // without the door there is no client either
            Err(Lost::Gone | Lost::Wrong(_)) => {
                self.stands = Stands::Over(Err(Broke::Gone(Gone::Left)));
                Err(Broke::Gone(Gone::Left))
            }
        }
    }
}

/// How far an answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Open,
    /// The verb has said all of it.
    Whole,
    /// The door has let the wire go, because the client left.
    Gone,
}

/// The answer to a question, on its way to the door.
struct FarOut {
    to: Shared,
    stage: Stage,
}

impl FarOut {
    async fn say(&mut self, kind: Says, bytes: &[u8]) -> Result<(), Gone> {
        match self.stage {
            Stage::Open => {}
            Stage::Whole | Stage::Gone => return Err(Gone::Left),
        }
        words::write(&mut self.to, kind, bytes).await.map_err(|_| {
            self.stage = Stage::Gone;
            Gone::Left
        })
    }
}

impl Out for FarOut {
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        let Start { status, bytes } = start;
        let now = bytes.len().min(words::BEGIN_MOST - 2);
        let (now, later) = bytes.split_at(now);
        let first = [&status.number().to_be_bytes()[..], now].concat();
        self.say(Says::Begin, &first).await?;
        if later.is_empty() {
            Ok(())
        } else {
            self.say(Says::Piece, later).await
        }
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        if piece.is_empty() {
            return Ok(());
        }
        self.say(Says::Piece, &piece).await
    }

    async fn left(&mut self) {
        self.to.left().await;
    }

    /// The last word goes out when the verb has returned, together with what the door does next.
    fn end(&mut self) -> Result<(), Gone> {
        match self.stage {
            Stage::Open => {
                self.stage = Stage::Whole;
                Ok(())
            }
            Stage::Whole | Stage::Gone => Err(Gone::Left),
        }
    }
}

/// Whoever has the keys, at work for a door. It ends when this is dropped.
#[derive(Debug)]
pub struct Proves(JoinHandle<()>);

impl Drop for Proves {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Makes the proofs for the door at the other end of `line`. Call it in a runtime.
///
/// # Errors
/// `line` is the end of something else.
pub fn prove_for<P: Prove>(line: OwnedFd, prover: P) -> io::Result<Proves> {
    let line = Line::of(line)?;
    Ok(Proves(tokio::spawn(proofs(line, Arc::new(prover)))))
}

async fn proofs<P: Prove>(line: Line, prover: Arc<P>) {
    let wrong = Wrong::default();
    let mut running: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            came = line.receive::<TO_PROVE>(), if running.len() < PROOFS => {
                let came = came.and_then(|(exporter, end)| Ok((exporter, Wire::of(end)?)));
                match came {
                    Ok((exporter, wire)) => {
                        let prover = Arc::clone(&prover);
                        running.spawn(async move { prove(&*prover, exporter, wire).await });
                    }
                    Err(why) => {
                        wrong.said(&why);
                        sleep(PAUSE).await;
                    }
                }
            }
            Some(_) = running.join_next(), if !running.is_empty() => {}
        }
    }
}

async fn prove<P: Prove>(prover: &P, exporter: ExporterValue, mut to: Wire) {
    let (kind, bytes) = match prover.prove(exporter).await {
        Ok(proof) => (Proof::Made, proof),
        Err(NotProved::Busy) => (Proof::Busy, vec![]),
        Err(NotProved::Failed(why)) => (Proof::Failed, words::short(&why).into_bytes()),
    };
    // the client may have left meanwhile, and the door with it
    let _ = words::write(&mut to, kind, &bytes).await;
}

#[cfg(test)]
#[path = "served_test.rs"]
mod tests;
