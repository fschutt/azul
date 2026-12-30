//! Secrets for `ctl` live in the OS keychain (D20-style: never plaintext on disk): the macOS Keychain
//! (through the Security framework, in-process), the freedesktop Secret Service (`secret-tool`) on
//! Linux, the Credential Manager on Windows (its own functions, in-process). A read tells a secret that is not there
//! from a keychain that could not be read, and says the latter: [`read`] answers [`Read::Found`],
//! [`Read::Absent`] or [`Read::Failed`] with the keychain's reason, and a step that makes a secret
//! when there is none, or that skips work when there is none, matches all three (a failed read is
//! never an absent secret: ARCH28 AR3-2 step 1). [`get_lenient`] folds the last two into none and is
//! the annotated exception for the callers that only show or pass on what is there (each says why at
//! its site: `// gate:keychain::get_lenient( allow: <why> [<id>]`); [`get`] is its old name, which no
//! code calls any more (a gate fails a new caller). Environment variables override for CI
//! (`AZLIN_SECRET_<NAME>`). Where no keychain exists
//! (containers, the cloud sandbox) an encrypted file (argon2id + XSalsa20-Poly1305) with a passphrase
//! from `AZLIN_KEYCHAIN_PASSPHRASE` stands in, and `ctl` says so.
//!
//! The keys that sign ([`is_signing_key`]) are unlocked only when an operation signs: the key
//! store asks its owner once ([`KeyStore::confirm`], Touch ID where it has it), and the keys stay
//! unlocked in memory for [`UNLOCK_FOR`], so a burst of signatures asks once. What only reads
//! checks with their public halves, kept beside them as `<name>.pub` ([`public`]), and never
//! asks. Every other secret (tokens, box keys) is read without asking.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

/// What a read of the keychain answers (azlin-proto's outcome type): found, not there, or failed
/// with a reason.
pub use azlin_proto::outcome::Read;

const SERVICE: &str = "io.azlin.ctl";

/// How long the signing keys stay unlocked after the owner said yes.
pub const UNLOCK_FOR: Duration = Duration::from_secs(5 * 60);

/// Where the secrets live and who confirms an unlock: the OS keychain, or a test's own store.
pub trait KeyStore: Send + Sync {
    /// The secret `name` as stored; none for a store that could not be read too.
    fn get(&self, name: &str) -> Option<String>;
    /// [`KeyStore::get`] that tells a store that could not be read from a secret that is not
    /// there: what a check that must not pass on a missing secret reads (TESTREVIEW27 report 5),
    /// and what a step that makes a secret when there is none reads ([`read`]).
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.get(name))
    }
    /// Stores `value` as `name`.
    fn set(&self, name: &str, value: &str) -> Result<(), String>;
    /// Removes `name`; nothing happens when it is not there.
    fn delete(&self, name: &str) -> Result<(), String>;
    /// The owner confirms that this computer may sign now (`reason` says what for).
    fn confirm(&self, reason: &str) -> Result<(), String>;
    /// What tells this store's secrets apart from another's of the same name (another file).
    fn scope(&self) -> String {
        String::new()
    }
}

/// The keychain of this computer ([`backend`]).
struct OsStore;

impl KeyStore for OsStore {
    fn get(&self, name: &str) -> Option<String> {
        backend_get(name)
    }

    fn read(&self, name: &str) -> Result<Option<String>, String> {
        backend_read(name)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        backend_set(name, value)
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        backend_delete(name)
    }

    /// The OS keychains ask on their own when an item they protect is read; there is nothing
    /// more to ask before.
    fn confirm(&self, _reason: &str) -> Result<(), String> {
        Ok(())
    }

    fn scope(&self) -> String {
        match backend() {
            Backend::File => format!("file {}", file_path().display()),
            b => format!("{b:?}"),
        }
    }
}

/// The signing keys unlocked now, and until when.
#[derive(Default)]
struct Unlocked {
    until: Option<Instant>,
    keys: BTreeMap<String, Zeroizing<String>>,
}

/// What a signing key needs before it is read.
enum Gate<'a> {
    /// The key is unlocked in memory already.
    Cached(String),
    /// The owner said yes (now, or earlier in the burst): the unlocked keys to keep the key in
    /// once it is read, and the name it is kept as.
    Open(MutexGuard<'a, Unlocked>, String),
}

/// A key store with the gate in front of its signing keys.
pub struct Keyring {
    store: Arc<dyn KeyStore>,
    unlock_for: Duration,
    unlocked: Mutex<Unlocked>,
}

impl Keyring {
    /// The gate in front of `store`, unlocking for [`UNLOCK_FOR`].
    pub fn new(store: Arc<dyn KeyStore>) -> Keyring {
        Keyring {
            store,
            unlock_for: UNLOCK_FOR,
            unlocked: Mutex::new(Unlocked::default()),
        }
    }

    /// The same gate, unlocking for `d`.
    #[must_use]
    pub fn with_unlock_for(mut self, d: Duration) -> Keyring {
        self.unlock_for = d;
        self
    }

