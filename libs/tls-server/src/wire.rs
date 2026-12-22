//! One connection of a server that speaks plain HTTP on one listener and HTTPS on another.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    time::{Duration, Instant},
};

use crate::{left, socket, TlsStream};

/// The most bytes that one write hands to the system.
const PIECE: usize = 64 * 1024;

/// One connection, plain or TLS.
pub enum Wire {
    Plain(TcpStream),
    Tls(Box<TlsStream>),
}

impl Wire {
    /// Reads some bytes, at the latest until `deadline`. `Ok(0)` is the end.
    ///
    /// # Errors
    ///
    /// The IO error of the socket, a timeout, or the TLS layer's.
    pub fn read_by(&mut self, buf: &mut [u8], deadline: Instant) -> io::Result<usize> {
        match self {
            Wire::Plain(stream) => {
                stream.set_read_timeout(Some(left(deadline)?))?;
                loop {
                    match stream.read(buf) {
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        other => return other,
                    }
                }
            }
            Wire::Tls(stream) => stream.read_by(buf, deadline),
        }
    }

    #[must_use]
    pub fn socket(&self) -> &TcpStream {
        match self {
            Wire::Plain(stream) => stream,
            Wire::Tls(stream) => stream.socket(),
        }
    }

    /// The time one write may take.
    ///
    /// # Errors
    ///
    /// The IO error of the socket.
    pub fn set_write_timeout(&mut self, time: Duration) -> io::Result<()> {
        match self {
            Wire::Plain(stream) => stream.set_write_timeout(Some(time)),
            Wire::Tls(stream) => stream.socket().set_write_timeout(Some(time)),
        }
    }

    /// Writes all of `bytes`: each write to the socket ends within `each`, and all of them by `deadline`, also when the
    /// other side takes a few bytes at a time.
    ///
    /// # Errors
    ///
    /// The IO error of the socket, or a timeout.
    pub fn write_all_by(&mut self, bytes: &[u8], each: Duration, deadline: Instant) -> io::Result<()> {
        if let Wire::Tls(stream) = self {
            stream.pace = Some((each, deadline));
        }
        let done = self.write_pieces(bytes, each, deadline);
        if let Wire::Tls(stream) = self {
            stream.pace = None;
        }
        done
    }

    fn write_pieces(&mut self, mut bytes: &[u8], each: Duration, deadline: Instant) -> io::Result<()> {
        while !bytes.is_empty() {
            let time = left(deadline)?.min(each);
            if let Wire::Plain(stream) = self {
                stream.set_write_timeout(Some(time))?;
            }
            match self.write(&bytes[..bytes.len().min(PIECE)]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => bytes = &bytes[count..],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(socket(error)),
            }
        }
        Ok(())
    }

    /// The end of what is sent: the closing message of TLS, then the end of the stream.
    pub fn finish(&mut self) {
        match self {
            Wire::Plain(stream) => {
                let _ = stream.shutdown(Shutdown::Write);
            }
            Wire::Tls(stream) => stream.finish(),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Wire::Plain(stream) => stream.write(buf),
            Wire::Tls(stream) => stream.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Wire::Plain(stream) => stream.flush(),
            Wire::Tls(stream) => stream.flush(),
        }
    }
}
