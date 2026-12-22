//! The connection between two servers of a network: a handshake that proves both keys, then sealed records.
//!
//! It runs on the port that the servers of a network ask each other on already (the redirect listener, port 80, or the `port` of the
//! signed list), so no firewall rule and no field of the list is new. The caller sends an HTTP request with
//! `Upgrade: azproxy-link-1` and its first message behind it; from there on both sides speak the records of this file.
//!
//! The keys are the ones the owner signed into the list: the list names the fingerprint of the key of each server
//! ([`crate::records::fingerprint`]), and that key opens a wrap ([`Suite::wrap_key`], suite 3: P-384 and ML-KEM-1024 together). A server
//! proves its key by opening a secret that was wrapped to it:
//!
//! ```text
//! caller    1: its public key, a public key made for this connection
//! answerer  2: its public key, secret A wrapped to the caller, secret B wrapped to the key of this connection
//! caller    3: secret C wrapped to the answerer
//! answerer  4: the first record of its direction
//! ```
//!
//! Every wrap is bound to the network and to all bytes sent before it, and the two keys of the records (one for each direction) come from
//! A, B, C and all three messages. Only the caller can open A, only the answerer can open C, and B is gone when the connection ends, so a
//! key that is stolen later opens no old connection. The first record that opens proves the other side: the caller sends nothing before
//! record 4 opened, so an impostor who only knows public keys never gets a question to keep, and the answerer acts on nothing before the
//! first question opened.
//!
//! A record is its length (4 bytes), then the sealed bytes; the number of the record is the nonce, so a record that is dropped, repeated
//! or moved does not open. The first byte of the plain text says what the record is.

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

use azlin_sdt::{keys::BridgeKey, Suite};
use azul_crypto::Rng;
use zeroize::Zeroizing;

use crate::records::fingerprint;

/// The word of the `Upgrade` header.
pub static PROTOCOL: &str = "azproxy-link-1";
/// The path of the request that starts a link; the name of the network follows.
pub static PATH_PREFIX: &str = "/.well-known/azproxy-link/";
/// The most plain bytes of one record.
pub const MAX_RECORD: usize = 160 * 1024;
/// The most bytes of a question, whatever the caps of the servers for the head of a visitor are: both sides know this one.
pub const MOST_QUESTION: usize = 128 * 1024;
/// The bytes of a body that go into one record.
pub const PIECE: usize = 32 * 1024;
const KEY: usize = azlin_sdt::suite::KEY_BYTES;
const NONCE: usize = azlin_sdt::suite::NONCE_BYTES;
const TAG: usize = azlin_sdt::suite::TAG_BYTES;

/// What a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The start of a question: the verb and its lines.
    Ask,
    /// The start of an answer: its word and its lines.
    Reply,
    /// A piece of a body.
    Data,
    /// The end of a question or an answer; an answer has the load of the server in it.
    End,
}

impl Kind {
    const fn byte(self) -> u8 {
        match self {
            Kind::Ask => 1,
            Kind::Reply => 2,
            Kind::Data => 3,
            Kind::End => 4,
        }
    }

    const fn of(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Ask),
            2 => Some(Kind::Reply),
            3 => Some(Kind::Data),
            4 => Some(Kind::End),
            _ => None,
        }
    }
}

fn bad(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_string())
}

fn late() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the other server did not answer in time")
}

/// One direction of a link: its key and the number of the next record.
struct Side {
    key: Zeroizing<[u8; KEY]>,
    next: u64,
}

impl Side {
    fn nonce(&mut self) -> io::Result<[u8; NONCE]> {
        let mut nonce = [0u8; NONCE];
        nonce[NONCE - 8..].copy_from_slice(&self.next.to_be_bytes());
        self.next = self.next.checked_add(1).ok_or_else(|| bad("the link has carried as many records as it may"))?;
        Ok(nonce)
    }
}

/// A link that is open: both sides have proved their key.
pub struct Channel {
    stream: TcpStream,
    out: Side,
    back: Side,
    /// The bytes that came after the last record that was read.
    held: Vec<u8>,
    /// The fingerprint of the key of the other server.
    pub peer: String,
}

impl std::fmt::Debug for Channel {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Channel").field("peer", &self.peer).field("sent", &self.out.next).field("read", &self.back.next).finish_non_exhaustive()
    }
}

