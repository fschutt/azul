//! The new version takes the place of the old one, and wherever the process stops, a whole version is in place or is put back.
//!
//! The folder of an app:
//!
//! ```text
//! current/                     the installed version
//! prev/                        the one before it that worked, for Revert
//! .azlin-update/next/          a version that is being laid out
//! .azlin-update/replaced/      the installed version while the new one moves in, where two folders cannot change places in one step
//! .azlin-update/old/           on its way out
//! .azlin-update/change         what is being done: from which version to which, and how
//! kept/                        files that a person put into a version that went
//! ```
//!
//! The folder can be one that a person had before. So nothing is touched in it but `.azlin-update`, which is only there while something is
//! done, and versions that carry a file of ours.
//!
//! Every version has a file `version.id` with a word of its own, and `change` names two of them. So [`settle`] never guesses: when
//! `current/` is the new version the change is finished, when it is not it is undone.
//!
//! Three ways, the best one that the system has:
//!
//! 1. Linux and macOS: `current/` and the new folder change places in one step (`renameat2`, `renameatx_np`). There is no moment without
//!    a version.
//! 2. Elsewhere: `current/` moves aside and the new folder takes its name.
//! 3. Windows, while a program of the folder runs: the folder cannot be renamed then, but each file in it can, the running program too.
//!    The files move aside one by one and the new ones take their names.
//!
//! In the second and third way there is a moment without a whole version in `current/`; [`settle`] ends it at the next start of
//! AzWorkspace. Every step on the disk goes through [`Hands`], so a test can stop the process before each of them.

use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use azul_storage::durable::{self, Mode};

use crate::{
    files,
    marks::knows_no_locks,
    refusal::{refuse, Refusal, Why},
    text::Lines,
};

/// The file in a version's folder with its word.
pub const ID: &str = "version.id";

/// The names in a version's folder that no package may use: the word, and what azlin-appkit keeps there.
pub const OURS: [&str; 3] = [ID, "release.json", files::FILE];

/// The folder for everything that is on its way.
const WORK: &str = ".azlin-update";

/// The files that the systems put into any folder.
const OF_THE_SYSTEM: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

const CHANGE: &str = "change";
const CHANGE_KIND: &str = "azlin-app-change";

/// The folder of one app (`<install>/<key>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folders {
    root: PathBuf,
}

impl Folders {
    /// The folder `root`.
    #[must_use]
    pub fn new(root: &Path) -> Folders {
        Folders {
            root: root.to_path_buf(),
        }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The installed version.
    #[must_use]
    pub fn current(&self) -> PathBuf {
        self.root.join("current")
    }

    /// The version before it.
    #[must_use]
    pub fn prev(&self) -> PathBuf {
        self.root.join("prev")
    }

    fn work(&self) -> PathBuf {
        self.root.join(WORK)
    }

    fn next(&self) -> PathBuf {
        self.work().join("next")
    }

    fn replaced(&self) -> PathBuf {
        self.work().join("replaced")
    }

    fn old(&self) -> PathBuf {
        self.work().join("old")
    }

    fn change(&self) -> PathBuf {
        self.work().join(CHANGE)
    }

    fn kept(&self) -> PathBuf {
        self.root.join("kept")
    }
}

/// Whether the folder of a version is one of ours. A person's folder of that name has none of our files.
fn is_ours(version: &Path) -> bool {
    OURS.iter().any(|name| version.join(name).is_file())
}

/// The steps on the disk.
pub trait Hands {
    /// Gives `from` the name `to`, which is free.
    ///
    /// # Errors
    ///
    /// The error of the system.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Lets two folders change places in one step. `false`: the system or the disk cannot.
    ///
    /// # Errors
    ///
    /// The error of the system.
    fn exchange(&self, a: &Path, b: &Path) -> io::Result<bool>;
    /// Removes a file or a folder with everything in it. One that is not there is fine.
    ///
    /// # Errors
    ///
    /// The error of the system.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Writes a small file whole.
    ///
    /// # Errors
    ///
    /// The error of the system.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
    /// Makes a folder and the ones above it.
    ///
    /// # Errors
    ///
    /// The error of the system.
    fn make_folder(&self, path: &Path) -> io::Result<()>;
    /// Brings the names in a folder and below it to the disk. The files themselves were synced when they were written.
    fn sync(&self, folder: &Path);
    /// Whether the files of a folder that cannot be renamed are moved one by one.
    fn moves_files(&self) -> bool {
        cfg!(windows)
    }
}

/// The real disk.
#[derive(Clone, Copy, Debug, Default)]
pub struct Disk;

impl Hands for Disk {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)?;
        sync_folder(to.parent());
        if from.parent() != to.parent() {
            sync_folder(from.parent());
        }
        Ok(())
    }

    fn exchange(&self, a: &Path, b: &Path) -> io::Result<bool> {
        let exchanged = exchange(a, b)?;
        if exchanged {
            sync_folder(a.parent());
            sync_folder(b.parent());
        }
        Ok(exchanged)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        let removed = match std::fs::symlink_metadata(path) {
            Err(e) => Err(e),
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
        };
        match removed {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        durable::replace(path, bytes, Mode::Private)
    }

    fn make_folder(&self, path: &Path) -> io::Result<()> {
        durable::create_private_dirs(path)
    }

    fn sync(&self, folder: &Path) {
        #[cfg(unix)]
        if let Ok(entries) = std::fs::read_dir(folder) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    self.sync(&entry.path());
                }
            }
        }
        sync_folder(Some(folder));
    }
}

