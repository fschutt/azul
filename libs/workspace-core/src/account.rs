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
//! (`runner_publish`: the suite, a colon, the seeds in base64). The public half is the file
//! [`ACCOUNT_FILE`] in the folder of the workspace: it holds no secret, and it is how the window knows
//! at its start that an account exists without asking the key store anything.
//!
//! A sign-in is remembered by the device: the file [`SIGNED_IN_FILE`] beside the account file names the
//! id of the key that signed in, and nothing secret. The next start of the window reads it (a file, no
//! key store) and opens signed in; the key store is asked again only by an action that needs the key's
//! signature. "Sign out" deletes the file.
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
    runner_publish::{keys_of_text, keys_text, PublicKeyFile},
    words::{Outcome, Words},
};

/// The name of the account's private key in the key store.
pub const ACCOUNT_KEY_NAME: &str = "azlin-workspace-account";
/// The file of the account's public half, in the folder of the workspace.
pub const ACCOUNT_FILE: &str = "account.json";
/// The layout version of [`ACCOUNT_FILE`].
pub const ACCOUNT_FILE_FMT: u8 = 1;
/// The file that remembers a sign-in, in the folder of the workspace: the id of the key, no secret.
pub const SIGNED_IN_FILE: &str = "signed-in.json";
/// The layout version of [`SIGNED_IN_FILE`].
pub const SIGNED_IN_FILE_FMT: u8 = 1;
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

/// The file that remembers a sign-in: which key signed in, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedInFile {
    /// The header every record starts with.
    pub header: Header,
    /// The id of the key that signed in, as in the account file.
    pub key_id: String,
    /// When it signed in, in seconds since 1970.
    pub since: u64,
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

fn failed(why: &str) -> Words {
    Words::new("azworkspace-login-failed").arg("why", why)
}

/// The file in `dir`.
#[must_use]
pub fn path_in(dir: &Path) -> PathBuf {
    dir.join(ACCOUNT_FILE)
}

/// The account file of `dir`: `None` when there is none. A file that cannot be read is put aside as
/// `account.json.broken` (never deleted), and the window starts as if there were none; the key in the
/// key store is untouched, so "Log in" still finds it and writes the file again.
///
/// # Errors
///
/// `azworkspace-login-file-newer` when the file was written by a newer version: it stays as it is.
pub fn load_file(dir: &Path) -> Outcome<Option<AccountFile>> {
    let path = path_in(dir);
    // no file is no account yet; a file the system does not let us read is the same for the window
    let Ok(bytes) = fs::read(&path) else { return Ok(None) };
    let aside = || {
        let _ = fs::rename(&path, dir.join(format!("{ACCOUNT_FILE}.broken")));
        Ok(None)
    };
    if bytes.len() > MAX_FILE_BYTES {
        return aside();
    }
    let Ok(file) = serde_json::from_slice::<AccountFile>(&bytes) else {
        return aside();
    };
    if file.header.fmt_ver > ACCOUNT_FILE_FMT {
        return Err(Words::new("azworkspace-login-file-newer").arg("path", path.display()));
    }
    if file.header.accepted(Kind::File, ACCOUNT_FILE_FMT, &[SUITE_PLAIN]).is_err() || file.public.keys().is_err() {
        return aside();
    }
    Ok(Some(file))
}

/// Writes the account file into `dir`: a new file next to the old one, then the rename.
///
/// # Errors
///
/// `azworkspace-login-save-failed` when the folder or the file cannot be written.
pub fn save_file(dir: &Path, file: &AccountFile, limits: &Limits) -> Outcome<()> {
    write_json(dir, ACCOUNT_FILE, file, limits)
}

/// Writes `value` as the file `name` of `dir`: a new file next to the old one, then the rename.
fn write_json<T: Serialize>(dir: &Path, name: &str, value: &T, limits: &Limits) -> Outcome<()> {
    let failed = || Words::new("azworkspace-login-save-failed").arg("path", dir.display());
    let json = serde_json::to_vec_pretty(value).map_err(|_| failed())?;
    if json.len() > MAX_FILE_BYTES.min(limits.saved_file_bytes) {
        return Err(failed());
    }
    azul_storage::durable::create_private_dirs(dir).map_err(|_| failed())?;
    let temporary = dir.join(format!("{name}.new"));
    let mut out = fs::File::create(&temporary).map_err(|_| failed())?;
    out.write_all(&json).map_err(|_| failed())?;
    out.sync_all().map_err(|_| failed())?;
    drop(out);
    fs::rename(&temporary, dir.join(name)).map_err(|_| failed())
}

/// Remembers in `dir` that the key `key_id` signed in at `now`.
///
/// # Errors
///
/// `azworkspace-login-save-failed` when the file cannot be written.
pub fn remember(dir: &Path, key_id: &str, now: u64, limits: &Limits) -> Outcome<()> {
    let file = SignedInFile { header: Header::plain(Kind::File, SIGNED_IN_FILE_FMT), key_id: key_id.to_string(), since: now };
    write_json(dir, SIGNED_IN_FILE, &file, limits)
}