/// Fills `into` from `held` and then the stream, until `deadline`.
fn fill(stream: &mut TcpStream, held: &mut Vec<u8>, into: &mut [u8], deadline: Instant) -> io::Result<()> {
    let ready = held.len().min(into.len());
    into[..ready].copy_from_slice(&held[..ready]);
    held.drain(..ready);
    let mut at = ready;
    while at < into.len() {
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()).ok_or_else(late)?;
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut into[at..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(count) => at += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Err(late()),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// The words that bind a wrap to its network, its place in the handshake and everything that was sent before it.
fn bound(network: &str, place: &str, before: &[&[u8]]) -> Vec<u8> {
    let mut words = format!("{PROTOCOL}|{network}|{place}|").into_bytes();
    words.extend_from_slice(&Suite::DEFAULT.digest(before));
    words
}

fn crypto<T>(result: Result<T, azlin_sdt::SdtError>) -> io::Result<T> {
    result.map_err(|error| bad(&error.detail))
}

fn secret(rng: &mut dyn Rng) -> io::Result<Zeroizing<[u8; KEY]>> {
    let mut bytes = Zeroizing::new([0u8; KEY]);
    crypto(Suite::DEFAULT.random(rng, &mut *bytes))?;
    Ok(bytes)
}

/// The keys of the two directions (from the caller, to the caller).
fn record_keys(network: &str, secrets: [&[u8; KEY]; 3], messages: &[&[u8]]) -> io::Result<(Zeroizing<[u8; KEY]>, Zeroizing<[u8; KEY]>)> {
    let suite = Suite::DEFAULT;
    let mut joined = Zeroizing::new(Vec::with_capacity(3 * KEY));
    for secret in secrets {
        joined.extend_from_slice(secret);
    }
    let main = Zeroizing::new(suite.digest(&[b"azproxy-link-1 secrets", &joined]));
    let context = bound(network, "records", messages);
    Ok((crypto(suite.derive(&main, b"azproxy-link-1 from the caller", &[&context]))?, crypto(suite.derive(&main, b"azproxy-link-1 to the caller", &[&context]))?))
}

/// The bytes of message 1 and of message 2.
fn sizes() -> (usize, usize) {
    let (public, wrap) = (Suite::DEFAULT.slot_public_bytes(), Suite::DEFAULT.wrap_bytes());
    (2 * public, public + 2 * wrap)
}

/// Opens a link on `stream` as the caller, with the key `own`, to the server of `network` whose key has the fingerprint `wanted`.
/// `request` is the HTTP request that asks for the upgrade.
///
/// # Errors
///
/// The error of the connection, `InvalidData` for a server that is not the one that was wanted, or that refuses.
pub fn call(mut stream: TcpStream, request: &[u8], network: &str, own: &BridgeKey, wanted: &str, rng: &mut dyn Rng, deadline: Instant) -> io::Result<Channel> {
    let suite = Suite::DEFAULT;
    let public = crypto(own.announced_public())?;
    let once = secret(rng)?;
    let mut first = public;
    first.extend_from_slice(&crypto(suite.slot_public(&once))?);
    let mut sent = request.to_vec();
    sent.extend_from_slice(&first);
    stream.set_write_timeout(Some(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))))?;
    stream.write_all(&sent)?;
    let mut held = Vec::new();
    read_upgrade(&mut stream, &mut held, deadline)?;
    let mut second = vec![0u8; sizes().1];
    fill(&mut stream, &mut held, &mut second, deadline)?;
    let (theirs, wraps) = second.split_at(suite.slot_public_bytes());
    if fingerprint(theirs) != wanted {
        return Err(bad("the server at this address has another key than the signed list names"));
    }
    let (to_own, to_once) = wraps.split_at(suite.wrap_bytes());
    let closed = |_| bad("the server did not prove its answer");
    let a = suite.unwrap_key(&own.slot_secret, &bound(network, "a", &[&first, theirs]), to_own).map_err(closed)?;
    let b = suite.unwrap_key(&once, &bound(network, "b", &[&first, theirs, to_own]), to_once).map_err(closed)?;
    let c = secret(rng)?;
    let third = crypto(suite.wrap_key(theirs, &bound(network, "c", &[&first, &second]), &c, rng))?;
    let (from_caller, to_caller) = record_keys(network, [&a, &b, &c], &[&first, &second, &third])?;
    stream.write_all(&third)?;
    let mut channel = Channel { stream, out: Side { key: from_caller, next: 0 }, back: Side { key: to_caller, next: 0 }, held, peer: wanted.to_string() };
    match channel.receive(deadline)? {
        (Kind::Reply, word) if word == READY => Ok(channel),
        _ => Err(bad("the server did not prove its answer")),
    }
}

/// What the answerer sends first: only the server that opened secret C can seal it.
const READY: &[u8] = b"ready";

