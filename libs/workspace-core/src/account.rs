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
//! A sign-in is remembered by the device for up to [`SESSION_MAX_SECONDS`]: the file
//! [`SIGNED_IN_FILE`] beside the account file names the id of the key that signed in, when it
//! signed in, when the session expires, and the account key's signature over those fields under
//! [`SESSION_DOMAIN`]. Nothing secret is stored. The next start of the window reads it and
//! verifies the signature against the public key in `account.json` (a file, no key store); only a
//! valid, unexpired v2 marker opens signed in, and the key store is asked again only by an action
//! that needs the key's signature. Missing, unsigned (v1), tampered, expired, or stretched markers
//! are deleted and the login screen is shown. "Sign out" deletes the file.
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
    sig::{self, SigSet, SigningKeys},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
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
/// The file that remembers a sign-in, in the folder of the workspace: signed, expiring, no secret.
pub const SIGNED_IN_FILE: &str = "signed-in.json";
/// The layout version of [`SIGNED_IN_FILE`] (v2 adds `expires_at` and `signature`).
pub const SIGNED_IN_FILE_FMT: u8 = 2;
/// The signature domain of the proof that the key is there: it signs nothing else.
pub const LOGIN_DOMAIN: &str = "azlin-workspace-login-v1";
/// The signature domain of a remembered session marker: it signs nothing else.
pub const SESSION_DOMAIN: &str = "azlin-workspace-session-v1";
/// Maximum lifetime of a remembered session: 8 hours.
pub const SESSION_MAX_SECONDS: u64 = 8 * 3600;
/// Maximum allowed forward clock skew on `since` when verifying a session marker.
const MAX_CLOCK_SKEW_SECONDS: u64 = 60;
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

/// The file that remembers a sign-in: which key signed in, when, when it expires, and the
/// account key's signature over those fields under [`SESSION_DOMAIN`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedInFile {
    /// The header every record starts with.
    pub header: Header,
    /// The id of the key that signed in, as in the account file.
    pub key_id: String,
    /// When it signed in, in seconds since 1970.
    pub since: u64,
    /// When the remembered session expires, in seconds since 1970.
    pub expires_at: u64,
    /// Standard base64 of [`SigSet::to_bytes`] over [`session_message`].
    pub signature: String,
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

/// The canonical bytes signed for a [`SignedInFile`].
#[must_use]
pub fn session_message(key_id: &str, since: u64, expires_at: u64) -> Vec<u8> {
    format!("{SESSION_DOMAIN}\n{key_id}\n{since}\n{expires_at}").into_bytes()
}

/// Signs a session marker with `keys` for `ttl_seconds` (between 1 and [`SESSION_MAX_SECONDS`]).
///
/// # Errors
///
/// [`Fault::Unusable`] when `ttl_seconds` is out of range or signing fails.
pub fn sign_session(
    keys: &SigningKeys,
    key_id: &str,
    policy: &Policy,
    rng: &mut dyn Rng,
    since: u64,
    ttl_seconds: u64,
) -> Result<SignedInFile, Fault> {
    if ttl_seconds == 0 || ttl_seconds > SESSION_MAX_SECONDS {
        return Err(Fault::Unusable("session-ttl"));
    }
    let expires_at = since.checked_add(ttl_seconds).ok_or(Fault::Unusable("session-ttl"))?;
    let msg = session_message(key_id, since, expires_at);
    let set = sig::sign(policy, keys, SESSION_DOMAIN, &msg, rng).map_err(|e| Fault::Unusable(e.code()))?;
    Ok(SignedInFile {
        header: Header::plain(Kind::File, SIGNED_IN_FILE_FMT),
        key_id: key_id.to_string(),
        since,
        expires_at,
        signature: STANDARD.encode(set.to_bytes()),
    })
}

/// Writes a signed session marker to [`SIGNED_IN_FILE`] in `dir` with private permissions.
///
/// # Errors
///
/// `azworkspace-login-save-failed` when the file cannot be written.
pub fn save_session(dir: &Path, signed: &SignedInFile, limits: &Limits) -> Outcome<()> {
    write_json(dir, SIGNED_IN_FILE, signed, limits)
}

