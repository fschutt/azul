//! The files of a commit, read as a list and judged before anybody uses them. A repository is written by strangers: a name in it can be `..`, `.git` or
//! `git~1` (the short name that Windows gives `.git`), and a link in it can lead to `/etc/passwd`. Here such a commit is refused as a whole, with the name of
//! what is wrong, on every system in the same way.
//!
//! The rules do not rely on those of `gix`: a fault there must not write a file into the wrong place.

use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    path::Path,
    time::{Duration, Instant},
};

use gix::{
    objs::Kind as ObjectKind,
    odb::{Header, HeaderExt},
    prelude::FindExt,
};

use crate::{
    git_config::Settings,
    git_wire::{plain_text, Address, Fault as Fetching, Id, KIND},
};

/// What the files of one commit may be.
#[derive(Clone, Debug)]
pub struct Limits {
    pub entries: usize,
    /// How deep a folder lies.
    pub depth: usize,
    /// The bytes of all paths and of the targets of all links: what the list takes in memory. Folders that are the same object are one in the pack, and here
    /// each has its own paths.
    pub list: usize,
    /// The bytes of a path.
    pub path: usize,
    /// The bytes of one file.
    pub file: u64,
    /// The bytes of all files.
    pub files: u64,
    /// The bytes that are read of the targets of links, when each link is followed to its end.
    pub links: usize,
    /// How long the list of the files may take. A small object can be the difference to one of 500 MB, and a commit can name it a million times.
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { entries: 1_000_000, depth: 128, list: 256 << 20, path: 2_048, file: 512 << 20, files: 32 << 30, links: 4 << 20, time: Duration::from_secs(300) }
    }
}

/// The bytes of a folder, of a commit and of the target of a link.
const LARGEST_FOLDER: u64 = 64 << 20;
const LARGEST_COMMIT: u64 = 4 << 20;
const LONGEST_TARGET: u64 = 4_096;
/// The bytes of `.gitmodules`.
const LARGEST_MODULES: u64 = 1 << 20;

/// What is wrong with a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BadName {
    Empty,
    /// `.` or `..`
    Dots,
    /// A `/` or a zero byte in the name of one file.
    Sign,
    NotUtf8,
    /// A name that some system takes for `.git`: `.GIT`, `git~1`, `.git .`, `.git::$INDEX_ALLOCATION`.
    Repository,
    /// Windows cannot have a file of this name: `aux.txt`, `a:b`, `a\b`, a dot or a blank at the end.
    NotOnWindows,
}

/// Why the files of a commit are not used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The repository lacks an object of the commit, or it cannot be read.
    Lacks { id: Id, path: String },
    Unreadable { path: String, why: String },
    Name { path: String, what: BadName },
    /// Two entries of one folder have the same name.
    Twice(String),
    /// Something that is no file, no folder, no link and no submodule.
    Mode { path: String, mode: u16 },
    /// A link that leads out of the files of the commit, on some disk at least.
    LinkOut { path: String, target: String },
    /// Following the links of the commit takes too long.
    LinksTooLong(usize),
    TooLate(Duration),
    ListTooLarge(usize),
    /// `.gitmodules`, `.gitattributes` or `.gitignore` as a link: git reads through none of them.
    LinkedSettings(String),
    TooMany(usize),
    TooDeep { path: String, most: usize },
    TooLong { path: String, most: usize },
    TooLarge { path: String, most: u64 },
    AllTooLarge(u64),
    /// `.gitmodules` cannot be read.
    Modules(String),
}