    /// The unlocked keys, emptied once their time is over.
    fn unlocked(&self) -> MutexGuard<'_, Unlocked> {
        let mut u = self.unlocked.lock().unwrap_or_else(|p| p.into_inner());
        if u.until.is_some_and(|t| Instant::now() >= t) {
            *u = Unlocked::default();
        }
        u
    }

    fn cache_key(&self, name: &str) -> String {
        format!("{}\n{name}", self.store.scope())
    }

    /// The signing key `name` in memory when it is unlocked, else once the owner confirmed (the
    /// first key of a burst asks, the rest ride on the answer); the owner's no is the error.
    fn gate(&self, name: &str) -> Result<Gate<'_>, String> {
        let at = self.cache_key(name);
        let mut u = self.unlocked();
        if let Some(v) = u.keys.get(&at) {
            return Ok(Gate::Cached(String::clone(v)));
        }
        if u.until.is_none() {
            self.store.confirm(&format!("sign with {name}"))?;
            u.until = Some(Instant::now() + self.unlock_for);
        }
        Ok(Gate::Open(u, at))
    }

    /// Keeps `value`, just read as the signing key `name`, unlocked (as `at`), and its public half
    /// beside it.
    fn keep_unlocked(&self, mut u: MutexGuard<'_, Unlocked>, at: String, name: &str, value: &str) {
        u.keys.insert(at, Zeroizing::new(value.to_string()));
        drop(u);
        self.keep_public(name, value);
    }

    /// `name` from the store; a signing key only while unlocked, the first one of a burst after
    /// the owner confirmed. None for a key that is not there and for one that could not be read
    /// (said): [`Keyring::read`] tells them apart.
    pub fn get(&self, name: &str) -> Option<String> {
        if !is_signing_key(name) {
            return self.store.get(name);
        }
        match self.gate(name) {
            Err(e) => {
                say!("the signing keys stay locked: {e}");
                None
            }
            Ok(Gate::Cached(v)) => Some(v),
            Ok(Gate::Open(u, at)) => {
                let v = self.store.get(name)?;
                self.keep_unlocked(u, at, name, &v);
                Some(v)
            }
        }
    }

    /// `name` as a three-way answer: found, not there, or why it could not be read. A signing key
    /// is unlocked as [`Keyring::get`] unlocks it, and an owner who says no is a read that failed
    /// (the signing keys stay locked), never a key that is not there.
    pub fn read(&self, name: &str) -> Read<String> {
        if !is_signing_key(name) {
            return Read::lookup(self.store.read(name));
        }
        match self.gate(name) {
            Err(e) => Read::Failed(format!("the signing keys stay locked: {e}")),
            Ok(Gate::Cached(v)) => Read::Found(v),
            Ok(Gate::Open(u, at)) => match self.store.read(name) {
                Ok(Some(v)) => {
                    self.keep_unlocked(u, at, name, &v);
                    Read::Found(v)
                }
                Ok(None) => Read::Absent,
                Err(e) => Read::Failed(e),
            },
        }
    }

    /// [`Keyring::read`] from the store itself, also while the key is unlocked in memory: somebody
    /// may have put another key in its place by hand. The public half beside it is renewed.
    pub fn read_anew(&self, name: &str) -> Read<String> {
        let key = self.cache_key(name);
        self.unlocked().keys.remove(&key);
        self.read(name)
    }

    /// Stores `value` as `name`; a signing key's public half goes beside it.
    pub fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.store.set(name, value)?;
        if is_signing_key(name) {
            let key = self.cache_key(name);
            let mut u = self.unlocked();
            if u.until.is_some() {
                u.keys.insert(key, Zeroizing::new(value.to_string()));
            } else {
                u.keys.remove(&key);
            }
            drop(u);
            if let Some(p) = public_half(name, value) {
                self.store.set(&public_name(name), &p)?;
            }
        }
        Ok(())
    }

    /// Removes `name`, and a signing key's public half with it.
    pub fn delete(&self, name: &str) -> Result<(), String> {
        self.store.delete(name)?;
        if is_signing_key(name) {
            let key = self.cache_key(name);
            self.unlocked().keys.remove(&key);
            self.store.delete(&public_name(name))?;
        }
        Ok(())
    }

    /// The public half of the signing key `name`, without asking anyone: the half kept beside
    /// it, else the unlocked key's. A key stored before the halves were kept is read once,
    /// and its half kept from then on.
    pub fn public(&self, name: &str) -> Option<String> {
        if let Some(p) = self.store.get(&public_name(name)) {
            return Some(p);
        }
        let key = self.cache_key(name);
        if let Some(v) = self.unlocked().keys.get(&key) {
            return public_half(name, v);
        }
        let v = Zeroizing::new(self.store.get(name)?);
        self.keep_public(name, &v)
    }

    /// [`Keyring::public`] that tells a keychain that could not be read (its error) from a key
    /// that is not there (none). A key that is there and does not read as one is an error too: it
    /// is no absent key, and nothing may be made over it.
    pub fn public_checked(&self, name: &str) -> Result<Option<String>, String> {
        if let Some(p) = self.store.read(&public_name(name))? {
            return Ok(Some(p));
        }
        let key = self.cache_key(name);
        if let Some(v) = self.unlocked().keys.get(&key) {
            return public_half(name, v)
                .map(Some)
                .ok_or_else(|| not_a_key(name));
        }
        let Some(v) = self.store.read(name)? else {
            return Ok(None);
        };
        let v = Zeroizing::new(v);
        self.keep_public(name, &v)
            .map(Some)
            .ok_or_else(|| not_a_key(name))
    }

    /// Keeps the public half of `value` beside `name` when it is not there yet (or differs).
    fn keep_public(&self, name: &str, value: &str) -> Option<String> {
        let p = public_half(name, value)?;
        let at = public_name(name);
        if self.store.get(&at).as_deref() != Some(p.as_str()) {
            if let Err(e) = self.store.set(&at, &p) {
                say!("the keychain did not take {at} ({e}): the next read asks for {name} again");
            }
        }
        Some(p)
    }

    /// Forgets the unlocked keys: the next signature asks again.
    pub fn lock(&self) {
        *self.unlocked() = Unlocked::default();
    }
}

/// Why a secret that is stored is no absent one when it does not read as the key its name says.
fn not_a_key(name: &str) -> String {
    format!("{name} is in the key store but does not read as a key: it is kept as it is")
}

/// The key store this run works with: its own (a test's), else this computer's keychain.
fn keyring() -> Arc<Keyring> {
    if let Some(k) = crate::ctx::keyring() {
        return k;
    }
    static OS: OnceLock<Arc<Keyring>> = OnceLock::new();
    OS.get_or_init(|| Arc::new(Keyring::new(Arc::new(OsStore))))
        .clone()
}

/// The last part of a secret's name (`trial/token-master` -> `token-master`).
fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Whether `name` is a key that signs (rows and credentials, tokens, maps): read only when an
/// operation signs.
pub fn is_signing_key(name: &str) -> bool {
    matches!(
        leaf(name),
        "token-master" | "token-master-next" | "jwt-seed" | "map-key" | "payments-key"
    )
}

/// Where the public half of the signing key `name` is kept.
fn public_name(name: &str) -> String {
    format!("{name}.pub")
}

