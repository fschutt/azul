//! The connection to the mail server on this machine, and one request over HTTP.
//!
//! The mail server is administered on `127.0.0.1:8080`. While it is stopped, any account of the machine can listen there and would get the password of
//! the administrator. So the connection comes first, then the kernel says which user has its other end, and only then the first byte is sent. A program
//! that takes the port a moment later has no part in a connection that is open already.

use std::{
    io::{self, Read as _, Write as _},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    path::Path,
    time::{Duration, Instant},
};

use azlin_known::Read;
use azlin_orders::server::sockets::{other_end, OtherEnd};
use zeroize::Zeroizing;

use crate::mail::No;

/// Where the mail server is administered.
pub fn administration() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 8080))
}

/// How long the mail server may take for a whole answer. A large list takes some seconds.
pub const PATIENCE: Duration = Duration::from_secs(90);
/// How long it may take until it takes the connection.
const TO_TAKE: Duration = Duration::from_secs(10);
/// The largest answer: a list of all accounts.
const ANSWER_MOST: u64 = 64 << 20;

/// What came of a request.
#[derive(Debug, PartialEq, Eq)]
pub enum Posted {
    Answer(Zeroizing<Vec<u8>>),
    /// The mail server got nothing, or said that it did nothing.
    No(No),
    /// It got the request, and no whole answer came. Whether it did what it was asked is not known.
    NotKnown,
}

/// Who may get a request: the user of the mail server, and how to ask who has a connection.
pub struct Link<'a> {
    pub to: SocketAddr,
    pub user: u32,
    pub other_end: &'a dyn Fn(SocketAddr, SocketAddr) -> Read<OtherEnd>,
    /// How long the whole answer may take, from the first byte of the request on.
    pub patience: Duration,
}

/// Reads until a point in time. The limit of a socket alone is one for each read, so an answer that comes byte by byte would never end.
pub(super) struct Until<'a> {
    pub(super) stream: &'a TcpStream,
    pub(super) end: Instant,
}

impl io::Read for Until<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        let mut stream = self.stream;
        stream.read(into)
    }
}

/// The question to this kernel.
pub fn ask_the_kernel(proc: &Path) -> impl Fn(SocketAddr, SocketAddr) -> Read<OtherEnd> + '_ {
    |here, there| other_end(proc, here, there)
}

impl Link<'_> {
    /// Opens the connection, and waits until a process has its other end.
    pub(super) fn open(&self) -> Result<TcpStream, No> {
        let stream = TcpStream::connect_timeout(&self.to, TO_TAKE).map_err(|error| match error.kind() {
            io::ErrorKind::ConnectionRefused | io::ErrorKind::TimedOut => No::NotUp,
            _ => No::ListenerNotKnown,
        })?;
        let ends = stream.local_addr().and_then(|here| Ok((here, stream.peer_addr()?)));
        let timed = stream.set_write_timeout(Some(self.patience));
        let (Ok((here, there)), Ok(())) = (ends, timed) else { return Err(No::ListenerNotKnown) };
        let until = Instant::now() + TO_TAKE;
        loop {
            match (self.other_end)(here, there) {
                Read::Known(OtherEnd::User(user)) if user == self.user => return Ok(stream),
                Read::Known(OtherEnd::User(_)) => return Err(No::OtherProgram),
                Read::Known(OtherEnd::Waits) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                // the one who listens takes no connection, or closed this one
                Read::Known(OtherEnd::Waits) | Read::NotThere => return Err(No::NotUp),
                Read::NotKnown(_) => return Err(No::ListenerNotKnown),
            }
        }
    }

    /// Sends `body` to `path`, signed in with `login` (`Basic ...`).
    pub fn post(&self, path: &'static str, login: &str, body: &[u8]) -> Posted {
        let mut stream = match self.open() {
            Ok(stream) => stream,
            Err(no) => return Posted::No(no),
        };
        // version 1.0: the answer comes in one piece, and the connection ends with it
        let head = Zeroizing::new(format!(
            "POST {path} HTTP/1.0\r\nHost: {}\r\nAuthorization: {login}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.to,
            body.len()
        ));
        let mut answer = Zeroizing::new(Vec::with_capacity(1 << 16));
        let end = Instant::now() + self.patience;
        let talked = stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(body))
            .and_then(|()| stream.flush())
            .and_then(|()| Until { stream: &stream, end }.take(ANSWER_MOST).read_to_end(&mut answer));
        match (talked, read_answer(&answer)) {
            (Ok(_), Some((200, body))) => Posted::Answer(Zeroizing::new(body.to_vec())),
            // these two come before the request is carried out
            (_, Some((401 | 403, _))) => Posted::No(No::NotLetIn),
            (Ok(_) | Err(_), Some(_) | None) => Posted::NotKnown,
        }
    }
}

/// The number and the body of an answer. `None`: it is not whole, or no answer of HTTP.
fn read_answer(bytes: &[u8]) -> Option<(u16, &[u8])> {
    let end = bytes.windows(4).position(|four| four == b"\r\n\r\n")?;
    let (head, body) = (std::str::from_utf8(&bytes[..end]).ok()?, &bytes[end + 4..]);
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    if !first.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let number = first.next()?.parse().ok()?;
    for (name, value) in lines.filter_map(|line| line.split_once(':')) {
        if name.eq_ignore_ascii_case("content-length") && value.trim().parse() != Ok(body.len()) {
            return None;
        }
        // a program that speaks 1.0 has not asked for pieces
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return None;
        }
    }
    Some((number, body))
}

#[cfg(test)]
#[path = "link_test.rs"]
mod link_test;
