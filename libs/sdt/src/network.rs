//! A network: a named set of the proxies of the owner. A page that is packaged for a network is sealed to the key of every
//! proxy of it and to the key of the owner, so each proxy opens the one file with its own key. There is no key that the
//! proxies share: the secret half of the key of a proxy stays on its server.
//!
//! ```text
//! <home>/networks/<name>                the network: its epoch and its members
//! <home>/network-sites/<name>@<host>    the id of the site of that host in that network
//! ```
//!
//! `<home>` is the folder of [`crate::proxy`]. A network is a text file, read strictly in the order it is written, with a
//! cap on its size:
//!
//! ```text
//! azproxy-network 1
//! epoch 0
//! member one
//! member two
//! ```
//!
//! The members are the names of proxy records of this computer, sorted, each once, at most [`MAX_MEMBERS`]: a file has 16
//! key slots and one is the owner's. The epoch is the epoch of the file key of every site of the network. It goes up when a
//! member is taken out ([`Network::remove`]), so that the next file of each site is sealed under a new file key and the
//! proxy that is out cannot read it. What that proxy already holds stays readable by it.
//!
//! The key slots of this version of the format are of suite 1 (X25519, not post-quantum). They stand for the proof of the
//! network and for the tests. The slot of the hardest suite comes before a page of the owner is packaged (CUT.md).

use std::{fs, path::Path};

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    package::MAX_FILE_PROXIES,
    prelude::MAX_SLOTS,
    proxy::{self, read_capped, valid_host, valid_name, Lines, NAME_MAX},
};

/// The first line of a network file.
pub const NETWORK_HEADER: &str = "azproxy-network 1";
/// The most proxies in one network. A file of a site is sealed for the proxies of its network, one key slot each, and a file has
/// [`MAX_SLOTS`] slots of which one is the owner's: a fleet of more proxies than this is more than one network (a proxy may be in
/// two), or its proxies follow a public link of the page.
pub const MAX_MEMBERS: usize = MAX_FILE_PROXIES;
/// The most networks this module lists.
pub const MAX_NETWORKS: usize = 256;

/// A set of proxies that get the same pages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub name: String,
    /// The epoch of the file key of the sites of the network.
    pub epoch: u32,
    /// The names of the proxies: sorted, each once.
    pub members: Vec<String>,
}

