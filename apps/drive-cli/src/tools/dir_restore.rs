//! `azdrive restore dir <set|object> [--at TIME] [--to PATH]`: a folder backup becomes a folder again.
//!
//! * The folder is made beside the target under a name of its own. Every file is compared with the
//!   SHA-256 of the sealed list, then modes, owners and times are set, and only then the folder takes
//!   the target's name. A restore that fails leaves the target as it was.
//! * A target that is there is refused (73). With `--force` it is renamed first and stays beside the
//!   new one: nothing is deleted.
//! * Files and folders are made first and links last, so no write goes through a link of the backup.
//! * Everyone who has the public key can make a backup. So the path in the list is only shown, `--to`
//!   says where the folder goes, and a set-user-id bit comes back only with `--setuid`. For the same reason the settings
//!   and hooks of a git repository come beside it, under names that git does not read. `--with-hooks` puts them in place.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File, FileTimes, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use azlin_drop::DropSecret;
use azlin_foreign_folder::{
    carried::CONFIG_BYTES,
    restored::{self, Aside, Part},
};
use azul_storage::{
    beneath::{InnerLink, Rel},
    key::last_segment,
    verbs::{
        retention::{self, parse_name},
        stream::{open_stream, Checked},
        Control,
    },
    Drive,
};
use serde_json::json;

use super::{
    backup,
    dir_backup::KIND,
    dir_list::{check, Commands, Entry, Kind, ListParser, Listing, Name},
    dir_pack::{replay, Nothing, Replayed, Take},
    dir_scan::{accounts, identity, os_path, path_of},
    exit::{self, from_ops, Failure},
    keys, perm, plain, session, shown_path, status, timefmt, Ctx,
};

static WHAT: &str = "restore dir";

/// The list of a folder backup, checked, and what its sealed record says.
pub(super) struct Opened {
    pub list: Listing,
    /// Where the set is on the drive.
    pub base: String,
    pub created: u64,
    pub host: String,
}

