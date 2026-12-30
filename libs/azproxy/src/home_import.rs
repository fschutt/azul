//! Taking over the folder of another azproxy home (`azproxy install` run with another `AZPROXY_HOME`, or on another computer):
//! the proxies, the networks, the places, the ids of the sites, the counters of the records, the signed server lists and the
//! confirmed host keys of these servers come into this home; the owner key and the control key go into the keyring. The folder it is
//! read from stays as it is.
//!
//! Everything is read and compared before anything is written (`plan`): a proxy or a network that this home has under the same name
//! and with other contents, a key that is not the one of the keyring, or a damaged file refuses the whole import.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::network::Network;
use azworkspace_core::{
    known::bytes_of,
    ssh::{known_host_name, pin, pinned_fingerprints, HostKey},
    ssh_keys::fingerprint_of_line,
};
use zeroize::Zeroizing;

use crate::{
    control::Seen,
    deploykey::owner::{ended, remember_ended, Ended},
    home::{valid_name, Home, NetworkNotes, ProxyRecord},
    keychain::Keychain,
    machines::networks_of,
    serverlist::{owner::{note_import, owner_text}, saved, Saved},
};

/// The most files of one folder that are read.
const FILES_MOST: usize = 1000;

/// The most bytes of one file that is copied (a proxy list with its signature is the longest).
const FILE_MAX: u64 = 256 * 1024;

/// The folders whose files are copied when this home has no file of that name: the ids of the sites, the places, the list of
/// the builds, the folder a site was deployed from.
static PLAIN: [&str; 4] = ["sites", "places", "builds", "folders"];

/// What came over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Imported {
    pub proxies: Vec<ProxyRecord>,
    pub networks: Vec<Network>,
    /// The key files that are in the keyring now, and still in the folder.
    pub key_files: Vec<PathBuf>,
}

/// The plain files of a folder, by name, at most [`FILES_MOST`]; a name that starts with a dot and a lock are left out.
fn files(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| Some((entry.file_name().into_string().ok()?, entry.path())))
        .filter(|(name, _)| !name.starts_with('.') && !name.ends_with(".lock"))
        .take(FILES_MOST)
        .collect();
    found.sort();
    found
}

fn taken(what: &str, name: &str) -> Failure {
    Failure::new(exit::REFUSED, "name-taken", format!("this computer has another {what} {name:?} already: nothing was imported"))
}

/// The text of a key file: a file of its own, which nobody else can read.
fn key_text(file: &Path) -> Result<Zeroizing<String>, Failure> {
    // a link leaves the key where it is: nobody could say later that it was deleted
    if !fs::symlink_metadata(file).is_ok_and(|kind| kind.is_file()) {
        return Err(Failure::config("key-file-link", format!("{} is a link: take the key file itself", file.display())));
    }
    crate::keychain::read_text(file)
}

/// A file of this home that the import writes, with its text.
struct Write {
    /// The folder in the home.
    folder: PathBuf,
    name: String,
    bytes: Vec<u8>,
}

/// All that an import does, read and checked, before the first byte is written.
struct Planned {
    done: Imported,
    owner: Option<Zeroizing<String>>,
    control: Option<Zeroizing<String>>,
    files: Vec<Write>,
    /// The networks whose server list comes over, and the home that it comes from.
    lists: Vec<String>,
    from: Home,
    /// The counters of the records: the file name with the higher numbers of both homes.
    counters: Vec<(String, Seen)>,
    /// The confirmed host keys of the servers that come over and have none here.
    hosts: Vec<HostKey>,
    /// Records of this home under another name that are a proxy of the folder: the server was found by itself before, and called as
    /// the server is. The name of the folder is the one that the networks use.
    renamed: Vec<String>,
    /// The deploy keys that were ended there. Both lists are joined, so that neither computer signs one of them again.
    ended: Vec<Ended>,
}

