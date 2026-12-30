//! The recovery code of the workspace ([`azworkspace_core::recovery`]) in the window: the sheet that shows a new code and asks for it again, the
//! copies of the keys that go beside the workspace, and the way back with the code.
//!
//! While no code was written down, a line at the foot of the window says so. The code is shown once and kept nowhere.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
};

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};
use azul_crypto::{key_loss::Loss, rng::OsRng};
use azul_storage::{
    keyring::{Asking, KeyringError, KeyringStore, Protection, Remake},
    keyring_places::{account_of, AccountKey},
    lock::HeldLock,
};
use azworkspace_core::{
    account::{self, ACCOUNT_KEY_NAME},
    accounts_here::{AccountsHere, SOMEBODY},
    admin_model::Workspace,
    checks::{Fix, Level},
    key_store::KeyStore,
    recovery::{self, CopyKey, RecoveryFile},
    recovery_copy::{Back, CopyFile, Shared, Unpacked, ENDING},
    signed_doc::{keys_of_text, SIGNING_KEY_NAME},
    signing_change,
    secret_stores::{SecretStores, StoreError, Zeroizing},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Act, Effect, PathKind},
    ws_jobs::{Next, WsJob},
    ws_key_records::Records,
    ws_keystore::{KeyringKeys, OfAccount},
    ws_lines::{CodeNeed, Line, Place},
    ws_look::{button, controls, dot, field, path_field, plain, primary, say},
    ws_recovery_keys::{HeldKey, Sources},
};

/// The service of the keyring that the Azlin apps share, as the copies name it.
pub(crate) const SHARED: &str = "azlin";
/// The service of the keys that sign pages and the settings of servers.
const OWNER: &str = azproxy::keychain::OWNER_SERVICE;
const CI: &str = azworkspace_core::secret_stores_library::KEYRING_SERVICE;

/// The entry of the shared keyring that says when the newest code of the account was made: an older file that somebody brings back is not
/// taken for the newest one.
pub(crate) const NEWEST: &str = "azworkspace.recovery.newest";

/// What the key of the account gives for the copies, read when it was proven.
#[derive(Clone, Debug)]
pub(crate) struct Proof {
    copies: CopyKey,
    /// When the newest code was made, as the keyring says. `None`: it knows of none.
    newest: Option<u64>,
    /// The keyring said what it knows of the newest code. It is asked quietly: a sign-in asks the person for the key and nothing else.
    is_newest_known: bool,
}

impl Proof {
    /// Blocking: it reads the keyring. `store` has given the key of the account already; `quiet` is the one that asks the person nothing.
    pub(crate) fn of(store: &dyn KeyStore, quiet: &dyn KeyStore) -> Outcome<Proof> {
        let key = store.get(ACCOUNT_KEY_NAME)?.ok_or_else(|| Words::new("azworkspace-login-no-key"))?;
        let newest = quiet.get(NEWEST);
        let is_newest_known = newest.is_ok();
        let newest = newest.ok().flatten().and_then(|text| text.expose().trim().parse().ok());
        Ok(Proof { copies: CopyKey::of(&key)?, newest, is_newest_known })
    }
}

/// The account that proved its key in this run: a key is copied for this one only. And the turn of whoever changes the recovery file.
#[derive(Clone, Default)]
pub(crate) struct Proven {
    account: Arc<Mutex<Option<(String, Proof)>>>,
    turn: Arc<Mutex<()>>,
    /// A key was kept or went since the window looked last.
    has_changed: Arc<AtomicBool>,
}

