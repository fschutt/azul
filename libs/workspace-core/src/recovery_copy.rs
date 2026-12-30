//! A copy of the workspace in one file: with the recovery code ([`crate::recovery`]) it brings everything back on a computer that has nothing.
//!
//! It holds the recovery file and the files of the workspace, sealed together to the key of that code. Whoever finds it reads nothing without the code,
//! not even the names of the keys. The code opens a copy of its own account only, and only one that a program with the key of that account made: a file
//! that somebody else made, or changed, is refused.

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
use zeroize::Zeroizing;

use crate::{
    accounts_here::AccountsHere,
    admin_model::replace,
    record::{Header, Kind, SUITE_PLAIN},
    recovery::{self, CopyKey, RecoveryFile},
    words::{Outcome, Words},
};

/// How the name of a file begins that was here before a copy came back.
pub const KEPT: &str = "kept-until-";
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
/// The store that AzCI makes by itself: the list does not have to name it.
const OWN_STORE: &str = "secrets.sqlite.db";
/// What a database has not taken in yet lies beside it.
const WAL: &str = "-wal";
/// The orders of servers and of domains, for which somebody pays, and the list of a workspace that several people share: no copy comes to a folder
/// where one of them is still needed ([`needed`]).
static STAYS: [&str; 5] = [crate::team_file::FILE, "vm-orders.json", KEY_THAT_WAITS, "registrar-cloudflare.json", "registrar-epik.json"];
/// The key that was made for the next server, and where that server is made.
const KEY_THAT_WAITS: &str = "vm-pending-key.json";
/// How often the files are read anew when somebody writes them at the same time.
const MOST_READS: usize = 5;

/// What a file of [`STAYS`] still stands for on a computer where a copy is to come back.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Needed {
    /// Several people share the workspace that is here.
    Shared,
    /// A server or a domain that somebody may have to pay for, or a list that cannot be read: nobody knows what is in it.
    Order,
    /// A server that is being made at a provider has this key.
    Key,
    /// All of it is over: every order was refused or its server is deleted, or the key waits for no server.
    No,
}

fn needed(name: &str, bytes: &[u8]) -> Needed {
    let order = |is_open: Option<bool>| if is_open == Some(false) { Needed::No } else { Needed::Order };
    match name {
        crate::team_file::FILE => Needed::Shared,
        KEY_THAT_WAITS => match serde_json::from_slice::<serde_json::Value>(bytes) {
            Ok(note) if note["at"] == "nowhere" => Needed::No,
            Ok(_) | Err(_) => Needed::Key,
        },
        "vm-orders.json" => order(serde_json::from_slice::<crate::vm::ordered::VmJournalFile>(bytes).ok().map(|file| file.intents.iter().any(|order| order.state.bills()))),
        _ => order(serde_json::from_slice::<crate::registrar::JournalFile>(bytes).ok().map(|file| file.intents.iter().any(|order| order.state.open()))),
    }
}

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

/// The files of stores of secrets below `from` that the list `list` names, by their names in the folder `ci`.
fn stores_of(list: &[u8], from: &str) -> Vec<String> {
    fn texts<'a>(value: &'a serde_json::Value, all: &mut Vec<&'a str>) {
        match value {
            serde_json::Value::String(text) => all.push(text),
            serde_json::Value::Array(list) => list.iter().for_each(|one| texts(one, all)),
            serde_json::Value::Object(members) => members.values().for_each(|one| texts(one, all)),
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
        }
    }
    let Ok(list) = serde_json::from_slice(list) else { return Vec::new() };
    let mut all = Vec::new();
    texts(&list, &mut all);
    // The two ways to write what follows the folder.
    let below = |text: &str| ["/ci/", "\\ci\\"].iter().find_map(|sign| text.strip_prefix(from)?.strip_prefix(sign)).map(str::to_string);
    all.into_iter().filter_map(below).collect()
}

/// Whether a copy whose list names the stores `stores` writes a file with this name: below `ci/` the list, the store that AzCI makes by itself, those of
/// the list, and what lies beside each.
fn is_written(name: &str, stores: &[String]) -> bool {
    let is_store = |below: &str| below == OWN_STORE || stores.iter().any(|store| store == below);
    is_name(name) && name.strip_prefix("ci/").is_none_or(|below| name == STORES || is_store(below) || below.strip_suffix(WAL).is_some_and(is_store))
}

/// The files with a name that a copy of a workspace in the folder `from` does not write.
fn strange(files: &BTreeMap<String, String>, from: &str) -> Vec<String> {
    let stores = files.get(STORES).and_then(|text| STANDARD.decode(text).ok()).map(|list| stores_of(&list, from)).unwrap_or_default();
    files.keys().filter(|name| !is_written(name, &stores)).cloned().collect()
}

