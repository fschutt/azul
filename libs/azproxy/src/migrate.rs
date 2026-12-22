//! The move from the folder layout of the first version to the layout of sites.
//!
//! A proxy of the first version had one site and kept its files in the state folder itself (`place.txt`, `state/`,
//! `tls/`, `versions/` and the others). Now every site has a folder `sites/<host>/` with these files in it. When the
//! proxy starts and finds the old files, it moves them into the folder of the host that the old certificate names (an
//! exact name, the first one), or `localhost` when there was no certificate. The key of the proxy (`bridge.key`) stays
//! where it is.
//!
//! The move is one rename for each file or folder, so it can stop at any point and be run again: what is already in the
//! site folder is not touched, what is still in the old place is moved next time. A name that is in both places is left
//! where it is and said in the result.

use std::{fs, path::Path};

use azdrive_cli::tools::{exit::Failure, perm};

use crate::{
    certs::{bundle_cap, split_bundle},
    limits::Limits,
    store::Store,
    tls,
};

/// What the first version kept in the state folder, and a site keeps in its folder now. The certificate (`tls`) is the
/// last one: the host is read from it, so a move that stops before it is run again with the same host.
pub static OLD_ITEMS: [&str; 6] = ["place.txt", "drive.json", "state", "incoming", "versions", "tls"];

/// The host of a proxy that had no certificate: the only name it can have without one.
pub const NO_HOST: &str = "localhost";

/// What a move did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Migrated {
    /// The host of the site the files went to.
    pub host: String,
    /// The names that were moved.
    pub moved: Vec<String>,
    /// The names that were left where they were, because the site folder has one of that name already.
    pub left: Vec<String>,
}

/// Whether the state folder has files of the first version.
#[must_use]
pub fn has_old_layout(proxy: &Store) -> bool {
    OLD_ITEMS.iter().any(|name| proxy.root().join(name).exists())
}

/// The host of the old certificate: the first exact name of its leaf, or [`NO_HOST`].
fn host_of(proxy: &Store) -> String {
    let path = proxy.root().join("tls").join("bundle.pem");
    let limits = Limits::default();
    perm::read_capped(&path, bundle_cap(&limits) as u64 + 1)
        .ok()
        .and_then(|bytes| split_bundle(&bytes, &limits).ok())
        .and_then(|(chain, _)| tls::first_host(&chain))
        .unwrap_or_else(|| NO_HOST.to_string())
}

fn is_empty_dir(path: &Path) -> bool {
    path.is_dir() && fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

/// Whether `path` has no entry: an empty folder or none at all.
fn has_no_entry(path: &Path) -> bool {
    !path.exists() || is_empty_dir(path)
}

/// Whether the folder of a site holds nothing of a site: no place, no drive link, no certificate, no plan, no publisher, no live
/// version, no decoded version and no ACME account. What is left is what the proxy wrote about it (its status), and the empty folders.
fn holds_nothing(site: &Store) -> bool {
    let files = [site.place_file(), site.drive_file(), site.bundle_file(), site.current_file(), site.plan_file(), site.publisher_file()];
    site.root().is_dir() && files.iter().all(|file| !file.exists()) && has_no_entry(&site.versions_dir()) && has_no_entry(&site.acme_dir())
}

/// Undoes what the proxy did at every start before the count of the connections had its own file: the proxy wrote
/// `state/connections.txt` in its own folder, so a start saw a `state/` of the first version there and moved it into the site
/// [`NO_HOST`]. This drops that count (the proxy writes it again in [`Store::connections_file`]), the `state/` that is empty
/// then, and a site [`NO_HOST`] that [`holds_nothing`]. It also deletes the tokens of sites that were removed while the proxy did not run
/// ([`crate::acme_dns::forget_removed`]). Runs before [`run`]; a second call finds nothing. Returns one line for each
/// thing it dropped.
///
/// # Errors
///
/// An IO failure (74) for a file or folder that cannot be removed.
pub fn heal(proxy: &Store) -> Result<Vec<String>, Failure> {
    let io = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let mut said = Vec::new();
    let state = proxy.root().join("state");
    let counter = state.join(crate::store::CONNECTIONS_FILE);
    if counter.is_file() {
        fs::remove_file(&counter).map_err(|error| io(&counter, &error))?;
        said.push(format!("dropped {}: the count of the connections is in {} now", counter.display(), proxy.connections_file().display()));
    }
    if is_empty_dir(&state) {
        fs::remove_dir(&state).map_err(|error| io(&state, &error))?;
        said.push(format!("dropped the empty folder {}", state.display()));
    }
    let localhost = proxy.site(NO_HOST)?;
    if holds_nothing(&localhost) {
        fs::remove_dir_all(localhost.root()).map_err(|error| io(localhost.root(), &error))?;
        said.push(format!("dropped the site {NO_HOST}: an earlier start made it from the count of the connections, and it holds no site"));
    }
    said.extend(crate::acme_dns::forget_removed(proxy, true));
    Ok(said)
}

/// Moves the files of the first version into the folder of the site they belong to. `None` when there are none.
///
/// # Errors
///
/// An IO failure (74) for a folder that cannot be made or a name that cannot be moved.
pub fn run(proxy: &Store) -> Result<Option<Migrated>, Failure> {
    if !has_old_layout(proxy) {
        return Ok(None);
    }
    let host = host_of(proxy);
    let site = proxy.site(&host)?;
    perm::make_private_dir(&proxy.sites_dir())?;
    perm::make_private_dir(site.root())?;
    let (mut moved, mut left) = (Vec::new(), Vec::new());
    for name in OLD_ITEMS {
        let from = proxy.root().join(name);
        if !from.exists() {
            continue;
        }
        let to = site.root().join(name);
        if to.exists() {
            if is_empty_dir(&to) {
                fs::remove_dir(&to).map_err(|error| Failure::io(&to.display().to_string(), &error))?;
            } else {
                left.push(name.to_string());
                continue;
            }
        }
        fs::rename(&from, &to).map_err(|error| Failure::io(&from.display().to_string(), &error))?;
        moved.push(name.to_string());
    }
    Ok(Some(Migrated { host, moved, left }))
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod tests;
