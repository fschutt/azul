//! The account of the person who uses the workspace: one signing key pair, no password, no e-mail.
//!
//! "Create new account" makes the key pair under the suite the policy writes first
//! ([`sig::default_suite`], suite 3 today: two signatures that must both hold, one of them
//! post-quantum), puts the private half into the key store (the keyring of a computer, the keystore of
//! a phone) under [`ACCOUNT_KEY_NAME`], reads it back, and proves it by signing a fresh challenge that
//! the public half verifies. "Log in" reads the key, checks that it is the key of the account this
//! device knows, and proves it the same way. No call names an algorithm: a later suite changes the
//! number in the stored text and nothing here.
//!
//! The private half is kept as the text of the workspace's other signing key
//! (`signed_doc`: the suite, a colon, the seeds in base64). The public half is the file
//! [`ACCOUNT_FILE`] in the folder of the workspace: it holds no secret, and it is how the window knows
//! at its start that an account exists without asking the key store anything.
//!
//! A sign-in lasts as long as the window that made it. No file keeps it: every start asks the key store again, and the key store or the
//! window asks the person.
//!
//! The account lives on the device. Nothing here talks to a server.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use azul_crypto::{
    policy::Policy,
    rng::{OsRng, Rng},
    sig::{self, SigningKeys},
};
use serde::{Deserialize, Serialize};

use crate::{
    key_store::KeyStore,
    limits::Limits,
    record::{Header, Kind, SUITE_PLAIN},
    signed_doc::{keys_of_text, keys_text, PublicKeyFile},
    words::{Outcome, Words},
};

/// The name of the account's private key in the key store.
pub const ACCOUNT_KEY_NAME: &str = "azlin-workspace-account";
/// The entry of the key of the account `id` when [`ACCOUNT_KEY_NAME`] is another account's: every account after the first one on a
/// computer has one of its own.
#[must_use]
pub fn own_entry(id: &str) -> String {
    format!("{ACCOUNT_KEY_NAME}-{id}")
}

/// Whether `id` has the form of the id of an account: 32 hexadecimal digits. It is the name of a folder too.
#[must_use]
pub fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The file of the account's public half, in the folder of the workspace.
pub const ACCOUNT_FILE: &str = "account.json";
/// The layout version of [`ACCOUNT_FILE`].
///
/// Version 2 has the form of version 1. It says that the key is in its own place in the keyring
/// (`azul_storage::keyring_places`): a program of the time before finds no key where it looks, and with the
/// newer file it asks for an update instead of offering a new account.
pub const ACCOUNT_FILE_FMT: u8 = 2;
/// The signature domain of the proof that the key is there: it signs nothing else.
pub const LOGIN_DOMAIN: &str = "azlin-workspace-login-v1";
/// The bytes of the challenge a proof signs.
const CHALLENGE_BYTES: usize = 32;
/// The largest account file that is read: one public key bundle of the largest suite and a header.
const MAX_FILE_BYTES: usize = 64 * 1024;

/// The account file: the public half of the account's key and when it was made.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountFile {
    /// The header every record starts with.
    pub header: Header,
    /// The public keys, their suite and the id of the bundle.
    pub public: PublicKeyFile,
    /// When the account was made, in seconds since 1970.
    pub created: u64,
    /// The account's key sealed to each passkey that opens it (the web build, where there is no keyring). Empty
    /// on a computer and a phone, and then not written: the file stays as layout version 1 wrote it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passkeys: Vec<crate::account_passkey::PasskeyWrap>,
}

impl AccountFile {
    /// The id of the account: the id of its key bundle, 32 hexadecimal digits.
    #[must_use]
    pub fn key_id(&self) -> &str {
        &self.public.key_id
    }
}

/// An account whose key was proven now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The id of the key bundle, 32 hexadecimal digits.
    pub key_id: String,
    /// The suite of the key.
    pub suite: u16,
    /// The file of the account, as it is (or is to be) on the disk.
    pub file: AccountFile,
    /// The key was made now ("Create new account"), not read.
    pub made: bool,
}