impl Network {
    /// A network with no member, at epoch 0.
    ///
    /// # Errors
    ///
    /// `sdt-name` for a name that cannot be one.
    pub fn new(name: &str) -> Result<Network> {
        if !valid_name(name) {
            return Err(SdtError::input("sdt-name", format!("{name:?} cannot name a network: use letters, digits, . _ - (at most {NAME_MAX}), not first a dot or a dash")));
        }
        Ok(Network { name: name.to_string(), epoch: 0, members: Vec::new() })
    }

    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{NETWORK_HEADER}\nepoch {}\n", self.epoch);
        for member in &self.members {
            text.push_str(&format!("member {member}\n"));
        }
        text
    }

    /// Adds a proxy. Gives `false` when it is a member already. The epoch stays: a member that joins changes no key.
    ///
    /// # Errors
    ///
    /// `sdt-name` for a name that cannot be a proxy, `sdt-network-full` for a network that has [`MAX_MEMBERS`] proxies.
    pub fn add(&mut self, proxy: &str) -> Result<bool> {
        if !valid_name(proxy) {
            return Err(SdtError::input("sdt-name", format!("{proxy:?} cannot name a proxy: use letters, digits, . _ - (at most {NAME_MAX}), not first a dot or a dash")));
        }
        match self.members.binary_search_by(|member| member.as_str().cmp(proxy)) {
            Ok(_) => Ok(false),
            Err(at) => {
                if self.members.len() >= MAX_MEMBERS {
                    return Err(SdtError::input("sdt-network-full", format!("the network {} has {MAX_MEMBERS} proxies, the most there can be: a file has {MAX_SLOTS} key slots and one is yours. Take one out first, or start a second network for the new proxy", self.name)));
                }
                self.members.insert(at, proxy.to_string());
                Ok(true)
            }
        }
    }

    /// Takes a proxy out and raises the epoch, so that the next file of each site is sealed under a new file key. Gives
    /// `false` when it was no member (nothing changes then).
    ///
    /// # Errors
    ///
    /// `sdt-network-epoch` for an epoch that cannot go higher.
    pub fn remove(&mut self, proxy: &str) -> Result<bool> {
        match self.members.binary_search_by(|member| member.as_str().cmp(proxy)) {
            Ok(at) => {
                let epoch = self.epoch.checked_add(1).ok_or_else(|| SdtError::input("sdt-network-epoch", format!("the epoch of the network {} cannot go higher", self.name)))?;
                self.members.remove(at);
                self.epoch = epoch;
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
}

/// Reads the text of the network `name`.
///
/// # Errors
///
/// `sdt-record` for a file that is not exactly the shape this module writes.
pub fn read_network(name: &str, text: &str) -> Result<Network> {
    let mut lines = Lines::new("a network", text, NETWORK_HEADER)?;
    let bad = |what: &str| SdtError::input("sdt-record", format!("the network {name:?} has a bad {what}"));
    let epoch: u32 = lines.line("epoch")?.parse().map_err(|_| bad("epoch"))?;
    let mut members: Vec<String> = Vec::new();
    while let Some(member) = lines.optional("member")? {
        if !valid_name(member) {
            return Err(bad("member name"));
        }
        if members.last().is_some_and(|last| last.as_str() >= member) {
            return Err(bad("list of members (they are sorted, each name once)"));
        }
        if members.len() == MAX_MEMBERS {
            return Err(SdtError::input("sdt-record", format!("the network {name:?} has more than {MAX_MEMBERS} members")));
        }
        members.push(member.to_string());
    }
    lines.end()?;
    Ok(Network { name: name.to_string(), epoch, members })
}

/// The network `name` of the computer whose folder is `home`.
///
/// # Errors
///
/// `sdt-no-network` for a name that is none or a network that was not made on this computer (the sentence says what to run),
/// `sdt-record` for a file that is damaged, `sdt-io` for the disk.
pub fn load_network(home: &Path, name: &str) -> Result<Network> {
    let unknown = || SdtError::input("sdt-no-network", format!("there is no network {name:?} on this computer. Make one: azproxy network create {name} PROXY..."));
    if !valid_name(name) {
        return Err(unknown());
    }
    let path = home.join("networks").join(name);
    if !path.is_file() {
        return Err(unknown());
    }
    read_network(name, &read_capped(&path)?)
}

/// The names of the networks made on this computer, sorted (at most [`MAX_NETWORKS`]).
#[must_use]
pub fn networks(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home.join("networks")).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_name(name)).collect();
    names.sort();
    names.truncate(MAX_NETWORKS);
    names
}

/// The id of the site `site` in the network `network`: made at the first page that is packaged for it and kept, so that
/// every version is of one site, and every proxy of the network takes them as one site. Every site has an id of its own.
///
/// # Errors
///
/// `sdt-name` for a network name that cannot be one, `sdt-site-name` for a site that is no host name or would not fit as a
/// file name, `sdt-site-file` for an id file that is damaged, `sdt-rng` when the random source fails, `sdt-io` for the disk.
pub fn network_site_id(home: &Path, network: &str, site: &str, rng: &mut dyn Rng) -> Result<[u8; 16]> {
    if !valid_name(network) {
        return Err(SdtError::input("sdt-name", format!("{network:?} cannot name a network")));
    }
    if !(valid_host(site) && site.len() + network.len() < 250) {
        return Err(SdtError::input(
            "sdt-site-name",
            format!("{site:?} is not a host name that fits: lower case letters, digits, - and . (for example pages.example.org), not more than {} characters with the name of the network", 249 - network.len()),
        ));
    }
    proxy::site_id_in(&home.join("network-sites"), &format!("{network}@{site}"), rng)
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