/// What the person has to know of a copy whose files are back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Back {
    /// The secrets of the copy that were left out: AzCI has its own on this computer.
    pub stays: Vec<String>,
    /// The files that were here before and were not the same: they lie beside those of the copy under these names.
    pub aside: Vec<String>,
}

/// Whose workspace a copy is of.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shared {
    /// One person looks after it.
    No,
    /// Several people share it. The copy comes back as the workspace of the person who made it alone: the way to the others is bound to the computer.
    Yes,
}

/// What became of the files of a copy.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unpacked {
    /// They are in the folder.
    There(Back),
    /// Nobody waited for it any more, and nothing was written.
    NotWanted,
}

/// A copy, and what is not in it.
pub struct Made {
    pub copy: CopyFile,
    /// The names of the files that were left out: too big, or with a name that a copy does not write.
    pub without: Vec<String>,
    pub shared: Shared,
}

/// The workspace in `dir` as the one of the person here alone, when several people share it. The signed list says who he is there; from now on `account`
/// says it, or nobody could open what comes back.
///
/// # Errors
///
/// `azworkspace-team-ended` and `azworkspace-copy-not-in-yet` for somebody who is out of it, or not in it yet, `azworkspace-team-yourself-first` for the
/// one who shared it and is none of its people, `azworkspace-team-other-account` for another account of this computer, and the words of
/// [`crate::team_file::load`].
fn of_one_person(dir: &Path, account: &str) -> Outcome<Option<Vec<u8>>> {
    let Some(team) = crate::team_file::load(dir)? else { return Ok(None) };
    match team.standing {
        crate::team_file::Standing::In => {}
        crate::team_file::Standing::Closed | crate::team_file::Standing::Out => return Err(Words::new("azworkspace-team-ended")),
    }
    if !team.account.is_empty() && team.account != account {
        return Err(Words::new("azworkspace-team-other-account"));
    }
    if team.me().is_none() {
        return Err(Words::new("azworkspace-copy-not-in-yet"));
    }
    let mut workspace = crate::admin_model::look(dir, &crate::limits::Limits::default())?;
    // The account names one person. Somebody else with it (one who used this computer before) would be found first and be the one who is signed in.
    workspace.people.iter_mut().filter(|person| person.account.as_deref() == Some(account)).for_each(|person| person.account = None);
    let me = workspace.people.iter_mut().find(|person| person.member.as_deref() == Some(team.member.as_str()));
    let me = me.ok_or_else(|| Words::new("azworkspace-team-yourself-first"))?;
    me.account = Some(account.to_string());
    // It is a workspace of this person alone, and the owner of the shared one cannot sign in to it: without an owner nobody could change anything there.
    me.role = crate::admin_model::Role::Owner;
    crate::team::nobody_is_in(&mut workspace);
    serde_json::to_vec_pretty(&workspace).map(Some).map_err(|_| failed("json"))
}

impl CopyFile {
    fn said(&self) -> Vec<u8> {
        format!("azlin-workspace-copy-v1\n{}\n{}\n{}", self.made, self.key, self.sealed).into_bytes()
    }

    /// A copy of the workspace in `dir`. `others` are files of the stores of secrets, by their names below `ci/`.
    ///
    /// # Errors
    ///
    /// `azworkspace-copy-no-workspace` for a folder without one, `azworkspace-model-not-read` for a file that cannot be read, `azworkspace-team-ended`,
    /// `azworkspace-team-yourself-first`, `azworkspace-copy-not-in-yet` and `azworkspace-team-other-account` for a shared workspace where the account is nobody,
    /// `azworkspace-copy-moves` when the files change all the time, and `azworkspace-copy-failed` with a reason.
    pub fn make(dir: &Path, recovery: RecoveryFile, copies: &CopyKey, others: &[String], rng: &mut dyn Rng, now: u64) -> Outcome<Made> {
        let names = || FILES.iter().map(|name| (*name).to_string()).chain(self::others(dir)).chain(others.iter().map(|name| format!("ci/{name}"))).collect::<Vec<_>>();
        let (mut files, mut without) = unmoved(MOST_READS, &|| stamps(dir, &names()), &|| read_all(dir, names()))?;
        if !files.contains_key(crate::admin_model::FILE) {
            return Err(Words::new("azworkspace-copy-no-workspace"));
        }
        let shared = match of_one_person(dir, &recovery.account)? {
            Some(workspace) => {
                files.insert(crate::admin_model::FILE.to_string(), STANDARD.encode(workspace));
                Shared::Yes
            }
            None => Shared::No,
        };
        let from = dir.display().to_string();
        for name in strange(&files, &from) {
            files.remove(&name);
            without.push(name);
        }
        Ok(Made { copy: CopyFile::sealed(&Files { dir: from, recovery, files }, copies, rng, now)?, without, shared })
    }

