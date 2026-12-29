//! The ways out of a sandbox. A sandbox opens no socket of any kind: it asks the runner for a connection by the name of the place, and the runner makes
//! it when the function of the call may use that place, and gives the open connection over. So a guest that got out of the engine has no way to the
//! runner itself, to the sandboxes of other sites or to anything else on the machine.
//!
//! One question is one line (`{"host": "127.0.0.1", "port": 3306}`), one answer is one byte ([`Word`]), with the connection when it is [`Word::Open`].

use std::{
    io::{self, BufRead, BufReader, IoSlice, IoSliceMut, Read, Write},
    mem::MaybeUninit,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer, SendAncillaryMessage, SendFlags};
use serde_json::{json, Value};

use super::set::{Function, FunctionSet, Runtime, DATABASE_PORT};

/// The name under which a program finds the database.
pub const DATABASE_HOST: &str = "127.0.0.1";
/// How long the proxy may take to connect to a host.
const REACH_WAIT: Duration = Duration::from_secs(15);
/// The most bytes of a question, and of the line of the proxy.
const MOST_LINE: u64 = 1024;

/// What came of a question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Open,
    /// The function may not go there, or the place says no.
    Refused,
    TimedOut,
}

impl Word {
    const ALL: [Word; 3] = [Word::Open, Word::Refused, Word::TimedOut];

    const fn byte(self) -> u8 {
        match self {
            Word::Open => b'o',
            Word::Refused => b'n',
            Word::TimedOut => b't',
        }
    }
}

fn answer(way: &UnixStream, word: Word, connection: Option<&UnixStream>) -> io::Result<()> {
    let byte = [word.byte()];
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = SendAncillaryBuffer::new(&mut room);
    let fds = connection.map(|connection| [connection.as_fd()]);
    if let Some(fds) = &fds {
        if !more.push(SendAncillaryMessage::ScmRights(fds)) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
    }
    rustix::net::sendmsg(way, &[IoSlice::new(&byte)], &mut more, SendFlags::empty())?;
    Ok(())
}

/// Asks for a connection, in the sandbox.
///
/// # Errors
///
/// The error of the system: the runner is gone. The outer answer is what the runner said.
pub fn ask(way: &UnixStream, host: &str, port: u16) -> io::Result<Result<UnixStream, Word>> {
    let mut writer = way;
    writer.write_all(format!("{}\n", json!({ "host": host, "port": port })).as_bytes())?;
    let mut byte = [0u8; 1];
    let mut room = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut more = RecvAncillaryBuffer::new(&mut room);
    let came = rustix::io::retry_on_intr(|| rustix::net::recvmsg(way, &mut [IoSliceMut::new(&mut byte)], &mut more, RecvFlags::empty()))?;
    if came.bytes == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let connection: Option<OwnedFd> = more.drain().find_map(|message| match message {
        RecvAncillaryMessage::ScmRights(mut fds) => fds.next(),
        _ => None,
    });
    let word = Word::ALL.into_iter().find(|word| word.byte() == byte[0]).ok_or(io::ErrorKind::InvalidData)?;
    match (word, connection) {
        (Word::Open, Some(connection)) => Ok(Ok(UnixStream::from(connection))),
        (Word::Open, None) => Err(io::ErrorKind::InvalidData.into()),
        (word @ (Word::Refused | Word::TimedOut), _) => Ok(Err(word)),
    }
}

/// From when on a sandbox may go to the database of its site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseFrom {
    /// From its start: PHP connects while it loads, before a call comes.
    TheStart,
    /// From its call, when the function uses the database ([`Function::uses_database`]): the program is one that the site brought.
    TheCall,
}

/// The function of the one call, and its places.
struct Granted {
    name: String,
    reach: Vec<(String, u16)>,
    database: bool,
}

/// Where one sandbox may go. A sandbox serves one call and is ended ([`super::pool`]), so it has the places of one function in its whole life: a
/// connection that function A opened is never there for function B.
pub struct Open {
    database: Option<PathBuf>,
    from: DatabaseFrom,
    reach_socket: Option<PathBuf>,
    /// What the other side is told of who asks, without the place.
    site: String,
    version: u64,
    /// Empty until the call comes: a sandbox that stands by reaches the database at most.
    function: OnceLock<Granted>,
}

