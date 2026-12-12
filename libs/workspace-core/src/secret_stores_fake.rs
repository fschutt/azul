//! The stand-ins of [`crate::secret_stores`]: the stores in memory for the tests and the sample
//! run, and the two "no" implementations of a build without the library.
//!
//! [`FakeStores`] answers with the kinds of refusal the library has, in the same cases: the active
//! store and the built-in store are not deleted, an account token (a JWT with an `org_id` claim)
//! is refused before anything is kept, a token that passed says whether it may only read, a name
//! that is not a variable name or that differs from another only in case is refused, an edit
//! against an old version is a conflict that writes nothing, a rotate makes a missing secret. The
//! data of a remote store lives at its address, so forgetting a store does not delete what is
//! kept there: connecting the address again shows the secrets again.
//!
//! Nothing is written anywhere and no network is used. A token the fake accepts is made with
//! [`database_token`] and [`account_token`]; they look like what Turso gives, and carry no secret.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use azul_crypto::rng::{OsRng, Rng};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use zeroize::Zeroizing;

use crate::{
    runners::looks_like_value,
    secret_stores::{
        Access, Caps, CheckError, Scope, ScopeKind, SecretInfo, SecretKey, SecretStores, StoreEntry, StoreError, StoreKind, UserCheck,
    },
    words::Words,
};

/// The name of the store that is always there.
pub const BUILT_IN_STORE: &str = "local";

/// The file of the local store.
pub const BUILT_IN_ADDRESS: &str = "~/.azlin/ci/secrets.db";

/// The longest token the library takes, in characters. A longer one is not accepted.
const TOKEN_CHARS: usize = 8192;

/// The longest address of a server the library takes, in characters. A longer one is no address.
const ADDRESS_CHARS: usize = 2048;

/// The characters of a value that a rotation makes: letters and digits, as the library makes them.
const ROTATED_CHARS: usize = 40;