/// The id as the screen shows it: the first twelve digits in groups of four.
#[must_use]
pub fn short_id(key_id: &str) -> String {
    let digits: Vec<char> = key_id.chars().filter(char::is_ascii_hexdigit).take(12).collect();
    digits.chunks(4).map(|group| group.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// How "Log in" reaches the key on this platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The keyring of a computer (the macOS Keychain, the Windows Credential Manager, the Secret Service).
    Keyring,
    /// The keystore of a phone (the Android KeyStore, the iOS Keychain).
    Keystore,
    /// A passkey of the browser (WebAuthn), for the build that runs in a web page.
    Passkey,
}

impl Route {
    /// The route of a platform: the web first, then the phones, then the computers.
    #[must_use]
    pub const fn of(phone: bool, web: bool) -> Route {
        if web {
            Route::Passkey
        } else if phone {
            Route::Keystore
        } else {
            Route::Keyring
        }
    }
}

/// Why nobody signed in, or why no account was made: one variant for each reason.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The store did not give a key, or did not take one. Nobody knows whether the key is there. The words of the store.
    Store(Words),
    /// The store holds no key of the account.
    NoKey,
    /// The store holds the key of another account.
    OtherKey,
    /// What the store holds is no key.
    BadKey,
    /// The store holds the key of an account already: it is never replaced.
    Exists,
    /// The store took the key and does not give it back.
    NotKept,
    /// The key is there and does not work: the code of what failed.
    Unusable(&'static str),
}

impl Fault {
    /// The sentence about it.
    #[must_use]
    pub fn words(&self) -> Words {
        let failed = |why: &str| Words::new("azworkspace-login-failed").arg("why", why);
        match self {
            Fault::Store(words) => words.clone(),
            Fault::NoKey => Words::new("azworkspace-login-no-key"),
            Fault::OtherKey => Words::new("azworkspace-login-other-key"),
            Fault::BadKey => Words::new("azworkspace-login-key-bad"),
            Fault::Exists => Words::new("azworkspace-login-exists"),
            Fault::NotKept => failed("not-kept"),
            Fault::Unusable(code) => failed(code),
        }
    }
}

/// The file in `dir`.
#[must_use]
pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(ACCOUNT_FILE)
}

/// The account file of `dir`: `None` when there is none. A file that cannot be read, or that another version of the
/// program wrote, is put aside as `account.json.broken` (never deleted), and the window starts as if there were none:
/// nobody is locked out by a file. The key in the key store is untouched, so "Log in" still finds it and writes the file again.
#[must_use]
pub fn load_file(dir: &Path) -> Option<AccountFile> {
    let path = path_in(dir);
    // no file is no account yet; a file the system does not let us read is the same for the window
    let bytes = fs::read(&path).ok()?;
    let aside = || {
        let _ = fs::rename(&path, dir.join(format!("{ACCOUNT_FILE}.broken")));
        None
    };
    if bytes.len() > MAX_FILE_BYTES {
        return aside();
    }
    let Ok(file) = serde_json::from_slice::<AccountFile>(&bytes) else {
        return aside();
    };
    if file.header.accepted(Kind::File, ACCOUNT_FILE_FMT, &[SUITE_PLAIN]).is_err() || file.public.keys().is_err() {
        return aside();
    }
    Some(file)
}

/// Writes the account file into `dir`: a new file next to the old one, then the rename.
///
/// # Errors
///
/// `azworkspace-login-save-failed` when the folder or the file cannot be written.
pub fn save_file(dir: &Path, file: &AccountFile, limits: &Limits) -> Outcome<()> {
    write_json(dir, ACCOUNT_FILE, file, limits)
}

/// Writes `value` as the file `name` of `dir`: a new private file (`0o600` on Unix) next to the
/// old one, then the rename.
pub(crate) fn write_json<T: Serialize>(dir: &Path, name: &str, value: &T, limits: &Limits) -> Outcome<()> {
    let failed = || Words::new("azworkspace-login-save-failed").arg("path", dir.display());
    let json = serde_json::to_vec_pretty(value).map_err(|_| failed())?;
    if json.len() > MAX_FILE_BYTES.min(limits.saved_file_bytes) {
        return Err(failed());
    }
    let temporary = dir.join(format!("{name}.new"));
    let _ = fs::remove_file(&temporary);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut out = azul_storage::durable::open_private(&temporary, &options).map_err(|_| failed())?;
    out.write_all(&json).map_err(|_| failed())?;
    out.sync_all().map_err(|_| failed())?;
    drop(out);
    fs::rename(&temporary, dir.join(name)).map_err(|_| failed())
}

/// Signs a fresh challenge with `keys` and verifies it with the public half of `file`: the key is the
/// account's and it signs.
fn prove(keys: &SigningKeys, file: &AccountFile, policy: &Policy, rng: &mut dyn Rng) -> Result<(), Fault> {
    let mut challenge = [0u8; CHALLENGE_BYTES];
    rng.fill(&mut challenge).map_err(|_| Fault::Unusable("rng"))?;
    let set = sig::sign(policy, keys, LOGIN_DOMAIN, &challenge, rng).map_err(|e| Fault::Unusable(e.code()))?;
    let public = file.public.keys().map_err(|_| Fault::Unusable("public-key-bad"))?;
    if sig::verify(policy, &public, LOGIN_DOMAIN, &challenge, &set).is_verified() {
        Ok(())
    } else {
        Err(Fault::OtherKey)
    }
}

