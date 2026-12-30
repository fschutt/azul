//! The keyring every process of this user shares, and the locks its entries change under: what
//! an app keeps that must outlive it and its other windows - an Azlin drive's session (its drive
//! token rotates with every refresh), the unfinished checkouts. Every change of such an entry
//! is read, decided and written under the entry's lock ([`crate::lock`]), so a second window or
//! a second app never works from a text another one has replaced.
//!
//! Blocking, like the keyring it wraps (azul's in the apps, a map in the tests): call it from an
//! azul `Thread`.

use std::{
    collections::BTreeMap,
    fmt,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::Duration,
};

use azul_storage::{
    config::keyring_key,
    keyring::{KeyringNamespace, KeyringStore},
};
use zeroize::Zeroizing;

use azlin_contract::{members::MemberName, IdempotentScope};

use crate::{
    account::JoinCode,
    bundle::DriveBundle,
    error::{CloudError, CloudResult},
    lock::{HeldLock, LockDir},
    outbox::Outbox,
    session::{AzlinSession, DriveToken},
    token::{check_id, DriveKey, HostKey, TokenError, TokenServer},
};

/// How long a change waits for another process's change of the same entry: a refresh holds the
/// lock for one call to the token server, which azul's HTTP client gives up on after 90 s.
pub const LOCK_WAIT: Duration = Duration::from_secs(120);

/// The variable naming azul's keyring stand-in file (a test stack's): its entries are that
/// file's, so their locks are beside it. A test switch: read by a build with the cargo feature
/// `test-hooks` only ([`lock_folder`]), as libazul's keyring reads it.
pub const KEYRING_FILE_VAR: &str = "AZ_KEYRING_FILE";

/// Sessions a refresh rotated that the keyring did not take, by the lock file of their entry:
/// the newest token this process knows, spent by the next refresh of the entry instead of the
/// spent one the keyring still has (and stored again then).
static UNSAVED: Mutex<BTreeMap<PathBuf, Zeroizing<String>>> = Mutex::new(BTreeMap::new());

fn unsaved() -> std::sync::MutexGuard<'static, BTreeMap<PathBuf, Zeroizing<String>>> {
    UNSAVED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The keyring and the locks of its entries. `Debug` shows where the locks are, nothing of the
/// keyring.
#[derive(Clone)]
pub struct SharedKeyring {
    keyring: Arc<dyn KeyringStore>,
    namespace: KeyringNamespace,
    locks: LockDir,
    /// The locks' folder is in the user's configuration folder (or beside a test stack's
    /// keyring file), not in the temp folder a system without one falls back to: what must
    /// outlast a run ([`SharedKeyring::paid`]) is kept in it only then.
    durable: bool,
}

impl fmt::Debug for SharedKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedKeyring")
            .field("namespace", &self.namespace)
            .field("locks", &self.locks)
            .finish_non_exhaustive()
    }
}

/// The folder name of `namespace` among the locks: its letters, digits, `.`, `-` and `_`;
/// `app` for an app's own namespace (azlin-storage's, which the keyring's own holds use too).
fn namespace_folder(namespace: &KeyringNamespace) -> String {
    azul_storage::lock::namespace_folder(namespace.as_str())
}

/// Where the locks of the keyring entries of `namespace` are: one folder per keyring and
/// namespace, whichever app or profile asks - `<config dir>/azlin/locks/<namespace>`, or beside
/// azul's keyring stand-in file when [`KEYRING_FILE_VAR`] names one (`<file>.locks/<namespace>`),
/// in a build with the cargo feature `test-hooks`, which alone looks at the variable (a release
/// build ignores it, like libazul's keyring does).
#[must_use]
pub fn lock_folder(namespace: &KeyringNamespace) -> PathBuf {
    let (keyring_file, config_dir) = lock_home();
    lock_folder_for(keyring_file, config_dir, namespace)
}

/// Where this process looks for the locks' folder: a test stack's keyring file (a build with the
/// cargo feature `test-hooks` only), the user's configuration folder.
fn lock_home() -> (Option<std::ffi::OsString>, Option<PathBuf>) {
    let keyring_file = if cfg!(feature = "test-hooks") {
        std::env::var_os(KEYRING_FILE_VAR)
    } else {
        None
    };
    (keyring_file, azul_storage::lock::user_config_dir())
}

