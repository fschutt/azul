//! The marks of AzReview 0.2.0 that this version does not find by itself. 0.2.0 kept what it was told of a folder under the name the folder was
//! opened by: `AzReview .` kept everything under `.`, in whatever folder it was started. This version keeps it under the whole path. So a person
//! who opened his folder that way sees none of his marks after the update, although the files are there.
//!
//! Here they are looked for ([`look`]: once, and again in what 0.2.0 has written since), offered to a folder they can be of ([`offer`]), and taken over once ([`take`]). WHOSE THEY ARE IS
//! NEVER GUESSED: the old files say `.` and no more, and what they name (a file, a revision) can be in a second copy of the repository just as
//! well, so the person is asked. Only what names the whole path in another spelling (`/work/azul/`, `/work/./azul`) is of one folder for certain,
//! and comes without a question.
//!
//! 0.2.0 had one archive for all files of one name, so the marks of two folders may lie in one. A yes therefore is a yes for this folder only: every
//! other folder that has such a file is asked too, once.
//!
//! The old files stay as they are, whatever is answered. What is taken over is a copy, and nothing that this version has kept already is written
//! over: a file's marks go under a name of their own ([`session_io::earlier_key`]), which is read with the file's archive and becomes one with it.
//!
//! What was found and what was answered is in `review/earlier.json`. No window here: paths in, files out.

use std::{
    fs, io,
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
    /// The files that were looked at: how long each was and when it was written, Unix ms. One that is another by now is looked at again, and so is
    /// one that the disk did not give.
    #[serde(default)]
    seen: std::collections::BTreeMap<String, (u64, u64)>,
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
    /// The folders that have taken the read pages, and those that a person said it is not of.
    #[serde(default)]
    pub taken_by: Vec<String>,
    #[serde(default)]
    pub not_of: Vec<String>,
    /// What a folder has taken and may not have in its own lists: the window writes them after this note, and it may have been closed before.
    #[serde(default)]
    on_the_way: Vec<OnTheWay>,
}

/// The boards (`from`, `to`) that a folder has taken, with the pages that were read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct OnTheWay {
    folder: String,
    #[serde(default)]
    boards: Vec<(String, String)>,
}

/// The marks of one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Archive {
    /// Its name in the app's folder.
    pub name: String,
    /// The file that was marked, as the old version named it inside the folder.
    pub file: String,
    pub marks: usize,
    /// The patches its conversations name.
    #[serde(default)]
    patches: Vec<String>,
    /// The folders it was copied to.
    #[serde(default)]
    pub taken_by: Vec<String>,
}

/// A whiteboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub file: String,
    pub name: String,
    pub created_ms: u64,
    pub modified_ms: u64,
    /// The files its cutouts are of.
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub taken_by: Vec<String>,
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
    /// They name this folder, in another spelling: nobody has to be asked.
    pub certain: bool,
}

/// What came of taking them over.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Taken {
    pub marks: usize,
    /// The files whose marks they are.
    pub files: Vec<String>,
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
    !Path::new(root).has_root()
}

/// Whether this version finds what was kept under the name `root` by itself: it is the whole path, as it writes it.
fn is_found(root: &str) -> bool {
    !is_open(root) && crate::whole_path(Path::new(root)).to_string_lossy() == root
}

/// Whether a folder that was called `root` can be `folder`: `.` can be any, `../azul` one that is called `azul`, `/work/azul/` is one.
fn may_be(root: &str, folder: &Path) -> bool {
    if !is_open(root) {
        return crate::whole_path(Path::new(root)) == folder;
    }
    match Path::new(root).components().next_back() {
        Some(Component::Normal(name)) => folder.file_name() == Some(name),
        _ => true,
    }
}

fn read_capped(path: &Path) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(io::Error::other("it is no file, or larger than one of ours is"));
    }
    fs::read(path)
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
        let found: Self = serde_json::from_slice(&read_capped(path).ok()?).ok()?;
        (found.format == FORMAT).then_some(found)
    }

    fn write(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        put(&dir.join(FILE), &text).map_err(|e| e.to_string())
    }
}

/// What is noted of it, without a look at the old files.
fn noted(dir: &Path) -> Found {
    Found::read(&dir.join(FILE)).unwrap_or_else(|| look(dir))
}