/// Which read of the list this is.
pub(super) enum ListFrom<'a> {
    /// The only one, of the object with this name.
    Only(&'a str),
    /// One after a check: only the list that was checked is taken.
    Again(&'a Checked),
}

/// Reads and checks the list of a folder backup.
///
/// # Errors
///
/// 65 for a list that is damaged or not of the name it is under, 64 for another kind of backup, and
/// what the drive answers.
pub(super) fn open_list(drive: &dyn Drive, from: &ListFrom<'_>, secret: &DropSecret, what: &str) -> Result<Opened, Failure> {
    let broken = |why: &str| Failure::new(exit::INTEGRITY, "integrity", format!("{what}: the list of the backup is not usable: {why}"));
    let mut parser = ListParser::default();
    let got = match from {
        ListFrom::Only(key) => open_stream(drive, key, &mut parser, secret, &Control::none()),
        ListFrom::Again(checked) => checked.read(drive, &mut parser, secret, &Control::none()),
    }
    .map_err(|e| from_ops(&e, what))?;
    let (path, meta) = (got.path, got.meta);
    if meta.kind != KIND {
        return Err(Failure::usage(format!("{what}: this is a \"{}\" backup of {}, not a folder. Try: azdrive restore db", meta.kind, meta.engine)));
    }
    let Some(name) = parse_name(&path) else {
        return Err(Failure::usage(format!("{what}: a backup is named <set>/<UTC time>.dir.azb")));
    };
    if last_segment(&name.set) != meta.set || name.created != meta.created {
        return Err(broken(&format!("it was made for the set {} at {} UTC and is under another name", meta.set, timefmt::utc(meta.created))));
    }
    let list = parser.finish().map_err(|why| broken(&why))?;
    check(&list).map_err(|why| broken(&why))?;
    Ok(Opened {
        list,
        base: name.set,
        created: meta.created,
        host: meta.host,
    })
}

/// Reads every pack of a folder backup and compares every file.
///
/// # Errors
///
/// What [`open_list`] and [`replay`] say; content that does not check out is in the report.
pub(super) fn verify_content(drive: &dyn Drive, checked: &Checked, secret: &DropSecret, what: &str) -> Result<(Opened, Replayed), Failure> {
    let opened = open_list(drive, &ListFrom::Again(checked), secret, what)?;
    let report = replay(drive, &opened.base, secret, &opened.list, &mut Nothing, false, what)?;
    Ok((opened, report))
}

/// A folder that is made beside its target. It is removed when it does not get there.
///
/// The one who owns the folder around it can put something else in its place at any time. So
/// everything in it is reached through a path that leads to the folder we made, whatever its name
/// leads to now ([`path_without_name`]).
pub(super) struct Beside {
    path: PathBuf,
    /// Where the files are written.
    pub base: PathBuf,
    /// The folder that we made, open: no other one gets its number while this is so.
    handle: Option<File>,
    done: bool,
}

impl Beside {
    /// Makes the folder, which is not there yet, with mode 0700.
    pub(super) fn make(path: PathBuf, what: &str) -> Result<Beside, Failure> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path).map_err(|e| no_room(&e, &path, what))?;
        let mut made = Beside {
            base: path.clone(),
            path,
            handle: None,
            done: false,
        };
        #[cfg(unix)]
        made.hold(what)?;
        #[cfg(not(unix))]
        let _ = &mut made;
        Ok(made)
    }

    #[cfg(unix)]
    fn hold(&mut self, what: &str) -> Result<(), Failure> {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
        let opened = OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(&self.path).and_then(|f| Ok((f.metadata()?, f)));
        let ours = |meta: &fs::Metadata| meta.mode() & 0o7777 == 0o700 && meta.uid() == azul_storage::scratch::user_number();
        match opened {
            Ok((meta, file)) if ours(&meta) => {
                let same = |path: &PathBuf| fs::symlink_metadata(path).is_ok_and(|m| identity(&m) == identity(&meta));
                if let Some(base) = path_without_name(&file, &meta).filter(same) {
                    self.base = base;
                }
                self.handle = Some(file);
                Ok(())
            }
            _ => {
                // It is not the folder we made, so it is not ours to remove either.
                self.done = true;
                Err(replaced(&self.path, what))
            }
        }
    }

    /// Whether the name still leads to the folder we made.
    fn in_place(&self) -> bool {
        let Some(handle) = &self.handle else { return true };
        let (here, ours) = (fs::symlink_metadata(&self.path), handle.metadata());
        here.is_ok_and(|here| ours.is_ok_and(|ours| identity(&here) == identity(&ours)))
    }

    /// Gives the folder its final name.
    fn rename(&mut self, target: &Path, what: &str) -> Result<(), Failure> {
        if !self.in_place() {
            return Err(replaced(&self.path, what));
        }
        fs::rename(&self.path, target).map_err(|e| Failure::io(&target.display().to_string(), &e))?;
        self.done = true;
        Ok(())
    }
}

/// A path to the open folder `dir` that goes on leading to it when the folder is renamed: the handle on Linux, the numbers of the disk and of the
/// folder on a Mac. Some disks have no such path there, a USB stick with FAT or a network share for example. The folder is then reached by its name. On a
/// share, another user who can write to the folder above it can swap it meanwhile; `in_place` finds that at the end, before the folder gets its final name.
#[cfg(unix)]
fn path_without_name(dir: &File, meta: &fs::Metadata) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        Some(PathBuf::from(format!("/proc/self/fd/{}/.", std::os::fd::AsRawFd::as_raw_fd(dir))))
    } else if cfg!(target_os = "macos") {
        let (disk, number) = identity(meta);
        Some(PathBuf::from(format!("/.vol/{disk}/{number}")))
    } else {
        None
    }
}

fn replaced(path: &Path, what: &str) -> Failure {
    Failure::new(exit::CANNOT_CREATE, "replaced", format!("{what}: somebody put something else in the place of {} while it was made", shown_path(path)))
}

/// Makes every folder below `base` one that may be changed, so that it can be removed.
fn open_up(base: &Path) {
    let mut stack = vec![base.to_path_buf()];
    while let Some(dir) = stack.pop() {
        set_mode(&dir, 0o700);
        for item in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if item.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(item.path());
            }
        }
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        if !self.done && self.in_place() && fs::remove_dir_all(&self.path).is_err() {
            open_up(&self.base);
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).is_ok()
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> bool {
    true
}

#[cfg(unix)]
fn owner_of(meta: &fs::Metadata) -> (u32, u32) {
    use std::os::unix::fs::MetadataExt;
    (meta.uid(), meta.gid())
}

#[cfg(unix)]
fn give(path: &Path, uid: u32, gid: u32) -> bool {
    std::os::unix::fs::lchown(path, Some(uid), Some(gid)).is_ok()
}

#[cfg(unix)]
fn make_link(to: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, at)
}

