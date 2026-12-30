//! What a server says about itself, every 30 seconds, under its own signature (`node_status.facts` and `node_status.sig`).
//!
//! An update goes on to the next server when the last one says that it is well. A change of the map waits until the servers say that
//! their data lies where it belongs. An old database is deleted when every server says that it uses the new one. The other columns of
//! `node_status` are for the eye: whoever can write the database can write "ready" there for a server that is off, and the next server
//! would be stopped as well.
//!
//! ```text
//! server 7 writes    facts {"server":7,"said_at":1790000000,"ready":"ready","release":"v41",...}   sig <by server 7>
//! azctl reads        the word of server 7, when the signature is that of the key which the signed row of server 7 names
//! ```
//!
//! A server without such a word is not well and not ill: nobody knows, and whoever waits goes on waiting ([`NoWord`]).
//!
//! An old word that somebody puts back is still signed. So the time stands in the signed text, and [`Word::within`] asks two clocks:
//! that of the database when it took the row, and that of the server when it signed.

use std::fmt;

use azlin_cluster_map::mark::MapMark;
use serde::{Deserialize, Serialize};

use crate::admin_doc::RaftRole;
use crate::args;
use crate::control::{Heard, NodeStatus, DB_NOW_SQL, MISSING_UNKNOWN};
use crate::hrana::Stmt;
use crate::keys::HasStoreKeys;
use crate::nodesig::{NodeReport, NodeSigned, Refused};
use crate::pghealth::PgHealth;
use crate::rowsig::Msg;
use crate::units::Secs;

/// How far the time in a word may be from the clock of the database for the server to count as ready. A word outside of it was put back
/// by somebody, or the clock of the server is wrong; the next step of an update waits in both cases.
pub const WORD_FITS: Secs = Secs::new(600);

/// Whether a server takes requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Readiness {
    Ready,
    NotReady,
}

/// The pieces that a server misses and that can be made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MissingPieces {
    Known(u64),
    /// Its own list could not be read. That is not "none".
    Unreadable,
}

/// The map that a server works with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldMap {
    None,
    Map(MapMark),
}

/// What a server says about the groups of pieces that it looks after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlacedPieces {
    /// It has no disks for pieces, so none of the cluster's lie on it.
    NoneHere,
    Report(Box<PgHealth>),
}

/// Which signed list of the databases a server uses ([`azlin_cluster_map::endpoints`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HeldList {
    /// It has none yet and uses the address of its node.toml.
    None,
    Uses {
        number: u64,
    },
    /// It has got list `offered` and tried it, and these databases did not answer. It goes on with list `uses`, or with node.toml when
    /// that is 0.
    Refused {
        uses: u64,
        offered: u64,
        databases: Vec<String>,
    },
}

/// The key of the metadata group that the first server of a cluster makes. The operator signs the map that names it, and takes it from
/// here alone: whoever could put his own key there would write credentials for everybody.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupKey {
    /// The release of this server does not speak of it.
    #[default]
    DidNotSay,
    /// This server has made none.
    NotMade,
    Made {
        /// The public half, in hex as `azlin_creds::SignerPublic::to_bytes` gives it.
        public: String,
    },
}

/// The work of repair that a server has before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepairAhead {
    pub bytes_left: u64,
    /// Bytes a second, over the last minute.
    pub rate: u64,
}

/// What a server says. A field that is new in a later release gets `#[serde(default)]` with a value that means "it did not say": during
/// an update servers of two releases stand beside each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    /// Its number. The signature is asked for the key of this one server.
    pub server: u64,
    /// By its own clock, unix seconds.
    pub said_at: i64,
    pub release: String,
    /// By its own clock, unix seconds.
    pub started_at: i64,
    pub ready: Readiness,
    pub role: RaftRole,
    pub term: u64,
    /// The newest entry of the metadata log that it has applied, 0 for none.
    pub applied: u64,
    /// The protocol of the metadata log that it reads (`crate::raft::PROTOCOL`).
    pub raft_protocol: u32,
    pub disk_used: u64,
    pub disk_total: u64,
    pub failed_disks: Vec<String>,
    pub missing: MissingPieces,
    pub repair: RepairAhead,
    /// By its own clock, unix seconds; 0 for never.
    pub last_scrub_at: i64,
    pub map: HeldMap,
    pub placed: PlacedPieces,
    pub databases: HeldList,
    #[serde(default)]
    pub group_key: GroupKey,
}

/// The text of [`Facts`], as it is signed and stored. It stays a text until its signature was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactsText {
    server: u64,
    text: String,
}

impl NodeReport for FactsText {
    const TABLE: &'static str = "node_status";

    fn node_id(&self) -> u64 {
        self.server
    }

    fn message(&self) -> Vec<u8> {
        // the number once more in front: a text that was signed for another server is refused before anybody reads it
        Msg::new(Self::TABLE)
            .int(i64::try_from(self.server).unwrap_or(-1))
            .text(&self.text)
            .bytes()
    }
}

/// A word ready to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedFacts(NodeSigned<FactsText>);

impl SignedFacts {
    /// # Errors
    /// `facts` cannot be written as a text.
    pub fn sign(facts: &Facts, by: &impl HasStoreKeys) -> Result<SignedFacts, serde_json::Error> {
        let text = FactsText {
            server: facts.server,
            text: serde_json::to_string(facts)?,
        };
        Ok(SignedFacts(NodeSigned::sign(text, by)))
    }

    /// Puts it into the row that the heartbeat has made.
    #[must_use]
    pub fn stmt(&self) -> Stmt {
        let FactsText { server, text } = self.0.claimed();
        Stmt::new(
            store_sql(),
            args![
                text.as_str(),
                self.0.sig(),
                i64::try_from(*server).unwrap_or(-1)
            ],
        )
    }
}

