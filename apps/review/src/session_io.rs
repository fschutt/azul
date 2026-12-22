//! The session archives in the data tree: which archive a file has, in which order they are read and written, and the one way another
//! file is opened. Every read and write runs on a Thread, one at a time ([`Shelf`]):
//! - a file that is left has its archive built at once; it waits its turn when a write is under way;
//! - an archive is read after the writes that wait (it may be one of them), and nothing is written for the open file before its archive
//!   was read: a stroke that is quicker than the disk would replace everything marked before;
//! - an archive that does not read is kept beside the new one (`<name>.damaged`).
//!
//! The name is `<file>.azreview.zip`, as it always was. When that archive belongs to another file (`a/b.rs` and `a_b.rs`) or to a file of
//! the same name in another folder, the file has one with a hash in its name.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

use azul::prelude::*;
use azul_appkit::{
    data::app_key,
    files::{run_job, FileJob, FileOutcome},
    l10n::{t_args, Arg},
    ui as kit,
};
use azul_storage::LocalDrive;

use crate::{
    patch_store, progress_store,
    session::{self, Loaded},
    AppState, ABOUT,
};

/// The write-back tags of the session's writes and reads.
const TAG_SAVE: u64 = 1;
const TAG_LOAD: u64 = 2;

/// One archive on its way to the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub key: String,
    pub bytes: Vec<u8>,
}

/// What is to be done after a write.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// The next archive that waits.
    Write(Write),
    /// The archive of the open file is read now.
    Read,
    /// The open file changed while the disk was busy.
    SaveOpen,
}

/// The reads and writes of the archives: what is under way and what waits. Pure.
#[derive(Debug, Default)]
pub struct Shelf {
    /// Where the open file's archive is (none: it was not read yet).
    open_key: Option<String>,
    writing: Option<Write>,
    waiting: VecDeque<Write>,
    /// Archives that could not be written; they are tried again after the next write that works.
    stuck: Vec<Write>,
    /// The open file changed and is to be written once the disk is free and its archive was read.
    again: bool,
    /// The open file whose archive is being read.
    reading: Option<String>,
    /// The open file's archive is read once the writes are done.
    read_due: bool,
}

impl Shelf {
    /// The open file's archive has not been read yet: what is on the pages is not all there is.
    #[must_use]
    pub fn unread(&self) -> bool {
        self.reading.is_some() || self.read_due
    }

    /// Another file is open: whether its archive is read now (else after the writes that are under way).
    pub fn opened(&mut self, file: &str) -> bool {
        self.again = false;
        self.open_key = None;
        self.reading = None;
        self.read_due = self.writing.is_some() || !self.waiting.is_empty();
        if !self.read_due {
            self.reading = Some(file.to_string());
        }
        !self.read_due
    }

    /// No file is open.
    pub fn closed(&mut self) {
        self.again = false;
        self.open_key = None;
        self.reading = None;
        self.read_due = false;
    }

    /// The read that was due begins.
    fn start_read(&mut self, file: &str) {
        self.read_due = false;
        self.reading = Some(file.to_string());
    }

    /// The archive of `file` was looked for; it is (or will be) at `key`. `false`: another file is open by now.
    pub fn was_read(&mut self, file: &str, key: &str) -> bool {
        if self.reading.as_deref() != Some(file) {
            return false;
        }
        self.reading = None;
        self.open_key = Some(key.to_string());
        true
    }

    /// The archive of the open file was read at once, because the file is being left.
    fn read_at_once(&mut self, key: &str) {
        self.reading = None;
        self.read_due = false;
        self.open_key = Some(key.to_string());
    }

    /// Whether the open file may be written now; otherwise it is written later ([`Next::SaveOpen`]).
    pub fn may_save(&mut self) -> bool {
        self.again = self.unread() || self.writing.is_some();
        !self.again
    }

    /// Whether the open file is still to be written.
    #[must_use]
    pub fn wants_save(&self) -> bool {
        self.again
    }

