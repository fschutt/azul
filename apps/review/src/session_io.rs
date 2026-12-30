//! The session archives in the data tree: which archive a file has, in which order they are read and written, and the one way another
//! file is opened. Every read and write runs on a Thread, one at a time ([`Shelf`]):
//! - a file that is left has its archive built at once; it waits its turn when a write is under way;
//! - an archive is read after the writes that wait (it may be one of them), and nothing is written for the open file before its archive
//!   was read: a stroke that is quicker than the disk would replace everything marked before;
//! - an archive that does not read is kept beside the new one (`<name>.damaged`);
//! - an archive that another window wrote meanwhile is not written over: what is new in it comes into this window first
//!   (`session_merge`), and marks of a file that was left go under the second name;
//! - an archive the disk refuses is not written over: the file goes on under a second name, which is read back with it, and the two are
//!   one again as soon as the disk gives the first.
//!
//! The name is `<file>.azreview.zip`, as it always was. When that archive belongs to another file (`a/b.rs` and `a_b.rs`) or to a file of
//! the same name in another folder, the file has one with a hash in its name.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

use azul::prelude::*;
use azul_appkit::{
    data::app_key,
    files::{run_job, FileJob, FileOutcome},
    l10n::{t_args, Arg},
    safe_write::{Mark, Was},
    ui as kit,
};
use azul_storage::LocalDrive;

use crate::{
    clip_part,
    closing::Kept,
    patch_store, progress_store,
    session::{self, Loaded},
    session_merge::{between, same_slash, same_stroke},
    AppState, ABOUT,
};

/// The write-back tags of the session's writes and reads.
const TAG_SAVE: u64 = 1;
const TAG_LOAD: u64 = 2;
const TAG_GONE: u64 = 7;

/// One archive on its way to the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub key: String,
    pub bytes: Vec<u8>,
    pub over: Over,
    /// The files whose whole content is in this archive: they go when it is on the disk ([`AppState::taken_in`]).
    pub holds: Vec<String>,
}

/// What a write may replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Over {
    /// Whatever is there: the name is for this window alone.
    Anything,
    /// The archive this window knows, and no other.
    Known(OnDisk),
}

/// An archive as the disk gave or took it the last time (`None`: there was none).
pub type OnDisk = Option<Arc<Vec<u8>>>;

impl Write {
    fn job(&self) -> FileJob {
        let (key, bytes) = (self.key.clone(), self.bytes.clone());
        match &self.over {
            Over::Anything => FileJob::Put { key, bytes },
            Over::Known(known) => {
                let was = known.as_ref().map_or(Was::Absent, |known| Was::Known(Mark::of(known)));
                FileJob::PutIf { key, bytes, was }
            }
        }
    }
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
    /// That archive as this window read or wrote it last.
    on_disk: OnDisk,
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
    /// The last write of the open file did not work, and it was not written since.
    open_failed: bool,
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
        self.open_failed = false;
        self.open_key = None;
        self.on_disk = None;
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
        self.on_disk = None;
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

