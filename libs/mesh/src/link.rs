//! A connection between two servers over TCP, for programs that work with threads.
//!
//! 1. TLS 1.3 with hybrid key exchange only. The key of this TLS is made anew at each start of the program and proves nothing; there is no certificate.
//! 2. The caller proves who it is ([`crate::proof`]). The answerer looks whether that is a member before it checks the signature.
//! 3. The answerer proves who it is. The caller sends its first question only when this is the server that it wanted.
//!
//! After that both sides send records ([`crate::record`]). One question runs on a link at a time.
//!
//! **A server that is taken out of the list** loses its open links too, in both directions: every record asks [`Members`](crate::me::Members) before it goes out and
//! before what came in reaches the program. And no link takes a question when it is older than [`LIFE`].
//!
//! **What the program does itself:**
//! - It limits how many calls it answers at the same moment, by the address they come from ([`crate::list::List::has_address`]), before [`answer`]: a stranger costs a
//!   handshake of TLS and a thread until `deadline`. Not by the id, which is only what he says until it is proven.
//! - It limits the `Data` records of a question or an answer that it reads: one record is at most [`MOST_RECORD`] long, their number has no end here.
//! - It asks [`Link::is_due`] and [`Link::is_stale`] before it puts a question on a link that has waited ([`crate::peer::Peer`] does).

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant},
};

use rustls::{pki_types::ServerName, ClientConnection, Connection, ServerConnection};

use crate::{
    me::{Me, Proven, PROTOCOL},
    proof::{self, EXPORTER, EXPORTER_BYTES},
    record::{bad, head, late, read_head, Answer, Gathered, Kind, HEAD, PIECE, PROOF},
    Id,
};
pub use crate::{me::LIFE, record::MOST_RECORD};

/// The socket, with an end to its patience: each read and write gets what is left until `deadline`.
struct Wire {
    stream: TcpStream,
    /// What was read from the stream before the link began.
    held: Vec<u8>,
    deadline: Instant,
}

impl Wire {
    fn left(&self) -> io::Result<Option<Duration>> {
        self.deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).map(Some).ok_or_else(late)
    }
}

fn patience(error: io::Error) -> io::Error {
    if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) { late() } else { error }
}

impl Read for Wire {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if !self.held.is_empty() {
            let count = self.held.len().min(into.len());
            into[..count].copy_from_slice(&self.held[..count]);
            self.held.drain(..count);
            return Ok(count);
        }
        self.stream.set_read_timeout(self.left()?)?;
        self.stream.read(into).map_err(patience)
    }
}

impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(self.left()?)?;
        self.stream.write(bytes).map_err(patience)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

trait Both: Read + Write {}
impl<T: Read + Write> Both for T {}

/// TLS over a socket, before anybody has said who he is.
struct Unproven {
    tls: Connection,
    wire: Wire,
}

impl Unproven {
    /// Does the handshake of TLS.
    fn open(tls: Connection, stream: TcpStream, held: Vec<u8>, deadline: Instant) -> io::Result<Unproven> {
        let mut open = Unproven { tls, wire: Wire { stream, held, deadline } };
        while open.tls.is_handshaking() {
            open.tls.complete_io(&mut open.wire)?;
        }
        if open.tls.alpn_protocol() != Some(PROTOCOL) {
            return Err(bad("the other side speaks another protocol"));
        }
        Ok(open)
    }

    fn exporter(&self) -> io::Result<[u8; EXPORTER_BYTES]> {
        self.tls.export_keying_material([0u8; EXPORTER_BYTES], EXPORTER, None).map_err(bad)
    }

    /// The bytes inside the TLS.
    fn inside<T>(&mut self, run: impl FnOnce(&mut dyn Both) -> io::Result<T>) -> io::Result<T> {
        match &mut self.tls {
            Connection::Client(tls) => run(&mut rustls::Stream::new(tls, &mut self.wire)),
            Connection::Server(tls) => run(&mut rustls::Stream::new(tls, &mut self.wire)),
        }
    }