/// Whether [`lock_folder_for`] finds a home of its own for these (a stand-in file, or a
/// configuration folder) and does not fall back to the temp folder.
fn has_home(keyring_file: Option<&std::ffi::OsString>, config_dir: Option<&PathBuf>) -> bool {
    keyring_file.is_some_and(|v| !v.is_empty()) || config_dir.is_some()
}

/// [`lock_folder`] for the stand-in file `keyring_file` (if any) and the configuration folder
/// `config_dir`.
#[must_use]
pub fn lock_folder_for(
    keyring_file: Option<std::ffi::OsString>,
    config_dir: Option<PathBuf>,
    namespace: &KeyringNamespace,
) -> PathBuf {
    let root = match keyring_file.filter(|v| !v.is_empty()) {
        Some(mut file) => {
            file.push(".locks");
            PathBuf::from(file)
        }
        None => azul_storage::lock::keyring_lock_root(
            &config_dir.unwrap_or_else(std::env::temp_dir),
        ),
    };
    root.join(namespace_folder(namespace))
}

impl SharedKeyring {
    /// `keyring`, whose entries live in `namespace`, changed under the locks of that keyring and
    /// namespace ([`lock_folder`]): every app and profile of this user that reaches the same
    /// entries takes turns at the same locks.
    #[must_use]
    pub fn new(keyring: Arc<dyn KeyringStore>, namespace: KeyringNamespace) -> SharedKeyring {
        let (keyring_file, config_dir) = lock_home();
        let durable = has_home(keyring_file.as_ref(), config_dir.as_ref());
        let locks = LockDir::new(lock_folder_for(keyring_file, config_dir, &namespace));
        SharedKeyring {
            keyring,
            namespace,
            locks,
            durable,
        }
    }

    /// [`SharedKeyring::new`] with its locks under `root` instead of the user's folder: for entries that only the programs with this folder
    /// open, such as those of an account (`devices/folder.rs`), and for a test's keyring (a map) with locks of its own.
    #[must_use]
    pub fn with_lock_root(
        keyring: Arc<dyn KeyringStore>,
        namespace: KeyringNamespace,
        root: &std::path::Path,
    ) -> SharedKeyring {
        let locks = LockDir::new(root.join(namespace_folder(&namespace)));
        SharedKeyring {
            keyring,
            namespace,
            locks,
            durable: true,
        }
    }

    /// [`SharedKeyring::with_lock_root`] for a system that names no configuration folder: its
    /// locks are in the temp folder `root` stands for, and what must outlast a run
    /// ([`SharedKeyring::paid`]) has no place.
    #[cfg(any(test, feature = "testing"))]
    #[must_use]
    pub fn with_temp_lock_root(
        keyring: Arc<dyn KeyringStore>,
        namespace: KeyringNamespace,
        root: &std::path::Path,
    ) -> SharedKeyring {
        SharedKeyring {
            durable: false,
            ..SharedKeyring::with_lock_root(keyring, namespace, root)
        }
    }

    /// The namespace the entries live in.
    #[must_use]
    pub fn namespace(&self) -> &KeyringNamespace {
        &self.namespace
    }

    /// The keyring itself, for the entries azlin-storage's drive key flows keep without these
    /// locks (`crypto::device`: a drive's keys, its member key).
    #[must_use]
    pub fn store(&self) -> &dyn KeyringStore {
        self.keyring.as_ref()
    }

    /// The same keyring as a shared handle, for what keeps one beyond a call (the encryption's
    /// key flows hold it for as long as the drive is open). It is the gated keyring the app made:
    /// a closed gate turns its operations away, whoever holds the handle.
    #[must_use]
    pub fn store_arc(&self) -> Arc<dyn KeyringStore> {
        Arc::clone(&self.keyring)
    }

    /// Where the locks are.
    #[must_use]
    pub fn locks(&self) -> &LockDir {
        &self.locks
    }

    /// The open grant calls of this keyring's credentials ([`crate::outbox`]): with its locks,
    /// so every app and profile that spends the same tokens asks again with the same keys.
    #[must_use]
    pub fn outbox(&self) -> Outbox {
        Outbox::new(self.locks.path().join(crate::outbox::OUTBOX_DIR))
    }

    /// The storage operators the person added ([`crate::operators`]): their pins in this keyring,
    /// their cards in a file beside its locks, where every app of this user finds them.
    #[must_use]
    pub fn operators(&self) -> crate::operators::OperatorStore {
        crate::operators::OperatorStore::new(
            Arc::clone(&self.keyring),
            self.locks.path().join(crate::operators::CARDS_FILE),
        )
    }