/// The host keys that `from` confirmed for the servers of `records` and `to` has none for: one line for each key, with the name of that
/// one server. Any other line stays where it is, so that no pattern, no second name and no certificate authority comes over.
fn host_keys(from: &Home, to: &Home, records: &[ProxyRecord]) -> Result<Vec<HostKey>, Failure> {
    let file = from.known_hosts();
    let bytes = bytes_of(&file, FILE_MAX).or_empty(Vec::new()).map_err(|why| Failure::new(exit::CONFIG, "known-hosts", format!("{}: {why}", file.display())))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut keys: Vec<HostKey> = Vec::new();
    for record in records {
        let Some((_, host)) = record.login.split_once('@') else { continue };
        if !pinned_fingerprints(&to.known_hosts(), host, record.ssh_port).map_err(|words| crate::remote::failure_of(&words))?.is_empty() {
            continue;
        }
        let name = known_host_name(host, record.ssh_port);
        for line in text.lines() {
            let mut words = line.split_whitespace();
            let (Some(hosts), Some(algorithm), Some(blob)) = (words.next(), words.next(), words.next()) else { continue };
            if hosts != name {
                continue;
            }
            let line = format!("{name} {algorithm} {blob}");
            let Ok(fingerprint) = fingerprint_of_line(&line) else { continue };
            if !keys.iter().any(|key| key.line == line) {
                keys.push(HostKey { line, algorithm: algorithm.to_string(), fingerprint });
            }
        }
    }
    Ok(keys)
}

/// What this computer knows of a proxy stays: the way in that it uses, and where the pages of it come from.
fn keep_known(record: &mut ProxyRecord, known: ProxyRecord) {
    (record.login, record.ssh_port, record.key) = (known.login, known.ssh_port, known.key);
    record.object = known.object.or(record.object.take());
    record.drive = known.drive.or(record.drive.take());
    record.publisher = known.publisher.or(record.publisher.take());
}