    /// Takes an archive to write: it is returned when it is written now, and waits otherwise (one of the same key replaces it).
    pub fn put(&mut self, write: Write) -> Option<Write> {
        if self.writing.is_none() {
            self.writing = Some(write.clone());
            return Some(write);
        }
        self.waiting.retain(|w| w.key != write.key);
        self.waiting.push_back(write);
        None
    }

    /// The newest bytes for `key` that are not on the disk yet.
    #[must_use]
    pub fn newest(&self, key: &str) -> Option<&[u8]> {
        self.waiting.iter().rev().chain(self.writing.iter()).chain(self.stuck.iter()).find(|w| w.key == key).map(|w| w.bytes.as_slice())
    }

    /// The write under way is over: what comes next.
    pub fn wrote(&mut self, worked: bool) -> Next {
        let done = self.writing.take();
        if worked {
            for write in std::mem::take(&mut self.stuck) {
                if !self.waiting.iter().any(|w| w.key == write.key) && done.as_ref().is_none_or(|d| d.key != write.key) {
                    self.waiting.push_back(write);
                }
            }
        } else if let Some(write) = done {
            // a newer one of the same file that waits is tried anyway; the open file is written with its next change
            if self.open_key.as_deref() != Some(write.key.as_str()) && !self.waiting.iter().any(|w| w.key == write.key) {
                self.stuck.retain(|w| w.key != write.key);
                self.stuck.push(write);
            }
        }
        if let Some(next) = self.waiting.pop_front() {
            self.writing = Some(next.clone());
            return Next::Write(next);
        }
        if self.read_due {
            return Next::Read;
        }
        if self.again && self.reading.is_none() {
            return Next::SaveOpen;
        }
        Next::Nothing
    }

    /// Everything that is not on the disk, oldest first: what a window that closes writes itself.
    fn take_all(&mut self) -> Vec<Write> {
        let mut all = std::mem::take(&mut self.stuck);
        all.extend(self.writing.iter().cloned());
        all.extend(self.waiting.drain(..));
        all
    }
}

// ==== Which archive a file has ====

/// The two keys the archive of `file` of the folder `root` can have: the plain name, and the one with a hash of folder and file.
#[must_use]
pub fn keys_of(root: &Path, file: &str) -> (String, String) {
    let plain = session::archive_name(Some(file));
    let folder = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let hash = progress_store::root_hash(&format!("{}\n{file}", folder.display()));
    let own = format!("{}-{hash}.azreview.zip", plain.trim_end_matches(".azreview.zip"));
    (app_key(ABOUT.app_folder, &plain), app_key(ABOUT.app_folder, &own))
}

/// Whether an archive written for the folder `theirs` is this folder's: the same folder (by any way to it), a folder that is no longer
/// there (it was moved: this may be it), or an archive that does not say: one from before the folder was written into it, and one of
/// `azreview .`, whose `.` was the folder the program was started in.
#[must_use]
pub fn same_folder(theirs: &str, ours: &Path) -> bool {
    if Path::new(theirs).is_relative() || Path::new(theirs) == ours {
        return true;
    }
    match std::fs::canonicalize(theirs) {
        Ok(there) => std::fs::canonicalize(ours).is_ok_and(|here| here == there),
        Err(_) => true,
    }
}

/// What the archives of a file held.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// Where the file's archive is from now on.
    pub key: String,
    pub loaded: Option<Loaded>,
    /// The archive that does not read: why, and its bytes.
    pub damaged: Option<(String, Vec<u8>)>,
}

/// What the disk said of an archive: its bytes, that there is none, or why it does not give the one that is there.
pub type Read = Result<Option<Vec<u8>>, String>;