/// A database token, as Turso makes it: three parts, the claims say what it may do (`a`).
#[must_use]
pub fn database_token(access: Access) -> Zeroizing<String> {
    token_of(&format!(r#"{{"a":"{}","id":"db-example"}}"#, if access == Access::ReadOnly { "ro" } else { "rw" }), "sig")
}

/// An account (platform) token: its claims have an `org_id`. A database does not take it.
#[must_use]
pub fn account_token() -> Zeroizing<String> {
    token_of(r#"{"org_id":"org-example","sub":"user-example"}"#, "sig")
}

/// A token the store would not accept: three parts, a signature that does not match.
#[must_use]
pub fn rejected_token() -> Zeroizing<String> {
    token_of(r#"{"a":"rw","id":"db-example"}"#, "bad")
}

fn token_of(claims: &str, signature: &str) -> Zeroizing<String> {
    let head = URL_SAFE_NO_PAD.encode(r#"{"alg":"EdDSA","typ":"JWT"}"#);
    Zeroizing::new(format!("{head}.{}.{signature}", URL_SAFE_NO_PAD.encode(claims)))
}

/// Whether the claims of a token are an account token's.
fn is_account_token(token: &str) -> bool {
    claims_of(token).is_some_and(|claims| claims.get("org_id").is_some())
}

fn claims_of(token: &str) -> Option<serde_json::Value> {
    let mut parts = token.split('.');
    let (_head, payload, _signature) = (parts.next()?, parts.next()?, parts.next()?);
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

/// What a token that passed may do; `None` when the store would not accept it.
fn access_of(token: &str) -> Option<Access> {
    if token.rsplit('.').next() == Some("bad") {
        return None;
    }
    match claims_of(token)?.get("a")?.as_str()? {
        "ro" => Some(Access::ReadOnly),
        "rw" => Some(Access::ReadWrite),
        _ => None,
    }
}

/// A name that works as a variable of a job: `[A-Za-z_][A-Za-z0-9_]*`, and no text that looks like
/// a value.
fn valid_name(name: &str, caps: &Caps) -> bool {
    let mut chars = name.chars();
    let first = chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
    first && name.chars().count() <= caps.name_chars && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !looks_like_value(name)
}

/// The address of a server as the library keeps it: `libsql://` is `https://`, plain `http://` only
/// to this computer, and nothing secret (no user, no password, no query) in it.
fn clean_address(kind: StoreKind, address: &str) -> Result<String, StoreError> {
    let address = address.trim().trim_end_matches('/');
    let address = match address.strip_prefix("libsql://") {
        Some(rest) if kind == StoreKind::Libsql => format!("https://{rest}"),
        _ => address.to_string(),
    };
    let (scheme, rest) = address.split_once("://").ok_or(StoreError::BadAddress)?;
    let host = rest.split('/').next().unwrap_or("");
    let strange = |c: char| c.is_whitespace() || c.is_control() || "@?#\"'\\".contains(c);
    if host.is_empty() || address.chars().count() > ADDRESS_CHARS || rest.contains(strange) {
        return Err(StoreError::BadAddress);
    }
    let this_computer = ["localhost", "127.0.0.1", "[::1]"].iter().any(|local| host == *local || host.strip_prefix(local).is_some_and(|p| p.starts_with(':')));
    match scheme {
        "https" => Ok(address),
        "http" if this_computer => Ok(address),
        _ => Err(StoreError::BadAddress),
    }
}

/// The address of a service as the fake keeps it, whether it is written as a person types it
/// (`libsql://...`) or as the library uses it (`https://...`). One that is no address stays as it is.
fn service_address(address: &str) -> String {
    clean_address(StoreKind::Libsql, address).unwrap_or_else(|_| address.to_string())
}

/// One word of letters, digits, dots, underscores and hyphens, of at most `max` characters: a
/// store's name. It does not start with a hyphen and is not `.` or `..`.
fn is_word(text: &str, max: usize) -> bool {
    word_chars(text) && text.chars().count() <= max && !text.starts_with('-') && text != "." && text != ".."
}

fn word_chars(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Whether `target` is a repository (`name` or `owner/name`), an environment or a runner (one
/// word of letters, digits, `.`, `_` and `-`) of at most `caps.target_chars` characters.
#[must_use]
pub fn valid_target(kind: ScopeKind, target: &str, caps: &Caps) -> bool {
    if target.chars().count() > caps.target_chars {
        return false;
    }
    match kind {
        ScopeKind::Org => target.is_empty(),
        ScopeKind::Repo => match target.split_once('/') {
            Some((owner, name)) => word_chars(owner) && word_chars(name),
            None => word_chars(target),
        },
        ScopeKind::Env | ScopeKind::Runner => word_chars(target),
    }
}

/// One version of a secret.
struct Version {
    number: u64,
    value: Zeroizing<String>,
    at: u64,
}

/// One secret: its name as it was first written, and its versions.
struct Entry {
    name: String,
    versions: Vec<Version>,
}

/// What a store holds at its address.
#[derive(Default)]
struct Remote {
    /// Per scope and lower-cased name.
    secrets: BTreeMap<(Scope, String), Entry>,
}

struct State {
    stores: Vec<StoreEntry>,
    active: String,
    /// The items of the keyring: id and text.
    keyring: BTreeMap<String, String>,
    keyring_up: bool,
    remote: BTreeMap<String, Remote>,
    access: BTreeMap<String, Access>,
    unreachable: BTreeSet<String>,
    revoked: BTreeSet<String>,
    /// Stores whose key is not in the keyring of this computer.
    lost: BTreeSet<String>,
    clock: u64,
    /// A failure to give once, by the name of the call.
    fail: Vec<(&'static str, StoreError)>,
    calls: Vec<String>,
    caps: Caps,
}

/// The stores in memory.
pub struct FakeStores {
    state: Mutex<State>,
}

impl Default for FakeStores {
    fn default() -> FakeStores {
        FakeStores::new()
    }
}

impl FakeStores {
    /// The built-in store, active and empty, and a keyring that works.
    #[must_use]
    pub fn new() -> FakeStores {
        let built_in = StoreEntry { name: BUILT_IN_STORE.to_string(), kind: StoreKind::Azlin, address: BUILT_IN_ADDRESS.to_string(), keyring_id: "azlin-local".to_string() };
        let mut access = BTreeMap::new();
        access.insert(BUILT_IN_STORE.to_string(), Access::ReadWrite);
        FakeStores {
            state: Mutex::new(State {
                stores: vec![built_in],
                active: BUILT_IN_STORE.to_string(),
                keyring: BTreeMap::new(),
                keyring_up: true,
                remote: BTreeMap::new(),
                access,
                unreachable: BTreeSet::new(),
                revoked: BTreeSet::new(),
                lost: BTreeSet::new(),
                clock: 1_800_000_000,
                fail: Vec::new(),
                calls: Vec::new(),
                caps: Caps::default(),
            }),
        }
    }

    /// The stores of the sample run and of the pictures: the built-in one with three secrets, and
    /// "team-turso" (read and write) with two. The active store is the built-in one. The calls
    /// that made it are not in [`FakeStores::calls`].
    #[must_use]
    pub fn sample() -> FakeStores {
        let fake = FakeStores::new();
        let team = "libsql://team-ci-example.turso.io";
        let _connected = fake.connect("team-turso", StoreKind::Libsql, team, Some(database_token(Access::ReadWrite)));
        for (store, scope, name) in [
            ("local", Scope::org(), "NPM_TOKEN"),
            ("local", Scope::org(), "PAGES_DEPLOY_KEY"),
            ("local", Scope::of(ScopeKind::Env, "production"), "SIGNING_KEY"),
            ("team-turso", Scope::org(), "REGISTRY_TOKEN"),
            ("team-turso", Scope::of(ScopeKind::Repo, "azlin/site"), "CHAT_WEBHOOK"),
        ] {
            let key = SecretKey { store: store.to_string(), scope, name: name.to_string() };
            let _saved = fake.put(&key, &format!("sample-value-of-{name}"));
        }
        fake.lock().calls.clear();
        fake
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the keyring away (or gives it back): what a computer without one answers.
    pub fn set_keyring(&self, up: bool) {
        self.lock().keyring_up = up;
    }

    /// Makes the service at `address` unreachable (or reachable again). The address is written the
    /// way a person types it (`libsql://...`): the fake keeps the one the library would use.
    pub fn set_reachable(&self, address: &str, reachable: bool) {
        let address = service_address(address);
        let mut state = self.lock();
        if reachable {
            state.unreachable.remove(&address);
        } else {
            state.unreachable.insert(address);
        }
    }

    /// The store does not accept its token any more (it ran out, or somebody revoked it).
    pub fn revoke_token(&self, store: &str) {
        self.lock().revoked.insert(store.to_string());
    }

    /// The key of the store is not in the keyring of this computer (the store holds what another
    /// computer wrote, or the item was removed): every call that needs the key says so.
    pub fn lose_key(&self, store: &str) {
        self.lock().lost.insert(store.to_string());
    }

    /// The caps the fake holds.
    pub fn set_caps(&self, caps: Caps) {
        self.lock().caps = caps;
    }

    /// The next call named `call` ("put", "delete_secret", ...) fails once with `error`.
    pub fn fail_once(&self, call: &'static str, error: StoreError) {
        self.lock().fail.push((call, error));
    }

    /// Somebody else writes a new version of a secret: what makes an edit a conflict. The new
    /// version, or `None` when the store is not there or the write was refused.
    pub fn write_elsewhere(&self, key: &SecretKey, value: &str) -> Option<u64> {
        let mut state = self.lock();
        let at = tick(&mut state);
        let address = state.stores.iter().find(|s| s.name == key.store).map(|s| s.address.clone())?;
        write_version(&mut state, &address, key, value, at).ok()
    }

    /// The ids of the items the keyring holds (never the texts).
    #[must_use]
    pub fn keyring_ids(&self) -> Vec<String> {
        self.lock().keyring.keys().cloned().collect()
    }

    /// The calls that were made, one text each: the name of the call and what it was about, never a
    /// value or a token.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    /// How many calls named `call` were made.
    #[must_use]
    pub fn count(&self, call: &str) -> usize {
        self.lock().calls.iter().filter(|c| c.split(' ').next() == Some(call)).count()
    }

    /// The value of a secret, for a test that checks what was saved. Not part of the trait.
    #[must_use]
    pub fn value_of(&self, key: &SecretKey) -> Option<String> {
        let state = self.lock();
        let address = &state.stores.iter().find(|s| s.name == key.store)?.address;
        let entry = state.remote.get(address)?.secrets.get(&(key.scope.clone(), key.name.to_lowercase()))?;
        entry.versions.last().map(|v| v.value.to_string())
    }

    /// How many secrets (names in a scope) the data at `address` holds, whether a store points at
    /// it or not.
    #[must_use]
    pub fn kept_at(&self, address: &str) -> usize {
        self.lock().remote.get(&service_address(address)).map_or(0, |r| r.secrets.len())
    }
}

/// Takes the failure that was asked for `call`, if there is one.
fn failure(state: &mut State, call: &'static str) -> Result<(), StoreError> {
    match state.fail.iter().position(|(name, _)| *name == call) {
        Some(at) => Err(state.fail.remove(at).1),
        None => Ok(()),
    }
}

/// The store `name`, and that its service answers.
fn open<'a>(state: &'a State, name: &str) -> Result<&'a StoreEntry, StoreError> {
    let entry = state.stores.iter().find(|s| s.name == name).ok_or(StoreError::NotFound)?;
    if !state.keyring_up {
        return Err(StoreError::NoKeyring);
    }
    if state.lost.contains(name) {
        return Err(StoreError::MissingKey(entry.keyring_id.clone()));
    }
    if entry.kind != StoreKind::Azlin {
        if state.revoked.contains(name) {
            return Err(StoreError::TokenRejected);
        }
        if state.unreachable.contains(&entry.address) {
            return Err(StoreError::Unreachable);
        }
    }
    Ok(entry)
}

/// The store `name` for a write.
fn open_for_write<'a>(state: &'a State, name: &str) -> Result<&'a StoreEntry, StoreError> {
    let entry = open(state, name)?;
    if state.access.get(name) == Some(&Access::ReadOnly) {
        return Err(StoreError::ReadOnly);
    }
    Ok(entry)
}

fn log(state: &mut State, call: &str, key: &SecretKey) {
    state.calls.push(format!("{call} {} {} {}", key.store, key.scope.id(), key.name));
}

/// Checks the scope and the name of a write.
fn check_key(state: &State, key: &SecretKey) -> Result<(), StoreError> {
    if !valid_target(key.scope.kind, &key.scope.target, &state.caps) {
        return Err(StoreError::BadName);
    }
    if !valid_name(&key.name, &state.caps) {
        return Err(StoreError::BadName);
    }
    Ok(())
}

/// A value is not empty, has no zero byte and is at most `caps.value_bytes` long.
fn check_value(caps: &Caps, value: &str) -> Result<(), StoreError> {
    if value.len() > caps.value_bytes {
        return Err(StoreError::TooLarge { max: caps.value_bytes });
    }
    if value.is_empty() || value.contains('\0') {
        return Err(StoreError::Other("a value is not empty and has no zero byte".to_string()));
    }
    Ok(())
}

/// The secret `key` at `address`, by its exact name.
fn entry_of<'a>(state: &'a State, address: &str, key: &SecretKey) -> Option<&'a Entry> {
    state.remote.get(address)?.secrets.get(&(key.scope.clone(), key.name.to_lowercase())).filter(|e| e.name == key.name)
}

/// Saves a new version at `address`. A name that differs from an existing one only in case is
/// `Exists`; a full store is `TooMany`.
fn write_version(state: &mut State, address: &str, key: &SecretKey, value: &str, at: u64) -> Result<u64, StoreError> {
    let caps = state.caps;
    check_value(&caps, value)?;
    let remote = state.remote.entry(address.to_string()).or_default();
    let slot = (key.scope.clone(), key.name.to_lowercase());
    let is_new = !remote.secrets.contains_key(&slot);
    if is_new && remote.secrets.len() >= caps.secrets {
        return Err(StoreError::TooMany { max: caps.secrets });
    }
    let entry = remote.secrets.entry(slot).or_insert_with(|| Entry { name: key.name.clone(), versions: Vec::new() });
    if entry.name != key.name {
        return Err(StoreError::Exists);
    }
    let number = entry.versions.last().map_or(1, |v| v.number + 1);
    entry.versions.push(Version { number, value: Zeroizing::new(value.to_string()), at });
    Ok(number)
}

/// A new value of `ROTATED_CHARS` letters and digits from the system's random numbers (a byte that
/// would make some characters likelier than others is skipped).
fn random_value() -> Result<Zeroizing<String>, StoreError> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut value = Zeroizing::new(String::with_capacity(ROTATED_CHARS));
    while value.len() < ROTATED_CHARS {
        let mut bytes = Zeroizing::new([0u8; 64]);
        OsRng.fill(&mut *bytes).map_err(|_| StoreError::Other("no random numbers".to_string()))?;
        for byte in bytes.iter().copied().filter(|b| usize::from(*b) < ALPHABET.len() * 4) {
            if value.len() < ROTATED_CHARS {
                value.push(char::from(ALPHABET[usize::from(byte) % ALPHABET.len()]));
            }
        }
    }
    Ok(value)
}

fn tick(state: &mut State) -> u64 {
    state.clock += 1;
    state.clock
}

impl SecretStores for FakeStores {
    fn caps(&self) -> Caps {
        self.lock().caps
    }

    fn keyring_status(&self) -> Result<(), StoreError> {
        let mut state = self.lock();
        failure(&mut state, "keyring_status")?;
        if state.keyring_up { Ok(()) } else { Err(StoreError::NoKeyring) }
    }

    fn stores(&self) -> Result<Vec<StoreEntry>, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "stores")?;
        Ok(state.stores.clone())
    }

    fn active(&self) -> Result<String, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "active")?;
        Ok(state.active.clone())
    }

    fn switch(&self, name: &str) -> Result<(), StoreError> {
        let mut state = self.lock();
        failure(&mut state, "switch")?;
        state.calls.push(format!("switch {name}"));
        if !state.stores.iter().any(|s| s.name == name) {
            return Err(StoreError::NotFound);
        }
        state.active = name.to_string();
        Ok(())
    }

    fn connect(&self, name: &str, kind: StoreKind, address: &str, token: Option<Zeroizing<String>>) -> Result<Access, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "connect")?;
        state.calls.push(format!("connect {name} {}", kind.id()));
        let caps = state.caps;
        // the order of the library: the name is taken, the entry is checked, the list is full, the
        // token is checked, the keyring is there, the store answers
        if state.stores.iter().any(|s| s.name == name) {
            return Err(StoreError::Exists);
        }
        if !is_word(name, caps.target_chars) {
            return Err(StoreError::BadName);
        }
        let address = match kind {
            StoreKind::Azlin if address.is_empty() => BUILT_IN_ADDRESS.to_string(),
            StoreKind::Azlin if address.starts_with('/') || address.chars().nth(1) == Some(':') => address.to_string(),
            StoreKind::Azlin => return Err(StoreError::BadAddress),
            StoreKind::Libsql | StoreKind::Vault => clean_address(kind, address)?,
        };
        if state.stores.len() >= caps.stores {
            return Err(StoreError::TooMany { max: caps.stores });
        }
        let token = match kind {
            StoreKind::Azlin => None,
            StoreKind::Libsql | StoreKind::Vault => {
                let token = token.ok_or(StoreError::TokenRejected)?;
                if token.is_empty() || token.chars().count() > TOKEN_CHARS || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err(StoreError::TokenRejected);
                }
                if kind == StoreKind::Libsql && is_account_token(&token) {
                    return Err(StoreError::AccountToken);
                }
                Some(token)
            }
        };
        if token.is_some() && !state.keyring_up {
            return Err(StoreError::NoKeyring);
        }
        // the test of the token comes first, and only a token that passed is kept
        let access = match &token {
            Some(token) => {
                if state.unreachable.contains(&address) {
                    return Err(StoreError::Unreachable);
                }
                access_of(token).ok_or(StoreError::TokenRejected)?
            }
            None => Access::ReadWrite,
        };
        let id = format!("azlin-store-{name}");
        if let Some(token) = &token {
            state.keyring.insert(id.clone(), token.to_string());
        }
        state.stores.push(StoreEntry { name: name.to_string(), kind, address, keyring_id: id });
        state.access.insert(name.to_string(), access);
        Ok(access)
    }

    fn check_store(&self, name: &str) -> Result<Access, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "check_store")?;
        state.calls.push(format!("check_store {name}"));
        let entry = state.stores.iter().find(|s| s.name == name).ok_or(StoreError::NotFound)?.clone();
        if entry.kind == StoreKind::Azlin {
            return Ok(Access::ReadWrite);
        }
        if state.unreachable.contains(&entry.address) {
            return Err(StoreError::Unreachable);
        }
        if state.revoked.contains(name) {
            return Err(StoreError::TokenRejected);
        }
        let token = state.keyring.get(&entry.keyring_id).cloned().ok_or(StoreError::NoKeyring)?;
        let access = access_of(&token).ok_or(StoreError::TokenRejected)?;
        state.access.insert(name.to_string(), access);
        Ok(access)
    }

    fn delete_store(&self, name: &str) -> Result<(), StoreError> {
        let mut state = self.lock();
        failure(&mut state, "delete_store")?;
        state.calls.push(format!("delete_store {name}"));
        if !state.stores.iter().any(|s| s.name == name) {
            return Err(StoreError::NotFound);
        }
        if name == BUILT_IN_STORE {
            return Err(StoreError::BuiltInStore);
        }
        if state.active == name {
            return Err(StoreError::ActiveStore);
        }
        if let Some(at) = state.stores.iter().position(|s| s.name == name) {
            let gone = state.stores.remove(at);
            state.keyring.remove(&gone.keyring_id);
        }
        state.access.remove(name);
        state.revoked.remove(name);
        // the data at the address is not touched: it is kept at the service
        Ok(())
    }

    fn list(&self, store: &str) -> Result<Vec<SecretInfo>, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "list")?;
        state.calls.push(format!("list {store}"));
        let address = open(&state, store)?.address.clone();
        let mut found: Vec<SecretInfo> = state
            .remote
            .get(&address)
            .map(|remote| {
                remote
                    .secrets
                    .iter()
                    .filter_map(|((scope, _), entry)| {
                        entry.versions.last().map(|v| SecretInfo { name: entry.name.clone(), scope: scope.clone(), version: v.number, created_at: v.at })
                    })
                    .collect()
            })
            .unwrap_or_default();
        found.sort_by(|a, b| (a.name.to_lowercase(), &a.scope).cmp(&(b.name.to_lowercase(), &b.scope)));
        Ok(found)
    }

    fn put(&self, key: &SecretKey, value: &str) -> Result<u64, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "put")?;
        log(&mut state, "put", key);
        check_key(&state, key)?;
        check_value(&state.caps, value)?;
        let address = open_for_write(&state, &key.store)?.address.clone();
        let at = tick(&mut state);
        write_version(&mut state, &address, key, value, at)
    }

    fn rotate(&self, key: &SecretKey) -> Result<u64, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "rotate")?;
        log(&mut state, "rotate", key);
        check_key(&state, key)?;
        let address = open_for_write(&state, &key.store)?.address.clone();
        let value = random_value()?;
        let at = tick(&mut state);
        write_version(&mut state, &address, key, &value, at)
    }

    fn get(&self, key: &SecretKey) -> Result<(u64, Zeroizing<String>), StoreError> {
        let mut state = self.lock();
        failure(&mut state, "get")?;
        log(&mut state, "get", key);
        check_key(&state, key)?;
        let address = open(&state, &key.store)?.address.clone();
        let entry = entry_of(&state, &address, key).ok_or(StoreError::NotFound)?;
        let newest = entry.versions.last().ok_or(StoreError::NotFound)?;
        Ok((newest.number, newest.value.clone()))
    }

    fn edit(&self, key: &SecretKey, expected: u64, value: &str) -> Result<u64, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "edit")?;
        log(&mut state, "edit", key);
        check_key(&state, key)?;
        check_value(&state.caps, value)?;
        let address = open(&state, &key.store)?.address.clone();
        let current = entry_of(&state, &address, key).and_then(|e| e.versions.last().map(|v| v.number)).ok_or(StoreError::NotFound)?;
        if current != expected {
            return Err(StoreError::Conflict { current });
        }
        open_for_write(&state, &key.store)?;
        let at = tick(&mut state);
        write_version(&mut state, &address, key, value, at)
    }

    fn delete_secret(&self, key: &SecretKey) -> Result<u64, StoreError> {
        let mut state = self.lock();
        failure(&mut state, "delete_secret")?;
        log(&mut state, "delete_secret", key);
        check_key(&state, key)?;
        let address = open_for_write(&state, &key.store)?.address.clone();
        let present = entry_of(&state, &address, key).is_some();
        let removed = if present { state.remote.get_mut(&address).and_then(|r| r.secrets.remove(&(key.scope.clone(), key.name.to_lowercase()))) } else { None };
        let removed = removed.ok_or(StoreError::NotFound)?;
        Ok(u64::try_from(removed.versions.len()).unwrap_or(u64::MAX))
    }
}