/// Whether `dir` remembers a sign-in of the account `file`. A missing, unreadable or newer file, or one
/// that names another key, remembers nothing: the window shows the login. Reads a file only.
#[must_use]
pub fn remembered(dir: &Path, file: Option<&AccountFile>) -> bool {
    let Some(file) = file else { return false };
    let Ok(bytes) = fs::read(dir.join(SIGNED_IN_FILE)) else { return false };
    if bytes.len() > MAX_FILE_BYTES {
        return false;
    }
    let Ok(signed) = serde_json::from_slice::<SignedInFile>(&bytes) else { return false };
    signed.header.accepted(Kind::File, SIGNED_IN_FILE_FMT, &[SUITE_PLAIN]).is_ok() && signed.key_id == file.key_id()
}

/// "Sign out": `dir` forgets the sign-in. No file is fine.
///
/// # Errors
///
/// `azworkspace-login-sign-out-failed` when the file is there and cannot be deleted.
pub fn forget(dir: &Path) -> Outcome<()> {
    match fs::remove_file(dir.join(SIGNED_IN_FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(Words::new("azworkspace-login-sign-out-failed").arg("path", dir.display())),
    }
}

/// Signs a fresh challenge with `keys` and verifies it with the public half of `file`: the key is the
/// account's and it signs.
fn prove(keys: &SigningKeys, file: &AccountFile, policy: &Policy, rng: &mut dyn Rng) -> Outcome<()> {
    let mut challenge = [0u8; CHALLENGE_BYTES];
    rng.fill(&mut challenge).map_err(|_| failed("rng"))?;
    let set = sig::sign(policy, keys, LOGIN_DOMAIN, &challenge, rng).map_err(|e| failed(e.code()))?;
    let public = file.public.keys().map_err(|_| failed("public-key-bad"))?;
    if sig::verify(policy, &public, LOGIN_DOMAIN, &challenge, &set).is_verified() {
        Ok(())
    } else {
        Err(Words::new("azworkspace-login-other-key"))
    }
}

fn file_of(keys: &SigningKeys, created: u64) -> AccountFile {
    AccountFile { header: Header::plain(Kind::File, ACCOUNT_FILE_FMT), public: PublicKeyFile::of(&keys.verify_keys()), created, passkeys: Vec::new() }
}

fn account_of(file: AccountFile, made: bool) -> Account {
    Account { key_id: file.public.key_id.clone(), suite: file.public.suite, file, made }
}

/// "Create new account": a new key pair in the key store, read back and proven. The caller writes the
/// file of the returned account.
///
/// # Errors
///
/// `azworkspace-login-exists` when the store already holds an account key (it is never replaced);
/// `azworkspace-key-store-failed` when the store refuses; `azworkspace-login-failed` with a reason
/// when no key can be made or what was put does not come back.
pub fn create(store: &dyn KeyStore, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Outcome<Account> {
    if store.get(ACCOUNT_KEY_NAME)?.is_some() {
        return Err(Words::new("azworkspace-login-exists"));
    }
    let (_public, keys) = sig::sig_keygen(sig::default_suite(false), rng).map_err(|e| failed(e.code()))?;
    let text = keys_text(&keys);
    store.put(ACCOUNT_KEY_NAME, &text)?;
    // a store that does not give back what was put would lose the account silently
    let back = store.get(ACCOUNT_KEY_NAME)?.ok_or_else(|| failed("not-kept"))?;
    if back.expose() != text.expose() {
        return Err(failed("not-kept"));
    }
    let file = file_of(&keys, now);
    prove(&keys, &file, policy, rng)?;
    Ok(account_of(file, true))
}

/// "Log in": the key of the store, checked against the account file this device knows (when there is
/// one) and proven. Without a file the key is the account, and the returned file is written again.
///
/// # Errors
///
/// `azworkspace-login-no-key` when the store holds no account key; `azworkspace-login-other-key` when
/// the key is not the one of the file; `azworkspace-login-failed` with the reason `key-bad` when what
/// the store holds is not a key; `azworkspace-key-store-failed` when the store refuses.
pub fn log_in(store: &dyn KeyStore, file: Option<&AccountFile>, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Outcome<Account> {
    let text = store.get(ACCOUNT_KEY_NAME)?.ok_or_else(|| Words::new("azworkspace-login-no-key"))?;
    let keys = keys_of_text(&text).map_err(|_| failed("key-bad"))?;
    let file = match file {
        Some(file) => {
            if keys.verify_keys().bundle_id().to_hex() != file.public.key_id {
                return Err(Words::new("azworkspace-login-other-key"));
            }
            file.clone()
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
pub fn create_now(store: &dyn KeyStore, now: u64) -> Outcome<Account> {
    create(store, &Policy::default(), &mut OsRng, now)
}

/// [`log_in`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`log_in`].
pub fn log_in_now(store: &dyn KeyStore, file: Option<&AccountFile>, now: u64) -> Outcome<Account> {
    log_in(store, file, &Policy::default(), &mut OsRng, now)
}

#[cfg(test)]
#[path = "account_test.rs"]
mod account_test;
