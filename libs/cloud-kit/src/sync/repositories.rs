//! A folder of the drive that git would take for a repository. git looks at what a folder holds and not at its name: `design/` with `HEAD`, `objects/`
//! and `refs/` is one, and its file `config` can name programs, which git starts in a terminal or for a file manager. Everybody who writes to a shared drive
//! could put such a folder on the computers of the others.
//!
//! So a pass brings no file into such a folder. The person's own repository still goes up, for example in a backup, and what is on the drive stays there.
//! The folder of a checkout with the name `.git` is not synced at all ([`super::names`]).

use std::collections::BTreeSet;

use azlin_foreign_folder::repositories_by_content;

use super::{folders, merge::Action, problems, remote::RemoteIndex, SyncReport};

/// Whether the plan writes this file here.
fn writes_here(action: &Action) -> bool {
    match action {
        // `CloudOnly` makes a file here when somebody opens it
        Action::Download { .. } | Action::Conflict { .. } | Action::MergeJson { .. } | Action::CloudOnly { .. } => true,
        Action::Agree { .. } | Action::Upload { .. } | Action::DeleteLocal { .. } | Action::DeleteRemote { .. } | Action::Forget { .. } => false,
    }
}

/// The folder of `found` that `key` is in, the outermost one.
fn holder<'a>(key: &str, found: &BTreeSet<&'a str>) -> Option<&'a str> {
    let mut ends = std::iter::once(0).chain(key.match_indices('/').map(|(at, _)| at));
    ends.find_map(|end| found.get(&key[..end]).copied())
}

/// Takes out of the plan what would write into such a folder, and says so once for each folder. `here` is every name on this disk: a drive can bring
/// `HEAD` into a folder that has `objects` and `refs` already.
pub(crate) fn hold(actions: &mut Vec<Action>, here: &BTreeSet<String>, there: &RemoteIndex, report: &mut SyncReport) {
    let names = here.iter().chain(there.files.keys()).chain(there.folders.keys());
    let found = repositories_by_content(names.map(String::as_str));
    if found.is_empty() {
        return;
    }
    let mut held = BTreeSet::new();
    actions.retain(|action| {
        let folder = if writes_here(action) { holder(action.key(), &found) } else { None };
        held.extend(folder);
        folder.is_none()
    });
    for folder in held {
        report.tell(
            problems::Code::Other,
            folder,
            "git takes this folder for a repository, and its settings can start programs. Nothing of it is brought here; it stays on the drive",
        );
    }
}

/// Whether folders that the drive renamed would become such a folder here: `team/refs_` gets the name `team/refs`, beside `team/HEAD` and `team/objects`.
/// One that is moved as a whole is none of them: it was here before.
pub(crate) fn appear(here: &BTreeSet<String>, moves: &[(String, String)]) -> bool {
    let before: BTreeSet<String> = repositories_by_content(here.iter().map(String::as_str)).into_iter().map(|folder| folders::moved(folder, moves)).collect();
    let after: BTreeSet<String> = here.iter().map(|key| folders::moved(key, moves)).collect();
    repositories_by_content(after.iter().map(String::as_str)).into_iter().any(|folder| !before.contains(folder))
}

#[cfg(test)]
#[path = "repositories_test.rs"]
mod tests;
