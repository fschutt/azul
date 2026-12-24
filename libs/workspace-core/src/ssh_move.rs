//! The move of a private key file from `~/.ssh` into the key store (the keyring of the system), so
//! that a program that reads files finds no usable key there. Each step needs a press, and the file
//! is deleted last:
//!
//! 1. the file is read (16 KiB at most) and kept in the store, then read back and compared;
//! 2. a backup: a file sealed with a passphrase (Argon2id and an AEAD of `azul_crypto`, the suite
//!    written in the file), a paper code (the seed as recovery-code text), or "I have one";
//! 3. a test sign-in through the app's agent to each host that uses the key ([`TestLogin`]);
//! 4. `~/.ssh/config` gets one `Include azlin.conf` line at the top (after a dated copy), and
//!    `azlin.conf` sends those hosts to the agent ([`azlin_conf`]);
//! 5. after a confirmation, the file is overwritten, synced and removed ([`MoveFs::wipe`]);
//! 6. undo writes the key back to its file, mode 0600 ([`write_back`]).
//!
//! [`Progress::may_delete`] is the one gate of step 5.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    ids::AlgId,
    limits::Limits as CryptoLimits,
    policy::Policy,
    pwhash::{check_cost, password_hash},
    recovery_code::{code_from_text, code_to_text, CODE_BYTES},
    registry::{SUITE_COMPAT_SSH_ED25519, SUITE_COMPAT_SSH_MLDSA44_ED25519},
    rng::{OsRng, Rng},
    compat::{ssh_sig_name, ssh_sig_suite},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    ssh_keys::{pair_from_seed, private_field, seed_of, KeyPair},
    words::{Outcome, Words},
};

pub use azul_crypto::pwhash::KdfCost;

/// The cost of a backup's passphrase: the phone's (512 MiB), so a phone can open the file too.
pub const BACKUP_COST: KdfCost = azul_crypto::pwhash::COST_PHONE;

/// A key file larger than this is not read.
pub const MAX_KEY_FILE: u64 = 16 * 1024;
/// A config file larger than this is not changed.
pub const MAX_CONFIG: u64 = 1024 * 1024;
/// The shortest passphrase of a backup file.
pub const MIN_BACKUP_PASSPHRASE: usize = 12;
/// The first line of a backup file.
pub const BACKUP_MAGIC: &str = "AZLIN-SSH-KEY-BACKUP 1";
/// The start of a paper code.
pub const PAPER_MAGIC: &str = "AZSSH1";

/// The file work of a move: a trait so the tests run on a made folder.
pub trait MoveFs {
    /// The bytes of a file, at most `cap`.
    ///
    /// # Errors
    ///
    /// The error of the file system; a file over `cap` is an error.
    fn read(&self, path: &Path, cap: u64) -> std::io::Result<Vec<u8>>;
    /// Writes a new private file (mode 0600). A file already there is an error.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    /// Replaces a file through a temporary file in the same folder, keeping mode 0600.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    fn replace(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    /// Overwrites a file with zeros, syncs it and removes it.
    ///
    /// # Errors
    ///
    /// The error of the file system.
    fn wipe(&self, path: &Path) -> std::io::Result<()>;
    fn exists(&self, path: &Path) -> bool;
}

/// The real file system.
pub struct RealFs;