/// [`pick`] where the disk may refuse an archive that is there: what cannot be read is not written over. The file goes on under its own
/// key, and when that one is refused under a second one.
#[must_use]
pub fn pick_read(root: &Path, file: &str, plain: Read, own: Read) -> Found {
    match (plain, own) {
        (Ok(plain), Ok(own)) => pick(root, file, plain, own),
        (Err(_), Ok(Some(own))) => pick(root, file, None, Some(own)),
        (Err(_), Ok(None)) => Found { key: keys_of(root, file).1, loaded: None, damaged: None },
        (_, Err(_)) => {
            let own = keys_of(root, file).1;
            Found { key: format!("{}-2.azreview.zip", own.trim_end_matches(".azreview.zip")), loaded: None, damaged: None }
        }
    }
}

/// The archive of `file` of `root` out of what stands under its two keys (`plain`, `own`; [`keys_of`]).
#[must_use]
pub fn pick(root: &Path, file: &str, plain: Option<Vec<u8>>, own: Option<Vec<u8>>) -> Found {
    let (plain_key, own_key) = keys_of(root, file);
    if let Some(bytes) = own {
        return match session::load(&bytes) {
            Ok(loaded) => Found { key: own_key, loaded: Some(loaded), damaged: None },
            Err(why) => Found { key: own_key, loaded: None, damaged: Some((why, bytes)) },
        };
    }
    let Some(bytes) = plain else {
        return Found { key: plain_key, loaded: None, damaged: None };
    };
    match session::load(&bytes) {
        Ok(loaded) if loaded.file == file && same_folder(&loaded.root, root) => Found { key: plain_key, loaded: Some(loaded), damaged: None },
        // another file's, or the file of another folder: it is left alone
        Ok(_) => Found { key: own_key, loaded: None, damaged: None },
        Err(why) => Found { key: plain_key, loaded: None, damaged: Some((why, bytes)) },
    }
}

impl AppState {
    /// Whether anything was marked or recorded on the open file.
    #[must_use]
    pub fn has_marks(&self) -> bool {
        !(self.strokes.is_empty() && self.slashes.is_empty() && self.notes.is_empty() && self.clips.is_empty() && self.recording.is_none())
    }

    /// The archive of the open file as it is now, and where it goes.
    fn open_write(&self) -> Write {
        let (name, bytes) = session::archive(self);
        let key = self.shelf.open_key.clone().unwrap_or_else(|| app_key(ABOUT.app_folder, &name));
        Write { key, bytes }
    }

    /// The archive that does not read stays beside the new one, and the window says so.
    fn keep_damaged(&mut self, key: &str, why: String, bytes: Vec<u8>) -> Option<Write> {
        self.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
        self.shelf.put(Write { key: format!("{key}.damaged"), bytes })
    }

    /// The open file is left: its archive as it is now. What was marked before its archive had been read goes on top of what the archive
    /// holds, which is read at once. The writes that begin now (the others wait on the shelf).
    pub fn leave_open_file(&mut self) -> Vec<Write> {
        let mut now = Vec::new();
        let Some(file) = self.file().map(|f| f.display.clone()) else {
            return now;
        };
        if self.shelf.unread() {
            if !self.has_marks() {
                return now;
            }
            let (plain, own) = keys_of(&self.root, &file);
            let found = pick_read(&self.root, &file, self.archive_now(&plain), self.archive_now(&own));
            self.shelf.read_at_once(&found.key);
            if let Some((why, bytes)) = found.damaged {
                now.extend(self.keep_damaged(&found.key, why, bytes));
            }
            if let Some(loaded) = found.loaded {
                self.adopt(loaded);
            }
        }
        let write = self.open_write();
        now.extend(self.shelf.put(write));
        now
    }

    /// The bytes under `key` now: the ones that wait to be written, else the disk's (`Ok(None)`: there are none; `Err`: there are, and
    /// the disk does not give them).
    fn archive_now(&self, key: &str) -> Read {
        if let Some(bytes) = self.shelf.newest(key) {
            return Ok(Some(bytes.to_vec()));
        }
        match run_job(&LocalDrive::new(self.data_root.clone()), FileJob::Get { key: key.to_string() }) {
            FileOutcome::Got { result, .. } => result,
            _ => Ok(None),
        }
    }
}

