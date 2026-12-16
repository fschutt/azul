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
    job::{Job, Spec, State, Status, Store},
    runner,
};

/// What the job folder knows of the box.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    /// The name of the member of the mesh.
    pub node: String,
    /// The code of the job on that member, once the box has started it.
    pub job: Option<String>,
    /// A folder that the files the job wrote are copied to as well (`--out`).
    pub out: Option<String>,
    /// What the process that follows the job last said about its connection to the box; empty when all is well.
    pub note: String,
}

/// A value of the record: one line, without control characters.
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().to_string()
}

impl Record {
    pub fn to_text(&self) -> String {
        let mut text = format!("node={}\n", one_line(&self.node));
        if let Some(job) = &self.job {
            text.push_str(&format!("job={}\n", one_line(job)));
        }
        if let Some(out) = &self.out {
            text.push_str(&format!("out={}\n", one_line(out)));
        }
        if !self.note.is_empty() {
            text.push_str(&format!("note={}\n", one_line(&self.note)));
        }
        text
    }

    pub fn parse(text: &str) -> Option<Record> {
        let mut record = Record::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            let value = value.trim();
            match key {
                "node" => record.node = value.to_string(),
                "job" => record.job = Some(value.to_string()).filter(|v| !v.is_empty()),
                "out" => record.out = Some(value.to_string()).filter(|v| !v.is_empty()),
                "note" => record.note = value.to_string(),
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
    let part = job.dir.join(format!("remote.{}", std::process::id()));
    fs::write(&part, record.to_text())?;
    fs::rename(part, record_path(job))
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

/// A job folder for a job that runs on `node`: a copy of the checkout, the list of its files and the record. `out` is a folder
/// for the files the job writes, besides the work folder.
pub fn prepare(store: &Store, node: &str, spec: &Spec, out: Option<&Path>, checkout: &Path) -> Result<Job, String> {
    let names = runner::checkout_files(checkout)?;
    let job = runner::prepare(store, spec, |work| runner::copy_files(checkout, work, &names))?;
    let list: String = names.iter().map(|name| format!("{name}\0")).collect();
    let out = out.map(|dir| std::path::absolute(dir).map(|dir| dir.display().to_string())).transpose().map_err(|e| format!("--out: {e}"))?;
    let kept = fs::write(job.dir.join("sent"), list).and_then(|()| write(&job, &Record { node: node.to_string(), job: None, out, note: String::new() }));
    match kept {
        Ok(()) => Ok(job),
        Err(why) => Err(runner::failed(&job, format!("the job folder: {why}"))),
    }
}

/// Starts the process that sends the job to the box and follows it.
pub fn launch(store: &Store, job: &Job) -> Result<(), String> {
    spawn(store, job).map_err(|why| runner::failed(job, why))
}

fn spawn(store: &Store, job: &Job) -> Result<(), String> {
    runner::spawn_process(store, job, "__remote", &[], &job.dir.join("remote.err"))
}

/// Whether an end of the job was written into its folder (by its follower, when the box said how the job ended).
fn ended(job: &Job) -> bool {
    let written = fs::read_to_string(job.dir.join("state")).ok().and_then(|text| State::parse(&text));
    written.is_some_and(|state| state.status.is_final())
}

/// Whether the follower of the job ended with no answer, so that the job can be followed again: it has a code on the box, its state
/// is not an end that was written, and nobody has said a word for a while. A job that ended (even as lost, when the box said so)
/// is left as it is.
fn needs_follower(job: &Job) -> bool {
    let Some(record) = read(job) else { return false };
    record.job.is_some() && job.state().status == Status::Lost && !ended(job)
}

/// A command that names the code of such a job starts a follower again, so that the job goes on being copied from the box.
pub fn revive(store: &Store, job: &Job) {
    if needs_follower(job) {
        let _ = spawn(store, job);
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
