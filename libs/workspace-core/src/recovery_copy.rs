//! A copy of the workspace in one file: with the recovery code ([`crate::recovery`]) it brings everything back on a computer that has nothing.
//!
//! It holds the recovery file and the files of the workspace, sealed together to the key of that code. Whoever finds it reads nothing without the code,
//! not even the names of the keys. Only a program with the key of the account makes one that is taken: a file that somebody else made in its name, or
//! changed, is refused.

use std::{collections::BTreeMap, fs, path::Path};

use azul_crypto::{
    kdf::blake3_keyed,
    kem::KemPublic,
    policy::Policy,
    registry::SUITE_STRONG_1024,
    rng::Rng,
    seal,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    accounts_here::AccountsHere,
    admin_model::replace,
    record::{Header, Kind, SUITE_PLAIN},
    recovery::{self, CopyKey, RecoveryFile},
    words::{Outcome, Words},
};

/// How the name of such a file ends.
pub const ENDING: &str = "azworkspace";
const VERSION: u8 = 1;
/// The most bytes of one file of the workspace, and of all of them.
const MOST_OF_ONE: u64 = 64 << 20;
const MOST_BYTES: u64 = 128 << 20;
/// The files of the workspace that go into a copy, with the ones of the stores of secrets in the folder below. Not the sign-in of this computer, and
/// nothing that is only looked up again.
static FILES: [&str; 16] = [
    crate::admin_model::FILE,
    // the keys of the servers that the person confirmed: without them no server is reached
    "known_hosts",
    "page-approvals.json",
    "ssh-signatures.jsonl",
    crate::account::ACCOUNT_FILE,
    crate::access::audit::FILE,
    "port25.json",
    "relay.json",
    // what was bought, and what was asked for
    "registrar-cloudflare.json",
    "registrar-epik.json",
    "registrar-limits.json",
    "vm-orders.json",
    "vm-pending-key.json",
    "mail_sync.json",
    "metrics.azm",
    STORES,
];
/// The list of the stores of secrets. It names their files with the whole path.
const STORES: &str = "ci/stores.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyFile {
    pub header: Header,
    /// When it was made, in seconds since 1970.
    pub made: u64,
    /// The public half of the key of the code, in base64.
    key: String,
    /// The recovery file and the others, sealed, in base64.
    sealed: String,
    /// Made with the key of the account over the others.
    mark: String,
}

#[derive(Serialize, Deserialize)]
struct Files {
    /// The folder that they come from: the list of the stores of secrets names it.
    dir: String,
    recovery: RecoveryFile,
    /// Each in base64.
    files: BTreeMap<String, String>,
}

fn failed(why: &str) -> Words {
    Words::new("azworkspace-copy-failed").arg("why", why)
}

/// Whether a copy may write this name: one of the list, a plain file of the stores of secrets, a domain that moves, or a recovery file of an older
/// code.
fn is_name(name: &str) -> bool {
    let is_plain = |name: &str| !name.is_empty() && name.len() <= 200 && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    let is_older = |name: &str| name.strip_prefix("recovery-until-").and_then(|name| name.strip_suffix(".json")).is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit() || b == b'-'));
    let is_move = |name: &str| name.strip_prefix("move-").is_some_and(|rest| rest.ends_with(".json") && is_plain(rest));
    FILES.contains(&name) || is_older(name) || is_move(name) || name.strip_prefix("ci/").is_some_and(is_plain)
}

/// The files in `dir` that have no fixed name: the domains that move, and the recovery files of older codes, which are kept only when something is in
/// them that nothing else has.
fn others(dir: &Path) -> Vec<String> {
    let names = fs::read_dir(dir).into_iter().flatten().filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    names.filter(|name| name.starts_with("recovery-until-") || (name.starts_with("move-") && name.ends_with(".json"))).collect()
}

/// What became of the files of a copy.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unpacked {
    /// They are in the folder. The names of those that were left out: AzCI has its own on this computer.
    There(Vec<String>),
    /// Nobody waited for it any more, and nothing was written.
    NotWanted,
}

/// A copy, and what is not in it.
pub struct Made {
    pub copy: CopyFile,
    /// The names of the files that were left out: too big, or with a name that a copy does not write.
    pub without: Vec<String>,
}

impl CopyFile {
    fn said(&self) -> Vec<u8> {
        format!("azlin-workspace-copy-v1\n{}\n{}\n{}", self.made, self.key, self.sealed).into_bytes()
    }

