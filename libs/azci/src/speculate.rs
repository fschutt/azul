//! Speculative splitting (compute design 3a, without snapshots). Every step starts at once
//! on its own copy of the workspace, and Wasmer's syscall trace says what it looked at.
//! The steps are then committed in file order: a step stands if no earlier step wrote
//! anything it read, listed or looked for, and its writes are applied; otherwise it runs
//! again on the updated workspace. The result is that of a serial run.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use crate::{
    clock::{now_ms, seconds},
    job::{Job, Spec, State, Status, Store},
    runner,
    step_read::{self, Stands},
};

/// The `RUST_LOG` that makes Wasmer log every WASIX call with its paths.
pub const TRACE_FILTER: &str = "wasmer_wasix::syscalls=trace";

/// The most bytes of the raw trace of one step that are kept on disk. What is more is thrown away, the trace ends with
/// `TRACE_CUT`, and `Reads::cut` says so.
pub const MOST_TRACE_BYTES: u64 = 256 << 20;
/// The last line of a trace that was cut at `MOST_TRACE_BYTES`.
pub const TRACE_CUT: &str = "azci-trace-cut\n";
/// The variable that sets another cap, in bytes. Between `LEAST_TRACE_BYTES` and `LARGEST_TRACE_BYTES`; another value is not
/// taken, and a line says so.
pub const TRACE_CAP_VARIABLE: &str = "AZCI_TRACE_MOST_BYTES";
const LEAST_TRACE_BYTES: u64 = 4 << 10;
const LARGEST_TRACE_BYTES: u64 = 4 << 30;

/// The cap of the raw trace of a step: `MOST_TRACE_BYTES`, or what `TRACE_CAP_VARIABLE` says.
pub fn most_trace_bytes() -> u64 {
    most_trace_bytes_for(std::env::var(TRACE_CAP_VARIABLE).ok().as_deref())
}

/// The cap for a value of the variable.
pub fn most_trace_bytes_for(value: Option<&str>) -> u64 {
    let Some(text) = value.filter(|v| !v.is_empty()) else { return MOST_TRACE_BYTES };
    match text.parse::<u64>() {
        Ok(n) if (LEAST_TRACE_BYTES..=LARGEST_TRACE_BYTES).contains(&n) => n,
        _ => {
            eprintln!("{TRACE_CAP_VARIABLE}={text} is not a number of bytes between {LEAST_TRACE_BYTES} and {LARGEST_TRACE_BYTES}: the cap stays {MOST_TRACE_BYTES}");
            MOST_TRACE_BYTES
        }
    }
}

/// What a step looked at in the workspace. Paths are relative to it, `""` is its top.
#[derive(Clone, Debug, Default)]
pub struct Reads {
    /// Trace lines understood. None at all: there is no trace to trust.
    pub lines: u64,
    /// Paths read or looked for, found or not.
    pub paths: BTreeSet<String>,
    /// Looked up relative to an open directory: these match any path that ends so.
    pub names: BTreeSet<String>,
    /// Directories listed.
    pub listed: BTreeSet<String>,
    /// How many calls of each kind the trace has (`path_open`, `clock_time_get`, `random_get`, ...).
    pub calls: BTreeMap<String, u64>,
    /// Of `paths` and `names`: what was opened (`path_open`), and what was only asked about (`path_filestat_get`,
    /// `path_readlink`). A path written by a program is in `opened` too: what a step wrote is told by comparing the folder.
    pub opened: BTreeSet<String>,
    pub stated: BTreeSet<String>,
    /// The trace was cut at `MOST_TRACE_BYTES`: it says what the step looked at only in part, and is not used.
    pub cut: bool,
}

/// The parts of a path without `.`, `..` and doubled slashes.
fn clean(path: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts
}

/// `/work/a/../b` is `b`; `None` outside the workspace.
fn in_workspace(path: &str) -> Option<String> {
    match clean(path).split_first() {
        Some((&"work", rest)) => Some(rest.join("/")),
        _ => None,
    }
}

/// The string at the start of `text`, written as Rust writes it: `"a \"b\""`.
fn quoted(text: &str) -> Option<String> {
    let mut chars = text.strip_prefix('"')?.chars();
    let mut value = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(value),
            '\\' => value.push(chars.next()?),
            c => value.push(c),
        }
    }
}

