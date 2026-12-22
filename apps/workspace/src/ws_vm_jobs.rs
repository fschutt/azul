//! The work of "Get a server" that waits for the outside world: the token and the key store, the
//! lists of the hosting companies, the one call that makes a server, the waiting for it, the look
//! at an order that may or may not have gone through, and the polite look at the order page of
//! BuyVM. Each job runs on a worker thread and ends with one [`Answer`].
//!
//! **The money path.** The only job that starts a bill is [`Job::Place`]. It makes the
//! confirmation itself from what the screen showed (`Confirmed::press`), asks the order engine to
//! place the order once, and never sends the call again, whatever the answer is. Every other job
//! only reads. A lost answer is looked at by name ([`Job::Look`]); it is never ordered again. The
//! token is read from the key store in the worker; it is in no file, no log line and no command
//! line (a `Secret` prints as `Secret(***)`).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul_storage::{keyring::KeyringStore, transport::Transport};
use azworkspace_core::{
    admin_model::ServerRole,
    key_store::KeyStore,
    limits::Limits,
    ssh_keys::{self, KeyRef},
    stalwart_plan::Secret,
    stalwart_ssh::Reach,
    vm::{
        digitalocean::DigitalOcean,
        hetzner::Hetzner,
        linode::Linode,
        model::{Offer, ProviderId, TokenState},
        order::{Confirmed, ConfirmedDelete, DeleteOrder, Deletion, Followed, Looked, Order, OrderSettings, Orderer, Placed, Shown, ShownDelete, VmIntent, VmJournal, VmJournalFile},
        provider::VmProvider,
        stock::{WatchEvent, Watcher},
        token::{token_of, TokenVault},
        vultr::Vultr,
    },
    words::{Outcome, Words},
};
use serde::{Deserialize, Serialize};

use crate::{ws_keystore::KeyringKeys, ws_vm_fakes::VmServices};

/// The file, in the folder of the workspace, that holds the key made for the server that is being
/// ordered: its label, its name in the key store and its public half. No private key is in it, and
/// none is in any other file: the private half is in the key store only. A restart in the middle of
/// an order finds the key again.
pub(crate) const PENDING_FILE: &str = "vm-pending-key.json";

/// What the key made for the next server is, and what the server is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pending {
    pub(crate) key: KeyRef,
    pub(crate) role: ServerRole,
}

/// What a job takes from the window: the outside world and the folder, copied.
#[derive(Clone)]
pub(crate) struct Env {
    pub(crate) http: Arc<dyn Transport>,
    pub(crate) reach: Arc<dyn Reach>,
    pub(crate) vm: VmServices,
    /// The key store of the system, where the tokens are kept. Blocking: only a worker calls it.
    pub(crate) keyring: Arc<dyn KeyringStore>,
    /// The folder of the workspace.
    pub(crate) dir: PathBuf,
    /// The caps of the spending.
    pub(crate) settings: OrderSettings,
    /// A token the key store would not keep: held in memory for this run only.
    pub(crate) session: Option<(ProviderId, Secret)>,
}

/// One piece of work.
#[derive(Clone)]
pub(crate) enum Job {
    /// Opens a provider: the token from the key store, and when there is one, the offers.
    Open { env: Env, provider: ProviderId },
    /// A pasted token: it is checked, kept in the key store, and the offers are read.
    Token { env: Env, provider: ProviderId, token: Secret },
    /// Forgets the token of a provider.
    Forget { env: Env, provider: ProviderId },
    /// The key of the next server: the one made before for an order that did not finish, or a new one.
    Key { env: Env, role: ServerRole, label: String },
    /// Makes the server. The ONLY job that starts a bill; the call is sent once.
    Place { env: Env, order: Box<Order>, shown: Shown, public_key: String },
    /// Waits for the server of order `seq` (reading calls only).
    Follow { env: Env, seq: u64, mail_host: Option<String> },
    /// Reads the journal and looks, by name, at the orders that may or may not have gone through.
    Look { env: Env },
    /// The user looked at the account and there is no server: the order is closed.
    Dismiss { env: Env, seq: u64 },
    /// Deletes the server of order `seq` at its provider, as the sheet showed it. A server that is gone already is a success.
    End { env: Env, seq: u64, shown: ShownDelete },
    /// The person looked at the account and the server of order `seq` is gone there.
    Gone { env: Env, seq: u64 },
    /// One tick of the polite stock watcher of BuyVM.
    Watch { env: Env, watcher: Box<Watcher> },
    /// The server of the order is set up: the key made for it is no longer pending.
    ForgetKey { dir: PathBuf },
}