/// Reads the home in `folder` completely and compares it with `to` and the keyring. Nothing is written.
fn plan(folder: &Path, to: &Home, keychain: &Keychain) -> Result<Planned, Failure> {
    let dir = crate::fleet::home_in(folder).ok_or_else(|| Failure::new(exit::REFUSED, "no-home", format!("{} is not a folder of azproxy: it has no folder proxies", folder.display())))?;
    if dir.canonicalize().ok().is_some_and(|dir| to.dir().canonicalize().ok() == Some(dir)) {
        return Err(Failure::new(exit::REFUSED, "same-home", "this is the folder that is in use already"));
    }
    let from = Home::new(&dir);
    let mut done = Imported::default();
    for name in from.names() {
        let mut record = from.record(&name)?;
        if let Ok(known) = to.record(&name) {
            if known.bridge_public != record.bridge_public {
                return Err(taken("proxy", &name));
            }
            keep_known(&mut record, known);
        }
        done.proxies.push(record);
    }
    let mut renamed = Vec::new();
    for there in to.names() {
        if done.proxies.iter().any(|record| record.name == there) {
            continue;
        }
        let known = to.record(&there)?;
        if let Some(record) = done.proxies.iter_mut().find(|record| record.bridge_public == known.bridge_public) {
            if !networks_of(to, &there)?.is_empty() {
                return Err(Failure::new(exit::REFUSED, "name-taken", format!("the proxy {} of the folder is called {there:?} here, in a network: nothing was imported", record.name)));
            }
            keep_known(record, known);
            renamed.push(there);
        }
    }
    for name in from.network_names() {
        let network = from.network(&name)?;
        if to.network(&name).is_ok_and(|known| known.members.iter().any(|member| !network.members.contains(member))) {
            return Err(taken("network", &name));
        }
        done.networks.push(network);
    }
    // both keys are compared before one of them is kept
    let (mut owner, mut control) = (None, None);
    if fs::symlink_metadata(from.owner_key_file()).is_ok() {
        let text = key_text(&from.owner_key_file())?;
        owner = keychain.new_owner_key(&text)?.map(|_| text);
        done.key_files.push(from.owner_key_file());
    }
    if fs::symlink_metadata(from.control_key_file()).is_ok() {
        let text = key_text(&from.control_key_file())?;
        control = keychain.is_new_control_key(&text)?.then_some(text);
        done.key_files.push(from.control_key_file());
    }
    let mut found = Vec::new();
    for sub in PLAIN {
        for (name, file) in files(&dir.join(sub)) {
            // a page as a file can be large, and is made again by the next deploy
            if !name.ends_with(".sdt") && !to.dir().join(sub).join(&name).exists() {
                found.push(Write { folder: sub.into(), name, bytes: perm::read_capped(&file, FILE_MAX)? });
            }
        }
    }
    let mut counters = Vec::new();
    for (name, file) in files(&dir.join("issued")) {
        // a record with a number that a proxy has seen is refused by it: the higher counter of both homes counts
        let (theirs, mut mine) = (Seen::load_file(&file)?, Seen::load_file(&to.dir().join("issued").join(&name))?);
        mine.raise(&theirs);
        counters.push((name, mine));
    }
    // A list is read with the key beside it. One that another key signed is of no use here.
    let (their_owner, my_owner) = (owner_text(&from), owner_text(to));
    let is_one_owner = my_owner.is_none() || my_owner == their_owner;
    if let (Some((name, bytes)), None) = (their_owner, my_owner) {
        found.push(Write { folder: "lists".into(), name: name.to_string(), bytes });
    }
    let mut lists = Vec::new();
    for network in done.networks.iter().filter(|_| is_one_owner) {
        let (theirs, mine) = (saved(&from, &network.name)?, saved(to, &network.name)?);
        // The notes go by the id of the network, so the ones of two networks with one name lie apart.
        if let Saved::List(list) = &theirs {
            found.extend(notes(&from.notes_of(&list.origin), &from, to)?);
        }
        let newer = match (theirs, mine) {
            // Of two networks with one name that were founded at different times neither is the newer one: the one of this computer stays.
            (Saved::List(theirs), Saved::List(mine)) => theirs.origin == mine.origin && theirs.serial > mine.serial,
            (Saved::List(_), Saved::Nothing | Saved::Damaged(_)) => true,
            (Saved::Nothing | Saved::Damaged(_), _) => false,
        };
        if newer {
            let name = format!("{}.txt", network.name);
            let bytes = perm::read_capped(&dir.join("lists").join(&name), FILE_MAX)?;
            found.push(Write { folder: "lists".into(), name, bytes });
            lists.push(network.name.clone());
        }
    }
    let hosts = host_keys(&from, to, &done.proxies)?;
    // Read here too, so that a damaged list of either computer refuses the import before anything is written.
    let _mine = ended(to)?;
    let ended = ended(&from)?;
    Ok(Planned { done, owner, control, files: found, lists, from, counters, hosts, renamed, ended })
}

/// When a note about a site was signed, as it says itself.
fn issued(text: &[u8]) -> Option<u64> {
    String::from_utf8_lossy(text).lines().find_map(|line| line.strip_prefix("issued ")?.parse().ok())
}