impl Proven {
    /// Whether a key was kept or went since the last call.
    pub(crate) fn take_changed(&self) -> bool {
        self.has_changed.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn set(&self, account: Option<(String, Proof)>) {
        *self.account.lock().unwrap_or_else(PoisonError::into_inner) = account;
    }

    fn get(&self) -> Option<(String, Proof)> {
        self.account.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn set_newest(&self, made: u64) {
        if let Some((_, proof)) = self.account.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            proof.newest = Some(made);
            proof.is_newest_known = true;
        }
    }

    /// The jobs of the window change the file one after the other.
    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A keyring of the workspace that also puts each key it is given beside the workspace, sealed for the recovery code, once there is one.
pub(crate) struct WithCopy {
    below: Arc<dyn KeyringStore>,
    service: &'static str,
    dir: PathBuf,
    proven: Proven,
}

impl WithCopy {
    pub(crate) fn new(below: Arc<dyn KeyringStore>, service: &'static str, dir: PathBuf, proven: Proven) -> Arc<dyn KeyringStore> {
        Arc::new(WithCopy { below, service, dir, proven })
    }

    /// The copy goes before its key does: one that stayed would bring an old key back. When it cannot go, the key stays as it is. The copy of
    /// the account's own key always stays: it is what the code brings back when this computer forgets the account, and without it the file
    /// opens for nobody.
    fn drop_copy(&self, name: &str) -> Result<(), KeyringError> {
        if name == NEWEST || name == ACCOUNT_KEY_NAME {
            return Ok(());
        }
        let _turn = self.proven.turn();
        if let Some((mut file, _)) = mine(&self.dir, &self.proven).filter(|(file, _)| file.has(self.service, name)) {
            file.forget(self.service, name);
            recovery::save(&self.dir, &file).map_err(|_| KeyringError::Failed(format!("{} cannot be written", self.dir.join(recovery::FILE).display())))?;
        }
        Ok(())
    }

    /// The key is in the keyring whatever becomes of its copy: one that is missing is made at the next sign-in ([`fill`]).
    fn copy(&self, name: &str, secret: &str) {
        // notes of this computer, no keys
        if name == NEWEST || name == SOMEBODY {
            return;
        }
        let _turn = self.proven.turn();
        if let Some((mut file, proof)) = mine(&self.dir, &self.proven) {
            if file.keep(self.service, name, secret, &proof.copies, &mut OsRng).is_ok() {
                let _missing = recovery::save(&self.dir, &file);
            }
        }
    }
}

/// The recovery file in `dir`, when it is the one of the newest code of the account that proved its key.
fn mine(dir: &std::path::Path, proven: &Proven) -> Option<(RecoveryFile, Proof)> {
    let (id, proof) = proven.get()?;
    let file = recovery::load(dir).ok()??;
    let account = account::load_file(dir)?;
    let is_newest = proof.newest.is_none_or(|made| made == file.made);
    (account.key_id() == id && file.is_of(&account.public) && is_newest).then_some((file, proof))
}

impl KeyringStore for WithCopy {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        self.below.get(key)
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.drop_copy(key)?;
        self.below.set(key, secret)?;
        self.copy(key, secret);
        self.proven.has_changed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.drop_copy(key)?;
        self.proven.has_changed.store(true, Ordering::SeqCst);
        self.below.delete(key)
    }

    fn called(&self, key: &str, name: &str, reason: &str) {
        self.below.called(key, name, reason);
    }

    fn remake(&self, key: &str, secret: &str, how: Remake) -> Result<(), KeyringError> {
        self.below.remake(key, secret, how)
    }

    fn could_be_bound(&self, key: &str) -> bool {
        self.below.could_be_bound(key)
    }

    fn protection(&self) -> Protection {
        self.below.protection()
    }

    fn hold(&self, key: &str) -> Result<azul_storage::lock::HeldLock, KeyringError> {
        self.below.hold(key)
    }
}

/// The keyrings of the workspace, by the service of each.
#[derive(Clone)]
pub(crate) struct Keyrings {
    pub(crate) shared: Arc<dyn KeyringStore>,
    pub(crate) owner: Arc<dyn KeyringStore>,
    /// The stores of the secrets of CI. None in a run without them.
    pub(crate) ci: Option<Arc<dyn KeyringStore>>,
}

impl Keyrings {
    fn of(&self, service: &str) -> Option<&Arc<dyn KeyringStore>> {
        match service {
            SHARED => Some(&self.shared),
            OWNER => Some(&self.owner),
            CI => self.ci.as_ref(),
            _ => None,
        }
    }
}

/// Puts a copy of each key that is in the keyrings and not whole in `file` into it. Answers how many, and which have none still.
/// `by_itself`: nobody asked for it, and one that the keyring does not give without a question is named and left.
/// `anew`: the keys of the servers and websites are copied again, for a backup with the ones that are in the keyring now.
fn fill(file: &mut RecoveryFile, names: &[(String, String)], keyrings: &Keyrings, copies: &CopyKey, by_itself: bool, anew: bool) -> Result<(usize, Vec<HeldKey>), Words> {
    let (mut count, mut left) = (0, Vec::new());
    // the zone of two websites is named twice, and a key without a copy counts once
    for (service, name) in names.iter().collect::<BTreeSet<_>>() {
        let is_missing = |file: &RecoveryFile| !file.holds(service, name, copies) || (anew && service == OWNER);
        let Some(keyring) = keyrings.of(service).filter(|_| is_missing(file)) else { continue };
        let found = match keyring.get(name) {
            Err(_) if by_itself => {
                left.push(HeldKey::of(service, name));
                None
            }
            found => found.map_err(|_| Words::new("azworkspace-key-store-failed").arg("name", name))?.map(Zeroizing::new),
        };
        if let Some(secret) = found {
            file.keep(service, name, &secret, copies, &mut OsRng)?;
            count += 1;
        }
    }
    Ok((count, left))
}

// ---- the work ----

#[derive(Clone)]
enum Task {
    /// The copies that are still missing for the code there is. Nobody pressed a button for it: nothing is asked.
    Fill,
    /// The same after a press: the system may ask for each.
    Rest,
    /// This is a new code.
    Code(Zeroizing<String>),
    /// The whole workspace as one file in this folder.
    Copy(PathBuf),
}

#[derive(Clone)]
pub(crate) struct Job {
    task: Task,
    /// The keys that have no copy after it.
    left: Arc<Mutex<Vec<HeldKey>>>,
    keyrings: Keyrings,
    /// It names the keys, with the lists beside it ([`Sources`]).
    workspace: Workspace,
    /// The keys that an earlier version left and that no account has yet, and what the window calls each: they are in no new copy.
    waiting: BTreeMap<String, String>,
    /// The lists of this computer that name keys beside the workspace.
    records: Records,
    stores: Arc<dyn SecretStores>,
    dir: PathBuf,
    /// The account that is signed in.
    account: Option<String>,
    proven: Proven,
    now: u64,
}

/// What was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Done {
    /// The missing copies of the keys.
    Copies,
    /// A new code.
    Code,
    /// A copy of the workspace in one file.
    File,
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    done: Done,
    /// The keys that have no copy for the code.
    left: Vec<HeldKey>,
    /// What the person has to know of it.
    result: Result<Option<Words>, Words>,
}

/// Runs `job`. Blocking: it reads the keys.
pub(crate) fn run(job: Job) -> Answer {
    let result = make(&job);
    let done = match job.task {
        Task::Fill | Task::Rest => Done::Copies,
        Task::Code(_) => Done::Code,
        Task::Copy(_) => Done::File,
    };
    Answer { done, left: job.left.lock().unwrap_or_else(PoisonError::into_inner).clone(), result }
}

fn failed(name: &str) -> Words {
    Words::new("azworkspace-key-store-failed").arg("name", name)
}