/// What a read of a provider found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Opened {
    /// No token is kept for the provider: ask for one.
    NeedToken,
    /// The offers that fit.
    Offers(Vec<Offer>),
}

/// What became of a pasted token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// It is in the key store.
    Kept,
    /// The key store did not take it: it is held in memory for this run and the words say so.
    NotKept(Words, Secret),
    /// It was not good, so nothing was kept.
    Nothing,
}

/// The answer of a job.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    Opened { provider: ProviderId, result: Result<Opened, Words> },
    Token { provider: ProviderId, result: Result<Vec<Offer>, Words>, keep: Keep },
    Forgotten { provider: ProviderId, result: Result<(), Words> },
    Key(Result<Pending, Words>),
    Placed { provider: ProviderId, placed: Placed, file: Option<VmJournalFile> },
    Followed { seq: u64, followed: Followed, file: Option<VmJournalFile> },
    Looked { file: Result<VmJournalFile, Words>, looked: Vec<(VmIntent, Looked)>, pending: Option<Pending> },
    Dismissed { result: Result<bool, Words>, file: Option<VmJournalFile> },
    Ended { seq: u64, deletion: Deletion, file: Option<VmJournalFile> },
    Watched { watcher: Box<Watcher>, events: Vec<WatchEvent> },
    Forgot,
}

/// The client of a provider that has a programming interface. `None` for BuyVM.
pub(crate) fn provider_for<'a>(id: ProviderId, http: &'a dyn Transport, token: Secret, limits: &Limits) -> Option<Box<dyn VmProvider + 'a>> {
    let limits = limits.clone();
    Some(match id {
        ProviderId::Hetzner => Box::new(Hetzner::production(http, token, limits)),
        ProviderId::Vultr => Box::new(Vultr::production(http, token, limits)),
        ProviderId::DigitalOcean => Box::new(DigitalOcean::production(http, token, limits)),
        ProviderId::Linode => Box::new(Linode::production(http, token, limits)),
        ProviderId::BuyVm => return None,
    })
}

/// The words of a provider that cannot be ordered from by a program.
fn no_api(provider: ProviderId) -> Words {
    Words::new("azworkspace-vm-scope-none").arg("provider", provider.display())
}

/// The token of `provider`: the one held for this run, else the one in the key store. `None` when
/// there is none.
fn token_of_provider(env: &Env, provider: ProviderId) -> Outcome<Option<Secret>> {
    if let Some((id, secret)) = &env.session {
        if *id == provider {
            return Ok(Some(secret.clone()));
        }
    }
    TokenVault::new(env.keyring.as_ref()).load(provider)
}

/// The token of `provider`, or the words that say there is none.
fn token_or_say(env: &Env, provider: ProviderId) -> Outcome<Secret> {
    token_of_provider(env, provider)?.ok_or_else(|| Words::new("azworkspace-vmp-no-token").arg("provider", provider.display()))
}

/// The journal of the orders as saved now.
fn read_file(env: &Env) -> Option<VmJournalFile> {
    let store = env.vm.journal_in(&env.dir);
    VmJournal::new(store.as_ref()).with_lock(&env.vm.lock).read().ok()
}

/// The note of the key made for the server that is being ordered, when there is one. It names a
/// key that the app keeps in the key store; a note that names a key file (the first version made
/// those) is no key of the app and is not read.
pub(crate) fn read_pending(dir: &Path) -> Option<Pending> {
    let bytes = std::fs::read(dir.join(PENDING_FILE)).ok()?;
    let pending: Pending = serde_json::from_slice(&bytes).ok()?;
    pending.key.store_name().map(|_| pending)
}

/// The pending key when its private half is still in the key store.
fn kept_pending(dir: &Path, keys: &dyn KeyStore) -> Option<Pending> {
    let pending = read_pending(dir)?;
    let name = pending.key.store_name()?;
    keys.get(&name).ok().flatten().map(|_| pending)
}

