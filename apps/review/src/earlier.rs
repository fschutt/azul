//! The marks of AzReview 0.2.0 that this version does not find by itself. 0.2.0 kept what it was told of a folder under the name the folder was
//! opened by: `AzReview .` kept everything under `.`, in whatever folder it was started. This version keeps it under the whole path. So a person
//! who opened his folder that way sees none of his marks after the update, although the files are there.
//!
//! Here they are looked for once ([`look`]), offered to a folder they can be of ([`offer`]), and taken over once ([`take`]). WHOSE THEY ARE IS
//! NEVER GUESSED: the old files say `.` and no more, so the person is asked, unless every one of them names a revision that this folder's
//! repository has had. The old files stay as they are, whatever is answered; what is taken over is a copy under this version's names, and nothing
//! that this version has kept already is written over: a file that has marks from before and since has both.
//!
//! What was found and what was answered is in `review/earlier.json`. No window here: paths in, files out.

use std::{
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    progress_store::{self, root_hash},
    session, session_io,
    whiteboard::{Item, LIMITS},
    whiteboard_boards::BoardIndex,
    ABOUT,
};

/// The file of what was found, in the app's folder.
pub const FILE: &str = "earlier.json";
const FORMAT: &str = "azreview-earlier/1";
/// How many files of the app's folder are looked at, and the largest that is read, bytes.
const MAX_FILES: usize = 20_000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// How many files the question names.
pub const NAMED: usize = 3;

/// What was found, and what became of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    format: String,
    #[serde(default)]
    pub groups: Vec<Group>,
}

/// Everything that was kept under one name of a folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// The folder as the old version wrote it: `.`, `../azul`.
    pub root: String,
    #[serde(default)]
    pub archives: Vec<Archive>,
    /// The file of the pages that were read, and the files it speaks of.
    #[serde(default)]
    pub progress: Option<String>,
    #[serde(default)]
    pub read: Vec<String>,
    #[serde(default)]
    pub boards: Vec<Board>,
    /// The folders of a person's answer: these are his marks, these are not.
    #[serde(default)]
    pub taken_by: Vec<String>,
    #[serde(default)]
    pub not_of: Vec<String>,
}

/// The marks of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    /// Its name in the app's folder.
    pub name: String,
    /// The file that was marked, as the old version named it inside the folder.
    pub file: String,
    pub marks: usize,
    /// The revisions its conversations began at.
    #[serde(default)]
    pub revs: Vec<String>,
    /// The folder it went to.
    #[serde(default)]
    pub taken_by: Option<String>,
}

/// A whiteboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub file: String,
    pub name: String,
    pub created_ms: u64,
    pub modified_ms: u64,
    #[serde(default)]
    pub revs: Vec<String>,
    #[serde(default)]
    pub taken_by: Option<String>,
}

/// What a folder is offered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Offer {
    /// The group it is of.
    pub root: String,
    pub marks: usize,
    /// The marked files, all of them.
    pub files: Vec<String>,
    /// The pages that were read of this many files.
    pub read: usize,
    pub boards: Vec<Board>,
    /// They are this folder's for certain: nobody has to be asked.
    pub certain: bool,
}

/// What came of taking them over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub marks: usize,
    /// What the pages file says, for the files that are here.
    pub read: Option<Vec<u8>>,
    /// The boards that are there now: the names of their new files.
    pub boards: Vec<String>,
    /// What could not be taken over, in words for the log. It is offered again.
    pub failed: Vec<String>,
}

/// Whether the old version named a folder so that it can be any of several.
#[must_use]
pub fn is_open(root: &str) -> bool {
    Path::new(root).is_relative()
}

/// Whether a folder that was called `root` can be `folder`: `.` can be any, `../azul` one that is called `azul`.
fn may_be(root: &str, folder: &Path) -> bool {
    match Path::new(root).components().next_back() {
        Some(Component::Normal(name)) => folder.file_name() == Some(name),
        _ => true,
    }
}

fn read_capped(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_BYTES).then(|| fs::read(path).ok()).flatten()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).map_or_else(|_| Vec::new(), |found| found.flatten().take(MAX_FILES).filter_map(|e| e.file_name().into_string().ok()).collect());
    names.sort();
    names
}

/// A file inside a folder, by a name that leaves it nowhere.
fn is_inside(name: &str) -> bool {
    !name.is_empty() && Path::new(name).components().all(|c| matches!(c, Component::Normal(_)))
}

impl Found {
    fn group(&mut self, root: &str) -> &mut Group {
        let at = self.groups.iter().position(|g| g.root == root).unwrap_or_else(|| {
            self.groups.push(Group { root: root.to_string(), ..Group::default() });
            self.groups.len() - 1
        });
        &mut self.groups[at]
    }

    /// Reads the note at `path` (`None`: nobody has looked yet, or it cannot be read).
    fn read(path: &Path) -> Option<Self> {
        let found: Self = serde_json::from_slice(&read_capped(path)?).ok()?;
        (found.format == FORMAT).then_some(found)
    }

    fn write(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        crate::whiteboard_export::write_atomic(&dir.join(FILE), &text)
    }
}