impl Open {
    #[must_use]
    pub fn of(set: &FunctionSet) -> Arc<Open> {
        let from = match &set.runtime {
            Runtime::FromTools { .. } => DatabaseFrom::TheStart,
            Runtime::OfTheSite { .. } => DatabaseFrom::TheCall,
        };
        Arc::new(Open { database: set.relay.as_ref().map(|relay| relay.socket.clone()), from, reach_socket: set.reach_socket.clone(), site: set.site.clone(), version: set.version, function: OnceLock::new() })
    }

    /// The places that the sandbox is told of at its start.
    #[must_use]
    pub fn at_the_start(&self) -> Vec<(&'static str, u16)> {
        match self.from {
            DatabaseFrom::TheStart if self.database.is_some() => vec![(DATABASE_HOST, DATABASE_PORT)],
            DatabaseFrom::TheStart | DatabaseFrom::TheCall => Vec::new(),
        }
    }

    /// The places that the sandbox is told of with its call, beside the ones from its start.
    #[must_use]
    pub fn with_the_call<'a>(&self, function: &'a Function) -> Vec<(&'a str, u16)> {
        let database = self.from == DatabaseFrom::TheCall && self.database.is_some() && function.uses_database();
        function.reach.iter().map(|(host, port)| (host.as_str(), *port)).chain(database.then_some((DATABASE_HOST, DATABASE_PORT))).collect()
    }

    /// The call of this sandbox is one of `function`: from here on it may go to the places of that function.
    ///
    /// # Errors
    ///
    /// A sentence when the sandbox had its call already: its connections may still be open, so it gets no second function.
    pub fn for_function(&self, function: &Function) -> Result<(), String> {
        self.function.set(Granted { name: function.name.clone(), reach: function.reach.clone(), database: function.uses_database() }).map_err(|_| "this sandbox had its one call already".to_string())
    }

    /// Makes the connection, or says why there is none.
    fn connect(&self, host: &str, port: u16, said: &dyn Fn(&str)) -> Result<UnixStream, Word> {
        let granted = self.function.get();
        if let Some(socket) = self.database.as_deref().filter(|_| host == DATABASE_HOST && port == DATABASE_PORT) {
            let may = match self.from {
                DatabaseFrom::TheStart => true,
                DatabaseFrom::TheCall => granted.is_some_and(|granted| granted.database),
            };
            return if may { to(socket) } else { Err(Word::Refused) };
        }
        let hello = {
            let granted = granted.ok_or(Word::Refused)?;
            if !granted.reach.iter().any(|(name, at)| name.eq_ignore_ascii_case(host) && *at == port) {
                return Err(Word::Refused);
            }
            json!({ "site": self.site, "version": self.version, "function": granted.name, "host": host.to_ascii_lowercase(), "port": port })
        };
        let stream = to(self.reach_socket.as_deref().ok_or(Word::Refused)?)?;
        let word = |error: io::Error| if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) { Word::TimedOut } else { Word::Refused };
        let mut line = Vec::new();
        let asked = stream.set_read_timeout(Some(REACH_WAIT)).and_then(|()| (&stream).write_all(format!("{hello}\n").as_bytes())).and_then(|()| {
            // Byte by byte: what follows the line belongs to the program.
            for byte in (&stream).take(MOST_LINE).bytes() {
                line.push(byte?);
                if line.last() == Some(&b'\n') {
                    break;
                }
            }
            stream.set_read_timeout(None)
        });
        asked.map_err(word)?;
        if line != b"ok\n" {
            said(&format!("{host}:{port} cannot be reached: {}", String::from_utf8_lossy(&line).trim_end()));
            return Err(Word::Refused);
        }
        Ok(stream)
    }

    /// Answers the questions of one sandbox until it ends.
    pub fn serve(&self, way: &UnixStream, said: &dyn Fn(&str)) {
        let mut reader = BufReader::new(way);
        let mut line = String::new();
        loop {
            line.clear();
            match (&mut reader).take(MOST_LINE).read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
            let place = serde_json::from_str::<Value>(&line).ok();
            let place = place.as_ref().and_then(|value| Some((value.get("host")?.as_str()?, u16::try_from(value.get("port")?.as_u64()?).ok()?)));
            // A sandbox of ours asks in one way only: another question ends the way.
            let Some((host, port)) = place else { return };
            let sent = match self.connect(host, port, said) {
                Ok(connection) => answer(way, Word::Open, Some(&connection)),
                Err(word) => answer(way, word, None),
            };
            if sent.is_err() {
                return;
            }
        }
    }
}

fn to(socket: &Path) -> Result<UnixStream, Word> {
    UnixStream::connect(socket).map_err(|_| Word::Refused)
}

#[cfg(test)]
#[path = "doors_test.rs"]
mod tests;
