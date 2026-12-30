//! The work of "Add server" that waits for the disk, the key store or a provider: the key of the next server, the servers an earlier
//! version ordered, and deleting one of them. Each job runs on a worker thread and ends with one [`Answer`].
//!
//! **Nothing here starts a bill.** A person orders on the page of the vendor. The only call to a provider is the delete
//! ([`Job::End`]): it makes the confirmation itself from what the sheet showed, and sends the call once. The token for it is read from
//! the key store in the worker; it is in no file, no log line and no command line. A token that no server needs any more is taken out
//! of the key store ([`Sweep`]).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    admin_model::ServerRole,
    dns::DnsLookup,
    key_store::KeyStore,
    limits::Limits,
    ssh_keys::{self, KeyRef},
    vm::{
        leftover::{Leftover, Points},
        model::ProviderId,
        ordered::{self, ConfirmedDelete, DeleteOrder, Deletion, ShownDelete, VmJournal, VmJournalFile},
        remove::ServerApi,
        token::{sweep, Swept, TokenVault},
    },
    words::{Outcome, Words},
};
use serde::{Deserialize, Serialize};

use crate::{ws_keystore::KeyringKeys, ws_vm_fakes::VmServices};

/// The file, in the folder of the workspace, that holds the key made for the next server: its label, its name in the key store and its
/// public half. No private key is in it, and none is in any other file: the private half is in the key store only. The flow goes on
/// after a restart with what the note says about the place ([`MadeAt`]).
pub(crate) const PENDING_FILE: &str = "vm-pending-key.json";

/// The label of the key: the comment at the end of the line a person pastes at the vendor.
const KEY_LABEL: &str = "azlin-server";

/// Where the server is that the key waits for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum MadeAt {
    /// The person makes it at this vendor (its id in the table).
    Vendor(String),
    /// The person has it already.
    Own,
    /// The flow was left: the key waits for the next one.
    #[default]
    Nowhere,
}

/// The key made for the next server, what the server is for, and where it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub(crate) key: KeyRef,
    pub(crate) role: ServerRole,
    #[serde(default)]
    pub(crate) at: MadeAt,
}

/// What a job takes from the window: the outside world and the folders, copied.
#[derive(Clone)]
pub(crate) struct Env {
    pub(crate) http: Arc<dyn Transport>,
    pub(crate) vm: VmServices,
    /// The key store of the system. Blocking: only a worker calls it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of the workspace.
    pub(crate) dir: PathBuf,
    /// The folder with the workspaces of every account of this computer.
    pub(crate) home: PathBuf,
}

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Reads the servers an earlier version ordered and the key that waits, and takes the tokens away that nothing needs.
    Look { env: Env },
    /// The key of the next server, which is at this place: the one that waits, or a new one.
    Key { env: Env, role: ServerRole, at: MadeAt },
    /// A server was taken out of the list again: its key waits, as before.
    KeepKey { dir: PathBuf, pending: Pending },
    /// The flow was left: the key waits, and nothing goes on after a restart.
    Leave { dir: PathBuf },
    /// Deletes the server of order `seq` at its provider, as the sheet showed it.
    End { env: Env, seq: u64, shown: ShownDelete },
    /// The person looked at the account and the server of order `seq` is gone there.
    Gone { env: Env, seq: u64 },
    /// Asks DNS whether the names of deleted servers still point to their old addresses.
    Names { dns: Arc<dyn DnsLookup>, names: Vec<Leftover> },
    /// The server is among the servers: the key made for it does not wait any more.
    ForgetKey { dir: PathBuf },
}

/// What became of the tokens an earlier version kept to order servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Sweep {
    /// One answer for each provider.
    Looked(Vec<(ProviderId, Swept)>),
    /// A list of servers of an account of this computer cannot be read: no token was touched, a server may need it.
    ListUnreadable,
}

/// The answer of a job.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Looked { file: Result<VmJournalFile, Words>, pending: Result<Option<Pending>, Words>, sweep: Sweep },
    Key(Result<Pending, Words>),
    Ended { seq: u64, deletion: Deletion, file: Result<VmJournalFile, Words>, sweep: Sweep },
    Names(Vec<(Leftover, Points)>),
    /// The note about the key was changed or taken away.
    Noted,
    /// The note could not be written: the flow does not go on after a restart.
    NotNoted(Words),
}

/// The list of the servers as saved now.
fn read_file(env: &Env) -> Outcome<VmJournalFile> {
    let store = env.vm.journal_in(&env.dir);
    VmJournal::new(store.as_ref()).with_lock(&env.vm.lock).read()
}

/// Takes the tokens of this account away that no server of any account of this computer needs.
fn sweep_tokens(env: &Env) -> Sweep {
    match env.vm.lists_of(&env.home, &env.dir) {
        Ok(lists) => Sweep::Looked(sweep(&lists, env.keyring.as_ref())),
        Err(_) => Sweep::ListUnreadable,
    }
}

