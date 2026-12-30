//! What a program hands to the client at its start.
//!
//! The program makes one [`ClientSettings`] in its `main` and gives it to
//! [`Client::start`](crate::Client::start). The client reads no environment variable and no settings
//! file, and it changes none of this while it runs. What it keeps for itself (the journal of its
//! uploads and the newest head it has seen) is data and lies in [`ClientSettings::folder`].

use std::{fmt, path::PathBuf, sync::Arc, time::Duration};

use azlin_cluster_map::open::Anchors;
use azlin_contract::native::RETRY_ATTEMPTS;
use azlin_regbase::ClientVersion;
use azlin_wire::verbs::Platform;
use rustls::crypto::CryptoProvider;

use crate::{node::NodeAt, uploads::Uploads};

/// The settings of one client. A program that uses two storages has two clients with two folders:
/// they share no key, no connection and no journal.
#[derive(Clone)]
pub struct ClientSettings {
    /// Where the client keeps its journal and what it has seen. The folder belongs to this client
    /// alone; a second one that opens it is refused. In a backup it belongs together with the data of
    /// the program: what the one has sent, the other has to know.
    pub folder: PathBuf,
    /// By what a map of the storage is believed: the name of the root key, out of the `azlin://`
    /// text. The client checks every map itself; there is no way to hand one in.
    pub anchors: Anchors,
    /// Nodes that are known without a map, for example the one of an `azlin://` text. After the
    /// first map only its nodes are asked. An address here then goes before the one in the map, for
    /// a node that this device reaches another way, and the one in the map is tried after it. The node
    /// proves its key in every case.
    pub nodes: Vec<NodeAt>,
    /// The version of the program. A node says so when it is too old.
    pub version: ClientVersion,
    pub platform: Platform,
    /// Who hears about the steps of the uploads. `None`: nobody.
    pub uploads: Option<Arc<dyn Uploads>>,
    pub limits: Limits,
    /// Who does the cryptography of the connection: `azlin_tls::quic::quic_provider()` in the
    /// apps, the provider of aws-lc-rs in azctl. One whose key exchange is not hybrid is refused.
    pub provider: Arc<CryptoProvider>,
}

impl fmt::Debug for ClientSettings {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("ClientSettings")
            .field("folder", &self.folder)
            .field("anchors", &self.anchors)
            .field("nodes", &self.nodes)
            .field("version", &self.version)
            .field("platform", &self.platform)
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The limits of a client. Each one ends in an answer, none in a wait without end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// How long a node may take until the connection stands and its proof is there.
    pub connect: Duration,
    /// How long the client waits for one node before it tries the next one as well. The first one that
    /// proves who it is gets the question, and the other connections are dropped. So `connect` is
    /// waited out only when no node answers at all.
    pub next: Duration,
    /// How long a node may take for an answer, besides the time that a body needs on the way.
    pub answer: Duration,
    /// The slowest line that is still waited for, in bytes per second: a body of 4 MiB may take
    /// `4 MiB / slowest` longer than a question without one.
    pub slowest: u32,
    /// How often one question is asked in all.
    pub attempts: u32,
    /// The longest wait between two attempts. A node that asks for a longer one gets it: the caller
    /// hears [`NotDone::Later`](crate::NotDone::Later) with that time and the client does not wait.
    pub wait: Duration,
    /// A connection that nobody used for this long is closed.
    pub idle: Duration,
    /// A connection older than this takes no new question.
    pub life: Duration,
    /// How long a stop waits until the nodes have heard that the client goes.
    pub farewell: Duration,
    /// How many packs are on their way at the same time.
    pub uploads: u32,
}

impl Limits {
    /// The limits of an app.
    pub const STANDARD: Limits = Limits {
        connect: Duration::from_secs(10),
        next: Duration::from_millis(300),
        answer: Duration::from_secs(30),
        slowest: 16 * 1024,
        attempts: RETRY_ATTEMPTS,
        wait: Duration::from_secs(30),
        idle: Duration::from_secs(60),
        life: Duration::from_secs(3600),
        farewell: Duration::from_secs(1),
        uploads: 16,
    };

    /// The most uploads at once that a node takes from one device.
    pub const MOST_UPLOADS: u32 = 64;

    /// # Errors
    ///
    /// The name of the first limit with which the client could do nothing.
    pub(crate) fn check(&self) -> Result<(), BadLimit> {
        let is_set = |name, time: Duration| {
            if time.is_zero() {
                Err(BadLimit(name))
            } else {
                Ok(())
            }
        };
        is_set("connect", self.connect)?;
        is_set("next", self.next)?;
        is_set("answer", self.answer)?;
        is_set("wait", self.wait)?;
        is_set("idle", self.idle)?;
        is_set("life", self.life)?;
        is_set("farewell", self.farewell)?;
        if self.slowest == 0 {
            return Err(BadLimit("slowest"));
        }
        if self.attempts == 0 || self.attempts > RETRY_ATTEMPTS {
            return Err(BadLimit("attempts"));
        }
        if self.uploads == 0 || self.uploads > Limits::MOST_UPLOADS {
            return Err(BadLimit("uploads"));
        }
        Ok(())
    }

    /// How long a question with a body of `bytes`, there or back, may take.
    pub(crate) fn time_for(&self, bytes: u64) -> Duration {
        let extra = bytes / u64::from(self.slowest.max(1));
        self.answer.saturating_add(Duration::from_secs(extra))
    }
}

/// A limit with which the client could do nothing, by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadLimit(pub &'static str);

impl fmt::Display for BadLimit {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "the limit `{}` of the storage client is out of its range",
            self.0
        )
    }
}

impl std::error::Error for BadLimit {}