    /// Which map key signed the last prices this computer saw, for each storage service ([`crate::prices::SeenSigners`]).
    #[must_use]
    pub fn signers(&self) -> crate::prices::SeenSigners {
        crate::prices::SeenSigners::new(Arc::clone(&self.keyring))
    }

    /// What this user's computer paid for ([`crate::pending::PaidList`]): beside the open calls,
    /// in the folder every process of this user that spends the same credentials finds.
    ///
    /// # Errors
    ///
    /// The system knows no configuration folder, so the locks' folder is the temp folder's: a
    /// receipt is for the customer to keep, and a list there would be gone with the next clean-up.
    pub fn paid(&self) -> CloudResult<crate::pending::PaidList> {
        if !self.durable {
            return Err(CloudError::failed(
                "this system names no configuration folder for the user, so the list of what this \
                 computer paid for has no place to be kept",
            ));
        }
        Ok(crate::pending::PaidList::in_dir(
            &self.locks.path().join("paid"),
        ))
    }

    /// Takes the lock of the entry `key`: one holder in every process of this user at a time.
    ///
    /// # Errors
    ///
    /// When another holder keeps it longer than [`LOCK_WAIT`], or it cannot be taken.
    pub fn lock(&self, key: &str) -> CloudResult<HeldLock> {
        Ok(self.locks.lock(key, LOCK_WAIT)?)
    }

    /// The text of the entry `key`; `None` when there is none.
    ///
    /// # Errors
    ///
    /// When the keyring cannot be read.
    pub fn get(&self, key: &str) -> CloudResult<Option<String>> {
        if let Some(text) = unsaved().get(&self.locks.file_of(key)) {
            return Ok(Some(text.to_string()));
        }
        Ok(self.keyring.get(key)?)
    }

    /// The entry `key` under its lock: a session this process rotated that the keyring did not
    /// take is stored again first, and is the entry's text either way.
    fn read_locked(&self, key: &str) -> CloudResult<Option<Zeroizing<String>>> {
        let file = self.locks.file_of(key);
        let pending = unsaved().get(&file).cloned();
        if let Some(text) = pending {
            if self.keyring.set(key, &text).is_ok() {
                unsaved().remove(&file);
            }
            return Ok(Some(text));
        }
        Ok(self.keyring.get(key)?.map(Zeroizing::new))
    }

    /// Stores `text` under `key`, held under its lock; when the keyring does not take it, this
    /// process keeps it as the entry's text ([`SharedKeyring::get`] and the next spend read it).
    fn keep_locked(&self, key: &str, text: &str) -> Result<(), String> {
        let file = self.locks.file_of(key);
        match self.keyring.set(key, text) {
            Ok(()) => {
                unsaved().remove(&file);
                Ok(())
            }
            Err(e) => {
                unsaved().insert(file, Zeroizing::new(text.to_string()));
                Err(e.to_string())
            }
        }
    }

    /// `held` (the session an app opened a drive with) as the entry of its drive when the
    /// keyring has no session of the drive or cannot be read (a system without a keyring):
    /// this process keeps it then, the next spend takes it and stores it where it can. A
    /// session the keyring has stays the one spent.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken.
    pub fn adopt(&self, held: &AzlinSession) -> CloudResult<()> {
        let drive_id = held.drive_id.as_str();
        self.adopt_entry(&keyring_key(drive_id), &held.to_keyring_secret(), |text| {
            AzlinSession::from_keyring_secret_without_credentials(text)
                .is_ok_and(|s| s.drive_id == drive_id && !s.drive_token.is_empty())
        })
    }

    /// [`SharedKeyring::adopt`] of an entry in another format: `held` becomes the text of `key`
    /// in this process unless the keyring has a text `ours` takes.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken.
    pub fn adopt_entry(
        &self,
        key: &str,
        held: &str,
        ours: impl Fn(&str) -> bool,
    ) -> CloudResult<()> {
        let _lock = self.lock(key)?;
        let file = self.locks.file_of(key);
        if unsaved().contains_key(&file) {
            return Ok(());
        }
        // collapse-ok: the one flattened keyring read. A keyring that cannot be read (locked, not
        // there) tells this process nothing about the entry, and the session it was opened with must
        // not be lost for that: it is kept here as the entry's text, stored again by the next spend.
        let has = self.keyring.get(key).ok().flatten().is_some_and(|text| ours(&text));
        if !has && ours(held) {
            unsaved().insert(file, Zeroizing::new(held.to_string()));
        }
        Ok(())
    }