fn private_options() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// A new file for this user alone: on Windows it gets its access list before anything is written to it.
fn new_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let file = private_options().create_new(true).open(path)?;
    if let Err(error) = azul_storage::durable::make_file_private(path) {
        drop(file);
        // drop: the file is empty, and the refusal is the error that counts
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

impl MoveFs for RealFs {
    fn read(&self, path: &Path, cap: u64) -> std::io::Result<Vec<u8>> {
        let file = std::fs::File::open(path)?;
        if file.metadata()?.len() > cap {
            return Err(std::io::Error::other("file too large"));
        }
        let mut bytes = Vec::new();
        file.take(cap).read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut file = new_private_file(path)?;
        file.write_all(bytes)?;
        file.sync_all()
    }

    fn replace(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut temp = path.as_os_str().to_owned();
        temp.push(".azlin-tmp");
        let temp = PathBuf::from(temp);
        let _ = std::fs::remove_file(&temp);
        {
            let mut file = new_private_file(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        std::fs::rename(&temp, path)
    }

    fn wipe(&self, path: &Path) -> std::io::Result<()> {
        let len = std::fs::symlink_metadata(path)?.len();
        if std::fs::symlink_metadata(path)?.file_type().is_file() {
            let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
            let zeros = vec![0u8; usize::try_from(len.min(MAX_KEY_FILE)).unwrap_or(0)];
            file.write_all(&zeros)?;
            file.sync_all()?;
        }
        std::fs::remove_file(path)
    }

    fn exists(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }
}

/// The backup the person chose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Backup {
    /// A sealed file where the person saved it.
    File { path: String },
    /// The paper code was shown and the person said it is written down.
    Paper,
    /// The person has a backup of their own.
    Own,
}

/// Where a move stands. Kept with the moved key.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Progress {
    /// The key is in the store and read back.
    pub kept: bool,
    #[serde(default)]
    pub backup: Option<Backup>,
    /// The hosts whose test sign-in through the agent passed.
    #[serde(default)]
    pub passed: Vec<String>,
    /// The person confirmed that no host uses the key (so no test could run).
    #[serde(default)]
    pub no_host: bool,
    /// `~/.ssh/config` includes `azlin.conf`.
    #[serde(default)]
    pub config_written: bool,
    /// The file is gone.
    #[serde(default)]
    pub deleted: bool,
}

impl Progress {
    /// The file may be deleted: kept, a backup, a passed test (or no host), and the config.
    #[must_use]
    pub fn may_delete(&self) -> bool {
        self.kept && self.backup.is_some() && (!self.passed.is_empty() || self.no_host) && (self.config_written || self.no_host) && !self.deleted
    }
}

/// The backup file: everything needed to open it, nothing secret but the sealed bytes.
#[derive(Serialize, Deserialize)]
struct BackupFile {
    aead: u16,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: String,
    sealed: String,
    fingerprint: String,
    label: String,
}

fn backup_ad(fingerprint: &str) -> Vec<u8> {
    format!("{BACKUP_MAGIC}\n{fingerprint}").into_bytes()
}

/// Seals the private key text `pem` with `passphrase` into the text of a backup file.
///
/// # Errors
///
/// `azworkspace-move-backup-passphrase-short`, or `azworkspace-move-backup-failed`.
pub fn backup_seal(pem: &str, fingerprint: &str, label: &str, passphrase: &str, cost: &KdfCost) -> Outcome<String> {
    if passphrase.chars().count() < MIN_BACKUP_PASSPHRASE {
        return Err(Words::new("azworkspace-keymove-backup-passphrase-short").arg("min", MIN_BACKUP_PASSPHRASE));
    }
    let failed = || Words::new("azworkspace-keymove-backup-failed");
    let policy = Policy::default();
    check_cost(&policy, cost).map_err(|_| failed())?;
    let mut salt = [0u8; 32];
    OsRng.fill(&mut salt).map_err(|_| failed())?;
    let key = password_hash(&policy, passphrase.as_bytes(), &salt, cost).map_err(|_| failed())?;
    let alg = AeadAlg::XChaCha20Poly1305;
    let sealed = aead_seal(alg, key.expose(), &backup_ad(fingerprint), pem.as_bytes(), &CryptoLimits::default(), &mut OsRng).map_err(|_| failed())?;
    let file = BackupFile {
        aead: alg.id().0,
        memory_kib: cost.memory_kib,
        passes: cost.passes,
        lanes: cost.lanes,
        salt: STANDARD.encode(salt),
        sealed: STANDARD.encode(sealed),
        fingerprint: fingerprint.to_string(),
        label: label.to_string(),
    };
    let json = serde_json::to_string_pretty(&file).map_err(|_| failed())?;
    Ok(format!("{BACKUP_MAGIC}\n{json}\n"))
}

/// Opens a backup file: the private key text and the fingerprint written in it.
///
/// # Errors
///
/// `azworkspace-move-backup-unreadable` (not a backup file, or a cost out of range) or
/// `azworkspace-move-backup-wrong-passphrase`.
pub fn backup_open(text: &str, passphrase: &str) -> Outcome<(Zeroizing<String>, String)> {
    let unreadable = || Words::new("azworkspace-keymove-backup-unreadable");
    let json = text.strip_prefix(BACKUP_MAGIC).ok_or_else(unreadable)?;
    let file: BackupFile = serde_json::from_str(json.trim()).map_err(|_| unreadable())?;
    let policy = Policy::default();
    let cost = KdfCost { memory_kib: file.memory_kib, passes: file.passes, lanes: file.lanes };
    check_cost(&policy, &cost).map_err(|_| unreadable())?;
    let alg = AeadAlg::from_id(AlgId(file.aead)).map_err(|_| unreadable())?;
    let salt = STANDARD.decode(&file.salt).map_err(|_| unreadable())?;
    let sealed = STANDARD.decode(&file.sealed).map_err(|_| unreadable())?;
    let key = password_hash(&policy, passphrase.as_bytes(), &salt, &cost).map_err(|_| unreadable())?;
    let plain = aead_open(alg, key.expose(), &backup_ad(&file.fingerprint), &sealed, &CryptoLimits::default()).map_err(|_| Words::new("azworkspace-keymove-backup-wrong-passphrase"))?;
    let pem = Zeroizing::new(String::from_utf8_lossy(&plain).into_owned());
    Ok((pem, file.fingerprint))
}

/// The paper code of a key: `AZSSH1`, the suite and one recovery code per 32 bytes of seed (one
/// for Ed25519, two for the hybrid). `None` for a key type without a seed here (ECDSA).
#[must_use]
pub fn paper_code(pem: &str) -> Option<Zeroizing<String>> {
    let (name, field) = private_field(pem).ok()?;
    let seed = seed_of(&name, &field)?;
    let suite = ssh_sig_suite(&name)?;
    let mut text = Zeroizing::new(format!("{PAPER_MAGIC} {:04x}", suite.0));
    for chunk in seed.chunks(CODE_BYTES) {
        let code: &[u8; CODE_BYTES] = chunk.try_into().ok()?;
        text.push(' ');
        text.push_str(&code_to_text(code));
    }
    Some(text)
}

/// The key pair written on paper, made again.
///
/// # Errors
///
/// `azworkspace-move-paper-unreadable`, or the words of [`pair_from_seed`].
pub fn from_paper(text: &str, comment: &str) -> Outcome<KeyPair> {
    let unreadable = || Words::new("azworkspace-keymove-paper-unreadable");
    let mut parts = text.split_whitespace();
    if parts.next() != Some(PAPER_MAGIC) {
        return Err(unreadable());
    }
    let suite = parts.next().and_then(|s| u16::from_str_radix(s, 16).ok()).map(azul_crypto::ids::SuiteId).ok_or_else(unreadable)?;
    if suite != SUITE_COMPAT_SSH_ED25519 && suite != SUITE_COMPAT_SSH_MLDSA44_ED25519 {
        return Err(unreadable());
    }
    let _ = ssh_sig_name(suite).ok_or_else(unreadable)?;
    // a code is 13 groups of four joined by hyphens; a person may have written it with spaces
    let rest: String = parts.collect::<Vec<_>>().join("");
    let symbols: Vec<char> = rest.chars().filter(char::is_ascii_alphanumeric).collect();
    let codes = if suite == SUITE_COMPAT_SSH_ED25519 { 1 } else { 2 };
    if symbols.len() != 52 * codes {
        return Err(unreadable());
    }
    let mut seed = Zeroizing::new(Vec::new());
    for chunk in symbols.chunks(52) {
        let code = code_from_text(&chunk.iter().collect::<String>()).map_err(|_| unreadable())?;
        seed.extend_from_slice(code.expose());
    }
    pair_from_seed(suite, &seed, comment)
}

/// The `Include` line the person's config gets.
pub const INCLUDE_LINE: &str = "Include ~/.ssh/azlin.conf";
const INCLUDE_NOTE: &str = "# AzWorkspace: the hosts whose keys are in the keyring sign through its agent";

/// The config with the `Include` line at the top, or `None` when it is there already.
#[must_use]
pub fn with_include(config: &str) -> Option<String> {
    let there = config.lines().any(|l| {
        let mut words = l.split_whitespace();
        words.next().is_some_and(|w| w.eq_ignore_ascii_case("include")) && words.any(|w| w.ends_with("azlin.conf"))
    });
    (!there).then(|| format!("{INCLUDE_NOTE}\n{INCLUDE_LINE}\n\n{config}"))
}

/// The config without the `Include` line and its note (undo).
#[must_use]
pub fn without_include(config: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut skip_blank = false;
    for line in config.lines() {
        if line == INCLUDE_NOTE || line == INCLUDE_LINE {
            skip_blank = true;
            continue;
        }
        if skip_blank && line.trim().is_empty() {
            skip_blank = false;
            continue;
        }
        skip_blank = false;
        out.push(line);
    }
    let mut text = out.join("\n");
    if config.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// A host pattern as ssh config takes it: no spaces, quotes or line breaks.
fn clean_pattern(host: &str) -> Option<&str> {
    let ok = !host.is_empty() && host.len() <= 255 && host.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\');
    ok.then_some(host)
}

/// `azlin.conf`: the hosts of the moved keys sign through the agent at `socket`.
#[must_use]
pub fn azlin_conf(socket: &Path, hosts: &[String]) -> String {
    let mut out = String::from("# Written by AzWorkspace. These hosts sign in with keys from the keyring, through its agent.\n");
    let patterns: Vec<&str> = hosts.iter().filter_map(|h| clean_pattern(h)).collect();
    if patterns.is_empty() {
        return out;
    }
    let socket = socket.display().to_string().replace('"', "");
    out.push_str(&format!("Host {}\n    IdentityAgent \"{socket}\"\n", patterns.join(" ")));
    out
}

/// The dated copy of the config before a change: `config.azlin-<time>`.
#[must_use]
pub fn config_copy(config: &Path, now: u64) -> PathBuf {
    let mut name = config.as_os_str().to_owned();
    name.push(format!(".azlin-{now}"));
    PathBuf::from(name)
}

/// Writes the `Include` line into `config` (a dated copy first) and `azlin.conf` beside it.
/// Returns the copy's path, or `None` when nothing had to change in `config`.
///
/// # Errors
///
/// `azworkspace-move-config-failed` with the reason.
pub fn write_config(fs: &dyn MoveFs, ssh_dir: &Path, socket: &Path, hosts: &[String], now: u64) -> Outcome<Option<PathBuf>> {
    let failed = |e: &dyn std::fmt::Display| Words::new("azworkspace-keymove-config-failed").arg("reason", e.to_string());
    let config = ssh_dir.join("config");
    let conf = ssh_dir.join("azlin.conf");
    fs.replace(&conf, azlin_conf(socket, hosts).as_bytes()).map_err(|e| failed(&e))?;
    let current = if fs.exists(&config) { fs.read(&config, MAX_CONFIG).map_err(|e| failed(&e))? } else { Vec::new() };
    let text = String::from_utf8(current.clone()).map_err(|e| failed(&e))?;
    let Some(changed) = with_include(&text) else { return Ok(None) };
    let copy = config_copy(&config, now);
    if !current.is_empty() {
        fs.write_new(&copy, &current).map_err(|e| failed(&e))?;
    }
    fs.replace(&config, changed.as_bytes()).map_err(|e| failed(&e))?;
    Ok(Some(copy))
}

/// Writes the key back to its file (undo). The file must not be there.
///
/// # Errors
///
/// `azworkspace-move-write-back-failed` with the reason.
pub fn write_back(fs: &dyn MoveFs, path: &Path, pem: &str) -> Outcome<()> {
    fs.write_new(path, pem.as_bytes()).map_err(|e| Words::new("azworkspace-keymove-write-back-failed").arg("path", path.display().to_string()).arg("reason", e.to_string()))
}

/// The test sign-in through the agent: one host, the agent's socket, the public key file.
pub trait TestLogin {
    /// `Ok` when `ssh` signed in and ran `true`; the error's text otherwise.
    ///
    /// # Errors
    ///
    /// The last line `ssh` wrote.
    fn try_host(&self, host: &str, socket: &Path, public_file: &Path) -> Result<(), String>;
}

/// The person's own `ssh`, in batch mode (no question), with only the given key, through the agent.
pub struct SshProgram;

impl TestLogin for SshProgram {
    fn try_host(&self, host: &str, socket: &Path, public_file: &Path) -> Result<(), String> {
        let host = clean_pattern(host).filter(|h| !h.starts_with('-')).ok_or_else(|| "host".to_string())?;
        let output = azlin_start_mode::no_console_window(&mut std::process::Command::new("ssh"))
            .arg("-o")
            .arg(format!("IdentityAgent={}", socket.display()))
            .args(["-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "PasswordAuthentication=no", "-i"])
            .arg(public_file)
            .args(["--", host, "true"])
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(())
        } else {
            let text = String::from_utf8_lossy(&output.stderr);
            Err(text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed").chars().take(200).collect())
        }
    }
}

#[cfg(feature = "russh")]
pub use read::{import_own, keep_in_store, read_private, Readable};

#[cfg(feature = "russh")]
mod read {
    use std::path::Path;

    use russh::keys::ssh_key::{Kdf, LineEnding, PrivateKey};
    use zeroize::Zeroizing;

    use super::{MoveFs, MAX_KEY_FILE};
    use crate::{
        key_store::KeyStore,
        limits::Limits,
        ssh_keys::{blob_of_line, clean_label, fingerprint, import_pasted, key_id, normalized, read_key_file, KeyRef, OwnKey},
        stalwart_plan::Secret,
        words::{Outcome, Words},
    };

    /// A key file, read.
    pub enum Readable {
        /// The key without a passphrase in the OpenSSH format, and its public line.
        Ready { pem: Zeroizing<String>, public_line: String, algorithm: String },
        /// The file has a passphrase: ask for it.
        NeedsPassphrase,
        /// A key type that is not moved (RSA, DSA, a hardware key): replace it instead.
        NotMoved(String),
    }

    /// The types the agent signs with.
    fn moved_type(algorithm: &str) -> bool {
        matches!(algorithm, "ssh-ed25519" | "ssh-mldsa44-ed25519" | "ecdsa-sha2-nistp256")
    }

    /// Reads a private key file, with its passphrase when it has one.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-read-failed`, `azworkspace-move-passphrase-wrong`.
    pub fn read_private(fs: &dyn MoveFs, path: &Path, passphrase: Option<&str>) -> Outcome<Readable> {
        let failed = |reason: &str| Words::new("azworkspace-keymove-read-failed").arg("path", path.display().to_string()).arg("reason", reason);
        let bytes = Zeroizing::new(fs.read(path, MAX_KEY_FILE).map_err(|e| failed(&e.to_string()))?);
        let Ok(key) = PrivateKey::from_openssh(bytes.as_slice()) else {
            // an old PEM key (RSA, EC) or no key: not moved
            return Ok(Readable::NotMoved("pem".to_string()));
        };
        let algorithm = key.algorithm().as_str().to_string();
        if !moved_type(&algorithm) {
            return Ok(Readable::NotMoved(algorithm));
        }
        let key = if key.is_encrypted() {
            let Some(passphrase) = passphrase else { return Ok(Readable::NeedsPassphrase) };
            opened(&key, passphrase)?
        } else {
            key
        };
        let pem = key.to_openssh(LineEnding::LF).map_err(|_| failed("encode"))?;
        let public_line = key.public_key().to_openssh().map_err(|_| failed("encode"))?;
        Ok(Readable::Ready { pem, public_line, algorithm })
    }

    /// Rounds of the password of a key file at most: `ssh-keygen` takes 24, and a file with a million would keep the worker busy for hours.
    const MAX_ROUNDS: u32 = 4096;

    fn opened(key: &PrivateKey, password: &str) -> Outcome<PrivateKey> {
        if matches!(key.kdf(), Kdf::Bcrypt { rounds, .. } if *rounds > MAX_ROUNDS) {
            return Err(Words::new("azworkspace-ssh-key-rounds").arg("max", MAX_ROUNDS));
        }
        key.decrypt(password.as_bytes()).map_err(|_| Words::new("azworkspace-keymove-passphrase-wrong"))
    }

    /// The text of a key without its password. One that has none, or that is no key in the OpenSSH format, comes back as it is.
    fn without_password(text: Secret, password: &Secret) -> Outcome<Secret> {
        let text = normalized(text.expose());
        let Ok(key) = PrivateKey::from_openssh(text.expose()) else { return Ok(text) };
        if !key.is_encrypted() {
            return Ok(text);
        }
        if password.expose().is_empty() {
            return Err(Words::new("azworkspace-ssh-key-needs-password"));
        }
        let pem = opened(&key, password.expose())?.to_openssh(LineEnding::LF).map_err(|_| Words::new("azworkspace-ssh-key-invalid"))?;
        Ok(Secret::new(&pem))
    }

    /// Takes a key of the person's own into the store. A file stays as it is; the store holds the key without its password.
    ///
    /// # Errors
    ///
    /// The words of [`read_key_file`] and of [`import_pasted`]; `azworkspace-ssh-key-needs-password`,
    /// `azworkspace-keymove-passphrase-wrong`, `azworkspace-ssh-key-rounds`.
    pub fn import_own(store: &dyn KeyStore, label: &str, own: OwnKey, password: &Secret, limits: &Limits) -> Outcome<KeyRef> {
        let text = match own {
            OwnKey::File(path) => read_key_file(&path, limits)?,
            OwnKey::Text(text) => text,
        };
        if text.expose().len() > limits.key_bytes {
            return Err(Words::new("azworkspace-ssh-key-too-big").arg("max", limits.key_bytes));
        }
        import_pasted(store, label, without_password(text, password)?, limits)
    }

    /// Keeps the key in the store under `label` and reads it back; a key that does not come back
    /// the same is removed again.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-store-mismatch`, or the store's words.
    pub fn keep_in_store(store: &dyn KeyStore, label: &str, file: &Path, pem: &str, public_line: &str, algorithm: &str) -> Outcome<KeyRef> {
        let blob = blob_of_line(public_line)?;
        let key = KeyRef {
            label: clean_label(label),
            path: String::new(),
            algorithm: algorithm.to_string(),
            public_line: Some(public_line.to_string()),
            fingerprint: Some(fingerprint(&blob)),
            key_id: Some(key_id(&blob)),
            generated: false,
        };
        let name = key.store_name().unwrap_or_default();
        store.put(&name, &Secret::new(pem))?;
        let back = store.get(&name)?;
        let same = back.as_ref().and_then(|s| PrivateKey::from_openssh(s.expose()).ok()).and_then(|k| k.public_key().to_bytes().ok()).is_some_and(|b| b == blob);
        if !same {
            let _ = store.remove(&name);
            return Err(Words::new("azworkspace-keymove-store-mismatch").arg("path", file.display().to_string()));
        }
        Ok(key)
    }
}

#[cfg(test)]
#[path = "ssh_move_test.rs"]
mod ssh_move_test;