#[cfg(not(unix))]
fn make_link(_to: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

fn new_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Writes the content of the files into the folder.
struct Files<'a> {
    places: &'a Places<'a>,
    entries: &'a [Entry],
    /// The file that was written to last. A file can go on in a later pack, after others.
    open: Option<(usize, File)>,
    made: HashSet<usize>,
}

impl Take for Files<'_> {
    fn data(&mut self, at: usize, bytes: &[u8]) -> io::Result<()> {
        if self.open.as_ref().is_none_or(|(open, _)| *open != at) {
            self.open = None;
            let Some(entry) = self.entries.get(at) else {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            };
            let path = self.places.of(&entry.path);
            let file = if self.made.insert(at) { new_file(&path)? } else { OpenOptions::new().append(true).open(&path)? };
            self.open = Some((at, file));
        }
        match self.open.as_mut() {
            Some((_, file)) => file.write_all(bytes),
            None => Ok(()),
        }
    }
}

/// Where the settings and hooks of the git repositories of a backup go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Hooks {
    /// Beside the repository, as `hooks.restored` and `config.restored`: git starts none of the programs in them.
    #[default]
    Beside,
    InPlace,
}

/// Where each thing of a backup goes in the new folder.
struct Places<'a> {
    root: &'a Path,
    aside: Vec<Aside<'a>>,
    /// The new last name, by the whole old one.
    names: HashMap<Vec<u8>, String>,
}

impl<'a> Places<'a> {
    fn new(root: &'a Path, entries: &'a [Entry], hooks: Hooks) -> Places<'a> {
        let aside = match hooks {
            Hooks::Beside => restored::aside(entries.iter().map(|e| e.path.0.as_slice())),
            Hooks::InPlace => Vec::new(),
        };
        let old = |one: &Aside<'_>| entries.get(one.at).map(|entry| (entry.path.0.clone(), one.name.clone()));
        let names = aside.iter().filter_map(old).collect();
        Places { root, aside, names }
    }

    /// The name in the new folder. What lies in a folder with another name goes with it.
    fn named(&self, name: &Name) -> Name {
        if self.names.is_empty() {
            return name.clone();
        }
        let (mut old, mut new) = (Name(Vec::new()), Name(Vec::new()));
        for part in name.0.split(|b| *b == b'/') {
            old = old.join(part);
            new = new.join(self.names.get(&old.0).map_or(part, String::as_bytes));
        }
        new
    }

    fn of(&self, name: &Name) -> PathBuf {
        path_of(self.root, &self.named(name))
    }
}

/// How the files are given back.
#[derive(Default)]
pub(super) struct How {
    /// Keep the set-user-id and set-group-id bits of programs.
    pub setuid: bool,
    pub hooks: Hooks,
    /// The numbers of this computer for the numbers of the backup, where the name has another one.
    pub users: HashMap<u32, u32>,
    pub groups: HashMap<u32, u32>,
}

/// The numbers here for the numbers there, by the names behind them, and the names that this
/// computer does not have.
fn renumber(there: &BTreeMap<u32, String>, here: &BTreeMap<u32, String>) -> (HashMap<u32, u32>, Vec<String>) {
    let by_name: HashMap<&str, u32> = here.iter().map(|(id, name)| (name.as_str(), *id)).collect();
    let mut numbers = HashMap::new();
    let mut unknown = Vec::new();
    for (id, name) in there {
        match by_name.get(name.as_str()) {
            Some(own) => {
                numbers.insert(*id, *own);
            }
            None => unknown.push(plain(name)),
        }
    }
    (numbers, unknown)
}

/// What could not be set on the restored files: a restore goes on without it and says so.
#[derive(Debug, Default)]
pub(super) struct Lacks {
    /// Programs that came back without their set-user-id or set-group-id bit.
    pub setuid: u64,
    /// Files and folders that belong to this user and not to the one of the backup.
    pub owners: u64,
    /// Files and folders whose mode or time could not be set.
    pub others: Vec<String>,
    /// Links of the backup that this disk does not take, so they are missing.
    pub links_missing: Vec<String>,
    /// Links that are there as in the backup and lead out of the folder, or can when others are followed first: `name -> place`.
    /// A backup of `/etc` has many of them. In one that a stranger made, such a link can show a program a file of this computer.
    pub links_out: Vec<String>,
    /// The settings, the hooks and the rebases under way of git repositories, with the names that they have now: `shop.git/hooks.restored`.
    pub beside: Vec<String>,
    /// The repositories that git opens only with their own settings, because nobody here knows how their data is kept: `name: why`.
    pub closed: Vec<String>,
}

