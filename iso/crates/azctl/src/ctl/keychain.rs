//! Secrets for `ctl` live in the OS keychain (D20-style: never plaintext on disk): the macOS Keychain
//! (`security`), the freedesktop Secret Service (`secret-tool`) on Linux, the Credential Manager on
//! Windows. Environment variables override for CI (`AZLIN_SECRET_<NAME>`). Where no keychain exists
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
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

const SERVICE: &str = "io.azlin.ctl";

/// How long the signing keys stay unlocked after the owner said yes.
pub const UNLOCK_FOR: Duration = Duration::from_secs(5 * 60);

/// Where the secrets live and who confirms an unlock: the OS keychain, or a test's own store.
pub trait KeyStore: Send + Sync {
    /// The secret `name` as stored.
    fn get(&self, name: &str) -> Option<String>;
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

    /// `name` from the store; a signing key only while unlocked, the first one of a burst after
    /// the owner confirmed.
    pub fn get(&self, name: &str) -> Option<String> {
        if !is_signing_key(name) {
            return self.store.get(name);
        }
        let key = self.cache_key(name);
        let mut u = self.unlocked();
        if let Some(v) = u.keys.get(&key) {
            return Some(String::clone(v));
        }
        if u.until.is_none() {
            if let Err(e) = self.store.confirm(&format!("sign with {name}")) {
                say!("the signing keys stay locked: {e}");
                return None;
            }
            u.until = Some(Instant::now() + self.unlock_for);
        }
        let v = self.store.get(name)?;
        u.keys.insert(key, Zeroizing::new(v.clone()));
        drop(u);
        self.keep_public(name, &v);
        Some(v)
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
        "token-master" | "token-master-next" | "jwt-seed" | "map-key"
    )
}

/// Where the public half of the signing key `name` is kept.
fn public_name(name: &str) -> String {
    format!("{name}.pub")
}

/// The public half of the signing key `name` holding `value`: `g<N>:<public key>` anchors
/// (newest first for the token master's generations), or the JWT seed's public key.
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
        "map-key" => azlin_proto::placement::sign::MapKey::from_entry(value)
            .ok()
            .map(|k| k.anchor()),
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