impl fmt::Display for Refused {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |path: &str| plain_text(path.as_bytes(), 200);
        match self {
            Refused::Lacks { id, path } => write!(to, "the repository lacks {id} ({})", shown(path)),
            Refused::Unreadable { path, why } => write!(to, "{} cannot be read: {}", shown(path), shown(why)),
            Refused::Name { path, what } => {
                write!(to, "the commit has a file with the name {:?}, which is refused: ", shown(path))?;
                to.write_str(match what {
                    BadName::Empty => "the name is empty",
                    BadName::Dots => "it leads into another folder",
                    BadName::Sign => "it has a sign that no name can have",
                    BadName::NotUtf8 => "it is not UTF-8",
                    BadName::Repository => "a system can take it for .git, and what stands there decides what git starts",
                    BadName::NotOnWindows => "Windows has no file of this name",
                })
            }
            Refused::Twice(path) => write!(to, "the commit has {:?} twice", shown(path)),
            Refused::Mode { path, mode } => write!(to, "{:?} is no file, no folder and no link (mode {mode:o})", shown(path)),
            Refused::LinkOut { path, target } => write!(to, "the link {:?} can lead out of the repository, to {:?}", shown(path), shown(target)),
            Refused::LinksTooLong(most) => write!(to, "the links of the commit lead over each other for more than {most} bytes"),
            Refused::TooLate(time) => write!(to, "the list of the files of the commit was not read in {} s", time.as_secs()),
            Refused::ListTooLarge(most) => write!(to, "the names of the files of the commit have more than {most} bytes"),
            Refused::LinkedSettings(path) => write!(to, "{:?} is a link, and git reads it only as a file", shown(path)),
            Refused::TooMany(most) => write!(to, "the commit has more than {most} files and folders"),
            Refused::TooDeep { path, most } => write!(to, "{:?} lies more than {most} folders deep", shown(path)),
            Refused::TooLong { path, most } => write!(to, "the path {:?} is longer than {most} bytes", shown(path)),
            Refused::TooLarge { path, most } => write!(to, "{:?} is larger than {most} bytes", shown(path)),
            Refused::AllTooLarge(most) => write!(to, "the files of the commit are larger than {most} bytes"),
            Refused::Modules(why) => write!(to, ".gitmodules cannot be read: {}", shown(why)),
        }
    }
}

/// The objects of a repository.
pub struct Objects(gix::odb::Handle);

impl Objects {
    /// `folder`: the `objects` of a repository. `largest`: the most memory that one object gets.
    pub fn at(folder: &Path, largest: u64) -> std::io::Result<Objects> {
        let options = gix::odb::store::init::Options { alloc_limit_bytes: Some(usize::try_from(largest).unwrap_or(usize::MAX)), ..Default::default() };
        gix::odb::at_opts(folder, KIND, None, options).map(Objects)
    }

    /// The content of an object that is a `kind` of at most `most` bytes. `path` is for the message.
    pub fn read(&self, id: Id, kind: ObjectKind, most: u64, path: &str) -> Result<Vec<u8>, Refused> {
        let (found, size) = self.about(id, path)?;
        if found != kind {
            return Err(Refused::Unreadable { path: path.to_string(), why: format!("it is a {found} and not a {kind}") });
        }
        if size > most {
            return Err(Refused::TooLarge { path: path.to_string(), most });
        }
        let mut buffer = Vec::new();
        let read = self.0.find(id.raw(), &mut buffer).map(|data| data.data.len()).map_err(|e| Refused::Unreadable { path: path.to_string(), why: e.to_string() })?;
        buffer.truncate(read);
        Ok(buffer)
    }

    /// What an object is and how many bytes it has, if it is here.
    pub fn find(&self, id: Id) -> Result<Option<(ObjectKind, u64)>, gix::Error> {
        self.0.try_header(id.raw()).map(|found| found.map(|header| (header.kind(), header.size())))
    }

    /// What an object is, and its bytes.
    pub fn about(&self, id: Id, path: &str) -> Result<(ObjectKind, u64), Refused> {
        let lacks = |_| Refused::Lacks { id, path: path.to_string() };
        self.0.header(id.raw()).map(|header| (header.kind(), header.size())).map_err(lacks)
    }
}

/// What stands at a path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    File(Id),
    /// A file that can be started.
    Program(Id),
    /// A link, with what it leads to.
    Link(String),
    /// The commit of another repository.
    Module(Id),
}

/// The files of a commit by their paths. Folders are in the paths and not on their own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tree(pub BTreeMap<String, What>);

