//! What is in a folder: every file, folder and link below it with its mode, owner and times, and the
//! patterns that leave something out. Nothing is opened but the folders, and no link is followed.

use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, Metadata},
    io,
    path::{Path, PathBuf},
};

use super::{
    dir_list::{Entry, Kind, Name, ENTRIES_MAX},
    exit::{self, Failure},
};

/// The most patterns of one backup.
pub const PATTERNS_MAX: usize = 1000;

/// One `--exclude`.
///
/// `*` and `?` stand for characters of one name, `**` for any folders. A pattern with no `/` in it
/// (`*.tmp`) is for a name at any depth. One with a `/` (`/cache`, `var/log`) is for the path from
/// the folder of the backup. A `/` at the end is for folders only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    anywhere: bool,
    folders_only: bool,
    parts: Vec<Vec<char>>,
}

fn part_matches(pattern: &[char], name: &[char]) -> bool {
    // The usual two-pointer match: on a mismatch the last `*` takes one more character.
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || Some(c) == name.get(n) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    n = from + 1;
                }
                None => return false,
            },
        }
    }
    pattern.get(p..).unwrap_or(&[]).iter().all(|c| *c == '*')
}

fn path_matches(parts: &[Vec<char>], names: &[Vec<char>]) -> bool {
    // As `part_matches`, with `**` in the place of `*` and whole names in the place of characters.
    let any = |part: &[char]| part == ['*', '*'];
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while let Some(name) = names.get(n) {
        match parts.get(p) {
            Some(part) if any(part) => {
                star = Some((p, n));
                p += 1;
            }
            Some(part) if part_matches(part, name) => {
                p += 1;
                n += 1;
            }
            _ => match star {
                Some((at, from)) => {
                    star = Some((at, from + 1));
                    p = at + 1;
                    n = from + 1;
                }
                None => return false,
            },
        }
    }
    // `conf/**` is what is in the folder, not the folder.
    p >= parts.len()
}

impl Pattern {
    /// # Errors
    ///
    /// A usage failure (64) for a pattern with nothing in it.
    pub fn parse(text: &str) -> Result<Pattern, Failure> {
        let body = text.trim_end_matches('/');
        let parts: Vec<Vec<char>> = body.split('/').filter(|p| !p.is_empty() && *p != ".").map(|p| p.chars().collect()).collect();
        if parts.is_empty() || body.chars().any(char::is_control) {
            return Err(Failure::usage(format!("--exclude: \"{}\" is not a pattern. For example: '*.tmp', '/cache' or 'node_modules/'", text.escape_debug())));
        }
        Ok(Pattern {
            anywhere: !body.contains('/'),
            folders_only: text.ends_with('/'),
            parts,
        })
    }

    /// Whether the pattern leaves this path out.
    #[must_use]
    pub fn matches(&self, path: &Name, folder: bool) -> bool {
        if self.folders_only && !folder {
            return false;
        }
        let names: Vec<Vec<char>> = path.0.split(|b| *b == b'/').map(|p| String::from_utf8_lossy(p).chars().collect()).collect();
        if self.anywhere {
            return names.last().zip(self.parts.first()).is_some_and(|(name, part)| part_matches(part, name));
        }
        path_matches(&self.parts, &names)
    }
}

/// What to leave out.
#[derive(Default)]
pub struct Options {
    pub exclude: Vec<Pattern>,
    /// Stay on the disk of the folder: another disk mounted below it is an empty folder.
    pub one_file_system: bool,
    /// Folders that are left out whatever the patterns say (absolute, resolved).
    pub skip: Vec<PathBuf>,
}

/// What was found.
#[derive(Debug, Default)]
pub struct Scan {
    pub entries: Vec<Entry>,
    /// Sockets, pipes and devices: they have no content to keep.
    pub special: u64,
    /// What the patterns left out (a folder counts once).
    pub excluded: u64,
}

/// The name of a folder entry as bytes, `None` when this system has no bytes for it.
#[cfg(unix)]
fn name_bytes(name: &std::ffi::OsStr) -> Option<Vec<u8>> {
    use std::os::unix::ffi::OsStrExt;
    Some(name.as_bytes().to_vec())
}

#[cfg(not(unix))]
fn name_bytes(name: &std::ffi::OsStr) -> Option<Vec<u8>> {
    name.to_str().map(|t| t.as_bytes().to_vec())
}