fn make(job: &Job) -> Result<Option<Words>, Words> {
    let shared = &job.keyrings.shared;
    // The stores of the secrets of CI name their own keys. Asked before the turn is taken: a store that keeps a key waits for the turn.
    let stores = match job.stores.stores() {
        Ok(stores) => stores,
        Err(StoreError::NotBuilt | StoreError::NoKeyring) => Vec::new(),
        Err(_) => match job.task {
            // At a sign-in the others are copied all the same.
            Task::Fill | Task::Rest => Vec::new(),
            Task::Code(_) | Task::Copy(_) => return Err(Words::new("azworkspace-recovery-stores")),
        },
    };
    let _turn = job.proven.turn();
    // The files of the stores that are kept beside the workspace, with what a database has not taken in yet.
    let ci = job.dir.join("ci");
    let local = stores.iter().filter_map(|store| std::path::Path::new(&store.address).strip_prefix(&ci).ok()?.to_str().map(str::to_string));
    let files: Vec<String> = local.flat_map(|name| [format!("{name}-wal"), name]).collect();
    // One that lies elsewhere is not in the folder, and in no copy of it.
    let elsewhere: Vec<String> = stores.iter().map(|store| &store.address).filter(|address| std::path::Path::new(address).is_absolute() && !std::path::Path::new(address).starts_with(&ci)).cloned().collect();
    let mut names = Sources { workspace: &job.workspace, logins: job.records.named().keys, stores: &stores }.names();
    names.retain(|(service, name)| service != SHARED || !job.waiting.contains_key(name));
    let Task::Code(code) = &job.task else {
        let Some((mut file, proof)) = mine(&job.dir, &job.proven) else {
            return match &job.task {
                Task::Copy(_) => Err(Words::new("azworkspace-recovery-needed")),
                Task::Fill | Task::Rest | Task::Code(_) => Ok(None),
            };
        };
        let (count, left) = fill(&mut file, &names, &job.keyrings, &proof.copies, matches!(job.task, Task::Fill), matches!(job.task, Task::Copy(_)))?;
        if count > 0 {
            recovery::save(&job.dir, &file)?;
        }
        *job.left.lock().unwrap_or_else(PoisonError::into_inner) = left;
        if proof.newest.is_none() && proof.is_newest_known {
            newest_is(&file, shared, &job.proven)?;
        }
        let Task::Copy(folder) = &job.task else { return Ok(None) };
        file.all_backed_up();
        let made = CopyFile::make(&job.dir, file.clone(), &proof.copies, &files, &mut OsRng, job.now)?;
        let path = (1u32..1_000).map(|n| folder.join(if n == 1 { format!("AzWorkspace.{ENDING}") } else { format!("AzWorkspace-{n}.{ENDING}") })).find(|path| !path.exists());
        let path = path.ok_or_else(|| Words::new("azworkspace-model-save-failed").arg("path", folder.display()))?;
        made.copy.write(&path)?;
        // The backup is there. Where this note cannot be written the open point stays, and another backup is saved.
        let _stays_open = recovery::save(&job.dir, &file);
        let waiting: Vec<String> = job.waiting.iter().filter(|(name, _)| !file.has(SHARED, name)).map(|(_, title)| title.clone()).collect();
        let without = [waiting, made.without, elsewhere].concat();
        let shared = match made.shared {
            Shared::Yes => "yes",
            Shared::No => "no",
        };
        let key = if without.is_empty() { "azworkspace-copy-saved" } else { "azworkspace-copy-saved-without" };
        return Ok(Some(Words::new(key).arg("path", path.display()).arg("without", without.join(", ")).arg("shared", shared)));
    };
    let text = shared.get(ACCOUNT_KEY_NAME).map_err(|_| failed(ACCOUNT_KEY_NAME))?.map(Secret::from_string).ok_or_else(|| Words::new("azworkspace-login-no-key"))?;
    let keys = keys_of_text(&text)?;
    let id = keys.verify_keys().bundle_id().to_hex();
    if job.account.as_deref() != Some(id.as_str()) {
        return Err(Words::new("azworkspace-login-other-key"));
    }
    let copies = CopyKey::of(&text)?;
    // What had a copy for the code of before has one for this one. What only the older file has stays there.
    let older = recovery::load(&job.dir).ok().flatten();
    let before: Vec<(String, String)> = older.iter().flat_map(|file| &file.kept).map(|kept| (kept.service.clone(), kept.name.clone())).collect();
    names.extend(before.iter().cloned());
    names.retain(|(service, name)| service != SHARED || !job.waiting.contains_key(name));
    let mut file = RecoveryFile::new(code, &id, &keys, &mut OsRng, job.now)?;
    fill(&mut file, &names, &job.keyrings, &copies, false, false)?;
    let left: Vec<&str> = before.iter().filter(|(service, name)| !file.has(service, name)).map(|(_, name)| name.as_str()).collect();
    // The older code opens the older file. It stays only when something is in it that nothing else has: somebody may have seen that code.
    let is_needed = !left.is_empty() || older.as_ref().is_none_or(|older| older.account != id);
    let aside = if is_needed { recovery::put_aside(&job.dir, job.now)? } else { None };
    recovery::save(&job.dir, &file)?;
    job.proven.set(Some((id, Proof { copies, newest: None, is_newest_known: true })));
    newest_is(&file, shared, &job.proven)?;
    Ok((!left.is_empty()).then(|| Words::new("azworkspace-recovery-left").arg("keys", left.join(", ")).arg("file", aside.unwrap_or_default())))
}

/// The keyring says from now on that `file` is the one of the newest code.
fn newest_is(file: &RecoveryFile, shared: &Arc<dyn KeyringStore>, proven: &Proven) -> Result<(), Words> {
    shared.set(NEWEST, &file.made.to_string()).map_err(|_| failed(NEWEST))?;
    proven.set_newest(file.made);
    Ok(())
}

