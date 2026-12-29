//! Which repository a folder is in.
//!
//! Only `.git` makes a folder a repository: a folder of this name, or a file that names one. git takes any folder that holds `HEAD`, `objects` and `refs`
//! as a repository too, whatever its name is. Somebody who shares a drive can put one there as `design`, and its settings would count for whoever opens it.
//! So a repository under another name is opened only by [`named`], for a caller whose person said that it is one.
//!
//! A `.git` file names a folder somewhere else, for a worktree (`git worktree add`) or a submodule. It is written by whoever wrote the checkout, so it counts
//! only if the folder it names says the same: the repository has a record of this worktree, or the settings of the submodule name this folder. A `.git` file in
//! a shared drive that names the repository of somebody else shows none of it.

use std::{
    fmt,
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    read::{Fault, Folder, Is},
    settings::{self, Settings},
};

/// The most that is read of a settings file.
pub const LARGEST_SETTINGS: u64 = 4 << 20;
/// The same for a file that names a folder or a commit.
pub(crate) const LARGEST_NAME: u64 = 16 << 10;
/// How many folders are looked at on the way up.
const MOST_LEVELS: usize = 64;

/// How a repository belongs to its files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `.git` is a folder beside them.
    Own,
    /// `git worktree add` made the checkout: the repository is elsewhere, and other checkouts share it.
    Worktree,
    /// The repository of a submodule, or one that `.git` names in another folder.
    Elsewhere,
    /// It has no files beside it, and the caller named it.
    Bare,
}

/// A repository that was found.
#[derive(Clone, Debug)]
pub struct Place {
    /// Where the files are. `None`: it has none.
    pub top: Option<PathBuf>,
    /// The folder of this checkout: its `HEAD` and its index.
    pub folder: PathBuf,
    /// The folder of the repository: its objects, refs and settings. Except for a worktree it is the same one.
    pub common: PathBuf,
    pub kind: Kind,
    pub(crate) own: Arc<Folder>,
    pub(crate) shared: Arc<Folder>,
}

/// Why a folder has no repository that is opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoPlace {
    /// It is in none.
    None(PathBuf),
    /// `.git` names a folder on another computer. On Windows the first look there would send the name and a proof of the password of the person.
    OtherComputer(PathBuf),
    /// `.git` names a folder that does not know this checkout.
    NotAgreed { at: PathBuf, names: PathBuf },
    /// Something in it is not as git writes it.
    Broken { at: PathBuf, why: String },
    Settings { at: PathBuf, fault: settings::Fault },
    Fault(Fault),
}

impl fmt::Display for NoPlace {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoPlace::None(at) => write!(to, "{} is in no git repository", at.display()),
            NoPlace::OtherComputer(at) => write!(to, "{} names a folder on another computer", at.display()),
            NoPlace::NotAgreed { at, names } => write!(to, "{} names {}, and that repository does not know this folder", at.display(), names.display()),
            NoPlace::Broken { at, why } => write!(to, "{}: {why}", at.display()),
            NoPlace::Settings { at, fault } => write!(to, "{}: {fault}", at.display()),
            NoPlace::Fault(why) => why.fmt(to),
        }
    }
}

impl std::error::Error for NoPlace {}

impl From<Fault> for NoPlace {
    fn from(why: Fault) -> NoPlace {
        NoPlace::Fault(why)
    }
}

/// A path as the person writes it: Windows puts `\\?\` before one that it has looked up.
pub fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")).filter(|text| !text.starts_with("UNC")) {
        Some(text) => PathBuf::from(text),
        None => path,
    }
}

fn real(path: &Path) -> Result<PathBuf, NoPlace> {
    std::fs::canonicalize(path).map(plain).map_err(|e| NoPlace::Fault(Fault::Disk { at: path.to_path_buf(), why: e.to_string() }))
}

/// Whether a path that a repository names leads to another computer. Windows opens a connection for `\\host\share`, also when it is only asked whether the
/// path is there.
pub(crate) fn is_on_another_computer(text: &str, is_windows: bool) -> bool {
    let is_slash = |sign: Option<char>| matches!(sign, Some('/' | '\\'));
    let mut signs = text.trim_start().chars();
    // `\??\UNC\host` is a third way to write it
    is_windows && is_slash(signs.next()) && signs.next().is_some_and(|sign| is_slash(Some(sign)) || sign == '?')
}

/// The folder that a file of a repository names. `at` is that file, `from` is where a relative path begins.
fn named_by(at: &Path, text: &str, from: &Path) -> Result<PathBuf, NoPlace> {
    let text = text.trim_end_matches(['\n', '\r']);
    if text.is_empty() || text.contains(['\n', '\0']) {
        return Err(NoPlace::Broken { at: at.to_path_buf(), why: "it names no folder".to_string() });
    }
    if is_on_another_computer(text, cfg!(windows)) {
        return Err(NoPlace::OtherComputer(at.to_path_buf()));
    }
    Ok(from.join(text))
}