    /// The drive token of the drive `drive_id`'s session in the keyring, to spend once: under the
    /// drive's lock (the one every refresh and grant of the drive holds) until the spend's
    /// answer is kept or given up. The only way to a refresh.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken, or the keyring holds no session of the drive.
    pub fn spend(&self, drive_id: &str) -> CloudResult<SpendOnce<'_>> {
        let key = keyring_key(drive_id);
        let wanted = drive_id.trim();
        self.spend_entry(&key, wanted, |text| {
            AzlinSession::from_keyring_secret_without_credentials(text)
                .ok()
                .filter(|session| session.drive_id == wanted && !session.drive_token.is_empty())
                .map(|session| session.drive_token)
        })
    }

    /// [`SharedKeyring::spend`] of an entry in another format (AzMail's account sessions): the
    /// token `token_of` reads from the text of the entry `key`, for the drive `drive_id`.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken, or the entry holds no token.
    pub fn spend_entry(
        &self,
        key: &str,
        drive_id: &str,
        token_of: impl FnOnce(&str) -> Option<DriveToken>,
    ) -> CloudResult<SpendOnce<'_>> {
        let lock = self.lock(key)?;
        let entry = self.read_locked(key)?;
        let token = entry
            .as_deref()
            .and_then(|text| token_of(text))
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                TokenError::SignIn(format!(
                    "this device keeps no session of the drive {drive_id}"
                ))
            })?;
        Ok(SpendOnce {
            drive_id: drive_id.trim().to_string(),
            token,
            entry,
            home: Home::Keyring {
                shared: self,
                key: key.to_string(),
            },
            lock: SpendLock::new(lock),
        })
    }



    /// Stores `text` under `key`.
    ///
    /// # Errors
    ///
    /// When the keyring does not take it.
    pub fn set(&self, key: &str, text: &str) -> CloudResult<()> {
        let file = self.locks.file_of(key);
        match self.keyring.set(key, text) {
            Ok(()) => {
                // the keyring has the newest text again
                unsaved().remove(&file);
                Ok(())
            }
            Err(e) => {
                // an entry this process keeps already keeps this text instead
                if let Some(kept) = unsaved().get_mut(&file) {
                    *kept = Zeroizing::new(text.to_string());
                }
                Err(e.into())
            }
        }
    }

    /// Removes the entry `key`.
    ///
    /// # Errors
    ///
    /// When the keyring cannot remove it.
    pub fn delete(&self, key: &str) -> CloudResult<()> {
        unsaved().remove(&self.locks.file_of(key));
        Ok(self.keyring.delete(key)?)
    }

    /// Runs `call` with the newest drive token of `drive_id` the keyring has, under the drive's
    /// lock - the one every refresh of the drive holds: no refresh rotates the token while the
    /// call is out, so a call that takes only the current token (members, keys, lockdown,
    /// restores) never sends a spent one, which the token server would take for a reuse
    /// (AZDRIVE-INTEGRATION §4). One such call at a time per drive.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken, or the keyring has no session of the drive.
    pub fn with_drive_token<T>(
        &self,
        drive_id: &str,
        call: impl FnOnce(&str) -> T,
    ) -> CloudResult<T> {
        let key = keyring_key(drive_id);
        let _lock = self.lock(&key)?;
        let session = self
            .read_locked(&key)?
            .map(|text| AzlinSession::from_keyring_secret(&text))
            .transpose()?
            .filter(|session| session.drive_id == drive_id && !session.drive_token.is_empty())
            .ok_or_else(|| {
                TokenError::SignIn(format!(
                    "this device keeps no session of the drive {drive_id}"
                ))
            })?;
        Ok(call(session.drive_token.as_str()))
    }

    /// The session of a new drive (`bundle`: a sign-up, a paid checkout's) into the drive's
    /// keyring entry - unless the entry holds a session of that drive already, which stays (it
    /// may have rotated since: the sign-up's token is spent then). Under the drive's lock, as
    /// every refresh of the drive is. The entry's text now, and whether it was there already.
    ///
    /// # Errors
    ///
    /// When the lock cannot be taken or the keyring cannot be read or written.
    pub fn keep_new_drive(&self, bundle: &DriveBundle) -> CloudResult<(String, bool)> {
        let key = keyring_key(bundle.drive_id());
        let _lock = self.lock(&key)?;
        if let Some(text) = self.read_locked(&key)? {
            if holds_session_of(&text, bundle)? {
                return Ok((text.to_string(), true));
            }
        }
        let text = bundle.session().to_keyring_secret();
        self.set(&key, &text)?;
        Ok((text, false))
    }
}