    fn sealed(files: &Files, copies: &CopyKey, rng: &mut dyn Rng, now: u64) -> Outcome<CopyFile> {
        let key = files.recovery.key.clone();
        let plain = Zeroizing::new(serde_json::to_vec(files).map_err(|_| failed("json"))?);
        let to = KemPublic { suite: SUITE_STRONG_1024, bytes: STANDARD.decode(&key).map_err(|_| failed("key"))? };
        let sealed = seal::seal_to(&Policy::default(), &to, context(&key, now).as_slice(), &plain, rng).map_err(|e| failed(e.code()))?;
        let mut copy = CopyFile { header: Header::plain(Kind::File, VERSION), made: now, key, sealed: STANDARD.encode(sealed), mark: String::new() };
        copy.mark = mark(copies, &copy);
        Ok(copy)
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

    /// Puts the files into the home folder `dir`, which has no workspace yet. A file that is there and not the same is put aside before. `account` is
    /// the service and the name of the key of the account in the recovery file. The account and the workspace are written last: until then nothing looks
    /// as if it were back, and the same call goes on where one stopped. `is_wanted` is asked once more before the first file is written.
    ///
    /// # Errors
    ///
    /// `azworkspace-copy-not-empty` when there is a workspace with anything in it, or this computer has the one of the same account in a folder of its own,
    /// `azworkspace-copy-order-here` when an order of servers or domains is there, the words of [`RecoveryFile::open`] for a wrong code, and `azworkspace-copy-failed` for a copy that was changed.
    pub fn unpack(&self, code: &str, account: (&str, &str), dir: &Path, now: u64, is_wanted: &dyn Fn() -> bool) -> Outcome<Unpacked> {
        if recovery::key_of(code)? != self.key {
            return Err(Words::new("azworkspace-recovery-other-code"));
        }
        let sealed = STANDARD.decode(&self.sealed).map_err(|_| failed("sealed"))?;
        let plain = recovery::unseal(code, &context(&self.key, self.made), &sealed)?;
        let Files { dir: from, mut recovery, files } = serde_json::from_slice(&plain).map_err(|_| failed("json"))?;
        let opened = recovery.open(code, account)?;
        if mark(&CopyKey::of(&opened.account)?, self) != self.mark {
            return Err(failed("changed"));
        }
        if !strange(&files, &from).is_empty() {
            return Err(failed("name"));
        }
        let bytes_of = |name: &str, text: &str| -> Outcome<Vec<u8>> {
            let bytes = STANDARD.decode(text).map_err(|_| failed("file"))?;
            Ok(if name == STORES { moved(&bytes, &from, dir) } else { bytes })
        };
        let files = files.iter().map(|(name, text)| Ok((name.as_str(), bytes_of(name, text)?))).collect::<Outcome<Vec<_>>>()?;
        let not_empty = || Words::new("azworkspace-copy-not-empty").arg("path", dir.display());
        // Two workspaces of one account on one computer: nobody would know which one is the newer.
        if let Some(there) = AccountsHere::load(dir).get(&recovery.account).filter(|known| known.is_apart) {
            return Err(Words::new("azworkspace-copy-not-empty").arg("path", there.dir_in(dir).display()));
        }
        let bad = || Words::new("azworkspace-model-save-failed").arg("path", dir.display());
        // One that an earlier try left is of the same code and day. The keys that it got since then stay in it.
        let head = |file: &RecoveryFile| RecoveryFile { kept: Vec::new(), backed_up: Vec::new(), ..file.clone() };
        if let Some(there) = recovery::load(dir).map_err(|_| not_empty())? {
            if head(&there) != head(&recovery) {
                return Err(not_empty());
            }
            let newer = there.kept.iter().map(|kept| (kept.service.as_str(), kept.name.as_str())).collect::<Vec<_>>();
            recovery.kept.retain(|kept| !newer.contains(&(kept.service.as_str(), kept.name.as_str())));
            recovery.kept.extend(there.kept);
        }
        // One that was damaged lies beside it under another name: that is what a copy is for.
        let is_there = dir.join(crate::admin_model::FILE).exists();
        if is_there && !crate::admin_model::look(dir, &crate::limits::Limits::default()).map_err(|_| not_empty())?.has_nothing() {
            return Err(not_empty());
        }
        // Each file that is there and not the one of the copy, with what is in it.
        let mut others_there = Vec::new();
        for name in files.iter().map(|(name, _)| *name).chain(STAYS).filter(|name| !name.starts_with("ci/")) {
            let there = match fs::read(dir.join(name)) {
                Ok(there) => there,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Err(not_empty()),
            };
            if files.iter().any(|(one, bytes)| *one == name && *bytes == there) {
                continue;
            }
            let here = |key: &str| Err(Words::new(key).arg("path", dir.join(name).display()));
            let need = if STAYS.contains(&name) { needed(name, &there) } else { Needed::No };
            match need {
                Needed::Shared => return Err(not_empty()),
                Needed::Order => return here("azworkspace-copy-order-here"),
                Needed::Key => return here("azworkspace-copy-key-here"),
                Needed::No => others_there.push((name, there)),
            }
        }
        if !is_wanted() {
            return Ok(Unpacked::NotWanted);
        }
        // Its removal was cut off on this computer: the next start would go on with it, in these files.
        let mut here = AccountsHere::load(dir);
        if here.going().any(|known| known.id() == recovery.account) {
            here.forget(&recovery.account);
            here.save(dir, &crate::limits::Limits::default())?;
        }
        let mut back = Back::default();
        for (name, there) in &others_there {
            let aside = format!("{KEPT}{now}-{name}");
            replace(dir, &aside, there).map_err(|_| bad())?;
        }
        // A try before this one may have ended after it put something aside: those files are named too, or nobody hears of them.
        back.aside = aside_in(dir).map_err(|_| bad())?;
        let (stores, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|(name, _)| name.starts_with("ci/"));
        // AzCI was here before: its list and its files belong together, and nothing of them is written over.
        let ci = dir.join("ci");
        let has_own = has_other(&ci, &stores);
        for (name, bytes) in &stores {
            let below = name.strip_prefix("ci/").unwrap_or(name);
            if has_own {
                back.stays.push((*name).to_string());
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
        Ok(Unpacked::There(back))
    }
}

/// The files in `dir` that were put aside for a copy.
fn aside_in(dir: &Path) -> std::io::Result<Vec<String>> {
    let mut names = Vec::new();
    for entry in fs::read_dir(dir)? {
        // One whose name is no text was not made here.
        names.extend(entry?.file_name().into_string().ok().filter(|name| name.starts_with(KEPT)));
    }
    names.sort();
    Ok(names)
}

/// Whether there is a list or a store of secrets in the folder `ci` that is not one of `ours`: the list, the store that AzCI makes by itself, and
/// each file that `ours` would write over or stand beside. AzCI keeps other databases there that have no secrets in them.
fn has_other(ci: &Path, ours: &[(&str, Vec<u8>)]) -> bool {
    let names = ours.iter().filter_map(|(name, _)| name.strip_prefix("ci/")).chain([OWN_STORE, "stores.json"]);
    names.flat_map(|name| [name.to_string(), format!("{}{WAL}", name.strip_suffix(WAL).unwrap_or(name))]).any(|name| match fs::read(ci.join(&name)) {
        Ok(there) => !ours.iter().any(|(one, bytes)| one.strip_prefix("ci/") == Some(name.as_str()) && *bytes == there),
        // one that cannot be read is there
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    })
}

/// The files `names` of `dir`, each in base64, and the names of those that are left out: too big, or with a name that a copy does not write.
fn read_all(dir: &Path, names: Vec<String>) -> Outcome<(BTreeMap<String, String>, Vec<String>)> {
    let (mut files, mut without, mut total) = (BTreeMap::new(), Vec::new(), 0);
    for name in names {
        let path = dir.join(&name);
        let not_read = || Words::new("azworkspace-model-not-read").arg("path", path.display());
        let size = match fs::metadata(&path) {
            Ok(found) => found.len(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err(not_read()),
        };
        if size > MOST_OF_ONE || total + size > MOST_BYTES || !is_name(&name) {
            without.push(name);
            continue;
        }
        total += size;
        let bytes = fs::read(&path).map_err(|_| not_read())?;
        files.insert(name, STANDARD.encode(bytes));
    }
    Ok((files, without))
}

/// The length and the time of the last change of each file, `None` for one that is not there.
fn stamps(dir: &Path, names: &[String]) -> Outcome<Vec<Option<(u64, std::time::SystemTime)>>> {
    let stamp = |name: &String| {
        let path = dir.join(name);
        match fs::metadata(&path).and_then(|found| Ok((found.len(), found.modified()?))) {
            Ok(stamp) => Ok(Some(stamp)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(Words::new("azworkspace-model-not-read").arg("path", path.display())),
        }
    };
    names.iter().map(stamp).collect()
}

/// What `read` gives when `stamp` says the same before and after it. The store of the secrets is two files, the database and what it has not taken in
/// yet. Read one after the other while AzCI moves a secret from the second into the first, both would be without it.
fn unmoved<S: PartialEq, T>(most: usize, stamp: &dyn Fn() -> Outcome<S>, read: &dyn Fn() -> Outcome<T>) -> Outcome<T> {
    for _ in 0..most {
        let before = stamp()?;
        let found = read()?;
        if stamp()? == before {
            return Ok(found);
        }
    }
    Err(Words::new("azworkspace-copy-moves"))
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
