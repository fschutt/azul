//! How a program of the node starts (S0208, S0210): what it is told, and what it is given.
//!
//! init starts `azinit s3d` and `azinit logship` with nothing: a user of their own, no capability, an
//! empty environment, and the handles 0 to 3. The rest comes in this order:
//!
//! 1. The program reads its settings from standard input, once ([`read_settings`]). init wrote them
//!    before the start, and they hold what this program needs: only `keys` gets the seed of the
//!    node, and the store never gets the token of the log shipper. No file with them lies
//!    anywhere where a program could read it later.
//! 2. It closes its locks (`init::locks`) while it has one thread and has read nothing from outside,
//!    and says [`LOCKED`] on handle 3.
//! 3. init looks at the program from outside, and sends the sockets it opened ([`Handed`]) over handle
//!    3. So no program needs a right to open a port that belongs to the system. With them come the ends
//!    of its lines to other programs ([`LineName`]).
//!
//! The local test cluster has no init. There the program reads `--node-toml PATH`, opens its sockets
//! itself, and closes the same locks.

use std::io::Read;
use std::net::UdpSocket;
use std::path::PathBuf;

use azlin_proto::keys::{HasStoreKeys as _, Seed, StoreKeys};
use azlin_proto::node_toml::labels::{DataLabel, MAX_DATA_LABELS};
use azlin_proto::node_toml::NodeToml;
use azlin_proto::Secret;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::exit::Fault;
use super::roles;
use crate::s3d::keyholder::program::{KeysSettings, Proves};
use crate::s3d::node_rows::RowsSettings;
use crate::s3d::offsite::program::CopySettings;

/// The most bytes of the settings of one program. A pipe holds this much, so init can write them all
/// before the program is there to read them.
pub const SETTINGS_MAX: usize = 64 * 1024;

/// What a program says on handle 3 when its locks are closed.
pub const LOCKED: &str = "locked\n";

/// The most sockets init hands to a program: one per processor, and at most this many.
pub const SOCKETS_MAX: usize = 64;

/// A line between two programs of the node (`util::line`). init makes it and gives each of the two an end: no program can look for
/// another one, and none gets a line that it did not ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineName {
    /// The door asks, the store answers: the connections of clients, and each question on them.
    Connections,
    /// The door asks for the proof that a connection ends on this server. The program with the keys of the server signs it.
    Proofs,
    /// The store asks, and the program that has the token of the control database answers.
    Rows,
    /// The store asks, and the program that has the password of the other provider copies.
    Copies,
    /// The store asks, and the program with the keys of the server answers.
    Keys,
}

impl LineName {
    pub const ALL: [LineName; 5] = [
        LineName::Connections,
        LineName::Proofs,
        LineName::Rows,
        LineName::Copies,
        LineName::Keys,
    ];

    /// Its word in what init says with the ends.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            LineName::Connections => "connections",
            LineName::Proofs => "proofs",
            LineName::Rows => "rows",
            LineName::Copies => "copies",
            LineName::Keys => "keys",
        }
    }
}

/// Which of its two ends a program has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Opens a wire for each question.
    Asks,
    /// Takes the wires and answers.
    Answers,
}

/// The end of a line.
#[cfg(unix)]
pub type LineEnd = std::os::fd::OwnedFd;
/// The end of a line. A system without init has none.
#[cfg(not(unix))]
#[derive(Debug)]
pub enum LineEnd {}

/// The ends of lines that a program was given, each once.
#[derive(Debug, Default)]
pub struct Lines(Vec<(LineName, LineEnd)>);

impl Lines {
    /// Adds the end of `name`.
    pub fn put(&mut self, name: LineName, end: LineEnd) {
        self.0.push((name, end));
    }

    /// Takes the end of `name` out. None: init did not give one.
    pub fn take(&mut self, name: LineName) -> Option<LineEnd> {
        let at = self.0.iter().position(|(has, _)| *has == name)?;
        Some(self.0.swap_remove(at).1)
    }