// ==== In the window ====

fn spawn_writes(data: &RefAny, info: &mut CallbackInfo, root: &Path, writes: Vec<Write>) {
    for write in writes {
        let job = FileJob::Put { key: write.key, bytes: write.bytes };
        kit::spawn_file_jobs(info, root, vec![job], data.clone(), TAG_SAVE, on_saved);
    }
}

/// Writes the session of the open file as it is now, on a Thread; one asked for while the disk is busy, or before the file's archive was
/// read, is written after it.
pub(crate) fn save_session(data: &RefAny, info: &mut CallbackInfo) {
    // every change of a conversation comes here: one that was resolved is written as its patch file
    patch_store::record_due(data, info);
    let mut handle = data.clone();
    let (root, write) = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        if !s.shelf.may_save() {
            return;
        }
        let began = std::time::Instant::now();
        let write = s.open_write();
        if s.perf.is_on() {
            let us = u32::try_from(began.elapsed().as_micros()).unwrap_or(u32::MAX);
            s.perf.archived(us);
            println!("AZREVIEW_ARCHIVE strokes={} bytes={} us={us}", s.strokes.len(), write.bytes.len());
        }
        (s.data_root.clone(), s.shelf.put(write))
    };
    spawn_writes(data, info, &root, write.into_iter().collect());
}

/// The open file is left (another one opens, another folder): its archive is written as it is now.
pub(crate) fn leave_file(data: &RefAny, info: &mut CallbackInfo) {
    patch_store::record_due(data, info);
    let mut handle = data.clone();
    let (root, writes) = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        (s.data_root.clone(), s.leave_open_file())
    };
    spawn_writes(data, info, &root, writes);
}

/// The one way the window opens another file of the workspace: the file that is left is kept, `path` opens (its folders are listed when
/// they were not), and what was marked on it in an earlier run comes back. `false`: it is not there or not shown, and the open file stays.
pub(crate) fn go_to_file(data: &RefAny, info: &mut CallbackInfo, path: &str) -> bool {
    leave_file(data, info);
    progress_store::save(data, info);
    let mut handle = data.clone();
    let opened = handle.downcast_mut::<AppState>().is_some_and(|mut s| s.open_path_listed(path));
    if opened {
        println!("AZREVIEW_FILE {path}");
        load_session(data, info);
    }
    opened
}

extern "C" fn on_saved(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let mut told = false;
    let (root, next) = {
        let Some(mut s) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        for outcome in &reply.outcomes {
            match (outcome.error(), outcome) {
                (None, FileOutcome::Put { key, .. }) => {
                    println!("AZREVIEW_SAVED {key}");
                }
                (None, _) => {}
                (Some(why), _) => {
                    println!("AZREVIEW_SAVE_ERROR {why}");
                    s.problem = Some(t_args("azreview-save-failed", &[("why", Arg::from(why.to_string()))]));
                    told = true;
                }
            }
        }
        (s.data_root.clone(), s.shelf.wrote(!told))
    };
    match next {
        Next::Nothing => {}
        Next::Write(write) => spawn_writes(&app, &mut info, &root, vec![write]),
        Next::Read => read_open(&app, &mut info),
        Next::SaveOpen => save_session(&app, &mut info),
    }
    // A save that worked changes nothing on the screen: the window is rebuilt only to say one failed
    // (it was rebuilt after every stroke, in the middle of the next).
    if told {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The archive of the file that was just opened is read (a file that has none answers "no file": nothing to bring back), now or after
/// the writes that are under way.
pub(crate) fn load_session(data: &RefAny, info: &mut CallbackInfo) {
    let mut handle = data.clone();
    let now = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        match s.file().map(|f| f.display.clone()) {
            Some(file) => s.shelf.opened(&file),
            None => {
                s.shelf.closed();
                false
            }
        }
    };
    if now {
        read_open(data, info);
    }
}

/// Reads the archive of the open file on a Thread.
fn read_open(data: &RefAny, info: &mut CallbackInfo) {
    let mut handle = data.clone();
    let (root, plain, own) = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        let Some(file) = s.file().map(|f| f.display.clone()) else {
            s.shelf.closed();
            return;
        };
        s.shelf.start_read(&file);
        let (plain, own) = keys_of(&s.root, &file);
        (s.data_root.clone(), plain, own)
    };
    let jobs = vec![FileJob::Get { key: plain }, FileJob::Get { key: own }];
    kit::spawn_file_jobs(info, &root, jobs, data.clone(), TAG_LOAD, on_loaded);
}

