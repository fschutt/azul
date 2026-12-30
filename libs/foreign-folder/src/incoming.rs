//! The git repositories among files that come from a drive. Every way that writes such files to this computer asks here: the sync, the copy of a folder and
//! `azdrive get`. What comes and what stays on the drive is the list in [`crate::carried`].

use std::{collections::BTreeSet, fmt, fs, io, path::Path};

use azlin_beneath::{BeneathError, Dir, FileId, Kind, Stat, Tri};
use unicode_normalization::UnicodeNormalization as _;

use crate::{
    carried::{author, carried_of, is_carried_folder, is_name_of_a_ref, Author, Carried, Content, Held, Of, CONFIG_BYTES},
    place::repositories_by_content,
};

/// What the report says of each repository that came without them.
pub static SETTINGS_STAY: &str = "settings and hooks of this repository stay on the drive, because they can start programs";

/// The folders that git takes for a repository when all files have come.
#[derive(Clone, Debug, Default)]
pub struct Repositories {
    found: BTreeSet<String>,
}

impl Repositories {
    /// `ways` is every name that lies there, and every name that comes: a drive can bring `HEAD` into a folder that has `objects` and `refs` already.
    pub fn among<'a>(ways: impl IntoIterator<Item = &'a str>) -> Repositories {
        Repositories { found: repositories_by_content(ways).into_iter().map(str::to_string).collect() }
    }

    /// The same for files with a folder `.git` among them. It counts also when it is no repository yet, because `git init` keeps the settings that it finds.
    #[must_use]
    pub fn with_checkouts(ways: &BTreeSet<String>) -> Repositories {
        let mut all = Repositories::among(ways.iter().map(String::as_str));
        let folders = ways.iter().flat_map(|way| above(way)).filter(|folder| Of::folder(folder) == Of::Checkout);
        all.found.extend(folders.map(str::to_string));
        all
    }

    #[must_use]
    pub fn folders(&self) -> &BTreeSet<String> {
        &self.found
    }

    /// The one of them that `key` is in.
    #[must_use]
    pub fn around(&self, key: &str) -> Option<&String> {
        above(key).find_map(|folder| self.found.get(folder))
    }

    /// The repository that the file `key` is in, and what becomes of the file.
    #[must_use]
    pub fn what_of(&self, key: &str, content: Content<'_>) -> Option<(&str, Carried)> {
        let folder = self.around(key)?;
        Some((folder, carried_of(Of::folder(folder), way_in(folder, key), content)))
    }

    /// Whether the file `key` with this content is one with data, when a repository of these is around it.
    ///
    /// # Errors
    ///
    /// [`Stays`]: it is not written.
    pub fn takes(&self, key: &str, content: Content<'_>) -> Result<(), Stays> {
        self.what_of(key, content).map_or(Ok(()), |(_, what)| is_data(what))
    }

    /// [`can_come`], and the content also for a repository of which only a part has come. `key` is the file as these names call it.
    ///
    /// # Errors
    ///
    /// As [`can_come`].
    pub fn can_come(&self, key: &str, way: &[Dir], missing: &str, content: Content<'_>) -> Result<(), Stays> {
        self.takes(key, content)?;
        can_come(way, missing, New::File(content))
    }

    /// The same before the file is fetched, so that one that stays on the drive is not fetched for nothing. What lies in the folder already is no reason yet:
    /// it counts only for a `HEAD` that git can read, and that is seen in its content.
    ///
    /// # Errors
    ///
    /// As [`can_come`].
    pub fn can_be_fetched(&self, key: &str, way: &[Dir], missing: &str) -> Result<(), Stays> {
        match self.can_come(key, way, missing, Content::Unread) {
            Err(Stays::LiesHere(_)) => Ok(()),
            answer => answer,
        }
    }
}

/// Why a file from a drive is not written to this place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stays {
    /// It is a setting or a hook of a repository.
    Settings,
    /// Its name is one of a file with data, and git writes something else into such a file.
    Content,
    /// It is a link in a repository. git makes none there.
    Link,
    /// It lies on this disk already and would come into a repository under a new name. Nobody has looked into it.
    Moved,
    /// It would make a repository of a folder in which this lies, and git would read it.
    LiesHere(String),
    /// Nobody knows what lies there.
    Unreadable(String),
}

