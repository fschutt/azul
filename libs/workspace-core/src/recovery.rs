//! The recovery code of a workspace: 256 bits that a person writes down, and what they bring back.
//!
//! The keys of AzWorkspace are in the keyring of one computer: the account, the logins of the servers, the keys that sign pages. A keyring does not
//! outlive its computer. So each key also lies beside the workspace, in [`FILE`], sealed to a key that only the code gives. Whoever has a copy of the
//! folder and the code has the workspace again, on any computer. The copy alone opens nothing.
//!
//! The code makes a sealing key of the strongest suite (P-384 with ML-KEM-1024). Its public half is in the file, so a key that is made later is
//! sealed without the code. The account signs that public half: a program that reads the file checks it with the account that is signed in, and puts no
//! key under one that somebody else wrote there. The code marks the account and that half as well ([`RecoveryFile::by_code`]): whoever finds the file
//! knows the public half and could seal an account of his own to it, and the code opens none that it did not mark. Each copy has a mark that only somebody with the key of the account makes ([`CopyKey`]), so nobody who
//! can write into the folder puts a key of his own among them.

use std::{fs, path::Path};

use azul_crypto::{
    kdf::{blake3_keyed, kdf, Context},
    kem::{kem_keygen_from_seed, KemPublic, KemSecret},
    policy::Policy,
    recovery_code::{code_from_text, code_to_text, CODE_BYTES},
    registry::SUITE_STRONG_1024,
    rng::Rng,
    seal,
    sig::{self, SigSet, SigningKeys},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    admin_model::replace,
    record::{Header, Kind, SUITE_PLAIN},
    signed_doc::{keys_of_text, PublicKeyFile},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The file in the folder of the workspace.
pub const FILE: &str = "recovery.json";
/// The version of its form.
const VERSION: u8 = 1;
/// The most bytes of it that are read, and the most keys in it.
const MOST_BYTES: u64 = 16 << 20;
const MOST_KEYS: usize = 4_000;
/// The signature of the account over the public half of the code's key: it signs nothing else.
const SIGN_DOMAIN: &str = "azlin-workspace-recovery-v1";
const CODE_KEY: Context = Context("azlin-workspace 2026-12-22 recovery code: sealing key v1");
const CODE_MARK: Context = Context("azlin-workspace 2026-12-23 recovery code: the account it is of v1");
const MARK_KEY: Context = Context("azlin-workspace 2026-12-22 recovery code: marks of the copies v1");

/// See the head of the module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryFile {
    pub header: Header,
    /// The id of the account whose code it is.
    pub account: String,
    /// The public half of the code's key, in base64.
    pub key: String,
    /// The mark of the code over the account, the key and the day: 64 hexadecimal digits. A file without one opens with no code.
    #[serde(default)]
    pub by_code: String,
    /// The signature of the account over all of them.
    pub signature: String,
    /// When the code was made, in seconds since 1970.
    pub made: u64,
    pub kept: Vec<Kept>,
    /// The marks of the copies that are in the newest backup ([`crate::recovery_copy`]).
    #[serde(default)]
    pub backed_up: Vec<String>,
}

/// A key as the file keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The service of the keyring entry, and its name.
    pub service: String,
    pub name: String,
    /// In base64.
    pub sealed: String,
    /// Made with the key of the account over the three: 64 hexadecimal digits.
    pub mark: String,
}

/// What marks a copy as one that a program with the key of the account made. It comes from that key.
#[derive(Clone)]
pub struct CopyKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for CopyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CopyKey(***)")
    }
}

impl CopyKey {
    /// From the text of the key of the account, as the keyring has it.
    ///
    /// # Errors
    ///
    /// `azworkspace-recovery-failed`.
    pub fn of(account: &Secret) -> Outcome<CopyKey> {
        let mut key = Zeroizing::new([0u8; 32]);
        kdf(&MARK_KEY, &[account.expose().as_bytes()], key.as_mut_slice()).map_err(|e| failed(e.code()))?;
        Ok(CopyKey(key))
    }

