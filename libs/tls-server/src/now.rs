//! A connection on a socket that does not wait, for a server that holds many of them with few threads: the handshake in steps, and reads and
//! writes that do what can be done now. Whoever calls them says what to wait for, and how long.

use std::{
    io::{self, Read, Write},
    net::TcpStream,
};

use rustls::{server::Acceptor, ServerConnection};

use crate::{Certificates, TlsConfig, TlsStream};

/// How often [`TlsStream::read_now`] asks the socket before it gives others their turn. A record with a whole request comes with the first.
const READS_WITHOUT_TEXT: usize = 4;
/// The bytes of an answer that the TLS layer holds sealed for a client that does not read. It would hold four times as much, for each of many
/// thousand connections.
const MOST_SEALED: usize = 16 * 1024;

/// What a read that does not wait gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Came {
    /// So many bytes; 0 is the end of the other side.
    Bytes(usize),
    /// Nothing is there now.
    Nothing,
    /// The client sent something, and nothing in it is text. There may be more of it.
    NoText,
}

impl TlsStream {
    /// Reads what is there into `buf` without waiting: the socket has to be one that does not wait. A client may send records without content
    /// and new keys as long as it likes, so this ends after a few reads whether there was text in them or not.
    ///
    /// # Errors
    ///
    /// The error of the socket or of the TLS layer.
    pub fn read_now(&mut self, buf: &mut [u8]) -> io::Result<Came> {
        for turn in 0..=READS_WITHOUT_TEXT {
            match self.conn.reader().read(buf) {
                Ok(count) => return Ok(Came::Bytes(count)),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                // The client closed the socket without the closing message: the end of what it said.
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(Came::Bytes(0)),
                Err(error) => return Err(error),
            }
            if turn == READS_WITHOUT_TEXT {
                break;
            }
            match self.conn.read_tls(&mut self.sock) {
                Ok(0) => return Ok(Came::Bytes(0)),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(Came::Nothing),
                Err(error) => return Err(error),
            }
            self.conn.process_new_packets().map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        }
        Ok(Came::NoText)
    }

    /// Whether the client has said that it sends nothing more. The word may come in the same packet as its last request, and then the socket has
    /// nothing more to tell.
    pub fn has_ended(&mut self) -> bool {
        self.conn.process_new_packets().map_or(true, |state| state.peer_has_closed())
    }

    /// Takes as much of `parts` as fits into the buffer of the TLS layer, in as few records as they fit in. Returns how many bytes it took;
    /// [`TlsStream::send_now`] sends them.
    ///
    /// # Errors
    ///
    /// The error of the TLS layer.
    pub fn take(&mut self, parts: &[io::IoSlice<'_>]) -> io::Result<usize> {
        self.conn.writer().write_vectored(parts)
    }

    /// Sends what the TLS layer holds without waiting. Returns whether everything is sent.
    ///
    /// # Errors
    ///
    /// The error of the socket.
    pub fn send_now(&mut self) -> io::Result<bool> {
        while self.conn.wants_write() {
            match self.conn.write_tls(&mut self.sock) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
                Err(error) => return Err(error),
            }
        }
        Ok(true)
    }

    /// Puts the closing message after what was taken; nothing is sent by it.
    pub fn say_goodbye(&mut self) {
        self.conn.send_close_notify();
    }
}

/// A handshake on a socket that does not wait: [`Shake::step`] does what can be done now.
pub struct Shake {
    sock: TcpStream,
    acceptor: Acceptor,
    conn: Option<ServerConnection>,
}

/// How far a handshake is.
pub enum Step {
    /// It goes on when the client has sent more.
    Reading(Shake),
    /// It goes on when there is room to send.
    Writing(Shake),
    Done(Box<TlsStream>),
}

impl Shake {
    #[must_use]
    pub fn new(sock: TcpStream) -> Shake {
        Shake { sock, acceptor: Acceptor::default(), conn: None }
    }

    #[must_use]
    pub fn socket(&self) -> &TcpStream {
        &self.sock
    }

    /// Does what can be done without waiting. A handshake that ends is counted in `certificates` by its key exchange.
    ///
    /// # Errors
    ///
    /// The error of the socket or of the TLS layer: the alert that says why was sent, as far as there was room.
    pub fn step(mut self, config: &TlsConfig, certificates: &Certificates) -> io::Result<Step> {
        loop {
            let Some(conn) = &mut self.conn else {
                match self.acceptor.read_tls(&mut self.sock) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(Step::Reading(self)),
                    Err(error) => return Err(error),
                }
                match self.acceptor.accept() {
                    Ok(None) => {}
                    Ok(Some(accepted)) => {
                        let chosen = config.choose_for(&accepted.client_hello());
                        match accepted.into_connection(chosen) {
                            Ok(conn) => self.conn = Some(conn),
                            Err((error, mut alert)) => {
                                let _ = alert.write(&mut self.sock);
                                return Err(io::Error::new(io::ErrorKind::InvalidData, error));
                            }
                        }
                    }
                    Err((error, mut alert)) => {
                        let _ = alert.write(&mut self.sock);
                        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
                    }
                }
                continue;
            };
            while conn.wants_write() {
                match conn.write_tls(&mut self.sock) {
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(Step::Writing(self)),
                    Err(error) => return Err(error),
                }
            }
            if !conn.is_handshaking() {
                break;
            }
            match conn.read_tls(&mut self.sock) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(Step::Reading(self)),
                Err(error) => return Err(error),
            }
            if let Err(error) = conn.process_new_packets() {
                let _ = conn.write_tls(&mut self.sock);
                return Err(io::Error::new(io::ErrorKind::InvalidData, error));
            }
        }
        let Some(mut conn) = self.conn else { return Err(io::ErrorKind::InvalidData.into()) };
        conn.set_buffer_limit(Some(MOST_SEALED));
        let group = conn.negotiated_key_exchange_group().map(|group| u16::from(group.name()));
        let server_name = conn.server_name().map(str::to_ascii_lowercase);
        certificates.count(server_name.as_deref(), group);
        Ok(Step::Done(Box::new(TlsStream { conn, sock: self.sock, group, server_name, pace: None })))
    }
}
