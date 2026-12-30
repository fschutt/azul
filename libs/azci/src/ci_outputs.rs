//! The logs and the artifacts of a workflow run: kept in the folder of the run, sent to a folder or a drive (`--logs-to`,
//! `--artifacts-to`), listed and fetched again (`azci artifacts`).
//!
//! ```text
//! <store>/ci/<RUN>/logs/<job>.log          the log of each job, taken when the job ends
//!                  art/<job>/<artifact>/   what the job uploaded
//!                  outputs.json            the list: every log and every file with its size and sha384
//! PLACE/<RUN>/<job>.log                    --logs-to PLACE
//!       <RUN>/<job>/<artifact>/...         --artifacts-to PLACE (an artifact of many files is one <artifact>.tar)
//!       <RUN>/outputs.json                 the same list, so that another machine can fetch and check the files
//!       <RUN>/outputs.sig                  the signature of the machine that ran the jobs over the list (`ci_vouch.rs`)
//! ```
//!
//! The secrets of the run are blanked in a log once more before it leaves. On a drive the files are sealed to the key that `azdrive` was
//! logged in with; without such a key nothing is sent. A file that did not arrive is said, and the run does not end with exit 0.

use std::{
    fs,
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{
    args::Cursor,
    artifact_files::Handed,
    ci_ask::{self, FileRow},
    ci_run::{slug, Done, Entry, Final},
    ci_vouch::{self, Signature, Voucher},
    clock::now_ms,
    disk_names::{self, DiskNames},
    file_worker::Worker,
    fsio::io_error,
    job::{Code, Job, Store},
    kept_places::{self, Kept},
    location::Folder,
    replicate::sha384_of,
    step_place::{self, Whose},
    textfmt::size,
};

/// The name of the list.
pub(crate) const LIST: &str = "outputs.json";
/// An artifact with more files than this goes as one tar file.
const MOST_SINGLE: usize = 100;
/// The most bytes of a list that are read.
const MOST_LIST_BYTES: u64 = 64 << 20;
/// A line of a log is masked in pieces of this size.
const LINE_PIECE: u64 = 1 << 20;

pub const USAGE: &str = "usage: azci artifacts [RUN] [--to PLACE] [--from PLACE] [--job ID] [--name ARTIFACT] [--unsigned] [--logs] [--list] [--json]";

/// A folder that a person names: `drive:FOLDER` or a folder of this machine.
pub fn place_of(text: &str) -> Result<Folder, String> {
    if let Some(folder) = text.strip_prefix("drive:") {
        if folder.trim_matches('/').is_empty() || folder.split('/').any(|part| part == "..") {
            return Err(format!("{text:?}: name a folder of the drive, like drive:ci/logs"));
        }
        return Ok(Folder::of_drive(folder));
    }
    if text.is_empty() || text.contains("://") {
        return Err(format!("{text:?} is no place for files: a folder, or drive:FOLDER"));
    }
    std::path::absolute(text).map(Folder::Disk).map_err(|e| format!("{text}: {e}"))
}

// ---------------------------------------------------------------------------------------------------------------
// what is kept in the folder of the run

/// Where the log of a job of the run is kept.
pub fn log_file(dir: &Path, id: &str) -> PathBuf {
    dir.join("logs").join(format!("{}.log", slug(id)))
}

/// Takes the log of a job that just ended into the folder of the run: the log of a passed job leaves its own folder after ten minutes,
/// and a run may go on for longer. `notes` is what azci said about the job, in front of what its steps printed.
/// `whole` is false when the log of the steps is known to be missing. A log that is not whole is not kept: the list then says so.
pub fn keep_log(dir: &Path, id: &str, notes: Option<&Path>, job: Option<&Job>, whole: bool) {
    let to = log_file(dir, id);
    let kept = (|| -> std::io::Result<()> {
        if !whole {
            return Err(std::io::Error::other("the job of its steps is not known"));
        }
        if let Some(folder) = to.parent() {
            crate::private::make_folder(folder)?;
        }
        let mut out = crate::private::create(&to)?;
        for part in notes.into_iter().map(Path::to_path_buf).chain(job.map(Job::log_path)) {
            std::io::copy(&mut fs::File::open(&part)?, &mut out)?;
        }
        Ok(())
    })();
    if let Err(e) = kept {
        // half a log is worse than none: the list then says that the job has no log
        let _ = fs::remove_file(&to);
        eprintln!("AzCI: the log of {id} was not kept: {}", io_error(&to, &e));
    }
}

/// What is said of a log that the list has no file for.
fn no_log(job: &Value) -> String {
    match job["log_of"].as_str() {
        Some(run) => format!("run {run} made it and does not have it any more; --no-cache runs the job again"),
        None => "it was not kept".to_string(),
    }
}

/// Copies a log with the texts `hidden` blanked.
fn masked_copy(from: &Path, to: &Path, hidden: &[String]) -> std::io::Result<()> {
    let mut reader = BufReader::new(fs::File::open(from)?);
    let mut out = BufWriter::new(crate::private::create(to)?);
    // the end of a piece waits for the next one, so that a secret across the cut is seen whole
    let held = hidden.iter().map(String::len).max().unwrap_or(1).saturating_sub(1);
    let mut line = Vec::new();
    loop {
        let got = reader.by_ref().take(LINE_PIECE).read_until(b'\n', &mut line)?;
        let upto = if got == 0 || line.ends_with(b"\n") { line.len() } else { line.len().saturating_sub(held) };
        let (masked, done) = crate::secrets::mask_front(&line, hidden, upto);
        out.write_all(&masked)?;
        line.drain(..done);
        if got == 0 {
            break;
        }
    }
    out.flush()
}

fn row_json(row: &FileRow) -> Value {
    json!({"p": row.path, "s": row.bytes, "h": row.digest})
}

fn row_of(value: &Value) -> Result<FileRow, String> {
    let path = value["p"].as_str().filter(|p| ci_ask::is_plain(p)).ok_or("a file of the list has no path")?;
    let digest = value["h"].as_str().ok_or("a file of the list has no digest")?;
    Ok(FileRow { path: path.to_string(), bytes: value["s"].as_u64().ok_or("a file of the list has no size")?, digest: digest.to_string() })
}

/// Takes the log of an unchanged job from the run that it passed in, unless it is here or gone there.
pub fn take_old_log(dir: &Path, older: &str, id: &str) -> Result<(), String> {
    let (kept, log) = (log_file(&dir.with_file_name(older), id), log_file(dir, id));
    if log.is_file() || !kept.is_file() {
        return Ok(());
    }
    crate::private::make_folder(&dir.join("logs")).and_then(|()| masked_copy(&kept, &log, &[])).map_err(|e| io_error(&log, &e))
}

/// Writes the list of what the run made. The logs are masked in place first.
pub fn write_list(dir: &Path, run: Code, event: &str, entries: &[Entry], done: &[Done], hidden: &[String]) -> Result<Value, String> {
    let mut jobs = Vec::new();
    for (entry, done) in entries.iter().zip(done) {
        let log = log_file(dir, &entry.id);
        // an unchanged job did not run: its log is the one of the run that it passed in
        let older = match &done.end {
            Final::Unchanged(run) => Some(run.to_string()),
            Final::Passed
            | Final::Partly(_)
            | Final::Failed(_)
            | Final::TimedOut(_)
            | Final::Cancelled
            | Final::Lost(_)
            | Final::StoppedAnswering(_)
            | Final::Skipped(_)
            | Final::LeftOut(..)
            | Final::Blocked(_) => None,
        };
        if let Some(older) = &older {
            take_old_log(dir, older, &entry.id)?;
        }
        // one that failed can have ended before it had a job, and one that passed has one
        let ran = done.end.has_a_log() && (done.end.starts_the_next() || done.job.is_some());
        let log_row = if log.is_file() {
            if !hidden.is_empty() {
                let part = log.with_extension("masked");
                masked_copy(&log, &part, hidden).and_then(|()| fs::rename(&part, &log)).map_err(|e| io_error(&log, &e))?;
            }
            let bytes = fs::metadata(&log).map_err(|e| io_error(&log, &e))?.len();
            row_json(&FileRow { path: format!("{}.log", slug(&entry.id)), bytes, digest: sha384_of(&log)? })
        } else {
            Value::Null
        };
        let mut artifacts = Vec::new();
        if let Some(art) = &done.art {
            // the artifacts of an unchanged job lie in the folder of an older run: gone files are said, not left out
            let art = art.canonicalize().map_err(|e| format!("the artifacts of {} are gone: {e}", entry.id))?;
            for name in ci_ask::artifacts_in(&art) {
                let rows = ci_ask::rows_of(&art.join(&name), usize::MAX)?;
                artifacts.push(json!({"name": name, "files": rows.iter().map(row_json).collect::<Vec<_>>()}));
            }
        }
        jobs.push(json!({
            "id": entry.id, "folder": slug(&entry.id), "state": done.end.word(), "job": done.job.map(|c| c.to_string()), "node": done.node,
            "log": log_row, "log_of": older, "log_missing": (ran || older.is_some()) && !log.is_file(), "artifacts": artifacts,
        }));
    }
    let list = json!({"v": 1, "run": run.to_string(), "event": event, "made_ms": now_ms(), "jobs": jobs});
    crate::fsio::write_whole(&dir.join(LIST), format!("{list}\n"))?;
    Ok(list)
}

// ---------------------------------------------------------------------------------------------------------------
// sending

/// One file of the run on its way: where it is, what it is called in the place.
struct Parcel {
    from: PathBuf,
    name: String,
    bytes: u64,
}

/// Packs the folder of an artifact into one tar file: its files by path, no owner, no time.
fn pack(folder: &Path, rows: &[FileRow], to: &Path) -> Result<(), String> {
    let mut tar = tar::Builder::new(BufWriter::new(crate::private::create(to).map_err(|e| io_error(to, &e))?));
    for row in rows {
        let path = folder.join(&row.path);
        let mut file = fs::File::open(&path).map_err(|e| io_error(&path, &e))?;
        let mut header = tar::Header::new_gnu();
        header.set_size(row.bytes);
        header.set_mode(mode_of(&path));
        header.set_entry_type(tar::EntryType::Regular);
        tar.append_data(&mut header, &row.path, &mut (&mut file).take(row.bytes)).map_err(|e| io_error(&path, &e))?;
    }
    tar.into_inner().and_then(|mut out| out.flush()).map_err(|e| io_error(to, &e))
}

fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    if fs::metadata(path).is_ok_and(|m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0) {
        return 0o755;
    }
    let _ = path;
    0o644
}