    /// Each with its end, in the order they were added.
    pub fn iter(&self) -> impl Iterator<Item = (LineName, &LineEnd)> {
        self.0.iter().map(|(name, end)| (*name, end))
    }

    /// The names in the order of [`LineName`]. A name that is there twice is twice in it.
    #[must_use]
    pub fn names(&self) -> Vec<LineName> {
        let mut names: Vec<LineName> = self.0.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names
    }
}

/// Whether a program takes the sockets of the door for `azlin/1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakesSockets {
    AtLeastOne,
    None,
}

/// The settings of one program of the node.
pub trait Settings: Serialize + DeserializeOwned {
    /// The word the program is started with.
    const ROLE: &'static str;

    /// Whether the program has the door for `azlin/1` with these settings.
    fn sockets(&self) -> TakesSockets;

    /// The lines it works with, and which end of each it has.
    fn lines(&self) -> Vec<(LineName, Side)>;

    /// Whether init handed over what these settings ask for, and this alone.
    ///
    /// # Errors
    /// What is missing, or what came although nobody asked for it.
    fn check(&self, handed: &Handed) -> Result<(), String> {
        match (self.sockets(), handed.native.len()) {
            (TakesSockets::AtLeastOne, 0) => {
                return Err("no socket for the door of `[native]`".to_string())
            }
            (TakesSockets::None, 1..) => {
                return Err(format!("a socket, and `{}` opens no door", Self::ROLE))
            }
            (TakesSockets::AtLeastOne, 1..) | (TakesSockets::None, 0) => {}
        }
        let mut wanted: Vec<LineName> = self.lines().into_iter().map(|(name, _)| name).collect();
        wanted.sort_unstable();
        let came = handed.lines.names();
        if came != wanted {
            return Err(format!("the lines {came:?}, and it works with {wanted:?}"));
        }
        Ok(())
    }
}

/// What the store (`azinit s3d`) is started with.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreSettings {
    /// node.toml without the sections of other programs ([`StoreSettings::of`]). Beside a program with the keys the seed in it is that of
    /// nobody ([`StoreSettings::with`]).
    pub node: NodeToml,
    /// The two keys that the store has itself on every server.
    pub keys: StoreKeys,
    /// The data disks that were mounted when init started the program. Those that come later it finds
    /// itself.
    pub data_dirs: Vec<PathBuf>,
    /// The other programs that work for this store, each by the name of its line. What has no line here the store does itself. Example: a
    /// server of the local test cluster has none, and its store opens the door too.
    pub beside: Vec<LineName>,
}

impl StoreSettings {
    /// The store's part of `node`, with the data disks `data_dirs`, for a store that does all its work itself. The token of the log shipper
    /// is taken out.
    #[must_use]
    pub fn of(node: &NodeToml, data_dirs: &[String]) -> StoreSettings {
        let mut node = node.clone();
        node.logs = None;
        StoreSettings {
            keys: node.seed.store_keys(),
            node,
            data_dirs: data_dirs.iter().map(PathBuf::from).collect(),
            beside: vec![],
        }
    }

    /// These settings for a store beside the programs at the other ends of `lines`. What one of them has, the store does not get: the token of the
    /// control database, the login of the other provider, the seed of the server. So a store that is taken over cannot give it away. The key
    /// that seals the copies stays, because the store seals them.
    #[must_use]
    pub fn with(mut self, lines: &[LineName]) -> StoreSettings {
        let has = |name| lines.contains(&name);
        if has(LineName::Rows) {
            self.node.control_token = Secret::new(String::new());
        }
        if has(LineName::Copies) {
            self.node.offsite.user = None;
            self.node.offsite.password = None;
        }
        if has(LineName::Keys) {
            // node.toml always has one, and this one opens and proves nothing
            self.node.seed = Seed::generate();
        }
        self.beside = lines.to_vec();
        self
    }
}

impl Settings for StoreSettings {
    const ROLE: &'static str = roles::S3D;