/// What the old version kept under a name that can be several folders', in the app's folder `dir`. It is looked for once: the answer is noted.
/// It reads every archive there is, so it runs on a Thread.
#[must_use]
pub fn look(dir: &Path) -> Found {
    if let Some(found) = Found::read(&dir.join(FILE)) {
        return found;
    }
    let mut found = Found { format: FORMAT.to_string(), groups: Vec::new() };
    for name in names_in(dir) {
        if name.ends_with(".azreview.zip") {
            let Some(loaded) = read_capped(&dir.join(&name)).and_then(|bytes| session::load(&bytes).ok()).filter(|l| is_open(&l.root) && is_inside(&l.file)) else {
                continue;
            };
            let marks = loaded.strokes.len() + loaded.notes.len() + loaded.slashes.len();
            if marks > 0 {
                let revs = loaded.notes.iter().filter_map(|n| n.talk.base.clone()).collect();
                found.group(&loaded.root).archives.push(Archive { name, file: loaded.file, marks, revs, taken_by: None });
            }
        } else if name.starts_with("progress-") && name.ends_with(".json") {
            let Some(bytes) = read_capped(&dir.join(&name)) else {
                continue;
            };
            let root = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("root").and_then(|r| r.as_str()).map(str::to_string));
            if let (Some(root), Ok(book)) = (root.filter(|r| is_open(r)), progress_store::from_json(&bytes)) {
                let read: Vec<String> = book.iter().map(|(path, _)| path.clone()).filter(|p| is_inside(p)).collect();
                if !read.is_empty() {
                    let group = found.group(&root);
                    group.progress = Some(name);
                    group.read = read;
                }
            }
        }
    }
    look_at_boards(dir, &mut found);
    if let Err(why) = found.write(dir) {
        // (it is looked for again at the next start)
        eprintln!("[AzReview] what an earlier version kept could not be noted: {why}");
    }
    found
}

fn look_at_boards(dir: &Path, found: &mut Found) {
    for name in names_in(&dir.join("boards")).into_iter().filter(|n| n.ends_with(".azboards.json")) {
        let Some(text) = read_capped(&dir.join("boards").join(&name)).and_then(|bytes| String::from_utf8(bytes).ok()) else {
            continue;
        };
        let root = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|v| v.get("workspace").and_then(|w| w.as_str()).map(str::to_string));
        let Some(root) = root.filter(|r| is_open(r)) else {
            continue;
        };
        let Ok((index, _left_out)) = BoardIndex::from_json(&text, &root) else {
            continue;
        };
        for meta in index.boards() {
            // (every folder had a first board: one with nothing on it is nobody's work)
            let Some(board) = crate::whiteboard_archive::import_file(&dir.join(&meta.file), &LIMITS).ok().filter(|b| !b.data.items.is_empty()) else {
                continue;
            };
            let revs = board.data.items.iter().filter_map(|item| if let Item::Cutout(c) = item { Some(c.source.rev.clone()).filter(|r| !r.is_empty()) } else { None }).collect();
            let kept = Board { file: meta.file.clone(), name: meta.name.clone(), created_ms: meta.created_ms, modified_ms: meta.modified_ms, revs, taken_by: None };
            found.group(&root).boards.push(kept);
        }
    }
}

/// What `folder` is offered of `found`: the marks of files it has, that nobody has taken and that were not turned down here. One group at a
/// time. `has_rev` says whether the folder's repository has had a revision.
#[must_use]
pub fn offer(found: &Found, folder: &Path, has_rev: &dyn Fn(&str) -> bool) -> Option<Offer> {
    let here = folder.to_string_lossy();
    found.groups.iter().filter(|g| may_be(&g.root, folder) && !g.not_of.iter().any(|f| *f == here)).find_map(|g| {
        let archives: Vec<&Archive> = g.archives.iter().filter(|a| a.taken_by.is_none() && folder.join(&a.file).is_file()).collect();
        let boards: Vec<Board> = g.boards.iter().filter(|b| b.taken_by.is_none()).cloned().collect();
        let read = if g.taken_by.iter().any(|f| *f == here) { 0 } else { g.read.iter().filter(|p| folder.join(p).is_file()).count() };
        if archives.is_empty() && read == 0 && (boards.is_empty() || g.taken_by.iter().any(|f| *f == here)) {
            return None;
        }
        // One revision for each of them, and all of them known here: another folder's marks would name one of its own. (A file of which
        // nothing is known but its strokes can be of any folder that has one of that name, and so can the pages that were read.)
        let proven = |revs: &[String]| !revs.is_empty() && revs.iter().all(|rev| has_rev(rev));
        let certain = !archives.is_empty() && g.archives.iter().all(|a| proven(&a.revs) && folder.join(&a.file).is_file()) && g.boards.iter().all(|b| proven(&b.revs)) && read == g.read.len();
        Some(Offer {
            root: g.root.clone(),
            marks: archives.iter().map(|a| a.marks).sum(),
            files: archives.iter().map(|a| a.file.clone()).collect(),
            read,
            boards,
            certain,
        })
    })
}