/// A name without what a system overlooks: the blanks and dots at its end and what follows a `:` (NTFS), and the hidden signs that HFS+ drops.
fn as_a_system_sees_it(name: &str) -> String {
    let is_dropped = |sign: &char| matches!(sign, '\u{200c}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{206a}'..='\u{206f}' | '\u{feff}');
    let seen: String = name.chars().filter(|sign| !is_dropped(sign)).collect();
    seen.split(':').next().unwrap_or("").trim_end_matches([' ', '.']).to_lowercase()
}

/// Whether some system opens `.git` by this name.
fn is_repository(name: &str) -> bool {
    // a `\` ends the name of a folder on Windows
    name.split('\\').map(as_a_system_sees_it).any(|seen| {
        let is_short = seen.strip_prefix("git~").is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        seen == ".git" || is_short
    })
}

/// Whether Windows has no file of this name, or another one: `con`, `nul.txt`, `a:b`. The number of a port may also be a raised 1, 2 or 3 (the three signs
/// behind the 9).
fn is_not_on_windows(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_lowercase();
    let is_device = ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&stem.as_str())
        || ["com", "lpt"].iter().any(|port| stem.strip_prefix(port).is_some_and(|number| number.chars().count() == 1 && number.chars().all(|sign| "123456789\u{b9}\u{b2}\u{b3}".contains(sign))));
    is_device || name.ends_with([' ', '.']) || name.chars().any(|sign| u32::from(sign) < 32 || "<>:\"|?*\\".contains(sign))
}

/// Judges the name of one entry of a folder. `is_windows` is an argument so that the rules of Windows have a test on every system.
pub fn judged(name: &[u8], is_windows: bool) -> Result<&str, BadName> {
    if name.is_empty() {
        return Err(BadName::Empty);
    }
    if name.contains(&b'/') || name.contains(&0) {
        return Err(BadName::Sign);
    }
    let name = std::str::from_utf8(name).map_err(|_| BadName::NotUtf8)?;
    if [".", ".."].contains(&name) || (is_windows && name.split('\\').any(|part| [".", ".."].contains(&part))) {
        return Err(BadName::Dots);
    }
    if is_repository(name) {
        return Err(BadName::Repository);
    }
    if is_windows && is_not_on_windows(name) {
        return Err(BadName::NotOnWindows);
    }
    Ok(name)
}

/// The steps that a link may take over other links.
const MOST_HOPS: usize = 64;

/// Where a link leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leads {
    /// To a place in the commit, or nowhere.
    Inside,
    /// Out of the commit or into `.git`, on some disk at least.
    Out,
    /// The bytes for all links of the commit are used up.
    TooLong,
}

/// What a link meets on its way.
enum Met<'a> {
    Folder,
    Link(&'a str),
    /// A file, or a name that the commit does not have.
    End,
}

impl Tree {
    /// The files of a commit. Every object that belongs to it is there, and each of them is within the limits.
    pub fn of(objects: &Objects, commit: Id, limits: &Limits) -> Result<Tree, Refused> {
        let text = objects.read(commit, ObjectKind::Commit, LARGEST_COMMIT, "the commit")?;
        let top = gix::objs::CommitRefIter::from_bytes(&text, KIND).tree_id().map_err(|e| Refused::Unreadable { path: "the commit".to_string(), why: e.to_string() })?;
        Tree::below(objects, Id::of(top), limits, cfg!(windows))
    }