/// The statement that stores a word; its third argument is the number of the server. The text and its signature go in one statement, so
/// nobody reads one without the other, and the database notes the time by its own clock.
#[must_use]
pub fn store_sql() -> String {
    format!(
        "update node_status set facts = ?1, sig = ?2, received_at = {DB_NOW_SQL} where node_id = ?3"
    )
}

// ---- reading --------------------------------------------------------------------------------------------------------------------

/// What `node_status` holds of a word, as it was read. Nothing in it is believed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WordRow {
    pub facts: Option<String>,
    pub sig: Option<String>,
    /// When the database took the row, by its own clock.
    pub received_at: Option<i64>,
}

/// Why nobody knows what a server says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoWord {
    /// It has no row: it never reported, or somebody deleted it.
    NoRow,
    /// The row has no signed text: it is from before a server signed, or somebody else wrote it.
    NotSigned,
    /// The signature is not that of this server.
    NotHis(Refused),
    /// It signed a text that this program does not read. A newer release of the servers says more than an old azctl knows.
    Unreadable(String),
}

impl fmt::Display for NoWord {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoWord::NoRow => out.write_str("it has not reported"),
            NoWord::NotSigned => out.write_str("its report has no signature"),
            NoWord::NotHis(why) => write!(out, "its report is not its own: {why}"),
            NoWord::Unreadable(why) => {
                write!(
                    out,
                    "its report is of a newer release than this program: {why}"
                )
            }
        }
    }
}

impl std::error::Error for NoWord {}

/// What a server said, checked with its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    facts: Facts,
    heard: Heard,
}

impl Word {
    /// The word of server `server` in `row`, read when the clock of the database said `db_now`.
    ///
    /// `sign_pubkey` comes from a row that the token master signed or from the signed map, never from `node_status` or from an
    /// unchecked row of `nodes`: whoever writes the report would else write the key beside it.
    ///
    /// # Errors
    /// Why nobody knows what it says.
    pub fn read(
        server: u64,
        sign_pubkey: &str,
        row: Option<&WordRow>,
        db_now: i64,
    ) -> Result<Word, NoWord> {
        let row = row.ok_or(NoWord::NoRow)?;
        let (Some(text), Some(sig)) = (&row.facts, &row.sig) else {
            return Err(NoWord::NotSigned);
        };
        let text = FactsText {
            server,
            text: text.clone(),
        };
        let text = NodeSigned::new(text, sig.as_str())
            .verify(server, sign_pubkey)
            .map_err(NoWord::NotHis)?;
        let facts: Facts =
            serde_json::from_str(&text.text).map_err(|e| NoWord::Unreadable(e.to_string()))?;
        if facts.server != server {
            return Err(NoWord::NotHis(Refused::NamesAnotherNode));
        }
        let heard = Heard::new(db_now, row.received_at, Some(facts.said_at));
        Ok(Word { facts, heard })
    }

    #[must_use]
    pub const fn facts(&self) -> &Facts {
        &self.facts
    }

    /// When the database took it, and the clock of the database at the read.
    #[must_use]
    pub const fn heard(&self) -> Heard {
        self.heard
    }

    /// Whether the server said it within the last `within`: the database took it by then, and the server signed it by then too, give or
    /// take [`WORD_FITS`] between the two clocks.
    #[must_use]
    pub fn within(&self, within: Secs) -> bool {
        self.heard.within(within)
            && self.clocks_apart() <= within.get().saturating_add(WORD_FITS.get())
    }

    /// The seconds between the time in the word and the clock of the database at the read.
    fn clocks_apart(&self) -> u64 {
        self.heard.db_now.get().abs_diff(self.facts.said_at)
    }

    /// The word as the pages and the gates of azctl read it. A server whose word is old, or whose clock is wrong, is not ready in it,
    /// whatever the word says.
    #[must_use]
    pub fn status(&self) -> NodeStatus {
        let f = &self.facts;
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        NodeStatus {
            node_id: n(f.server),
            release: Some(f.release.clone()),
            role: Some(f.role.as_str().to_string()),
            term: Some(n(f.term)),
            applied_index: Some(n(f.applied)),
            missing_pieces: Some(match f.missing {
                MissingPieces::Known(count) => n(count),
                MissingPieces::Unreadable => MISSING_UNKNOWN,
            }),
            repair_bytes_left: Some(n(f.repair.bytes_left)),
            repair_rate: Some(n(f.repair.rate)),
            repair_eta: Some(n(f
                .repair
                .bytes_left
                .checked_div(f.repair.rate)
                .unwrap_or(0))),
            last_scrub_at: Some(f.last_scrub_at),
            disk_used: Some(n(f.disk_used)),
            disk_total: Some(n(f.disk_total)),
            started_at: Some(f.started_at),
            ready: match f.ready {
                Readiness::Ready => self.clocks_apart() <= WORD_FITS.get(),
                Readiness::NotReady => false,
            },
            reported_at: Some(f.said_at),
            failed_disks: Some(f.failed_disks.join(",")),
            received_at: self.heard.received_at.map(|at| at.get()),
            pg_short_groups: match &f.placed {
                PlacedPieces::NoneHere => None,
                PlacedPieces::Report(health) => {
                    Some(i64::try_from(health.histogram.below(6)).unwrap_or(i64::MAX))
                }
            },
            heard_age: self.heard.age_or_reported(),
        }
    }
}

#[cfg(test)]
#[path = "tests/server_word_tests.rs"]
mod tests;