/// Whether a recovery code brings an account back that goes from this computer.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WayBack {
    /// The newest code opens the file that stays here.
    Works,
    /// There is no code, or the file here is not the one of the newest code.
    None,
    /// The file cannot be read, or the keyring does not say which code is the newest.
    NotKnown,
}

/// The file on this computer that a recovery code of an account opens.
#[must_use]
#[derive(Clone, Debug)]
pub(crate) enum CodeFile {
    /// It has the key of the account. Whether its code is the newest one is another question ([`way_back`]).
    IsHere(Box<recovery::RecoveryFile>),
    /// There is none, or the one that lies here does not have the key of this account.
    None,
    /// What lies here cannot be read. It may be the only way back.
    NotKnown,
}

/// Looks for the file of `account` in `dir`. Blocking.
pub(crate) fn code_file(dir: &std::path::Path, account: &account::AccountFile) -> CodeFile {
    match recovery::load(dir) {
        Ok(Some(file)) if file.is_of(&account.public) && file.has(SHARED, ACCOUNT_KEY_NAME) => CodeFile::IsHere(Box::new(file)),
        Ok(_) => CodeFile::None,
        Err(_) => CodeFile::NotKnown,
    }
}

/// Looked up before this computer forgets the account. The keyring asks the person nothing. Blocking.
pub(crate) fn way_back(dir: &std::path::Path, account: &account::AccountFile, quiet: &dyn KeyringStore) -> WayBack {
    let file = match code_file(dir, account) {
        CodeFile::IsHere(file) => file,
        CodeFile::None => return WayBack::None,
        CodeFile::NotKnown => return WayBack::NotKnown,
    };
    match quiet.get(NEWEST).map(|newest| newest.map(|made| made.trim().parse::<u64>())) {
        // the file came here with a program that did not note it yet
        Ok(None) => WayBack::Works,
        Ok(Some(Ok(made))) if made == file.made => WayBack::Works,
        Ok(Some(Ok(_))) => WayBack::None,
        Ok(Some(Err(_))) | Err(_) => WayBack::NotKnown,
    }
}

/// Whether `code` is the one of the recovery file of `account` in `dir`: who has it is whom the account belongs to.
pub(crate) fn proves(dir: &std::path::Path, account: &account::AccountFile, code: &str) -> Outcome<()> {
    let file = recovery::load(dir)?.filter(|file| file.is_of(&account.public)).ok_or_else(|| Words::new("azworkspace-recovery-none-here"))?;
    file.open(code, (SHARED, ACCOUNT_KEY_NAME)).map(|_| ())
}

/// Why the code brought nothing back.
#[must_use]
#[derive(Debug)]
pub(crate) enum NotBack {
    /// The system has to ask before it says what lies in the entry of the account, and nothing was changed: what the quiet read said.
    HasToAsk(KeyringError),
    /// The keyring did not give the key of the account or did not take it: as at every other login.
    Key(KeyringError),
    /// The file, the code or another key: what the person has to know.
    Said(Words),
}

/// What became of the files of a copy.
#[must_use]
#[derive(Debug)]
pub(crate) enum FromCopy {
    /// They lie in the home folder, and what the person has to know of them.
    There(Back),
    /// Nobody waited for it any more, and nothing was written.
    NotWanted,
}

/// The turn of whoever brings an account back: another window may be removing one.
fn turn(home: &std::path::Path) -> Result<HeldLock, NotBack> {
    azworkspace_core::account_remove::turn(home, crate::ws_accounts::TURN).map_err(|error| {
        // most often a question of an earlier press that nobody has answered yet
        NotBack::Said(Words::new(if error.is_busy() { crate::ws_accounts::late_words() } else { "azworkspace-login-not-read" }))
    })
}

/// Puts the files of the copy `path` into the home folder `home`, which has no workspace yet. The keys follow with [`restore`]. Blocking.
pub(crate) fn unpack(home: &std::path::Path, path: &std::path::Path, code: &str, now: u64, keyrings: &Keyrings, stop: &crate::ws_login::Stop) -> Result<FromCopy, NotBack> {
    let _turn = turn(home)?;
    // Whoever makes the first account of this computer in the same moment would get the same folder.
    let _held = keyrings.shared.hold(ACCOUNT_KEY_NAME).map_err(NotBack::Key)?;
    let copy = CopyFile::read(path).map_err(NotBack::Said)?;
    match copy.unpack(code, (SHARED, ACCOUNT_KEY_NAME), home, now, &|| !stop.is_set()).map_err(NotBack::Said)? {
        Unpacked::NotWanted => Ok(FromCopy::NotWanted),
        Unpacked::There(back) => Ok(FromCopy::There(back)),
    }
}

/// What the person hears when he is signed in after a copy came back: `said` is what [`restore`] had to say of the keys.
pub(crate) fn words_of_back(back: &Back, said: Option<Words>) -> Option<Words> {
    if back.stays.is_empty() && back.aside.is_empty() {
        return said;
    }
    let listed = |names: &[String]| if names.is_empty() { "none".to_string() } else { names.join(", ") };
    let keys = said.as_ref().and_then(|said| said.get("keys")).unwrap_or("none");
    Some(Words::new("azworkspace-copy-back").arg("stays", listed(&back.stays)).arg("aside", listed(&back.aside)).arg("keys", keys))
}

/// Whether `code` opens the file in `dir`, and the key of the account in it is the one that lies in the keyring here: then the code is the one
/// of the person whose account this computer has, and not one that somebody brought with him. `quiet` asks nobody. Blocking.
pub(crate) fn is_of_the_key_here(dir: &std::path::Path, code: &str, quiet: &Keyrings) -> bool {
    let Ok(Some(file)) = recovery::load(dir) else { return false };
    let Ok(opened) = file.open(code, (SHARED, ACCOUNT_KEY_NAME)) else { return false };
    let there = quiet.shared.get(ACCOUNT_KEY_NAME).ok().flatten().map(Zeroizing::new);
    there.is_some_and(|there| there.as_str() == opened.account.expose())
}