impl fmt::Display for Stays {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stays::Settings => f.write_str("settings and hooks of the git repository stay on the drive"),
            Stays::Content => f.write_str("it is no file of this name as git writes one; it stays on the drive"),
            Stays::Link => f.write_str("it is a link in a git repository; it stays on the drive"),
            Stays::Moved => f.write_str("it would come into a git repository under this name"),
            Stays::LiesHere(name) => write!(f, "{name:?} lies in the folder already, and git would read it as a setting of this repository"),
            Stays::Unreadable(why) => write!(f, "the folder cannot be looked at: {why}"),
        }
    }
}

/// What is to come to a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum New<'a> {
    File(Content<'a>),
    Link,
    /// An empty folder.
    Folder,
    /// A file or a folder from another place of this disk, with everything in it.
    Moved,
    /// A folder that stays in its place and gets other letters, with everything in it: `Fix` becomes `fix`.
    Respelled,
}

/// What git obeys beside a `HEAD`. Only for a folder that has no `objects` or no `refs` yet: the person can make these two at any time.
static OBEYED: [&str; 8] = ["config", "config.worktree", "hooks", "info", "commondir", "modules", "worktrees", INFO];

/// The folder with the file that names other folders with objects.
const INFO: &str = "objects/info";

/// The names in the folder of a repository that this file knows.
static PARTS: [&str; 10] = ["HEAD", "objects", "refs", "config", "config.worktree", "hooks", "info", "commondir", "modules", "worktrees"];

