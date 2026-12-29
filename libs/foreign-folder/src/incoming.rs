//! The git repositories among files that come from a drive. Every way that writes such files to this computer asks here: the sync, the copy of a folder and
//! `azdrive get`. What comes and what stays on the drive is the list in [`crate::carried`].

use std::{collections::BTreeSet, fmt, fs, path::Path};

use crate::{
    carried::{author, carried_of, is_carried_folder, Author, Carried, Content, Of, CONFIG_BYTES},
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

    /// Why the file `key` with this content is not written here.
    #[must_use]
    pub fn refused(&self, key: &str, content: Content<'_>) -> Option<String> {
        match self.what_of(key, content)?.1 {
            Carried::Brought(_) => None,
            Carried::OwnConfig => Some(SETTINGS_STAY.to_string()),
            Carried::Held(_) => Some(String::from("it is no file of this name as git writes one; it stays on the drive")),
        }
    }
}

/// Why a file from a drive is not written to this place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stays {
    /// It is a setting or a hook of a repository.
    Settings,
    /// It would make a repository of a folder in which this lies, and git would read it.
    LiesHere(String),
    /// Nobody knows what lies there.
    Unreadable(String),
}

impl fmt::Display for Stays {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stays::Settings => f.write_str("settings and hooks of the git repository stay on the drive"),
            Stays::LiesHere(name) => write!(f, "{name:?} lies in the folder already, and git would read it as a setting of this repository"),
            Stays::Unreadable(why) => write!(f, "the folder cannot be looked at: {why}"),
        }
    }
}

/// What git obeys beside a `HEAD`. Only for a folder that has no `objects` or no `refs` yet: the person can make these two at any time.
static OBEYED: [&str; 8] = ["config", "config.worktree", "hooks", "info", "commondir", "modules", "worktrees", "objects/info"];

/// Whether one file from a drive can be written to `path`, by what lies around it on this disk. For a way that brings one file after the other.
///
/// # Errors
///
/// [`Stays`]: the file is not written.
pub fn can_come(path: &Path) -> Result<(), Stays> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Ok(()) };
    let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    let folder = match fs::canonicalize(folder) {
        Ok(folder) => folder,
        // a folder that is made for this file holds nothing yet; one above it is looked at
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return parent_can_take(path),
        Err(why) => return Err(Stays::Unreadable(why.to_string())),
    };
    can_come_below(&folder, name.to_string_lossy().into_owned())
}

/// [`can_come`] for a folder that is not there yet: the nearest one above it that is.
fn parent_can_take(path: &Path) -> Result<(), Stays> {
    for folder in path.ancestors().skip(1) {
        let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
        let Ok(real) = fs::canonicalize(folder) else { continue };
        let below = path.strip_prefix(folder).unwrap_or(path);
        let names: Vec<_> = below.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
        return can_come_below(&real, names.join("/"));
    }
    Ok(())
}

/// `way` is the file as the real folder `folder` names it.
fn can_come_below(folder: &Path, mut way: String) -> Result<(), Stays> {
    for folder in folder.ancestors() {
        // the names on the way that are not there yet count like those that are
        let inner: Vec<usize> = way.match_indices('/').map(|(at, _)| at).collect();
        if let Some(at) = inner.into_iter().find(|at| Of::folder(&way[..*at]) == Of::Checkout) {
            return decide(&folder.join(&way[..at]), Of::Checkout, &way[at + 1..]);
        }
        let first = way.split('/').next().unwrap_or_default();
        let has = |part: &str| folder.join(part).symlink_metadata().is_ok();
        let is_whole = ["HEAD", "objects", "refs"].iter().all(|part| has(part) || first.eq_ignore_ascii_case(part));
        let of = folder.file_name().map_or(Of::Bare, |name| Of::folder(&name.to_string_lossy()));
        if is_whole || of == Of::Checkout {
            return decide(folder, of, &way);
        }
        if way.eq_ignore_ascii_case("HEAD") {
            for name in OBEYED {
                if has(name) && (name != "config" || !is_ours(&folder.join(name))?) {
                    return Err(Stays::LiesHere(name.to_string()));
                }
            }
        } else if has("HEAD") && OBEYED.iter().any(|name| leads_to(&way, name)) {
            return Err(Stays::Settings);
        }
        if let Some(name) = folder.file_name() {
            way = format!("{}/{way}", name.to_string_lossy());
        }
    }
    Ok(())
}

/// Whether `way` is `name` or lies in it, on a disk that takes `Config` for `config` too.
fn leads_to(way: &str, name: &str) -> bool {
    way.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name)) && matches!(way.as_bytes().get(name.len()), None | Some(b'/'))
}

fn decide(folder: &Path, of: Of, way: &str) -> Result<(), Stays> {
    match carried_of(of, way, Content::Unread) {
        Carried::OwnConfig | Carried::Held(_) => return Err(Stays::Settings),
        Carried::Brought(_) => {}
    }
    let has = |part: &str| folder.join(part).symlink_metadata().is_ok();
    // a repository of the person takes the data
    if has("HEAD") && has("objects") && has("refs") {
        return Ok(());
    }
    for list in ["objects/info/alternates", "objects/info/http-alternates"] {
        if has(list) {
            return Err(Stays::LiesHere(list.to_string()));
        }
    }
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(why) => return Err(Stays::Unreadable(why.to_string())),
    };
    for entry in entries {
        let name = entry.map_err(|why| Stays::Unreadable(why.to_string()))?.file_name().to_string_lossy().into_owned();
        let is_data = is_carried_folder(&name) || matches!(carried_of(of, &name, Content::Unread), Carried::Brought(_));
        // git reads no name that begins with a point
        if is_data || name.starts_with('.') || (name == "config" && is_ours(&folder.join(&name))?) {
            continue;
        }
        return Err(Stays::LiesHere(name));
    }
    Ok(())
}

/// Whether this `config` is one that we wrote, in a folder that is no repository yet. Our first line is not enough: a drive can send that too.
fn is_ours(config: &Path) -> Result<bool, Stays> {
    use std::io::Read;
    // the file that a link names can get other bytes later
    if !config.symlink_metadata().map_err(|why| Stays::Unreadable(why.to_string()))?.is_file() {
        return Ok(false);
    }
    let mut start = Vec::new();
    let read = fs::File::open(config).and_then(|file| file.take(CONFIG_BYTES as u64).read_to_end(&mut start));
    read.map_err(|why| Stays::Unreadable(why.to_string()))?;
    Ok(author(&start) == Author::Sync)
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