    fn send(&mut self, kind: u8, bytes: &[u8]) -> io::Result<()> {
        let head = head(kind, bytes.len())?;
        self.inside(|tls| {
            tls.write_all(&head)?;
            tls.write_all(bytes)?;
            tls.flush()
        })
    }

    fn receive(&mut self, most: usize) -> io::Result<(u8, Vec<u8>)> {
        self.inside(|tls| {
            let mut head = [0u8; HEAD];
            tls.read_exact(&mut head)?;
            let (kind, length) = read_head(head, most)?;
            let mut bytes = vec![0u8; length];
            tls.read_exact(&mut bytes)?;
            Ok((kind, bytes))
        })
    }

    fn proof(&mut self) -> io::Result<Vec<u8>> {
        match self.receive(proof::most_bytes())? {
            (PROOF, bytes) => Ok(bytes),
            _ => Err(bad("the other side does not say who it is")),
        }
    }
}

/// A link that is open: both sides have proved who they are.
pub struct Link {
    open: Unproven,
    who: Proven,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Link").field("network", &self.who.network).field("peer", &self.who.peer).finish_non_exhaustive()
    }
}

/// Opens a link on `stream` to the server `wanted` of `network`, until `deadline` at the latest.
///
/// # Errors
///
/// `PermissionDenied` when `wanted` is no member, another server is there or its proof does not hold; else the error of the connection. A server that does not
/// know this one closes the connection without a word.
pub fn call(me: &Me, stream: TcpStream, network: &str, wanted: &Id, deadline: Instant) -> io::Result<Link> {
    me.may_call(network, wanted)?;
    let name = ServerName::IpAddress(stream.peer_addr()?.ip().into());
    let tls = ClientConnection::new(Arc::clone(&me.calls), name).map_err(bad)?;
    let mut open = Unproven::open(tls.into(), stream, Vec::new(), deadline)?;
    let exporter = open.exporter()?;
    open.send(PROOF, &me.call(network, wanted, &exporter)?)?;
    let who = me.meet(&open.proof()?, network, wanted, &exporter)?;
    Ok(Link { open, who })
}

/// Answers a call on `stream`, until `deadline` at the latest; `held` is what was read from it already.
///
/// # Errors
///
/// `PermissionDenied` for a caller that is no member or does not prove it; else the error of the connection.
pub fn answer(me: &Me, stream: TcpStream, held: Vec<u8>, deadline: Instant) -> io::Result<Link> {
    let tls = ServerConnection::new(Arc::clone(&me.answers)).map_err(bad)?;
    let mut open = Unproven::open(tls.into(), stream, held, deadline)?;
    let proof = open.proof()?;
    let (who, own) = me.admit(&proof, &open.exporter()?)?;
    open.send(PROOF, &own)?;
    Ok(Link { open, who })
}

impl Link {
    /// The server on the other side.
    #[must_use]
    pub const fn peer(&self) -> &Id {
        &self.who.peer
    }

    #[must_use]
    pub fn network(&self) -> &str {
        &self.who.network
    }