/// Where a place is, as git sees it with the new file.
enum Around<'w> {
    /// git reads nothing there.
    Nothing,
    /// In a folder that git takes for a repository. `folder` is `None` for one that is made together with the file.
    Repository { folder: Option<&'w Dir>, of: Of, inside: String },
    /// It has the name `HEAD`, in a folder without `objects` or without `refs`.
    Head(&'w Dir),
    /// It is `objects` beside such a `HEAD`.
    Objects,
    /// It is a setting beside such a `HEAD`, when git can read this one.
    Setting,
}

/// Whether `what` can be written to `missing` below the last folder of `way`. Every way that brings files of a drive to this disk asks this, right before the
/// file is written, with the open folders that it is written through.
///
/// The answer goes by what git finds on this disk and not by the names of the drive. Example: a drive has the repository `design` and somebody adds the file
/// `de\u{17f}ign/hooks/pre-receive`. By its name it is in no repository, but a Mac opens `design` for it. Only for a name that is not there yet the letters
/// decide. Nothing is tried out in the folder: the watcher of a synced folder would take that for a change of the person.
///
/// `way` are the folders that are there, the outermost first, each one in the one before. `missing` are the names below the last of them: folders that are made
/// for the file, and the file.
///
/// # Errors
///
/// [`Stays`]: the file is not written, and no folder is made for it.
pub fn can_come(way: &[Dir], missing: &str, what: New<'_>) -> Result<(), Stays> {
    match around(way, missing)? {
        Around::Nothing => Ok(()),
        Around::Repository { folder, of, inside } => decide(folder, of, &inside, what),
        Around::Setting => Err(Stays::Settings),
        // one that is made here has no `info` in it
        Around::Objects => match what {
            New::File(_) | New::Folder => Ok(()),
            New::Link => Err(Stays::Link),
            New::Moved | New::Respelled => Err(Stays::Moved),
        },
        Around::Head(folder) => {
            match what {
                // git reads only a file
                New::Folder => return Ok(()),
                New::File(Content::Whole(start) | Content::Start(start)) if !is_head(start) => return Ok(()),
                New::File(_) | New::Link | New::Moved | New::Respelled => {}
            }
            for name in OBEYED {
                if lies(folder, name)? && (name != "config" || !is_ours(folder)?) {
                    return Err(Stays::LiesHere(name.to_string()));
                }
            }
            Ok(())
        }
    }
}

/// [`can_come`] for a path that the person chose. Its folders can be links of the person, and the ones above it count too.
///
/// # Errors
///
/// As [`can_come`].
pub fn can_come_to(path: &Path, what: New<'_>) -> Result<(), Stays> {
    let (way, missing) = way_to(path)?;
    can_come(&way, &missing, what)
}

/// [`can_come_to`] once more, right before the file gets the name `name` in `folder`, which is open. A large file can take an hour to come, and a sync can bring
/// the rest of a repository into the folder in this hour. The answer is about the open folder: when its path leads to another one by now, the file does not come.
///
/// # Errors
///
/// As [`can_come`].
pub fn can_come_into(folder: &Dir, name: &str, what: New<'_>) -> Result<(), Stays> {
    let (way, missing) = way_to(&folder.path().join(name))?;
    let id = folder.stat().map_err(|why| unreadable(&why))?.id();
    let is_there = match way.last() {
        Some(there) if missing == name => !there.stat().map_err(|why| unreadable(&why))?.id().same(&id).is_different(),
        Some(_) | None => false,
    };
    if !is_there {
        return Err(Stays::Unreadable(String::from("it was moved or replaced while the file was on its way")));
    }
    can_come(&way, &missing, what)
}

/// Whether git takes a folder around `path` for a repository, when a file is there too. For a copy that keeps the settings of a repository beside it, in a
/// folder that must be none.
///
/// # Errors
///
/// [`Stays::Unreadable`].
pub fn is_in_repository(path: &Path) -> Result<bool, Stays> {
    let (way, missing) = way_to(path)?;
    Ok(match around(&way, &missing)? {
        Around::Repository { .. } => true,
        Around::Nothing | Around::Head(_) | Around::Objects | Around::Setting => false,
    })
}

/// The open folders above `path`, as far as they are there, and the names that are not.
fn way_to(path: &Path) -> Result<(Vec<Dir>, String), Stays> {
    for folder in path.ancestors().skip(1) {
        let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
        let real = match fs::canonicalize(folder) {
            Ok(real) => real,
            Err(why) if why.kind() == io::ErrorKind::NotFound => continue,
            Err(why) => return Err(unreadable(&why)),
        };
        let mut way = Vec::new();
        for above in real.ancestors() {
            match Dir::open_following(above) {
                Ok(dir) => way.push(dir),
                // Some servers let nobody list `/home`. A name in it can be asked for all the same, as git does.
                Err(why) if why.kind() == io::ErrorKind::PermissionDenied && !way.is_empty() => {
                    let has_head = above.ancestors().any(|folder| folder.join("HEAD").symlink_metadata().is_ok());
                    if has_head {
                        return Err(unreadable(&why));
                    }
                    break;
                }
                Err(why) => return Err(unreadable(&why)),
            }
        }
        way.reverse();
        let missing: Vec<_> = path.strip_prefix(folder).unwrap_or(path).components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
        return Ok((way, missing.join("/")));
    }
    Ok((Vec::new(), String::new()))
}

fn around<'w>(way: &'w [Dir], missing: &str) -> Result<Around<'w>, Stays> {
    let Some(last) = way.last().filter(|_| !missing.is_empty()) else { return Ok(Around::Nothing) };
    // a folder `.git` that is made together with the file, or the file `.git`, which names a repository somewhere else
    let mut rest = missing;
    while !rest.is_empty() {
        let (name, inside) = rest.split_once('/').unwrap_or((rest, ""));
        if reads_as(last, name, &[GIT])?.is_some() {
            return Ok(Around::Repository { folder: None, of: Of::Checkout, inside: inside.to_string() });
        }
        rest = inside;
    }
    let mut inside = missing.to_string();
    for (at, folder) in way.iter().enumerate().rev() {
        // the name of the first step into the folder, as git knows it
        let first = inside.split('/').next().unwrap_or_default().to_string();
        let above = at.checked_sub(1).and_then(|above| way.get(above));
        let of = kind_of(above, folder)?;
        // Without a `HEAD` git looks at nothing in the folder, and most folders have none.
        let is_head_new = at + 1 == way.len() && could_be(&first, "HEAD");
        if of != Of::Checkout && !is_head_new && look(folder, "HEAD")?.is_none() {
            inside = format!("{}/{inside}", name_of(folder));
            continue;
        }
        let mut there = Vec::new();
        for part in PARTS {
            if let Some(stat) = look(folder, part)? {
                there.push((part, stat));
            }
        }
        let step = match way.get(at + 1) {
            Some(below) => {
                let id = below.stat().map_err(|why| unreadable(&why))?.id();
                there.iter().find(|(part, stat)| is_same(id, stat, &first, part)).map(|(part, _)| *part)
            }
            // without any part beside it, no name in this folder matters to git
            None if there.is_empty() => None,
            None => reads_as(folder, &first, &PARTS)?,
        };
        let has = |part: &str| step == Some(part) || there.iter().any(|(one, _)| *one == part);
        if of == Of::Checkout || (has("HEAD") && has("objects") && has("refs")) {
            return Ok(Around::Repository { folder: Some(folder), of, inside });
        }
        if step == Some("HEAD") && inside == first {
            return Ok(Around::Head(folder));
        }
        if has("HEAD") {
            let part = match step {
                Some("objects") if inside == first => Some(Around::Objects),
                Some("objects") if reads_info(way, at, &inside)? => Some(Around::Setting),
                Some(part) if OBEYED.contains(&part) => Some(Around::Setting),
                Some(_) | None => None,
            };
            if let Some(part) = part {
                if has_head(folder)? {
                    return Ok(part);
                }
            }
        }
        inside = format!("{}/{inside}", name_of(folder));
    }
    Ok(Around::Nothing)
}