/// Whether a link stays in the folder, whatever the other links in it are.
fn stays_inside(entry: &Entry, to: &Name) -> bool {
    Rel::parse(os_path(&entry.path)).is_ok_and(|at| InnerLink::read(&at, os_path(to)).is_ok())
}

fn time_of(entry: &Entry) -> Option<SystemTime> {
    let whole = Duration::from_secs(entry.mtime.unsigned_abs());
    let start = if entry.mtime < 0 { UNIX_EPOCH.checked_sub(whole) } else { UNIX_EPOCH.checked_add(whole) };
    start?.checked_add(Duration::from_nanos(u64::from(entry.mtime_nanos)))
}

/// Gives a file or a folder its owner, its mode and its time, in this order: a change of the owner
/// takes the set-user-id bit away, and a change of the mode must not lock us out of the time.
fn finish_one(path: &Path, entry: &Entry, how: &How, lacks: &mut Lacks) {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut keep = how.setuid;
    #[cfg(unix)]
    if !give_back(path, entry, how) {
        lacks.owners += 1;
        // The program would run as this user, who is not the one it was made for.
        keep = false;
    }
    let mut mode = entry.mode & 0o7777;
    if entry.kind != Kind::Folder && mode & 0o6000 != 0 && !keep {
        mode &= 0o1777;
        lacks.setuid += 1;
    }
    let timed = time_of(entry).is_none_or(|at| File::open(path).and_then(|f| f.set_times(FileTimes::new().set_modified(at))).is_ok());
    if !set_mode(path, mode) || !timed {
        lacks.others.push(entry.path.shown());
    }
}

/// Gives something to its owner of the backup. `false` when it belongs to somebody else.
#[cfg(unix)]
fn give_back(path: &Path, entry: &Entry, how: &How) -> bool {
    let uid = how.users.get(&entry.uid).copied().unwrap_or(entry.uid);
    let gid = how.groups.get(&entry.gid).copied().unwrap_or(entry.gid);
    fs::symlink_metadata(path).is_ok_and(|m| owner_of(&m) == (uid, gid)) || give(path, uid, gid)
}

fn no_room(e: &io::Error, path: &Path, what: &str) -> Failure {
    let code = if e.kind() == io::ErrorKind::StorageFull { "disk-full" } else { "io" };
    Failure::new(exit::IO, code, format!("{what}: {}: {e}", shown_path(path)))
}

/// Makes the links of a backup with `make`. One that the disk does not take is noted as missing.
fn make_links(entries: &[Entry], places: &Places<'_>, how: &How, lacks: &mut Lacks, make: fn(&Path, &Path) -> io::Result<()>) {
    for entry in entries.iter().filter(|e| e.kind == Kind::Link) {
        let path = places.of(&entry.path);
        let Some(to) = entry.link.as_ref().filter(|to| make(&os_path(to), &path).is_ok()) else {
            lacks.links_missing.push(entry.path.shown());
            continue;
        };
        if !stays_inside(entry, to) {
            lacks.links_out.push(format!("{} -> {}", entry.path.shown(), to.shown()));
        }
        #[cfg(unix)]
        if !give_back(&path, entry, how) {
            lacks.owners += 1;
        }
        #[cfg(not(unix))]
        let _ = how;
    }
}

/// The settings of a repository, which lie beside it at `path` now.
fn settings_at(path: &Path, kind: Kind) -> Result<Vec<u8>, String> {
    match kind {
        Kind::File | Kind::Same => {
            let mut text = Vec::new();
            // one byte more shows that there is more
            let read = File::open(path).and_then(|file| file.take(CONFIG_BYTES as u64 + 1).read_to_end(&mut text));
            read.map(|_| text).map_err(|e| format!("its config cannot be read: {e}"))
        }
        Kind::Link | Kind::Folder => Err("its config is no file".to_string()),
        Kind::Unread => Err("its config could not be read when the backup was made, so take it from where the repository was".to_string()),
    }
}