/// These are not the marks of `folder`: it is not asked again, another one is.
///
/// # Errors
/// What the disk said: it is asked again at the next start.
pub fn turn_down(dir: &Path, root: &str, folder: &Path) -> Result<(), String> {
    let mut found = look(dir);
    let here = folder.to_string_lossy().into_owned();
    let group = found.group(root);
    if !group.not_of.contains(&here) {
        group.not_of.push(here);
    }
    found.write(dir)
}

/// A new file with these bytes. `Ok(false)`: there is one of that name, and it stays.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    };
    file.write_all(bytes).and_then(|()| file.sync_all()).inspect_err(|_| {
        // (half of a file is none)
        let _gone = fs::remove_file(path);
    })?;
    Ok(true)
}

/// Takes over what [`offer`] offered `folder`: a copy of each archive under this version's name for the file, or under its second name when the
/// file has marks already (both are put together when the file opens); `open` is the file that is open, whose marks are in memory. `boards` says
/// which board goes to which new file. What was taken is noted, and is not offered again.
#[must_use]
pub fn take(dir: &Path, offer: &Offer, folder: &Path, open: Option<&str>, boards: &[(String, String)]) -> Taken {
    let mut found = look(dir);
    let here = folder.to_string_lossy().into_owned();
    let mut taken = Taken::default();
    let data_root = dir.parent().unwrap_or(dir);
    let group = found.group(&offer.root);
    for archive in group.archives.iter_mut().filter(|a| a.taken_by.is_none() && offer.files.contains(&a.file)) {
        let own = session_io::keys_of(folder, &archive.file).1;
        let second = session_io::second_key(&own);
        let result = fs::read(dir.join(&archive.name)).and_then(|bytes| {
            let first = open != Some(archive.file.as_str()) && write_new(&data_root.join(&own), &bytes)?;
            Ok(first || write_new(&data_root.join(&second), &bytes)?)
        });
        match result {
            Ok(true) => {
                archive.taken_by = Some(here.clone());
                taken.marks += archive.marks;
            }
            Ok(false) => {
                // (said once, and not asked about at every start)
                archive.taken_by = Some(here.clone());
                taken.failed.push(format!("{}: there are two archives of it already", archive.file));
            }
            Err(e) => taken.failed.push(format!("{}: {e}", archive.file)),
        }
    }
    for (from, to) in boards {
        let Some(board) = group.boards.iter_mut().find(|b| b.file == *from && b.taken_by.is_none()) else {
            continue;
        };
        match fs::read(dir.join(from)).and_then(|bytes| write_new(&dir.join(to), &bytes)) {
            Ok(true) => {
                board.taken_by = Some(here.clone());
                taken.boards.push(to.clone());
            }
            Ok(false) => taken.failed.push(format!("{to}: there is one of that name")),
            Err(e) => taken.failed.push(format!("{from}: {e}")),
        }
    }
    if !group.taken_by.contains(&here) {
        taken.read = group.progress.as_ref().and_then(|name| read_capped(&dir.join(name)));
        group.taken_by.push(here);
    }
    copy_patches(dir, &offer.root, folder, &mut taken.failed);
    if let Err(why) = found.write(dir) {
        taken.failed.push(format!("{FILE}: {why}"));
    }
    taken
}

/// The boards that were copied to `files` have no place in a list after all: the copies go, and they are offered again.
pub fn give_back(dir: &Path, root: &str, files: &[String]) {
    if files.is_empty() {
        return;
    }
    let mut found = look(dir);
    let group = found.group(root);
    for board in &mut group.boards {
        board.taken_by = None;
    }
    group.taken_by.clear();
    for file in files {
        let _gone = fs::remove_file(dir.join(file));
    }
    if let Err(why) = found.write(dir) {
        eprintln!("[AzReview] {FILE}: {why}");
    }
}

/// The patches of the conversations that were resolved: beside this folder's own (their names have the time in them).
fn copy_patches(dir: &Path, root: &str, folder: &Path, failed: &mut Vec<String>) {
    let of = |root: &str| dir.join(format!("patches-{}", root_hash(root)));
    let (from, to) = (of(root), of(&folder.to_string_lossy()));
    for name in names_in(&from).into_iter().filter(|n| n.ends_with(".patch")) {
        if let Some(Err(e)) = read_capped(&from.join(&name)).map(|bytes| write_new(&to.join(&name), &bytes)) {
            failed.push(format!("{name}: {e}"));
        }
    }
}

/// What the pages file `bytes` says of files that `folder` has.
#[must_use]
pub fn read_here(bytes: &[u8], folder: &Path) -> crate::progress::Book {
    let mut book = crate::progress::Book::default();
    let Ok(all) = progress_store::from_json(bytes) else {
        return book;
    };
    for (path, entry) in all.iter().filter(|(path, _)| is_inside(path) && folder.join(path).is_file()) {
        if let Some(here) = book.entry(path) {
            here.clone_from(entry);
        }
    }
    book
}

/// The app's folder in the data root.
#[must_use]
pub fn dir_of(data_root: &Path) -> PathBuf {
    data_root.join(ABOUT.app_folder)
}

#[cfg(test)]
#[path = "earlier_test.rs"]
mod earlier_test;