/// What became of the signing key out of the recovery file.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SigningBack {
    IsHere,
    /// The keyring does not say what lies there, so nothing was written over it.
    Not,
}

/// The signing key `came` out of the recovery file. It is the one that the servers know, so it is the key of today, and another one that this computer has
/// goes among the ones of before. The window asks for a new one after that ([`crate::ws_new_key`]). Answers whether it is in the keyring.
fn restore_signing(dir: &std::path::Path, came: &Secret, keyring: &Arc<dyn KeyringStore>, quiet: &Arc<dyn KeyringStore>) -> Result<SigningBack, Words> {
    let store = KeyringKeys::new(keyring.clone());
    match quiet.get(SIGNING_KEY_NAME).map(|there| there.map(Zeroizing::new)) {
        Ok(Some(there)) if there.as_str() == came.expose() => return Ok(SigningBack::IsHere),
        Ok(Some(other)) => signing_change::put_aside(&store, &Secret::new(&other))?,
        Ok(None) => {}
        // the system shows it only after a question
        Err(_) => return Ok(SigningBack::Not),
    }
    signing_change::note(dir)?;
    store.put(SIGNING_KEY_NAME, came)?;
    Ok(SigningBack::IsHere)
}

/// Brings the keys back with the code: each goes into its keyring, unless there is one already. The key of the account goes in last: until then nobody is
/// signed in, and the code is asked for again. Another account's key that is there is put aside under its own name. Answers what the person has to know.
/// The system is asked about the entry of the account only, and only when `asking` says that the page announced it; `quiet` are the same keyrings and
/// ask nobody. Blocking.
pub(crate) fn restore(home: &std::path::Path, dir: &std::path::Path, code: &str, keyrings: &Keyrings, quiet: &Keyrings, asking: Asking) -> Result<Option<Words>, NotBack> {
    let file = recovery::load(dir).map_err(NotBack::Said)?.ok_or_else(|| NotBack::Said(Words::new("azworkspace-recovery-none-here")))?;
    let opened = file.open(code, (SHARED, ACCOUNT_KEY_NAME)).map_err(NotBack::Said)?;
    // the keys are the ones of the account that the file names, also where the window does not know it yet
    let of_account = |keyrings: &Keyrings| Keyrings { shared: OfAccount::coming_back(keyrings.shared.clone(), &file.account), ..keyrings.clone() };
    let (keyrings, quiet) = (of_account(keyrings), of_account(quiet));
    // another window may be removing this account: its key would go right after it came back
    let _turn = turn(home)?;
    let there = match (quiet.shared.get(ACCOUNT_KEY_NAME), asking) {
        (Ok(there), Asking::User | Asking::Never) => there,
        (Err(error), Asking::Never) => return Err(NotBack::HasToAsk(error)),
        (Err(_), Asking::User) => keyrings.shared.get(ACCOUNT_KEY_NAME).map_err(NotBack::Key)?,
    }
    .map(Zeroizing::new);
    let not_kept = |name: &str| NotBack::Said(failed(name));
    let mut left = opened.broken;
    for key in &opened.keys {
        // a file that names an entry of another account was not made by this program
        let Some(keyring) = keyrings.of(&key.service).filter(|_| account_of(&key.name).is_none()) else {
            left.push(key.name.clone());
            continue;
        };
        let quietly = quiet.of(&key.service).unwrap_or(keyring);
        match (HeldKey::of(&key.service, &key.name), key.name.as_str()) {
            (HeldKey::OfAccount(AccountKey::Signing), SIGNING_KEY_NAME) => {
                match restore_signing(dir, &key.secret, keyring, quietly).map_err(NotBack::Said)? {
                    SigningBack::IsHere => {}
                    SigningBack::Not => left.push(key.name.clone()),
                }
                continue;
            }
            (HeldKey::OfAccount(AccountKey::Signing), _) => {
                signing_change::put_aside(&KeyringKeys::new(keyring.clone()), &key.secret).map_err(NotBack::Said)?;
                continue;
            }
            (_, _) => {}
        }
        match quietly.get(&key.name).map(|there| there.map(Zeroizing::new)) {
            Ok(None) => keyring.set(&key.name, key.secret.expose()).map_err(|_| not_kept(&key.name))?,
            Ok(Some(there)) if there.as_str() == key.secret.expose() => {}
            // another one is there, or one that the system shows only after a question: it is not replaced
            Ok(Some(_)) | Err(_) => left.push(key.name.clone()),
        }
    }
    if let Some(other) = there.filter(|there| there.as_str() != opened.account.expose()) {
        let keys = keys_of_text(&Secret::new(&other)).ok();
        // what cannot be read is named after what it is: a second one never replaces the first
        let digits = || azul_crypto::hash::sha384(other.as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect::<String>();
        let unreadable = || format!("unreadable-{}", digits());
        let aside = keys.as_ref().map_or_else(unreadable, |keys| keys.verify_keys().bundle_id().to_hex());
        let entry = format!("{ACCOUNT_KEY_NAME}-{aside}");
        keyrings.shared.set(&entry, &other).map_err(NotBack::Key)?;
        // the page that signs in lists it under its name
        let mut here = AccountsHere::load(home);
        if let Some(keys) = &keys {
            // one that never signed in since the list exists is noted now, or nobody would find its key again
            if here.get(&aside).is_none() {
                here.know(&account::file_of_keys(keys, file.made), &entry, false, true);
            }
        }
        here.put_aside(&aside, &entry);
        let _unlisted = here.save(home, &azworkspace_core::limits::Limits::default());
    }
    keyrings.shared.set(NEWEST, &file.made.to_string()).map_err(NotBack::Key)?;
    keyrings.shared.set(ACCOUNT_KEY_NAME, opened.account.expose()).map_err(NotBack::Key)?;
    Ok((!left.is_empty()).then(|| Words::new("azworkspace-recovery-not-back").arg("keys", left.join(", "))))
}

// ---- the window ----

/// What the login screen asks for beside its buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Asks {
    #[default]
    Nothing,
    /// The code: the recovery file is here.
    Code,
    /// The file of a copy, and its code.
    Copy,
}