    /// The socket, to end the link from another thread.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.open.wire.stream.try_clone()
    }

    /// Sends one record, until `deadline` at the latest. After an error the link is of no use.
    ///
    /// # Errors
    ///
    /// The error of the connection; `PermissionDenied` when the other side is no member now; `TimedOut` for a question on a link past its [`LIFE`]; a record over
    /// [`MOST_RECORD`].
    pub fn send(&mut self, kind: Kind, bytes: &[u8], deadline: Instant) -> io::Result<()> {
        self.open.wire.deadline = deadline;
        let sent = self.who.allows(kind).and_then(|()| self.open.send(kind.byte(), bytes));
        self.who.note(sent)
    }

    /// Reads one record, until `deadline` at the latest. After an error the link is of no use.
    ///
    /// # Errors
    ///
    /// As [`Link::send`], or a record that is none.
    pub fn receive(&mut self, deadline: Instant) -> io::Result<(Kind, Vec<u8>)> {
        self.open.wire.deadline = deadline;
        let read = if self.who.is_broken { Err(io::ErrorKind::NotConnected.into()) } else { self.open.receive(MOST_RECORD) };
        let read = read.and_then(|(kind, bytes)| {
            let kind = Kind::of(kind).ok_or_else(|| bad("a record is of no known kind"))?;
            self.who.allows(kind).map(|()| (kind, bytes))
        });
        self.who.note(read)
    }

    /// Waits for the next question.
    ///
    /// # Errors
    ///
    /// As [`Link::receive`].
    pub fn question(&mut self, deadline: Instant) -> io::Result<Vec<u8>> {
        let read = self.receive(deadline).and_then(|(kind, question)| if kind == Kind::Ask { Ok(question) } else { Err(bad("a question does not start as one")) });
        self.who.note(read)
    }

    /// Answers one question after the other until the link ends, and says why it ended. `answer` sends the answer to its end; an error of it ends the link.
    /// Between two questions at most `wait` passes.
    pub fn serve(&mut self, wait: Duration, answer: &mut dyn FnMut(&mut Link, Vec<u8>) -> io::Result<()>) -> io::Error {
        loop {
            if let Err(error) = self.question(Instant::now() + wait).and_then(|question| answer(self, question)) {
                return error;
            }
        }
    }

    /// Sends a short answer whole: its first record, the body in pieces, its last record.
    ///
    /// # Errors
    ///
    /// As [`Link::send`].
    pub fn reply(&mut self, first: &[u8], body: &[u8], end: &[u8], deadline: Instant) -> io::Result<()> {
        self.send(Kind::Reply, first, deadline)?;
        for piece in body.chunks(PIECE) {
            self.send(Kind::Data, piece, deadline)?;
        }
        self.send(Kind::End, end, deadline)
    }

    /// Puts a question and reads the whole answer, whose body has at most `most` bytes.
    ///
    /// # Errors
    ///
    /// As [`Link::receive`], or an answer that is none or too long.
    pub fn ask(&mut self, words: &[u8], most: usize, deadline: Instant) -> io::Result<Answer> {
        self.send(Kind::Ask, words, deadline)?;
        let mut gathered = Gathered::new(most);
        loop {
            let next = self.receive(deadline).and_then(|(kind, bytes)| gathered.take(kind, bytes));
            if let Some(answer) = self.who.note(next)? {
                return Ok(answer);
            }
        }
    }

    /// Whether it is time for a new link: the caller looks before each question.
    #[must_use]
    pub fn is_due(&self) -> bool {
        self.who.is_due()
    }

    /// Whether the other side has closed the link or sent something that nobody asked for, or something went wrong on it before: a link that waited is looked at
    /// before it is used again.
    #[must_use]
    pub fn is_stale(&mut self) -> bool {
        self.who.is_broken = self.who.is_broken || self.looks_stale();
        self.who.is_broken
    }

    fn looks_stale(&mut self) -> bool {
        if self.open.tls.process_new_packets().map_or(true, |state| state.plaintext_bytes_to_read() > 0 || state.peer_has_closed()) {
            return true;
        }
        let stream = &self.open.wire.stream;
        if stream.set_nonblocking(true).is_err() {
            return true;
        }
        let is_quiet = matches!(stream.peek(&mut [0u8; 1]), Err(ref error) if error.kind() == io::ErrorKind::WouldBlock);
        stream.set_nonblocking(false).is_err() || !is_quiet
    }

    /// Makes the link look `age` older.
    #[cfg(test)]
    fn grow_old(&mut self, age: Duration) {
        self.who.since = self.who.since.checked_sub(age).unwrap();
    }
}

#[cfg(test)]
#[path = "link_test.rs"]
mod tests;
