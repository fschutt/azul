//! `azproxy package`: a folder of files as one `.sdt` file for a proxy, or for every proxy of a network. It is sealed
//! to the key of each of them (so each reads it with its own key and no key is shared), to the owner's key (so the owner
//! can read it back), and signed by the owner; the site id stays the same in every version, and the version rises with
//! every build. The file is made by `azlin_sdt::package::package`, which AzDrive's `Package as page` and `/deploy` call
//! too; this function finds the records, the site id and the owner's keys of this computer and hands them in.

use std::path::Path;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{package as sdt, Kind, Limits as SdtLimits, SdtError};
use azul_crypto::Rng;

use crate::home::Home;

/// Who a file is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recipients<'a> {
    /// One proxy of this computer: its public key and its site id (kept for the proxy and the site).
    Proxy(&'a str),
    /// Every proxy of a network of this computer, and the epoch of the network. The site is needed: its id is kept for the
    /// network and the site.
    Network(&'a str),
}

/// What to package and where the file goes.
pub struct Request<'a> {
    /// The folder with the files of the page.
    pub folder: &'a Path,
    /// The `.sdt` file to write (replaced when it is there).
    pub out: &'a Path,
    /// Who the file is for.
    pub to: Recipients<'a>,
    /// The site the file is for: for a proxy that has more than one, each has its own site id; for a network it is needed.
    pub site: Option<&'a str>,
    /// The version. `None`: the time now in seconds since 1970, which rises with every build.
    pub version: Option<u64>,
    /// The name of the page. `None`: the name of the folder.
    pub name: Option<&'a str>,
    /// The paths that look like secrets and are named on purpose.
    pub allow: Vec<String>,
    /// The size of a block as a power of two, from 18 to 22. `None`: 20, 1 MiB.
    pub block_log2: Option<u8>,
    /// Seconds since 1970 now.
    pub now: u64,
}

/// What was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    pub files: usize,
    pub bytes: u64,
    pub version: u64,
    /// How many proxies the file is sealed to.
    pub proxies: usize,
    /// The epoch of the file key: the epoch of the network, 0 for a proxy.
    pub epoch: u32,
    pub site_id: [u8; 16],
    pub root: [u8; 32],
    /// The public key that signed it: a link to the page ends with `#pk=` and these digits.
    pub publisher: [u8; 32],
    /// What was done on the way that the person should read (the owner key moved into the keyring).
    pub notes: Vec<String>,
}

/// The failure for an error of the container crate: what the person can change is a refusal (2), the disk is 74.
pub(crate) fn failure(error: &SdtError) -> Failure {
    let exit = if error.kind == Kind::Io { exit::IO } else { exit::REFUSED };
    Failure::new(exit, error.code, error.to_string())
}

/// Packages `request.folder` for the proxy. The record, the site id and the owner's keys are the ones of this
/// computer; the file is made by [`azlin_sdt::package::package`], which AzDrive calls too.
///
/// # Errors
///
/// A refusal (2) for a folder with a link in it, a file that looks like a secret and is not named, a cap that is
/// passed (the message names the setting) or an unknown proxy; (74) for the disk; (78) for a damaged key file.
pub fn package(home: &Home, request: &Request<'_>, limits: &SdtLimits, rng: &mut dyn Rng) -> Result<Packaged, Failure> {
    let (proxies, epoch, fallback_name) = recipients(home, request)?;
    let owner = home.owner_keys(true)?;
    let site_id = match request.to {
        Recipients::Proxy(name) => home.site_id(name, request.site, rng)?,
        Recipients::Network(name) => home.network_site_id(name, request.site.unwrap_or_default(), rng)?,
    };
    let generator = format!("azproxy {}", env!("CARGO_PKG_VERSION"));
    let asked = sdt::Request {
        folder: request.folder,
        out: request.out,
        proxies,
        epoch,
        site_id,
        version: request.version,
        name: request.name,
        fallback_name: &fallback_name,
        allow: request.allow.clone(),
        block_log2: request.block_log2,
        now: request.now,
        generator: &generator,
    };
    let count = asked.proxies.len();
    let made = sdt::package(&asked, &owner.keys, limits, rng).map_err(|error| failure(&error))?;
    Ok(Packaged { files: made.files, bytes: made.bytes, version: made.version, proxies: count, epoch, site_id: made.site_id, root: made.root, publisher: made.publisher, notes: owner.notes })
}

/// The public keys the file is sealed to, the epoch of its file key, and the name that stands in for a page with no name.
///
/// # Errors
///
/// A failure (2) for an unknown proxy or network, for a network that has no proxy, for a member that has no record on this
/// computer or has the key of another member; a usage failure (64) for a network and no site.
fn recipients(home: &Home, request: &Request<'_>) -> Result<(Vec<Vec<u8>>, u32, String), Failure> {
    match request.to {
        Recipients::Proxy(name) => Ok((vec![home.record(name)?.bridge_public], 0, name.to_string())),
        Recipients::Network(name) => {
            let network = home.network(name)?;
            if network.members.is_empty() {
                return Err(Failure::new(exit::REFUSED, "network-empty", format!("the network {name} has no proxy yet. Add one: azproxy network add {name} PROXY...")));
            }
            if request.site.is_none() {
                return Err(Failure::usage(format!("package: a network has many sites, so name the site: --site HOST (the network {name} keeps one id for each site)")));
            }
            let mut keys: Vec<Vec<u8>> = Vec::new();
            let mut names: Vec<&str> = Vec::new();
            for member in &network.members {
                let record = home.record(member).map_err(|_| Failure::new(exit::REFUSED, "network-member-missing", format!("the network {name} names the proxy {member}, and this computer has no record of it. Take it out: azproxy network remove {name} {member}")))?;
                if let Some(at) = keys.iter().position(|key| *key == record.bridge_public) {
                    return Err(Failure::new(exit::REFUSED, "network-same-key", format!("the proxies {} and {member} of the network {name} have the same key: they are one proxy. Take one of them out: azproxy network remove {name} {member}", names[at])));
                }
                keys.push(record.bridge_public);
                names.push(member);
            }
            Ok((keys, network.epoch, name.to_string()))
        }
    }
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