/// What the old version kept under a name that can be several folders', in the app's folder `dir`. Every file is looked at once, and again when it
/// was written since (somebody may use both versions for a while): what is new in it is offered again. It reads archives, so it runs on a Thread.
#[must_use]
pub fn look(dir: &Path) -> Found {
    let before = Found::read(&dir.join(FILE));
    let mut found = before.clone().unwrap_or_else(|| Found { format: FORMAT.to_string(), ..Found::default() });
    let lists = names_in(&dir.join("boards")).into_iter().map(|name| format!("boards/{name}"));
    let names = names_in(dir).into_iter().chain(lists).filter(|n| n.ends_with(".azreview.zip") || n.ends_with(".azboards.json") || (n.starts_with("progress-") && n.ends_with(".json")));
    let mut seen = std::mem::take(&mut found.seen);
    for name in names {
        let stamp = fs::metadata(dir.join(&name)).ok().map(|m| (m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))));
        let known = seen.remove(&name);
        if stamp.is_some() && (known == stamp || found.examine(dir, &name).is_ok()) {
            found.seen.extend(stamp.map(|stamp| (name, stamp)));
        }
    }
    if before.as_ref() != Some(&found) {
        if let Err(why) = found.write(dir) {
            // (it is looked for again at the next start)
            eprintln!("[AzReview] what an earlier version kept could not be noted: {why}");
        }
    }
    found
}

impl Group {
    /// Something came to it that nobody was asked about yet: a no was not said of it.
    fn is_new(&mut self) {
        self.not_of.clear();
    }
}

impl Found {
    /// Looks at one file of the app's folder. `Err`: the disk does not give it.
    fn examine(&mut self, dir: &Path, name: &str) -> io::Result<()> {
        let path = dir.join(name);
        if name.ends_with(".azreview.zip") {
            let bytes = read_capped(&path)?;
            let Some(loaded) = session::load(&bytes).ok().filter(|l| is_open(&l.root) && is_inside(&l.file)) else {
                return Ok(());
            };
            // (what was only spoken is a mark too)
            let marks = Some(loaded.strokes.len() + loaded.notes.len() + loaded.slashes.len()).filter(|n| *n > 0).unwrap_or(loaded.clips.len());
            if marks > 0 {
                let patches = loaded.notes.iter().filter_map(|n| n.talk.patch.clone()).filter(|name| crate::patch::is_name(name)).collect();
                let group = self.group(&loaded.root);
                group.archives.retain(|a| a.name != name);
                group.archives.push(Archive { name: name.to_string(), file: loaded.file, marks, patches, taken_by: Vec::new() });
                group.archives.sort_by(|a, b| a.name.cmp(&b.name));
                group.is_new();
            }
        } else if name.starts_with("progress-") && name.ends_with(".json") {
            let bytes = read_capped(&path)?;
            let root = text_in(&bytes, "root").filter(|r| !is_found(r));
            if let (Some(root), Ok(book)) = (root, progress_store::from_json(&bytes)) {
                let read: Vec<String> = book.iter().map(|(path, _)| path.clone()).filter(|p| is_inside(p)).collect();
                if !read.is_empty() {
                    let group = self.group(&root);
                    group.progress = Some(name.to_string());
                    if group.read != read {
                        group.read = read;
                        group.taken_by.clear();
                    }
                }
            }
        } else if name.ends_with(".azboards.json") {
            let bytes = read_capped(&path)?;
            // (a list of boards has its name from the path without the slash at its end: such a one is found)
            let is_own = |root: &String| is_found(root) || crate::whiteboard_boards::index_name(&crate::whole_path(Path::new(root)).to_string_lossy()) == name;
            let Some((text, root)) = std::str::from_utf8(&bytes).ok().zip(text_in(&bytes, "workspace").filter(|r| !is_own(r))) else {
                return Ok(());
            };
            let Ok((index, _left_out)) = BoardIndex::from_json(text, &root) else {
                return Ok(());
            };
            let mut boards = Vec::new();
            for meta in index.boards().filter(|meta| dir.join(&meta.file).exists()) {
                // (a list of which one board is refused is looked at again as a whole)
                read_capped(&dir.join(&meta.file))?;
                // (every folder had a first board: one with nothing on it is nobody's work)
                let Some(board) = crate::whiteboard_archive::import_file(&dir.join(&meta.file), &LIMITS).ok().filter(|b| !b.data.items.is_empty()) else {
                    continue;
                };
                let cutouts = board.data.items.iter().filter_map(|item| if let Item::Cutout(c) = item { Some(c.source.file.clone()) } else { None });
                let mut files: Vec<String> = cutouts.filter(|f| is_inside(f)).collect();
                files.sort();
                files.dedup();
                boards.push(Board { file: meta.file.clone(), name: meta.name.clone(), created_ms: meta.created_ms, modified_ms: meta.modified_ms, files, taken_by: Vec::new() });
            }
            let group = self.group(&root);
            for board in boards {
                let old = group.boards.iter().position(|b| b.file == board.file);
                if old.is_some_and(|at| group.boards[at].modified_ms == board.modified_ms) {
                    continue;
                }
                if let Some(at) = old {
                    group.boards.remove(at);
                }
                group.boards.push(board);
                group.is_new();
            }
        }
        Ok(())
    }
}