/// Whether `text`, the keyring's entry under the id of the drive of `bundle`, is this device's
/// session of that drive already. `false`: something else is there, and the new session may take
/// its place.
///
/// # Errors
///
/// The entry is a session of a drive of ANOTHER storage operator, or - for an operator's drive -
/// anything that is no session of it: an operator chooses the ids of its drives, and one that
/// takes the id of a drive this device has would push that drive's token out of the keyring.
pub(crate) fn holds_session_of(text: &str, bundle: &DriveBundle) -> CloudResult<bool> {
    let id = bundle.drive_id();
    let taken = || {
        CloudError::failed(format!(
            "this device has a drive {id} of another storage operator already, so this one is not kept"
        ))
    };
    let held = AzlinSession::from_keyring_secret_without_credentials(text)
        .ok()
        .filter(|session| session.drive_id == id);
    match held {
        Some(held) if held.operator()? != bundle.operator() => Err(taken()),
        // As before: a session without credentials (a recovery that waits) is no session to keep.
        Some(_) => Ok(AzlinSession::from_keyring_secret(text).is_ok()),
        None if bundle.operator().is_some() => Err(taken()),
        None => Ok(false),
    }
}

/// A drive this device joined with a join code: the first refresh's answer, and the session
/// it made, kept in the keyring (`saved`: whether the keyring took it).
pub struct Joined {
    pub bundle: DriveBundle,
    pub session: AzlinSession,
    pub saved: Result<(), String>,
}

impl Joined {
    /// The drive joined.
    #[must_use]
    pub fn drive_id(&self) -> &str {
        self.bundle.drive_id()
    }
}

/// The join code of the new member that the token server answered with.
fn code_of(server: &TokenServer<'_>, drive_id: &str, name: &str, answer: &serde_json::Value) -> CloudResult<JoinCode> {
    let drive_token = answer["drive_token"].as_str().unwrap_or_default().trim();
    if drive_token.is_empty() {
        return Err(CloudError::failed(
            "the token server's member answer has no drive token",
        ));
    }
    Ok(JoinCode {
        drive_id: drive_id.trim().to_string(),
        drive_token: drive_token.to_string(),
        member: answer["member"].as_str().unwrap_or("member").to_string(),
        name: name.trim().to_string(),
        token_url: server.base().to_string(),
        key_seal: None,
        key_id: None,
    })
}

impl SharedKeyring {
    /// A join code for another device of the drive `drive_id` (`name`: the drive's name there):
    /// a new member family made with the keyring's newest drive token, under the drive's lock
    /// like every grant, with one idempotency key across the retries ([`Outbox::send`]): asked
    /// again after a lost answer it is the same member. `member` names it, else the token
    /// server does. Without a key seal: the caller adds one for an encrypted drive.
    ///
    /// # Errors
    ///
    /// The lock, no session of the drive, the token server's refusal or no answer.
    pub fn invite(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        name: &str,
        member: Option<&str>,
    ) -> CloudResult<JoinCode> {
        let outbox = self.outbox();
        let answer = self.with_drive_token(drive_id, |token| {
            outbox.send(IdempotentScope::AddMember, drive_id, member.unwrap_or(""), |key| {
                server.until_final(|| server.add_member(drive_id, token, member, key))
            })
        })??;
        code_of(server, drive_id, name, &answer)
    }

    /// A join code for the Azlin Bridge of this device: a member of its own that goes when this device goes. As
    /// [`SharedKeyring::invite`].
    ///
    /// # Errors
    ///
    /// As [`SharedKeyring::invite`]; a token server that knows no bridges, and made a device of it: that one is taken out
    /// again.
    pub fn invite_bridge(&self, server: &TokenServer<'_>, drive_id: &str, name: &str) -> CloudResult<JoinCode> {
        let outbox = self.outbox();
        let answer = self.with_drive_token(drive_id, |token| {
            outbox.send(IdempotentScope::AddMember, drive_id, "kind:bridge", |key| {
                server.until_final(|| server.add_bridge(drive_id, token, key))
            })
        })??;
        let code = code_of(server, drive_id, name, &answer)?;
        match MemberName::of(&code.member) {
            MemberName::BridgeOf(_) => Ok(code),
            MemberName::Device => {
                self.remove_member(server, drive_id, &code.member)?;
                Err(CloudError::failed("the storage service of this drive does not know the bridge yet"))
            }
        }
    }