/// The question to the person, answered by a switch of the test. It remembers what it was asked.
pub struct FakeCheck {
    answer: Mutex<Result<(), CheckError>>,
    asked: Mutex<Vec<String>>,
}

impl FakeCheck {
    /// A person who says yes.
    #[must_use]
    pub fn allow() -> FakeCheck {
        FakeCheck { answer: Mutex::new(Ok(())), asked: Mutex::new(Vec::new()) }
    }

    /// A person who answers with `error`.
    #[must_use]
    pub fn refuse(error: CheckError) -> FakeCheck {
        FakeCheck { answer: Mutex::new(Err(error)), asked: Mutex::new(Vec::new()) }
    }

    /// Changes the answer of the person.
    pub fn answer(&self, answer: Result<(), CheckError>) {
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner) = answer;
    }

    /// The keys of the words the person was asked with, in order.
    #[must_use]
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl UserCheck for FakeCheck {
    fn confirm(&self, why: &Words) -> Result<(), CheckError> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).push(why.key.clone());
        *self.answer.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The stores of a build that has no secrets library yet: every call says so. The real adapter
/// takes its place and this goes.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoStores;

impl SecretStores for NoStores {
    fn caps(&self) -> Caps {
        Caps::default()
    }

    fn keyring_status(&self) -> Result<(), StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn stores(&self) -> Result<Vec<StoreEntry>, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn active(&self) -> Result<String, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn switch(&self, _name: &str) -> Result<(), StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn connect(&self, _name: &str, _kind: StoreKind, _address: &str, _token: Option<Zeroizing<String>>) -> Result<Access, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn check_store(&self, _name: &str) -> Result<Access, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn delete_store(&self, _name: &str) -> Result<(), StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn list(&self, _store: &str) -> Result<Vec<SecretInfo>, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn put(&self, _key: &SecretKey, _value: &str) -> Result<u64, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn rotate(&self, _key: &SecretKey) -> Result<u64, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn get(&self, _key: &SecretKey) -> Result<(u64, Zeroizing<String>), StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn edit(&self, _key: &SecretKey, _expected: u64, _value: &str) -> Result<u64, StoreError> {
        Err(StoreError::NotBuilt)
    }

    fn delete_secret(&self, _key: &SecretKey) -> Result<u64, StoreError> {
        Err(StoreError::NotBuilt)
    }
}

/// The question of a build that cannot ask: it says no way to ask.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoCheck;

impl UserCheck for NoCheck {
    fn confirm(&self, _why: &Words) -> Result<(), CheckError> {
        Err(CheckError::Unavailable)
    }

    fn can_ask(&self) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "secret_stores_fake_test.rs"]
mod secret_stores_fake_test;