/// What the sheet shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Page {
    /// A new code, and the field to type it again.
    #[default]
    Code,
    /// Where a copy goes.
    Copy,
}

/// Whether the keys that nobody can get again ([`Loss::Final`]) outlive this computer.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum KeysBackup {
    /// Nobody is signed in, and this computer has none of them.
    #[default]
    NoKeys,
    /// One of them is in no backup.
    NotSaved,
    Saved,
}

/// What the window knows of the code.
#[derive(Clone, Default)]
pub(crate) struct RecoveryUi {
    /// The code that the open sheet shows. It goes with the sheet.
    pub(crate) code: Option<Zeroizing<String>>,
    /// Somebody wrote a code down: the file is there. `None`: it was not looked at yet.
    pub(crate) is_made: Option<bool>,
    /// There is a recovery file, whoever's it is: the login screen offers the way back.
    pub(crate) is_there: bool,
    pub(crate) asks: Asks,
    /// The keys of this computer that have no copy for the code.
    pub(crate) left: Vec<HeldKey>,
    /// The keys of an earlier version that no account has yet and that the code does not bring back: what the window calls them.
    waits: Vec<String>,
    pub(crate) keys: KeysBackup,
    /// The files of a copy lie here since a press on this page, and nobody has signed in yet: what he hears then.
    pub(crate) back: Option<Back>,
    /// What the open sheet shows.
    page: Page,
    pub(crate) problem: Option<Words>,
}

impl std::fmt::Debug for RecoveryUi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecoveryUi").field("shows_a_code", &self.code.is_some()).field("is_made", &self.is_made).field("is_there", &self.is_there).finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RecoveryAct {
    /// Shows a new code.
    Open,
    Copy,
    /// The code was written down and typed again.
    Save,
    /// Copies the keys that have no copy yet. The system may ask for each.
    CopyRest,
    /// Opens the sheet for a copy in one file.
    OpenCopy,
    /// Writes it.
    SaveCopy,
}

impl Ws {
    /// Whether a recovery code has to be made: there is none yet, or the file that belongs to it is damaged or older than the code.
    pub(crate) fn code_need(&self) -> Option<CodeNeed> {
        if !self.has_sign_in() || !self.login.signed_in() || self.recovery.is_made != Some(false) {
            return None;
        }
        Some(if self.recovery.is_there { CodeNeed::Dead } else { CodeNeed::Missing })
    }

    /// The line that says so, among the others that are open. Without a code no key is in a backup, and that line ([`lines`]) stands for both: its
    /// button makes the code first.
    pub(crate) fn recovery_line(&self) -> Option<Line> {
        let need = self.code_need().filter(|need| *need == CodeNeed::Dead)?;
        Some(Line { id: "account:recovery".to_string(), level: Level::Warn, source: String::new(), words: Words::new(need.words()), fix: None, place: Place::Recovery(need) })
    }

    /// Looks whether the recovery file is the one of the account that is signed in, and of its newest code as far as that is known.
    pub(crate) fn look_recovery(&mut self) {
        let file = recovery::load(&self.dir);
        self.recovery.is_there = !matches!(file, Ok(None)) || (self.login.shown() && !azworkspace_core::account_remove::left_behind(&self.home, &self.login.accounts).is_empty());
        let newest = self.services.proven.get().and_then(|(_, proof)| proof.newest);
        let account = self.login.file.as_ref().filter(|file| self.login.signed_in_id() == Some(file.key_id()));
        let is_mine = |file: RecoveryFile| account.is_some_and(|account| file.is_of(&account.public)) && newest.is_none_or(|made| made == file.made);
        self.recovery.is_made = Some(file.ok().flatten().is_some_and(is_mine));
        self.look_keys();
    }

    /// Looks whether every key that nobody can get again is in a backup that the newest code opens, and which keys the code does not bring back because
    /// they have no account yet. No keyring is asked: the recovery file has a copy of each key that is here, but for the ones that the last sign-in
    /// found no way to copy ([`RecoveryUi::left`]) and for the keys of azproxy, which azproxy can have made itself.
    pub(crate) fn look_keys(&mut self) {
        let here = self.services.proxy_home.clone().map(|home| azproxy::keychain::Keychain::noted(&azproxy::home::Home::new(home))).unwrap_or_default();
        let waiting = self.old_keys.waiting();
        let is_in = self.has_sign_in() && self.login.signed_in();
        let has_any = is_in || !here.is_empty();
        let file = if has_any || !waiting.is_empty() { recovery::load(&self.dir).ok().flatten().filter(|_| self.recovery.is_made == Some(true)) } else { None };
        self.recovery.waits = waiting.into_iter().filter(|(name, _)| !file.as_ref().is_some_and(|file| file.has(SHARED, name))).map(|(_, title)| title).collect();
        let is_final = |service: &str, name: &str| HeldKey::of(service, name).loss() == Loss::Final;
        let is_whole = |file: RecoveryFile| {
            let copied = file.kept.iter().filter(|kept| is_final(&kept.service, &kept.name)).all(|kept| file.is_backed_up(&kept.service, &kept.name));
            copied && (!is_in || file.is_backed_up(SHARED, ACCOUNT_KEY_NAME)) && here.iter().all(|name| file.is_backed_up(OWNER, name))
        };
        let has_left = self.recovery.left.iter().any(|key| key.loss() == Loss::Final);
        self.recovery.keys = if !has_any {
            KeysBackup::NoKeys
        } else if !has_left && file.is_some_and(is_whole) {
            KeysBackup::Saved
        } else {
            KeysBackup::NotSaved
        };
    }