    /// Joins the drive of `code` on this device: the code's token spent once for this
    /// device's first session, kept in the drive's keyring entry before its lock is let go.
    /// When the answer is lost the code is used again as it is: the token server answers the
    /// same token while the one it rotated to was never used.
    ///
    /// # Errors
    ///
    /// The keyring holds a session of the drive already (nothing is spent), the lock, the
    /// token server's refusal or no answer, an answer for another drive.
    pub fn join(&self, server: &TokenServer<'_>, code: &JoinCode) -> CloudResult<Joined> {
        let drive_id = code.drive_id.trim();
        check_id(drive_id)?;
        let key = keyring_key(drive_id);
        let lock = self.lock(&key)?;
        if let Some(text) = self.read_locked(&key)? {
            let held = AzlinSession::from_keyring_secret_without_credentials(&text)
                .is_ok_and(|s| s.drive_id == drive_id && !s.drive_token.is_empty());
            if held {
                return Err(CloudError::failed(format!(
                    "this device has the drive {drive_id} already"
                )));
            }
        }
        let spend = SpendOnce {
            drive_id: drive_id.to_string(),
            token: DriveToken::new(&code.drive_token),
            entry: None,
            home: Home::Keyring { shared: self, key },
            lock: SpendLock::new(lock),
        };
        let rotation = server.refresh(spend, Some(&code.name)).rotated()?;
        if rotation.bundle().drive_id() != drive_id {
            return Err(CloudError::failed(format!(
                "the token server answered for drive {} instead of {drive_id}",
                rotation.bundle().drive_id()
            )));
        }
        let bundle = rotation.bundle().clone();
        let kept = rotation.keep();
        Ok(Joined {
            bundle,
            session: kept.session,
            saved: kept.saved,
        })
    }

    /// Removes the device `member` from the drive `drive_id` (from this device, with the
    /// keyring's newest token under the drive's lock, one key across the retries).
    ///
    /// # Errors
    ///
    /// A member name that is no path segment (nothing is sent), the lock, no session of the
    /// drive, the token server's refusal or no answer.
    pub fn remove_member(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        member: &str,
    ) -> CloudResult<()> {
        check_id(member)?;
        let outbox = self.outbox();
        self.with_drive_token(drive_id, |token| {
            outbox.send(IdempotentScope::RemoveMember, drive_id, member, |key| {
                server.until_final(|| server.remove_member(drive_id, token, member, key))
            })
        })??;
        Ok(())
    }

    /// A key of the drive `drive_id` for the backup host whose folder is `prefix`, for `days` days
    /// ([`TokenServer::create_backup_key`]). Asked once: after a lost answer there may be a key
    /// nobody has the secret of, which [`SharedKeyring::drive_keys`] shows and
    /// [`SharedKeyring::remove_key`] ends.
    ///
    /// # Errors
    ///
    /// The lock, no session of the drive, the token server's refusal or no answer.
    pub fn create_backup_key(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        prefix: &str,
        days: u32,
    ) -> CloudResult<HostKey> {
        let made = self.with_drive_token(drive_id, |token| {
            server.create_backup_key(drive_id, token, prefix, days)
        })?;
        Ok(made?)
    }

    /// A key of the drive `drive_id` that only reads, for `days` days, to sign the addresses of one link
    /// ([`TokenServer::create_link_key`]).
    ///
    /// # Errors
    ///
    /// As [`SharedKeyring::create_backup_key`].
    pub fn create_link_key(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        days: u32,
    ) -> CloudResult<HostKey> {
        let made = self.with_drive_token(drive_id, |token| {
            server.create_link_key(drive_id, token, days)
        })?;
        Ok(made?)
    }

    /// The ticket of a link that lasts longer than a signed address, for the drive `drive_id`
    /// ([`TokenServer::create_link_ticket`]).
    ///
    /// # Errors
    ///
    /// As [`SharedKeyring::create_backup_key`].
    pub fn create_link_ticket(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        link: (&str, &str, u64),
    ) -> CloudResult<crate::LinkTicket> {
        let made = self.with_drive_token(drive_id, |token| {
            server.create_link_ticket(drive_id, token, link)
        })?;
        Ok(made?)
    }