const GIT: &str = ".git";

/// Whether git can take a file with this start for the `HEAD` of a repository. A folder with pictures can have a file `head` and a folder `info`, and these are
/// no parts of a repository. When the drive gives the file such a start later, it is asked for as a new one.
fn is_head(start: &[u8]) -> bool {
    start.starts_with(b"ref:") || (!start.is_empty() && start.iter().take(COMMIT_LENGTH).all(u8::is_ascii_hexdigit))
}

/// The letters of the shortest name that git gives a commit.
const COMMIT_LENGTH: usize = 40;

/// The same for the `HEAD` that lies in `folder`.
fn has_head(folder: &Dir) -> Result<bool, Stays> {
    match look(folder, "HEAD")?.map(|head| head.kind) {
        None | Some(Kind::Dir) => Ok(false),
        Some(Kind::File | Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other) => Ok(start_of(folder, "HEAD", COMMIT_LENGTH)?.is_none_or(|start| is_head(&start))),
    }
}

/// The first bytes of the file `name`; `None` for a link: the file that it names can get other bytes later.
fn start_of(folder: &Dir, name: &str, bytes: usize) -> Result<Option<Vec<u8>>, Stays> {
    use io::Read;
    let file = match folder.open_read(name) {
        Ok((file, _)) => file,
        Err(BeneathError::ThroughLink(_)) => return Ok(None),
        Err(why) => return Err(Stays::Unreadable(why.to_string())),
    };
    let mut start = Vec::new();
    file.take(bytes as u64).read_to_end(&mut start).map_err(|why| unreadable(&why))?;
    Ok(Some(start))
}

/// Whether a way through `objects` goes on to `info`. `at` is the folder with the `objects`.
fn reads_info(way: &[Dir], at: usize, inside: &str) -> Result<bool, Stays> {
    let Some(name) = inside.split('/').nth(1) else { return Ok(false) };
    match (way.get(at + 1), way.get(at + 2)) {
        (Some(objects), Some(second)) => {
            let id = second.stat().map_err(|why| unreadable(&why))?.id();
            Ok(look(objects, "info")?.is_some_and(|stat| is_same(id, &stat, name, "info")))
        }
        (Some(objects), None) => Ok(reads_as(objects, name, &["info"])?.is_some()),
        // `objects` is made together with the file, on the same disk as the folder that is there
        (None, _) => way.last().map_or(Ok(false), |folder| Ok(reads_as(folder, name, &["info"])?.is_some())),
    }
}