/// Gives each repository whose settings lie beside it a `config` of ours, so that git can read its data.
fn make_settings(entries: &[Entry], places: &Places<'_>, how: &How, lacks: &mut Lacks, what: &str) -> Result<(), Failure> {
    let config = |one: &Aside<'_>| Name(one.folder.to_vec()).join(Part::Config.name().as_bytes());
    for one in &places.aside {
        let Some(entry) = entries.get(one.at) else { continue };
        // What the backup could not read is not there. A repository without its settings gets a `config` all the same, see `restored::CLOSED`.
        if entry.kind != Kind::Unread {
            lacks.beside.push(places.named(&entry.path).shown());
        }
        // Linux keeps `Config` and `config` apart, and git there reads the second one
        let is_other = entry.path != config(one) && places.names.contains_key(&config(one).0);
        if one.part != Part::Config || is_other {
            continue;
        }
        let theirs = settings_at(&places.of(&entry.path), entry.kind);
        let ours = theirs.and_then(|theirs| restored::settings(&theirs).map_err(|why| why.to_string()));
        let text = ours.unwrap_or_else(|why| {
            lacks.closed.push(format!("{}: {why}", places.named(&Name(one.folder.to_vec())).shown()));
            restored::CLOSED.to_string()
        });
        let path = places.of(&config(one)).with_file_name(Part::Config.name());
        new_file(&path).and_then(|mut file| file.write_all(text.as_bytes())).map_err(|e| no_room(&e, &os_path(&config(one)), what))?;
        let mode = if entry.kind == Kind::File { entry.mode & 0o777 } else { 0o644 };
        finish_one(&path, &Entry { kind: Kind::File, mode, ..entry.clone() }, how, lacks);
    }
    Ok(())
}

/// Makes the folder of a backup in `root`, which is there and empty.
///
/// # Errors
///
/// 65 for content that does not check out, 74 for a disk that does not take it, and what the drive
/// answers. What was made until then is still there: the caller removes it.
pub(super) fn build(drive: &dyn Drive, opened: &Opened, secret: &DropSecret, root: &Path, how: &How, what: &str) -> Result<(Replayed, Lacks), Failure> {
    let entries = &opened.list.entries;
    let places = Places::new(root, entries, how.hooks);
    let of = |kind: Kind| entries.iter().filter(move |e| e.kind == kind);
    for entry in of(Kind::Folder).filter(|e| !e.path.0.is_empty()) {
        let path = places.of(&entry.path);
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path).map_err(|e| no_room(&e, &os_path(&entry.path), what))?;
    }
    for entry in of(Kind::File).filter(|e| e.pieces.is_empty()) {
        let path = places.of(&entry.path);
        new_file(&path).map_err(|e| no_room(&e, &os_path(&entry.path), what))?;
    }
    let mut files = Files {
        places: &places,
        entries,
        open: None,
        made: HashSet::new(),
    };
    let report = replay(drive, &opened.base, secret, &opened.list, &mut files, true, what)?;
    drop(files);
    let mut lacks = Lacks::default();
    for entry in of(Kind::File) {
        finish_one(&places.of(&entry.path), entry, how, &mut lacks);
    }
    for entry in of(Kind::Same) {
        let path = places.of(&entry.path);
        let first = places.of(entry.link.as_ref().unwrap_or(&entry.path));
        if fs::hard_link(&first, &path).is_err() {
            // A disk without second names gets a copy.
            fs::copy(&first, &path).map_err(|e| no_room(&e, &os_path(&entry.path), what))?;
            let same = entries.iter().find(|e| Some(&e.path) == entry.link.as_ref()).unwrap_or(entry);
            finish_one(&path, same, how, &mut lacks);
        }
    }
    make_links(entries, &places, how, &mut lacks, make_link);
    make_settings(entries, &places, how, &mut lacks, what)?;
    // Last, and the deepest first: making something in a folder changes its time.
    let folders: Vec<&Entry> = of(Kind::Folder).collect();
    for entry in folders.into_iter().rev() {
        finish_one(&places.of(&entry.path), entry, how, &mut lacks);
    }
    Ok((report, lacks))
}

/// Makes the folder of a backup at `path`, compares every file, and removes it again. The number of
/// files.
///
/// # Errors
///
/// As [`build`].
pub(super) fn try_out(drive: &dyn Drive, checked: &Checked, secret: &DropSecret, path: &Path, what: &str) -> Result<u64, Failure> {
    let opened = open_list(drive, &ListFrom::Again(checked), secret, what)?;
    let work = Beside::make(path.to_path_buf(), what)?;
    build(drive, &opened, secret, &work.base, &How::default(), what).map(|(report, _)| report.files)
}

