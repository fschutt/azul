//! What a workspace of an account leaves on this computer, and how it goes when the person removes the account.
//!
//! Every account but the first has a folder of its own, which goes as a whole. The first one has the home folder of all Azlin programs:
//! there only the files of the list below go, and whatever this list does not know stays. The secrets for builds (`ci`) stay too: AzCI
//! on this computer reads them, whoever is signed in here.
//!
//! The file of the recovery code stays, in the folder the account has beside the first one. It is sealed with the code, and without it the
//! code on the paper would open nothing.

use std::{fs, path::Path, time::Duration};

use azul_storage::lock::{HeldLock, LockDir, LockError};

use crate::{
    account::{self, AccountFile},
    accounts_here::{folder_of, folders, AccountsHere, Known},
    limits::Limits,
    recovery,
    words::{Outcome, Words},
};

/// The files and folders of the workspace in the home folder.
static OURS: [&str; 25] = [
    "signed-in.json",
    "workspace.json",
    // the workspace that several people share: its list, and what was read of its space
    "team.json",
    "space",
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

/// How the names begin and end that hold something: the domain that moves, a zone or a dashboard that was saved, what was here before a copy came
/// back.
static OURS_LIKE: [(&str, &str); 5] = [("move-", ".json"), (crate::recovery_copy::KEPT, ""), ("", ".zone"), ("dashboard-", ".json"), ("workspace.json.", "")];

fn is_like(name: &str, (start, end): (&str, &str)) -> bool {
    name.starts_with(start) && name.ends_with(end)
}

/// The turn of whoever removes an account of the home folder `home` or brings one back: one at a time, over all windows and programs of this
/// computer. `wait`: how long another one is waited for.
///
/// # Errors
///
/// When another one has it still, or the lock cannot be made.
pub fn turn(home: &Path, wait: Duration) -> Result<HeldLock, LockError> {
    LockDir::new(home).lock_best_effort("accounts-here", wait)
}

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
    let own = folder_of(home, known.id());
    // whatever the list says: where the file of another account lies, the files are that one's
    let is_his = |file: &AccountFile| file.key_id() == known.id();
    let is_at_home = !known.is_apart && account::load_file(home).as_ref().is_none_or(is_his);
    account::forget(if is_at_home { home } else { own.as_path() })?;
    if is_at_home {
        let is_of_him = |name: &str| recovery::load_named(home, name).ok().flatten().is_some_and(|file| file.is_of(&known.account.public));
        if is_of_him(recovery::FILE) {
            fs::create_dir_all(&own).map_err(|_| failed(&own))?;
            fs::rename(home.join(recovery::FILE), own.join(recovery::FILE)).map_err(|_| failed(&own))?;
        }
        let names = fs::read_dir(home).map_err(|_| failed(home))?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
        for name in names {
            // the file of an older code may be the only way back of another account that was here
            let is_older = is_like(&name, ("recovery-until-", ".json"));
            if OURS_LIKE.iter().any(|like| is_like(&name, *like)) || (is_older && is_of_him(&name)) {
                remove(&home.join(name))?;
            }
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
/// keyring: nothing asks the system for a key by itself. A removal that another window is at this moment is left to it: it may still end with
/// an account that stays.
pub fn go_on(home: &Path) {
    if AccountsHere::load(home).going().next().is_none() {
        return;
    }
    let Ok(_turn) = turn(home, Duration::ZERO) else { return };
    for known in AccountsHere::load(home).going() {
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
    folders(home).into_iter().filter(|id| accounts.get(id).is_none() && folder_of(home, id).join(recovery::FILE).is_file()).collect()
}

#[cfg(test)]
#[path = "account_remove_test.rs"]
mod account_remove_test;