/// Sends the logs of the run to `logs` and its artifacts to `files`, and the list to both. The answer has a line for each thing that did
/// not arrive.
pub fn send(store: &Store, dir: &Path, list: &mut Value, logs: Option<&Folder>, files: Option<&Folder>, voucher: &Voucher) -> Vec<String> {
    let run = list["run"].as_str().unwrap_or("").to_string();
    let scratch = dir.join("send");
    let mut missing = Vec::new();
    let mut lost = |what: &str, why: String| missing.push(format!("{what}: {why}"));
    if let Err(e) = crate::private::make_folder(&scratch) {
        return vec![io_error(&scratch, &e)];
    }
    let put = |place: &Folder, parcel: &Parcel| kept_places::put(store, place, &format!("{run}/{}", parcel.name), &parcel.from, parcel.bytes);
    let mut jobs = list["jobs"].as_array().cloned().unwrap_or_default();
    for job in &mut jobs {
        let folder = job["folder"].as_str().unwrap_or("").to_string();
        let id = job["id"].as_str().unwrap_or("").to_string();
        if let (Some(place), Ok(row)) = (logs, row_of(&job["log"])) {
            if let Err(why) = put(place, &Parcel { from: dir.join("logs").join(&row.path), name: row.path.clone(), bytes: row.bytes }) {
                lost(&format!("the log of {id}"), why);
            }
        }
        if logs.is_some() && job["log_missing"] == true {
            lost(&format!("the log of {id}"), no_log(job));
        }
        let Some(place) = files else { continue };
        for artifact in job["artifacts"].as_array_mut().into_iter().flatten() {
            let name = artifact["name"].as_str().unwrap_or("").to_string();
            let from = dir.join("art").join(&folder).join(&name);
            let rows: Vec<FileRow> = artifact["files"].as_array().into_iter().flatten().filter_map(|f| row_of(f).ok()).collect();
            if rows.len() > MOST_SINGLE {
                let tar = scratch.join("artifact.tar");
                let sent = pack(&from, &rows, &tar).and_then(|()| {
                    let bytes = fs::metadata(&tar).map_err(|e| io_error(&tar, &e))?.len();
                    let digest = sha384_of(&tar)?;
                    put(place, &Parcel { from: tar.clone(), name: format!("{folder}/{name}.tar"), bytes })?;
                    Ok(json!({"s": bytes, "h": digest}))
                });
                match sent {
                    Ok(packed) => artifact["tar"] = packed,
                    Err(why) => lost(&format!("the artifact {name} of {id}"), why),
                }
                continue;
            }
            for row in rows {
                if let Err(why) = put(place, &Parcel { from: from.join(&row.path), name: format!("{folder}/{name}/{}", row.path), bytes: row.bytes }) {
                    lost(&format!("{} of the artifact {name} of {id}", row.path), why);
                }
            }
        }
    }
    list["jobs"] = Value::Array(jobs);
    list["logs_at"] = json!(logs.map(Folder::name));
    list["files_at"] = json!(files.map(Folder::name));
    // the list goes last: a place that has it has the files too, or the list says which are missing
    list["missing"] = json!(missing);
    let text = format!("{list}\n");
    let kept = dir.join(LIST);
    let written = crate::fsio::write_whole(&kept, &text);
    let mut missing: Vec<String> = written.err().into_iter().chain(missing).collect();
    let mut places: Vec<&Folder> = logs.into_iter().chain(files).collect();
    places.dedup_by(|a, b| a == b);
    let signature = scratch.join(ci_vouch::NAME);
    let signed = voucher.sign(&text).and_then(|made| match made {
        #[cfg(feature = "mesh")]
        Signature::Made(text) => crate::fsio::write_whole(&signature, &text).map(|()| Some(text.len() as u64)),
        Signature::NoNetwork => Ok(None),
    });
    let signed = signed.unwrap_or_else(|why| {
        missing.push(format!("the signature of the list of the files: {why}"));
        None
    });
    for place in places {
        if let Some(bytes) = signed {
            if let Err(why) = put(place, &Parcel { from: signature.clone(), name: ci_vouch::NAME.to_string(), bytes }) {
                missing.push(format!("the signature of the list of the files in {}: {why}", place.name()));
            }
        }
        if let Err(why) = put(place, &Parcel { from: kept.clone(), name: LIST.to_string(), bytes: text.len() as u64 }) {
            missing.push(format!("the list of the files in {}: {why}", place.name()));
        }
    }
    let _ = fs::remove_dir_all(&scratch);
    missing
}

