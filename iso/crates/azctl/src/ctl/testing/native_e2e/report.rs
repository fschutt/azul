//! What a run saw, line by line, in a file: which node was killed when, what each client was told, what was
//! found afterwards. A red run is read from there, also when the program itself was ended.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_proto::placement::DiskId;
use azlin_proto::units::{Millis, Secs};
use serde::Serialize;

use super::device_kills::Blow;
use super::nodes::{Cluster, Locks, Repair};
use super::orders::Line;
use super::pieces::{ChunkId, Lies, Stand};
use super::plan::Kill;
use super::relay::Passed;
use super::verdict::{Found, MayWait, Outcome, Shown, Thing, Up};
use super::ReadKind;

/// One thing that happened.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Event<'a> {
    Began {
        seed: u64,
        rounds: u32,
        kills: u32,
        second_kills: u32,
        system: &'static str,
    },
    /// All nodes serve, and each has said how its locks stand.
    NodesOpen {
        cluster: Cluster,
        nodes: &'a [(String, Locks)],
    },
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
    /// A node was killed while no client was in the middle of something.
    KilledBetween { node: &'a str },
    /// The cluster has so many servers now.
    Grown {
        servers: &'a [String],
        voting: &'a BTreeSet<String>,
        /// How long it took until the newest one served, and until each voted as the map says.
        ready_after_ms: Millis,
        votes_after_ms: Millis,
    },
    /// A node has everything that was confirmed in its own copy of the metadata.
    HasTheMetadata {
        node: &'a str,
        things: usize,
        after_ms: Millis,
    },
    /// The test has deleted the pieces on a disk of a node that was down.
    PiecesTaken {
        node: &'a str,
        disk: DiskId,
        files: usize,
        /// The chunk that the test watches. This node repairs its group.
        chunk: &'a str,
    },
    /// All pieces are back, and the node says that it has rebuilt or brought home so many since its start.
    /// `lost`: so many pieces were gone that only this node rebuilds.
    Rebuilt {
        node: &'a str,
        lost: u64,
        pieces: u64,
    },
    /// What the disks of the other nodes have right after a kill.
    Left {
        /// The nodes that run.
        on: &'a [String],
        things: &'a [Left],
        may_wait: &'a MayWait,
    },
    /// The operator's order about the repair, and how long it took until the status of the nodes said so.
    RepairIs {
        nodes: &'a [String],
        repair: Repair,
        after_ms: Millis,
    },
    /// Where the pieces lie at a moment at which none of them may have moved.
    Pieces { on: &'a [String], stand: &'a Stand },
    /// Every piece of everything that was confirmed is at home again.
    InPlace {
        after_ms: Millis,
        chunks: usize,
        /// The answer to the first question, right after the return.
        first: &'a Stand,
        load: Option<Load>,
    },
    /// The pieces on the disks at the end of a round to which no name leads. Writes that were broken off have
    /// left them. If there are more from round to round, they fill the disks.
    NoName {
        test: &'a str,
        round: u32,
        chunks: &'a [(ChunkId, Lies)],
    },
    /// The nodes that run have noticed that a killed one is silent, or not within a minute.
    Noticed {
        node: &'a str,
        after_ms: Option<Millis>,
    },
    /// How long the reads of a round took.
    Reads {
        test: &'a str,
        round: u32,
        times: &'a Times,
    },
    /// The writer has finished after a kill. How much it sent again shows whether it went on or began anew.
    Finished {
        client: &'a str,
        /// All bytes that it sent to the nodes.
        sent: u64,
        /// Those that came after the storage had its pack; none when the kill came before that.
        sent_after_stored: Option<u64>,
        /// The time since its line worked again.
        after_ms: Millis,
    },
    /// A command of `azdrive` on one of the computers of a person has ended.
    Computer {
        computer: &'a str,
        verb: &'a str,
        /// Its answer, or its reason.
        said: &'a str,
        /// The bytes that went over the lines meanwhile.
        up: u64,
        down: u64,
        after_ms: Millis,
    },
    /// Something was killed in the middle of the sync of a computer.
    Blow {
        computer: &'a str,
        blow: &'a Blow,
        /// None: it was the program itself.
        node: Option<&'a str>,
        /// The bytes that had gone over the lines.
        up: u64,
        down: u64,
    },
    /// A killed node serves again.
    Back { node: &'a str, after_ms: Millis },
    /// A second client was shown the right head, with its entry or without.
    HeadFound {
        client: &'a str,
        up: Up,
        head: Shown<'a>,
    },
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

/// How many different pieces of something the nodes that run have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Left {
    pub thing: Thing,
    pub seen: Seen,
}

/// What the nodes that run know of something after a kill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Seen {
    /// It was committed so long before the kill, and of its worst chunk so many different pieces are left.
    Committed {
        before: Secs,
        pieces: usize,
        chunks: Vec<ChunkId>,
    },
    /// Their metadata does not know it. That is right for a pack that nobody has confirmed. Whether the node
    /// that was killed knew it cannot be asked.
    CommitNotSeen,
}