    fn recovery_job(&self, task: Task) -> WsJob {
        let keyrings = match task {
            Task::Fill => self.services.quiet_keyrings(),
            Task::Rest | Task::Code(_) | Task::Copy(_) => self.services.keyrings(),
        };
        WsJob::Recovery(Box::new(Job { task, left: Arc::default(), keyrings, workspace: self.workspace.clone(), waiting: self.old_keys.waiting(), records: self.services.unnamed.as_ref().map(|unnamed| unnamed.records.clone()).unwrap_or_default(), stores: self.services.secrets.stores.clone(), dir: self.dir.clone(), account: self.login.signed_in_id().map(str::to_string), proven: self.services.proven.clone(), now: azul_appkit::update::unix_now() }))
    }
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: RecoveryAct, out: &mut Vec<Effect>) {
    match act {
        RecoveryAct::Open => match recovery::new_code(&mut OsRng) {
            Ok(code) => {
                ws.recovery.code = Some(code);
                ws.recovery.problem = None;
                ws.recovery.page = Page::Code;
                ws.drafts.recovery_code.clear();
                ws.sheet = Sheet::Recovery;
            }
            Err(words) => ws.notice = Some(words),
        },
        RecoveryAct::OpenCopy => {
            ws.recovery.problem = None;
            ws.recovery.page = Page::Copy;
            ws.sheet = Sheet::Recovery;
        }
        RecoveryAct::SaveCopy => {
            let folder = PathBuf::from(ws.drafts.recovery_path.trim());
            if !folder.is_dir() {
                ws.recovery.problem = Some(Words::new("azworkspace-copy-no-folder"));
                return;
            }
            ws.recovery.problem = None;
            let job = ws.recovery_job(Task::Copy(folder));
            work(ws, "azworkspace-busy-copy", job, out);
        }
        RecoveryAct::Copy => out.extend(ws.recovery.code.as_ref().map(|code| Effect::CopySecret(azworkspace_core::secret_stores::Zeroizing::new(code.to_string())))),
        RecoveryAct::CopyRest => {
            let job = ws.recovery_job(Task::Rest);
            work(ws, "azworkspace-busy-recovery", job, out);
        }
        RecoveryAct::Save => {
            let Some(code) = ws.recovery.code.clone() else { return };
            if !recovery::is_same(&ws.drafts.recovery_code, &code) {
                ws.recovery.problem = Some(Words::new("azworkspace-recovery-typed-other"));
                return;
            }
            ws.recovery.problem = None;
            let job = ws.recovery_job(Task::Code(code));
            work(ws, "azworkspace-busy-recovery", job, out);
        }
    }
}

/// The open point of the Overview until the keys that nobody can get again are in a backup: without them nobody signs in or changes the servers and
/// websites any more.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    match ws.recovery.keys {
        KeysBackup::NotSaved if ws.has_sign_in() && ws.login.signed_in() => {
            vec![Line { id: "keys:backup".to_string(), level: Level::Warn, source: String::new(), words: Words::new("azworkspace-line-keys-backup"), fix: Some(Fix::SaveBackup), place: Place::Backup }]
        }
        KeysBackup::NotSaved | KeysBackup::NoKeys | KeysBackup::Saved => Vec::new(),
    }
}

/// The way to a backup: the code first when there is none, then the sheet goes on to the backup.
pub(crate) fn to_backup(ws: &mut Ws, out: &mut Vec<Effect>) {
    let act = if ws.recovery.is_made == Some(true) { RecoveryAct::OpenCopy } else { RecoveryAct::Open };
    out.extend(crate::ws_actions::reduce(ws, Act::Recovery(act)));
}

/// Keys came to the account that is signed in: the copies that are missing for its code are made.
pub(crate) fn has_more_keys(ws: &Ws) -> Vec<WsJob> {
    if ws.recovery.is_made == Some(true) { vec![ws.recovery_job(Task::Fill)] } else { Vec::new() }
}

/// The account `account` proved its key: what is kept from now on is copied for it, and the copies that are missing are made. Nothing for somebody
/// without a code.
pub(crate) fn after_sign_in(ws: &mut Ws, account: &str, proof: Proof) -> Vec<WsJob> {
    ws.services.proven.set(Some((account.to_string(), proof)));
    ws.recovery.asks = Asks::Nothing;
    ws.look_recovery();
    has_more_keys(ws)
}

/// Puts the answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    if answer.result.is_ok() {
        ws.recovery.left = answer.left;
    }
    match answer.result {
        Ok(said) if answer.done == Done::Code => {
            (ws.recovery.is_made, ws.recovery.is_there) = (Some(true), true);
            // The code is not shown again. The sheet goes on to the copy.
            (ws.recovery.code, ws.recovery.page) = (None, Page::Copy);
            ws.drafts.recovery_code.clear();
            ws.notice = Some(said.unwrap_or_else(|| Words::new("azworkspace-recovery-made")));
        }
        Ok(said) if answer.done == Done::File => {
            if ws.sheet == Sheet::Recovery {
                ws.close_sheet();
            }
            ws.notice = said;
        }
        Ok(_) => {}
        Err(words) if answer.done != Done::Copies => ws.recovery.problem = Some(words),
        Err(words) => ws.notice = Some(words),
    }
    ws.look_keys();
    Next::nothing()
}

/// The sheet closes: the code is gone.
pub(crate) fn closed(ws: &mut Ws) {
    ws.recovery.code = None;
    ws.recovery.problem = None;
    ws.recovery.page = Page::Code;
    ws.drafts.recovery_path.clear();
    ws.drafts.recovery_code.clear();
}