    fn below(objects: &Objects, top: Id, limits: &Limits, is_windows: bool) -> Result<Tree, Refused> {
        let until = Instant::now() + limits.time;
        let in_time = || if Instant::now() < until { Ok(()) } else { Err(Refused::TooLate(limits.time)) };
        let mut list = 0;
        let mut listed = |text: &str| {
            list += text.len();
            if list > limits.list { Err(Refused::ListTooLarge(limits.list)) } else { Ok(()) }
        };
        let mut found = BTreeMap::new();
        let (mut count, mut bytes) = (0usize, 0u64);
        let mut folders = vec![(String::new(), top, 0usize)];
        while let Some((folder, id, depth)) = folders.pop() {
            in_time()?;
            let data = objects.read(id, ObjectKind::Tree, LARGEST_FOLDER, if folder.is_empty() { "the first folder" } else { &folder })?;
            let mut names = HashSet::new();
            for entry in gix::objs::TreeRefIter::from_bytes(&data, KIND) {
                let entry = entry.map_err(|e| Refused::Unreadable { path: folder.clone(), why: e.to_string() })?;
                let whole = |name: &str| if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
                let name: &[u8] = entry.filename.as_ref();
                let path = whole(judged(name, is_windows).map_err(|what| Refused::Name { path: whole(&String::from_utf8_lossy(name)), what })?);
                if !names.insert(name.to_vec()) {
                    return Err(Refused::Twice(path));
                }
                in_time()?;
                count += 1;
                if count > limits.entries {
                    return Err(Refused::TooMany(limits.entries));
                }
                if path.len() > limits.path {
                    return Err(Refused::TooLong { path, most: limits.path });
                }
                listed(&path)?;
                let id = Id::of(entry.oid.to_owned());
                let mode = entry.mode.value();
                let mut file = |id: Id, path: &str| {
                    let (kind, size) = objects.about(id, path)?;
                    if kind != ObjectKind::Blob {
                        return Err(Refused::Unreadable { path: path.to_string(), why: format!("it is a {kind} and not a file") });
                    }
                    if size > limits.file {
                        return Err(Refused::TooLarge { path: path.to_string(), most: limits.file });
                    }
                    bytes = bytes.saturating_add(size);
                    if bytes > limits.files { Err(Refused::AllTooLarge(limits.files)) } else { Ok(id) }
                };
                let what = match mode {
                    0o040_000 => {
                        if depth >= limits.depth {
                            return Err(Refused::TooDeep { path, most: limits.depth });
                        }
                        folders.push((path, id, depth + 1));
                        continue;
                    }
                    // the second one is written by old programs, and git takes it for the first
                    0o100_644 | 0o100_664 => What::File(file(id, &path)?),
                    0o100_755 => What::Program(file(id, &path)?),
                    0o120_000 => {
                        if [".gitmodules", ".gitattributes", ".gitignore"].contains(&as_a_system_sees_it(&String::from_utf8_lossy(name)).as_str()) {
                            return Err(Refused::LinkedSettings(path));
                        }
                        let target = objects.read(id, ObjectKind::Blob, LONGEST_TARGET, &path)?;
                        let target = String::from_utf8(target).map_err(|_| Refused::Name { path: path.clone(), what: BadName::NotUtf8 })?;
                        listed(&target)?;
                        What::Link(target)
                    }
                    0o160_000 => What::Module(id),
                    mode => return Err(Refused::Mode { path, mode }),
                };
                found.insert(path, what);
            }
        }
        let tree = Tree(found);
        tree.links_stay_inside(limits.links, &in_time, is_windows)?;
        Ok(tree)
    }

    fn links_stay_inside(&self, most: usize, in_time: &dyn Fn() -> Result<(), Refused>, is_windows: bool) -> Result<(), Refused> {
        let mut left = most;
        for (path, what) in &self.0 {
            if let What::Link(target) = what {
                in_time()?;
                match self.leads(path, target, &mut left, is_windows) {
                    Leads::Inside => {}
                    Leads::Out => return Err(Refused::LinkOut { path: path.clone(), target: target.clone() }),
                    Leads::TooLong => return Err(Refused::LinksTooLong(most)),
                }
            }
        }
        Ok(())
    }