/// The public half of the signing key `name` holding `value`: `g<N>:<public key>` anchors
/// (newest first for the token master's generations), the names of a map key and its root key
/// ([`azlin_proto::placement::sign::MapKeyCard`]; the public key itself is longer than some key
/// stores take), or the JWT seed's public key.
fn public_half(name: &str, value: &str) -> Option<String> {
    use azlin_proto::master::MasterKey;
    match leaf(name) {
        "token-master" => MasterKey::parse_list(value).ok().map(|keys| {
            keys.iter()
                .map(MasterKey::anchor)
                .collect::<Vec<_>>()
                .join(",")
        }),
        "token-master-next" => MasterKey::parse(value).ok().map(|k| k.anchor()),
        // the current one, and those that a rotation keeps beside it (`map-key-g3`)
        name if name == "map-key" || name.starts_with("map-key-g") => {
            azlin_proto::placement::sign::MapKey::from_entry(value)
                .ok()
                .map(|k| k.card().to_string())
        }
        "jwt-seed" => azlin_proto::keys::Seed::from_b64(value)
            .ok()
            .map(|s| azlin_proto::b64(s.identity().verifying_key().as_bytes())),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    MacOs,
    SecretTool,
    Windows,
    File,
}

/// The key stores `AZLIN_KEYCHAIN` names.
pub const BACKEND_NAMES: [&str; 4] = ["macos", "secret-tool", "windows", "file"];

/// Why a run refuses: `AZLIN_KEYCHAIN` names no key store. A typo (`macOS`) once chose the
/// encrypted file in silence, so the secrets went elsewhere than asked; every run checks it first
/// (`run`, the typed calls).
pub fn backend_refusal() -> Option<String> {
    let b = crate::ctx::var("AZLIN_KEYCHAIN").ok()?;
    (!BACKEND_NAMES.contains(&b.as_str())).then(|| {
        format!(
            "AZLIN_KEYCHAIN={b:?} names no key store: one of {}",
            BACKEND_NAMES.join(", ")
        )
    })
}

/// The key store a run on the `kind` environment uses (ARCH28 RF36, C1-11): [`backend`], except
/// that the live environment refuses a debug build's test file. A debug build never asks the OS
/// keychain and, with no `AZLIN_KEYCHAIN_PASSPHRASE`, opens its encrypted file with a passphrase
/// anyone with the source knows: live's secrets (the token master, the signing keys' seeds, the
/// provider tokens) would sit behind it, and nothing said so.
///
/// # Errors
/// The run is on live, on a debug build, and its key store is the file with the built-in passphrase.
pub fn backend_for(kind: super::env::Env) -> Result<Backend, String> {
    let b = backend();
    if kind.is_live()
        && b == Backend::File
        && cfg!(debug_assertions)
        && crate::ctx::var("AZLIN_KEYCHAIN_PASSPHRASE").is_err()
    {
        return Err("the live environment's secrets are not kept in a debug build's test file: its passphrase is built in, and anyone with the source knows it. Use a release build (it asks the OS keychain), or set AZLIN_KEYCHAIN_PASSPHRASE".to_string());
    }
    Ok(b)
}

pub fn backend() -> Backend {
    if let Ok(b) = crate::ctx::var("AZLIN_KEYCHAIN") {
        return match b.as_str() {
            "macos" => Backend::MacOs,
            "secret-tool" => Backend::SecretTool,
            "windows" => Backend::Windows,
            // "file"; another name never gets this far (backend_refusal)
            _ => Backend::File,
        };
    }
    // a debug build never asks the OS keychain: every rebuild is a new code signature, and macOS
    // would ask again for each entry it reads; its secrets live in the encrypted test file
    if cfg!(debug_assertions) {
        return Backend::File;
    }
    if cfg!(target_os = "macos") {
        Backend::MacOs
    } else if cfg!(target_os = "windows") {
        Backend::Windows
    } else if which("secret-tool") && crate::ctx::var("DBUS_SESSION_BUS_ADDRESS").is_ok() {
        Backend::SecretTool
    } else {
        Backend::File
    }
}

pub fn describe() -> String {
    match backend() {
        Backend::MacOs => "macOS Keychain".into(),
        Backend::SecretTool => "Secret Service (secret-tool)".into(),
        Backend::Windows => "Windows Credential Manager".into(),
        Backend::File if cfg!(debug_assertions) => format!(
            "encrypted test file {} (a debug build never asks the OS keychain; passphrase from AZLIN_KEYCHAIN_PASSPHRASE, else the debug builds' own)",
            file_path().display()
        ),
        Backend::File => format!(
            "encrypted file {} (no OS keychain found; passphrase from AZLIN_KEYCHAIN_PASSPHRASE)",
            file_path().display()
        ),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C probe: a PATH search skips what it cannot look at, as a shell does; no `secret-tool` found falls back to the encrypted file and `keychain describe` says which"
)]
fn which(bin: &str) -> bool {
    crate::ctx::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

/// The environment variable that overrides the keychain's `name` (`AZLIN_SECRET_<NAME>`).
pub fn env_name(name: &str) -> String {
    format!(
        "AZLIN_SECRET_{}",
        name.to_ascii_uppercase().replace(['/', '-', '.'], "_")
    )
}

/// The variable that stands in for the keychain's `name` ([`env_name`]); none for a live entry
/// (`live/...`, K10-4): live reads its own store, its signing keys behind the unlock prompt.
fn stand_in(name: &str) -> Option<String> {
    let live = name
        .split_once('/')
        .is_some_and(|(env, _)| super::env::Env::of(env).is_live());
    if live {
        return None;
    }
    crate::ctx::var(env_name(name)).ok()
}

/// The secret `name`: its environment variable (not live's, [`stand_in`]), else the key store (a
/// signing key unlocked for an operation that signs). None when the key store holds none and when
/// it could not be read (said): a step that makes a secret when there is none, or skips work when
/// there is none, must not take a read that failed for an absent secret, and reads [`read`].
///
/// This is [`get_lenient`] under its old name. No code calls it any more (X-DELTA-STRUCT-KIT-9: the
/// nine callers moved, each with its reason, and the gate of `keychain_writers_tests.rs` fails a new
/// one); it is compiled for the tests that call it and for nothing else (a build without them has
/// no caller: dead code), and goes with the last of them.
#[cfg(test)]
pub fn get(name: &str) -> Option<String> {
    get_lenient(name)
}

/// The secret `name` as a three-way answer: its environment variable (not live's,
/// [`stand_in`]) or the key store's value is [`Read::Found`]; a key store that holds none is
/// [`Read::Absent`]; one that could not be read (locked and its password refused, a cancelled
/// prompt, no Secret Service, a wrong passphrase for the encrypted file, an owner who said no to
/// an unlock) is [`Read::Failed`] with its reason. Making a secret "when there is none" matches
/// all three: only `Absent` makes one.
pub fn read(name: &str) -> Read<String> {
    if let Some(v) = stand_in(name) {
        return Read::Found(v);
    }
    keyring().read(name)
}

/// [`read`] of a signing key from the key store itself, never from memory, so that the public half
/// beside it is the one of the key that is there now.
pub fn read_anew(name: &str) -> Read<String> {
    if let Some(v) = stand_in(name) {
        return Read::Found(v);
    }
    keyring().read_anew(name)
}

/// [`public_checked`] as a three-way answer: the public half of the signing key `name`, never
/// asking anyone to unlock it. What an existence check of a signing key reads.
pub fn read_public(name: &str) -> Read<String> {
    Read::lookup(public_checked(name))
}

/// The error of a step that stops because the key store could not say whether `what` is there
/// (`why`: the key store's reason): nothing was made and nothing was changed. The kind is `failed`,
/// so a window shows the reason ([`super::out::FAILED`]).
pub fn not_read(what: &str, why: &str) -> anyhow::Error {
    super::out::err(
        super::out::FAILED,
        format!("{what} could not be read from the key store ({why}): nothing was changed"),
    )
}

/// Whether the key store holds none of `what`, from `read` ([`read`] or [`read_public`]): true to
/// make it, false when it is there. A key store that could not say stops the step
/// ([`not_read`]): it is no key store without `what`.
///
/// # Errors
/// The key store could not be read.
pub fn holds_none(what: &str, read: Read<String>) -> anyhow::Result<bool> {
    match read {
        Read::Found(_) => Ok(false),
        Read::Absent => Ok(true),
        Read::Failed(why) => Err(not_read(what, &why)),
    }
}

/// A secret that is made once and kept: the stored one, else a new one from `make`, stored first.
/// Returns the value and whether it was made now.
///
/// This is the one shape of a creator (ARCH28 AR3-2 step 1; X-DELTA-OPS-CMD-25): only
/// [`Read::Absent`] makes a secret. A key store that could not be read ([`Read::Failed`]) may hold
/// it, and a new one stored over it loses everything sealed, signed or pinned to the old one: the
/// run stops with the key store's reason ([`not_read`]). The new value is written, and the write
/// checked, BEFORE the caller uses it: a key used and then lost with the process is a key nobody
/// holds. `what` names the secret in the refusal.
///
/// # Errors
/// The key store could not be read; `make` failed; the key store did not take the new value.
pub fn kept_or_made(
    name: &str,
    what: &str,
    make: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<(String, bool)> {
    match seen(name, what)? {
        Seen::Found(v, _) => Ok((v, false)),
        Seen::Absent(none) => {
            let v = make()?;
            create(none, name, &v).map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
            Ok((v, true))
        }
    }
}

// ---- the seal: a write of a secret needs the witness of a strict read (ARCH29 C4) ------------------
//
// [`set`] and [`delete`] write whatever they are told, and nothing ties a write to a read of what
// it writes over: a read that failed treated as "none yet", then a write, is the defect behind
// X-DELTA-OPS-CMD-3 to -6 and -25. The functions below are the other way in. A creator takes an
// [`Absent`] and an overwrite or a removal takes a [`Found`], and the only places that make
// either are [`seen`] (the strict read: a read that failed is an error there, never an absent
// secret) and [`create`] (which hands back the `Found` of what it made). The old [`set`] and
// [`delete`] stay while their callers move over, one file at a time; the gate in
// `keychain_writers_tests.rs` lists the ones that have not.
//
// A key store has NO atomic create and no compare-and-set: the OS keychains, the Secret Service
// and the encrypted file offer a read, a write and a removal, each alone. What the seal does about
// that is look again, and say what it cannot do (X-DELTA-STRUCT-KIT-8):
//
// - a [`Found`] holds a DIGEST of what was read (never the value), and [`replace`] reads the
//   secret again and refuses when it is not what was read: a read-modify-write that lost the race
//   (two azctl, the window's job and a terminal, both adding a phone) is refused with nothing
//   written, where the write that follows a read blindly kept the last writer's list only;
// - [`create`] reads once more just before it writes and refuses when the secret has appeared
//   since the read that decided to create. This narrows the window from the length of the step that
//   decided (the keys it generated, the questions it asked) to the gap between that last read and
//   the write; it does not close it. Two runs that both read none, both look again at the same
//   instant and both write, leave the later write, and only a lease (one run at a time) closes
//   that. A creator whose loss would hurt takes one;
// - [`put`] is make-or-overwrite and NOT compare-and-set: it reads and writes in one call, for a
//   value a person or a run CHOSE whatever was there (a token the person typed). A step that
//   decides from what it read (makes a secret when there was none, changes what it read) keeps the
//   witness of ITS read and calls [`create`] or [`replace`] ([`Witness`]).

/// How a witness was read: the secret itself, or the public half of a signing key, which asks
/// nobody to unlock the key ([`seen_public`]). A witness looks again the way it looked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Via {
    Secret,
    Public,
}

impl Via {
    fn read(self, name: &str) -> Read<String> {
        match self {
            Via::Secret => read(name),
            Via::Public => read_public(name),
        }
    }
}

/// What was read, as a digest: the witness must never hold the secret. The digest says "it was
/// this" to a second read; it is kept in memory for the length of one step and is printed nowhere.
fn digest_of(value: &str) -> [u8; 32] {
    *blake3::hash(value.as_bytes()).as_bytes()
}

/// The proof that the key store was read and held nothing under `name`: the licence to make it.
/// Minted only by [`seen`], bound to the name it was read under, and consumed by [`create`]. It has
/// no other constructor and no `Clone`, `Default` or `Deserialize`: a creator that holds one read
/// first, and what it read says there is nothing to write over. It proves that a READ found
/// nothing, not that nobody is writing: [`create`] looks once more, and a key store has no atomic
/// create (see the seal's notes above).
#[must_use = "an Absent is the licence to make the secret: pass it to create"]
#[derive(Debug)]
pub struct Absent {
    name: String,
    via: Via,
}

/// The proof that the key store held `name` when it was read ([`seen`]) or made ([`create`]): what
/// a replacement or a removal names, so an overwrite shows what it overwrites. It holds the name
/// and a digest of the value, never the secret, and has no constructor beyond those two.
/// [`replace`] reads the secret again and refuses when its digest differs.
pub struct Found {
    name: String,
    via: Via,
    digest: [u8; 32],
}

impl Found {
    /// The proof of a secret that holds `value` now: made by [`create`] or written by [`put`].
    fn of(name: &str, value: &str) -> Found {
        Found {
            name: name.to_string(),
            via: Via::Secret,
            digest: digest_of(value),
        }
    }
}

/// What a `Found` says never includes the secret, nor the digest that stands for it.
impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Found")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What the strict read of one secret found ([`seen`]).
pub enum Seen {
    /// There: its value, and the proof that it was read.
    Found(String, Found),
    /// Not there: the licence to make it.
    Absent(Absent),
}

/// What a `Seen` says never includes the secret.
impl std::fmt::Debug for Seen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Seen::Found(_, proof) => write!(f, "Seen::Found(<the secret>, {proof:?})"),
            Seen::Absent(none) => write!(f, "Seen::Absent({none:?})"),
        }
    }
}