    fn sockets(&self) -> TakesSockets {
        let has_a_door_beside = self.beside.contains(&LineName::Connections);
        match (&self.node.native, has_a_door_beside) {
            (Some(_), false) => TakesSockets::AtLeastOne,
            (Some(_), true) | (None, _) => TakesSockets::None,
        }
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        let side = |name: &LineName| match name {
            LineName::Connections => Some((*name, Side::Answers)),
            LineName::Rows | LineName::Copies | LineName::Keys => Some((*name, Side::Asks)),
            // the door and the program with the keys have that line
            LineName::Proofs => None,
        };
        self.beside.iter().filter_map(side).collect()
    }
}

/// What the door (`azinit door`) is started with. There is no key in it, no token, and no path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorSettings {
    /// The number of the node, for the lines of its log.
    pub node_id: u64,
    /// The memory of the server, in bytes. From it follows how many connections the door takes, and how much may be on the way on them.
    pub memory: u64,
}

impl Settings for DoorSettings {
    const ROLE: &'static str = roles::DOOR;

    fn sockets(&self) -> TakesSockets {
        TakesSockets::AtLeastOne
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        vec![
            (LineName::Connections, Side::Asks),
            (LineName::Proofs, Side::Asks),
        ]
    }
}

/// What the log shipper (`azinit logship`) is started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogSettings {
    /// The number of the node. Every row the log shipper writes has it.
    pub node_id: u64,
    pub database: LogDatabase,
    /// The roots (PEM) the database's certificate must chain to. Empty: the compiled-in ones.
    pub control_roots: Vec<String>,
}

/// Where the log goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "lowercase")]
pub enum LogDatabase {
    /// node.toml's `[logs]`: a token of its own, for the tables of the log.
    Own {
        address: String,
        #[serde(serialize_with = "azlin_proto::secret::exposed")]
        token: Secret<String>,
    },
    /// node.toml has no `[logs]`: the control database, with the token of the node. Whoever takes the
    /// log shipper over can then do what the node can do there, and init says so at each boot
    /// (`logs-share-the-token`).
    Shared {
        /// node.toml's `control_url`, which counts in a dev build only.
        control_url: Option<String>,
        #[serde(serialize_with = "azlin_proto::secret::exposed")]
        token: Secret<String>,
    },
}

impl Settings for LogSettings {
    const ROLE: &'static str = roles::LOGSHIP;

    fn sockets(&self) -> TakesSockets {
        TakesSockets::None
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        vec![]
    }
}

impl Settings for RowsSettings {
    const ROLE: &'static str = roles::ROWS;

    fn sockets(&self) -> TakesSockets {
        TakesSockets::None
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        vec![(LineName::Rows, Side::Answers)]
    }
}

impl Settings for CopySettings {
    const ROLE: &'static str = roles::COPY;

    fn sockets(&self) -> TakesSockets {
        TakesSockets::None
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        vec![(LineName::Copies, Side::Answers)]
    }
}

impl Settings for KeysSettings {
    const ROLE: &'static str = roles::KEYS;

    fn sockets(&self) -> TakesSockets {
        TakesSockets::None
    }

    fn lines(&self) -> Vec<(LineName, Side)> {
        let mut lines = vec![(LineName::Keys, Side::Answers)];
        match self.proves {
            Proves::ToClients => lines.push((LineName::Proofs, Side::Answers)),
            Proves::ToNoClient => {}
        }
        lines
    }
}

impl LogDatabase {
    /// The URL of the database; none in a build without one of its own (a test build whose node.toml
    /// names none).
    #[must_use]
    pub fn address(&self) -> Option<String> {
        match self {
            LogDatabase::Own { address, .. } => Some(address.clone()),
            LogDatabase::Shared { control_url, .. } => {
                crate::s3d::control_url(crate::s3d::BUILD, control_url.as_deref())
            }
        }
    }

    #[must_use]
    pub fn token(&self) -> &Secret<String> {
        match self {
            LogDatabase::Own { token, .. } | LogDatabase::Shared { token, .. } => token,
        }
    }
}