/// The note of the key made for the next server, when there is one. It names a key that the app keeps in the key store; a note that
/// names a key file (the first version made those) is no key of the app and is not read.
pub(crate) fn read_pending(dir: &Path) -> Option<Pending> {
    let bytes = std::fs::read(dir.join(PENDING_FILE)).ok()?;
    let pending: Pending = serde_json::from_slice(&bytes).ok()?;
    pending.key.store_name().map(|_| pending)
}

/// The key that waits, when its private half is still in the key store.
///
/// # Errors
///
/// The key store cannot be read. The key may be at a vendor already, so this is not "there is none".
fn kept_pending(dir: &Path, keys: &dyn KeyStore) -> Outcome<Option<Pending>> {
    let Some(pending) = read_pending(dir) else { return Ok(None) };
    let Some(name) = pending.key.store_name() else { return Ok(None) };
    Ok(keys.get(&name)?.map(|_| pending))
}

fn write_pending(dir: &Path, pending: &Pending) -> Outcome<()> {
    let failed = || Words::new("azworkspace-ssh-key-write-failed").arg("folder", dir.display());
    let bytes = serde_json::to_vec(pending).map_err(|_| failed())?;
    azul_appkit::update::write_bytes(&dir.join(PENDING_FILE), &bytes).map_err(|_| failed())
}

/// The key of the next server: the one that waits when its private half is still in the key store, else a new one, made in the key
/// store and in no file. What it is for and where the server is are written down again.
fn make_key(env: &Env, role: ServerRole, at: MadeAt) -> Outcome<Pending> {
    let keys = KeyringKeys::new(env.keyring.clone());
    let key = match kept_pending(&env.dir, &keys)? {
        Some(pending) => pending.key,
        None => ssh_keys::generate_in_store(&keys, KEY_LABEL)?,
    };
    let pending = Pending { key, role, at };
    write_pending(&env.dir, &pending)?;
    Ok(pending)
}

/// Deletes the server of order `seq`: the list is read again, and what it says must be what the sheet showed.
fn end(env: &Env, seq: u64, shown: &ShownDelete, limits: &Limits) -> Deletion {
    let store = env.vm.journal_in(&env.dir);
    let journal = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock);
    let confirmed = journal.intent(seq).and_then(|intent| Ok((ConfirmedDelete::press(&DeleteOrder::from_intent(&intent)?, shown)?, intent)));
    let (confirmed, intent) = match confirmed {
        Ok(found) => found,
        Err(words) => return Deletion::Refused(words),
    };
    let token = match TokenVault::new(env.keyring.as_ref()).load(intent.provider) {
        Ok(token) => token,
        Err(words) => return Deletion::Refused(words),
    };
    let api = token.and_then(|token| ServerApi::production(intent.provider, env.http.as_ref(), token, limits.clone()));
    match api {
        Some(api) => ordered::delete(&api, confirmed, &journal),
        None => Deletion::by_hand(intent.provider, &intent.name),
    }
}

/// Runs `job`. Blocking: a worker thread calls it.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Look { env } => {
            let file = read_file(&env);
            Answer::Looked { file, sweep: sweep_tokens(&env), pending: kept_pending(&env.dir, &KeyringKeys::new(env.keyring.clone())) }
        }
        Job::Key { env, role, at } => Answer::Key(make_key(&env, role, at)),
        Job::KeepKey { dir, pending } => match write_pending(&dir, &pending) {
            Ok(()) => Answer::Noted,
            Err(words) => Answer::NotNoted(words),
        },
        Job::Leave { dir } => match read_pending(&dir).map(|pending| write_pending(&dir, &Pending { at: MadeAt::Nowhere, ..pending })) {
            Some(Err(words)) => Answer::NotNoted(words),
            Some(Ok(())) | None => Answer::Noted,
        },
        Job::End { env, seq, shown } => {
            let deletion = end(&env, seq, &shown, limits);
            Answer::Ended { seq, deletion, file: read_file(&env), sweep: sweep_tokens(&env) }
        }
        Job::Gone { env, seq } => {
            let store = env.vm.journal_in(&env.dir);
            let deletion = match VmJournal::new(store.as_ref()).with_lock(&env.vm.lock).gone(seq) {
                Ok(()) => Deletion::Deleted,
                Err(words) => Deletion::Refused(words),
            };
            Answer::Ended { seq, deletion, file: read_file(&env), sweep: sweep_tokens(&env) }
        }
        Job::Names { dns, names } => Answer::Names(names.into_iter().map(|left| { let points = left.look(dns.as_ref()); (left, points) }).collect()),
        Job::ForgetKey { dir } => match std::fs::remove_file(dir.join(PENDING_FILE)) {
            Ok(()) => Answer::Noted,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Answer::Noted,
            // the next server would get the key of this one
            Err(_) => Answer::NotNoted(Words::new("azworkspace-ssh-key-write-failed").arg("folder", dir.display())),
        },
    }
}

#[cfg(test)]
#[path = "ws_vm_jobs_test.rs"]
mod tests;

#[cfg(test)]
#[path = "ws_vm_keys_test.rs"]
mod ws_vm_keys_test;
