//! The list of a folder backup: what `backup dir` seals as the last object of a run, and what
//! `restore dir` and `backup verify` read. One JSON object per line, so a list of a million files is
//! read a line at a time:
//!
//! ```text
//! {"head":{"v":1,"root":"/srv/www"}}
//! {"pack":{"name":"20261221T031500Z-000001-9f2c11aa","bytes":268435456}}
//! {"entry":{"p":"","t":"d","m":493,...}}
//! {"entry":{"p":"index.html","t":"f","m":420,"s":5120,"h":"<sha256>","k":[[0,0,5120]],...}}
//! {"end":2}
//! ```
//!
//! The list is sealed, but everyone who has the public key can seal one. So [`check`] treats it as
//! the text of a stranger: a path never leaves its folder, every folder comes before what is in it,
//! and the pieces of a file are real pieces of a pack.

use std::{
    collections::{BTreeMap, HashSet},
    io::{self, Read, Write},
};

use serde::{Deserialize, Serialize};

/// The layout of the list.
pub const LIST_VERSION: u32 = 1;
/// The most entries of one folder backup.
pub const ENTRIES_MAX: usize = 5_000_000;
/// The most packs one list names.
pub const PACKS_MAX: usize = 1_000_000;
/// The longest line of a list.
pub const LINE_MAX: usize = 4 * 1024 * 1024;
/// The most bytes of a whole list. It is held in memory, on the computer that restores too.
pub const LIST_BYTES_MAX: u64 = 1024 * 1024 * 1024;
/// The longest path below the folder, in bytes.
pub const PATH_BYTES_MAX: usize = 16 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Wire {
    Text(String),
    Bytes(Vec<u8>),
}

/// A name as the file system has it. Text when it is UTF-8, else its bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(from = "Wire", into = "Wire")]
pub struct Name(pub Vec<u8>);

impl From<Wire> for Name {
    fn from(wire: Wire) -> Name {
        match wire {
            Wire::Text(text) => Name(text.into_bytes()),
            Wire::Bytes(bytes) => Name(bytes),
        }
    }
}

impl From<Name> for Wire {
    fn from(name: Name) -> Wire {
        match String::from_utf8(name.0) {
            Ok(text) => Wire::Text(text),
            Err(e) => Wire::Bytes(e.into_bytes()),
        }
    }
}

impl Name {
    /// `<self>/<child>`; the child alone below the folder itself.
    #[must_use]
    pub fn join(&self, child: &[u8]) -> Name {
        let mut bytes = Vec::with_capacity(self.0.len() + child.len() + 1);
        if !self.0.is_empty() {
            bytes.extend_from_slice(&self.0);
            bytes.push(b'/');
        }
        bytes.extend_from_slice(child);
        Name(bytes)
    }

    /// The name for a message: control characters become `?`. The folder itself is `.`.
    #[must_use]
    pub fn shown(&self) -> String {
        if self.0.is_empty() {
            return ".".to_string();
        }
        String::from_utf8_lossy(&self.0).chars().map(|c| if c.is_control() { '?' } else { c }).collect()
    }

    /// The folder the name is in; `None` for the folder itself.
    #[must_use]
    pub fn parent(&self) -> Option<&[u8]> {
        if self.0.is_empty() {
            return None;
        }
        let at = self.0.iter().rposition(|b| *b == b'/').unwrap_or(0);
        self.0.get(..at)
    }
}

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[serde(rename = "d")]
    Folder,
    #[serde(rename = "f")]
    File,
    /// A symbolic link; `link` is what it points at, as it is written in the link.
    #[serde(rename = "l")]
    Link,
    /// A second name of a file of the list; `link` is the first name.
    #[serde(rename = "h")]
    Same,
    /// It was there and could not be read; `error` says why.
    #[serde(rename = "x")]
    Unread,
}

fn zero32(n: &u32) -> bool {
    *n == 0
}

fn zero64(n: &u64) -> bool {
    *n == 0
}