    /// A copy of the workspace in `dir`. `others` are files of the stores of secrets, by their names below `ci/`.
    ///
    /// # Errors
    ///
    /// `azworkspace-copy-no-workspace` for a folder without one, `azworkspace-model-not-read` for a file that cannot be read, and
    /// `azworkspace-copy-failed` with a reason.
    pub fn make(dir: &Path, recovery: RecoveryFile, copies: &CopyKey, others: &[String], rng: &mut dyn Rng, now: u64) -> Outcome<Made> {
        let (mut files, mut without, mut total) = (BTreeMap::new(), Vec::new(), 0);
        let names = FILES.iter().map(|name| (*name).to_string()).chain(self::others(dir)).chain(others.iter().map(|name| format!("ci/{name}")));
        for name in names {
            let path = dir.join(&name);
            let size = match fs::metadata(&path) {
                Ok(found) => found.len(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(Words::new("azworkspace-model-not-read").arg("path", path.display())),
            };
            if size > MOST_OF_ONE || total + size > MOST_BYTES || !is_name(&name) {
                without.push(name);
                continue;
            }
            total += size;
            let bytes = fs::read(&path).map_err(|_| Words::new("azworkspace-model-not-read").arg("path", path.display()))?;
            files.insert(name, STANDARD.encode(bytes));
        }
        if !files.contains_key(crate::admin_model::FILE) {
            return Err(Words::new("azworkspace-copy-no-workspace"));
        }
        let key = recovery.key.clone();
        let plain = zeroize::Zeroizing::new(serde_json::to_vec(&Files { dir: dir.display().to_string(), recovery, files }).map_err(|_| failed("json"))?);
        let to = KemPublic { suite: SUITE_STRONG_1024, bytes: STANDARD.decode(&key).map_err(|_| failed("key"))? };
        let sealed = seal::seal_to(&Policy::default(), &to, context(&key, now).as_slice(), &plain, rng).map_err(|e| failed(e.code()))?;
        let mut copy = CopyFile { header: Header::plain(Kind::File, VERSION), made: now, key, sealed: STANDARD.encode(sealed), mark: String::new() };
        copy.mark = mark(copies, &copy);
        Ok(Made { copy, without })
    }

    /// Reads a copy.
    ///
    /// # Errors
    ///
    /// `azworkspace-copy-not-one` for a file that is none, or of a newer version.
    pub fn read(path: &Path) -> Outcome<CopyFile> {
        let bad = || Words::new("azworkspace-copy-not-one").arg("path", path.display());
        // Base64 of base64, and the recovery file.
        if fs::metadata(path).map_err(|_| bad())?.len() > MOST_BYTES * 2 + (32 << 20) {
            return Err(bad());
        }
        let copy: CopyFile = fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).ok_or_else(bad)?;
        copy.header.accepted(Kind::File, VERSION, &[SUITE_PLAIN]).map_err(|_| bad())?;
        Ok(copy)
    }

    /// Writes it as `path`.
    ///
    /// # Errors
    ///
    /// `azworkspace-model-save-failed`.
    pub fn write(&self, path: &Path) -> Outcome<()> {
        let bad = || Words::new("azworkspace-model-save-failed").arg("path", path.display());
        let (dir, name) = path.parent().zip(path.file_name().and_then(std::ffi::OsStr::to_str)).ok_or_else(bad)?;
        let bytes = serde_json::to_vec(self).map_err(|_| bad())?;
        replace(dir, name, &bytes).map_err(|_| bad())
    }