/// What a read-modify-write holds to write its result: the witness of the read that found the
/// secret (written over only while it is still what was read) or of the one that found none
/// (made only while it is still not there). [`Seen::split`] makes one, [`Witness::write`] spends
/// it.
#[must_use = "a Witness is the licence to write: spend it with write"]
#[derive(Debug)]
pub enum Witness {
    Found(Found),
    Absent(Absent),
}

impl Seen {
    /// The value that was read (none when the key store held none) and the witness of the read,
    /// for a step that changes what it read and writes the result back ([`Witness::write`]). No
    /// `#[must_use]` of its own: the witness is one, and a result thrown away is flagged by it
    /// (`clippy::double_must_use`).
    pub fn split(self) -> (Option<String>, Witness) {
        match self {
            Seen::Found(value, there) => (Some(value), Witness::Found(there)),
            Seen::Absent(none) => (None, Witness::Absent(none)),
        }
    }
}

impl Witness {
    /// Writes `value` as `name`: [`replace`] over what was read, or [`create`] where none was.
    ///
    /// # Errors
    /// As [`replace`] and [`create`]: the secret changed (or appeared, or went) since the read, it
    /// could not be read again, or the key store did not take the value.
    pub fn write(self, name: &str, value: &str) -> Result<(), String> {
        match self {
            Witness::Found(there) => replace(&there, name, value),
            Witness::Absent(none) => create(none, name, value).map(|_made| ()),
        }
    }
}

