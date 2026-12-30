//! A tar stream packed ([`pack`]) and unpacked into a folder inside this program. The stream comes from another machine (the files of a job to a node,
//! the files a job wrote back to the user), so every entry is read and judged first, and its bytes are written after that: the name is a plain relative
//! path, a link points into the folder, the kinds are files, folders, links and hard links, and the counts of entries and bytes
//! stay under their caps. A device, a pipe or a sparse file is refused by name. The files get the mode of the entry under the
//! mask the caller gives (a umask); the owner, the group and the extended attributes of the stream are left out. Two names of the stream that this disk takes
//! for one end it with both names ([`crate::disk_names`]).

use std::{
    cell::Cell,
    fs,
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize};
use tar::{Archive, Builder, EntryType, Header};

use crate::{
    disk_names::{Brought, DiskNames, Kind},
    file_worker::Tell,
    step_place::{put_open, Time, Whose},
    step_read::{self, Stands},
};

/// The most entries a stream may carry.
pub const MAX_ENTRIES: usize = 1_000_000;
/// The most bytes of file content a stream may carry (the sum of the sizes in the headers).
pub const MAX_BYTES: u64 = 32 << 30;
/// The longest name or link text of an entry.
pub const MAX_NAME_BYTES: usize = 4096;

/// What a stream may carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub entries: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { entries: MAX_ENTRIES, bytes: MAX_BYTES }
    }
}

/// What an unpacked stream held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unpacked {
    pub entries: usize,
    pub bytes: u64,
    /// The files of a `.git` that were left out ([`Rule::Results`]).
    pub of_git: usize,
}

/// What a stream is, which says what of it is taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Rule {
    Files,
    /// The files of a whole system.
    System,
    /// What a job made: its `.git` stays out.
    Results,
}

/// Whether the link `path` with the text `target` points into the tree: the text leads with as many `..` as the folder of the
/// link has levels at most, and every `..` stands in front of the first name (a name may be a link of its own, and `name/..` then
/// leaves the tree).
pub fn link_stays_inside(path: &str, target: &str) -> bool {
    let levels = path.split('/').count().saturating_sub(1);
    let (mut up, mut named) = (0usize, false);
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." if named => return false,
            ".." => up += 1,
            _ => named = true,
        }
    }
    up <= levels
}

/// The plain relative path of an entry as text with `/`: the parts are names, a `.` is dropped, a root, a drive and a `..` are
/// refused.
fn plain_name(path: &Path, shown: &str) -> Result<String, String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => parts.push(name.to_str().ok_or_else(|| format!("{shown}: the name has bytes outside UTF-8"))?),
            Component::ParentDir => return Err(format!("{shown}: the name leaves the folder with `..`")),
            Component::RootDir | Component::Prefix(_) => return Err(format!("{shown}: the name is an absolute path")),
        }
    }
    if parts.is_empty() {
        return Err(format!("{shown}: the name is empty"));
    }
    Ok(parts.join("/"))
}

/// Makes the folder `rel` below `to`, one level at a time: a level that is a link or a file is refused, a level that is a folder
/// stays as it is, a level that is missing is made with the mode `0o777` under `mask` (and always open to its owner).
fn make_folder(to: &Path, rel: &str, mask: u32) -> Result<(), String> {
    let mut at: PathBuf = to.to_path_buf();
    for part in rel.split('/') {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(found) if found.file_type().is_symlink() => return Err(format!("{rel}: the path goes through a link")),
            Ok(found) if found.is_dir() => {}
            Ok(_) => return Err(format!("{rel}: a file stands where a folder goes")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&at).map_err(|e| format!("{rel}: {e}"))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
                    let mode = (0o777 & !mask) | 0o700;
                    // through the open folder: the process that unpacks may not change a mode by a path (`azlin_syscalls::worker`)
                    fs::OpenOptions::new()
                        .read(true)
                        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                        .open(&at)
                        .and_then(|folder| folder.set_permissions(fs::Permissions::from_mode(mode)))
                        .map_err(|e| format!("{rel}: {e}"))?;
                }
                #[cfg(not(unix))]
                let _ = mask;
            }
            Err(e) => return Err(format!("{rel}: {e}")),
        }
    }
    Ok(())
}

/// Unpacks the stream `reader` into the folder `to`. `mask` is the umask of the files and folders that come out. azci itself does it through
/// [`crate::file_worker::Worker::unpack`], in a process of its own.
#[cfg(test)]
pub fn unpack(reader: impl Read, to: &Path, mask: u32, limits: Limits) -> Result<Unpacked, String> {
    unpacked(reader, to, mask, limits, Rule::Files)
}

/// The same for what a job on another machine made. Its `.git` stays out: the settings of a repository can name programs, and a native step that calls git in
/// this folder starts them.
#[cfg(test)]
pub fn unpack_results(reader: impl Read, to: &Path, mask: u32) -> Result<Unpacked, String> {
    unpacked(reader, to, mask, Limits::default(), Rule::Results)
}