/// The account file of the private half `keys`, for a key that is found without one.
#[must_use]
pub fn file_of_keys(keys: &SigningKeys, created: u64) -> AccountFile {
    file_of(keys, created)
}

fn file_of(keys: &SigningKeys, created: u64) -> AccountFile {
    AccountFile { header: Header::plain(Kind::File, ACCOUNT_FILE_FMT), public: PublicKeyFile::of(&keys.verify_keys()), created, passkeys: Vec::new() }
}

fn account_of(file: AccountFile, made: bool) -> Account {
    Account { key_id: file.public.key_id.clone(), suite: file.public.suite, file, made }
}

/// Which entry of the key store a new account gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// [`ACCOUNT_KEY_NAME`], when nothing is there: the first account of a computer.
    First,
    /// [`own_entry`]: it asks nothing about any other key and stands in the way of none, so it always works.
    Own,
}

/// "Create new account": a new key pair in the key store, read back and proven.
fn create_in(store: &dyn KeyStore, place: Place, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<Account, Fault> {
    if place == Place::First && store.get(ACCOUNT_KEY_NAME).map_err(Fault::Store)?.is_some() {
        return Err(Fault::Exists);
    }
    let (public, keys) = sig::sig_keygen(sig::default_suite(false), rng).map_err(|e| Fault::Unusable(e.code()))?;
    let entry = match place {
        Place::First => ACCOUNT_KEY_NAME.to_string(),
        // the id was made this moment: nothing can be there
        Place::Own => own_entry(&public.bundle_id().to_hex()),
    };
    let text = keys_text(&keys);
    store.put(&entry, &text).map_err(Fault::Store)?;
    // a store that does not give back what was put would lose the account silently
    let back = store.get(&entry).map_err(Fault::Store)?.ok_or(Fault::NotKept)?;
    if back.expose() != text.expose() {
        return Err(Fault::NotKept);
    }
    let file = file_of(&keys, now);
    prove(&keys, &file, policy, rng)?;
    Ok(account_of(file, true))
}

/// "Create new account": a new key pair in the key store, read back and proven. The caller writes the
/// file of the returned account.
///
/// # Errors
///
/// [`Fault::Exists`] when the store already holds an account key (it is never replaced); [`Fault::Store`] when the store
/// refuses; [`Fault::NotKept`] when what was put does not come back; [`Fault::Unusable`] when no key can be made.
pub fn create(store: &dyn KeyStore, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<Account, Fault> {
    create_in(store, Place::First, policy, rng, now)
}

/// "Log in": the key of the store, checked against the account file this device knows (when there is
/// one) and proven. Without a file the key is the account, and the returned file is written again.
///
/// # Errors
///
/// [`Fault::NoKey`] when the store holds no account key; [`Fault::OtherKey`] when the key is not the one of the file;
/// [`Fault::BadKey`] when what the store holds is not a key; [`Fault::Store`] when the store refuses.
pub fn log_in(store: &dyn KeyStore, file: Option<&AccountFile>, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<Account, Fault> {
    let text = store.get(ACCOUNT_KEY_NAME).map_err(Fault::Store)?.ok_or(Fault::NoKey)?;
    let keys = keys_of_text(&text).map_err(|_| Fault::BadKey)?;
    let file = match file {
        Some(file) => {
            if keys.verify_keys().bundle_id().to_hex() != file.public.key_id {
                return Err(Fault::OtherKey);
            }
            // a file of an earlier layout version is written again in this one
            AccountFile { header: Header::plain(Kind::File, ACCOUNT_FILE_FMT), ..file.clone() }
        }
        None => file_of(&keys, now),
    };
    prove(&keys, &file, policy, rng)?;
    Ok(account_of(file, false))
}

/// [`create`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`create`].
pub fn create_now(store: &dyn KeyStore, now: u64) -> Result<Account, Fault> {
    create(store, &Policy::default(), &mut OsRng, now)
}

/// The same for an account beside the others of this computer: its key is the entry [`own_entry`] of its id.
///
/// # Errors
///
/// As [`create`], but never [`Fault::Exists`].
pub fn create_beside_now(store: &dyn KeyStore, now: u64) -> Result<Account, Fault> {
    create_in(store, Place::Own, &Policy::default(), &mut OsRng, now)
}

/// [`log_in`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`log_in`].
pub fn log_in_now(store: &dyn KeyStore, file: Option<&AccountFile>, now: u64) -> Result<Account, Fault> {
    log_in(store, file, &Policy::default(), &mut OsRng, now)
}

#[cfg(test)]
#[path = "account_test.rs"]
mod account_test;