    /// Whether something of the open file is not on the disk: a window that closes writes it.
    #[must_use]
    pub fn is_unsaved(&self) -> bool {
        self.again || self.open_failed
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

    /// The newest archive for `key` that is not on the disk yet holds the file `held` too.
    fn holds_too(&mut self, key: &str, held: &str) {
        if let Some(write) = self.waiting.iter_mut().rev().chain(self.writing.iter_mut()).find(|w| w.key == key) {
            write.holds.push(held.to_string());
        }
    }

    /// The files that have nothing more to tell when the write under way worked.
    #[must_use]
    pub fn held_by_write(&self) -> Vec<String> {
        self.writing.as_ref().map(|w| w.holds.clone()).unwrap_or_default()
    }

    /// The write under way is over: what comes next.
    pub fn wrote(&mut self, worked: bool) -> Next {
        let done = self.writing.take();
        if let Some(done) = done.as_ref().filter(|_| worked) {
            let bytes = Arc::new(done.bytes.clone());
            for write in self.waiting.iter_mut().filter(|w| w.key == done.key && w.over != Over::Anything) {
                write.over = Over::Known(Some(bytes.clone()));
            }
            if self.open_key.as_deref() == Some(done.key.as_str()) {
                self.on_disk = Some(bytes);
            }
        }
        if done.as_ref().is_some_and(|write| self.open_key.as_deref() == Some(write.key.as_str())) {
            self.open_failed = !worked;
        }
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
        self.next()
    }

    fn next(&mut self) -> Next {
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

    /// The window that wrote this archive because it was closing stays open: what became of the archive counts as a write of its own.
    fn stays(&mut self, last: Last) {
        match last {
            Last::Landed(write) => {
                self.stuck.retain(|w| w.key != write.key);
                if self.open_key.as_deref() == Some(write.key.as_str()) {
                    self.on_disk = Some(Arc::new(write.bytes));
                    self.again = false;
                    self.open_failed = false;
                }
            }
            Last::Refused { write, .. } => {
                if self.open_key.as_deref() == Some(write.key.as_str()) {
                    self.open_failed = true;
                } else {
                    self.stuck.retain(|w| w.key != write.key);
                    self.stuck.push(write);
                }
            }
        }
    }
}

/// What became of an archive that a closing window wrote itself.
#[derive(Debug, PartialEq, Eq)]
enum Last {
    Landed(Write),
    Refused { write: Write, why: String },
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

/// The key a file's archive has while the disk refuses the one under `own`.
#[must_use]
pub fn second_key(own: &str) -> String {
    format!("{}-2.azreview.zip", own.trim_end_matches(".azreview.zip"))
}

/// The key of what an earlier version had kept of the file (`earlier`). It has not the ending of an archive: it is none that anybody looks for.
#[must_use]
pub fn earlier_key(own: &str) -> String {
    format!("{own}.earlier")
}

/// Whether an archive written for the folder `theirs` is this folder's: the same folder (by any way to it), or a folder that is no longer
/// there (it was moved: this may be it). One that does not say which folder (`azreview .` of an earlier version, whose `.` was the folder the
/// program was started in) is nobody's: the person is asked whose it is (`earlier`).
#[must_use]
pub fn same_folder(theirs: &str, ours: &Path) -> bool {
    if Path::new(theirs) == ours {
        return true;
    }
    if crate::earlier::is_open(theirs) {
        return false;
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
    /// What was marked while the disk refused the file's archive, and the key it stands under: it goes on top of `loaded`.
    pub meanwhile: Option<(String, Loaded)>,
    /// The archive of that time does not read: its key, why, and its bytes. It is put aside under its own name.
    pub aside: Option<(String, String, Vec<u8>)>,
}

/// What is to be done after the archives of the open file came.
#[derive(Debug, Default)]
struct Came {
    writes: Vec<Write>,
    /// Files with nothing more to tell.
    gone: Vec<String>,
    /// The archive is to be written.
    save: bool,
    /// The window shows something else.
    changed: bool,
}

impl Found {
    fn at(key: String) -> Self {
        Found { key, loaded: None, damaged: None, meanwhile: None, aside: None }
    }
}

/// What the disk said of an archive: its bytes, that there is none, or why it does not give the one that is there.
pub type Read = Result<Option<Vec<u8>>, String>;

/// [`pick`] where the disk may refuse an archive that is there: what cannot be read is not written over. The file goes on under its own
/// key, and when that one is refused under a second one (`second`: what stands there from an earlier time), which is read back too. The
/// second one also serves where the plain name is refused and the file has no other: whose archive that is cannot be said, and marks under
/// the own key would hide it for ever.
#[must_use]
pub fn pick_read(root: &Path, file: &str, plain: Read, own: Read, second: Read) -> Found {
    let own_key = keys_of(root, file).1;
    let other = second_key(&own_key);
    let second = match second {
        Ok(second) => second.map(|bytes| match session::load(&bytes) {
            Ok(loaded) => Ok(loaded),
            Err(why) => Err((why, bytes)),
        }),
        // not even that one: a third, so that nothing that is there is written over
        Err(_) if own.is_err() || (plain.is_err() && matches!(own, Ok(None))) => return Found::at(second_key(&other)),
        Err(_) => None,
    };
    let mut found = match (plain, own) {
        (_, Err(_)) | (Err(_), Ok(None)) => {
            let mut found = Found::at(other);
            match second {
                Some(Ok(loaded)) => found.loaded = Some(loaded),
                Some(Err(damaged)) => found.damaged = Some(damaged),
                None => {}
            }
            return found;
        }
        (Ok(plain), Ok(own)) => pick(root, file, plain, own),
        (Err(_), Ok(Some(own))) => pick(root, file, None, Some(own)),
    };
    match second {
        Some(Ok(loaded)) => {
            let loaded = without_known(loaded, found.loaded.as_ref());
            found.meanwhile = Some((other, loaded));
        }
        Some(Err((why, bytes))) => found.aside = Some((other, why, bytes)),
        None => {}
    }
    found
}

/// `more` without what `have` has too: an archive that was taken in and is still there (the program ended in between) does not come twice.
/// Whatever the ids are: each archive counts its own.
fn without_known(mut more: Loaded, have: Option<&Loaded>) -> Loaded {
    let Some(have) = have else {
        return more;
    };
    more.strokes.retain(|s| !have.strokes.iter().any(|h| same_stroke(h, s)));
    more.notes.retain(|n| !have.notes.iter().any(|h| (h.page, h.x, h.y) == (n.page, n.x, n.y) && h.text == n.text));
    more.slashes.retain(|d| !have.slashes.iter().any(|h| same_slash(h, d)));
    more.clips.retain(|c| !have.clips.iter().any(|h| crate::clip_part::holds(h, c)));
    more
}

/// The archive of `file` of `root` out of what stands under its two keys (`plain`, `own`; [`keys_of`]).
#[must_use]
pub fn pick(root: &Path, file: &str, plain: Option<Vec<u8>>, own: Option<Vec<u8>>) -> Found {
    let (plain_key, own_key) = keys_of(root, file);
    if let Some(bytes) = own {
        return match session::load(&bytes) {
            Ok(loaded) => Found { loaded: Some(loaded), ..Found::at(own_key) },
            Err(why) => Found { damaged: Some((why, bytes)), ..Found::at(own_key) },
        };
    }
    let Some(bytes) = plain else {
        return Found::at(plain_key);
    };
    match session::load(&bytes) {
        Ok(loaded) if loaded.file == file && same_folder(&loaded.root, root) => Found { loaded: Some(loaded), ..Found::at(plain_key) },
        // another file's, or the file of another folder: it is left alone
        Ok(_) => Found::at(own_key),
        Err(why) => Found { damaged: Some((why, bytes)), ..Found::at(plain_key) },
    }
}

impl AppState {
    /// Whether anything was marked or recorded on the open file.
    #[must_use]
    pub fn has_marks(&self) -> bool {
        !(self.strokes.is_empty() && self.slashes.is_empty() && self.notes.is_empty() && self.clips.is_empty() && self.recording.is_none())
    }

    /// The archive of the open file as it is now, and where it goes. The clip that records is in it when the file is `left`, or when the
    /// disk does not have all of it.
    fn open_write(&self, left: bool) -> Write {
        let on_disk = self.clip_part.as_ref().is_some_and(clip_part::ClipPart::is_whole);
        let (name, bytes) = session::archive_with(self, left || !on_disk);
        let key = self.shelf.open_key.clone().unwrap_or_else(|| app_key(ABOUT.app_folder, &name));
        let over = if self.shelf.open_key.is_some() { Over::Known(self.shelf.on_disk.clone()) } else { Over::Anything };
        Write { key, bytes, over, holds: self.taken_in.clone() }
    }

    /// The archive that does not read stays beside the new one, and the window says so.
    fn keep_damaged(&mut self, key: &str, why: String, bytes: Vec<u8>) -> Option<Write> {
        self.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
        self.shelf.put(Write { key: format!("{key}.damaged"), bytes, over: Over::Anything, holds: Vec::new() })
    }

    /// The archive of the time the disk refused the file's own does not read: it stands under a name of its own from now on, and the window says so.
    fn put_aside(&mut self, (key, why, bytes): (String, String, Vec<u8>)) -> Option<Write> {
        self.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
        self.shelf.put(Write { key: format!("{key}.damaged"), bytes, over: Over::Anything, holds: vec![key] })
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
            let found = pick_read(&self.root, &file, self.archive_now(&plain), self.archive_now(&own), self.archive_now(&second_key(&own)));
            self.shelf.read_at_once(&found.key);
            self.shelf.on_disk = self.disk_now(&found.key);
            if let Some((why, bytes)) = found.damaged {
                now.extend(self.keep_damaged(&found.key, why, bytes));
            }
            if let Some(aside) = found.aside {
                now.extend(self.put_aside(aside));
            }
            self.take_in(found.meanwhile, found.loaded);
            self.take_in_earlier_now();
        }
        let write = self.open_write(true);
        self.left_in = Some((write.key.clone(), self.recording.as_ref().map_or(0, |clip| clip.samples.len())));
        now.extend(self.shelf.put(write));
        now
    }

    /// Another file is open now: the clip that recorded has ended with the one that was left. All of it is in that one's archive when that was
    /// built with it (it was, in the same call), and its own file goes with that archive's write.
    pub(crate) fn clip_left(&mut self) {
        let left = self.left_in.take();
        if let (Some(part), Some((key, samples))) = (self.clip_part.take(), left) {
            if self.recording.as_ref().is_some_and(|clip| clip.samples.len() == samples) {
                self.shelf.holds_too(&key, part.key());
            }
        }
        self.recording = None;
        self.clip_by_key = false;
        self.taken_in.clear();
    }

    /// The archives of the open `file` and the clips beside them (`spoken`, [`clip_part`]) came from the disk: they are the file's marks from
    /// now on. `in_memory`: one of them is not on the disk yet, so nothing that it holds may go. `None`: an answer for a file that was left,
    /// or a second one.
    fn archives_came(&mut self, file: &str, plain: Read, own: Read, second: Read, spoken: Vec<(String, Vec<u8>)>, in_memory: bool) -> Option<Came> {
        let found = pick_read(&self.root, file, plain, own, second);
        if !self.shelf.was_read(file, &found.key) {
            return None;
        }
        let mut came = Came::default();
        if let Some((why, bytes)) = found.damaged {
            println!("AZREVIEW_LOAD_ERROR {}: {why}", found.key);
            came.writes.extend(self.keep_damaged(&found.key, why, bytes));
            came.changed = true;
        }
        if let Some(aside) = found.aside {
            println!("AZREVIEW_LOAD_ERROR {}: {}", aside.0, aside.1);
            came.writes.extend(self.put_aside(aside));
            came.changed = true;
        }
        // (two archives are one from now on: it is written at once)
        came.save = self.shelf.wants_save() || found.meanwhile.is_some();
        if let Some((strokes, notes)) = self.take_in(found.meanwhile, found.loaded) {
            println!("AZREVIEW_LOADED {strokes} {notes}");
            came.changed = true;
        }
        // the clips of a run that ended while they were spoken
        let ours: Vec<String> = self.taken_in.iter().cloned().chain(self.clip_part.iter().map(|part| part.key().to_string())).collect();
        let data_root = self.data_root.clone();
        let busy = |key: &str| ours.iter().any(|ours| ours == key) || clip_part::in_use(&data_root.join(key));
        let (back, gone) = clip_part::left_over(spoken, file, &self.clips, &busy);
        if in_memory {
            self.taken_in.extend(gone);
        } else {
            came.gone = gone;
        }
        if !back.is_empty() {
            println!("AZREVIEW_CLIPS_BACK {}", back.len());
            came.save = true;
            came.changed = true;
        }
        for back in back {
            match back.instead_of.and_then(|i| self.clips.get_mut(i)) {
                // the archive has the beginning of it, with the strokes it goes with
                Some(clip) => clip.samples = back.clip.samples,
                None => self.clips.push(back.clip),
            }
            self.taken_in.push(back.key);
        }
        Some(came)
    }

    /// What the disk gave goes under what was marked since: first what was marked while it refused the file's archive (that archive goes when
    /// the next one is written), then the archive itself. The strokes and notes that came, `None` when nothing did.
    fn take_in(&mut self, meanwhile: Option<(String, Loaded)>, loaded: Option<Loaded>) -> Option<(usize, usize)> {
        let mut came = None;
        if let Some((key, more)) = meanwhile {
            let count = (more.strokes.len(), more.notes.len());
            if self.adopt(more) {
                self.taken_in.push(key);
                came = Some(count);
            }
        }
        if let Some(loaded) = loaded {
            let count = (loaded.strokes.len(), loaded.notes.len());
            if self.adopt(loaded) {
                let before = came.unwrap_or_default();
                came = Some((before.0 + count.0, before.1 + count.1));
            }
        }
        came
    }

    /// What an earlier version had kept of the open file (`earlier`) and was put beside its archive comes to what is in the window, after the
    /// archive itself was read. It goes with the next write that has it all. `false`: there is nothing new.
    pub(crate) fn take_in_earlier(&mut self, read: Read) -> bool {
        let Some(file) = self.file().map(|f| f.display.clone()) else {
            return false;
        };
        let key = earlier_key(&keys_of(&self.root, &file).1);
        if self.taken_in.contains(&key) {
            return false;
        }
        let why = match read {
            Ok(None) => return false,
            Ok(Some(bytes)) => match session::load(&bytes) {
                Ok(more) if more.file == file => {
                    let here = Loaded {
                        strokes: self.strokes.clone(),
                        notes: self.notes.clone(),
                        slashes: self.slashes.clone(),
                        clips: self.clips.clone(),
                        ..Loaded::default()
                    };
                    self.add(without_known(more, Some(&here)));
                    self.taken_in.push(key);
                    return true;
                }
                Ok(_) => return false,
                Err(why) => why,
            },
            Err(why) => why,
        };
        // (it stays where it is, and is read again when the file opens)
        println!("AZREVIEW_LOAD_ERROR {key}: {why}");
        self.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
        false
    }

    /// Reads the archives of the open file as the window does, at once. `refused`: the disk does not give the file's own.
    #[cfg(test)]
    pub(crate) fn read_open_now(&mut self, refused: bool) {
        let file = self.file().expect("a file is open").display.clone();
        let (plain, own) = keys_of(&self.root, &file);
        assert!(self.shelf.opened(&file));
        let own_read = if refused { Err("refused".to_string()) } else { self.archive_now(&own) };
        let (plain, second) = (self.archive_now(&plain), self.archive_now(&second_key(&own)));
        self.archives_came(&file, plain, own_read, second, Vec::new(), false).expect("the open file's");
        self.shelf.on_disk = self.shelf.open_key.clone().and_then(|key| self.disk_now(&key));
        self.take_in_earlier_now();
    }

    /// [`Self::take_in_earlier`] from the disk, at once.
    pub(crate) fn take_in_earlier_now(&mut self) -> bool {
        let Some(key) = self.file().map(|f| earlier_key(&keys_of(&self.root, &f.display).1)) else {
            return false;
        };
        let read = self.archive_now(&key);
        self.take_in_earlier(read)
    }

    /// The bytes under `key` now: the ones that wait to be written, else the disk's (`Ok(None)`: there are none; `Err`: there are, and
    /// the disk does not give them).
    fn archive_now(&self, key: &str) -> Read {
        self.shelf.newest(key).map_or_else(|| self.read_disk(key), |bytes| Ok(Some(bytes.to_vec())))
    }

    fn read_disk(&self, key: &str) -> Read {
        match run_job(&LocalDrive::new(self.data_root.clone()), FileJob::Get { key: key.to_string() }) {
            FileOutcome::Got { result, .. } => result,
            _ => Ok(None),
        }
    }

    /// The archive under `key` as the disk has it now.
    fn disk_now(&self, key: &str) -> OnDisk {
        self.read_disk(key).ok().flatten().map(Arc::new)
    }

    /// The write under way found another archive (`theirs`) than the one this window knows, and wrote nothing. The open file takes in what is new
    /// there and is written again; a file that was left has its marks beside it ([`beside`]). What comes next, and whether the window shows
    /// something else now.
    fn meet_theirs(&mut self, theirs: Vec<u8>) -> (Next, bool) {
        let Some(write) = self.shelf.writing.take() else {
            return (Next::Nothing, false);
        };
        let is_open = self.shelf.open_key.as_deref() == Some(write.key.as_str());
        let Some(file) = self.file().map(|f| f.display.clone()).filter(|_| is_open) else {
            // (a newer one of the same file waits, and asks for itself)
            if !self.shelf.waiting.iter().any(|w| w.key == write.key) {
                self.shelf.waiting.extend(beside(write));
            }
            return (self.shelf.next(), false);
        };
        println!("AZREVIEW_CHANGED_ELSEWHERE {}", write.key);
        let mut shows = false;
        match session::load(&theirs) {
            Ok(now) if now.file == file && same_folder(&now.root, &self.root) => {
                let base = known_marks(&self.shelf.on_disk);
                match session::load(&self.open_write(false).bytes) {
                    Ok(ours) => shows = self.take_theirs(between(&base, now, &ours)),
                    // (what this window has cannot be read back: what is there stays as it is, and this goes beside it)
                    Err(why) => {
                        println!("AZREVIEW_LOAD_ERROR {}: {why}", write.key);
                        self.shelf.waiting.extend(beside(write));
                        return (self.shelf.next(), false);
                    }
                }
                self.shelf.on_disk = Some(Arc::new(theirs));
            }
            // another file took the plain name first: this one has its own
            Ok(_) => {
                self.shelf.open_key = Some(keys_of(&self.root, &file).1);
                self.shelf.on_disk = None;
            }
            Err(why) => {
                self.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
                shows = true;
                self.shelf.waiting.push_back(Write { key: format!("{}.damaged", write.key), bytes: theirs.clone(), over: Over::Anything, holds: Vec::new() });
                self.shelf.on_disk = Some(Arc::new(theirs));
            }
        }
        self.shelf.again = true;
        (self.shelf.next(), shows)
    }
}

/// The marks of the archive this window knows.
fn known_marks(known: &OnDisk) -> Loaded {
    // drop: one that does not read gave this window no marks, and stands beside the new one (`.damaged`)
    known.as_ref().and_then(|bytes| session::load(bytes).ok()).unwrap_or_default()
}

/// The write of a file that was left, whose archive another window wrote meanwhile: its marks go under the second name, which is read back with
/// the archive when the file opens the next time. `None`: there is nothing in it that the other window did not have.
fn beside(write: Write) -> Option<Write> {
    let Over::Known(known) = &write.over else {
        return None;
    };
    let Ok(ours) = session::load(&write.bytes) else {
        return Some(Write { key: format!("{}.damaged", write.key), over: Over::Anything, ..write });
    };
    if between(&known_marks(known), ours.clone(), &Loaded::default()).is_nothing() {
        return None;
    }
    let second = second_key(&keys_of(Path::new(&ours.root), &ours.file).1);
    // (marks stand there already: a third name)
    let taken = write.key == second;
    let (key, over) = if taken { (second_key(&second), Over::Anything) } else { (second, Over::Known(None)) };
    Some(Write { key, over, ..write })
}

// ==== In the window ====

fn spawn_writes(data: &RefAny, info: &mut CallbackInfo, root: &Path, writes: Vec<Write>) {
    for write in writes {
        kit::spawn_file_jobs(info, root, vec![write.job()], data.clone(), TAG_SAVE, on_saved);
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
        let write = s.open_write(false);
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

/// The files `keys` of the data folder go, on a Thread.
fn spawn_deletes(data: &RefAny, info: &mut CallbackInfo, root: &Path, keys: Vec<String>) {
    let jobs = keys.into_iter().map(|key| FileJob::Delete { key }).collect();
    kit::spawn_file_jobs(info, root, jobs, data.clone(), TAG_GONE, on_gone);
}

/// One that would not go is found again when its file opens, and tried again.
extern "C" fn on_gone(_app: RefAny, _msg: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

extern "C" fn on_saved(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    // one write at a time: one outcome
    let Some(outcome) = kit::take_reply(&mut msg).and_then(|reply| reply.outcomes.into_iter().next()) else {
        return Update::DoNothing;
    };
    let (root, next, gone, shows) = {
        let Some(mut s) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        let (next, gone, shows) = match (outcome.error(), outcome) {
            (_, FileOutcome::Changed { theirs, .. }) => {
                let (next, shows) = s.meet_theirs(theirs);
                (next, Vec::new(), shows)
            }
            (Some(why), _) => {
                println!("AZREVIEW_SAVE_ERROR {why}");
                s.problem = Some(t_args("azreview-save-failed", &[("why", Arg::from(why))]));
                (s.shelf.wrote(false), Vec::new(), true)
            }
            (None, outcome) => {
                if let FileOutcome::Put { key, .. } = outcome {
                    println!("AZREVIEW_SAVED {key}");
                }
                let gone = s.shelf.held_by_write();
                s.taken_in.retain(|key| !gone.contains(key));
                // the disk takes files again: the next one it refuses is said again before the window goes
                s.close.told = false;
                (s.shelf.wrote(true), gone, false)
            }
        };
        (s.data_root.clone(), next, gone, shows)
    };
    spawn_deletes(&app, &mut info, &root, gone);
    match next {
        Next::Nothing => {}
        Next::Write(write) => spawn_writes(&app, &mut info, &root, vec![write]),
        Next::Read => read_open(&app, &mut info),
        Next::SaveOpen => save_session(&app, &mut info),
    }
    // A save that worked changes nothing on the screen: the window is rebuilt only to say one failed, or for the marks of another window
    // (it was rebuilt after every stroke, in the middle of the next).
    if shows {
        info.trigger_all_virtual_view_rerender();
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
    let (root, plain, own, clips) = {
        let Some(mut s) = handle.downcast_mut::<AppState>() else {
            return;
        };
        let Some(file) = s.file().map(|f| f.display.clone()) else {
            s.shelf.closed();
            return;
        };
        s.shelf.start_read(&file);
        let (plain, own) = keys_of(&s.root, &file);
        (s.data_root.clone(), plain, own, clip_part::folder_of(&s.root, &file))
    };
    let (second, earlier) = (second_key(&own), earlier_key(&own));
    let jobs = vec![
        FileJob::Get { key: plain },
        FileJob::Get { key: own },
        FileJob::Get { key: second },
        FileJob::Get { key: earlier },
        FileJob::GetAll { prefix: clips, suffix: clip_part::SUFFIX.to_string() },
    ];
    kit::spawn_file_jobs(info, &root, jobs, data.clone(), TAG_LOAD, on_loaded);
}

extern "C" fn on_loaded(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let Some(reply) = kit::take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let (root, writes, gone, save, changed) = {
        let Some(mut guard) = app.downcast_mut::<AppState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let Some(file) = s.file().map(|f| f.display.clone()) else {
            return Update::DoNothing;
        };
        let (plain_key, own_key) = keys_of(&s.root, &file);
        let (mut plain, mut own, mut second, mut ours): (Read, Read, Read, bool) = (Ok(None), Ok(None), Ok(None), false);
        let mut earlier: Read = Ok(None);
        let earlier_key = earlier_key(&own_key);
        let mut spoken = Vec::new();
        let mut in_memory = false;
        let mut changed = false;
        let mut on_disk: HashMap<String, Arc<Vec<u8>>> = HashMap::new();
        for outcome in reply.outcomes {
            if let FileOutcome::GotAll { files, errors, .. } = outcome {
                spoken = files;
                for why in errors {
                    println!("AZREVIEW_CLIP_ERROR {why}");
                }
            } else if let FileOutcome::Got { key, result } = outcome {
                ours |= key == plain_key;
                if let Ok(Some(bytes)) = &result {
                    on_disk.insert(key.clone(), Arc::new(bytes.clone()));
                }
                // an archive the disk would not take yet is newer than the one it has
                let newer = s.shelf.newest(&key).map(<[u8]>::to_vec);
                in_memory |= newer.is_some();
                let read = newer.map_or(result, |bytes| Ok(Some(bytes)));
                if let Err(why) = &read {
                    println!("AZREVIEW_LOAD_ERROR {why}");
                    s.problem = Some(t_args("azreview-load-failed", &[("why", Arg::from(why))]));
                    changed = true;
                }
                if key == own_key {
                    own = read;
                } else if key == plain_key {
                    plain = read;
                } else if key == earlier_key {
                    earlier = read;
                } else {
                    second = read;
                }
            }
        }
        // a late answer for a file that was left
        if !ours {
            return Update::DoNothing;
        }
        let Some(mut came) = s.archives_came(&file, plain, own, second, spoken, in_memory) else {
            return Update::DoNothing;
        };
        s.shelf.on_disk = s.shelf.open_key.as_ref().and_then(|key| on_disk.remove(key));
        if s.take_in_earlier(earlier) {
            came.save = true;
            came.changed = true;
        }
        (s.data_root.clone(), came.writes, came.gone, came.save, changed || came.changed)
    };
    spawn_writes(&app, &mut info, &root, writes);
    spawn_deletes(&app, &mut info, &root, gone);
    if save {
        save_session(&app, &mut info);
    }
    crate::earlier_ui::marks_came(&app, &mut info);
    if changed {
        info.trigger_all_virtual_view_rerender();
        return Update::RefreshDom;
    }
    Update::DoNothing
}

/// The window closes: a voice clip that records is ended, and what is not on the disk yet is written here and now (a Thread would not
/// live to do it). Whether the disk has all of it; what it refused stays in the window, and the next close tries it again.
pub(crate) fn write_before_close(s: &mut AppState) -> Kept {
    // (what a Thread writes at this moment, if one does: it answers when the window stays)
    let under_way = s.shelf.writing.clone();
    let mut unsaved = s.shelf.is_unsaved();
    unsaved |= s.end_clip();
    if unsaved || s.live.is_some() {
        if s.live.is_some() {
            let _ = s.stroke_end();
        }
        let _ = s.leave_open_file();
    }
    let due = s.shelf.take_all();
    s.shelf.writing = under_way;
    let root: PathBuf = s.data_root.clone();
    if root.as_os_str().is_empty() {
        return Kept::Yes;
    }
    let done = write_all(&LocalDrive::new(root), due);
    let mut kept = Kept::Yes;
    for last in done {
        match &last {
            Last::Landed(write) => s.taken_in.retain(|key| !write.holds.contains(key)),
            Last::Refused { why, .. } => kept = Kept::No(why.clone()),
        }
        s.shelf.stays(last);
    }
    kept
}

/// Writes these archives, oldest first; one that another window changed meanwhile has its marks beside it ([`beside`]). What became of
/// each.
fn write_all(drive: &LocalDrive, writes: Vec<Write>) -> Vec<Last> {
    let mut done = Vec::new();
    let mut due = VecDeque::from(writes);
    while let Some(write) = due.pop_front() {
        match run_job(drive, write.job()) {
            FileOutcome::Changed { .. } => {
                if let Some(second) = beside(write) {
                    due.push_front(second);
                }
            }
            outcome => match outcome.error() {
                Some(why) => {
                    eprintln!("[AzReview] not saved: {why}");
                    done.push(Last::Refused { write, why });
                }
                None => {
                    for later in due.iter_mut().filter(|later| later.key == write.key && later.over != Over::Anything) {
                        later.over = Over::Known(Some(Arc::new(write.bytes.clone())));
                    }
                    for key in &write.holds {
                        if let Some(why) = run_job(drive, FileJob::Delete { key: key.clone() }).error() {
                            // (it is found again when its file opens, and tried again)
                            eprintln!("[AzReview] left behind: {why}");
                        }
                    }
                    done.push(Last::Landed(write));
                }
            },
        }
    }
    done
}

#[cfg(test)]
#[path = "session_io_test.rs"]
mod session_io_test;