// ---------------------------------------------------------------------------------------------------------------
// azci artifacts

#[derive(Debug, Default)]
struct Arguments {
    run: Option<Code>,
    to: Option<String>,
    from: Option<String>,
    job: Option<String>,
    name: Option<String>,
    /// The files are taken although no machine of the network vouches for them.
    unsigned: bool,
    logs: bool,
    list: bool,
    json: bool,
}

fn parse(args: &[String]) -> Result<Arguments, String> {
    let mut out = Arguments::default();
    let mut it = Cursor::new(args);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--to" => out.to = Some(it.value("--to")?),
            "--from" => out.from = Some(it.value("--from")?),
            "--job" => out.job = Some(it.value("--job")?),
            "--name" => out.name = Some(it.value("--name")?),
            "--unsigned" => out.unsigned = true,
            "--logs" => out.logs = true,
            "--list" => out.list = true,
            "--json" => out.json = true,
            other if other.starts_with('-') => return Err(format!("unknown option {other}\n{USAGE}")),
            code if out.run.is_none() => out.run = Some(Code::read(code)?),
            _ => return Err(USAGE.to_string()),
        }
    }
    if out.run.is_none() && (out.to.is_some() || out.from.is_some() || out.job.is_some() || out.name.is_some() || out.logs) {
        return Err(format!("name the run\n{USAGE}"));
    }
    if out.unsigned && out.from.is_none() {
        return Err(format!("--unsigned goes with --from\n{USAGE}"));
    }
    if out.list && out.to.is_some() {
        return Err("--list shows the files and --to fetches them: use one of them".to_string());
    }
    Ok(out)
}