/// The key of the next server: the one that is pending when its private half is still in the key
/// store, else a new one, made in the key store and in no file. What it is for is written down again.
fn make_key(env: &Env, role: ServerRole, label: &str) -> Outcome<Pending> {
    let dir = env.dir.as_path();
    let keys = KeyringKeys::new(env.keyring.clone());
    let key = match kept_pending(dir, &keys) {
        Some(pending) => pending.key,
        None => ssh_keys::generate_in_store(&keys, label)?,
    };
    let pending = Pending { key, role };
    let written = serde_json::to_vec(&pending).ok().map(|bytes| azul_appkit::update::write_bytes(&dir.join(PENDING_FILE), &bytes));
    match written {
        Some(Ok(())) => Ok(pending),
        _ => Err(Words::new("azworkspace-ssh-key-write-failed").arg("folder", dir.display())),
    }
}

/// The reading side of opening a provider.
fn open(env: &Env, provider: ProviderId, limits: &Limits) -> Outcome<Opened> {
    let Some(token) = token_of_provider(env, provider)? else { return Ok(Opened::NeedToken) };
    let api = provider_for(provider, env.http.as_ref(), token, limits).ok_or_else(|| no_api(provider))?;
    Ok(Opened::Offers(api.catalog()?))
}

/// A pasted token: checked at the provider, kept in the key store when it can write, and the
/// offers are read with it.
fn token(env: &Env, provider: ProviderId, token: &Secret, limits: &Limits) -> (Result<Vec<Offer>, Words>, Keep) {
    let Some(api) = provider_for(provider, env.http.as_ref(), token.clone(), limits) else { return (Err(no_api(provider)), Keep::Nothing) };
    match api.verify_token() {
        Err(words) => return (Err(words), Keep::Nothing),
        Ok(TokenState::ReadOnly) => return (Err(Words::new("azworkspace-vmp-token-read-only").arg("provider", provider.display())), Keep::Nothing),
        Ok(TokenState::Works) => {}
    }
    let keep = match TokenVault::new(env.keyring.as_ref()).save(provider, token) {
        Ok(()) => Keep::Kept,
        Err(words) => Keep::NotKept(words, token.clone()),
    };
    (api.catalog(), keep)
}

/// Makes the confirmation from what the screen showed and places the order once.
fn place(env: &Env, order: &Order, shown: &Shown, public_key: &str, limits: &Limits) -> Placed {
    let confirmed = match Confirmed::press(order, shown) {
        Ok(confirmed) => confirmed,
        Err(words) => return Placed::Refused(words),
    };
    let provider = order.offer().provider;
    let token = match token_or_say(env, provider) {
        Ok(token) => token,
        Err(words) => return Placed::Refused(words),
    };
    let Some(api) = provider_for(provider, env.http.as_ref(), token, limits) else { return Placed::Refused(no_api(provider)) };
    let store = env.vm.journal_in(&env.dir);
    let journal = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock);
    Orderer::new(api.as_ref(), env.settings.clone()).place(confirmed, public_key, &journal, env.vm.pace.now())
}

/// Waits for the server of order `seq`.
fn follow(env: &Env, seq: u64, mail_host: Option<&str>, limits: &Limits) -> Followed {
    let store = env.vm.journal_in(&env.dir);
    let journal = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock);
    let intent = match journal.intent(seq) {
        Ok(intent) => intent,
        Err(words) => return Followed::Unreachable(words),
    };
    let token = match token_or_say(env, intent.provider) {
        Ok(token) => token,
        Err(words) => return Followed::Unreachable(words),
    };
    let Some(api) = provider_for(intent.provider, env.http.as_ref(), token, limits) else { return Followed::Unreachable(no_api(intent.provider)) };
    Orderer::new(api.as_ref(), env.settings.clone()).follow(seq, &journal, env.vm.pace.as_ref(), env.reach.as_ref(), mail_host)
}

/// Deletes the server of order `seq`: the journal is read again, and what it says must be what the sheet showed.
fn end(env: &Env, seq: u64, shown: &ShownDelete, limits: &Limits) -> Deletion {
    let store = env.vm.journal_in(&env.dir);
    let journal = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock);
    let confirmed = journal.intent(seq).and_then(|intent| Ok((intent.provider, ConfirmedDelete::press(&DeleteOrder::from_intent(&intent)?, shown)?)));
    let (provider, confirmed) = match confirmed {
        Ok(found) => found,
        Err(words) => return Deletion::Refused(words),
    };
    let token = match token_or_say(env, provider) {
        Ok(token) => token,
        Err(words) => return Deletion::Refused(words),
    };
    let Some(api) = provider_for(provider, env.http.as_ref(), token, limits) else { return Deletion::Refused(no_api(provider)) };
    Orderer::new(api.as_ref(), env.settings.clone()).delete(confirmed, &journal)
}

