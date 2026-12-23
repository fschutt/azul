//! What a workspace of an account leaves on this computer, and how it goes when the person removes the account.
//!
//! Every account but the first has a folder of its own, which goes as a whole. The first one has the home folder of all Azlin programs:
//! there only the files of the list below go, and whatever this list does not know stays. The secrets for builds (`ci`) stay too: AzCI
//! on this computer reads them, whoever is signed in here.
//!
//! The file of the recovery code stays, in the folder the account has beside the first one. It is sealed with the code, and without it the
//! code on the paper would open nothing.

use std::{fs, path::Path};

use crate::{
    account,
    accounts_here::{folder_of, AccountsHere, Known},
    limits::Limits,
    recovery,
    words::{Outcome, Words},
};

/// The files and folders of the workspace in the home folder.
static OURS: [&str; 23] = [
    "signed-in.json",
    "workspace.json",
    "groups-settings.json",
    "runner-settings.json",
    "runner-settings.key.json",
    "metrics.azm",
    "releases.json",
    "relay.json",
    "port25.json",
    "mail_sync.json",
    "vm-orders.json",
    "vm-pending-key.json",
    "page-approvals.json",
    "page-approvals.signing.lock",
    "page-requests",
    "registrar-cloudflare.json",
    "registrar-epik.json",
    "registrar-limits.json",
    "ssh-signatures.jsonl",
    "access-log.jsonl",
    "known_hosts",
    "account.json.broken",
    // the last one: while it is there the folder is this account's
    "account.json",
];

/// How the names begin and end that hold something: the domain that moves, a zone or a dashboard that was saved, the time of an older
/// recovery file.
static OURS_LIKE: [(&str, &str); 5] = [("move-", ".json"), ("", ".zone"), ("dashboard-", ".json"), ("recovery-until-", ".json"), ("workspace.json.", "")];

fn failed(path: &Path) -> Words {
    Words::new("azworkspace-forget-files").arg("path", path.display())
}

/// Removes the file or the folder `path`; one that is not there is fine. A link goes itself, never what it leads to.
fn remove(path: &Path) -> Outcome<()> {
    let gone = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(about) if about.is_dir() => fs::remove_dir_all(path),
        _ => fs::remove_file(path),
    };
    gone.map_err(|_| failed(path))
}

/// Removes the files of the workspace of `known` in the home folder `home`. The sign-in goes first, the account file last: whenever this is
/// cut off, calling it again goes on.
///
/// # Errors
///
/// `azworkspace-forget-files` with the first path that cannot be removed.
pub fn remove_files(home: &Path, known: &Known) -> Outcome<()> {
    let dir = known.dir_in(home);
    account::forget(&dir)?;
    let own = folder_of(home, known.id());
    if !known.is_apart {
        let file = recovery::load(home).ok().flatten().filter(|file| file.is_of(&known.account.public));
        if file.is_some() {
            fs::create_dir_all(&own).map_err(|_| failed(&own))?;
            fs::rename(home.join(recovery::FILE), own.join(recovery::FILE)).map_err(|_| failed(&own))?;
        }
        let names = fs::read_dir(home).map_err(|_| failed(home))?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
        for name in names.filter(|name| OURS_LIKE.iter().any(|(start, end)| name.starts_with(start) && name.ends_with(end))) {
            remove(&home.join(name))?;
        }
        return OURS.iter().try_for_each(|name| remove(&home.join(name)));
    }
    let Ok(entries) = fs::read_dir(&own) else { return Ok(()) };
    let mut is_empty = true;
    for entry in entries.flatten() {
        if entry.file_name() == recovery::FILE {
            is_empty = false;
        } else {
            remove(&entry.path())?;
        }
    }
    if is_empty { remove(&own) } else { Ok(()) }
}

/// The files of the accounts whose removal was cut off go now, at the start of the program. Their keys go at the next press that opens the
/// keyring: nothing asks the system for a key by itself.
pub fn go_on(home: &Path, accounts: &AccountsHere) {
    for known in accounts.going() {
        let _next_time = remove_files(home, known);
    }
}

/// The account `id` is gone, with its key: nobody has to go on with it.
///
/// # Errors
///
/// `azworkspace-login-save-failed` when the list cannot be written.
pub fn is_gone(home: &Path, id: &str, limits: &Limits) -> Outcome<AccountsHere> {
    let mut accounts = AccountsHere::load(home);
    accounts.forget(id);
    accounts.save(home, limits)?;
    Ok(accounts)
}

/// The accounts that are not known here any more and left the file of their recovery code: their ids.
#[must_use]
pub fn left_behind(home: &Path, accounts: &AccountsHere) -> Vec<String> {
    let Ok(folders) = fs::read_dir(home.join(crate::accounts_here::FOLDERS)) else { return Vec::new() };
    let ids = folders.flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|id| account::is_id(id));
    let mut ids: Vec<String> = ids.filter(|id| accounts.get(id).is_none() && folder_of(home, id).join(recovery::FILE).is_file()).collect();
    ids.sort();
    ids
}

#[cfg(test)]
#[path = "account_remove_test.rs"]
mod account_remove_test;