fn read_list(file: &Path, run: Code) -> Result<Value, String> {
    list_of(&crate::fsio::read_text_capped(file, MOST_LIST_BYTES)?, run)
}

fn list_of(text: &str, run: Code) -> Result<Value, String> {
    let list: Value = serde_json::from_str(text).map_err(|e| format!("the list of the files is no JSON: {e}"))?;
    if list["v"] != 1 || list["run"].as_str().and_then(Code::parse) != Some(run) {
        return Err(format!("the list of the files is not the one of run {run}"));
    }
    Ok(list)
}

/// The list of a run in a place that others can write to. The signature is over the very bytes that are read here.
fn list_in(place: &Folder, run: Code, scratch: &Path, voucher: &Voucher, unsigned: bool) -> Result<Value, String> {
    let get = |name: &str| place.get_sealed(&format!("{run}/{name}"), scratch);
    let file = get(LIST)?.ok_or_else(|| format!("{} has no run {run}", place.name()))?;
    let text = crate::fsio::read_text_capped(&file, MOST_LIST_BYTES)?;
    let signature = get(ci_vouch::NAME)?.map(|file| crate::fsio::read_text_capped(&file, ci_vouch::MOST_BYTES)).transpose()?;
    match voucher.check(&text, signature.as_deref()) {
        Ok(machine) => eprintln!("AzCI: run {run} was signed by {}", crate::terminal::plain(&machine)),
        Err(why) if unsigned && why.is_for_a_person() => {}
        Err(why) if why.is_for_a_person() => return Err(format!("run {run} in {}: {why}. --unsigned takes the files all the same", place.name())),
        Err(why) => return Err(format!("run {run} in {}: {why}", place.name())),
    }
    list_of(&text, run)
}