/// Looks, by name, at every open order, and says what the journal holds after.
fn look(env: &Env, limits: &Limits) -> Answer {
    let store = env.vm.journal_in(&env.dir);
    let journal = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock);
    let mut looked: Vec<(VmIntent, Looked)> = Vec::new();
    if let Ok(file) = journal.read() {
        let mut providers: Vec<ProviderId> = file.intents.iter().filter(|i| i.state.open()).map(|i| i.provider).collect();
        providers.sort();
        providers.dedup();
        for provider in providers {
            let api = token_or_say(env, provider).and_then(|token| provider_for(provider, env.http.as_ref(), token, limits).ok_or_else(|| no_api(provider)));
            match api {
                Ok(api) => looked.extend(Orderer::new(api.as_ref(), env.settings.clone()).recover(&journal)),
                Err(words) => looked.extend(file.intents.iter().filter(|i| i.state.open() && i.provider == provider).map(|i| (i.clone(), Looked::Unreachable(words.clone())))),
            }
        }
    }
    Answer::Looked { file: journal.read(), looked, pending: kept_pending(&env.dir, &KeyringKeys::new(env.keyring.clone())) }
}

/// Runs `job`. Blocking: a worker thread calls it.
pub(crate) fn run(job: Job, limits: &Limits) -> Answer {
    match job {
        Job::Open { env, provider } => Answer::Opened { provider, result: open(&env, provider, limits) },
        Job::Token { env, provider, token: pasted } => {
            let (result, keep) = token(&env, provider, &pasted, limits);
            Answer::Token { provider, result, keep }
        }
        Job::Forget { env, provider } => Answer::Forgotten { provider, result: TokenVault::new(env.keyring.as_ref()).forget(provider) },
        Job::Key { env, role, label } => Answer::Key(make_key(&env, role, &label)),
        Job::Place { env, order, shown, public_key } => {
            let provider = order.offer().provider;
            let placed = place(&env, &order, &shown, &public_key, limits);
            Answer::Placed { provider, placed, file: read_file(&env) }
        }
        Job::Follow { env, seq, mail_host } => {
            let followed = follow(&env, seq, mail_host.as_deref(), limits);
            Answer::Followed { seq, followed, file: read_file(&env) }
        }
        Job::Look { env } => look(&env, limits),
        Job::Dismiss { env, seq } => {
            let store = env.vm.journal_in(&env.dir);
            let result = VmJournal::new(store.as_ref()).with_lock(&env.vm.lock).dismiss(seq);
            Answer::Dismissed { result, file: read_file(&env) }
        }
        Job::End { env, seq, shown } => {
            let deletion = end(&env, seq, &shown, limits);
            Answer::Ended { seq, deletion, file: read_file(&env) }
        }
        Job::Gone { env, seq } => {
            let store = env.vm.journal_in(&env.dir);
            let deletion = match VmJournal::new(store.as_ref()).with_lock(&env.vm.lock).gone(seq) {
                Ok(_) => Deletion::Deleted,
                Err(words) => Deletion::Refused(words),
            };
            Answer::Ended { seq, deletion, file: read_file(&env) }
        }
        Job::Watch { env, mut watcher } => {
            let events = watcher.tick(env.vm.pace.now(), env.http.as_ref());
            Answer::Watched { watcher, events }
        }
        Job::ForgetKey { dir } => {
            // the file holds a name and a public half only; a file that is not there is fine
            let _gone = std::fs::remove_file(dir.join(PENDING_FILE));
            Answer::Forgot
        }
    }
}

/// The text typed as a token, as a secret, or the words that say why it cannot be one.
///
/// # Errors
///
/// `azworkspace-vm-token-shape`.
pub(crate) fn typed_token(text: &str) -> Outcome<Secret> {
    token_of(text)
}

#[cfg(test)]
#[path = "ws_vm_jobs_test.rs"]
mod tests;

#[cfg(test)]
#[path = "ws_vm_keys_test.rs"]
mod ws_vm_keys_test;
