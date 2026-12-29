//! What the door (`door.rs`) and the verbs (`verbs.rs`) say to each other.
//!
//! The door holds the socket and reads what strangers send. It has no key, no disk and no name of the
//! store. The verbs know who may do what, and no socket. They meet in the types of this file, and
//! nothing else goes from one to the other: a connection with the value that only its two ends know, a
//! question, a stream of bytes in and one out. All of that fits through a pair of local sockets, so the
//! door can become a program of its own, and whoever takes it over has an open socket and no more.

use std::future::Future;

use azlin_proto::contract4::native::{RequestPrefix, Status};
use bytes::Bytes;

/// How many bytes both ends of a connection derive from its TLS session, and nobody else can: the
/// exporter of TLS 1.3. A proof over them holds on this connection alone.
pub const EXPORTER_BYTES: usize = 64;

/// One connection, before it said who it is.
#[derive(Debug, Clone, Copy)]
pub struct Link {
    pub exporter: [u8; EXPORTER_BYTES],
}

/// One question: its first bytes were read and are in order. The header is what the client wrote.
#[derive(Debug, Clone)]
pub struct Asked {
    pub prefix: RequestPrefix,
    pub header: Bytes,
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

/// The bytes that follow the header of a question.
pub trait Body: Send {
    /// The next bytes, `most` at the most and never zero of them. `None`: the client ended the body in
    /// the ordinary way.
    ///
    /// A body that breaks off is [`Gone`] and never `None`. That the length is the one the header names
    /// is asked by the verb: only it can read the header.
    fn next(&mut self, most: usize) -> impl Future<Output = Result<Option<Bytes>, Gone>> + Send;
}

/// The answer to one question: once [`Out::begin`], any number of pieces, once [`Out::end`].
///
/// An answer that is dropped before its end is cut: the client sees that it is not whole, and takes
/// none of it for the object.
pub trait Out: Send {
    fn begin(
        &mut self,
        status: Status,
        header: Bytes,
    ) -> impl Future<Output = Result<(), Gone>> + Send;

    fn piece(&mut self, piece: Bytes) -> impl Future<Output = Result<(), Gone>> + Send;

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
        asked: Asked,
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
        exporter: [u8; EXPORTER_BYTES],
    ) -> impl Future<Output = Result<Vec<u8>, NotProved>> + Send;
}