/// Where the files of a run come from.
enum Source {
    /// The folder of the run on this machine.
    Here(PathBuf),
    /// The places the run sent them to: the logs and the artifacts.
    Places { logs: Option<Folder>, files: Option<Folder>, scratch: PathBuf, run: String, worker: Worker },
}

/// The place that the files of a run go to.
struct Target {
    to: Folder,
    /// On a disk: the names of everything that was brought there. The disk can take two artifacts for one, `Logs` and `logs` on a Mac, and the files of the
    /// second one would write over those of the first.
    names: Option<DiskNames>,
    worker: Worker,
}

impl Target {
    fn new(to: Folder, worker: Worker) -> Target {
        let names = match &to {
            Folder::Disk(root) => Some(DiskNames::of(root)),
            Folder::Drive { .. } => None,
        };
        Target { to, names, worker }
    }

    /// Copies files of the folder `from`, each when it is the file of its row and stands in the place of no other one.
    fn hand_over(&mut self, from: &Path, files: Vec<Handed>) -> Result<(), String> {
        for file in &files {
            if let Some(names) = &self.names {
                names.check(&file.to, disk_names::Kind::Single)?;
            }
        }
        // a drive takes one file after the other, and a file at the top of a folder of the person would need all of it open
        let is_disk = matches!(self.to, Folder::Disk(_));
        let (deep, single): (Vec<Handed>, Vec<Handed>) = files.into_iter().partition(|file| is_disk && file.to.contains('/'));
        for file in &single {
            self.hand_one(&from.join(&file.from), file)?;
        }
        let Folder::Disk(root) = &self.to else { return Ok(()) };
        if deep.is_empty() {
            return Ok(());
        }
        let (placed, done) = self.worker.hand_over(from, root, &deep);
        if let Some(names) = &mut self.names {
            for (_, name) in deep.iter().zip(&placed).filter(|(file, name)| file.to == **name) {
                names.placed(name)?;
            }
        }
        done
    }

    fn hand_one(&mut self, from: &Path, file: &Handed) -> Result<(), String> {
        let Handed { to: name, digest, .. } = file;
        if sha384_of(from)? != *digest {
            return Err(format!("{name}: the file is not the one the job made (its digest differs)"));
        }
        self.to.put_sealed(name, from, Whose::Person).map_err(|why| format!("{name}: {why}"))?;
        if let Folder::Disk(root) = &self.to {
            // read again: what a full or a broken disk kept is not taken for the file
            if sha384_of(&root.join(name))? != *digest {
                return Err(format!("{name}: the copy differs from the file"));
            }
        }
        self.names.as_mut().map_or(Ok(()), |names| names.placed(name))
    }
}

/// The folder of a file and its name there.
fn split(file: &Path) -> Result<(&Path, String), String> {
    let name = file.file_name().and_then(std::ffi::OsStr::to_str);
    file.parent().zip(name).map(|(folder, name)| (folder, name.to_string())).ok_or_else(|| format!("{} is no file", file.display()))
}