    /// For the mark of a whole copy ([`crate::recovery_copy`]).
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn mark(&self, account: &str, service: &str, name: &str, sealed: &str) -> String {
        let mut said = place(account, service, name);
        said.push(b'\n');
        said.extend_from_slice(sealed.as_bytes());
        blake3_keyed(&self.0, &said).iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// What the code brought back.
#[derive(Clone, Debug)]
pub struct Opened {
    /// The key of the account.
    pub account: Secret,
    pub keys: Vec<Found>,
    /// The names of those that were changed or damaged, or that somebody put there.
    pub broken: Vec<String>,
}

/// A key that came back.
#[derive(Clone, Debug)]
pub struct Found {
    pub service: String,
    pub name: String,
    pub secret: Secret,
}

fn failed(why: &str) -> Words {
    Words::new("azworkspace-recovery-failed").arg("why", why)
}

/// A new code, as it is written down.
///
/// # Errors
///
/// `azworkspace-recovery-failed` when the system gives no random bytes.
pub fn new_code(rng: &mut dyn Rng) -> Outcome<Zeroizing<String>> {
    let mut code = Zeroizing::new([0u8; CODE_BYTES]);
    rng.fill(code.as_mut_slice()).map_err(|_| failed("rng"))?;
    Ok(code_to_text(&code))
}

/// Whether two texts are the same code: a person types it in any case, with or without the hyphens.
#[must_use]
pub fn is_same(one: &str, other: &str) -> bool {
    match (code_from_text(one), code_from_text(other)) {
        (Ok(one), Ok(other)) => one.expose() == other.expose(),
        _ => false,
    }
}

/// The key pair that the code stands for: the same code gives the same one.
fn keys_of(code: &str) -> Outcome<(KemPublic, KemSecret)> {
    let code = code_from_text(code).map_err(|_| Words::new("azworkspace-recovery-no-code"))?;
    let mut seed = Zeroizing::new([0u8; 32]);
    kdf(&CODE_KEY, &[code.expose().as_slice()], seed.as_mut_slice()).map_err(|e| failed(e.code()))?;
    kem_keygen_from_seed(SUITE_STRONG_1024, &seed).map_err(|e| failed(e.code()))
}

fn message(account: &str, key: &str, made: u64, by_code: &str) -> Vec<u8> {
    format!("{SIGN_DOMAIN}\n{account}\n{key}\n{made}\n{by_code}").into_bytes()
}

/// What only somebody with the code writes: whose it is, and since when.
fn mark_of_code(code: &str, account: &str, key: &str, made: u64) -> Outcome<String> {
    let code = code_from_text(code).map_err(|_| Words::new("azworkspace-recovery-no-code"))?;
    let mut marks = Zeroizing::new([0u8; 32]);
    kdf(&CODE_MARK, &[code.expose().as_slice()], marks.as_mut_slice()).map_err(|e| failed(e.code()))?;
    Ok(blake3_keyed(&marks, format!("{account}\n{key}\n{made}").as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect())
}

/// What a sealed key is bound to: nobody puts it under another name or into the file of another account.
fn place(account: &str, service: &str, name: &str) -> Vec<u8> {
    format!("{SIGN_DOMAIN}\n{account}\n{}\n{service}\n{name}", service.len()).into_bytes()
}

impl RecoveryFile {
    /// The file for a new code of the account `account` with the key `keys`. It keeps nothing yet.
    ///
    /// # Errors
    ///
    /// `azworkspace-recovery-no-code` for a text that is no code, `azworkspace-recovery-failed` with a reason.
    pub fn new(code: &str, account: &str, keys: &SigningKeys, rng: &mut dyn Rng, now: u64) -> Outcome<RecoveryFile> {
        let (public, _) = keys_of(code)?;
        let key = STANDARD.encode(&public.bytes);
        let by_code = mark_of_code(code, account, &key, now)?;
        let signature = sig::sign(&Policy::default(), keys, SIGN_DOMAIN, &message(account, &key, now, &by_code), rng).map_err(|e| failed(e.code()))?;
        Ok(RecoveryFile { header: Header::plain(Kind::File, VERSION), account: account.to_string(), key, by_code, signature: STANDARD.encode(signature.to_bytes()), made: now, kept: Vec::new(), backed_up: Vec::new() })
    }

    /// Whether the account with the public key `account` made this file.
    #[must_use]
    pub fn is_of(&self, account: &PublicKeyFile) -> bool {
        let Ok(public) = account.keys() else { return false };
        let set = STANDARD.decode(&self.signature).ok().and_then(|bytes| SigSet::from_bytes(&bytes, &azul_crypto::limits::Limits::default()).ok());
        let holds = |set: SigSet| sig::verify(&Policy::default(), &public, SIGN_DOMAIN, &message(&self.account, &self.key, self.made, &self.by_code), &set).is_verified();
        self.account == account.key_id && public.bundle_id().to_hex() == account.key_id && set.is_some_and(holds)
    }

    /// Whether it keeps this key.
    #[must_use]
    pub fn has(&self, service: &str, name: &str) -> bool {
        self.kept.iter().any(|kept| kept.service == service && kept.name == name)
    }

    /// A backup was saved with every copy that is in this file.
    pub fn all_backed_up(&mut self) {
        self.backed_up = self.kept.iter().map(|kept| kept.mark.clone()).collect();
    }

    /// Whether the newest backup has the copy of this key that is here now.
    #[must_use]
    pub fn is_backed_up(&self, service: &str, name: &str) -> bool {
        self.kept.iter().any(|kept| kept.service == service && kept.name == name && self.backed_up.contains(&kept.mark))
    }

    /// Whether it keeps this key whole: a program with the key of the account made the copy, and nobody changed it.
    #[must_use]
    pub fn holds(&self, service: &str, name: &str, copies: &CopyKey) -> bool {
        self.kept.iter().any(|kept| kept.service == service && kept.name == name && copies.mark(&self.account, service, name, &kept.sealed) == kept.mark)
    }

    /// Keeps the key `name`, in place of one of before. The caller asked [`RecoveryFile::is_of`].
    ///
    /// # Errors
    ///
    /// `azworkspace-recovery-failed` with a reason.
    pub fn keep(&mut self, service: &str, name: &str, secret: &str, copies: &CopyKey, rng: &mut dyn Rng) -> Outcome<()> {
        let to = KemPublic { suite: SUITE_STRONG_1024, bytes: STANDARD.decode(&self.key).map_err(|_| failed("key"))? };
        let sealed = seal::seal_to(&Policy::default(), &to, &place(&self.account, service, name), secret.as_bytes(), rng).map_err(|e| failed(e.code()))?;
        self.forget(service, name);
        if self.kept.len() >= MOST_KEYS {
            return Err(failed("too-many"));
        }
        let sealed = STANDARD.encode(sealed);
        let mark = copies.mark(&self.account, service, name, &sealed);
        self.kept.push(Kept { service: service.to_string(), name: name.to_string(), sealed, mark });
        Ok(())
    }

    /// The key `name` is not needed any more.
    pub fn forget(&mut self, service: &str, name: &str) {
        self.kept.retain(|kept| kept.service != service || kept.name != name);
    }

    /// Every key, with the code. `account` is the service and the name of the one of the account, which proves the others.
    ///
    /// # Errors
    ///
    /// `azworkspace-recovery-no-code` for a text that is no code, `azworkspace-recovery-other-code` for the code of another file,
    /// `azworkspace-recovery-foreign` for a file that somebody made without the code, and `azworkspace-recovery-failed` when the key of the account
    /// does not come back.
    pub fn open(&self, code: &str, account: (&str, &str)) -> Outcome<Opened> {
        let (public, secret) = keys_of(code)?;
        if STANDARD.encode(&public.bytes) != self.key {
            return Err(Words::new("azworkspace-recovery-other-code"));
        }
        if mark_of_code(code, &self.account, &self.key, self.made)? != self.by_code {
            return Err(Words::new("azworkspace-recovery-foreign"));
        }
        let open = |kept: &Kept| -> Outcome<Found> {
            let sealed = STANDARD.decode(&kept.sealed).map_err(|_| failed("sealed"))?;
            let plain = seal::open(&Policy::default(), &secret, &place(&self.account, &kept.service, &kept.name), &sealed).map_err(|e| failed(e.code()))?;
            let text = std::str::from_utf8(&plain).map_err(|_| failed("text"))?;
            Ok(Found { service: kept.service.clone(), name: kept.name.clone(), secret: Secret::new(text) })
        };
        let is_account = |kept: &&Kept| (kept.service.as_str(), kept.name.as_str()) == account;
        let first = self.kept.iter().find(is_account).ok_or_else(|| failed("account"))?;
        let mut opened = Opened { account: open(first)?.secret, keys: Vec::new(), broken: Vec::new() };
        if keys_of_text(&opened.account)?.verify_keys().bundle_id().to_hex() != self.account {
            return Err(failed("account"));
        }
        let copies = CopyKey::of(&opened.account)?;
        for kept in self.kept.iter().filter(|kept| !is_account(kept)) {
            let is_ours = copies.mark(&self.account, &kept.service, &kept.name, &kept.sealed) == kept.mark;
            match open(kept) {
                Ok(found) if is_ours => opened.keys.push(found),
                _ => opened.broken.push(kept.name.clone()),
            }
        }
        Ok(opened)
    }
}

/// The public half of the key of the code, in base64, as [`RecoveryFile::key`] has it.
///
/// # Errors
///
/// `azworkspace-recovery-no-code`.
pub(crate) fn key_of(code: &str) -> Outcome<String> {
    keys_of(code).map(|(public, _)| STANDARD.encode(&public.bytes))
}

/// Opens what was sealed for the code, bound to `context`.
///
/// # Errors
///
/// `azworkspace-recovery-no-code` and `azworkspace-recovery-failed`.
pub(crate) fn unseal(code: &str, context: &[u8], sealed: &[u8]) -> Outcome<Zeroizing<Vec<u8>>> {
    let (_, secret) = keys_of(code)?;
    seal::open(&Policy::default(), &secret, context, sealed).map_err(|e| failed(e.code()))
}

/// The file in `dir`; `None` when no code was made.
///
/// # Errors
///
/// `azworkspace-recovery-not-read` for a file that cannot be read or is of a newer version. It stays as it is: it may be the only way back.
pub fn load(dir: &Path) -> Outcome<Option<RecoveryFile>> {
    load_named(dir, FILE)
}

/// The same for the file `name`: one that was put aside ([`put_aside`]).
pub(crate) fn load_named(dir: &Path, name: &str) -> Outcome<Option<RecoveryFile>> {
    let path = dir.join(name);
    let bad = || Words::new("azworkspace-recovery-not-read").arg("path", path.display());
    match fs::metadata(&path) {
        Ok(found) if found.len() <= MOST_BYTES => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(bad()),
    }
    let file: RecoveryFile = fs::read(&path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).ok_or_else(bad)?;
    file.header.accepted(Kind::File, VERSION, &[SUITE_PLAIN]).map_err(|_| bad())?;
    Ok(Some(file))
}

/// Writes it.
///
/// # Errors
///
/// `azworkspace-model-save-failed` when it cannot be written.
pub fn save(dir: &Path, file: &RecoveryFile) -> Outcome<()> {
    let bad = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
    let bytes = serde_json::to_vec(file).map_err(|_| bad())?;
    replace(dir, FILE, &bytes).map_err(|_| bad())
}

/// Puts the file that is there beside its place, under its age: the copies in it open with their own code. Answers its new name; `None` when there is none.
///
/// # Errors
///
/// `azworkspace-model-save-failed` when it cannot be moved: then no other one is written over it.
pub fn put_aside(dir: &Path, now: u64) -> Outcome<Option<String>> {
    let path = dir.join(FILE);
    if !path.exists() {
        return Ok(None);
    }
    let name = (0..1_000).map(|n| if n == 0 { format!("recovery-until-{now}.json") } else { format!("recovery-until-{now}-{n}.json") }).find(|name| !dir.join(name).exists());
    let bad = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
    let name = name.ok_or_else(bad)?;
    // A copy, so that the place is never empty when the program ends here.
    let bytes = fs::read(&path).map_err(|_| bad())?;
    replace(dir, &name, &bytes).map_err(|_| bad())?;
    Ok(Some(name))
}

#[cfg(test)]
#[path = "recovery_test.rs"]
mod tests;