/// Reads the head of the answer to the request for the upgrade.
fn read_upgrade(stream: &mut TcpStream, held: &mut Vec<u8>, deadline: Instant) -> io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > 4096 {
            return Err(bad("the answer to the request for a link is too long"));
        }
        // One byte at a time: what follows the head belongs to the handshake. A head has about a hundred bytes.
        let mut byte = [0u8; 1];
        fill(stream, held, &mut byte, deadline)?;
        head.push(byte[0]);
    }
    if head.starts_with(b"HTTP/1.1 101 ") {
        Ok(())
    } else {
        let line = String::from_utf8_lossy(&head);
        Err(bad(&format!("it takes no link ({}): its azproxy is older than 0.3.0, or its list does not name this server at this address", line.lines().next().unwrap_or_default())))
    }
}

/// The head that takes a request for a link.
#[must_use]
pub fn accepted() -> String {
    format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: {PROTOCOL}\r\nConnection: Upgrade\r\n\r\n")
}

/// Answers the handshake on `stream` (the head that takes the upgrade is sent already). `held` is what the caller sent after its
/// request. `member` says whether a fingerprint is another server of the network, and may refuse it when too much is going on; it is asked
/// once the caller has named its key and before any key is used, so a stranger costs one hash.
///
/// # Errors
///
/// The error of the connection, `PermissionDenied` for a caller that is no member.
pub fn answer(mut stream: TcpStream, mut held: Vec<u8>, network: &str, own: &BridgeKey, member: &mut dyn FnMut(&str) -> bool, rng: &mut dyn Rng, deadline: Instant) -> io::Result<Channel> {
    let suite = Suite::DEFAULT;
    let mut first = vec![0u8; sizes().0];
    fill(&mut stream, &mut held, &mut first, deadline)?;
    let (theirs, once) = first.split_at(suite.slot_public_bytes());
    let peer = fingerprint(theirs);
    if !member(&peer) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the caller is no server of this network"));
    }
    let mut second = crypto(own.announced_public())?;
    let (a, b) = (secret(rng)?, secret(rng)?);
    let to_theirs = crypto(suite.wrap_key(theirs, &bound(network, "a", &[&first, &second]), &a, rng))?;
    let to_once = crypto(suite.wrap_key(once, &bound(network, "b", &[&first, &second, &to_theirs]), &b, rng))?;
    second.extend_from_slice(&to_theirs);
    second.extend_from_slice(&to_once);
    stream.set_write_timeout(Some(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))))?;
    stream.write_all(&second)?;
    let mut third = vec![0u8; suite.wrap_bytes()];
    fill(&mut stream, &mut held, &mut third, deadline)?;
    let c = suite.unwrap_key(&own.slot_secret, &bound(network, "c", &[&first, &second]), &third).map_err(|_| bad("the caller did not prove its answer"))?;
    let (from_caller, to_caller) = record_keys(network, [&a, &b, &c], &[&first, &second, &third])?;
    let mut channel = Channel { stream, out: Side { key: to_caller, next: 0 }, back: Side { key: from_caller, next: 0 }, held, peer };
    channel.send(Kind::Reply, READY)?;
    Ok(channel)
}

impl Channel {
    /// The socket, to end the link from another thread.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn socket(&self) -> io::Result<TcpStream> {
        self.stream.try_clone()
    }

    /// The most seconds one write may take.
    ///
    /// # Errors
    ///
    /// The error of the socket.
    pub fn set_write_time(&self, time: Duration) -> io::Result<()> {
        self.stream.set_write_timeout(Some(time.max(Duration::from_millis(1))))
    }

    /// Sends one record.
    ///
    /// # Errors
    ///
    /// The error of the connection, or `InvalidData` for a record over [`MAX_RECORD`].
    pub fn send(&mut self, kind: Kind, bytes: &[u8]) -> io::Result<()> {
        send_record(&mut self.stream, &mut self.out, kind, bytes)
    }

    /// Reads one record, at the latest until `deadline`.
    ///
    /// # Errors
    ///
    /// The error of the connection, a timeout, or `InvalidData` for a record that does not open.
    pub fn receive(&mut self, deadline: Instant) -> io::Result<(Kind, Vec<u8>)> {
        read_record(&mut self.stream, &mut self.held, &mut self.back, deadline)
    }

    /// Waits up to `time` for the first byte of the next record; false when there is none yet. Nothing is taken off the link, so a time
    /// that is over breaks no record.
    ///
    /// # Errors
    ///
    /// The error of the connection.
    pub fn wait(&mut self, time: Duration) -> io::Result<bool> {
        wait_for(&self.stream, &self.held, time)
    }

    /// The two directions apart, for two threads: a link that carries what comes at any time from either side.
    ///
    /// # Errors
    ///
    /// The error of the system.
    pub fn split(self) -> io::Result<(Sending, Receiving)> {
        let stream = self.stream.try_clone()?;
        Ok((Sending { stream, side: self.out }, Receiving { stream: self.stream, side: self.back, held: self.held }))
    }

    /// Whether the other side has closed the link or sent something nobody asked for: a link that waited in the pool is looked at before
    /// it is used again.
    #[must_use]
    pub fn is_stale(&mut self) -> bool {
        if !self.held.is_empty() || self.stream.set_nonblocking(true).is_err() {
            return true;
        }
        let mut byte = [0u8; 1];
        let stale = !matches!(self.stream.peek(&mut byte), Err(ref error) if error.kind() == io::ErrorKind::WouldBlock);
        stale || self.stream.set_nonblocking(false).is_err()
    }
}