/// The strict read: the secret `name` ([`read`]) with the witness of what it found. A key store
/// that could not be read stops the step with the key store's reason ([`not_read`], kind
/// `failed`; `what` names the secret): nothing was changed, and no witness exists for a secret
/// that may be there.
///
/// # Errors
/// The key store could not be read.
pub fn seen(name: &str, what: &str) -> anyhow::Result<Seen> {
    match read(name) {
        Read::Found(value) => {
            let digest = digest_of(&value);
            Ok(Seen::Found(
                value,
                Found {
                    name: name.to_string(),
                    via: Via::Secret,
                    digest,
                },
            ))
        }
        Read::Absent => Ok(Seen::Absent(Absent {
            name: name.to_string(),
            via: Via::Secret,
        })),
        Read::Failed(why) => Err(not_read(what, &why)),
    }
}

/// [`seen`] for a signing key read by its public half ([`read_public`]): the existence check that
/// asks nobody to unlock the key, which is what a step that plans or makes the token master or the
/// JWT seed reads. `Seen::Found` holds the public half; the proofs are for `name` all the same, and
/// look again at the public half ([`replace`] and [`create`] ask nobody either).
///
/// # Errors
/// The key store could not be read.
pub fn seen_public(name: &str, what: &str) -> anyhow::Result<Seen> {
    match read_public(name) {
        Read::Found(public) => {
            let digest = digest_of(&public);
            Ok(Seen::Found(
                public,
                Found {
                    name: name.to_string(),
                    via: Via::Public,
                    digest,
                },
            ))
        }
        Read::Absent => Ok(Seen::Absent(Absent {
            name: name.to_string(),
            via: Via::Public,
        })),
        Read::Failed(why) => Err(not_read(what, &why)),
    }
}

/// The words of a witness that was read for another secret than the one it is used on.
fn wrong_witness(read_for: &str, used_on: &str) -> String {
    format!("the key store was read for {read_for}, not for {used_on}: nothing was changed")
}

/// The words of a secret that could not be read again just before it was written.
fn unread_again(name: &str, why: &str) -> String {
    format!("{name} could not be read again before it was written ({why}): nothing was changed")
}

/// Makes `name`: the only creator. The key store held none when `absent` was read, and the new
/// value is written, and the write checked, before this returns; what it hands back is the proof
/// that `name` is there now (a cleanup of what a step made names it).
///
/// A key store has no atomic create, so this reads `name` once more just before it writes: a
/// secret that another run made since the read that decided to create is refused with nothing
/// written (the window is the gap between that look and the write, not the whole step that decided;
/// see the seal's notes above for what only a lease closes).
///
/// # Errors
/// `absent` was read for another name; `name` is there now, or could not be read again; the key
/// store did not take the value.
pub fn create(absent: Absent, name: &str, value: &str) -> Result<Found, String> {
    if absent.name != name {
        return Err(wrong_witness(&absent.name, name));
    }
    match absent.via.read(name) {
        Read::Absent => {}
        Read::Found(_) => {
            return Err(format!(
                "{name} was made by another run since the key store was read for it: nothing was written (a key store has no atomic create; read it again and decide again)"
            ))
        }
        Read::Failed(why) => return Err(unread_again(name, &why)),
    }
    set(name, value)?;
    Ok(Found::of(name, value))
}

/// Writes `value` over `name`, which `prev` says was read, and only while it is still what was
/// read: an overwrite shows what it overwrites, and one that would lose another writer's change is
/// refused. `name` is read again, the way `prev` read it, and its digest must be the digest `prev`
/// holds; a secret that changed, that was removed or that cannot be read now is an error with
/// nothing written (a key store has no compare-and-set, so a write in the gap after this look
/// stays possible; see the seal's notes above).
///
/// # Errors
/// `prev` was read for another name; `name` changed, went or could not be read again since; the
/// key store did not take the value.
pub fn replace(prev: &Found, name: &str, value: &str) -> Result<(), String> {
    if prev.name != name {
        return Err(wrong_witness(&prev.name, name));
    }
    match prev.via.read(name) {
        Read::Found(now) if digest_of(&now) == prev.digest => {}
        Read::Found(_) => {
            return Err(format!(
                "{name} changed in the key store since it was read for this change: nothing was overwritten (read it again and decide again)"
            ))
        }
        Read::Absent => {
            return Err(format!(
                "{name} was removed from the key store since it was read for this change: nothing was written (read it again and decide again)"
            ))
        }
        Read::Failed(why) => return Err(unread_again(name, &why)),
    }
    set(name, value)
}

/// Removes what `prev` says was read (or made): a removal shows what it removes.
///
/// # Errors
/// The key store did not take the removal.
pub fn remove(prev: &Found) -> Result<(), String> {
    delete(&prev.name)
}

/// Makes `name` hold `value` whatever it held, after a strict read ([`seen`]): made when there was
/// none ([`create`]), written over when there was one ([`replace`]), and a key store that could not
/// be read stops the step ([`not_read`]) with nothing written. For a value a person or a run
/// chose, not one a step makes only when there is none ([`kept_or_made`]) or one it computes from
/// what it read ([`Seen::split`] and [`Witness::write`]): this is NOT compare-and-set, it reads
/// and writes in one call, and what changed between the caller's own earlier read and this call
/// is overwritten. `what` names the secret in both refusals (it could not be read; the key store
/// did not take it). The proof that `name` is there now comes back (a cleanup of it names it).
///
/// # Errors
/// The key store could not be read or did not take the value.
pub fn put(name: &str, what: &str, value: &str) -> anyhow::Result<Found> {
    let made = match seen(name, what)? {
        Seen::Absent(none) => create(none, name, value),
        Seen::Found(_, there) => replace(&there, name, value).map(|()| Found::of(name, value)),
    };
    made.map_err(|e| anyhow::anyhow!("the keychain did not take {what}: {e}"))
}