/// The bytes of a path or of what a link points at.
#[must_use]
pub fn path_name(path: &Path) -> Name {
    Name(name_bytes(path.as_os_str()).unwrap_or_else(|| path.to_string_lossy().as_bytes().to_vec()))
}

/// The path of an entry below a folder.
#[must_use]
pub fn path_of(root: &Path, name: &Name) -> PathBuf {
    if name.0.is_empty() {
        return root.to_path_buf();
    }
    root.join(os_path(name))
}

/// A name as a path of this system.
#[cfg(unix)]
#[must_use]
pub fn os_path(name: &Name) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(name.0.clone()))
}

#[cfg(not(unix))]
#[must_use]
pub fn os_path(name: &Name) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&name.0).to_string())
}

/// Which file it is: the disk and the inode.
#[cfg(unix)]
#[must_use]
pub fn identity(meta: &Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (meta.dev(), meta.ino())
}

#[cfg(not(unix))]
#[must_use]
pub fn identity(_meta: &Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(unix)]
fn names_of_file(meta: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(meta)
}

#[cfg(not(unix))]
fn names_of_file(_meta: &Metadata) -> u64 {
    1
}

/// Writes the mode, the owner, the times and the size of a file into its entry.
#[cfg(unix)]
pub fn describe(entry: &mut Entry, meta: &Metadata) {
    use std::os::unix::fs::MetadataExt;
    entry.mode = meta.mode() & 0o7777;
    entry.uid = meta.uid();
    entry.gid = meta.gid();
    entry.mtime = meta.mtime();
    entry.mtime_nanos = u32::try_from(meta.mtime_nsec()).unwrap_or(0);
    entry.ctime = meta.ctime();
    entry.ctime_nanos = u32::try_from(meta.ctime_nsec()).unwrap_or(0);
    (entry.disk, entry.inode) = identity(meta);
    entry.size = if meta.is_file() { meta.len() } else { 0 };
}

#[cfg(not(unix))]
pub fn describe(entry: &mut Entry, meta: &Metadata) {
    entry.mode = if meta.is_dir() { 0o755 } else { 0o644 };
    if let Some(since) = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()) {
        entry.mtime = i64::try_from(since.as_secs()).unwrap_or(0);
        entry.mtime_nanos = since.subsec_nanos();
    }
    entry.size = if meta.is_file() { meta.len() } else { 0 };
}

/// The most bytes of `/etc/passwd` or `/etc/group` that are read.
const ACCOUNTS_MAX: u64 = 4 * 1024 * 1024;

/// The names of the users or the groups by their number, from a file like `/etc/passwd`. Without the
/// file there are none.
#[must_use]
pub fn accounts(path: &Path) -> BTreeMap<u32, String> {
    let mut text = Vec::new();
    let read = fs::File::open(path).and_then(|f| io::Read::read_to_end(&mut io::Read::take(f, ACCOUNTS_MAX), &mut text));
    if read.is_err() {
        return BTreeMap::new();
    }
    let mut out = BTreeMap::new();
    for line in String::from_utf8_lossy(&text).lines() {
        let mut fields = line.split(':');
        if let (Some(name), Some(id)) = (fields.next(), fields.nth(1).and_then(|n| n.parse().ok())) {
            if !name.is_empty() {
                // The first name of a number is the one the system shows.
                out.entry(id).or_insert_with(|| name.to_string());
            }
        }
    }
    out
}

struct Walk<'a> {
    options: &'a Options,
    out: Scan,
    /// What is still to be looked at, and whether its name was one of a folder.
    stack: Vec<(Name, PathBuf, bool)>,
    /// The first name of a file that has more than one.
    first_names: HashMap<(u64, u64), Name>,
    disk: u64,
}

