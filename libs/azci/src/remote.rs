//! A job that runs on a member of the mesh, kept as a job of this machine. `azci run --node box -- '<cmd>'` makes the job
//! folder here as for any job (a copy of the checkout, a log, a state, a code) and starts a process, `azci __remote CODE`, that
//! sends the files to the box, follows the job there and writes what it sees into the folder: the log, the state, the files the
//! job wrote. So `status`, `wait`, `watch`, `logs`, `files`, `get`, `cancel`, hooks and timers work on it with the code, and
//! need no `--node`. The box has its own code for the job; it is in the record.
//!
//! ```text
//! <job folder>/remote       node=box, job=<code on the box>, out=<folder>, note=<what the follower last said>
//!              sent         the files of the copy of the checkout that go to the box, each ended by NUL
//!              follow.lock  held by the process that follows the job: one at a time
//!              remote.err   what that process wrote to its error output
//! ```
//!
//! The log of the folder is the log of the box, byte for byte, so a follower that was started again goes on from the length of
//! the file. A follower that ended with no answer (the machine slept, the box was not there for ten minutes) leaves the state
//! as it was; the job then reads as lost, and the next command that names its code starts a follower again.

use std::{fs, io, path::Path};

use crate::{
    file_worker::Worker,
    job::{Job, Spec, State, Status, Store},
    known_files::Known,
    runner,
    textfmt::{one_line, record_line},
};

/// What the job folder knows of the box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// The name of the member of the mesh.
    pub node: String,
    /// The member that gets the job when `node` turns it away before it began: `--node any` names it, and it is asked once.
    pub next: Option<String>,
    /// The code of the job on that member, once the box has started it.
    pub job: Option<String>,
    /// How many bytes the log here had when that member began: a line like "box did not take the job" is not part of the log it is asked for.
    pub log_from: u64,
    /// A folder that the files the job wrote are copied to as well (`--out`).
    pub out: Option<String>,
    /// What the process that follows the job last said about its connection to the box; empty when all is well.
    pub note: String,
    /// What the box said of the job after the job had ended here without it.
    pub late: Option<Late>,
}

/// What a box that had stopped answering said of a job once it was back. The end of the job stays as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Late {
    /// The job had ended there.
    Ended { status: Status, exit: Option<i32>, at_ms: u64 },
    /// The job still ran there, and the box stopped it.
    Stopped { at_ms: u64 },
    /// The box does not know the job any more, or says something that this azci has no name for.
    NotKnown { at_ms: u64 },
}

impl Late {
    fn to_text(self) -> String {
        match self {
            Late::Ended { status, exit, at_ms } => format!("ended {at_ms} {} {}", status.name(), exit.map_or("-".to_string(), |exit| exit.to_string())),
            Late::Stopped { at_ms } => format!("stopped {at_ms}"),
            Late::NotKnown { at_ms } => format!("not-known {at_ms}"),
        }
    }

    fn parse(text: &str) -> Option<Late> {
        let words: Vec<&str> = text.split(' ').collect();
        let at_ms = words.get(1)?.parse().ok()?;
        match (words[0], words.get(2).and_then(|word| Status::parse(word))) {
            ("ended", Some(status)) => Some(Late::Ended { status, exit: words.get(3).and_then(|word| word.parse().ok()), at_ms }),
            ("stopped", _) => Some(Late::Stopped { at_ms }),
            _ => Some(Late::NotKnown { at_ms }),
        }
    }

    /// What a person reads about it.
    pub fn line(self, node: &str) -> String {
        let (at_ms, what) = match self {
            Late::Ended { status, exit, at_ms } => (at_ms, format!("the job had ended there as {}{}", status.name(), exit.map_or(String::new(), |exit| format!(" (exit {exit})")))),
            Late::Stopped { at_ms } => (at_ms, "the job still ran there and was stopped".to_string()),
            Late::NotKnown { at_ms } => (at_ms, "nobody knows there how the job ended".to_string()),
        };
        format!("late: {node} answered again at {}: {what}. The end of this job stays as it is", crate::clock::iso_time(at_ms))
    }
}

impl Record {
    pub fn to_text(&self) -> String {
        let mut text = format!("node={}\n", record_line(&self.node));
        if let Some(next) = &self.next {
            text.push_str(&format!("next={}\n", record_line(next)));
        }
        if let Some(job) = &self.job {
            text.push_str(&format!("job={}\n", record_line(job)));
        }
        if self.log_from > 0 {
            text.push_str(&format!("log_from={}\n", self.log_from));
        }
        if let Some(out) = &self.out {
            text.push_str(&format!("out={}\n", record_line(out)));
        }
        if !self.note.is_empty() {
            text.push_str(&format!("note={}\n", one_line(&self.note, usize::MAX)));
        }
        if let Some(late) = self.late {
            text.push_str(&format!("late={}\n", late.to_text()));
        }
        text
    }