/// Whether a folder is laid out as git keeps a repository.
fn is_laid_out(folder: &Folder) -> Result<bool, NoPlace> {
    for (name, wanted) in [("HEAD", "file"), ("objects", "folder"), ("refs", "folder")] {
        match (folder.is(name)?, wanted) {
            (Some(Is::File { .. }), "file") | (Some(Is::Folder), "folder") => {}
            (Some(Is::Link), _) => return Err(Fault::Link(folder.path().join(name)).into()),
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// The settings of a repository, as data.
pub(crate) fn settings_in(folder: &Folder, name: &str) -> Result<Settings, NoPlace> {
    let text = folder.text(name, LARGEST_SETTINGS)?.unwrap_or_default();
    Settings::read(&text).map_err(|fault| NoPlace::Settings { at: folder.path().join(name), fault })
}

/// The nearest repository around a folder, looked for upwards from it as git does.
pub fn around(from: &Path) -> Result<Place, NoPlace> {
    let start = std::fs::canonicalize(from).map(plain).map_err(|_| NoPlace::None(from.to_path_buf()))?;
    for top in start.ancestors().take(MOST_LEVELS) {
        let level = match Folder::open(top) {
            Ok(level) => level,
            // the person may be in a folder below one that cannot be read
            Err(_) => continue,
        };
        let found = match level.is(".git") {
            Ok(found) => found,
            Err(_) => continue,
        };
        match found {
            Some(Is::Folder) => {
                let own = level.folder(".git")?;
                if is_laid_out(&own)? {
                    let (folder, own) = (own.path().to_path_buf(), Arc::new(own));
                    return Ok(Place { top: Some(top.to_path_buf()), common: folder.clone(), folder, kind: Kind::Own, shared: own.clone(), own });
                }
            }
            Some(Is::File { .. }) => return elsewhere(&level),
            Some(Is::Link) => return Err(Fault::Link(top.join(".git")).into()),
            Some(Is::Other) | None => {}
        }
    }
    Err(NoPlace::None(from.to_path_buf()))
}

/// The repository that a `.git` file names.
fn elsewhere(level: &Folder) -> Result<Place, NoPlace> {
    let top = level.path();
    let file = top.join(".git");
    let broken = |why: &str| NoPlace::Broken { at: file.clone(), why: why.to_string() };
    let text = level.text(".git", LARGEST_NAME)?.ok_or_else(|| broken("it is not there any more"))?;
    let to = text.strip_prefix("gitdir:").ok_or_else(|| broken("it names no repository"))?.trim_start_matches(' ');
    let folder = real(&named_by(&file, to, top)?)?;
    let own = Folder::open(&folder)?;
    let not_agreed = || NoPlace::NotAgreed { at: file.clone(), names: folder.clone() };
    let is_this = |back: &Path, here: &Path| real(back).is_ok_and(|back| back == here);

    if let Some(text) = own.text("commondir", LARGEST_NAME)? {
        // The record of a worktree: it lies in the folder `worktrees` of the repository, and names the `.git` file of the checkout.
        let common = real(&named_by(&folder.join("commondir"), &text, &folder)?)?;
        let back = own.text("gitdir", LARGEST_NAME)?.ok_or_else(not_agreed)?;
        let back = named_by(&folder.join("gitdir"), &back, &folder)?;
        if folder.parent() != Some(common.join("worktrees").as_path()) || !is_this(&back, &file) {
            return Err(not_agreed());
        }
        let shared = Folder::open(&common)?;
        if !is_laid_out(&shared)? || !matches!(own.is("HEAD")?, Some(Is::File { .. })) {
            return Err(broken("it names no repository"));
        }
        return Ok(Place { top: Some(top.to_path_buf()), folder, common, kind: Kind::Worktree, own: Arc::new(own), shared: Arc::new(shared) });
    }

    if !is_laid_out(&own)? {
        return Err(broken("it names no repository"));
    }
    // A folder below the checkout was written by whoever wrote the checkout. One outside of it has to name it.
    if !folder.starts_with(top) {
        let settings = settings_in(&own, "config")?;
        let back = settings.last("core", None, "worktree").ok_or_else(not_agreed)?;
        if !is_this(&named_by(&folder.join("config"), back, &folder)?, top) {
            return Err(not_agreed());
        }
    }
    let own = Arc::new(own);
    Ok(Place { top: Some(top.to_path_buf()), common: folder.clone(), folder, kind: Kind::Elsewhere, shared: own.clone(), own })
}

/// A repository without files, in exactly this folder. For a caller whose person named it as one.
pub fn named(folder: &Path) -> Result<Place, NoPlace> {
    let folder = real(folder)?;
    let own = Folder::open(&folder)?;
    if !is_laid_out(&own)? {
        return Err(NoPlace::None(folder));
    }
    let own = Arc::new(own);
    Ok(Place { top: None, common: folder.clone(), folder, kind: Kind::Bare, shared: own.clone(), own })
}

/// Whether the names in a folder make git take it for a repository, whatever the folder is called. For a sync, which knows the names of files that are not on
/// this disk yet: such a folder is left out, since git in a terminal would obey its settings.
///
/// ```
/// use azlin_foreign_folder::is_repository_by_content;
/// assert!(is_repository_by_content(["HEAD", "config", "objects", "refs"]));
/// assert!(!is_repository_by_content(["HEAD", "notes.txt"]));
/// ```
pub fn is_repository_by_content<'a>(names: impl IntoIterator<Item = &'a str>) -> bool {
    let (mut head, mut objects, mut refs, mut common) = (false, false, false, false);
    for name in names {
        // the disks of a Mac and of Windows take `Head` for `HEAD`
        match name.to_ascii_lowercase().as_str() {
            "head" => head = true,
            "objects" => objects = true,
            "refs" => refs = true,
            // it says in which other folder the objects and refs are
            "commondir" => common = true,
            _ => {}
        }
    }
    head && (common || (objects && refs))
}

#[cfg(test)]
#[path = "place_test.rs"]
mod tests;