    /// The keys of the drive `drive_id` that work ([`TokenServer::drive_keys`]).
    ///
    /// # Errors
    ///
    /// As [`SharedKeyring::create_backup_key`].
    pub fn drive_keys(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
    ) -> CloudResult<Vec<DriveKey>> {
        let keys = self.with_drive_token(drive_id, |token| {
            server.until_final(|| server.drive_keys(drive_id, token))
        })?;
        Ok(keys?)
    }

    /// Ends the key `key_id` of the drive `drive_id` ([`TokenServer::remove_key`]).
    ///
    /// # Errors
    ///
    /// As [`SharedKeyring::create_backup_key`].
    pub fn remove_key(
        &self,
        server: &TokenServer<'_>,
        drive_id: &str,
        key_id: &str,
    ) -> CloudResult<()> {
        self.with_drive_token(drive_id, |token| {
            server.until_final(|| server.remove_key(drive_id, token, key_id))
        })??;
        Ok(())
    }
}

/// Where the answer of a spend is kept.
enum Home<'k> {
    /// The keyring entry the token was read from.
    Keyring { shared: &'k SharedKeyring, key: String },
    /// The caller keeps it (under the lock it gave).
    Caller,
}

/// How many spends are out in this process (taken, their answer not kept or given up yet), and
/// the waiters for none.
static SPENDS_OUT: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// One spend out, counted in [`SPENDS_OUT`] while it lives.
struct Out;

impl Out {
    fn new() -> Out {
        *SPENDS_OUT.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Out
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        let mut out = SPENDS_OUT.0.lock().unwrap_or_else(PoisonError::into_inner);
        *out = out.saturating_sub(1);
        SPENDS_OUT.1.notify_all();
    }
}

/// Waits up to `limit` until no spend of this process is out (a refresh that spent a token
/// and has not kept its answer yet): an app that quits calls it, so the session a refresh just
/// rotated reaches the keyring. Whether none is out now.
pub fn wait_for_spends(limit: Duration) -> bool {
    let (out, none) = &SPENDS_OUT;
    let guard = out.lock().unwrap_or_else(PoisonError::into_inner);
    let (guard, _) = none
        .wait_timeout_while(guard, limit, |n| *n > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *guard == 0
}

/// The lock a spend holds (a keyring entry's, or the caller's): dropped, it is released.
pub struct SpendLock {
    _lock: Box<dyn std::any::Any>,
    _out: Out,
}

impl SpendLock {
    fn new(lock: impl std::any::Any) -> SpendLock {
        SpendLock {
            _lock: Box::new(lock),
            _out: Out::new(),
        }
    }
}

impl fmt::Debug for SpendLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SpendLock")
    }
}

/// A drive token taken out to be spent once, with the lock that keeps every other process of
/// this user from spending it meanwhile. Only [`SharedKeyring::spend`] (and its kin) make one;
/// [`crate::TokenServer::refresh`] takes it by value. `Debug` shows no secret.
pub struct SpendOnce<'k> {
    drive_id: String,
    token: DriveToken,
    /// The text of the entry the token was read from.
    entry: Option<Zeroizing<String>>,
    home: Home<'k>,
    lock: SpendLock,
}

impl fmt::Debug for SpendOnce<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpendOnce")
            .field("drive_id", &self.drive_id)
            .finish_non_exhaustive()
    }
}

impl<'k> SpendOnce<'k> {
    /// The drive the token opens.
    #[must_use]
    pub fn drive_id(&self) -> &str {
        &self.drive_id
    }

    /// The text of the keyring entry the token was read from: a caller that finds a session in
    /// it that is good enough drops the spend, and nothing was spent.
    #[must_use]
    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref().map(String::as_str)
    }

    /// The entry as the kit's session (with or without credentials).
    #[must_use]
    pub fn session(&self) -> Option<AzlinSession> {
        AzlinSession::from_keyring_secret_without_credentials(self.entry()?).ok()
    }

    /// A token this device was given, not kept in a keyring yet (a join code's), to spend once
    /// under `lock`, the lock of where the caller keeps the answer.
    pub(crate) fn given(
        drive_id: &str,
        token: DriveToken,
        lock: impl std::any::Any,
    ) -> SpendOnce<'static> {
        SpendOnce {
            drive_id: drive_id.trim().to_string(),
            token,
            entry: None,
            home: Home::Caller,
            lock: SpendLock::new(lock),
        }
    }

    /// The token, for the request that spends it.
    #[must_use]
    pub fn token(&self) -> &DriveToken {
        &self.token
    }

    /// The answer `bundle` of the spend (a refresh's, or a lockdown's new grant), under the same
    /// lock until it is kept. [`crate::TokenServer::refresh`] makes it; a test's token server
    /// too.
    pub fn answered(self, bundle: DriveBundle) -> Rotation<'k> {
        Rotation {
            bundle,
            spend: self,
        }
    }
}