pub fn backend() -> Backend {
    if let Ok(b) = crate::ctx::var("AZLIN_KEYCHAIN") {
        return match b.as_str() {
            "macos" => Backend::MacOs,
            "secret-tool" => Backend::SecretTool,
            "windows" => Backend::Windows,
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

/// The secret `name`: its environment variable, else the key store (a signing key unlocked
/// for an operation that signs).
pub fn get(name: &str) -> Option<String> {
    if let Ok(v) = crate::ctx::var(env_name(name)) {
        return Some(v);
    }
    keyring().get(name)
}

/// The public half of the signing key `name` (from its environment variable, else the key
/// store), never asking anyone: what checks a signature.
pub fn public(name: &str) -> Option<String> {
    if let Ok(v) = crate::ctx::var(env_name(name)) {
        return public_half(name, &v);
    }
    keyring().public(name)
}

/// `name` from the keychain itself (no environment override).
fn backend_get(name: &str) -> Option<String> {
    match backend() {
        Backend::MacOs => run(crate::ctx::command("security").args(["find-generic-password", "-a", SERVICE, "-s", name, "-w"]), None),
        Backend::SecretTool => run(crate::ctx::command("secret-tool").args(["lookup", "service", SERVICE, "key", name]), None),
        Backend::Windows => run(
            crate::ctx::command("powershell").args(["-NoProfile", "-Command", &format!(
                "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$v=New-Object Windows.Security.Credentials.PasswordVault;$c=$v.Retrieve('{SERVICE}','{name}');$c.RetrievePassword();$c.Password"
            )]),
            None,
        ),
        Backend::File => file::get(name),
    }
    .map(|s| s.trim_end_matches(['\r', '\n']).to_string())
    .filter(|s| !s.is_empty())
}

/// Stores `value` as `name`. The value never goes on a command line (`ps` shows those to every
/// user of the computer): the macOS `security` and Windows' PowerShell read it from stdin, as
/// `secret-tool` does. The macOS write is read back, since `security -i` answers 0 either way.
pub fn set(name: &str, value: &str) -> Result<(), String> {
    keyring().set(name, value)
}

/// [`set`] in the keychain itself.
fn backend_set(name: &str, value: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => {
            let cmd = macos_add_command(name, value)?;
            run(crate::ctx::command("security").arg("-i"), Some(&cmd)).ok_or("security failed")?;
            match backend_get(name) {
                Some(v) if v == value.trim_end_matches(['\r', '\n']) => Ok(()),
                _ => Err(format!("the macOS keychain did not take {name}")),
            }
        }
        Backend::SecretTool => run(
            crate::ctx::command("secret-tool").args([
                "store",
                "--label",
                &format!("azlin ctl: {name}"),
                "service",
                SERVICE,
                "key",
                name,
            ]),
            Some(value),
        )
        .map(|_| ())
        .ok_or("secret-tool failed".into()),
        Backend::Windows => {
            if value.contains(['\r', '\n']) {
                return Err(format!("{name}: a value of more than one line"));
            }
            let script = windows_add_script(name);
            let args = ["-NoProfile", "-Command", script.as_str()];
            run(
                crate::ctx::command("powershell").args(args),
                Some(&format!("{value}\n")),
            )
            .map(|_| ())
            .ok_or("powershell failed".into())
        }
        Backend::File => file::set(name, value),
    }
}

/// The `security -i` command that stores `value` as `name`: the value hex-encoded (`-X`), so it
/// needs no quoting and appears nowhere in clear; a name is a plain path (letters, digits, `/`,
/// `-`, `_`, `.`), so it cannot end the command.
pub fn macos_add_command(name: &str, value: &str) -> Result<String, String> {
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
    if !plain {
        return Err(format!(
            "keychain name {name:?}: only letters, digits and / - _ ."
        ));
    }
    Ok(format!(
        "add-generic-password -U -a {SERVICE} -s {name} -X {}\n",
        azlin_proto::hex(value.as_bytes())
    ))
}

/// The PowerShell script that stores the line on its stdin as `name` in the Credential Manager.
pub fn windows_add_script(name: &str) -> String {
    format!(
        "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$p=[Console]::In.ReadLine();$v=New-Object Windows.Security.Credentials.PasswordVault;$v.Add((New-Object Windows.Security.Credentials.PasswordCredential('{SERVICE}','{}',$p)))",
        name.replace('\'', "''")
    )
}

/// Removes `name`; nothing happens when it is not there.
pub fn delete(name: &str) -> Result<(), String> {
    keyring().delete(name)
}

/// [`delete`] in the keychain itself.
fn backend_delete(name: &str) -> Result<(), String> {
    match backend() {
        Backend::MacOs => {
            let args = ["delete-generic-password", "-a", SERVICE, "-s", name];
            run(crate::ctx::command("security").args(args), None);
            Ok(())
        }
        Backend::SecretTool => {
            let args = ["clear", "service", SERVICE, "key", name];
            run(crate::ctx::command("secret-tool").args(args), None);
            Ok(())
        }
        Backend::Windows => {
            let script = format!(
                "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime];$v=New-Object Windows.Security.Credentials.PasswordVault;try{{$v.Remove($v.Retrieve('{SERVICE}','{name}'))}}catch{{}}"
            );
            run(
                crate::ctx::command("powershell").args(["-NoProfile", "-Command", &script]),
                None,
            );
            Ok(())
        }
        Backend::File => file::delete(name),
    }
}

fn run(cmd: &mut Command, stdin: Option<&str>) -> Option<String> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    if let Some(input) = stdin {
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(input.as_bytes());
        }
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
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
        if !p.exists() {
            return Ok((azlin_proto::random_vec(16), BTreeMap::new()));
        }
        let raw = std::fs::read(&p).map_err(|e| e.to_string())?;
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

    pub fn get(name: &str) -> Option<String> {
        load().ok().and_then(|(_, m)| m.get(name).cloned())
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