/// The text `key` of a JSON object.
fn text_in(bytes: &[u8], key: &str) -> Option<String> {
    serde_json::from_slice::<serde_json::Value>(bytes).ok()?.get(key)?.as_str().map(str::to_string)
}

/// [`look`] for `folder`: what it took at an earlier start and has not in its own lists of boards and pages is offered to it again.
#[must_use]
pub fn look_for(dir: &Path, folder: &Path) -> Found {
    let mut found = look(dir);
    let here = folder.to_string_lossy();
    let mut changed = false;
    for group in &mut found.groups {
        let (ways, others): (Vec<OnTheWay>, Vec<OnTheWay>) = std::mem::take(&mut group.on_the_way).into_iter().partition(|w| *w.folder == *here);
        group.on_the_way = others;
        if ways.is_empty() {
            continue;
        }
        changed = true;
        let list = read_capped(&dir.join(crate::whiteboard_boards::index_name(&here))).ok().and_then(|bytes| String::from_utf8(bytes).ok());
        let list = list.and_then(|text| BoardIndex::from_json(&text, &here).ok());
        for (from, to) in ways.iter().flat_map(|way| &way.boards) {
            if !list.as_ref().is_some_and(|(index, _)| index.all().any(|b| b.file == *to)) {
                group.boards.iter_mut().filter(|b| b.file == *from).for_each(|b| b.taken_by.retain(|f| **f != *here));
            }
        }
        let book = |name: &str| read_capped(&dir.join(name)).ok().and_then(|bytes| progress_store::from_json(&bytes).ok()).unwrap_or_default();
        let (own, old) = (book(&progress_store::file_name(&here)), group.progress.as_deref().map(book).unwrap_or_default());
        // (every page that was read then is one that was read here)
        let has = |path: &String| {
            let (Some(own), Some(old)) = (own.get(path), old.get(path)) else {
                return false;
            };
            let mut both = own.seen.clone();
            old.seen.ranges().into_iter().for_each(|(first, last)| both.mark_range(first, last));
            both.count() == own.seen.count() && (own.held || !old.held)
        };
        if !group.read.iter().filter(|p| folder.join(p).is_file()).all(has) {
            group.taken_by.retain(|f| **f != *here);
        }
    }
    if changed {
        if let Err(why) = found.write(dir) {
            eprintln!("[AzReview] {FILE}: {why}");
        }
    }
    found
}

/// What `folder` is offered of `found`: the marks of files it has, that it has not taken and that were not turned down here. One group at a time.
/// (That another folder has a copy says nothing: this one may have been moved here, or be a second copy of the repository.)
#[must_use]
pub fn offer(found: &Found, folder: &Path) -> Option<Offer> {
    let here = folder.to_string_lossy();
    let is_free = |taken_by: &[String]| !taken_by.iter().any(|f| *f == here);
    found.groups.iter().filter(|g| may_be(&g.root, folder) && !g.not_of.iter().any(|f| *f == here)).find_map(|g| {
        let archives: Vec<&Archive> = g.archives.iter().filter(|a| is_free(&a.taken_by) && folder.join(&a.file).is_file()).collect();
        let boards: Vec<Board> = g.boards.iter().filter(|b| is_free(&b.taken_by)).cloned().collect();
        let read: Vec<&String> = g.read.iter().filter(|p| folder.join(p).is_file()).collect();
        // (when somebody has them already, nobody is asked about read pages alone, unless one is of a file that only this folder has)
        let taken_with = |path: &String| g.taken_by.iter().any(|f| Path::new(f).join(path).is_file());
        let is_asked = !g.taken_by.iter().any(|f| *f == here) && (g.taken_by.is_empty() || !archives.is_empty() || !boards.is_empty() || !read.iter().all(|p| taken_with(p)));
        let read = if is_asked { read.len() } else { 0 };
        if archives.is_empty() && boards.is_empty() && read == 0 {
            return None;
        }
        Some(Offer {
            root: g.root.clone(),
            marks: archives.iter().map(|a| a.marks).sum(),
            files: archives.iter().map(|a| a.file.clone()).collect(),
            read,
            certain: !is_open(&g.root),
            boards,
        })
    })
}

/// These are not the marks of `folder`: it is not asked again, another one is.
///
/// # Errors
/// What the disk said: it is asked again at the next start.
pub fn turn_down(dir: &Path, root: &str, folder: &Path) -> Result<(), String> {
    let mut found = noted(dir);
    let here = folder.to_string_lossy().into_owned();
    let group = found.group(root);
    if !group.not_of.contains(&here) {
        group.not_of.push(here);
    }
    found.write(dir)
}