/// The secret `name` ([`get`] by the name that says what it does): its environment variable (not
/// live's, [`stand_in`]), else the key store. None when the key store holds none AND when it could
/// not be read (said). A caller that decides on the answer (makes a secret, skips work, refuses)
/// reads [`seen`] or [`read`]; the callers that only show or pass on what is there keep this, each
/// saying why at its site (`// gate:keychain::get_lenient( allow: <why> [<id>]`: the gate of
/// `keychain_writers_tests.rs` requires it). [`get`] is this, under its old name.
pub fn get_lenient(name: &str) -> Option<String> {
    if let Some(v) = stand_in(name) {
        return Some(v);
    }
    keyring().get(name)
}

/// The public half of the signing key `name` (from its environment variable, not live's, else the
/// key store), never asking anyone: what checks a signature.
pub fn public(name: &str) -> Option<String> {
    if let Some(v) = stand_in(name) {
        return public_half(name, &v);
    }
    keyring().public(name)
}

/// [`public`] that tells a keychain that could not be read (its error) from a key that is not
/// there (none).
pub fn public_checked(name: &str) -> Result<Option<String>, String> {
    if let Some(v) = stand_in(name) {
        return public_half(name, &v)
            .map(Some)
            .ok_or_else(|| not_a_key(name));
    }
    keyring().public_checked(name)
}

/// `name` from the keychain itself (no environment override): none when it is not there. A
/// keychain that could not be read is said, with its reason, and reads as none: the caller then
/// asks for the secret as it would for a missing one, and the person sees why it is missing.
fn backend_get(name: &str) -> Option<String> {
    match backend_read(name) {
        Ok(v) => v,
        Err(e) => {
            errln!("warning: {name} was not read from the keychain: {e}");
            None
        }
    }
}

/// `name` from the keychain itself: none when it is not there, the keychain's own error when it
/// could not be read (locked and its password refused, a cancelled prompt, no Secret Service, a
/// wrong passphrase for the encrypted file).
pub fn backend_read(name: &str) -> Result<Option<String>, String> {
    let read = match backend() {
        Backend::MacOs => macos::read(name),
        Backend::SecretTool => secret_tool_read(name),
        Backend::Windows => windows::read(name),
        Backend::File => file::read(name),
    }?;
    Ok(read
        .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
        .filter(|s| !s.is_empty()))
}

/// Stores `value` as `name`. The value never goes on a command line (`ps` shows those to every
/// user of the computer): the macOS Keychain and the Windows Credential Manager take it in-process,
/// and `secret-tool` reads it from stdin.
pub fn set(name: &str, value: &str) -> Result<(), String> {
    keyring().set(name, value)
}

/// Forgets the signing keys that this program holds in memory ([`Keyring::lock`]): the next use of one reads
/// the key store again. For whoever has removed a key store with its folder, since the keys of it would stay
/// here for up to [`UNLOCK_FOR`].
pub fn lock() {
    keyring().lock();
}

/// [`set`] in the keychain itself.
fn backend_set(name: &str, value: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => macos::write(name, value),
        Backend::SecretTool => {
            let mut c = crate::ctx::command("secret-tool");
            c.args([
                "store",
                "--label",
                &format!("azlin ctl: {name}"),
                "service",
                SERVICE,
                "key",
                name,
            ]);
            let o = run_tool("secret-tool", &mut c, Some(value), SECRET_TOOL_INSTALL)?;
            tool_result("the Secret Service", "take", name, &o)
        }
        Backend::Windows => windows::write(name, value),
        Backend::File => file::set(name, value),
    }
}

/// Removes `name`; nothing happens when it is not there.
pub fn delete(name: &str) -> Result<(), String> {
    keyring().delete(name)
}

/// [`delete`] in the keychain itself.
fn backend_delete(name: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => macos::delete(name),
        Backend::SecretTool => {
            let mut c = crate::ctx::command("secret-tool");
            c.args(["clear", "service", SERVICE, "key", name]);
            let o = run_tool("secret-tool", &mut c, None, SECRET_TOOL_INSTALL)?;
            // `clear` with nothing to clear ends silently with 1: only its words are a failure
            match tool_result("the Secret Service", "remove", name, &o) {
                Err(_) if o.stderr.iter().all(u8::is_ascii_whitespace) => Ok(()),
                r => r,
            }
        }
        Backend::Windows => windows::delete(name),
        Backend::File => file::delete(name),
    }
}

/// errSecItemNotFound: the macOS Keychain has no such item. (Built on macOS, and for the tests on
/// every OS.)
#[cfg(any(target_os = "macos", test))]
pub const MACOS_NOT_FOUND: i32 = -25300;

/// What a read of the macOS Keychain answered: the item's bytes, or its status code with the
/// system's words for it. errSecItemNotFound is "not there"; every other status is an error.
#[cfg(any(target_os = "macos", test))]
pub fn macos_answer(
    name: &str,
    found: Result<Vec<u8>, (i32, String)>,
) -> Result<Option<String>, String> {
    match found {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{name} in the macOS Keychain is not text")),
        Err((MACOS_NOT_FOUND, _)) => Ok(None),
        Err((code, why)) => Err(format!(
            "the macOS Keychain did not read {name}: {why} (status {code})"
        )),
    }
}

/// The macOS Keychain through the Security framework, in-process. An item is a generic password
/// whose account is [`SERVICE`] and whose service is the secret's name, as the `security` tool
/// wrote them before, so those items stay where azctl finds them.
#[cfg(target_os = "macos")]
mod macos {
    use security_framework::passwords;

    pub(super) fn read(name: &str) -> Result<Option<String>, String> {
        let found = passwords::get_generic_password(name, super::SERVICE)
            .map_err(|e| (e.code(), e.to_string()));
        super::macos_answer(name, found)
    }

    /// Adds the item, or replaces the value of the one there.
    pub(super) fn write(name: &str, value: &str) -> Result<(), String> {
        passwords::set_generic_password(name, super::SERVICE, value.as_bytes()).map_err(|e| {
            format!(
                "the macOS Keychain did not take {name}: {e} (status {})",
                e.code()
            )
        })
    }

    pub(super) fn delete(name: &str) -> Result<(), String> {
        match passwords::delete_generic_password(name, super::SERVICE) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == super::MACOS_NOT_FOUND => Ok(()),
            Err(e) => Err(format!(
                "the macOS Keychain did not remove {name}: {e} (status {})",
                e.code()
            )),
        }
    }
}