    /// Puts the files into the home folder `dir`, which has no workspace yet; an empty one is put aside. `account` is the service and the name of the key
    /// of the account in the recovery file. The account and the workspace are written last: until then nothing looks as if it were back, and the same call
    /// goes on where one stopped. `is_wanted` is asked once more before the first file is written.
    ///
    /// # Errors
    ///
    /// `azworkspace-copy-not-empty` when there is a workspace, or this computer has the one of the same account in a folder of its own, the words of
    /// [`RecoveryFile::open`] for a wrong code, and `azworkspace-copy-failed` for a copy that was changed.
    pub fn unpack(&self, code: &str, account: (&str, &str), dir: &Path, now: u64, is_wanted: &dyn Fn() -> bool) -> Outcome<Unpacked> {
        if recovery::key_of(code)? != self.key {
            return Err(Words::new("azworkspace-recovery-other-code"));
        }
        let sealed = STANDARD.decode(&self.sealed).map_err(|_| failed("sealed"))?;
        let plain = recovery::unseal(code, &context(&self.key, self.made), &sealed)?;
        let Files { dir: from, recovery, files } = serde_json::from_slice(&plain).map_err(|_| failed("json"))?;
        let opened = recovery.open(code, account)?;
        if mark(&CopyKey::of(&opened.account)?, self) != self.mark {
            return Err(failed("changed"));
        }
        let not_empty = || Words::new("azworkspace-copy-not-empty").arg("path", dir.display());
        // Two workspaces of one account on one computer: nobody would know which one is the newer.
        if let Some(there) = AccountsHere::load(dir).get(&recovery.account).filter(|known| known.is_apart) {
            return Err(Words::new("azworkspace-copy-not-empty").arg("path", there.dir_in(dir).display()));
        }
        let bad = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
        // One that an earlier try left is this one.
        if recovery::load(dir).map_err(|_| not_empty())?.is_some_and(|there| there != recovery) {
            return Err(not_empty());
        }
        if !is_wanted() {
            return Ok(Unpacked::NotWanted);
        }
        let workspace = dir.join(crate::admin_model::FILE);
        if workspace.exists() {
            let there = crate::admin_model::look(dir, &crate::limits::Limits::default()).map_err(|_| not_empty())?;
            if !there.is_empty() || !there.pages.list.is_empty() {
                return Err(not_empty());
            }
            let aside = fs::read(&workspace).map_err(|_| bad())?;
            replace(dir, &format!("workspace-until-{now}.json"), &aside).map_err(|_| bad())?;
        }
        let bytes_of = |name: &str, text: &str| -> Outcome<Vec<u8>> {
            let bytes = STANDARD.decode(text).map_err(|_| failed("file"))?;
            Ok(if name == STORES { moved(&bytes, &from, dir) } else { bytes })
        };
        let files = files.iter().filter(|(name, _)| is_name(name)).map(|(name, text)| Ok((name.as_str(), bytes_of(name, text)?))).collect::<Outcome<Vec<_>>>()?;
        let (stores, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|(name, _)| name.starts_with("ci/"));
        // AzCI was here before: its list and its files belong together, and nothing of them is written over.
        let ci = dir.join("ci");
        let has_own = has_other(&ci, &stores);
        let mut left = Vec::new();
        for (name, bytes) in &stores {
            let below = name.strip_prefix("ci/").unwrap_or(name);
            if has_own {
                left.push((*name).to_string());
            } else {
                replace(&ci, below, bytes).map_err(|_| bad())?;
            }
        }
        // In this order: the account, then the workspace.
        let (last, first): (Vec<_>, Vec<_>) = others.into_iter().partition(|(name, _)| [crate::account::ACCOUNT_FILE, crate::admin_model::FILE].contains(name));
        for (name, bytes) in &first {
            replace(dir, name, bytes).map_err(|_| bad())?;
        }
        recovery::save(dir, &recovery)?;
        for (name, bytes) in &last {
            replace(dir, name, bytes).map_err(|_| bad())?;
        }
        Ok(Unpacked::There(left))
    }
}

/// Whether there is a list or a store of secrets in the folder `ci` that is not one of `ours`.
fn has_other(ci: &Path, ours: &[(&str, Vec<u8>)]) -> bool {
    fs::read_dir(ci).into_iter().flatten().flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_store = name == "stores.json" || name.ends_with(".db") || name.ends_with(".db-wal");
        let name = format!("ci/{name}");
        is_store && !ours.iter().any(|(one, bytes)| *one == name && fs::read(entry.path()).is_ok_and(|there| there == *bytes))
    })
}

/// The list `bytes` with the paths of the folder `to` in place of those of `from`: another computer has another home folder.
fn moved(bytes: &[u8], from: &str, to: &Path) -> Vec<u8> {
    let quoted = |path: &str| serde_json::to_string(path).unwrap_or_default().trim_matches('"').to_string();
    let (from, to) = (quoted(from), quoted(&to.display().to_string()));
    match std::str::from_utf8(bytes) {
        // The two ways to write what follows the folder, as they stand in the list.
        Ok(text) if !from.is_empty() => ["/", "\\\\"].iter().fold(text.to_string(), |text, sign| text.replace(&format!("\"{from}{sign}"), &format!("\"{to}{sign}"))).into_bytes(),
        _ => bytes.to_vec(),
    }
}

/// What the files are bound to: the code, and the day.
fn context(key: &str, made: u64) -> Vec<u8> {
    format!("azlin-workspace-copy-v1\n{key}\n{made}").into_bytes()
}

fn mark(copies: &CopyKey, copy: &CopyFile) -> String {
    blake3_keyed(copies.bytes(), &copy.said()).iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
#[path = "recovery_copy_test.rs"]
mod tests;