/// The times of the reads that had an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Times {
    /// The first read of a client, with its first connection, while all nodes run.
    pub first_with_all: Vec<Millis>,
    /// The same with one node down.
    pub first_with_one_away: Vec<Millis>,
    /// The same of a client that the test lets reach only one node.
    pub first_with_one_way: Vec<Millis>,
    /// Every other read while all nodes run.
    pub with_all: Vec<Millis>,
    pub with_one_away: Vec<Millis>,
    /// The reads of something that the nodes that run may not have.
    pub may_wait: Vec<Millis>,
    /// How long it took until every other node had noticed that one was killed.
    pub noticed: Vec<Millis>,
}

impl Times {
    pub fn add(&mut self, up: Up, kind: ReadKind, all_ways: bool, took: Duration) {
        let list = match (kind, all_ways, up) {
            (ReadKind::MayWait, _, _) => &mut self.may_wait,
            (ReadKind::First, false, _) => &mut self.first_with_one_way,
            (ReadKind::First, true, Up::All) => &mut self.first_with_all,
            (ReadKind::First, true, Up::AllButOne) => &mut self.first_with_one_away,
            (ReadKind::Later, _, Up::All) => &mut self.with_all,
            (ReadKind::Later, _, Up::AllButOne) => &mut self.with_one_away,
        };
        list.push(Millis::from_duration(took));
    }

    /// Takes the times of one more reader.
    pub fn and(&mut self, more: Times) {
        self.first_with_all.extend(more.first_with_all);
        self.first_with_one_away.extend(more.first_with_one_away);
        self.first_with_one_way.extend(more.first_with_one_way);
        self.with_all.extend(more.with_all);
        self.with_one_away.extend(more.with_one_away);
        self.may_wait.extend(more.may_wait);
        self.noticed.extend(more.noticed);
    }
}

impl std::fmt::Display for Times {
    /// The middle value, the slowest, and how many there are.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lists = [
            ("all servers", &self.with_all),
            ("one away", &self.with_one_away),
            ("first read, all servers", &self.first_with_all),
            ("first read, one away", &self.first_with_one_away),
            ("first read, one way", &self.first_with_one_way),
            ("may wait", &self.may_wait),
            ("a dead server noticed", &self.noticed),
        ];
        let mut between = "";
        for (name, list) in lists {
            let mut sorted = list.clone();
            sorted.sort_unstable();
            let middle = sorted.get(sorted.len() / 2);
            let (Some(middle), Some(slowest)) = (middle, sorted.last()) else {
                continue;
            };
            let (middle, slowest) = (middle.get(), slowest.get());
            write!(
                f,
                "{between}{name} {middle}/{slowest} ms ({})",
                sorted.len()
            )?;
            between = "; ";
        }
        Ok(())
    }
}

/// How busy this computer is. A limit of time that was missed on a computer with too much to do says nothing
/// about the storage.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Load {
    /// How many threads wanted to run at once, over the last minute.
    pub last_minute: f64,
    pub cores: usize,
}

impl Load {
    /// None on a system without `/proc/loadavg`.
    pub fn now() -> Option<Load> {
        // policy: the report then says that the load is not known; it decides nothing
        let text = std::fs::read_to_string("/proc/loadavg").ok()?;
        Load::read(&text, std::thread::available_parallelism().ok()?.get())
    }

    pub fn read(text: &str, cores: usize) -> Option<Load> {
        let last_minute = text.split_whitespace().next()?.parse().ok()?;
        Some(Load { last_minute, cores })
    }

    /// More than twice as many threads as cores.
    pub fn is_high(&self) -> bool {
        let cores = u32::try_from(self.cores).unwrap_or(u32::MAX);
        self.last_minute > 2.0 * f64::from(cores)
    }
}

impl std::fmt::Display for Load {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "load {} with {} cores", self.last_minute, self.cores)
    }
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

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