    /// What the commit has at a path, in exactly this spelling. A submodule is a folder too.
    fn met(&self, path: &str) -> Met<'_> {
        match self.0.get(path) {
            Some(What::Link(target)) => Met::Link(target),
            Some(What::Module(_)) => Met::Folder,
            Some(What::File(_) | What::Program(_)) => Met::End,
            None => {
                let below = format!("{path}/");
                let is_folder = self.0.range(below.clone()..).next().is_some_and(|(first, _)| first.starts_with(&below));
                if is_folder { Met::Folder } else { Met::End }
            }
        }
    }

    /// Follows a link as a system does, over the other links of the commit: `y -> x/..` leads somewhere else when `x` is a link too. It takes at most `left`
    /// bytes of targets.
    ///
    /// Names are compared letter by letter, and a disk can take two names of the commit for one: with `D -> .` a Mac also finds `d`, and `d/..` is then the
    /// folder above the commit. So behind a name that the commit does not have, no `..` is allowed. A commit that has the folder `d` and the link `D` passes
    /// here, and [`crate::git_files::write`] refuses it when it finds the name taken. So whoever writes the files of a commit that was judged here takes that
    /// function, and not git or cargo.
    fn leads(&self, path: &str, target: &str, left: &mut usize, is_windows: bool) -> Leads {
        let parts = |text: &str| -> Option<Vec<String>> {
            let is_whole = text.starts_with('/') || text.contains('\0') || (is_windows && (text.starts_with('\\') || text.contains(':')));
            (!is_whole).then(|| text.split(|sign| sign == '/' || (is_windows && sign == '\\')).filter(|part| !part.is_empty() && *part != ".").map(str::to_string).rev().collect())
        };
        // names alone lead no way up, and each link that they meet is judged on its own
        let by_names = |rest: &[String]| if rest.iter().any(|part| part == ".." || is_repository(part)) { Leads::Out } else { Leads::Inside };
        // always a folder of the commit
        let mut at: Vec<String> = path.split('/').map(str::to_string).collect();
        at.pop();
        let mut rest = Vec::new();
        let mut next = target;
        for _ in 0..=MOST_HOPS {
            let Some(less) = left.checked_sub(next.len()) else { return Leads::TooLong };
            *left = less;
            let Some(more) = parts(next) else { return Leads::Out };
            rest.extend(more);
            next = loop {
                let Some(part) = rest.pop() else { return Leads::Inside };
                if part == ".." {
                    if at.pop().is_none() {
                        return Leads::Out;
                    }
                    continue;
                }
                if is_repository(&part) {
                    return Leads::Out;
                }
                at.push(part);
                match self.met(&at.join("/")) {
                    Met::Folder => {}
                    Met::End => return by_names(&rest),
                    Met::Link(target) => {
                        at.pop();
                        break target;
                    }
                }
            };
        }
        // a circle, or a longer row of links than a system follows
        by_names(&rest)
    }
}

/// A submodule of a commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    pub path: String,
    pub address: Address,
    pub commit: Id,
}

/// The submodules of a commit that are fetched with it. One with `update = none` is not among them, and neither is one that `.gitmodules` does not name:
/// git and cargo leave them out too. `from` is the address of the repository, for an address like `../napi.git`.
pub fn modules(objects: &Objects, tree: &Tree, from: &Address) -> Result<Vec<Module>, Refused> {
    let commits: Vec<(&String, Id)> = tree.0.iter().filter_map(|(path, what)| if let What::Module(id) = what { Some((path, *id)) } else { None }).collect();
    let id = match tree.0.get(".gitmodules") {
        Some(What::File(id) | What::Program(id)) if !commits.is_empty() => *id,
        Some(_) | None => return Ok(Vec::new()),
    };
    let text = objects.read(id, ObjectKind::Blob, LARGEST_MODULES, ".gitmodules")?;
    let settings = Settings::read(&String::from_utf8_lossy(&text)).map_err(|fault| Refused::Modules(fault.to_string()))?;
    let mut found = Vec::new();
    for name in settings.parts("submodule") {
        let of = |what: &str| settings.last("submodule", Some(name), what);
        let Some((path, commit)) = of("path").and_then(|path| commits.iter().find(|(at, _)| at.as_str() == path)) else { continue };
        if of("update") == Some("none") {
            continue;
        }
        let address = of("url").ok_or_else(|| Refused::Modules(format!("{path} has no address")))?;
        let address = from.join(address).map_err(|why: Fetching| Refused::Modules(format!("{path}: {why}")))?;
        found.push(Module { path: (*path).clone(), address, commit: *commit });
    }
    Ok(found)
}

#[cfg(test)]
#[path = "git_tree_test.rs"]
mod tests;