/// The notes about one network that come over: the ones that `to` does not have, and of the ones about a site those that were signed later than the one here. Example:
/// the other computer took a site away from the network, and here is the older word that it is on it. The name in DNS and the servers that came stay as they are here.
fn notes(theirs: &NetworkNotes, from: &Home, to: &Home) -> Result<Vec<Write>, Failure> {
    let of_hosts = NetworkNotes::OF_HOSTS.iter().flat_map(|folder| files(&theirs.dir().join(folder)));
    let of_network = NetworkNotes::OF_NETWORK.iter().map(|name| ((*name).to_string(), theirs.dir().join(name))).filter(|(_, file)| file.is_file());
    let mut found = Vec::new();
    for (name, file) in of_hosts.chain(of_network) {
        let Some(folder) = file.parent().and_then(|folder| folder.strip_prefix(from.dir()).ok()).map(Path::to_path_buf) else { continue };
        let (bytes, mine) = (perm::read_capped(&file, FILE_MAX)?, to.dir().join(&folder).join(&name));
        let comes = !mine.exists() || {
            let mine = issued(&perm::read_capped(&mine, FILE_MAX)?);
            // One without a time that can be read stays: nobody knows what it said.
            issued(&bytes).zip(mine).is_some_and(|(theirs, mine)| theirs > mine)
        };
        if comes {
            found.push(Write { folder, name, bytes });
        }
    }
    Ok(found)
}

/// Brings the home in `folder` into `to`, and its keys into the keyring `keychain`.
///
/// # Errors
///
/// (2) a folder that is no azproxy home, a name that is another proxy or network here; (78) a file that is damaged, a key file that is
/// a link or open to others, or a key that is not the one the keyring holds; the keyring (1, 77), the disk (74). All of it is read and
/// compared before anything is written, the keys are kept first, and the same import again finishes one that was cut off.
pub fn import(folder: &Path, to: &Home, keychain: &Keychain) -> Result<Imported, Failure> {
    let plan = plan(folder, to, keychain)?;
    if let Some(text) = &plan.owner {
        keychain.import_owner_key(text)?;
    }
    if let Some(text) = &plan.control {
        keychain.import_control_key(text)?;
    }
    perm::make_private_dir(to.dir())?;
    remember_ended(to, &plan.ended)?;
    for record in &plan.done.proxies {
        to.save_record(record)?;
    }
    for name in &plan.renamed {
        to.retire_record(name, crate::clock::now())?;
    }
    for network in &plan.done.networks {
        to.save_network(network)?;
    }
    // A server that was taken out there may know the key of an ACME account that this computer has.
    for network in &plan.lists {
        note_import(to, &plan.from, network)?;
    }
    let _lock = to.lock()?;
    for file in &plan.files {
        let mut sub = to.dir().to_path_buf();
        for part in &file.folder {
            sub.push(part);
            perm::make_private_dir(&sub)?;
        }
        perm::write_file(&sub.join(&file.name), &file.bytes, 0o600, true)?;
    }
    for (name, counters) in &plan.counters {
        perm::make_private_dir(&to.dir().join("issued"))?;
        counters.save_file(&to.dir().join("issued").join(name))?;
    }
    for key in &plan.hosts {
        pin(&to.known_hosts(), key).map_err(|words| crate::remote::failure_of(&words))?;
    }
    debug_assert!(plan.done.proxies.iter().all(|record| valid_name(&record.name)));
    Ok(plan.done)
}

/// Deletes the key files that [`import`] put into the keyring. Each one is compared with the keyring once more: a file that is
/// not in it stays, and so does a link (the key would stay behind it).
///
/// # Errors
///
/// (78) a key that the keyring does not hold, a file that is a link; the keyring, the disk (74).
pub fn delete_key_files(key_files: &[PathBuf], keychain: &Keychain) -> Result<(), Failure> {
    for file in key_files.iter().filter(|file| fs::symlink_metadata(file).is_ok()) {
        let text = key_text(file)?;
        let kept = match file.file_name().and_then(|name| name.to_str()) {
            Some("owner.key") => keychain.new_owner_key(&text)?.is_none(),
            Some("control.key") => !keychain.is_new_control_key(&text)?,
            _ => continue,
        };
        if !kept {
            return Err(Failure::config("key-not-kept", format!("the keyring does not hold the key of {}: the file stays", file.display())));
        }
        fs::remove_file(file).map_err(|error| Failure::io(&file.display().to_string(), &error))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "home_import_test.rs"]
mod tests;