impl Source {
    /// Brings the log or the artifact to `to`; the names there start with the folder of the job.
    fn bring(&self, job: &Value, artifact: Option<&Value>, target: &mut Target) -> Result<usize, String> {
        let folder = job["folder"].as_str().filter(|f| ci_ask::is_folder_name(f)).ok_or("a job of the list has no folder")?;
        let Some(artifact) = artifact else {
            let row = row_of(&job["log"])?;
            let from = match self {
                Source::Here(dir) => dir.join("logs").join(&row.path),
                Source::Places { logs, .. } => self.fetch(logs.as_ref(), &row.path)?,
            };
            let (folder, file) = split(&from)?;
            target.hand_over(folder, vec![Handed { from: file, to: row.path, digest: row.digest }])?;
            return Ok(1);
        };
        let name = artifact["name"].as_str().filter(|n| ci_ask::is_folder_name(n)).ok_or("an artifact of the list has no name")?;
        let rows = artifact["files"].as_array().ok_or("an artifact of the list has no files")?.iter().map(row_of).collect::<Result<Vec<_>, _>>()?;
        let unpacked = match self {
            Source::Places { files, scratch, worker, .. } if artifact["tar"].is_object() => {
                let tar = self.fetch(files.as_ref(), &format!("{folder}/{name}.tar"))?;
                if Some(sha384_of(&tar)?.as_str()) != artifact["tar"]["h"].as_str() {
                    return Err(format!("{name}.tar: the file is not the one the run sent (its digest differs)"));
                }
                let into = scratch.join("unpacked");
                let _ = fs::remove_dir_all(&into);
                fs::create_dir_all(&into).map_err(|e| io_error(&into, &e))?;
                let file = fs::File::open(&tar).map_err(|e| io_error(&tar, &e))?;
                worker.unpack(file, &into, 0o077, crate::safe_tar::Limits::default(), crate::safe_tar::Rule::Files).map_err(|why| format!("{name}.tar: {why}"))?;
                Some(into)
            }
            _ => None,
        };
        let (of_git, rows): (Vec<FileRow>, Vec<FileRow>) = rows.into_iter().partition(|row| matches!(target.to, Folder::Disk(_)) && step_place::names_git(&row.path));
        if !of_git.is_empty() {
            eprintln!("AzCI: {folder}/{name}: {}", step_place::git_left_out(of_git.len()));
        }
        let handed = |row: &FileRow, from: String| Handed { from, to: format!("{folder}/{name}/{}", row.path), digest: row.digest.clone() };
        // the files that lie in one folder go together
        let whole = match (self, &unpacked) {
            (_, Some(unpacked)) => Some(unpacked.clone()),
            (Source::Here(dir), None) => Some(dir.join("art").join(folder).join(name)),
            (Source::Places { .. }, None) => None,
        };
        match (whole, self) {
            _ if rows.is_empty() => {}
            (Some(from), _) => target.hand_over(&from, rows.iter().map(|row| handed(row, row.path.clone())).collect())?,
            (None, Source::Places { files, .. }) => {
                for row in &rows {
                    let from = self.fetch(files.as_ref(), &format!("{folder}/{name}/{}", row.path))?;
                    let (at, file) = split(&from)?;
                    target.hand_over(at, vec![handed(row, file)])?;
                    if matches!(files, Some(Folder::Drive { .. })) {
                        // drop: the scratch folder of the command goes at its end
                        let _ = fs::remove_file(&from);
                    }
                }
            }
            (None, Source::Here(_)) => return Err("the files are not on this machine".to_string()),
        }
        if let (Folder::Disk(root), true) = (&target.to, rows.is_empty()) {
            fs::create_dir_all(root).map_err(|e| io_error(root, &e))?;
            step_place::make_below(root, &format!("{folder}/{name}"), Whose::Person)?;
        }
        Ok(rows.len())
    }

    fn fetch(&self, place: Option<&Folder>, name: &str) -> Result<PathBuf, String> {
        let Source::Places { scratch, run, .. } = self else { return Err("the files are not on this machine".to_string()) };
        let place = place.ok_or_else(|| format!("{name}: the run sent it nowhere, and it is not on this machine any more"))?;
        place.get_sealed(&format!("{run}/{name}"), scratch)?.ok_or_else(|| format!("{name}: {} does not have it any more", place.name()))
    }
}

/// `azci artifacts`: the runs that have files, the files of one run, or a copy of them in a place.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    command_by(store, args, &Voucher::Here)
}

fn command_by(store: &Store, args: &[String], voucher: &Voucher) -> Result<u8, String> {
    let asked = parse(args)?;
    let Some(run) = asked.run else {
        list_runs(store, asked.json);
        return Ok(0);
    };
    let dir = store.root.join("ci").join(run.to_string());
    let scratch = store.root.join("fetch").join(std::process::id().to_string());
    let result = with_run(store, &asked, run, &dir, &scratch, voucher);
    let _ = fs::remove_dir_all(&scratch);
    result
}

