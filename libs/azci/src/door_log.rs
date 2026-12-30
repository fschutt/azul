//! The log of the doors of this machine: one line of JSON for each request of a job that asked for the outside, for 90 days.
//!
//! It answers where a secret went: which repository, workflow, job and step, to which host, how often, last by which commit, and which tries were
//! refused. A line has the name of a secret and never a value, and the path of an address and never its query.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde_json::{json, Value};

const DAYS: i64 = 90;
/// One job does not fill the disk with its requests: after this many lines only what was stopped or refused is written.
const MOST_LINES: usize = 20_000;
const MOST_BAD_LINES: usize = 40_000;
const MOST_TEXT: usize = 300;
/// What is read of a day, and how many refused hosts of a run are told.
const MOST_READ: u64 = 1 << 30;
const MOST_TOLD: usize = 200;

/// What became of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// azci answered it.
    Local,
    /// It went to its host.
    Sent,
    /// The host is not open for the job.
    Refused,
    /// It carried a secret to where that may not go.
    Stopped,
}

impl Verdict {
    pub fn word(self) -> &'static str {
        match self {
            Verdict::Local => "local",
            Verdict::Sent => "sent",
            Verdict::Refused => "refused",
            Verdict::Stopped => "stopped",
        }
    }
}

/// One request, as the log knows it.
#[derive(Clone, Debug)]
pub struct Line<'a> {
    pub step: usize,
    pub label: &'a str,
    pub host: &'a str,
    pub method: &'a str,
    /// Without its query.
    pub path: &'a str,
    pub status: u16,
    pub secrets: &'a [String],
    pub verdict: Verdict,
    /// Why it was refused; else empty.
    pub why: &'a str,
}

/// The folder of the logs in the store.
pub fn folder(store: &Path) -> PathBuf {
    store.join("ci-door")
}

pub struct Log {
    folder: PathBuf,
    /// What each line of this job says: the repository, the commit, the run, the workflow and the job.
    about: Value,
    written: Mutex<usize>,
}

fn day_of(ms: u64) -> i64 {
    i64::try_from(ms / 86_400_000).unwrap_or(0)
}

fn file_of(day: i64) -> String {
    let (year, month, day) = crate::clock::civil(day);
    format!("{year:04}-{month:02}-{day:02}.jsonl")
}

impl Log {
    /// Opens the log and forgets what is older than 90 days.
    pub fn open(store: &Path, about: Value) -> Result<Log, String> {
        Log::open_at(store, about, crate::clock::now_ms())
    }

    fn open_at(store: &Path, about: Value, now: u64) -> Result<Log, String> {
        let folder = folder(store);
        crate::private::make_folder(&folder).map_err(|e| crate::fsio::io_error(&folder, &e))?;
        let oldest = file_of(day_of(now) - DAYS);
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() == oldest.len() && name.ends_with(".jsonl") && name < oldest {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(Log { folder, about, written: Mutex::new(0) })
    }

    /// Writes a line. An error is one of the job: what a secret did is known, or the job does not go on.
    pub fn write(&self, line: &Line<'_>) -> Result<(), String> {
        self.write_at(line, crate::clock::now_ms())
    }

    /// Writes a line into the file of the day of `now`, in milliseconds since 1970: 14 November 2023 goes into `2023-11-14.jsonl`.
    fn write_at(&self, line: &Line<'_>, now: u64) -> Result<(), String> {
        let mut written = self.written.lock().unwrap_or_else(PoisonError::into_inner);
        let bad = matches!(line.verdict, Verdict::Refused | Verdict::Stopped);
        *written += 1;
        if *written > if bad { MOST_BAD_LINES } else { MOST_LINES } {
            // a request with a secret is counted whatever the job did before
            if line.secrets.is_empty() || *written > 10 * MOST_BAD_LINES {
                return if line.secrets.is_empty() { Ok(()) } else { Err("the job has sent its secrets too often".to_string()) };
            }
        }
        let short = |text: &str| crate::textfmt::cut(&text.replace(char::is_control, "?"), MOST_TEXT);
        let mut out = self.about.clone();
        for (key, value) in [
            ("at", json!(crate::clock::iso_time(now))),
            ("step", json!(line.step)),
            ("label", json!(short(line.label))),
            ("host", json!(short(line.host))),
            ("method", json!(short(line.method))),
            ("path", json!(short(line.path))),
            // a request that goes out is written down before it goes
            ("status", if line.status == 0 { Value::Null } else { json!(line.status) }),
            ("secrets", json!(line.secrets)),
            ("verdict", json!(line.verdict.word())),
            ("why", if line.why.is_empty() { Value::Null } else { json!(short(line.why)) }),
        ] {
            out[key] = value;
        }
        let path = self.folder.join(file_of(day_of(now)));
        // one write for the whole line: the doors of two jobs write into one file
        crate::private::append(&path).and_then(|mut file| file.write_all(format!("{out}\n").as_bytes())).map_err(|e| crate::fsio::io_error(&path, &e))
    }
}

/// A host that a door has refused, and to whom.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Refused {
    pub host: String,
    pub job: String,
    /// Where the hosts of the job stand in azci.json ([`crate::azci_json::Who::entry`]).
    pub entry: String,
    pub step: u64,
    pub label: String,
    /// The job holds a secret.
    pub holds: bool,
}

impl Refused {
    /// What a person reads at the end of a run, with the line that opens the host.
    pub fn told(&self) -> String {
        let label = if self.label.starts_with("step ") { String::new() } else { format!(" {}", self.label) };
        let holds = if self.holds { ": the job holds a secret, so only a host that azci.json names for it is open" } else { "" };
        format!("closed: {} for {}, step {}{label}{holds}. It opens with \"{}\" in azci.json at {}", self.host, self.job, self.step, self.host, self.entry)
    }
}

/// What the doors of a run have refused since `from_ms`, each host once for a step.
pub fn refused(store: &Path, run: &str, from_ms: u64) -> std::collections::BTreeSet<Refused> {
    let mut found = std::collections::BTreeSet::new();
    let days = day_of(from_ms)..=day_of(crate::clock::now_ms());
    for day in days.take(3) {
        let Ok(file) = std::fs::File::open(folder(store).join(file_of(day))) else { continue };
        for line in std::io::BufRead::lines(std::io::BufReader::new(std::io::Read::take(file, MOST_READ))).map_while(Result::ok) {
            if !line.contains(run) || !line.contains("\"refused\"") || found.len() >= MOST_TOLD {
                continue;
            }
            let value: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            let holds = value["why"] == crate::door::NOT_OPEN_TO_A_HOLDER;
            // what was refused for another reason is told by its step: no line of azci.json opens it
            if value["run"] == run && value["verdict"] == Verdict::Refused.word() && (holds || value["why"] == crate::door::NOT_OPEN) {
                let text = |key: &str| value[key].as_str().unwrap_or("").to_string();
                found.insert(Refused { host: text("host"), job: text("job"), entry: text("entry"), step: value["step"].as_u64().unwrap_or(0), label: text("label"), holds });
            }
        }
    }
    found
}

#[cfg(test)]
#[path = "door_log_test.rs"]
mod tests;