impl Walk<'_> {
    /// The things in a folder, last name first: the stack gives them back in order.
    fn children(&mut self, name: &Name, path: &Path) -> io::Result<()> {
        let mut found = Vec::new();
        for item in fs::read_dir(path)? {
            let item = item?;
            match name_bytes(&item.file_name()) {
                Some(bytes) => found.push((name.join(&bytes), item.path(), item.file_type().is_ok_and(|t| t.is_dir()))),
                None => self.out.entries.push(Entry::unread(
                    name.join(item.file_name().to_string_lossy().as_bytes()),
                    &io::Error::other("its name is not text"),
                )),
            }
        }
        found.sort_by(|a, b| b.0.cmp(&a.0));
        self.stack.extend(found);
        Ok(())
    }

    fn visit(&mut self, name: Name, path: &Path, was_folder: bool) {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            // One that went away after its folder was read is kept as gone: the run looks again.
            Err(e) => {
                let mut entry = Entry::unread(name, &e);
                entry.was_folder = was_folder;
                return self.out.entries.push(entry);
            }
        };
        let folder = meta.is_dir();
        let skipped = folder && self.options.skip.iter().any(|s| s == path);
        if skipped || (!name.0.is_empty() && self.options.exclude.iter().any(|p| p.matches(&name, folder))) {
            self.out.excluded += 1;
            return;
        }
        let kind = if folder {
            Kind::Folder
        } else if meta.is_symlink() {
            Kind::Link
        } else if meta.is_file() {
            Kind::File
        } else {
            self.out.special += 1;
            return;
        };
        let mut entry = Entry::new(name, kind);
        describe(&mut entry, &meta);
        match kind {
            Kind::Folder => {
                let elsewhere = self.options.one_file_system && identity(&meta).0 != self.disk;
                let at = self.out.entries.len();
                let name = entry.path.clone();
                self.out.entries.push(entry);
                if !elsewhere {
                    if let Err(e) = self.children(&name, path) {
                        if let Some(entry) = self.out.entries.get_mut(at) {
                            if e.kind() == io::ErrorKind::NotFound {
                                *entry = Entry::unread(name, &e);
                                entry.was_folder = true;
                            } else {
                                entry.error = e.to_string();
                            }
                        }
                    }
                }
                return;
            }
            Kind::Link => match fs::read_link(path) {
                Ok(to) => entry.link = Some(path_name(&to)),
                Err(e) => entry = Entry::unread(entry.path, &e),
            },
            _ if names_of_file(&meta) > 1 => {
                let id = identity(&meta);
                match self.first_names.get(&id) {
                    Some(first) => {
                        entry.kind = Kind::Same;
                        entry.size = 0;
                        entry.link = Some(first.clone());
                    }
                    None => {
                        entry.shared = true;
                        self.first_names.insert(id, entry.path.clone());
                    }
                }
            }
            _ => {}
        }
        self.out.entries.push(entry);
    }
}

/// Whether a folder changed between the moment its names were read and now: something in it can have a
/// name that the scan did not see.
#[must_use]
pub fn changed_since(root: &Path, scan: &Scan) -> bool {
    scan.entries.iter().filter(|e| e.kind == Kind::Folder).any(|entry| {
        let mut now = Entry::new(Name::default(), Kind::Folder);
        match fs::symlink_metadata(path_of(root, &entry.path)) {
            Ok(meta) => describe(&mut now, &meta),
            Err(_) => return true,
        }
        (now.mtime, now.mtime_nanos, now.identity()) != (entry.mtime, entry.mtime_nanos, entry.identity())
    })
}

/// Everything below `root` (absolute, resolved), folders before what is in them.
///
/// # Errors
///
/// A failure for a folder that cannot be read at all, and for more than [`ENTRIES_MAX`] entries.
/// Something below it that cannot be read is an entry of the kind [`Kind::Unread`], or a folder
/// with an error in it.
pub fn scan(root: &Path, options: &Options) -> Result<Scan, Failure> {
    let meta = fs::symlink_metadata(root).map_err(|e| Failure::io(&root.display().to_string(), &e))?;
    fs::read_dir(root).map_err(|e| Failure::io(&root.display().to_string(), &e))?;
    let mut walk = Walk {
        options,
        out: Scan::default(),
        stack: vec![(Name::default(), root.to_path_buf(), true)],
        first_names: HashMap::new(),
        disk: identity(&meta).0,
    };
    while let Some((name, path, was_folder)) = walk.stack.pop() {
        walk.visit(name, &path, was_folder);
        if walk.out.entries.len() + walk.stack.len() > ENTRIES_MAX {
            return Err(Failure::new(
                exit::REFUSED,
                "too-many-files",
                format!("{} holds more than {ENTRIES_MAX} files and folders. Back up the folders in it one by one, or leave some out with --exclude", root.display()),
            ));
        }
    }
    if walk.out.entries.is_empty() {
        return Err(Failure::io(&root.display().to_string(), &io::Error::from(io::ErrorKind::NotFound)));
    }
    Ok(walk.out)
}

#[cfg(test)]
#[path = "dir_scan_test.rs"]
mod dir_scan_test;