fn with_run(store: &Store, asked: &Arguments, run: Code, dir: &Path, scratch: &Path, voucher: &Voucher) -> Result<u8, String> {
    let list = match &asked.from {
        Some(from) => list_in(&place_of(from)?, run, scratch, voucher, asked.unsigned)?,
        None if dir.join(LIST).is_file() => read_list(&dir.join(LIST), run)?,
        None if dir.is_dir() => return Err(format!("run {run} has no list of files yet: it is written when the run ends")),
        None => return Err(format!("there is no run {run} on this machine: --from PLACE names the folder or the drive it was sent to")),
    };
    let jobs: Vec<&Value> = list["jobs"].as_array().into_iter().flatten().filter(|job| asked.job.as_deref().is_none_or(|id| job["id"] == id)).collect();
    if let (Some(id), true) = (&asked.job, jobs.is_empty()) {
        return Err(format!("run {run} has no job {id}"));
    }
    if asked.list {
        if asked.json {
            crate::say(&list.to_string());
        } else {
            crate::say(&text_of(run, &jobs));
        }
        return Ok(0);
    }
    let place = |key: &str| list[key].as_str().map(place_of).transpose();
    let to_name = asked.to.clone().unwrap_or_else(|| run.to_string());
    let to = place_of(&to_name)?;
    if let Folder::Disk(folder) = &to {
        step_place::named_here(folder).map_err(|why| format!("--to {why}"))?;
    }
    let worker = Worker::of(store)?;
    // the files of this machine first; what is gone from here comes from the place the run sent it to
    let away = Source::Places {
        logs: if asked.from.is_some() { asked.from.as_deref().map(place_of).transpose()? } else { place("logs_at")? },
        files: if asked.from.is_some() { asked.from.as_deref().map(place_of).transpose()? } else { place("files_at")? },
        scratch: scratch.to_path_buf(),
        run: run.to_string(),
        worker,
    };
    let here = asked.from.is_none().then(|| Source::Here(dir.to_path_buf()));
    let mut target = Target::new(to, worker);
    let (mut count, mut missing) = (0, Vec::new());
    for job in jobs {
        if asked.logs && job["log_missing"] == true {
            missing.push(format!("the log of {}: {}", job["id"].as_str().unwrap_or(""), no_log(job)));
        }
        let artifacts = job["artifacts"].as_array().into_iter().flatten().filter(|a| asked.name.as_deref().is_none_or(|name| a["name"] == name)).map(Some);
        let log = (asked.logs && job["log"].is_object()).then_some(None);
        for item in artifacts.filter(|_| !asked.logs || asked.name.is_some()).chain(log) {
            let first = here.as_ref().map(|here| here.bring(job, item, &mut target));
            let brought = match first {
                Some(Ok(files)) => Ok(files),
                Some(Err(why)) => away.bring(job, item, &mut target).map_err(|other| if other.contains("sent it nowhere") { why } else { other }),
                None => away.bring(job, item, &mut target),
            };
            match brought {
                Ok(files) => count += files,
                Err(why) => missing.push(format!("{}: {why}", job["id"].as_str().unwrap_or(""))),
            }
        }
    }
    if let (Some(name), 0, true) = (&asked.name, count, missing.is_empty()) {
        return Err(format!("run {run} has no artifact {name}"));
    }
    if asked.json {
        crate::say_json(&json!({"v": 1, "ok": missing.is_empty(), "run": run.to_string(), "files": count, "to": target.to.name(), "missing": missing}));
    } else {
        crate::say(&format!("{count} files of run {run} are in {}", target.to.name()));
        missing.iter().for_each(|line| eprintln!("AzCI: {}", crate::terminal::plain(line)));
    }
    Ok(u8::from(!missing.is_empty()))
}

/// The bytes of a list of files.
fn sum(files: &Value) -> u64 {
    files.as_array().into_iter().flatten().filter_map(|f| f["s"].as_u64()).sum()
}

fn text_of(run: Code, jobs: &[&Value]) -> String {
    let mut lines = vec![format!("run {run}")];
    for job in jobs {
        let id = job["id"].as_str().unwrap_or("");
        if let Some(bytes) = job["log"]["s"].as_u64() {
            lines.push(format!("  {id}  log  {}", size(bytes)));
        }
        for artifact in job["artifacts"].as_array().into_iter().flatten() {
            lines.push(format!("  {id}  {}  {} files, {}", artifact["name"].as_str().unwrap_or(""), artifact["files"].as_array().map_or(0, Vec::len), size(sum(&artifact["files"]))));
            for file in artifact["files"].as_array().into_iter().flatten() {
                let digest: String = file["h"].as_str().unwrap_or("").chars().take(19).collect();
                lines.push(format!("    {:>10}  {digest}  {}", file["s"], file["p"].as_str().unwrap_or("")));
            }
        }
    }
    lines.join("\n")
}