/// Writes `path`, whole or not at all.
fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let beside = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = fs::File::create(&beside).and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all())).and_then(|()| fs::rename(&beside, path));
    if written.is_err() {
        let _gone = fs::remove_file(&beside);
    }
    written
}

/// A copy of `from` at `to`. `Ok(false)`: something else is there, and it stays.
fn copy_new(from: &Path, to: &Path) -> io::Result<bool> {
    let bytes = read_capped(from)?;
    match fs::read(to) {
        // (the program ended before it was noted)
        Ok(there) => Ok(there == bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => put(to, &bytes).map(|()| true),
        Err(e) => Err(e),
    }
}

/// Takes over what [`offer`] offered `folder`: a copy of each archive under a name of its own beside the one the file has in this version (both are
/// put together when the file opens, whatever it has by then). `boards` says which board goes to which new file. What was taken is noted, and is
/// not offered here again; what was not is.
#[must_use]
pub fn take(dir: &Path, offer: &Offer, folder: &Path, boards: &[(String, String)]) -> Taken {
    let mut found = noted(dir);
    let here = folder.to_string_lossy().into_owned();
    let mut taken = Taken::default();
    let data_root = dir.parent().unwrap_or(dir);
    let group = found.group(&offer.root);
    let is_here = |taken_by: &[String]| taken_by.iter().any(|f| *f == here);
    let mut patches = Vec::new();
    for archive in group.archives.iter_mut().filter(|a| !is_here(&a.taken_by) && offer.files.contains(&a.file)) {
        let beside = session_io::earlier_key(&session_io::keys_of(folder, &archive.file).1);
        match copy_new(&dir.join(&archive.name), &data_root.join(&beside)) {
            Ok(true) => {
                archive.taken_by.push(here.clone());
                patches.extend(archive.patches.iter().cloned());
                taken.marks += archive.marks;
                taken.files.push(archive.file.clone());
            }
            // (one of another group; it is one with the file's own when the file opens, and there is room at the next start)
            Ok(false) => taken.failed.push(format!("{}: there is one beside it already", archive.file)),
            Err(e) => taken.failed.push(format!("{}: {e}", archive.file)),
        }
    }
    for board in group.boards.iter_mut().filter(|b| !is_here(&b.taken_by) && offer.boards.iter().any(|o| o.file == b.file)) {
        let Some((from, to)) = boards.iter().find(|(from, _)| *from == board.file) else {
            taken.failed.push(format!("{}: there is no room in the list of boards", board.file));
            continue;
        };
        match copy_new(&dir.join(from), &dir.join(to)) {
            Ok(true) => {
                board.taken_by.push(here.clone());
                taken.boards.push(to.clone());
            }
            Ok(false) => taken.failed.push(format!("{to}: there is one of that name")),
            Err(e) => taken.failed.push(format!("{from}: {e}")),
        }
    }
    if !is_here(&group.taken_by) {
        match group.progress.as_ref().map(|name| read_capped(&dir.join(name))) {
            Some(Err(e)) => taken.failed.push(format!("{}: {e}", group.progress.as_deref().unwrap_or_default())),
            read => {
                taken.read = read.and_then(Result::ok);
                group.taken_by.push(here.clone());
            }
        }
    }
    // the window writes its own lists after this: the next start looks whether it has
    let way = boards.iter().filter(|(_, to)| taken.boards.contains(to)).cloned().collect();
    group.on_the_way.push(OnTheWay { folder: here.clone(), boards: way });
    // the patches of the conversations that were resolved (their names have the time in them)
    let of = |root: &str| dir.join(format!("patches-{}", root_hash(root)));
    for name in &patches {
        let from = of(&offer.root).join(name);
        if let Some(Err(e)) = from.exists().then(|| copy_new(&from, &of(&here).join(name))) {
            taken.failed.push(format!("{name}: {e}"));
        }
    }
    if let Err(why) = found.write(dir) {
        taken.failed.push(format!("{FILE}: {why}"));
    }
    taken
}

/// The boards that were copied (`from`, `to`) have no place in the list of `folder` after all, and its read pages went nowhere: the copies go, and
/// it is offered them again.
pub fn give_back(dir: &Path, root: &str, folder: &Path, boards: &[(String, String)]) {
    let mut found = noted(dir);
    let here = folder.to_string_lossy();
    let group = found.group(root);
    for (from, to) in boards {
        group.boards.iter_mut().filter(|b| b.file == *from).for_each(|b| b.taken_by.retain(|f| **f != *here));
        let _gone = fs::remove_file(dir.join(to));
    }
    group.taken_by.retain(|f| **f != *here);
    group.on_the_way.retain(|w| *w.folder != *here);
    if let Err(why) = found.write(dir) {
        eprintln!("[AzReview] {FILE}: {why}");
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