impl Reads {
    /// One line of Wasmer's trace, e.g.
    /// `... wasmer_wasix::syscalls::wasi::path_filestat_get: path="/work/a" fd=5`
    pub fn add(&mut self, line: &str) {
        if line.trim_end() == TRACE_CUT.trim_end() {
            self.cut = true;
            return;
        }
        let Some((_, call)) = line.split_once("wasmer_wasix::syscalls::") else {
            return;
        };
        let Some((module, rest)) = call.split_once(": ") else {
            return;
        };
        let name = module.rsplit("::").next().unwrap_or(module);
        self.lines += 1;
        // a name of a call, and nothing a line could carry in
        let known = name.len() <= 40 && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        *self.calls.entry(if known { name } else { "other" }.to_string()).or_default() += 1;
        // they say where a process is, not what it looks at
        if name == "getcwd" || name.starts_with("fd_prestat") {
            return;
        }
        if let Some(dir) = rest.strip_prefix("reading dir ") {
            if let Some(dir) = quoted(dir).and_then(|d| in_workspace(&d)) {
                self.listed.insert(dir);
            }
            return;
        }
        // `path=` also finds `old_path=` and `new_path=`; a program run has `name=`
        let key = if name.starts_with("proc_") { "name=" } else { "path=" };
        let mut left = rest;
        while let Some(at) = left.find(key) {
            left = &left[at + key.len()..];
            let Some(path) = quoted(left) else { continue };
            let seen = if path.starts_with('/') {
                let Some(path) = in_workspace(&path) else { continue };
                self.paths.insert(path.clone());
                path
            } else {
                let parts: Vec<&str> = path
                    .split('/')
                    .filter(|p| !matches!(*p, "" | "." | ".."))
                    .collect();
                if parts.is_empty() {
                    continue;
                }
                let name = parts.join("/");
                self.names.insert(name.clone());
                name
            };
            // Wasmer 7 names the call `path_open2`
            match name {
                n if n.starts_with("path_open") => {
                    self.opened.insert(seen);
                }
                "path_filestat_get" | "path_readlink" => {
                    self.stated.insert(seen);
                }
                _ => {}
            }
        }
    }
}

/// A path read through a symbolic link also reads what the link points to.
fn follow_links(paths: &mut BTreeSet<String>, work: &Path) {
    let mut todo: Vec<(String, u8)> = paths.iter().map(|p| (p.clone(), 0)).collect();
    while let Some((path, depth)) = todo.pop() {
        let parts: Vec<&str> = path.split('/').collect();
        for end in 1..=parts.len() {
            let link = parts[..end].join("/");
            let Ok(target) = fs::read_link(work.join(&link)) else { continue };
            let target = target.to_string_lossy();
            let target = if target.starts_with('/') {
                target.into_owned()
            } else {
                format!("/work/{}/{target}", parts[..end - 1].join("/"))
            };
            if let Some(real) = in_workspace(&format!("{target}/{}", parts[end..].join("/"))) {
                paths.insert(link);
                if depth < 8 && paths.insert(real.clone()) {
                    todo.push((real, depth + 1));
                }
            }
            break;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Added,
    Modified,
    Removed,
}

/// Enough of a file's metadata to see that it was written to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    dir: bool,
    bytes: u64,
    modified: (i64, i64),
    /// The inode's change time: a program cannot set it back.
    changed: (i64, i64),
}

fn stamp(meta: &fs::Metadata) -> Stamp {
    let mut stamp = Stamp { dir: meta.is_dir(), ..Stamp::default() };
    // a directory changes by what is added to or removed from it, which is seen there
    if !stamp.dir {
        stamp.bytes = meta.len();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            stamp.modified = (meta.mtime(), meta.mtime_nsec());
            stamp.changed = (meta.ctime(), meta.ctime_nsec());
        }
    }
    stamp
}

/// Everything in a folder, parents before their contents.
pub type Tree = BTreeMap<String, Stamp>;