/// The same for the files of a whole system that becomes the root of a box: its links may name a place from the root on (`/etc/alternatives/awk`). They
/// are kept as they are, and nothing is written through one.
pub fn unpack_system(reader: impl Read, to: &Path) -> Result<Unpacked, String> {
    unpacked(reader, to, 0o022, Limits::default(), Rule::System)
}

/// The size of a block: a header is one, and the bytes of a file fill whole ones.
const BLOCK: u64 = 512;

/// Counts the bytes that were read.
struct Counted<'a, R> {
    from: R,
    read: &'a Cell<u64>,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let got = self.from.read(into)?;
        self.read.set(self.read.get() + got as u64);
        Ok(got)
    }
}

fn unpacked(reader: impl Read, to: &Path, mask: u32, limits: Limits, rule: Rule) -> Result<Unpacked, String> {
    unpack_told(reader, to, mask, limits, rule, &mut crate::file_worker::aloud)
}

/// The same for a caller that hears of each entry and of what was left out.
pub(crate) fn unpack_told(reader: impl Read, to: &Path, mask: u32, limits: Limits, rule: Rule, tell: &mut dyn FnMut(Tell)) -> Result<Unpacked, String> {
    let read = Cell::new(0);
    // where the last entry ends
    let mut end = 0;
    let mut archive = Archive::new(Counted { from: reader, read: &read });
    archive.set_preserve_permissions(false);
    archive.set_preserve_ownerships(false);
    archive.set_unpack_xattrs(false);
    let mut done = Unpacked::default();
    let mut names = DiskNames::of(to);
    for entry in archive.entries().map_err(|e| format!("the stream of files reads as damaged from its first block: {e}"))? {
        let mut entry = entry.map_err(|e| format!("the stream of files is cut or damaged: {e}"))?;
        end = entry.raw_file_position().saturating_add(entry.size().div_ceil(BLOCK).saturating_mul(BLOCK));
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        let shown = String::from_utf8_lossy(&entry.path_bytes()).chars().take(200).collect::<String>();
        if entry.path_bytes().len() > MAX_NAME_BYTES {
            return Err(format!("{shown}: the name is over {MAX_NAME_BYTES} bytes"));
        }
        tell(Tell::Entry);
        done.entries += 1;
        if done.entries > limits.entries {
            return Err(format!("the stream carries more entries than its cap of {}", limits.entries));
        }
        done.bytes = done.bytes.saturating_add(entry.size());
        if done.bytes > limits.bytes {
            return Err(format!("the stream carries more bytes of files than its cap of {}", limits.bytes));
        }
        let name = plain_name(&entry.path().map_err(|e| format!("{shown}: {e}"))?, &shown)?;
        if kind != EntryType::Directory && entry.path_bytes().ends_with(b"/") {
            return Err(format!("{name}: a {kind:?} entry has the name of a folder"));
        }
        if rule == Rule::Results && crate::step_place::names_git(&name) {
            done.of_git += usize::from(kind != EntryType::Directory);
            continue;
        }
        // a link of Windows names a place with `\` and with a drive, which nothing here judges: azci makes no links there
        if kind == EntryType::Symlink && cfg!(not(unix)) {
            tell(Tell::Note(format!("{name} is a link and was left out: on this system the files of a job have no links")));
            continue;
        }
        entry.set_mask(mask);
        entry.set_unpack_xattrs(false);
        names.check(&name, if kind == EntryType::Directory { Kind::Folder } else { Kind::Single })?;
        match kind {
            EntryType::Directory => make_folder(to, &name, mask)?,
            EntryType::Regular | EntryType::Continuous | EntryType::Link | EntryType::Symlink => {
                if kind == EntryType::Symlink || kind == EntryType::Link {
                    let target = entry.link_name().map_err(|e| format!("{name}: {e}"))?.ok_or_else(|| format!("{name}: the target of the link is missing"))?;
                    let text = target.to_str().ok_or_else(|| format!("{name}: the target of the link has bytes outside UTF-8"))?;
                    let from_the_root = rule == Rule::System && kind == EntryType::Symlink && text.starts_with('/');
                    let inside = if kind == EntryType::Link { plain_name(&target, &name).is_ok() } else { from_the_root || link_stays_inside(&name, text) };
                    if text.is_empty() || text.len() > MAX_NAME_BYTES || (text.starts_with('/') && !from_the_root) || text.contains('\0') || !inside {
                        return Err(format!("{name}: the link points out of the folder"));
                    }
                    // a hard link of a link is the same link in another folder, and its `..` go from there: `a/b/c/l -> ../../../x` stays inside, and as `l2`
                    // it leads three folders above
                    if kind == EntryType::Link {
                        let file = plain_name(&target, &name)?;
                        match names.brought(&file)? {
                            Brought::File => {}
                            // the links of a system may lead anywhere, and nothing is written through one
                            Brought::Link if rule == Rule::System => {}
                            Brought::Link | Brought::Nothing => return Err(format!("{name}: a hard link is a second name of a file, and the stream brought no file {file:?} before it")),
                        }
                    }
                }
                if let Some((folder, _)) = name.rsplit_once('/') {
                    make_folder(to, folder, mask)?;
                }
                match entry.unpack_in(to) {
                    Ok(true) => {}
                    Ok(false) => return Err(format!("{name}: the entry was left out by the unpacker")),
                    // Landlock before Linux 5.19 has no right for a second name in another folder: the file is copied there
                    Err(e) if kind == EntryType::Link && e.kind() == io::ErrorKind::CrossesDevices => {
                        let file = plain_name(&entry.link_name().map_err(|e| format!("{name}: {e}"))?.unwrap_or_default(), &name)?;
                        put_open(to, &name, step_read::below(to, &file)?, Whose::Azci, Time::OfSource)?;
                    }
                    Err(e) => return Err(format!("{name}: {e}")),
                }
            }
            other => return Err(format!("{name}: an entry of the kind {other:?} is refused; files, folders and links come through")),
        }
        names.placed(&name)?;
    }
    // the library takes a connection that broke between two files for the end of the stream, and a job would start with half of its files
    if read.get() < end.saturating_add(BLOCK) {
        return Err(format!("the stream of files breaks off after {} entries: the block that ends it is missing", done.entries));
    }
    Ok(done)
}