/// The names of a folder reach the disk before the next step. A system that cannot sync a folder orders its renames itself.
fn sync_folder(folder: Option<&Path>) {
    #[cfg(unix)]
    if let Some(folder) = folder {
        // collapse-ok: a file system without folder sync (some network disks) still renames in order
        let _ = std::fs::File::open(folder).and_then(|f| f.sync_all());
    }
    #[cfg(not(unix))]
    let _ = folder;
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(a: &Path, b: &Path) -> io::Result<bool> {
    use rustix::{
        fs::{renameat_with, RenameFlags, CWD},
        io::Errno,
    };
    match renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE) {
        Ok(()) => Ok(true),
        // An old kernel, or a disk that does not know it (NFS, FAT, some FUSE volumes).
        Err(e) if [Errno::NOSYS, Errno::INVAL, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {
            Ok(false)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exchange(_: &Path, _: &Path) -> io::Result<bool> {
    Ok(false)
}

/// How the versions change places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Folders are renamed.
    Folders,
    /// The files of the installed version move to `replaced/`.
    FilesOut,
    /// The files of the new version move to `current/`.
    FilesIn,
}

impl Way {
    const fn word(self) -> &'static str {
        match self {
            Way::Folders => "folders",
            Way::FilesOut => "files-out",
            Way::FilesIn => "files-in",
        }
    }
}

/// The file `change`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    way: Way,
    /// The word of the new version.
    to: String,
    /// The word of the installed one; `-` when there is none.
    from: String,
    /// The folder the new version comes from: `next` for an update, `prev` for a revert. After an update the installed version is kept,
    /// after a revert it goes.
    out_of: Origin,
    /// Says what becomes of the installed version after an update.
    installed: Installed,
}

/// What becomes of the installed version when a new one takes its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// It is the one that Revert goes back to.
    Kept,
    /// It goes, because it never worked. The one before it stays the one that Revert goes back to; without one it is kept.
    Goes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Origin {
    Next,
    Prev,
}

const NONE: &str = "-";

impl Change {
    fn text(&self) -> String {
        let origin = match self.out_of {
            Origin::Next => "next",
            Origin::Prev => "prev",
        };
        let installed = match self.installed {
            Installed::Kept => "",
            Installed::Goes => "installed goes\n",
        };
        format!(
            "{CHANGE_KIND} 1\nway {}\nto {}\nfrom {}\nout-of {origin}\n{installed}",
            self.way.word(),
            self.to,
            self.from
        )
    }

    fn parse(text: &str) -> Option<Change> {
        let mut lines = Lines::open(text, CHANGE_KIND).ok()?;
        let way = match lines.take("way").ok()? {
            "folders" => Way::Folders,
            "files-out" => Way::FilesOut,
            "files-in" => Way::FilesIn,
            _ => return None,
        };
        let to = lines.take("to").ok()?.to_string();
        let from = lines.take("from").ok()?.to_string();
        let out_of = match lines.take("out-of").ok()? {
            "next" => Origin::Next,
            "prev" => Origin::Prev,
            _ => return None,
        };
        let installed = match lines.take_if("installed") {
            None => Installed::Kept,
            Some("goes") => Installed::Goes,
            Some(_) => return None,
        };
        lines.end().ok()?;
        Some(Change {
            way,
            to,
            from,
            out_of,
            installed,
        })
    }

    fn folder(&self, at: &Folders) -> PathBuf {
        match self.out_of {
            Origin::Next => at.next(),
            Origin::Prev => at.prev(),
        }
    }
}

/// A word that no other version on this computer has.
fn new_id() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!(
        "{nanos:x}-{:x}-{:x}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A small file, `None` when it is not there. Any other trouble is an error: what cannot be read now may say later that a version is needed.
fn read_text(path: &Path) -> io::Result<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(String::from_utf8_lossy(&bytes).into_owned())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The word of the version in `folder`; `None` when the folder is not there or has none.
fn id_of(folder: &Path) -> io::Result<Option<String>> {
    let text = read_text(&folder.join(ID))?.unwrap_or_default();
    let id = text.trim();
    Ok((!id.is_empty() && id.len() <= 80).then(|| id.to_string()))
}

/// Whether the version in `folder` has the word `id`.
fn has_id(folder: &Path, id: &str) -> io::Result<bool> {
    Ok(id_of(folder)?.as_deref() == Some(id))
}

/// A step in a folder that was written to before did not work. So "denied" does not mean the folder: Windows says it for a program that runs.
fn held(folder: &Path, e: &io::Error) -> Refusal {
    if e.kind() == io::ErrorKind::PermissionDenied {
        return Refusal::new(Why::InUse, format!("{}: {e}", folder.display()));
    }
    Refusal::disk(folder, e, Why::InUse)
}

/// The word of the version in `folder`, given to it when it has none (it was installed before there were words).
fn give_id(hands: &dyn Hands, folder: &Path) -> Result<String, Refusal> {
    if let Some(id) = id_of(folder).map_err(|e| held(folder, &e))? {
        return Ok(id);
    }
    let id = new_id();
    hands
        .write(&folder.join(ID), id.as_bytes())
        .map_err(|e| Refusal::disk(folder, &e, Why::NotWritable))?;
    Ok(id)
}

/// Every file below `folder`, relative to it, the word last: a version is whole when its word is there.
fn files_below(folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut open = vec![PathBuf::new()];
    while let Some(below) = open.pop() {
        let entries = match std::fs::read_dir(folder.join(&below)) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry in entries {
            let entry = entry?;
            let path = below.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                open.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort_by_key(|path| (path.as_os_str() == ID, path.clone()));
    Ok(found)
}

/// Moves every file of `from` to the same place in `to`. A file that is there already was moved before the process stopped.
fn move_files(hands: &dyn Hands, from: &Path, to: &Path) -> io::Result<()> {
    for path in files_below(from)? {
        let target = to.join(&path);
        if let Some(folder) = target.parent() {
            if !folder.is_dir() {
                hands.make_folder(folder)?;
            }
        }
        hands.rename(&from.join(&path), &target)?;
    }
    Ok(())
}

/// What [`settle`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    /// No change was on its way.
    Nothing,
    /// The new version is in place.
    Finished,
    /// The version from before is in place.
    Undone,
}

/// Finishes or undoes what a process that stopped left behind, and removes what is left over. A folder without `.azlin-update` is left alone.
///
/// # Errors
///
/// A step on the disk failed. When a version could be put in place it is in place: the error is about what is left over, and the next call
/// goes on with it. [`Why::Record`]: it cannot be told which files belong together. Nothing is removed then.
pub fn settle(hands: &dyn Hands, at: &Folders) -> Result<Settled, Refusal> {
    if !at.work().is_dir() {
        return Ok(Settled::Nothing);
    }
    let failed = |e: io::Error| held(at.root(), &e);
    let unclear = |what: &str| refuse(Why::Record, format!("{}: {what}", at.work().display()));
    let Some(text) = read_text(&at.change()).map_err(failed)? else {
        put_back(hands, at, None).map_err(failed)?;
        if at.replaced().exists() {
            return unclear("two versions, and nothing says which one counts");
        }
        clear(hands, at).map_err(failed)?;
        return Ok(Settled::Nothing);
    };
    let Some(change) = Change::parse(&text) else {
        // One of a later version, or damaged. While nothing was moved aside, what is in place is whole.
        if at.replaced().exists() {
            return unclear("a change that this version does not know is on its way");
        }
        clear(hands, at).map_err(failed)?;
        return Ok(Settled::Undone);
    };
    match change.way {
        Way::Folders => {}
        Way::FilesOut => move_files(hands, &at.replaced(), &at.current()).map_err(failed)?,
        Way::FilesIn => move_files(hands, &change.folder(at), &at.current()).map_err(failed)?,
    }
    if has_id(&at.current(), &change.to).map_err(failed)? {
        finish(hands, at, &change).map_err(failed)?;
        return Ok(Settled::Finished);
    }
    put_back(hands, at, Some(&change)).map_err(failed)?;
    let now = id_of(&at.current()).map_err(failed)?;
    let whole = change.from == NONE
        || now.as_deref() == Some(change.from.as_str())
        // folders move whole: a version with another word was put there by somebody
        || (change.way == Way::Folders && now.is_some());
    if !whole {
        return unclear("the installed version is not whole");
    }
    clear(hands, at).map_err(failed)?;
    Ok(Settled::Undone)
}

/// `current/` is the new version: the one from before becomes `prev/` after an update. It goes after a revert, and when it never worked.
fn finish(hands: &dyn Hands, at: &Folders, change: &Change) -> io::Result<()> {
    if change.out_of == Origin::Prev && change.way == Way::FilesIn {
        // its files are in current/, the empty folders are left
        hands.remove(&at.prev())?;
    }
    let mut left = None;
    for folder in [at.next(), at.replaced(), at.prev()] {
        if has_id(&folder, &change.from)? {
            left = Some(folder);
            break;
        }
    }
    if let Some(left) = left {
        match (change.out_of, change.installed) {
            (Origin::Next, Installed::Kept) if left != at.prev() => {
                if at.prev().exists() {
                    remove_version(hands, at, &at.old())?;
                    hands.rename(&at.prev(), &at.old())?;
                }
                hands.rename(&left, &at.prev())?;
            }
            (Origin::Next, Installed::Kept) => {}
            (Origin::Next, Installed::Goes) | (Origin::Prev, Installed::Goes | Installed::Kept) => {
                remove_version(hands, at, &at.old())?;
                hands.rename(&left, &at.old())?;
            }
        }
    }
    clear(hands, at)
}

/// `current/` is missing: the version that was moved aside comes back.
fn put_back(hands: &dyn Hands, at: &Folders, change: Option<&Change>) -> io::Result<()> {
    if at.current().exists() {
        return Ok(());
    }
    for folder in [at.replaced(), at.next()] {
        let is_it = match change {
            Some(change) => has_id(&folder, &change.from)?,
            None => folder == at.replaced() && folder.is_dir(),
        };
        if is_it {
            return hands.rename(&folder, &at.current());
        }
    }
    Ok(())
}

/// Removes everything that is on its way, `change` after the versions that it names.
fn clear(hands: &dyn Hands, at: &Folders) -> io::Result<()> {
    remove_version(hands, at, &at.old())?;
    hands.remove(&at.next())?;
    hands.remove(&at.replaced())?;
    hands.remove(&at.change())?;
    hands.remove(&at.work())
}

/// Removes a version. Files that a person put into it move to `kept/` first: the record of the version (`files.sha384`) says which are ours.
fn remove_version(hands: &dyn Hands, at: &Folders, folder: &Path) -> io::Result<()> {
    let record =
        read_text(&folder.join(files::FILE))?.and_then(|text| files::read_record(&text).ok());
    if let Some(record) = record {
        for path in files_below(folder)? {
            let name = path.file_name().unwrap_or_default();
            let ours = OURS.iter().any(|ours| path == Path::new(ours))
                || record.iter().any(|entry| path == Path::new(&entry.path));
            if ours || OF_THE_SYSTEM.iter().any(|known| name == *known) {
                continue;
            }
            let target = free_name(&at.kept().join(&path));
            if let Some(parent) = target.parent() {
                hands.make_folder(parent)?;
            }
            hands.rename(&folder.join(&path), &target)?;
        }
    }
    hands.remove(folder)
}

/// `path`, or with a number behind its name when that is taken.
fn free_name(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut free = path.to_path_buf();
    let mut number = 1u32;
    while free.symlink_metadata().is_ok() {
        number = number.saturating_add(1);
        free = path.with_file_name(format!("{name} {number}"));
    }
    free
}

/// Removes the versions of an app and what is on its way, and nothing else in the folder. For the uninstall.
///
/// # Errors
///
/// [`Why::InUse`] when the app is open: what is left can be removed later.
pub fn remove_all(hands: &dyn Hands, at: &Folders) -> Result<(), Refusal> {
    // collapse-ok: a change that cannot be finished is no reason to keep the app; everything of it goes below
    let _ = settle(hands, at);
    let failed = |e: io::Error| held(at.root(), &e);
    for version in [at.current(), at.prev()] {
        if is_ours(&version) {
            // Aside first: that is refused as a whole while the app is open, and then nothing of it is gone.
            make_work(at)?;
            remove_version(hands, at, &at.old())
                .and_then(|()| hands.rename(&version, &at.old()))
                .and_then(|()| remove_version(hands, at, &at.old()))
                .map_err(failed)?;
        }
    }
    for left in [at.old(), at.next(), at.replaced()] {
        remove_version(hands, at, &left).map_err(failed)?;
    }
    hands.remove(&at.work()).map_err(failed)
}

/// Installs a version: `lay_out` fills the new folder it is given, and then the version takes the place of the installed one, which becomes
/// the one that Revert goes back to.
///
/// # Errors
///
/// Why it was not installed. The version from before is in place then, and the one before it too.
pub fn put(
    hands: &dyn Hands,
    at: &Folders,
    lay_out: &mut dyn FnMut(&Path) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    put_over(hands, at, Installed::Kept, lay_out)
}

/// Like [`put`]. `installed` says what becomes of the installed version.
///
/// # Errors
///
/// As [`put`].
pub fn put_over(
    hands: &dyn Hands,
    at: &Folders,
    installed: Installed,
    lay_out: &mut dyn FnMut(&Path) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    durable::create_private_dirs(at.root())
        .map_err(|e| Refusal::disk(at.root(), &e, Why::NotWritable))?;
    settle(hands, at)?;
    for version in [at.current(), at.prev()] {
        if version.symlink_metadata().is_ok() && !is_ours(&version) {
            return refuse(
                Why::NotWritable,
                format!(
                    "{} is there and is no version of an Azlin app",
                    version.display()
                ),
            );
        }
    }
    make_work(at)?;
    let next = at.next();
    let laid_out = lay_out(&next).and_then(|()| {
        hands.sync(&next);
        give_id(hands, &next)
    });
    if let Err(refusal) = laid_out {
        // collapse-ok: the reason is the refusal; what is left of the folder goes with the next settle
        let _ = hands.remove(&at.work());
        return Err(refusal);
    }
    let installed = if is_ours(&at.prev()) {
        installed
    } else {
        Installed::Kept
    };
    change_places(hands, at, Origin::Next, installed)
}

/// Goes back to the version before. The one that is left goes: there is nothing to go forward to.
///
/// # Errors
///
/// [`Why::NoPrevious`], or why the versions could not change places; the installed one is in place then.
pub fn back(hands: &dyn Hands, at: &Folders) -> Result<(), Refusal> {
    settle(hands, at)?;
    if !is_ours(&at.prev()) {
        return refuse(
            Why::NoPrevious,
            format!("{} is not there", at.prev().display()),
        );
    }
    make_work(at)?;
    change_places(hands, at, Origin::Prev, Installed::Goes)
}

fn make_work(at: &Folders) -> Result<(), Refusal> {
    durable::create_private_dirs(&at.work())
        .map_err(|e| Refusal::disk(at.root(), &e, Why::NotWritable))
}

fn change_places(
    hands: &dyn Hands,
    at: &Folders,
    out_of: Origin,
    installed: Installed,
) -> Result<(), Refusal> {
    let mut change = Change {
        way: Way::Folders,
        to: String::new(),
        from: NONE.to_string(),
        out_of,
        installed,
    };
    let incoming = change.folder(at);
    change.to = give_id(hands, &incoming)?;
    if at.current().exists() {
        change.from = give_id(hands, &at.current())?;
    }
    let moved = hands
        .write(&at.change(), change.text().as_bytes())
        .and_then(|()| move_in(hands, at, &mut change, &incoming));
    let mut settled = settle(hands, at);
    if settled.is_err()
        && change.way == Way::FilesIn
        && matches!(has_id(&at.current(), &change.to), Ok(false))
    {
        // A new file cannot take its place, now and a second time. The new files go back out, and the old ones to where they were.
        change.way = Way::FilesOut;
        let out = move_files(hands, &at.current(), &incoming)
            .and_then(|()| hands.write(&at.change(), change.text().as_bytes()));
        if out.is_ok() {
            settled = settle(hands, at);
        }
    }
    match moved {
        // What is left over now (a program that still runs out of its old folder) goes with the next settle.
        Ok(()) => Ok(()),
        Err(e) => match settled {
            Ok(Settled::Finished) => Ok(()),
            _ => Err(held(&at.current(), &e)),
        },
    }
}

fn move_in(
    hands: &dyn Hands,
    at: &Folders,
    change: &mut Change,
    incoming: &Path,
) -> io::Result<()> {
    if change.from == NONE {
        return hands.rename(incoming, &at.current());
    }
    if hands.exchange(incoming, &at.current())? {
        return Ok(());
    }
    match hands.rename(&at.current(), &at.replaced()) {
        Ok(()) => return hands.rename(incoming, &at.current()),
        Err(e) if !hands.moves_files() => return Err(e),
        Err(_) => {}
    }
    change.way = Way::FilesOut;
    hands.write(&at.change(), change.text().as_bytes())?;
    move_files(hands, &at.current(), &at.replaced())?;
    change.way = Way::FilesIn;
    hands.write(&at.change(), change.text().as_bytes())?;
    move_files(hands, incoming, &at.current())
}

/// How long a lock is asked for before it counts as taken. A lock that was let go can stay for a moment: a program that this one starts holds
/// all its open files, the lock too, until it runs its own code.
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(500);

/// The lock of an app while something is installed, reverted or removed. AzWorkspace may run twice, and an app asks for its own update.
pub struct Lock {
    _file: std::fs::File,
}

impl Lock {
    /// Takes the lock `path`: a file outside the folders that an uninstall removes.
    ///
    /// # Errors
    ///
    /// [`Why::Busy`] when somebody has it.
    pub fn take(path: &Path) -> Result<Lock, Refusal> {
        let folder = path.parent().unwrap_or(path);
        durable::create_private_dirs(folder)
            .map_err(|e| Refusal::disk(folder, &e, Why::NotWritable))?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(|e| Refusal::disk(path, &e, Why::NotWritable))?;
        let end = std::time::Instant::now() + PATIENCE;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Lock { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) if std::time::Instant::now() < end => {
                    std::thread::sleep(PATIENCE / 50);
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return refuse(Why::Busy, format!("{} is taken", path.display()));
                }
                // A disk without locks: nothing holds two at once apart there, as for every other program on it.
                Err(std::fs::TryLockError::Error(e)) if knows_no_locks(&e) => {
                    return Ok(Lock { _file: file });
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(Refusal::disk(path, &e, Why::NotWritable));
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "swap_test.rs"]
mod tests;