    pub fn parse(text: &str) -> Option<Record> {
        let mut record = Record::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match key {
                "node" => record.node = value.to_string(),
                "next" => record.next = Some(value.to_string()).filter(|v| !v.is_empty()),
                "job" => record.job = Some(value.to_string()).filter(|v| !v.is_empty()),
                "log_from" => record.log_from = value.parse().ok()?,
                "out" => record.out = Some(value.to_string()).filter(|v| !v.is_empty()),
                "note" => record.note = value.to_string(),
                "late" => record.late = Late::parse(value),
                _ => {}
            }
        }
        (!record.node.is_empty()).then_some(record)
    }
}

fn record_path(job: &Job) -> std::path::PathBuf {
    job.dir.join("remote")
}

/// The record of a job that runs on a member of the mesh.
pub fn read(job: &Job) -> Option<Record> {
    Record::parse(&fs::read_to_string(record_path(job)).ok()?)
}

/// Keeps the record, whole or not at all.
pub fn write(job: &Job, record: &Record) -> io::Result<()> {
    crate::fsio::write_whole(&record_path(job), record.to_text()).map_err(io::Error::other)
}

/// The member of the mesh the job runs on.
pub fn node_of(job: &Job) -> Option<String> {
    read(job).map(|record| record.node)
}

/// The names of the files that were sent: those of the copy of the checkout in the work folder.
#[cfg(any(feature = "mesh", test))]
pub fn sent(job: &Job) -> Vec<String> {
    let text = fs::read_to_string(job.dir.join("sent")).unwrap_or_default();
    text.split_terminator('\0').map(str::to_string).collect()
}

/// The member that a job goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Goes<'a> {
    pub node: &'a str,
    /// The one after it, when a person left the choice to azci ([`Record::next`]).
    pub next: Option<&'a str>,
}

/// A job folder for a job that runs on a member: a copy of the checkout, the list of its files and the record. `out` is a folder
/// for the files the job writes, besides the work folder.
pub fn prepare(store: &Store, goes: Goes, spec: &Spec, out: Option<&Path>, checkout: &Path) -> Result<Job, String> {
    let known = Known::of(checkout)?;
    let job = runner::prepare(store, spec, crate::rights::Asked::Elsewhere, |work| Worker::of(store)?.copy_in(&known, work))?;
    let list: String = known.files().iter().map(|name| format!("{name}\0")).collect();
    let out = out.map(|dir| std::path::absolute(dir).map(|dir| dir.display().to_string())).transpose().map_err(|e| format!("--out: {e}"))?;
    let kept = fs::write(job.dir.join("sent"), list).and_then(|()| write(&job, &Record { node: goes.node.to_string(), next: goes.next.map(str::to_string), out, ..Record::default() }));
    match kept {
        Ok(()) => Ok(job),
        Err(why) => Err(runner::failed(&job, format!("the job folder: {why}"))),
    }
}

/// Starts the process that sends the job to the box and follows it. The packed secrets of the job go to it over its standard input.
pub fn launch(store: &Store, job: &Job, secrets: &[u8]) -> Result<(), String> {
    spawn(store, job, secrets).map_err(|why| runner::failed(job, why))
}

fn spawn(store: &Store, job: &Job, secrets: &[u8]) -> Result<(), String> {
    runner::spawn_process(store, job, "__remote", secrets, &job.dir.join("remote.err"))
}

/// Whether an end of the job was written into its folder (by its follower, when the box said how the job ended).
pub fn ended(job: &Job) -> bool {
    let written = fs::read_to_string(job.dir.join("state")).ok().and_then(|text| State::parse(&text));
    written.is_some_and(|state| state.status.is_final())
}

/// Whether the follower of the job ended with no answer, so that the job can be followed again: it has a code on the box, its state
/// is not an end that was written, and nobody has said a word for a while. A job that ended (even as lost, when the box said so)
/// is left as it is.
pub fn needs_follower(job: &Job) -> bool {
    let Some(record) = read(job) else { return false };
    record.job.is_some() && job.state().status == Status::Lost && !ended(job)
}

/// A command that names the code of such a job starts a follower again, so that the job goes on being copied from the box.
pub fn revive(store: &Store, job: &Job) {
    if needs_follower(job) {
        let _ = spawn(store, job, &[]);
    }
}

/// What the box says of a job that has not ended, asked now: `how it is`, or why the box did not say. `None` for a job that
/// ended, a job the box has not started, and a build without the mesh.
pub fn box_says(store: &Store, job: &Job) -> Option<String> {
    let record = read(job)?;
    if record.job.is_none() || ended(job) {
        return None;
    }
    #[cfg(feature = "mesh")]
    return Some(match crate::mesh::net::remote::state_on_box(store, job) {
        Ok(how) => how,
        Err(why) => format!("no answer: {why}"),
    });
    #[cfg(not(feature = "mesh"))]
    {
        let _ = store;
        None
    }
}

/// `azci __remote CODE`: the follower of the job.
pub fn follow(store: &Store, job: &Job) -> Result<(), String> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::remote::follow(store, job);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = (store, job);
        Err("this build of azci has no mesh, so it cannot follow a job on a member".to_string())
    }
}

#[cfg(test)]
#[path = "remote_test.rs"]
mod tests;