/// The code on the page of the settings: whether there is one, and the button for a new one.
pub(crate) fn setting(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let is_made = ws.recovery.is_made == Some(true);
    let state = if is_made { "azworkspace-recovery-there" } else { ws.code_need().unwrap_or(CodeNeed::Missing).words() };
    let label = if ws.recovery.is_there { "azworkspace-recovery-new" } else { "azworkspace-recovery-make" };
    let level = if is_made { Level::Ok } else { Level::Warn };
    let mut row = vec![dot(level), pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(t(state)))];
    if is_made {
        row.push(button(app, "azworkspace-copy-save", "workspace-copy-open", Act::Recovery(RecoveryAct::OpenCopy)));
    }
    row.push(button(app, label, "workspace-recovery-open", Act::Recovery(RecoveryAct::Open)));
    let mut rows = vec![pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap;", row)];
    if is_made && !ws.recovery.left.is_empty() {
        let said = azul_appkit::l10n::t_args("azworkspace-recovery-rest", &[("count", azul_appkit::l10n::Arg::from(ws.recovery.left.len()))]);
        rows.push(pieces::flex_row(
            "gap: 10px; align-items: center;",
            vec![
                dot(Level::Warn),
                pieces::block("flex-grow: 1; font-size: 13px;", pieces::text(said)),
                button(app, "azworkspace-recovery-copy-rest", "workspace-recovery-rest", Act::Recovery(RecoveryAct::CopyRest)),
            ],
        ));
    }
    if is_made {
        rows.extend(crate::ws_old_keys::not_saved(app, ws.recovery.waits.iter()));
    }
    rows
}

/// Where the copy goes, and the button that writes it.
fn copy_page(ws: &Ws, app: &RefAny) -> Dom {
    let mut rows = vec![
        plain(&t("azworkspace-copy-what")),
        path_field(app, Field::RecoveryPath, &ws.drafts.recovery_path, "azworkspace-copy-folder", "azworkspace-copy-folder-placeholder", "workspace-copy-folder", PathKind::Folder),
    ];
    rows.extend(crate::ws_old_keys::not_saved(app, ws.recovery.waits.iter()));
    rows.extend(ws.recovery.problem.as_ref().map(problem));
    rows.push(controls(vec![
        button(app, "azworkspace-close", "workspace-copy-later", Act::CloseSheet),
        primary(app, "azworkspace-copy-save", "workspace-copy-save", Act::Recovery(RecoveryAct::SaveCopy)),
    ]));
    pieces::column("gap: 12px;", rows)
}

/// The field for the file of a copy, on the login screen of a computer that has nothing.
pub(crate) fn file_field(ws: &Ws, app: &RefAny) -> Dom {
    path_field(app, Field::RecoveryPath, &ws.drafts.recovery_path, "azworkspace-copy-file", "azworkspace-copy-file-placeholder", "workspace-copy-file", PathKind::File)
}

/// The field for the code, on the sheet and on the login screen.
pub(crate) fn code_field(ws: &Ws, app: &RefAny) -> Dom {
    field(app, Field::RecoveryCode, &ws.drafts.recovery_code, "azworkspace-recovery-code", "azworkspace-recovery-code-placeholder", "workspace-recovery-code", "gap: 3px; align-items: stretch;")
}

pub(crate) fn problem(words: &Words) -> Dom {
    pieces::flex_row("gap: 8px; align-items: center;", vec![dot(azworkspace_core::checks::Level::Warn), pieces::selectable(plain(&say(words)))]).with_id("workspace-recovery-problem")
}

/// The title (a key) and the content of the sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    if ws.recovery.page == Page::Copy {
        return ("azworkspace-copy-title", copy_page(ws, app));
    }
    let code = ws.recovery.code.as_ref().map(|code| code.to_string()).unwrap_or_default();
    // Four lines that a person can copy by hand.
    let groups: Vec<&str> = code.split('-').collect();
    let lines: Vec<Dom> = groups.chunks(4).map(|line| pieces::block("font-family: monospace; font-size: 18px; user-select: text;", pieces::text(line.join("-")))).collect();
    let mut rows = vec![
        plain(&t("azworkspace-recovery-what")),
        crate::ws_look::code(&ws.dir.display().to_string()).with_id("workspace-recovery-folder"),
        pieces::column("gap: 2px; padding: 12px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 8px;", lines).with_id("workspace-recovery-shown"),
        code_field(ws, app),
    ];
    // A login that is a file is not in the keyring: nothing here has a copy of it.
    let files: BTreeSet<&str> = ws.workspace.servers.iter().filter_map(|server| server.key.as_ref()).filter(|key| key.store_name().is_none()).map(|key| key.path.as_str()).collect();
    if !files.is_empty() {
        let files = files.into_iter().collect::<Vec<_>>().join(", ");
        rows.push(plain(&azul_appkit::l10n::t_args("azworkspace-recovery-files", &[("files", azul_appkit::l10n::Arg::from(files))])).with_id("workspace-recovery-files"));
    }
    rows.extend(crate::ws_old_keys::not_saved(app, ws.old_keys.waiting().values()));
    rows.extend(ws.recovery.problem.as_ref().map(problem));
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::CloseSheet),
        button(app, "azworkspace-copy", "workspace-recovery-copy", Act::Recovery(RecoveryAct::Copy)),
        primary(app, "azworkspace-recovery-save", "workspace-recovery-save", Act::Recovery(RecoveryAct::Save)),
    ]));
    ("azworkspace-recovery-title", pieces::column("gap: 12px;", rows))
}

#[cfg(test)]
#[path = "ws_recovery_test.rs"]
mod ws_recovery_test;
