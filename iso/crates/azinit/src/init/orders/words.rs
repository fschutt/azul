//! What init and `azinit order` say to each other over handle 3: one line of JSON for each word.
//!
//! ```text
//!  init ── the task ──► program      an order to carry out, or "put back what is over"
//!  init ◄── write this ── program    a change of node.toml, and the change that takes it back
//!  init ── written ──► program
//!  init ◄── how is the net? ── program
//!  init ── so ──► program
//!  init ◄── the end ── program       the answer for the operator, and whether a change waits for its yes
//! ```

use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use azlin_orders::server::Boot;
use azlin_orders::ServerId;
use azlin_proto::admin_doc::NetStatus;
use azlin_proto::placement::names::{ClusterName, RootId};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::contract::orders::passed_on::{PassedOn, PASSED_MOST};
use crate::contract::orders::{NetChange, NetSettings};

/// The longest line: the order that the storage passed on, and what init says beside it.
const WORD_MOST: usize = (PASSED_MOST as usize) + (64 << 10);

/// What the program has to do. It is the first line, and the program reads it when its locks are closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// The number of this server in the network of the servers, 96 hexadecimal digits.
    pub server: String,
    /// Whose word counts about map keys. `None`: node.toml names no root key, and nobody can give an order.
    pub root: Option<Root>,
    pub kind: Kind,
    /// Which start of the machine it is.
    pub boot: Boot,
    /// The network as node.toml has it now.
    pub net: NetSettings,
    pub what: What,
}

/// The root key and the cluster in node.toml.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Root {
    pub key: RootId,
    pub cluster: ClusterName,
}

/// What kind of a server it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// It has files of customers, and never takes its firewall down.
    Customers,
    Development,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// Puts a change back whose time is over. Every task does this first.
    LookAfter,
    CarryOut(PassedOn),
}

/// What the program wants from init. init does it, and does not believe the program that it may.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wants {
    /// This change in every node.toml of the server.
    Write(NetChange),
    /// How the network is now.
    Net,
    /// The program is done.
    End(End),
}

/// How a task ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct End {
    /// The line for the operator. `None`: the task was [`What::LookAfter`], or there is no answer.
    pub answer: Option<String>,
    pub waits: Waits,
    /// The salt of the desk, for whoever asks what an order has to name. `None`: the desk cannot be read.
    pub salt: Option<ServerId>,
}

/// Whether init has to look again by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Waits {
    Nothing,
    /// A change waits for its yes, or did not go back yet.
    AChange,
}

/// What came of [`Wants::Write`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wrote {
    Yes,
    No { why: String },
}

/// The answer to [`Wants::Net`]. `None`: init has not written it yet.
pub type Net = Option<Box<NetStatus>>;

/// One end of the line.
pub struct Line {
    line: UnixStream,
    /// What came behind the last word.
    rest: Vec<u8>,
    /// The other side has to speak until then.
    until: Option<Instant>,
}

impl Line {
    /// `within`: how long the whole conversation may last. The program has no limit, because init ends it.
    #[must_use]
    pub fn new(line: UnixStream, within: Option<Duration>) -> Line {
        Line {
            line,
            rest: Vec::new(),
            until: within.map(|within| Instant::now() + within),
        }
    }

    /// # Errors
    /// The other side is gone.
    pub fn say(&mut self, word: &impl Serialize) -> io::Result<()> {
        let mut line = serde_json::to_vec(word)?;
        line.push(b'\n');
        if let Some(until) = self.until {
            self.line.set_write_timeout(Some(left(until)?))?;
        }
        self.line.write_all(&line)
    }

    /// The next word of the other side.
    ///
    /// # Errors
    /// It is gone, it is late, or what it said is no word that belongs here.
    pub fn hear<T: DeserializeOwned>(&mut self) -> io::Result<T> {
        let mut looked_at = 0;
        let word = loop {
            let new = self.rest.iter().skip(looked_at);
            if let Some(end) = new.copied().position(|byte| byte == b'\n') {
                let behind = self.rest.split_off(looked_at + end + 1);
                break std::mem::replace(&mut self.rest, behind);
            }
            looked_at = self.rest.len();
            if looked_at > WORD_MOST {
                return Err(no_word("it is too long"));
            }
            if let Some(until) = self.until {
                self.line.set_read_timeout(Some(left(until)?))?;
            }
            let mut piece = [0_u8; 4096];
            match self.line.read(&mut piece) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(more) => self.rest.extend(piece.iter().take(more)),
                Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
                Err(why) => return Err(why),
            }
        };
        // the text is not repeated: somebody else may have written it
        serde_json::from_slice(&word).map_err(|_| no_word("it cannot be read"))
    }
}

fn left(until: Instant) -> io::Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(left)
}

fn no_word(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("no word: {why}"))
}