/// The backup a word names: an object, or the newest folder backup of a set (at or before `at`).
fn find(cx: &Ctx<'_, '_>, drive: &dyn Drive, word: &str, at: Option<u64>) -> Result<String, Failure> {
    if word.ends_with(".azb") {
        if at.is_some() {
            return Err(Failure::usage("restore dir: --at goes with the name of a set, and this names one backup"));
        }
        return session::remote_key(cx.settings, word);
    }
    if !status::valid_set(word) {
        return Err(Failure::usage(format!("\"{word}\" is not a name for a set or an object")));
    }
    let base = backup::set_base(cx.settings, &backup::folder_of(cx.settings)?, word)?;
    let all = retention::list_backups(drive, &base).map_err(|e| from_ops(&e, WHAT))?;
    all.into_iter()
        .filter(|c| parse_name(&c.key).is_some_and(|n| n.kind == KIND) && at.is_none_or(|at| c.created <= at))
        .max_by(|a, b| a.created.cmp(&b.created))
        .map(|c| c.key)
        .ok_or_else(|| {
            let when = at.map_or_else(String::new, |at| format!(" made at or before {} UTC", timefmt::utc(at)));
            Failure::new(exit::NOT_FOUND, "not-found", format!("restore dir: there is no folder backup of {word}{when}. Try: azdrive backup list {word}"))
        })
}

/// What is at the target: `false` for nothing, `true` for a folder that `--force` may rename.
fn look_at(target: &Path, force: bool) -> Result<bool, Failure> {
    let cannot = |code: &str, text: String| Failure::new(exit::CANNOT_CREATE, code, format!("restore dir: {text}"));
    let meta = match fs::symlink_metadata(target) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(Failure::io(&target.display().to_string(), &error)),
    };
    if !meta.is_dir() {
        return Err(cannot("not-a-folder", format!("{} is there and is no folder. Give another path with --to", shown_path(target))));
    }
    if !force {
        return Err(cannot(
            "exists",
            format!(
                "{} is there already. Restore to another path with --to, or add --force: the folder that is there is renamed and kept",
                shown_path(target)
            ),
        ));
    }
    let parent = target.parent().and_then(|p| fs::metadata(p).ok());
    if parent.is_none_or(|p| identity(&p).0 != identity(&meta).0) {
        return Err(cannot("mount-point", format!("{} is a disk of its own and cannot be renamed. Restore to a folder in it with --to", shown_path(target))));
    }
    Ok(true)
}

/// Puts the old folder back after the new one could not take its place. When that fails, too, the failure says where the old one is now.
fn back(old: &Path, target: &Path, failure: Failure) -> Failure {
    match fs::rename(old, target) {
        Ok(()) => failure,
        Err(error) => Failure { message: format!("{}. The folder that was there could not be put back ({error}): it is {} now, and there is no {}", failure.message, shown_path(old), shown_path(target)), ..failure },
    }
}

/// How a restore ends that did what it could: 3 for a backup that was made without some of the files, as the backup itself ended, or without its
/// commands, and for links that this disk does not take.
fn whole(cx: &Ctx<'_, '_>, commands: Commands, left_out: &[String], links_missing: &[String]) -> Result<(), Failure> {
    match what_is_missing(commands, left_out, links_missing) {
        None => Ok(()),
        Some(_) if cx.settings.json => Err(Failure::new(exit::INCOMPLETE, exit::REPORTED, "")),
        Some(said) => Err(Failure::new(exit::INCOMPLETE, "incomplete", format!("restore dir: {said}"))),
    }
}