pub fn scan(root: &Path) -> Tree {
    let mut tree = Tree::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            // does not follow symbolic links
            let Ok(meta) = entry.metadata() else { continue };
            let path = entry.path();
            if meta.is_dir() {
                folders.push(path.clone());
            }
            if let Ok(relative) = path.strip_prefix(root) {
                tree.insert(relative.to_string_lossy().into_owned(), stamp(&meta));
            }
        }
    }
    tree
}

/// What was written between two scans.
pub fn changes(before: &Tree, after: &Tree) -> BTreeMap<String, Change> {
    let mut changes = BTreeMap::new();
    for (path, now) in after {
        match before.get(path) {
            None => {
                changes.insert(path.clone(), Change::Added);
            }
            Some(then) if then != now => {
                changes.insert(path.clone(), Change::Modified);
            }
            Some(_) => {}
        }
    }
    for path in before.keys().filter(|p| !after.contains_key(*p)) {
        changes.insert(path.clone(), Change::Removed);
    }
    changes
}

/// Makes `to` what `from` is: a folder, a link or a file.
fn copy_entry(from: &Path, to: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("copying {}: {e}", from.display());
    let meta = fs::symlink_metadata(from).map_err(failed)?;
    let there = fs::symlink_metadata(to).ok();
    if meta.is_dir() {
        if there.is_some_and(|t| !t.is_dir()) {
            fs::remove_file(to).map_err(failed)?;
        }
        return fs::create_dir_all(to).map_err(failed);
    }
    match there {
        Some(t) if t.is_dir() => fs::remove_dir_all(to).map_err(failed)?,
        Some(_) => fs::remove_file(to).map_err(failed)?,
        None => {}
    }
    #[cfg(unix)]
    if meta.file_type().is_symlink() {
        let target = fs::read_link(from).map_err(failed)?;
        return std::os::unix::fs::symlink(target, to).map_err(failed);
    }
    let Stands::File(open) = step_read::at(from)? else { return Err(format!("copying {}: it is no file any more", from.display())) };
    let modified = open.modified;
    let mut room = u64::MAX;
    open.copy_to(to, &mut room)?;
    // the copy keeps the time of the file: git and cargo take a file with another time for a changed one and read all of it again
    if let Some(modified) = modified {
        let _ = fs::File::options().write(true).open(to).and_then(|file| file.set_times(fs::FileTimes::new().set_modified(modified)));
    }
    Ok(())
}

pub(crate) fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
    for path in scan(from).keys() {
        copy_entry(&from.join(path), &to.join(path))?;
    }
    Ok(())
}

/// Does to `to` what a step did to its copy `from`.
pub fn apply(changes: &BTreeMap<String, Change>, from: &Path, to: &Path) -> Result<(), String> {
    // what is gone first, the contents before their folder
    for (path, change) in changes.iter().rev() {
        if *change == Change::Removed {
            let target = to.join(path);
            let _ = match fs::symlink_metadata(&target) {
                Ok(meta) if meta.is_dir() => fs::remove_dir(&target),
                _ => fs::remove_file(&target),
            };
        }
    }
    for (path, change) in changes {
        if *change != Change::Removed {
            copy_entry(&from.join(path), &to.join(path))?;
        }
    }
    Ok(())
}

/// The first write of an earlier step that a step with these reads should have seen.
pub fn conflict(reads: &Reads, written: &BTreeMap<String, Change>) -> Option<String> {
    let read = written.keys().find(|path| {
        reads.paths.contains(*path)
            || reads
                .names
                .iter()
                .any(|name| *path == name || path.ends_with(&format!("/{name}")))
    });
    // a listing changes when a name appears or goes, not when a file's contents change
    let listed = || {
        written
            .iter()
            .find(|(path, change)| {
                let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
                **change != Change::Modified && reads.listed.contains(folder)
            })
            .map(|(path, _)| path)
    };
    read.or_else(listed).cloned()
}

pub(crate) fn read_trace(job: &Job) -> Reads {
    let mut reads = Reads::default();
    if let Ok(file) = fs::File::open(job.trace_path()) {
        let mut file = BufReader::new(file);
        let mut line = Vec::new();
        while file.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
            reads.add(&String::from_utf8_lossy(&line));
            line.clear();
        }
    }
    follow_links(&mut reads.paths, &job.work());
    follow_links(&mut reads.listed, &job.work());
    reads
}