/// A refresh's answer: the next token, still under the drive's lock until it is kept. `Debug`
/// shows no secret.
#[must_use = "the token just spent is dead: keep the new session"]
#[derive(Debug)]
pub struct Rotation<'k> {
    bundle: DriveBundle,
    spend: SpendOnce<'k>,
}

/// A rotated session kept: the session, and whether the keyring took it (`Err` why not: this
/// process keeps it meanwhile and its next refresh spends it).
pub struct Kept {
    pub session: AzlinSession,
    pub saved: Result<(), String>,
}

impl<'k> Rotation<'k> {
    /// The answer.
    #[must_use]
    pub fn bundle(&self) -> &DriveBundle {
        &self.bundle
    }

    /// Keeps the answer's session as the kit's keyring text in the entry the token came from,
    /// before the lock is let go.
    pub fn keep(self) -> Kept {
        let session = self.bundle.session();
        let saved = self.keep_text(&session.to_keyring_secret());
        Kept { session, saved }
    }

    /// Keeps `text` (the caller's format of the answer: AzMail's account session) in the entry
    /// the token came from, before the lock is let go. A spend the caller keeps itself
    /// ([`SpendOnce::given`]) keeps nothing here.
    ///
    /// # Errors
    ///
    /// Why the keyring did not take it (this process keeps it meanwhile).
    pub fn keep_text(self, text: &str) -> Result<(), String> {
        match &self.spend.home {
            Home::Keyring { shared, key } => shared.keep_locked(key, text),
            Home::Caller => Ok(()),
        }
    }

    /// The answer and the lock, for a caller that keeps the session itself.
    #[must_use]
    pub fn into_parts(self) -> (DriveBundle, SpendLock) {
        (self.bundle, self.spend.lock)
    }
}

/// A refresh whose outcome is unknown: the request may have been spent (no answer, an answer
/// cut off, a 503 that does not say it spent nothing). The token server answers the same token
/// again as long as the token it may have rotated to was never used, so the only way on is
/// that same token again: [`crate::TokenServer::retry`], now or by a later refresh (the
/// keyring still holds it).
#[derive(Debug)]
pub struct PendingSpend<'k> {
    spend: SpendOnce<'k>,
    error: TokenError,
}

impl<'k> PendingSpend<'k> {
    pub(crate) fn new(spend: SpendOnce<'k>, error: TokenError) -> PendingSpend<'k> {
        PendingSpend { spend, error }
    }

    /// What happened to the request.
    #[must_use]
    pub fn error(&self) -> &TokenError {
        &self.error
    }

    /// Gives up for now: the lock is let go, the keyring keeps the token, and the next refresh
    /// sends it again.
    #[must_use]
    pub fn into_error(self) -> TokenError {
        self.error
    }

    pub(crate) fn into_spend(self) -> SpendOnce<'k> {
        self.spend
    }
}

/// How a refresh ended.
#[derive(Debug)]
#[must_use]
pub enum RefreshOutcome<'k> {
    /// The token was spent for the next one: keep it.
    Rotated(Rotation<'k>),
    /// The token server refused (the token was not spent, or is dead for good: `error` says
    /// which to the user).
    Refused {
        /// What the token server said (`None`: refused here, or an answer that is no refusal of
        /// the contract).
        refusal: Option<azlin_contract::RefreshRefusal>,
        error: TokenError,
    },
    /// No telling whether the token was spent.
    Unknown(PendingSpend<'k>),
}

impl<'k> RefreshOutcome<'k> {
    /// The rotation, or the error to report (an unknown outcome gives up for now).
    ///
    /// # Errors
    ///
    /// The refusal, or what kept the outcome unknown.
    pub fn rotated(self) -> Result<Rotation<'k>, TokenError> {
        match self {
            RefreshOutcome::Rotated(rotation) => Ok(rotation),
            RefreshOutcome::Refused { error, .. } => Err(error),
            RefreshOutcome::Unknown(pending) => Err(pending.into_error()),
        }
    }
}