/// `AZLIN_KEYCHAIN=macos` elsewhere: there is no macOS Keychain to use.
#[cfg(not(target_os = "macos"))]
mod macos {
    const ONLY: &str = "the macOS Keychain exists only on macOS (AZLIN_KEYCHAIN=macos)";

    pub(super) fn read(_name: &str) -> Result<Option<String>, String> {
        Err(ONLY.into())
    }

    pub(super) fn write(_name: &str, _value: &str) -> Result<(), String> {
        Err(ONLY.into())
    }

    pub(super) fn delete(_name: &str) -> Result<(), String> {
        Err(ONLY.into())
    }
}

/// How a computer without `secret-tool` gets it, or does without.
const SECRET_TOOL_INSTALL: &str = "install it (libsecret-tools on Debian and Ubuntu, libsecret on Fedora), or keep the secrets in the encrypted file (AZLIN_KEYCHAIN=file with AZLIN_KEYCHAIN_PASSPHRASE)";

/// What `secret-tool lookup` answered: it prints the secret and ends with 0, ends with 1 and says
/// nothing when nothing matches, and says why on its stderr when it could not ask the Secret
/// Service (no D-Bus session, a locked collection it was not let into).
pub(crate) fn secret_tool_answer(
    name: &str,
    ok: bool,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<Option<String>, String> {
    if ok {
        return Ok(Some(String::from_utf8_lossy(stdout).into_owned()));
    }
    let why = String::from_utf8_lossy(stderr);
    let why = why.trim();
    if why.is_empty() {
        Ok(None)
    } else {
        Err(format!("the Secret Service did not read {name}: {why}"))
    }
}

fn secret_tool_read(name: &str) -> Result<Option<String>, String> {
    let mut c = crate::ctx::command("secret-tool");
    c.args(["lookup", "service", SERVICE, "key", name]);
    let o = run_tool("secret-tool", &mut c, None, SECRET_TOOL_INSTALL)?;
    secret_tool_answer(name, o.status.success(), &o.stdout, &o.stderr)
}

/// ERROR_NOT_FOUND: the Credential Manager has no such entry. (Built on Windows, and for the tests on
/// every OS.)
#[cfg(any(windows, test))]
pub(crate) const WINDOWS_NOT_FOUND: u32 = 1168;

/// ERROR_NO_SUCH_LOGON_SESSION: this sign-in has no Credential Manager. Seen on Windows Server 2025 in a
/// sign-in over ssh with a key, for each of its functions.
#[cfg(any(windows, test))]
pub(crate) const WINDOWS_NO_SESSION: u32 = 1312;

/// The most bytes one entry of the Credential Manager holds (`CRED_MAX_CREDENTIAL_BLOB_SIZE`).
#[cfg(any(windows, test))]
pub(crate) const WINDOWS_LONGEST: usize = 2560;

/// The name of an entry in the Credential Manager, as its functions take it: UTF-16 with a NUL at the
/// end. The name is data for them, whatever characters it has. A NUL inside would end it early and
/// name another entry.
#[cfg(any(windows, test))]
pub(crate) fn windows_target(name: &str) -> Result<Vec<u16>, String> {
    if name.contains('\0') {
        return Err(format!("{name:?} has a NUL and is no name of a secret"));
    }
    Ok(format!("{SERVICE}:{name}\0").encode_utf16().collect())
}

/// Whether an entry holds `value`.
#[cfg(any(windows, test))]
pub(crate) fn windows_value<'a>(name: &str, value: &'a str) -> Result<&'a [u8], String> {
    if value.len() > WINDOWS_LONGEST {
        return Err(format!(
            "{name} has {} bytes, and an entry of the Windows Credential Manager holds {WINDOWS_LONGEST}: keep the secrets in the encrypted file (AZLIN_KEYCHAIN=file with AZLIN_KEYCHAIN_PASSPHRASE)",
            value.len()
        ));
    }
    Ok(value.as_bytes())
}

/// The sentence for a call that the Credential Manager refused: it did not `what` the secret `name`. The
/// system's words end with the number of the error.
#[cfg(any(windows, test))]
pub(crate) fn windows_refused(what: &str, name: &str, (code, why): (u32, String)) -> String {
    let refused = format!("the Windows Credential Manager did not {what} {name}: {why}");
    if code == WINDOWS_NO_SESSION {
        format!("{refused}. This sign-in has no Credential Manager, like one over ssh with a key: run azctl where you are signed in at the screen, or keep the secrets in the encrypted file (AZLIN_KEYCHAIN=file with AZLIN_KEYCHAIN_PASSPHRASE)")
    } else {
        refused
    }
}

/// What a read of the Credential Manager answered: the entry's bytes, or the error code with the
/// system's words for it. ERROR_NOT_FOUND is "not there"; every other code is an error.
#[cfg(any(windows, test))]
pub(crate) fn windows_answer(
    name: &str,
    found: Result<Vec<u8>, (u32, String)>,
) -> Result<Option<String>, String> {
    match found {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| format!("{name} in the Windows Credential Manager is not text")),
        Err((WINDOWS_NOT_FOUND, _)) => Ok(None),
        Err(refused) => Err(windows_refused("read", name, refused)),
    }
}

/// The Windows Credential Manager through its own functions, in-process: a generic credential named
/// `io.azlin.ctl:<name>` that stays on this computer.
#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    /// The error of the call just made: its code and the system's words.
    fn failed() -> (u32, String) {
        let e = std::io::Error::last_os_error();
        // Windows gives the code as a u32, and the standard library keeps the same bits in an i32
        (e.raw_os_error().unwrap_or(0) as u32, e.to_string())
    }

    #[allow(unsafe_code)]
    pub(super) fn read(name: &str) -> Result<Option<String>, String> {
        let target = super::windows_target(name)?;
        let mut found: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `target` ends with a NUL and outlives the call, which writes one pointer into `found`
        let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) };
        if ok == 0 {
            return super::windows_answer(name, Err(failed()));
        }
        // SAFETY: after a success `found` points at one credential, whose blob has CredentialBlobSize
        // bytes or is null; it is ours until CredFree, and it is not used after that
        let bytes = unsafe {
            let entry = &*found;
            let bytes = if entry.CredentialBlob.is_null() {
                Vec::new()
            } else {
                let len = entry.CredentialBlobSize as usize;
                std::slice::from_raw_parts(entry.CredentialBlob, len).to_vec()
            };
            CredFree(found.cast_const().cast());
            bytes
        };
        super::windows_answer(name, Ok(bytes))
    }

    /// Adds the entry, or replaces the value of the one there.
    #[allow(unsafe_code)]
    pub(super) fn write(name: &str, value: &str) -> Result<(), String> {
        let mut target = super::windows_target(name)?;
        // the functions take pointers they could write through, so they get copies
        let mut blob = zeroize::Zeroizing::new(super::windows_value(name, value)?.to_vec());
        let mut user: Vec<u16> = super::SERVICE.encode_utf16().chain([0]).collect();
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            // no more than WINDOWS_LONGEST
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: user.as_mut_ptr(),
            ..CREDENTIALW::default()
        };
        // SAFETY: every pointer in `entry` is null or points at a buffer above that outlives the call;
        // the two names end with a NUL and the blob has the length it says
        let ok = unsafe { CredWriteW(&entry, 0) };
        if ok == 0 {
            return Err(super::windows_refused("store", name, failed()));
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    pub(super) fn delete(name: &str) -> Result<(), String> {
        let target = super::windows_target(name)?;
        // SAFETY: `target` ends with a NUL and outlives the call
        let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
        if ok != 0 {
            return Ok(());
        }
        match failed() {
            (super::WINDOWS_NOT_FOUND, _) => Ok(()),
            refused => Err(super::windows_refused("remove", name, refused)),
        }
    }
}