/// A program that has its settings, closed its locks and got what init opened for it. Only
/// `init::locks` and the local test cluster make one.
#[derive(Debug)]
pub struct Started<S> {
    pub settings: S,
    pub locks: Locks,
    pub handed: Handed,
    pub init: ToInit,
}

/// How the locks of this process stand. The program says it in the first lines of its log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locks {
    /// Landlock, of this version, and the filter of system calls.
    Closed { landlock: u32 },
    /// A node of the local test cluster on a system that has neither (macOS, Windows). Whatever it is
    /// tested for, it is not tested behind its locks.
    NotOnThisSystem,
}

impl std::fmt::Display for Locks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Locks::Closed { landlock } => write!(
                f,
                "locks: closed (Landlock {landlock}, the filter of system calls)"
            ),
            Locks::NotOnThisSystem => write!(
                f,
                "locks: OPEN: {} has no Landlock and no filter of system calls",
                std::env::consts::OS
            ),
        }
    }
}

/// What init opened for the program.
#[derive(Debug, Default)]
pub struct Handed {
    /// The sockets of the door for `azlin/1`, all on the same address and port (`SO_REUSEPORT`): one
    /// per processor, so that each has a queue of its own. Empty when node.toml has no `[native]`, and for a program that is not the door.
    pub native: Vec<UdpSocket>,
    /// Its ends of the lines to other programs of the node.
    pub lines: Lines,
}

/// The line to init: handle 3. init holds the other end.
#[derive(Debug)]
pub enum ToInit {
    #[cfg(unix)]
    Line(std::os::unix::net::UnixStream),
    /// A node of the local test cluster: no init listens.
    Nobody,
}

/// The bytes init writes for a program with these settings.
///
/// # Errors
/// They are more than [`SETTINGS_MAX`], or do not become text. The program is not started then.
pub fn settings_text<S: Settings>(settings: &S) -> Result<Vec<u8>, String> {
    let text =
        serde_json::to_vec(settings).map_err(|e| format!("the settings of {}: {e}", S::ROLE))?;
    if text.len() > SETTINGS_MAX {
        return Err(format!(
            "the settings of {} have {} bytes, and at most {SETTINGS_MAX} fit",
            S::ROLE,
            text.len()
        ));
    }
    Ok(text)
}

/// Whether the store can be started with `node`, also on a machine with as many data disks as one can have.
/// Asked before a node.toml is written. Example: each public key of the operator for `[native]` takes
/// 3.5 KB. With one too many the store that runs goes on, and the next start would fail for good.
///
/// # Errors
/// How many bytes the settings have, and how many fit.
pub fn fits(node: &NodeToml) -> Result<(), String> {
    let disks: Vec<String> = (0..MAX_DATA_LABELS)
        .filter_map(DataLabel::data)
        .map(|label| format!("/data/{label}"))
        .collect();
    let settings = StoreSettings {
        beside: LineName::ALL.to_vec(),
        // with the tokens: a server may do all its work itself
        ..StoreSettings::of(node, &disks)
    };
    settings_text(&settings).map(|_| ())
}

/// Reads the settings of a program from `from` (its standard input) to the end.
///
/// # Errors
/// [`Fault::Config`]: they do not read, are too long, lack a key or have one this release does not
/// know. The words name the key and never repeat a value.
pub fn read_settings<S: Settings>(from: impl Read) -> anyhow::Result<S> {
    let wrong = |why: String| Fault::config(format!("the settings of {}: {why}", S::ROLE));
    let mut text = Vec::new();
    from.take(SETTINGS_MAX as u64 + 1)
        .read_to_end(&mut text)
        .map_err(|e| wrong(e.to_string()))?;
    if text.len() > SETTINGS_MAX {
        return Err(wrong(format!("more than {SETTINGS_MAX} bytes")));
    }
    serde_json::from_slice(&text).map_err(|e| {
        wrong(azlin_proto::node_toml::without_a_pasted_name(
            &azlin_proto::scrub::serde_message(&e.to_string()),
        ))
    })
}

#[cfg(test)]
#[path = "started_test.rs"]
mod tests;
