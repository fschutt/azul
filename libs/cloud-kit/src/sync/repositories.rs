//! A folder of the drive that git would take for a repository. git looks at what a folder holds and not at its name: `design/` with `HEAD`, `objects/`
//! and `refs/` is one, and its file `config` can name programs, which git starts in a terminal or for a file manager. Everybody who writes to a shared drive
//! could put such a folder on the computers of the others.
//!
//! So a pass brings no file into such a folder. The person's own repository still goes up, for example in a backup, and what is on the drive stays there.
//! The folder of a checkout with the name `.git` is not synced at all ([`super::names`]).

use std::collections::BTreeSet;

use azlin_foreign_folder::repositories_by_content;
use azul_storage::beneath::{BeneathError, Root};

use super::{
    folders::{self, FolderAction},
    merge::Action,
    problems,
    remote::RemoteIndex,
    SyncReport,
};
use crate::error::CloudResult;

/// Whether the plan writes this file here.
fn writes_here(action: &Action) -> bool {
    match action {
        // `CloudOnly` makes a file here when somebody opens it
        Action::Download { .. } | Action::Conflict { .. } | Action::MergeJson { .. } | Action::CloudOnly { .. } => true,
        Action::Agree { .. } | Action::Upload { .. } | Action::DeleteLocal { .. } | Action::DeleteRemote { .. } | Action::Forget { .. } => false,
    }
}

/// The folders of a pass that git takes for a repository.
pub(crate) struct Repositories {
    found: BTreeSet<String>,
    /// Those that the report names already.
    told: BTreeSet<String>,
}

impl Repositories {
    /// `here` is every name on this disk: a drive can bring `HEAD` into a folder that has `objects` and `refs` already.
    pub(crate) fn of(here: &BTreeSet<String>, there: &RemoteIndex) -> Repositories {
        let names = here.iter().chain(there.files.keys()).chain(there.folders.keys());
        let found = repositories_by_content(names.map(String::as_str));
        Repositories { found: found.into_iter().map(str::to_string).collect(), told: BTreeSet::new() }
    }

    /// The one of them that `key` is in.
    pub(crate) fn around(&self, key: &str) -> Option<&String> {
        above(key).find_map(|folder| self.found.get(folder))
    }

    /// Whether `key` is in one of them. The report says so once for each folder.
    fn holds(&mut self, key: &str, report: &mut SyncReport) -> bool {
        let Some(folder) = self.around(key) else { return false };
        let folder = folder.clone();
        if self.told.insert(folder.clone()) {
            let why = "git takes this folder for a repository, and its settings can start programs. Nothing of it is brought here; it stays on the drive";
            report.tell(problems::Code::Other, &folder, why);
        }
        true
    }

    /// Takes out of the plan the files that it would write into one of them.
    pub(crate) fn hold_files(&mut self, actions: &mut Vec<Action>, report: &mut SyncReport) {
        if !self.found.is_empty() {
            actions.retain(|action| !writes_here(action) || !self.holds(action.key(), report));
        }
    }

    /// The same for folders: an empty `refs` is enough beside a `HEAD` and `objects`.
    pub(crate) fn hold_folders(&mut self, actions: &mut Vec<FolderAction>, report: &mut SyncReport) {
        if !self.found.is_empty() {
            actions.retain(|action| match action {
                FolderAction::Make { key, .. } => !self.holds(key, report),
                FolderAction::Agree { .. }
                | FolderAction::Send { .. }
                | FolderAction::RemoveHere { .. }
                | FolderAction::RemoveThere { .. }
                | FolderAction::Forget { .. } => true,
            });
        }
    }
}

/// The folders that `key` is in, the synced folder (`""`) first.
fn above(key: &str) -> impl Iterator<Item = &str> {
    std::iter::once(0).chain(key.match_indices('/').map(|(at, _)| at)).map(move |end| &key[..end])
}

/// What lies on this disk in the folders above `keys`, for a file that comes here without a pass, so without a scan: one that is opened from the cloud or
/// comes back from the trash.
///
/// # Errors
///
/// When a folder is there and cannot be read: then nobody knows whether it is a repository.
pub(crate) fn names_around<'a>(tree: &Root, keys: impl Iterator<Item = &'a str>) -> CloudResult<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for folder in keys.flat_map(above).collect::<BTreeSet<&str>>() {
        let dir = match tree.dir_existing(folder) {
            Ok(dir) => dir,
            // Nothing is written through a link or into another disk
            Err(BeneathError::ThroughLink(_) | BeneathError::CrossesMount(_)) => continue,
            Err(error) if error.is_not_found() => continue,
            Err(error) => return Err(error.into()),
        };
        // drop: a name that is no text is none of those git looks for
        let found = dir.names()?.into_iter().filter_map(|name| name.into_string().ok());
        names.extend(found.map(|name| if folder.is_empty() { name } else { format!("{folder}/{name}") }));
    }
    Ok(names)
}

/// Whether git reads a file of this name as the `HEAD` of a repository.
pub(crate) fn is_head(name: &str) -> bool {
    let head = format!("r/{name}");
    !repositories_by_content([head.as_str(), "r/objects", "r/refs"]).is_empty()
}

/// Whether folders that the drive renamed would become such a folder here: `team/refs_` gets the name `team/refs`, beside `team/HEAD` and `team/objects`.
/// One that is moved as a whole is none of them: it was here before.
pub(crate) fn appear(here: &BTreeSet<String>, moves: &[(String, String)]) -> bool {
    let before: BTreeSet<String> = repositories_by_content(here.iter().map(String::as_str)).into_iter().map(|folder| folders::moved(folder, moves)).collect();
    let after: BTreeSet<String> = here.iter().map(|key| folders::moved(key, moves)).collect();
    let after = repositories_by_content(after.iter().map(String::as_str));
    after.iter().any(|folder| !before.contains(*folder))
}

#[cfg(test)]
#[path = "repositories_test.rs"]
mod tests;