/// Which of `parts` git can find, once something with the name `name` is in `folder`. For what is there the disk says it. For a name that is not there yet the
/// answer goes by its letters, and is too careful for a disk that keeps the two names apart: such a file stays on the drive, and the report has a line for it.
fn reads_as(folder: &Dir, name: &str, parts: &[&'static str]) -> Result<Option<&'static str>, Stays> {
    let Some(there) = look(folder, name)? else { return Ok(parts.iter().find(|part| could_be(name, part)).copied()) };
    for part in parts {
        if look(folder, part)?.is_some_and(|stat| is_same(there.id(), &stat, name, part)) {
            return Ok(Some(*part));
        }
    }
    Ok(None)
}

/// Whether a disk could take `name` for `part`; `false` is certain. A disk that ignores upper and lower case goes by the tables of Unicode: a Mac finds
/// `config` for `con\u{fb01}g` and `hooks` for `hook\u{17f}`, and some servers also take the wide letters of a Japanese keyboard for the usual ones. So the
/// name is written with the letters of ASCII that Unicode has for its own. A sign without one is left out, because a disk can pass over a sign that nobody
/// sees. Then `con\u{fb01}g` could be `config`, and `\u{dc}bersicht` is nothing that git knows.
pub(crate) fn could_be(name: &str, part: &str) -> bool {
    // Windows leaves these out at the end
    let is_left_out = ['.', ' '];
    if name.is_ascii() {
        return name.trim_end_matches(is_left_out).eq_ignore_ascii_case(part);
    }
    // sharp s has its two letters in upper case only, and the dotted capital I its one in lower case
    let letters = name.nfkd().flat_map(char::to_lowercase).flat_map(char::to_uppercase);
    let ascii: String = letters.filter(char::is_ascii).collect();
    ascii.trim_end_matches(is_left_out).eq_ignore_ascii_case(part)
}

/// The files among these that git reads as the `HEAD` of a repository, now or when one more file comes: beside each lies something that git looks for there, for
/// example `objects` or `config`. For a copy that keeps every file: without its `HEAD` such a folder is one with files. `refs` alone does not count: git needs
/// `objects` too, and each repository has a `logs/HEAD` beside `logs/refs`, which is the list of what was checked out. After `git gc` all branches are in the
/// file `packed-refs`, and a list of files does not name `refs` at all.
///
/// ```
/// use azlin_foreign_folder::incoming::heads;
/// assert_eq!(heads(["a.git/HEAD", "a.git/config", "notes/HEAD", "notes/a.txt"]), ["a.git/HEAD"].into());
/// ```
pub fn heads<'w>(ways: impl IntoIterator<Item = &'w str>) -> BTreeSet<&'w str> {
    let (mut heads, mut read) = (Vec::new(), BTreeSet::new());
    for way in ways {
        let mut start = 0;
        for name in way.split('/') {
            let folder = &way[..start];
            start += name.len() + 1;
            if start > way.len() && could_be(name, "HEAD") {
                heads.push((folder, way));
            } else if PARTS.iter().any(|part| !matches!(*part, "HEAD" | "refs") && could_be(name, part)) {
                read.insert(folder);
            }
        }
    }
    heads.into_iter().filter(|(folder, _)| read.contains(folder)).map(|(_, way)| way).collect()
}

/// Whether a name means nothing to git, on any disk. Then the answer of [`can_come`] is the same for all files with such names in one folder.
#[must_use]
pub fn is_usual(name: &str) -> bool {
    !PARTS.iter().chain([&GIT]).any(|part| could_be(name, part))
}

/// Whether the folder or file `id` is the one that the disk finds for `part`. A disk that gives its files no numbers leaves the name.
fn is_same(id: FileId, part: &Stat, name: &str, called: &str) -> bool {
    match id.same(&part.id()) {
        Tri::Same => true,
        Tri::Different => false,
        Tri::Unknown => name.eq_ignore_ascii_case(called),
    }
}

/// Whether the folder is the `.git` of the one above it.
fn kind_of(above: Option<&Dir>, folder: &Dir) -> Result<Of, Stays> {
    let name = name_of(folder);
    let Some(above) = above else { return Ok(Of::folder(&name)) };
    let Some(git) = look(above, GIT)? else { return Ok(Of::Bare) };
    let id = folder.stat().map_err(|why| unreadable(&why))?.id();
    Ok(if is_same(id, &git, &name, GIT) { Of::Checkout } else { Of::Bare })
}