/// Checks layout version, key id, lifetime bounds, expiry, and cryptographic signature of `signed`
/// against the public key in `file` at timestamp `now`.
#[must_use]
pub fn verify_session(signed: &SignedInFile, file: &AccountFile, policy: &Policy, now: u64) -> bool {
    if signed.header.accepted(Kind::File, SIGNED_IN_FILE_FMT, &[SUITE_PLAIN]).is_err() {
        return false;
    }
    if signed.key_id != file.key_id() {
        return false;
    }
    if signed.since > now.saturating_add(MAX_CLOCK_SKEW_SECONDS) {
        return false;
    }
    if signed.expires_at <= signed.since || signed.expires_at.saturating_sub(signed.since) > SESSION_MAX_SECONDS {
        return false;
    }
    if now >= signed.expires_at {
        return false;
    }
    let Ok(bytes) = STANDARD.decode(&signed.signature) else { return false };
    let Ok(set) = SigSet::from_bytes(&bytes, &azul_crypto::limits::Limits::default()) else { return false };
    let Ok(public) = file.public.keys() else { return false };
    let msg = session_message(&signed.key_id, signed.since, signed.expires_at);
    sig::verify(policy, &public, SESSION_DOMAIN, &msg, &set).is_verified()
}

/// Returns the verified session's `expires_at` when `dir` holds a valid, unexpired, signed v2
/// [`SIGNED_IN_FILE`] for `file` at timestamp `now`. Missing files return `None`. Unsigned (v1),
/// broken, tampered, expired, or stretched markers are deleted and return `None`. Newer-version
/// files (`fmt_ver > SIGNED_IN_FILE_FMT`) are left untouched and return `None`.
#[must_use]
pub fn remembered_at(dir: &Path, file: Option<&AccountFile>, policy: &Policy, now: u64) -> Option<u64> {
    let Some(file) = file else { return None };
    let bytes = match fs::read(dir.join(SIGNED_IN_FILE)) {
        Ok(bytes) => bytes,
        Err(_) => return None,
    };
    if bytes.len() > MAX_FILE_BYTES {
        let _ = forget(dir);
        return None;
    }
    // Preserve markers written by a newer version of the app while refusing to trust them.
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) {
        if let Some(ver) = value.get("header").and_then(|h| h.get("fmt_ver")).and_then(serde_json::Value::as_u64) {
            if ver > u64::from(SIGNED_IN_FILE_FMT) {
                return None;
            }
        }
    }
    let Ok(signed) = serde_json::from_slice::<SignedInFile>(&bytes) else {
        let _ = forget(dir);
        return None;
    };
    if signed.header.fmt_ver > SIGNED_IN_FILE_FMT {
        return None;
    }
    if verify_session(&signed, file, policy, now) {
        Some(signed.expires_at)
    } else {
        let _ = forget(dir);
        None
    }
}