fn zero_i64(n: &i64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One file, folder or link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The path below the folder, with `/`; empty for the folder itself.
    #[serde(rename = "p")]
    pub path: Name,
    #[serde(rename = "t")]
    pub kind: Kind,
    /// The permission bits, with set-user-id, set-group-id and sticky.
    #[serde(rename = "m", default)]
    pub mode: u32,
    #[serde(rename = "u", default, skip_serializing_if = "zero32")]
    pub uid: u32,
    #[serde(rename = "g", default, skip_serializing_if = "zero32")]
    pub gid: u32,
    /// The time of the last change of the content: seconds since 1970 and nanoseconds.
    #[serde(rename = "mt", default)]
    pub mtime: i64,
    #[serde(rename = "mn", default, skip_serializing_if = "zero32")]
    pub mtime_nanos: u32,
    /// How many bytes were stored.
    #[serde(rename = "s", default, skip_serializing_if = "zero64")]
    pub size: u64,
    /// The SHA-256 of the content, 64 hexadecimal digits; empty for everything but a file.
    #[serde(rename = "h", default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// Where the content is: the pack, the offset in it and the length, in the order of the file.
    #[serde(rename = "k", default, skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<(u32, u64, u64)>,
    #[serde(rename = "l", default, skip_serializing_if = "Option::is_none")]
    pub link: Option<Name>,
    /// The file changed while it was read.
    #[serde(rename = "c", default, skip_serializing_if = "is_false")]
    pub changed: bool,
    #[serde(rename = "e", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// Which file it is ([`Entry::identity`]), and the time of the last change of the inode: only in the index of this
    /// computer. Linux can give a disk another number after a restart. Then the content is compared once, and not the times.
    #[serde(rename = "d", default, skip_serializing_if = "zero64")]
    pub disk: u64,
    #[serde(rename = "i", default, skip_serializing_if = "zero64")]
    pub inode: u64,
    #[serde(rename = "ct", default, skip_serializing_if = "zero_i64")]
    pub ctime: i64,
    #[serde(rename = "cn", default, skip_serializing_if = "zero32")]
    pub ctime_nanos: u32,
    /// The times are old enough that a later change shows in them.
    #[serde(skip)]
    pub settled: bool,
    /// Other entries are second names of this one ([`Kind::Same`]).
    #[serde(skip)]
    pub shared: bool,
    /// It was a folder when its name was read, for one that went away since.
    #[serde(skip)]
    pub was_folder: bool,
}

impl Entry {
    #[must_use]
    pub fn new(path: Name, kind: Kind) -> Entry {
        Entry {
            path,
            kind,
            mode: 0,
            uid: 0,
            gid: 0,
            mtime: 0,
            mtime_nanos: 0,
            size: 0,
            sha256: String::new(),
            pieces: Vec::new(),
            link: None,
            changed: false,
            error: String::new(),
            disk: 0,
            inode: 0,
            ctime: 0,
            ctime_nanos: 0,
            settled: false,
            shared: false,
            was_folder: false,
        }
    }

    /// Which file it is: the disk and the inode, as [`super::dir_scan::identity`]. The inode alone does not say it: each disk
    /// counts its own files, and two disks can have a file with the same number.
    #[must_use]
    pub fn identity(&self) -> (u64, u64) {
        (self.disk, self.inode)
    }

    /// Whether it went away after its folder was read.
    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.kind == Kind::Unread && self.error.is_empty()
    }

    /// An entry for something that could not be read. The error is empty for something that went away
    /// after its folder was read ([`Entry::is_gone`]).
    #[must_use]
    pub fn unread(path: Name, why: &io::Error) -> Entry {
        let mut entry = Entry::new(path, Kind::Unread);
        if why.kind() != io::ErrorKind::NotFound {
            entry.error = why.to_string();
        }
        entry
    }
}

/// An object that holds the content of files, one after the other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pack {
    /// The last part of the object's name, without `.azb`.
    pub name: String,
    /// The plain bytes in it.
    pub bytes: u64,
}

