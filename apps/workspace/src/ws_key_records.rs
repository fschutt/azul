//! The SSH keys that are named beside the workspace.
//!
//! The file of the workspace names the key of each server. azproxy and azci have lists of their own on this computer, and those name keys too:
//! `~/.config/azproxy/proxies/example.org` has the line `key store:azlin-workspace-ssh-vps1-3f9a`. Example: Anna takes the server vps1 out of her workspace,
//! and the website example.org on it goes on. From then on only the list of azproxy names the key that opens vps1. Whoever looks for every key of a
//! person reads these lists as well.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use azproxy::{home::Home, sshkey};
use azul_storage::keyring_places::{account_key, AccountKey};

/// The folders of these lists. All accounts of this computer have the same ones. `None`: there is none on this computer, or in a sample run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Records {
    /// The home of azproxy: its proxies, the ones that were taken out, and the servers that AzWorkspace wrote down for it.
    pub(crate) azproxy: Option<PathBuf>,
    /// The store of azci, with its nodes.
    pub(crate) azci: Option<PathBuf>,
}

/// What the lists say.
#[must_use]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Named {
    /// The keys, as the workspace calls them: `azlin-workspace-ssh-vps1-3f9a`.
    pub(crate) keys: BTreeSet<String>,
    /// What could not be read, with the reason. A key that only such a file names is not among `keys`.
    pub(crate) unread: Vec<String>,
}

impl Named {
    /// The key that `reference` names, when it is an SSH key that AzWorkspace keeps, and no file and no key of another program.
    fn takes(&mut self, reference: &Path) {
        let name = sshkey::store_name(reference).filter(|name| matches!(account_key(name), Some((AccountKey::Ssh, _))));
        self.keys.extend(name.map(str::to_string));
    }
}

impl Records {
    /// The lists where the programs of this computer keep them. No folder is made.
    pub(crate) fn of_this_computer() -> Records {
        Records { azproxy: crate::ws_connect_real::AzproxyConnect::of_this_computer().home().map(|home| home.dir().to_path_buf()), azci: crate::ws_mesh_real::store_root() }
    }

    /// Reads every list. Blocking.
    pub(crate) fn named(&self) -> Named {
        let mut named = Named::default();
        if let Some(home) = self.azproxy.as_ref().map(Home::new) {
            for name in home.names() {
                match home.record(&name) {
                    Ok(record) => named.takes(&record.key),
                    Err(failure) => named.unread.push(format!("proxies/{name}: {}", failure.message)),
                }
            }
            for record in home.removed_records() {
                named.takes(&record.key);
            }
            for name in home.server_names() {
                match home.server(&name) {
                    Ok(server) => server.key.iter().for_each(|key| named.takes(&key.path())),
                    Err(failure) => named.unread.push(format!("servers/{name}: {}", failure.message)),
                }
            }
        }
        if let Some(root) = &self.azci {
            for name in azci::node::names(&azci::job::Store { root: root.clone() }) {
                // the file alone: `Node::load` also asks the ssh of this computer what it can do
                match std::fs::read_to_string(root.join("nodes").join(&name)) {
                    Ok(text) => match azci::node::Node::parse(&name, &text) {
                        Some(node) => named.takes(&node.key),
                        None => named.unread.push(format!("nodes/{name}: damaged")),
                    },
                    Err(error) => named.unread.push(format!("nodes/{name}: {error}")),
                }
            }
        }
        named
    }
}

#[cfg(test)]
#[path = "ws_key_records_test.rs"]
mod ws_key_records_test;
