//! How a program of the node starts (S0208, S0210): what it is told, and what it is given.
//!
//! init starts `azinit s3d` and `azinit logship` with nothing: a user of their own, no capability, an
//! empty environment, and the handles 0 to 3. The rest comes in this order:
//!
//! 1. The program reads its settings from standard input, once ([`read_settings`]). init wrote them
//!    before the start, and they hold what this program needs: the log shipper never gets the seed
//!    of the node, and the store never gets the token of the log shipper. No file with them lies
//!    anywhere where a program could read it later.
//! 2. It closes its locks (`init::locks`) while it has one thread and has read nothing from outside,
//!    and says [`LOCKED`] on handle 3.
//! 3. init looks at the program from outside, and sends the sockets it opened ([`Handed`]) over handle
//!    3. So no program needs a right to open a port that belongs to the system.
//!
//! The local test cluster has no init. There the program reads `--node-toml PATH`, opens its sockets
//! itself, and closes the same locks.

use std::io::Read;
use std::net::UdpSocket;
use std::path::PathBuf;

use azlin_proto::node_toml::labels::{DataLabel, MAX_DATA_LABELS};
use azlin_proto::node_toml::NodeToml;
use azlin_proto::Secret;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::exit::Fault;
use super::roles;

/// The most bytes of the settings of one program. A pipe holds this much, so init can write them all
/// before the program is there to read them.
pub const SETTINGS_MAX: usize = 64 * 1024;

/// What a program says on handle 3 when its locks are closed.
pub const LOCKED: &str = "locked\n";

/// The most sockets init hands to a program: one per processor, and at most this many.
pub const SOCKETS_MAX: usize = 64;

/// The settings of one program of the node.
pub trait Settings: Serialize + DeserializeOwned {
    /// The word the program is started with.
    const ROLE: &'static str;

    /// Whether init handed over what these settings ask for.
    ///
    /// # Errors
    /// What is missing, or what came although nobody asked for it.
    fn check(&self, handed: &Handed) -> Result<(), String>;
}

/// What the store (`azinit s3d`) is started with.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreSettings {
    /// node.toml without the sections of other programs ([`StoreSettings::of`]).
    pub node: NodeToml,
    /// The data disks that were mounted when init started the program. Those that come later it finds
    /// itself.
    pub data_dirs: Vec<PathBuf>,
}

impl StoreSettings {
    /// The store's part of `node`, with the data disks `data_dirs`. The token of the log shipper is
    /// taken out.
    #[must_use]
    pub fn of(node: &NodeToml, data_dirs: &[String]) -> StoreSettings {
        let mut node = node.clone();
        node.logs = None;
        StoreSettings {
            node,
            data_dirs: data_dirs.iter().map(PathBuf::from).collect(),
        }
    }
}

impl Settings for StoreSettings {
    const ROLE: &'static str = roles::S3D;

    fn check(&self, handed: &Handed) -> Result<(), String> {
        match (&self.node.native, handed.native.len()) {
            (Some(_), 0) => Err("no socket for the door of `[native]`".to_string()),
            (None, 1..) => Err("a socket, and node.toml has no `[native]`".to_string()),
            (Some(_), 1..) | (None, 0) => Ok(()),
        }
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

    fn check(&self, handed: &Handed) -> Result<(), String> {
        match handed.native.len() {
            0 => Ok(()),
            _ => Err("a socket, and the log shipper opens no door".to_string()),
        }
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
    /// per processor, so that each has a queue of its own. Empty when node.toml has no `[native]`.
    pub native: Vec<UdpSocket>,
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
    settings_text(&StoreSettings::of(node, &disks)).map(|_| ())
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