/// What a restored folder lacks, in a sentence for each kind. `None` when it is whole.
pub(super) fn what_is_missing(commands: Commands, left_out: &[String], links_missing: &[String]) -> Option<String> {
    let without = match commands {
        Commands::Done => None,
        Commands::Refused => Some(
            "the backup was made without its --pre and --post, so the folder can have been empty or an older one. azdrive backup list SET names the whole ones"
                .to_string(),
        ),
    };
    let named = |names: &[String], why: &str| {
        let more = if names.len() > 20 { format!(" and {} more", names.len() - 20) } else { String::new() };
        let first = names.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
        (!names.is_empty()).then(|| format!("{} {why}: {first}{more}", names.len()))
    };
    let said: Vec<String> = [
        without,
        named(left_out, "thing(s) could not be read when the backup was made, so they are missing"),
        named(links_missing, "link(s) could not be made on this disk, so they are missing"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!said.is_empty()).then(|| said.join(". "))
}

fn beside(target: &Path, tag: &str) -> Result<PathBuf, Failure> {
    let name = target
        .file_name()
        .ok_or_else(|| Failure::usage(format!("restore dir: {} cannot be the target. Give a folder with --to", shown_path(target))))?;
    let mut beside = std::ffi::OsString::from(name);
    beside.push(tag);
    Ok(target.with_file_name(beside))
}

/// `azdrive restore dir <set|object>`
///
/// # Errors
///
/// A failure with the exit status of its cause: 73 for a target that is there, 65 for a backup that
/// does not check out, 66 for one that is not there, 74 for a disk that is full.
pub fn dir(cx: &mut Ctx<'_, '_>) -> Result<(), Failure> {
    let [word] = cx.parsed.positionals.as_slice() else {
        return Err(Failure::usage("restore dir: name the backup (a set for its newest, or an object name ending in .azb), for example: azdrive restore dir dir-web1-www"));
    };
    let at = match cx.parsed.value("at") {
        None => None,
        Some(text) => Some(timefmt::parse_moment(text).ok_or_else(|| {
            Failure::usage(format!("--at takes a time in UTC, like 2026-12-21 or 2026-12-21T14:30, not \"{}\"", text.escape_debug()))
        })?),
    };
    let secret_path = cx.settings.secret_file.clone().ok_or_else(|| {
        Failure::config("no-secret", "restore dir opens the backup, so it needs the owner's secret key on this computer. Give --secret-file FILE")
    })?;
    let secret = keys::load_secret(&secret_path)?;
    let force = cx.parsed.has("force");
    let session = session::open(cx.settings, cx.parts)?;
    let drive = session.handle.drive();
    let key = find(cx, drive, word, at)?;
    let opened = open_list(drive, &ListFrom::Only(&key), &secret, WHAT)?;
    let target = match cx.parsed.value("to") {
        Some("") => return Err(Failure::usage("restore dir: --to takes a path")),
        Some(path) => std::path::absolute(path).map_err(|e| Failure::io(path, &e))?,
        None => {
            return Err(Failure::usage(format!(
                "restore dir: say with --to where the folder goes. By what stands in the backup it was {} on {}",
                Name(opened.list.head.root.0.clone()).shown(),
                opened.host
            )));
        }
    };
    let there = look_at(&target, force)?;
    let commands = opened.list.head.commands;
    let files = opened.list.entries.iter().filter(|e| matches!(e.kind, Kind::File | Kind::Same)).count();
    let bytes: u64 = opened.list.entries.iter().map(|e| e.size).fold(0, u64::saturating_add);
    let left_out: Vec<String> = opened.list.entries.iter().filter(|e| !e.error.is_empty()).map(|e| e.path.shown()).collect();
    if cx.parsed.has("dry-run") {
        if cx.settings.json {
            cx.print_json(&json!({
                "ok": what_is_missing(commands, &left_out, &[]).is_none(), "command": WHAT, "dry_run": true, "backup": session::shown(cx.settings, &key), "target": target.display().to_string(),
                "exists": there, "files": files, "bytes": bytes, "made": opened.created, "missing": left_out, "commands": commands,
            }))?;
            return whole(cx, commands, &left_out, &[]);
        }
        cx.print(&format!(
            "azdrive restore dir: dry run, nothing is changed.\nbackup     {}\ninto       {}\nholds      {files} files, {}\n",
            session::shown(cx.settings, &key),
            shown_path(&target),
            timefmt::size(bytes)
        ))?;
        return whole(cx, commands, &left_out, &[]);
    }

    let now = cx.parts.clock.now();
    let stamp = timefmt::stamp(now);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| Failure::io(&parent.display().to_string(), &e))?;
    }
    let mut work = Beside::make(beside(&target, &format!(".azdrive-restore-{stamp}-{}", std::process::id()))?, WHAT)?;
    let read = |file: &str| accounts(&cx.parts.platform.physical(Path::new(file)));
    let (users, mut strangers) = renumber(&opened.list.head.users, &read("/etc/passwd"));
    let (groups, more) = renumber(&opened.list.head.groups, &read("/etc/group"));
    strangers.extend(more);
    let how = How {
        setuid: cx.parsed.has("setuid"),
        hooks: if cx.parsed.has("with-hooks") { Hooks::InPlace } else { Hooks::Beside },
        users,
        groups,
    };
    let (report, lacks) = build(drive, &opened, &secret, &work.base, &how, WHAT).map_err(|mut failure| {
        failure.message = format!("{}. Nothing was restored, and {} is as it was", failure.message, shown_path(&target));
        failure
    })?;
    let old = if look_at(&target, force)? {
        let old = beside(&target, &format!(".before-{stamp}"))?;
        if fs::symlink_metadata(&old).is_ok() {
            return Err(Failure::new(exit::CANNOT_CREATE, "exists", format!("restore dir: {} is there already", shown_path(&old))));
        }
        fs::rename(&target, &old).map_err(|e| Failure::io(&target.display().to_string(), &e))?;
        Some(old)
    } else {
        None
    };
    if let Err(failure) = work.rename(&target, WHAT) {
        return Err(match &old {
            Some(old) => back(old, &target, failure),
            None => failure,
        });
    }
    if let Some(parent) = target.parent() {
        let _ = perm::sync_dir(parent);
    }
    let old = old.map(|p| p.display().to_string());
    if cx.settings.json {
        cx.print_json(&json!({
            "ok": what_is_missing(commands, &left_out, &lacks.links_missing).is_none(),
            "command": WHAT,
            "backup": session::shown(cx.settings, &key),
            "made": opened.created,
            "target": target.display().to_string(),
            "old_folder": old,
            "files": files,
            "bytes": report.bytes,
            "missing": left_out,
            "commands": commands,
            "other_owner": lacks.owners,
            "without_setuid": lacks.setuid,
            "unknown_accounts": strangers,
            "not_set": lacks.others,
            "links_missing": lacks.links_missing,
            "links_out": lacks.links_out,
            "set_beside": lacks.beside,
            "closed_repositories": lacks.closed,
        }))?;
        return whole(cx, commands, &left_out, &lacks.links_missing);
    }
    cx.note(&format!(
        "restore dir: {} into {} ({files} files, {}, from the backup of {} UTC on {})",
        session::shown(cx.settings, &key),
        shown_path(&target),
        timefmt::size(report.bytes),
        timefmt::utc(opened.created),
        opened.host,
    ));
    if let Some(old) = old {
        cx.note(&format!("restore dir: the folder that was there is now {old}"));
    }
    if lacks.owners == 0 && !strangers.is_empty() {
        let names = strangers.iter().take(20).cloned().collect::<Vec<_>>().join(", ");
        let _ = writeln!(cx.io.stderr, "azdrive: warning: this computer has no user or group {names}. Their files keep the number of the other computer");
    }
    if !lacks.beside.is_empty() {
        cx.note(&format!(
            "restore dir: the settings, the hooks and a rebase or cherry-pick under way of a git repository can start programs, so they lie beside the repositories. Look at them (the commands of a rebase are in its git-rebase-todo) and give them their old names, or restore with --with-hooks: {}",
            first(&lacks.beside)
        ));
    }
    say_lacks(cx, &lacks);
    whole(cx, commands, &left_out, &lacks.links_missing)
}

