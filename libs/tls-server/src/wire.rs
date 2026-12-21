//! One connection of a server that speaks plain HTTP on one listener and HTTPS on another.

use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    time::{Duration, Instant},
};

use crate::{left, TlsStream};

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