fn name_of(folder: &Dir) -> String {
    folder.path().file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The entry `name`, a link as the link; `None`: there is none.
fn look(folder: &Dir, name: &str) -> Result<Option<Stat>, Stays> {
    match folder.lstat(name) {
        Ok(stat) => Ok(Some(stat)),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(unreadable(&why)),
    }
}

/// Whether something lies at `way`, one or two names below `folder`.
fn lies(folder: &Dir, way: &str) -> Result<bool, Stays> {
    let Some((first, second)) = way.split_once('/') else { return Ok(look(folder, way)?.is_some()) };
    match folder.child(first) {
        Ok(inner) => lies(&inner, second),
        Err(why) if why.is_not_found() => Ok(false),
        // git goes through a link, and nobody here does
        Err(BeneathError::ThroughLink(_) | BeneathError::CrossesMount(_)) => Ok(true),
        Err(why) => Err(Stays::Unreadable(why.to_string())),
    }
}

fn unreadable(why: &io::Error) -> Stays {
    Stays::Unreadable(why.to_string())
}

fn decide(folder: Option<&Dir>, of: Of, way: &str, what: New<'_>) -> Result<(), Stays> {
    match what {
        New::File(content) => is_data(carried_of(of, way, content))?,
        New::Folder if is_carried_folder(way) => {}
        New::Folder => return Err(Stays::Settings),
        New::Link => return Err(Stays::Link),
        // The folder is one of branches already, and git takes nothing below `refs` for a setting. Any other one could be `hooks` now.
        New::Respelled if is_name_of_a_ref(way) => return Ok(()),
        New::Moved | New::Respelled => return Err(Stays::Moved),
    }
    let Some(folder) = folder else { return Ok(()) };
    // a repository of the person takes the data
    if lies(folder, "HEAD")? && lies(folder, "objects")? && lies(folder, "refs")? {
        return Ok(());
    }
    for list in ["objects/info/alternates", "objects/info/http-alternates"] {
        if lies(folder, list)? {
            return Err(Stays::LiesHere(list.to_string()));
        }
    }
    for name in folder.names().map_err(|why| unreadable(&why))? {
        let name = name.to_string_lossy().into_owned();
        let has_data = is_carried_folder(&name) || matches!(carried_of(of, &name, Content::Unread), Carried::Brought(_));
        // git reads no name that begins with a point
        if has_data || name.starts_with('.') || (name == "config" && is_ours(folder)?) {
            continue;
        }
        return Err(Stays::LiesHere(name));
    }
    Ok(())
}

fn is_data(what: Carried) -> Result<(), Stays> {
    match what {
        Carried::Brought(_) => Ok(()),
        Carried::OwnConfig | Carried::Held(Held::Name) => Err(Stays::Settings),
        Carried::Held(Held::Content) => Err(Stays::Content),
    }
}

/// Whether the `config` of this folder is one that we wrote, in a folder that is no repository yet. Our first line is not enough: a drive can send that too.
fn is_ours(folder: &Dir) -> Result<bool, Stays> {
    Ok(start_of(folder, "config", CONFIG_BYTES)?.is_some_and(|start| author(&start) == Author::Sync))
}

/// The folder of a FILE with the name `.git`. It says in which other folder the repository of this checkout is, so it stays on the drive.
#[must_use]
pub fn folder_of_link(key: &str) -> Option<&str> {
    let (folder, name) = key.rsplit_once('/').unwrap_or(("", key));
    (name == ".git").then_some(folder)
}

/// The key of a file of `folder`, which can be the folder of everything itself (`""`).
#[must_use]
pub fn inside(folder: &str, way: &str) -> String {
    if folder.is_empty() {
        way.to_string()
    } else {
        format!("{folder}/{way}")
    }
}

#[must_use]
pub fn is_in(folder: &str, key: &str) -> bool {
    folder.is_empty() || key.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'))
}

/// `key` as the repository in `folder` names it.
#[must_use]
pub fn way_in<'k>(folder: &str, key: &'k str) -> &'k str {
    if folder.is_empty() {
        key
    } else {
        key.strip_prefix(folder).and_then(|rest| rest.strip_prefix('/')).unwrap_or("")
    }
}

/// The folders that `key` is in, the folder of everything (`""`) first.
pub fn above(key: &str) -> impl Iterator<Item = &str> {
    std::iter::once(0).chain(key.match_indices('/').map(|(at, _)| at)).map(move |end| &key[..end])
}

#[cfg(test)]
#[path = "incoming_test.rs"]
mod tests;