/// [`remembered_at`] under the default policy.
#[must_use]
pub fn remembered_now(dir: &Path, file: Option<&AccountFile>, now: u64) -> Option<u64> {
    remembered_at(dir, file, &Policy::default(), now)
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

/// "Create new account": a new key pair in the key store, read back and proven. Returns the account
/// and the unlocked [`SigningKeys`] so the caller can sign a session marker without re-reading the
/// keyring.
fn create_keys(store: &dyn KeyStore, place: Place, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<(Account, SigningKeys), Fault> {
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
    Ok((account_of(file, true), keys))
}

/// "Log in": reads and proves the key of the store, returning the account and unlocked keys.
fn log_in_keys(store: &dyn KeyStore, file: Option<&AccountFile>, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<(Account, SigningKeys), Fault> {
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
    Ok((account_of(file, false), keys))
}

/// "Create new account": a new key pair in the key store, read back and proven. The caller writes the
/// file of the returned account.
///
/// # Errors
///
/// [`Fault::Exists`] when the store already holds an account key (it is never replaced); [`Fault::Store`] when the store
/// refuses; [`Fault::NotKept`] when what was put does not come back; [`Fault::Unusable`] when no key can be made.
pub fn create(store: &dyn KeyStore, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<Account, Fault> {
    create_keys(store, Place::First, policy, rng, now).map(|(account, _)| account)
}

/// [`create`] that also signs a remembered session marker for `ttl_seconds` using the unlocked
/// keys directly.
///
/// # Errors
///
/// As [`create`], plus [`Fault::Unusable`] (`session-ttl`) when `ttl_seconds` is invalid.
pub fn create_with_session(
    store: &dyn KeyStore,
    place: Place,
    policy: &Policy,
    rng: &mut dyn Rng,
    now: u64,
    ttl_seconds: u64,
) -> Result<(Account, SignedInFile), Fault> {
    let (account, keys) = create_keys(store, place, policy, rng, now)?;
    let session = sign_session(&keys, &account.key_id, policy, rng, now, ttl_seconds)?;
    Ok((account, session))
}

/// "Log in": the key of the store, checked against the account file this device knows (when there is
/// one) and proven. Without a file the key is the account, and the returned file is written again.
///
/// # Errors
///
/// [`Fault::NoKey`] when the store holds no account key; [`Fault::OtherKey`] when the key is not the one of the file;
/// [`Fault::BadKey`] when what the store holds is not a key; [`Fault::Store`] when the store refuses.
pub fn log_in(store: &dyn KeyStore, file: Option<&AccountFile>, policy: &Policy, rng: &mut dyn Rng, now: u64) -> Result<Account, Fault> {
    log_in_keys(store, file, policy, rng, now).map(|(account, _)| account)
}

/// [`log_in`] that also signs a remembered session marker for `ttl_seconds` using the unlocked
/// keys directly.
///
/// # Errors
///
/// As [`log_in`], plus [`Fault::Unusable`] (`session-ttl`) when `ttl_seconds` is invalid.
pub fn log_in_with_session(
    store: &dyn KeyStore,
    file: Option<&AccountFile>,
    policy: &Policy,
    rng: &mut dyn Rng,
    now: u64,
    ttl_seconds: u64,
) -> Result<(Account, SignedInFile), Fault> {
    let (account, keys) = log_in_keys(store, file, policy, rng, now)?;
    let session = sign_session(&keys, &account.key_id, policy, rng, now, ttl_seconds)?;
    Ok((account, session))
}

/// [`create`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`create`].
pub fn create_now(store: &dyn KeyStore, now: u64) -> Result<Account, Fault> {
    create(store, &Policy::default(), &mut OsRng, now)
}

/// [`create_with_session`] under the default policy and with the system random source.
///
/// # Errors
///
/// As [`create_with_session`].
pub fn create_with_session_now(store: &dyn KeyStore, now: u64, ttl_seconds: u64) -> Result<(Account, SignedInFile), Fault> {
    create_with_session(store, Place::First, &Policy::default(), &mut OsRng, now, ttl_seconds)
}

/// The same for an account beside the others of this computer: its key is the entry [`own_entry`] of its id.
///
/// # Errors
///
/// As [`create_with_session`], but never [`Fault::Exists`].
pub fn create_beside_now(store: &dyn KeyStore, now: u64, ttl_seconds: u64) -> Result<(Account, SignedInFile), Fault> {
    create_with_session(store, Place::Own, &Policy::default(), &mut OsRng, now, ttl_seconds)
}

/// [`log_in`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`log_in`].
pub fn log_in_now(store: &dyn KeyStore, file: Option<&AccountFile>, now: u64) -> Result<Account, Fault> {
    log_in(store, file, &Policy::default(), &mut OsRng, now)
}

/// [`log_in_with_session`] under the default policy and with the system random source.
///
/// # Errors
///
/// As [`log_in_with_session`].
pub fn log_in_with_session_now(
    store: &dyn KeyStore,
    file: Option<&AccountFile>,
    now: u64,
    ttl_seconds: u64,
) -> Result<(Account, SignedInFile), Fault> {
    log_in_with_session(store, file, &Policy::default(), &mut OsRng, now, ttl_seconds)
}

#[cfg(test)]
#[path = "account_test.rs"]
mod account_test;