/// The runs of this machine that have a list, the newest first.
fn list_runs(store: &Store, as_json: bool) {
    let mut runs: Vec<Value> = fs::read_dir(store.root.join("ci"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let run = Code::parse(e.file_name().to_str()?)?;
            read_list(&e.path().join(LIST), run).ok()
        })
        .collect();
    runs.sort_by_key(|list| std::cmp::Reverse(list["made_ms"].as_u64()));
    for list in runs.iter().take(50) {
        let artifacts: Vec<&Value> = list["jobs"].as_array().into_iter().flatten().flat_map(|job| job["artifacts"].as_array().into_iter().flatten()).collect();
        let bytes: u64 = artifacts.iter().map(|a| sum(&a["files"])).sum();
        if as_json {
            crate::say(&json!({"run": list["run"], "event": list["event"], "made_ms": list["made_ms"], "artifacts": artifacts.len(), "bytes": bytes, "logs_at": list["logs_at"], "files_at": list["files_at"]}).to_string());
        } else {
            let at = crate::clock::iso_time(list["made_ms"].as_u64().unwrap_or(0));
            crate::say(&format!("{}  {at}  {}  {} artifacts, {}", list["run"].as_str().unwrap_or(""), list["event"].as_str().unwrap_or(""), artifacts.len(), size(bytes)));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// how long the files of a run stay on this machine

/// The folders of a run that hold files: the logs, the artifacts, and the checkouts that a killed run left.
static PARTS: [&str; 5] = ["art", "logs", "src", "tree", "send"];

/// Removes the logs and the artifacts of runs that ended: those older than `days`, and the oldest ones while all runs together hold more
/// than `most` bytes. The newest run keeps its files, and every run keeps its summary and its list. The answer is what went.
pub fn sweep(store: &Store, days: u64, most: u64, at: u64) -> Kept {
    let mut runs: Vec<(u64, PathBuf, u64)> = fs::read_dir(store.root.join("ci"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().and_then(Code::parse).is_some())
        .filter_map(|e| {
            let dir = e.path();
            if crate::ci_run::run_state(&dir) == crate::ci_run::RunState::Running {
                return None;
            }
            // a run that was killed or cancelled has no summary: the time of its folder stands in
            let ended = fs::metadata(dir.join("run.json")).or_else(|_| fs::metadata(&dir)).and_then(|m| m.modified()).ok()?;
            let ended = ended.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
            let held: u64 = PARTS.iter().flat_map(|part| folder_files(&dir.join(part))).sum();
            (held > 0).then_some((ended, dir, held))
        })
        .collect();
    runs.sort_by(|a, b| b.0.cmp(&a.0));
    // a run that goes on uses the artifacts of older runs whose jobs were unchanged
    let used = used_by_going(store);
    let mut held: u64 = runs.iter().map(|(_, _, bytes)| bytes).sum();
    let mut gone = Kept::default();
    for (ended, dir, bytes) in runs.iter().skip(1).rev() {
        let old = at.saturating_sub(*ended) > days.saturating_mul(86_400_000);
        if (!old && held <= most) || dir.canonicalize().is_ok_and(|dir| used.contains(&dir)) {
            continue;
        }
        let removed = PARTS.iter().all(|part| {
            // moved aside first: a job that was unchanged takes the artifacts of this run, and half of them would look like all
            let aside = dir.join(format!("{part}.gone"));
            let _ = fs::rename(dir.join(part), &aside);
            match fs::remove_dir_all(&aside) {
                Ok(()) => true,
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            }
        });
        if removed {
            held = held.saturating_sub(*bytes);
            gone.count += 1;
            gone.bytes += bytes;
        }
    }
    gone
}

/// The folders of the runs whose artifacts a run that goes on takes for its unchanged jobs.
fn used_by_going(store: &Store) -> std::collections::BTreeSet<PathBuf> {
    fs::read_dir(store.root.join("ci"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().and_then(Code::parse).is_some() && crate::ci_run::run_state(&e.path()) == crate::ci_run::RunState::Running)
        .flat_map(|e| fs::read_dir(e.path().join("art")).into_iter().flatten().flatten())
        // <run>/art/<job>
        .filter_map(|job| fs::read_link(job.path()).ok()?.canonicalize().ok()?.parent()?.parent().map(Path::to_path_buf))
        .collect()
}

/// The sizes of the files below a folder. A link is not followed: the artifacts of an unchanged job belong to the run that made them.
fn folder_files(root: &Path) -> Vec<u64> {
    let mut out = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                folders.push(entry.path());
            } else if meta.is_file() {
                out.push(meta.len());
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "ci_outputs_test.rs"]
mod tests;
