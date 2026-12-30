//! How a program finds its first server: by an `azlin://` text, or by a name in the DNS.

use std::fmt;

use azlin_cluster_map::{
    address::{SeedRecord, StorageAddress},
    names::LinkId,
    open::Anchors,
};

use crate::node::{id_of, NodeAt};

/// What [`ClientSettings`](crate::ClientSettings) needs to know of a storage: by what its map is believed, and whom to ask first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Way {
    pub anchors: Anchors,
    pub nodes: Vec<NodeAt>,
}

impl Way {
    /// By the text that a person has pasted or scanned. It does not name the storage, because an operator can have several under one
    /// root key. The first list does.
    #[must_use]
    pub fn by_text(address: &StorageAddress) -> Way {
        Way {
            anchors: Anchors {
                root: address.root(),
                cluster: None,
            },
            nodes: node(address.server(), address.key()),
        }
    }

    /// By the records of a name ([`look_up`]). The records only say where to ask. By what the answer is believed has to come from
    /// somewhere else: from the program itself, an invitation or the settings of a company.
    #[must_use]
    pub fn by_records(anchors: Anchors, records: &[SeedRecord]) -> Way {
        let nodes = records.iter().flat_map(|r| node(r.server(), r.key()));
        Way {
            anchors,
            nodes: nodes.collect(),
        }
    }
}

/// The two crates have one form for the name of a server's key, and a type each.
pub(crate) fn node(address: std::net::SocketAddr, key: LinkId) -> Vec<NodeAt> {
    let id = id_of(&key);
    id.map(|id| NodeAt { id, address }).into_iter().collect()
}

/// Why no server was found by its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRecords {
    /// The DNS did not answer for any of the names: this device is offline, for example.
    NoAnswer,
    /// It has answered, and no name has a record of a storage.
    NoStorage,
}

impl fmt::Display for NoRecords {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            NoRecords::NoAnswer => "the name of the storage could not be looked up",
            NoRecords::NoStorage => "this name has no storage",
        })
    }
}

impl std::error::Error for NoRecords {}

/// The servers of the first of these names that has any. A storage has a second name at another registrar for the day on which the
/// first one is gone.
///
/// `ask` gives the TXT records of a name, for example `|name| Dns::of_this_computer(None).txt(name)` of libs/dns. That one waits for
/// the network, so this belongs on a thread that may wait.
///
/// # Errors
/// No name has a server.
pub fn look_up<E>(
    names: &[&str],
    ask: impl Fn(&str) -> Result<Vec<String>, E>,
) -> Result<Vec<SeedRecord>, NoRecords> {
    let mut why = NoRecords::NoAnswer;
    for name in names {
        // The next name is at another provider, so it is asked also when this one got no answer.
        let Ok(texts) = ask(name) else { continue };
        let records = SeedRecord::read_all(&texts);
        if !records.is_empty() {
            return Ok(records);
        }
        why = NoRecords::NoStorage;
    }
    Err(why)
}

#[cfg(test)]
#[path = "way_test.rs"]
mod tests;