/// Runs `steps` speculatively, at most `at_once` together. The merged workspace is the
/// work folder of a job of its own. True when every step passed.
pub fn run(
    store: &Store,
    checkout: &Path,
    steps: &[String],
    like: &Spec,
    at_once: usize,
) -> Result<bool, String> {
    let began = Instant::now();
    let mut result_state = State::new(Status::Preparing);
    result_state.started_ms = now_ms();
    let spec = Spec {
        command: format!("split --speculate ({} steps)", steps.len()),
        engine: like.engine,
        ..Spec::default()
    };
    let result = runner::prepare(store, &spec, crate::rights::Asked::Judged, |work| runner::copy_checkout(checkout, work))?;

    // a copy for each step, all of the same state, before anything is committed
    let mut copies = Vec::new();
    for command in steps {
        let spec = Spec {
            command: command.clone(),
            trace: true,
            ..like.clone()
        };
        let job = runner::prepare(store, &spec, crate::rights::Asked::By(crate::rights::Origin::Here), |work| copy_tree(&result.work(), work))?;
        let before = scan(&job.work());
        copies.push((job, before));
    }

    let mut written: BTreeMap<String, Change> = BTreeMap::new();
    let mut launched = 0;
    let (mut once, mut failed, mut serial_ms) = (0, 0, 0);
    let mut report = String::new();
    for index in 0..copies.len() {
        let speculated = loop {
            let running = |n: usize| {
                copies[..n]
                    .iter()
                    .filter(|(job, _)| !job.state().status.is_final())
                    .count()
            };
            while launched < copies.len() && running(launched) < at_once.max(1) {
                runner::launch(store, &copies[launched].0, &[])?;
                launched += 1;
            }
            let state = copies[index].0.state();
            if index < launched && state.status.is_final() {
                break state;
            }
            thread::sleep(Duration::from_millis(50));
        };

        let (job, before) = &copies[index];
        let reads = read_trace(job);
        let why = if reads.lines == 0 {
            Some("there is no trace".to_string())
        } else if reads.cut {
            Some("the trace was cut".to_string())
        } else {
            conflict(&reads, &written)
        };
        let (job, before, state, how) = match why {
            None => {
                once += 1;
                (job.clone(), before.clone(), speculated, "once".to_string())
            }
            Some(why) => {
                let spec = Spec { trace: false, ..job.spec() };
                let again =
                    runner::prepare(store, &spec, crate::rights::Asked::Judged, |work| copy_tree(&result.work(), work))?;
                let before = scan(&again.work());
                runner::launch(store, &again, &[])?;
                let state = runner::wait(&again);
                (again, before, state, format!("re-run because {why}"))
            }
        };
        // a trace is large and has done its work
        let _ = fs::remove_file(copies[index].0.trace_path());

        let wrote = changes(&before, &scan(&job.work()));
        apply(&wrote, &job.work(), &result.work())?;
        for (path, change) in wrote {
            let known = written.entry(path).or_insert(change);
            if change != Change::Modified {
                *known = change;
            }
        }
        serial_ms += state.duration_ms();
        if state.status != Status::Passed {
            failed += 1;
        }
        let line = format!(
            "step {}: {how}  [{}, job {}]  {}",
            index + 1,
            state.describe(),
            job.code,
            steps[index]
        );
        crate::say(&line);
        report += &line;
        report.push('\n');
    }

    let wall_ms = began.elapsed().as_millis() as u64;
    let summary = format!(
        "\n{} steps: {once} once, {} re-run, {failed} failed\n\
         wall time    {}\n\
         serial       {}  (estimated: the steps' times added up)\n\
         speed-up     {:.1}x\n\
         result: job {}",
        steps.len(),
        steps.len() - once,
        seconds(wall_ms),
        seconds(serial_ms),
        serial_ms as f64 / wall_ms.max(1) as f64,
        result.code
    );
    crate::say(&summary);
    result_state.status = if failed == 0 { Status::Passed } else { Status::Failed };
    result_state.ended_ms = now_ms();
    let _ = fs::write(result.log_path(), report + &summary + "\n");
    result.write_state(&result_state).map_err(|e| e.to_string())?;
    Ok(failed == 0)
}

#[cfg(test)]
#[path = "speculate_test.rs"]
mod tests;