/// Whether the commands of `--pre` and `--post` did their part in a backup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Commands {
    /// They ran, or the backup has none.
    #[default]
    Done,
    /// They were refused, so the backup was made without them. A `--pre` can mount the disk or make a snapshot: the folder can have been
    /// empty, or an older one.
    Refused,
}

impl Commands {
    /// The usual case has no word in the list.
    fn is_done(&self) -> bool {
        *self == Commands::Done
    }
}

/// The first line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub v: u32,
    /// The absolute path of the folder on the computer it was backed up on.
    pub root: Name,
    /// The index of this computer only: the key the packs are sealed to, and where the set is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub key_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base: String,
    /// The names behind the numbers of the owners and the groups. Another computer can have other
    /// numbers for the same names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub users: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "Commands::is_done")]
    pub commands: Commands,
}

impl Head {
    /// Whether two heads are of the same folder, key and place on the drive.
    #[must_use]
    pub fn same_place(&self, other: &Head) -> bool {
        (self.v, &self.root, &self.key_id, &self.base) == (other.v, &other.root, &other.key_id, &other.base)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Line {
    Head(Head),
    Pack(Pack),
    Entry(Entry),
    End(u64),
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum LineRef<'a> {
    Head(&'a Head),
    Pack(&'a Pack),
    Entry(&'a Entry),
    End(u64),
}

/// A whole list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    pub head: Head,
    pub packs: Vec<Pack>,
    pub entries: Vec<Entry>,
}

/// The text of a list, made as it is read.
pub struct ListText<'a> {
    list: &'a Listing,
    /// The text of the index of this computer: only the files a later run can take over, with what tells
    /// that they are unchanged.
    index: bool,
    next: usize,
    written: u64,
    bytes: u64,
    buf: Vec<u8>,
    pos: usize,
}

impl<'a> ListText<'a> {
    /// The text that goes on the drive.
    #[must_use]
    pub fn new(list: &'a Listing) -> ListText<'a> {
        ListText {
            list,
            index: false,
            next: 0,
            written: 0,
            bytes: 0,
            buf: Vec::new(),
            pos: 0,
        }
    }

    /// The text of the index of this computer.
    #[must_use]
    pub fn index(list: &'a Listing) -> ListText<'a> {
        ListText {
            index: true,
            ..ListText::new(list)
        }
    }

    /// Whether an entry can stand in the index: read to the end, unchanged since, and its packs are
    /// on the drive.
    fn indexed(&self, entry: &Entry) -> bool {
        entry.kind == Kind::File
            && entry.settled
            && !entry.sha256.is_empty()
            && entry.pieces.iter().all(|(pack, _, _)| (*pack as usize) < self.list.packs.len())
    }

    /// The next line, `None` after the last.
    fn line(&mut self) -> Option<Result<Vec<u8>, serde_json::Error>> {
        loop {
            let at = self.next;
            self.next += 1;
            let Some(at) = at.checked_sub(1) else {
                return Some(serde_json::to_vec(&LineRef::Head(&self.list.head)));
            };
            if let Some(pack) = self.list.packs.get(at) {
                return Some(serde_json::to_vec(&LineRef::Pack(pack)));
            }
            let at = at - self.list.packs.len();
            let Some(entry) = self.list.entries.get(at) else {
                return (at == self.list.entries.len()).then(|| serde_json::to_vec(&LineRef::End(self.written)));
            };
            if self.index && !self.indexed(entry) {
                continue;
            }
            self.written += 1;
            if self.index {
                return Some(serde_json::to_vec(&LineRef::Entry(entry)));
            }
            let mut bare = entry.clone();
            (bare.disk, bare.inode, bare.ctime, bare.ctime_nanos) = (0, 0, 0, 0);
            return Some(serde_json::to_vec(&LineRef::Entry(&bare)));
        }
    }
}

impl Read for ListText<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos >= self.buf.len() {
            let Some(line) = self.line() else {
                return Ok(0);
            };
            self.buf = line.map_err(io::Error::other)?;
            // What a restore would not read must not become a backup.
            if self.buf.len() > LINE_MAX {
                return Err(io::Error::other("a file has too many pieces for the list. Give bigger packs with --pack-mib"));
            }
            self.buf.push(b'\n');
            self.bytes += self.buf.len() as u64;
            if self.bytes > LIST_BYTES_MAX {
                return Err(io::Error::other("the folder holds too many files for one list. Back up the folders in it one by one"));
            }
            self.pos = 0;
        }
        let rest = self.buf.get(self.pos..).unwrap_or(&[]);
        let n = rest.len().min(out.len());
        if let (Some(to), Some(from)) = (out.get_mut(..n), rest.get(..n)) {
            to.copy_from_slice(from);
        }
        self.pos += n;
        Ok(n)
    }
}

/// Reads a list from the bytes it is given.
#[derive(Default)]
pub struct ListParser {
    list: Listing,
    line: Vec<u8>,
    lines: usize,
    bytes: u64,
    ended: Option<u64>,
    problem: Option<String>,
}

impl ListParser {
    fn take_line(&mut self) -> Result<(), String> {
        let line = std::mem::take(&mut self.line);
        self.lines += 1;
        if self.ended.is_some() {
            return Err("there is text after its last line".to_string());
        }
        let parsed: Line = serde_json::from_slice(&line).map_err(|e| {
            // The words of the parser can hold bytes of the line.
            let why: String = e.to_string().chars().filter(|c| !c.is_control()).take(200).collect();
            format!("line {} is not one of a list: {why}", self.lines)
        })?;
        match parsed {
            Line::Head(head) => {
                if self.lines != 1 {
                    return Err("it has two first lines".to_string());
                }
                if head.v != LIST_VERSION {
                    return Err(format!("it is of version {}, and this program reads version {LIST_VERSION}", head.v));
                }
                self.list.head = head;
            }
            _ if self.lines == 1 => return Err("its first line is missing".to_string()),
            Line::Pack(pack) => {
                if self.list.packs.len() >= PACKS_MAX {
                    return Err(format!("it names more than {PACKS_MAX} packs"));
                }
                self.list.packs.push(pack);
            }
            Line::Entry(entry) => {
                if self.list.entries.len() >= ENTRIES_MAX {
                    return Err(format!("it holds more than {ENTRIES_MAX} entries"));
                }
                self.list.entries.push(entry);
            }
            Line::End(count) => self.ended = Some(count),
        }
        Ok(())
    }

    /// The list, when all of it was there.
    ///
    /// # Errors
    ///
    /// What is wrong with it, as the end of a sentence that starts with "the list of the backup is
    /// not usable: ".
    pub fn finish(self) -> Result<Listing, String> {
        if let Some(problem) = self.problem {
            return Err(problem);
        }
        if !self.line.is_empty() || self.ended != Some(self.list.entries.len() as u64) {
            return Err("it is cut".to_string());
        }
        Ok(self.list)
    }
}

impl Write for ListParser {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.problem.is_some() {
            return Ok(buf.len());
        }
        self.bytes += buf.len() as u64;
        if self.bytes > LIST_BYTES_MAX {
            self.problem = Some(format!("it is longer than {LIST_BYTES_MAX} bytes"));
            self.list = Listing::default();
            return Ok(buf.len());
        }
        let mut rest = buf;
        while !rest.is_empty() {
            let (part, ended, after) = match rest.iter().position(|b| *b == b'\n') {
                Some(at) => (rest.get(..at).unwrap_or(&[]), true, rest.get(at + 1..).unwrap_or(&[])),
                None => (rest, false, &[][..]),
            };
            if self.line.len() + part.len() > LINE_MAX {
                self.problem = Some(format!("a line is longer than {LINE_MAX} bytes"));
                break;
            }
            self.line.extend_from_slice(part);
            if ended {
                if let Err(problem) = self.take_line() {
                    self.problem = Some(problem);
                    break;
                }
            }
            rest = after;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn good_part(part: &[u8]) -> bool {
    let plain = !part.is_empty() && part != b"." && part != b".." && !part.contains(&0);
    // On Windows a name with one of these is another place: a drive, a stream of a file, a folder below.
    plain && !(cfg!(windows) && part.iter().any(|b| matches!(b, b'\\' | b':')))
}

/// Whether a name of a pack can stand in the name of an object.
#[must_use]
pub fn good_pack(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn check_file(entry: &Entry, packs: &[Pack]) -> Result<(), &'static str> {
    if entry.sha256.len() != 64 || !entry.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err("has no usable SHA-256");
    }
    let mut total = 0u64;
    let mut last: Option<u32> = None;
    for (pack, offset, length) in &entry.pieces {
        let inside = packs
            .get(*pack as usize)
            .is_some_and(|p| *length > 0 && offset.checked_add(*length).is_some_and(|end| end <= p.bytes));
        if !inside || last.is_some_and(|before| before >= *pack) {
            return Err("names a piece that is not in its pack");
        }
        last = Some(*pack);
        total = total.checked_add(*length).ok_or("is larger than a file can be")?;
    }
    if total != entry.size {
        return Err("has pieces that do not add up to its size");
    }
    Ok(())
}

/// Checks a list that came from the drive.
///
/// # Errors
///
/// What is wrong with it, as [`ListParser::finish`].
pub fn check(list: &Listing) -> Result<(), String> {
    if list.entries.len() > ENTRIES_MAX || list.packs.len() > PACKS_MAX {
        return Err(format!("it holds more than {ENTRIES_MAX} entries or {PACKS_MAX} packs"));
    }
    if let Some(bad) = list.packs.iter().find(|p| !good_pack(&p.name)) {
        return Err(format!("\"{}\" is not a name of a pack", bad.name.chars().filter(|c| !c.is_control()).take(80).collect::<String>()));
    }
    if list.packs.iter().map(|p| p.name.as_str()).collect::<HashSet<_>>().len() != list.packs.len() {
        return Err("it names a pack twice".to_string());
    }
    if !list.entries.first().is_some_and(|e| e.path.0.is_empty() && e.kind == Kind::Folder) {
        return Err("it does not start with the folder itself".to_string());
    }
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut folders: HashSet<&[u8]> = HashSet::new();
    let mut files: HashSet<&[u8]> = HashSet::new();
    for entry in &list.entries {
        let path = entry.path.0.as_slice();
        let bad = |why: &str| Err(format!("\"{}\" {why}", entry.path.shown()));
        if path.len() > PATH_BYTES_MAX || (!path.is_empty() && !path.split(|b| *b == b'/').all(good_part)) {
            return bad("is not a path below the folder");
        }
        if !seen.insert(path) {
            return bad("is there twice");
        }
        if entry.path.parent().is_some_and(|parent| !folders.contains(parent)) {
            return bad("comes before the folder it is in");
        }
        match entry.kind {
            Kind::Folder => {
                folders.insert(path);
            }
            Kind::File => {
                if let Err(why) = check_file(entry, &list.packs) {
                    return bad(why);
                }
                files.insert(path);
            }
            Kind::Link => {
                if !entry.link.as_ref().is_some_and(|l| !l.0.is_empty() && !l.0.contains(&0)) {
                    return bad("is a link to nothing");
                }
            }
            Kind::Same | Kind::Unread => {}
        }
    }
    for entry in list.entries.iter().filter(|e| e.kind == Kind::Same) {
        if !entry.link.as_ref().is_some_and(|l| files.contains(l.0.as_slice())) {
            return Err(format!("\"{}\" is a second name of a file that is not in it", entry.path.shown()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "dir_list_test.rs"]
mod dir_list_test;