/// `AZLIN_KEYCHAIN=windows` elsewhere: there is no Credential Manager to use.
#[cfg(not(windows))]
mod windows {
    const ONLY: &str =
        "the Windows Credential Manager exists only on Windows (AZLIN_KEYCHAIN=windows)";

    pub(super) fn read(_name: &str) -> Result<Option<String>, String> {
        Err(ONLY.into())
    }

    pub(super) fn write(_name: &str, _value: &str) -> Result<(), String> {
        Err(ONLY.into())
    }

    pub(super) fn delete(_name: &str) -> Result<(), String> {
        Err(ONLY.into())
    }
}

/// Runs `cmd`, a keychain's own tool `program`, with `stdin` written to it: its output. One that
/// is not installed is named with how to get it (`install`).
fn run_tool(
    program: &str,
    cmd: &mut Command,
    stdin: Option<&str>,
    install: &str,
) -> Result<Output, String> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("{program} is not installed on this computer: {install}")
        } else {
            format!("{program} did not start: {e}")
        }
    })?;
    if let Some(input) = stdin {
        if let Some(mut si) = child.stdin.take() {
            si.write_all(input.as_bytes())
                .map_err(|e| format!("{program} did not take the value: {e}"))?;
        }
    }
    child
        .wait_with_output()
        .map_err(|e| format!("{program}: {e}"))
}

/// A keychain tool's run (`what` it was to do to `name`) as a result: its stderr when it failed.
fn tool_result(keychain: &str, what: &str, name: &str, o: &Output) -> Result<(), String> {
    if o.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&o.stderr);
    let why = why.trim();
    Err(if why.is_empty() {
        format!("{keychain} did not {what} {name} ({})", o.status)
    } else {
        format!("{keychain} did not {what} {name}: {why}")
    })
}

pub fn file_path() -> PathBuf {
    super::config::config_dir().join("keychain.enc")
}

mod file {
    use std::collections::BTreeMap;

    use crypto_secretbox::aead::{Aead, KeyInit};
    use crypto_secretbox::XSalsa20Poly1305;

    /// The debug builds' passphrase when none is set: their file is a test store (a debug build
    /// never asks the OS keychain), and asking for a passphrase is the prompt it avoids.
    const DEBUG_PASSPHRASE: &str = "azctl-debug-build";

    fn passphrase() -> Result<String, String> {
        match crate::ctx::var("AZLIN_KEYCHAIN_PASSPHRASE") {
            Ok(p) => Ok(p),
            Err(_) if cfg!(debug_assertions) => Ok(DEBUG_PASSPHRASE.to_string()),
            Err(_) => Err("no OS keychain available: set AZLIN_KEYCHAIN_PASSPHRASE to use the encrypted file instead".to_string()),
        }
    }

    /// The file's key: the derivation the release keys' sealed files use too (ctl/relkey.rs).
    fn key(pass: &str, salt: &[u8]) -> Result<[u8; 32], String> {
        super::super::relkey::derive_key(pass, salt, super::super::relkey::COST).map(|k| *k)
    }

    fn load() -> Result<(Vec<u8>, BTreeMap<String, String>), String> {
        let p = super::file_path();
        // a new keychain only where the file system says there is none: this file is the only copy of
        // every secret, and a stat that fails read as "none" made the next `set` write a file of one
        // secret over it (ARCH30-3)
        let Some(raw) = crate::ctl::look::read_if_there(&p).map_err(|e| format!("{e:#}"))? else {
            return Ok((azlin_proto::random_vec(16), BTreeMap::new()));
        };
        if raw.len() < 16 + 24 {
            return Err("keychain file is corrupt".into());
        }
        let (salt, rest) = raw.split_at(16);
        let (nonce, ct) = rest.split_at(24);
        let cipher = XSalsa20Poly1305::new((&key(&passphrase()?, salt)?).into());
        let pt = cipher
            .decrypt(nonce.into(), ct)
            .map_err(|_| "wrong passphrase for the keychain file".to_string())?;
        Ok((
            salt.to_vec(),
            serde_json::from_slice(&pt).map_err(|e| e.to_string())?,
        ))
    }

    fn save(salt: &[u8], map: &BTreeMap<String, String>) -> Result<(), String> {
        let cipher = XSalsa20Poly1305::new((&key(&passphrase()?, salt)?).into());
        let nonce = azlin_proto::random_vec(24);
        let ct = cipher
            .encrypt(
                nonce.as_slice().into(),
                serde_json::to_vec(map)
                    .map_err(|e| e.to_string())?
                    .as_slice(),
            )
            .map_err(|e| e.to_string())?;
        let mut out = salt.to_vec();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        // the only copy of every secret: 0600 from its first byte, replaced whole (M4)
        super::super::config::write_private(&super::file_path(), &out).map_err(|e| format!("{e:#}"))
    }

    /// `name` from the file: none when the file does not hold it; an error when the file does
    /// not open (no passphrase, a wrong one, a broken file).
    pub fn read(name: &str) -> Result<Option<String>, String> {
        load().map(|(_, m)| m.get(name).cloned())
    }

    pub fn set(name: &str, value: &str) -> Result<(), String> {
        let (salt, mut m) = load()?;
        m.insert(name.to_string(), value.to_string());
        save(&salt, &m)
    }

    pub fn delete(name: &str) -> Result<(), String> {
        let (salt, mut m) = load()?;
        if m.remove(name).is_some() {
            save(&salt, &m)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "keychain_tests.rs"]
pub(crate) mod tests;

/// X-DELTA-STRUCT-KIT-8: a witness looks again before it writes ([`replace`], [`create`]), and the
/// second azctl the tests of the sites race against.
#[cfg(test)]
#[path = "keychain_seal_tests.rs"]
pub(crate) mod seal_tests;
