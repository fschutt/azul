//! A connection that does not block, plain or TLS, as [`super::hand`] uses it.

use std::{
    io::{self, IoSlice, Read, Write},
    os::fd::{AsRawFd, RawFd},
};

use crate::{
    server::Wire,
    tls::{Came, Left},
};

fn no_socket() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "a request of HTTP/2 has no socket")
}

/// Reads what is there. After [`Came::NoText`] there may be more, and the system does not say so again.
pub(super) fn pull(wire: &mut Wire, buf: &mut [u8]) -> io::Result<Came> {
    match wire {
        Wire::Plain(stream) => pull_plain(stream, buf).map(|count| match count {
            None => Came::Nothing,
            Some(0) => Came::End,
            Some(count) => Came::Text(count, Left::Perhaps),
        }),
        Wire::Tls(stream) => stream.read_now(buf),
        Wire::Pipe(_) => Err(no_socket()),
    }
}

/// Reads from a socket without TLS: `None` when nothing is there now, `Some(0)` at the end.
pub(super) fn pull_plain(stream: &mut impl Read, buf: &mut [u8]) -> io::Result<Option<usize>> {
    loop {
        match stream.read(buf) {
            Ok(count) => return Ok(Some(count)),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(error) => return Err(error),
        }
    }
}

/// Hands bytes over and returns how many were taken: 0 when the socket takes nothing now.
pub(super) fn push(wire: &mut Wire, buf: &[u8]) -> io::Result<usize> {
    match wire {
        Wire::Plain(stream) => push_plain(stream, buf),
        // What the TLS layer has sealed goes first, so that it never holds more than one piece.
        Wire::Tls(stream) => {
            if !stream.send_now()? {
                return Ok(0);
            }
            let count = stream.take(&[IoSlice::new(buf)])?;
            stream.send_now()?;
            Ok(count)
        }
        Wire::Pipe(_) => Err(no_socket()),
    }
}

/// [`push`] for a socket without TLS.
pub(super) fn push_plain(stream: &mut impl Write, buf: &[u8]) -> io::Result<usize> {
    loop {
        match stream.write(buf) {
            Ok(0) if !buf.is_empty() => return Err(io::ErrorKind::WriteZero.into()),
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(0),
            Err(error) => return Err(error),
        }
    }
}

/// Sends what the TLS layer still holds. Returns whether nothing is held any more.
pub(super) fn drain(wire: &mut Wire) -> io::Result<bool> {
    match wire {
        Wire::Plain(_) => Ok(true),
        Wire::Tls(stream) => stream.send_now(),
        Wire::Pipe(_) => Err(no_socket()),
    }
}

/// The number of the socket; -1, which the system refuses, when there is none.
pub(super) fn number(wire: &Wire) -> RawFd {
    wire.socket().map_or(-1, AsRawFd::as_raw_fd)
}