/// What becomes of a pipe, a socket or a device among the files that are packed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Odd {
    Refused,
    LeftOut,
}

/// Why the files were not packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotPacked {
    /// One of them cannot go along. Who reads the stream finds it damaged, so nothing starts with half of the files.
    File(String),
    /// Nobody takes the stream any more.
    Stream(String),
}

/// Reads exactly as many bytes as the header of the file says. Where the file has fewer, zeros take their place and `wrong` says so: the stream is judged at
/// the next header.
struct Whole<R> {
    from: R,
    left: u64,
    wrong: Option<String>,
}

impl<R: Read> Read for Whole<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let want = into.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let into = &mut into[..want];
        let mut got = 0;
        if self.wrong.is_none() && want > 0 {
            match self.from.read(into) {
                Ok(0) => self.wrong = Some("it became shorter while it was read".to_string()),
                Ok(read) => got = read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => self.wrong = Some(e.to_string()),
            }
        }
        if self.wrong.is_some() {
            into.fill(0);
            got = want;
        }
        self.left -= got as u64;
        Ok(got)
    }
}

/// Packs the files, links and folders `names` below `root` as a tar stream. Each one is opened through open folders, so none behind a link goes along, and what
/// was looked at is what is packed. The stream says no owner and no other attribute of a file.
#[cfg(test)]
pub fn pack(root: &Path, names: &[String], odd: Odd, to: impl Write) -> Result<(), NotPacked> {
    pack_told(root, names, odd, to, &mut crate::file_worker::aloud)
}

/// The same for a caller that hears of each entry.
pub(crate) fn pack_told(root: &Path, names: &[String], odd: Odd, to: impl Write, tell: &mut dyn FnMut(Tell)) -> Result<(), NotPacked> {
    let mut tar = Builder::new(io::BufWriter::with_capacity(1 << 16, to));
    for name in names {
        tell(Tell::Entry);
        if let Err(why) = pack_one(&mut tar, root, name, odd) {
            // the library ends the stream also when it is dropped, and a stream with an end reads as whole: a block that is no header comes first
            // drop: the first error is the one that is told
            let _ = tar.get_mut().write_all(&[0xff; BLOCK as usize]);
            return Err(why);
        }
    }
    tar.into_inner().and_then(|mut to| to.flush()).map_err(|e| NotPacked::Stream(e.to_string()))
}

fn pack_one(tar: &mut Builder<impl Write>, root: &Path, name: &str, odd: Odd) -> Result<(), NotPacked> {
    let wrong = |why: String| NotPacked::File(format!("{name}: {why}"));
    let broken = |e: io::Error| NotPacked::Stream(e.to_string());
    let mut header = Header::new_gnu();
    header.set_size(0);
    header.set_mtime(0);
    match step_read::below(root, name).map_err(wrong)? {
        Stands::File(open) => {
            header.set_entry_type(EntryType::Regular);
            header.set_mode(open.mode);
            header.set_size(open.size);
            header.set_mtime(open.modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(0, |since| since.as_secs()));
            let mut whole = Whole { left: open.size, from: open.bytes(), wrong: None };
            tar.append_data(&mut header, name, &mut whole).map_err(broken)?;
            whole.wrong.map_or(Ok(()), |why| Err(wrong(why)))
        }
        Stands::Folder(_) => {
            header.set_entry_type(EntryType::Directory);
            header.set_mode(0o755);
            tar.append_data(&mut header, name, io::empty()).map_err(broken)
        }
        Stands::Link(target) => {
            header.set_entry_type(EntryType::Symlink);
            header.set_mode(0o777);
            tar.append_link(&mut header, name, &target).map_err(broken)
        }
        Stands::Other(_) if odd == Odd::LeftOut => Ok(()),
        Stands::Other(shown) => Err(NotPacked::File(step_read::no_file(&shown))),
        Stands::Nothing => Err(wrong("it is not there".to_string())),
    }
}

#[cfg(test)]
#[path = "safe_tar_test.rs"]
mod tests;