extern "C" fn on_loaded(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let (root, writes, save, changed) = {
        let Some(mut guard) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let Some(file) = s.file().map(|f| f.display.clone()) else {
            return Update::DoNothing;
        };
        let (plain_key, own_key) = keys_of(&s.root, &file);
        let (mut plain, mut own, mut ours): (Read, Read, bool) = (Ok(None), Ok(None), false);
        let mut changed = false;
        for outcome in reply.outcomes {
            if let FileOutcome::Got { key, result } = outcome {
                ours |= key == plain_key;
                // an archive the disk would not take yet is newer than the one it has
                let read = s.shelf.newest(&key).map_or(result, |bytes| Ok(Some(bytes.to_vec())));
                if let Err(why) = &read {
                    println!("AZREVIEW_LOAD_ERROR {why}");
                    s.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
                    changed = true;
                }
                if key == own_key {
                    own = read;
                } else {
                    plain = read;
                }
            }
        }
        // a late answer for a file that was left
        if !ours {
            return Update::DoNothing;
        }
        let found = pick_read(&s.root, &file, plain, own);
        if !s.shelf.was_read(&file, &found.key) {
            return Update::DoNothing;
        }
        let mut writes = Vec::new();
        if let Some((why, bytes)) = found.damaged {
            println!("AZREVIEW_LOAD_ERROR {}: {why}", found.key);
            writes.extend(s.keep_damaged(&found.key, why, bytes));
            changed = true;
        }
        if let Some(loaded) = found.loaded {
            let (strokes, notes) = (loaded.strokes.len(), loaded.notes.len());
            if s.adopt(loaded) {
                println!("AZREVIEW_LOADED {strokes} {notes}");
                changed = true;
            }
        }
        (s.data_root.clone(), writes, s.shelf.wants_save(), changed)
    };
    spawn_writes(&app, &mut info, &root, writes);
    if save {
        save_session(&app, &mut info);
    }
    if changed {
        info.trigger_all_virtual_view_rerender();
        return Update::RefreshDom;
    }
    Update::DoNothing
}

/// The window closes: a voice clip that records is ended, and what is not on the disk yet is written here and now (a Thread would not
/// live to do it).
pub(crate) fn write_before_close(s: &mut AppState) {
    let mut unsaved = s.shelf.wants_save();
    if let Some(clip) = s.recording.take() {
        s.clips.push(clip);
        s.level_samples = 0;
        unsaved = true;
    }
    if unsaved || s.live.is_some() {
        if s.live.is_some() {
            let _ = s.stroke_end();
        }
        let _ = s.leave_open_file();
    }
    let root: PathBuf = s.data_root.clone();
    if root.as_os_str().is_empty() {
        return;
    }
    let drive = LocalDrive::new(root);
    for write in s.shelf.take_all() {
        if let Some(why) = run_job(&drive, FileJob::Put { key: write.key, bytes: write.bytes }).error() {
            eprintln!("[AzReview] not saved: {why}");
        }
    }
}

#[cfg(test)]
#[path = "session_io_test.rs"]
mod session_io_test;