fn send_record(stream: &mut TcpStream, side: &mut Side, kind: Kind, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() >= MAX_RECORD {
        return Err(bad("a record is too long"));
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(bytes.len() + 1));
    plain.push(kind.byte());
    plain.extend_from_slice(bytes);
    let nonce = side.nonce()?;
    let sealed = crypto(Suite::DEFAULT.seal(&side.key, &nonce, &[], &plain))?;
    let length = u32::try_from(sealed.len()).map_err(|_| bad("a record is too long"))?;
    let mut whole = Vec::with_capacity(4 + sealed.len());
    whole.extend_from_slice(&length.to_be_bytes());
    whole.extend_from_slice(&sealed);
    stream.write_all(&whole)
}

fn read_record(stream: &mut TcpStream, held: &mut Vec<u8>, side: &mut Side, deadline: Instant) -> io::Result<(Kind, Vec<u8>)> {
    let mut length = [0u8; 4];
    fill(stream, held, &mut length, deadline)?;
    let length = u32::from_be_bytes(length) as usize;
    if length <= TAG || length > MAX_RECORD + TAG {
        return Err(bad("a record has a length that no record has"));
    }
    let mut sealed = vec![0u8; length];
    fill(stream, held, &mut sealed, deadline)?;
    let nonce = side.nonce()?;
    let plain = Suite::DEFAULT.open(&side.key, &nonce, &[], &sealed).map_err(|_| bad("a record does not open"))?;
    let kind = plain.first().copied().and_then(Kind::of).ok_or_else(|| bad("a record is of no known kind"))?;
    Ok((kind, plain[1..].to_vec()))
}

fn wait_for(stream: &TcpStream, held: &[u8], time: Duration) -> io::Result<bool> {
    if !held.is_empty() {
        return Ok(true);
    }
    stream.set_read_timeout(Some(time.max(Duration::from_millis(1))))?;
    match stream.peek(&mut [0u8; 1]) {
        Ok(0) => Err(io::ErrorKind::UnexpectedEof.into()),
        Ok(_) => Ok(true),
        Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted) => Ok(false),
        Err(error) => Err(error),
    }
}

/// The half of a link that sends ([`Channel::split`]).
pub struct Sending {
    stream: TcpStream,
    side: Side,
}

impl Sending {
    /// As [`Channel::send`].
    ///
    /// # Errors
    ///
    /// As [`Channel::send`].
    pub fn send(&mut self, kind: Kind, bytes: &[u8]) -> io::Result<()> {
        send_record(&mut self.stream, &mut self.side, kind, bytes)
    }
}

/// The half of a link that reads ([`Channel::split`]).
pub struct Receiving {
    stream: TcpStream,
    side: Side,
    held: Vec<u8>,
}

impl Receiving {
    /// As [`Channel::receive`].
    ///
    /// # Errors
    ///
    /// As [`Channel::receive`].
    pub fn receive(&mut self, deadline: Instant) -> io::Result<(Kind, Vec<u8>)> {
        read_record(&mut self.stream, &mut self.held, &mut self.side, deadline)
    }

    /// As [`Channel::wait`].
    ///
    /// # Errors
    ///
    /// As [`Channel::wait`].
    pub fn wait(&mut self, time: Duration) -> io::Result<bool> {
        wait_for(&self.stream, &self.held, time)
    }

    /// Ends the link, for the half that sends too.
    pub fn end(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(test)]
#[path = "channel_test.rs"]
pub(crate) mod tests;
