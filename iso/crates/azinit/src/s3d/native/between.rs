//! What the door (`door.rs`) and the verbs (`verbs.rs`) say to each other.
//!
//! The door holds the socket and reads what strangers send. It has no key, no disk and no name of the
//! store. The verbs know who may do what, and no socket. They meet in the types of this file, and
//! nothing else goes from one to the other: a connection with the value that only its two ends know, a
//! question whose header was read, a stream of bytes in and one out. All of that fits through a pair of local sockets, so the
//! door can become a program of its own, and whoever takes it over has an open socket and no more.

use std::future::Future;

use azlin_proto::contract4::native::Status;
use azlin_wire::bad::{Bad, NotWritten};
use azlin_wire::question::{Answer, Answered, Question};
use azlin_wire::refuse::Refusal;
use azlin_wire::verbs::PingAnswer;
use bytes::Bytes;

/// What both ends of a connection derive from its TLS session, and nobody else can: the exporter of
/// TLS 1.3. A proof over it holds on this connection alone.
pub type ExporterValue = [u8; 64];

/// One connection, before it said who it is.
#[derive(Debug, Clone, Copy)]
pub struct Link {
    pub exporter: ExporterValue,
}

/// The first bytes of an answer: the status and the header, as they go over the wire. The status stands
/// beside them once more, because the door ends a stream with its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    pub status: Status,
    pub bytes: Bytes,
}

impl Start {
    /// # Errors
    /// Fields that contradict each other: a fault of the verb that made them.
    pub fn of<A: Answer>(answered: &Answered<A>) -> Result<Start, NotWritten> {
        Ok(Start {
            status: answered.status(),
            bytes: Bytes::from(answered.start()?),
        })
    }

    /// The header of a refusal belongs to its status, so it is the same for every verb.
    ///
    /// # Errors
    /// See [`Start::of`].
    pub fn refusal(refusal: Refusal) -> Result<Start, NotWritten> {
        Start::of(&Answered::<PingAnswer>::Refused(refusal))
    }
}

/// What the door does with a connection after one question of it was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    /// It goes on as it was.
    Same,
    /// It has said who it is (`hello`): it gives its place among the strangers back, and may ask more
    /// at the same time.
    Known,
    /// The door waits until the client has the answer, and ends the connection with the number of this
    /// status.
    End(Status),
}

/// Why nothing more comes from a client, or goes to it. Whoever gets this stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// The client took the question back, or the connection ended.
    Left,
    /// The client sent or took nothing for too long, or too little in a minute.
    TooSlow,
}

/// Why the rest of a body does not come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broke {
    Gone(Gone),
    /// It is longer or shorter than its header says. The client is still there and gets an answer.
    Wrong(Bad),
}

/// The bytes that follow the header of a question.
pub trait Body: Send {
    /// The next bytes, `most` at the most and never zero of them. `None`: the client ended the body in
    /// the ordinary way, and it was as long as the header says. A call that is given up loses no byte.
    ///
    /// A row of documents (`BodyLength::Frames`) has no length as a whole. It ends when the client ends it behind a
    /// whole document, and between two documents the client may be silent for days.
    ///
    /// Example: a header says 1,000 bytes and the client ends after 900. That is [`Broke::Wrong`] and
    /// never `None`, so no verb can take a part for the whole.
    fn next(&mut self, most: usize) -> impl Future<Output = Result<Option<Bytes>, Broke>> + Send;
}

/// The answer to one question: once [`Out::begin`], any number of pieces, once [`Out::end`].
///
/// An answer that is dropped before its end is cut: the client sees that it is not whole, and takes
/// none of it for the object.
pub trait Out: Send {
    fn begin(&mut self, start: Start) -> impl Future<Output = Result<(), Gone>> + Send;

    fn piece(&mut self, piece: Bytes) -> impl Future<Output = Result<(), Gone>> + Send;

    /// Returns when the client has taken the question back, or its connection is over. It may be called again after it was given up.
    ///
    /// The door ends no question for that ([`Behind::answer`]). A verb that only waits asks for it, and stops by itself. Example: a laptop
    /// asks for a new credential, the leader is slow, and the laptop hangs up and asks another server. The first question must not go on:
    /// it would look like a second laptop with the same key.
    ///
    /// It is no promise that somebody still listens: a phone in a tunnel leaves without a word, and the node only
    /// notices when nothing came for too long.
    fn left(&mut self) -> impl Future<Output = ()> + Send;

    /// # Errors
    /// [`Gone`]: the client left before.
    fn end(&mut self) -> Result<(), Gone>;
}

/// What stands behind the door.
pub trait Behind: Send + Sync + 'static {
    /// What it remembers of a connection, as long as that lasts.
    type Guest: Send + Sync + 'static;

    fn enter(&self, link: Link) -> Self::Guest;

    /// Answers one question. The door does not end this in the middle, not even when the client left:
    /// what was begun on the disks is brought to its end or taken back.
    fn answer(
        &self,
        guest: &Self::Guest,
        question: Question,
        body: &mut impl Body,
        out: &mut impl Out,
    ) -> impl Future<Output = After> + Send;
}

/// Why the node could not prove itself on a connection. The connection ends then: a client asks
/// nothing of a node that has not proved which one it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotProved {
    /// Too many connections wait for their proof.
    #[error("too many connections wait for the proof of this node")]
    Busy,
    /// The keys, or the randomness of the system.
    #[error("{0}")]
    Failed(String),
}

/// Whoever holds the keys of the node. The door asks it for one proof per connection.
pub trait Prove: Send + Sync + 'static {
    fn prove(
        &self,
        exporter: ExporterValue,
    ) -> impl Future<Output = Result<Vec<u8>, NotProved>> + Send;
}
