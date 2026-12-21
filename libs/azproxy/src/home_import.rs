//! Taking over the folder of another azproxy home (`azproxy install` run with another `AZPROXY_HOME`, or on another computer):
//! the proxies, the networks, the places, the ids of the sites, the counters of the records, the signed server lists and the
//! confirmed host keys come into this home; the owner key and the control key go into the keyring. The folder it is read from
//! stays as it is.
//!
//! Everything is looked at before anything is written: a proxy or a network that this home has under the same name and with
//! other contents, or a key that is not the one of the keyring, refuses the whole import.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::network::Network;
use zeroize::Zeroizing;

use crate::{
    control::Seen,
    home::{valid_name, Home, ProxyRecord},
    keychain::Keychain,
    proxylist::saved,
    strict::MAX_BYTES,
};

/// The most files of one folder that are read.
const FILES_MOST: usize = 1000;

/// The most bytes of one file that is copied (a proxy list with its signature is the longest).
const FILE_MAX: u64 = 256 * 1024;

/// The folders whose files are copied when this home has no file of that name: the ids of the sites, the places, the list of
/// the builds, the folder a site was deployed from, the name in DNS.
static PLAIN: [&str; 6] = ["sites", "network-sites", "places", "builds", "folders", "dns"];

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

fn text_of(file: &Path) -> Result<Zeroizing<String>, Failure> {
    let bytes = perm::read_capped(file, MAX_BYTES as u64)?;
    String::from_utf8(bytes).map(Zeroizing::new).map_err(|_| Failure::config("not-text", format!("{} is not text", file.display())))
}

/// Brings the home in `folder` into `to`, and its keys into the keyring `keychain`.
///
/// # Errors
///
/// (2) a folder that is no azproxy home, a name that is another proxy or network here; (78) a file that is damaged, or a key
/// that is not the one the keyring holds; the keyring (1, 77), the disk (74). Nothing is written before all of it was read.
pub fn import(folder: &Path, to: &Home, keychain: &Keychain) -> Result<Imported, Failure> {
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
            // the way in that this computer uses already stays
            (record.login, record.ssh_port, record.key) = (known.login, known.ssh_port, known.key);
        }
        done.proxies.push(record);
    }
    for name in from.network_names() {
        let network = from.network(&name)?;
        if to.network(&name).is_ok_and(|known| known.members.iter().any(|member| !network.members.contains(member))) {
            return Err(taken("network", &name));
        }
        done.networks.push(network);
    }
    // the keys first: with another owner key in the keyring nothing else is of use
    for (file, control) in [(from.owner_key_file(), false), (from.control_key_file(), true)] {
        if file.is_file() {
            let text = text_of(&file)?;
            if control {
                keychain.import_control_key(&text)?;
            } else {
                keychain.import_owner_key(&text)?;
            }
            done.key_files.push(file);
        }
    }
    perm::make_private_dir(to.dir())?;
    for record in &done.proxies {
        to.save_record(record)?;
    }
    for network in &done.networks {
        to.save_network(network)?;
    }
    let _lock = to.lock()?;
    for sub in PLAIN {
        for (name, file) in files(&dir.join(sub)) {
            // a page as a file can be large, and is made again by the next deploy
            if name.ends_with(".sdt") || to.dir().join(sub).join(&name).exists() {
                continue;
            }
            perm::make_private_dir(&to.dir().join(sub))?;
            perm::write_file(&to.dir().join(sub).join(&name), &perm::read_capped(&file, FILE_MAX)?, 0o600, true)?;
        }
    }
    // a record with a number that a proxy has seen is refused by it: the higher counter of both homes counts
    for (name, file) in files(&dir.join("issued")) {
        let target = to.dir().join("issued").join(&name);
        let (theirs, mut mine) = (Seen::load_file(&file)?, Seen::load_file(&target)?);
        mine.raise(&theirs);
        perm::make_private_dir(&to.dir().join("issued"))?;
        mine.save_file(&target)?;
    }
    for network in &done.networks {
        let newer = match (saved(&from, &network.name)?, saved(to, &network.name)?) {
            (Some(theirs), Some(mine)) => theirs.serial > mine.serial,
            (theirs, _) => theirs.is_some(),
        };
        if newer {
            let name = format!("{}.txt", network.name);
            perm::make_private_dir(&to.dir().join("lists"))?;
            perm::write_file(&to.dir().join("lists").join(&name), &perm::read_capped(&dir.join("lists").join(&name), FILE_MAX)?, 0o600, true)?;
        }
    }
    let known = fs::read_to_string(to.known_hosts()).unwrap_or_default();
    if let Ok(theirs) = perm::read_capped(&from.known_hosts(), FILE_MAX) {
        let mut text = known.clone();
        for line in String::from_utf8_lossy(&theirs).lines().map(str::trim).filter(|line| !line.is_empty()) {
            // a host that has a confirmed key here keeps it
            let host = line.split_whitespace().next();
            if !known.lines().any(|have| have.split_whitespace().next() == host) {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(line);
                text.push('\n');
            }
        }
        if text != known {
            perm::write_file(&to.known_hosts(), text.as_bytes(), 0o600, true)?;
        }
    }
    debug_assert!(done.proxies.iter().all(|record| valid_name(&record.name)));
    Ok(done)
}

/// Deletes the key files that [`import`] put into the keyring. Each one is compared with the keyring once more: a file that is
/// not in it stays.
///
/// # Errors
///
/// (78) a key that the keyring does not hold; the keyring, the disk (74).
pub fn delete_key_files(key_files: &[PathBuf], keychain: &Keychain) -> Result<(), Failure> {
    for file in key_files.iter().filter(|file| file.is_file()) {
        let text = text_of(file)?;
        // the import of a key that is there already changes nothing, and says so when it is another one
        match file.file_name().and_then(|name| name.to_str()) {
            Some("owner.key") => keychain.import_owner_key(&text)?,
            Some("control.key") => keychain.import_control_key(&text)?,
            _ => continue,
        }
        fs::remove_file(file).map_err(|error| Failure::io(&file.display().to_string(), &error))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "home_import_test.rs"]
mod tests;