/// The first of these names, and how many more there are.
fn first(names: &[String]) -> String {
    let more = if names.len() > 20 { format!(" and {} more", names.len() - 20) } else { String::new() };
    format!("{}{more}", names.iter().take(20).cloned().collect::<Vec<_>>().join(", "))
}

fn say_lacks(cx: &mut Ctx<'_, '_>, lacks: &Lacks) {
    if !lacks.closed.is_empty() {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: git opens {} repositories only with their own settings, because their data is kept in a way that azdrive does not know. Look at config.restored in each and name it config: {}",
            lacks.closed.len(),
            first(&lacks.closed)
        );
    }
    if lacks.owners > 0 {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: {} file(s) and folder(s) belong to this user now. Only root can give them back their owners",
            lacks.owners
        );
    }
    if lacks.setuid > 0 {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: {} program(s) came back without the set-user-id or set-group-id bit. To keep it, restore as root with --setuid",
            lacks.setuid
        );
    }
    if !lacks.others.is_empty() {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: the mode or the time of {} thing(s) could not be set: {}",
            lacks.others.len(),
            first(&lacks.others)
        );
    }
    if !lacks.links_out.is_empty() {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: {} link(s) lead out of the folder, and what is behind them is not from the backup: {}",
            lacks.links_out.len(),
            first(&lacks.links_out)
        );
    }
}

#[cfg(all(test, unix))]
#[path = "dir_restore_test.rs"]
mod dir_restore_test;
