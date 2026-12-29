//! What a run saw, line by line, in a file: which node was killed when, what each client was told, what was
//! found afterwards. A red run is read from there, also when the program itself was ended.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_proto::units::Millis;
use serde::Serialize;

use super::nodes::Locks;
use super::orders::Line;
use super::plan::Kill;
use super::relay::Passed;
use super::verdict::{Found, Outcome, Shown, Up};

/// One thing that happened.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event<'a> {
    Began {
        seed: u64,
        rounds: u32,
        kills: u32,
        system: &'static str,
    },
    /// All nodes serve, and each has said how its locks stand.
    NodesOpen { nodes: &'a [(String, Locks)] },
    /// A line of a client process.
    Told { client: &'a str, line: &'a Line },
    /// A node was killed.
    Killed {
        client: &'a str,
        kill: &'a Kill,
        node: &'a str,
        /// The leader of the metadata group before the kill, as far as a node knew one.
        leader: Option<&'a str>,
        /// What had gone through the relay to the node that the client speaks with.
        passed: Passed,
    },
    /// The writer has finished after a kill. How much it sent again shows whether it went on or began anew.
    Finished {
        client: &'a str,
        /// All bytes that it sent to the nodes.
        sent: u64,
        /// Those that came after the storage had its pack; none when the kill came before that.
        sent_after_stored: Option<u64>,
    },
    /// A killed node serves again.
    Back { node: &'a str, after_ms: Millis },
    /// A second client was shown the right head, with its entry or without.
    HeadFound {
        client: &'a str,
        up: Up,
        head: Shown<'a>,
    },
    /// A second client was shown a head that was there before the confirmed one, and looks again.
    HeadLate { client: &'a str, head: Shown<'a> },
    /// A second client has read a pack.
    PackFound {
        client: &'a str,
        up: Up,
        pack: u32,
        found: &'a Found,
        outcome: Outcome,
    },
    /// Something is not as it has to be.
    Wrong { client: &'a str, why: &'a str },
    /// A test has ended.
    Ended {
        test: &'a str,
        round: u32,
        ms: Millis,
    },
}

/// One line of the file.
#[derive(Serialize)]
struct Entry<'a> {
    at_ms: Millis,
    #[serde(flatten)]
    event: &'a Event<'a>,
}

/// The files of a run: the report, the orders of the clients, and copies of what they sent.
pub struct Files {
    folder: PathBuf,
    report: Mutex<File>,
    began: Instant,
}

impl Files {
    /// Makes the folder of a run.
    ///
    /// # Errors
    /// Something is there already: a run never mixes with an earlier one.
    pub fn new(folder: &Path) -> Result<Files, String> {
        let fault = |e: std::io::Error| format!("{}: {e}", folder.display());
        if let Some(above) = folder.parent() {
            std::fs::create_dir_all(above).map_err(fault)?;
        }
        std::fs::create_dir(folder).map_err(fault)?;
        for part in [KEPT, READ, DEVICES] {
            std::fs::create_dir(folder.join(part)).map_err(fault)?;
        }
        let report = File::create_new(folder.join(REPORT)).map_err(fault)?;
        Ok(Files {
            folder: folder.to_path_buf(),
            report: Mutex::new(report),
            began: Instant::now(),
        })
    }

    /// Where the orders and the error outputs of the clients lie.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The folder with the copies of the packs that a test has sent. Each test has its own.
    ///
    /// # Errors
    /// The disk.
    pub fn kept(&self, test: &str) -> Result<PathBuf, String> {
        made(self.folder.join(KEPT).join(test))
    }

    /// The folder of a device: what its client library writes down.
    ///
    /// # Errors
    /// The disk.
    pub fn device(&self, name: &str) -> Result<PathBuf, String> {
        made(self.folder.join(DEVICES).join(name))
    }

    /// The file for a pack that a client reads.
    pub fn read(&self, client: &str, pack: u32) -> PathBuf {
        self.folder.join(READ).join(format!("{client}-{pack}.pack"))
    }

    /// Writes one event down, before the run goes on.
    ///
    /// # Errors
    /// The disk.
    pub fn say(&self, event: &Event<'_>) -> Result<(), String> {
        let entry = Entry {
            at_ms: Millis::from_duration(self.began.elapsed()),
            event,
        };
        let mut line = serde_json::to_vec(&entry).map_err(|e| format!("the report: {e}"))?;
        line.push(b'\n');
        let mut report = self.report.lock().unwrap_or_else(PoisonError::into_inner);
        report
            .write_all(&line)
            .map_err(|e| format!("the report: {e}"))
    }

    /// Writes down that a test has ended, and how long it took.
    ///
    /// # Errors
    /// The disk.
    pub fn ended(&self, test: &str, round: u32, took: Duration) -> Result<(), String> {
        self.say(&Event::Ended {
            test,
            round,
            ms: Millis::from_duration(took),
        })
    }
}

const REPORT: &str = "report.jsonl";
const KEPT: &str = "kept";
const READ: &str = "read";
const DEVICES: &str = "devices";

fn made(folder: PathBuf) -> Result<PathBuf, String> {
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(folder)
}
