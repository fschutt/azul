//! Which servers may talk to each other on the cluster port, and as whom. A server is known there by the id of its signing keys
//! (`mesh_id` in its signed `nodes` row), and both ends of a link prove theirs ([`azlin_mesh`]). [`Nodes`] is the
//! list that holds now; a link asks it when it is made and whenever something comes or goes on it, and every request asks it again.

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::sync::{Arc, PoisonError, RwLock};

use azlin_mesh::door::{Begun, Door};
use azlin_mesh::me::NoMe;
use azlin_mesh::{Id, Me, Member};
use azlin_proto::keys::Seed;

/// The name of the network in the proofs: a proof for another program of the same owner is none here.
pub const NETWORK: &str = "azlin-storage";

/// Why this server can make no links at all.
#[derive(Debug, thiserror::Error)]
#[error("the links to the other servers: {0}")]
pub struct NoLinks(NoMe);

/// The servers of the cluster now, by node.
#[derive(Debug, Default)]
enum List {
    /// The control plane was not read yet: nobody gets in and nobody is called.
    #[default]
    NotRead,
    Is {
        nodes: Vec<(u64, Id)>,
        /// Where they are, as far as their rows name addresses and no names.
        at: BTreeSet<IpAddr>,
    },
}

/// The list that holds now: written again with every poll of the control plane.
#[derive(Debug, Default)]
pub struct Nodes(RwLock<List>);

/// What the list says of a node that this server wants to call.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// The node must prove this id.
    Is(Id),
    /// The list has no such node, or no id for it.
    NotListed,
    /// Two ids for one node, or one id for two nodes: nobody can tell who would answer.
    Unclear,
    /// There is no list yet.
    NotRead,
}

impl Nodes {
    /// Takes `nodes` as all there are. A server that is not among them any more is refused from then on. `at` are their addresses: who
    /// comes from another one gets in as well when it proves that it is one of them, but fewer such may stand at the door at once.
    pub fn set(&self, nodes: Vec<(u64, Id)>, at: BTreeSet<IpAddr>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = List::Is { nodes, at };
    }

    /// Whether one of them is at this address.
    fn is_at(&self, address: IpAddr) -> bool {
        match &*self.0.read().unwrap_or_else(PoisonError::into_inner) {
            List::NotRead => false,
            List::Is { at, .. } => at.contains(&address),
        }
    }

    /// Whether a server with this id is one of them, and one only: an id that two nodes have proves neither.
    pub fn member(&self, id: &Id) -> Member {
        match &*self.0.read().unwrap_or_else(PoisonError::into_inner) {
            List::NotRead => Member::NotKnown,
            List::Is { nodes, .. } => match only_node(nodes, id) {
                Some(_) => Member::Yes,
                None => Member::No,
            },
        }
    }

    /// The node with this id. None for a stranger, and for an id that two nodes have: then nobody can tell which of them it is.
    #[must_use]
    pub fn node_of(&self, id: &Id) -> Option<u64> {
        match &*self.0.read().unwrap_or_else(PoisonError::into_inner) {
            List::NotRead => None,
            List::Is { nodes, .. } => only_node(nodes, id),
        }
    }

    /// The id of a node, to which it must prove itself when it is called.
    pub fn id_of(&self, node: u64) -> Named {
        let list = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let nodes = match &*list {
            List::NotRead => return Named::NotRead,
            List::Is { nodes, .. } => nodes,
        };
        let mut ids = nodes.iter().filter(|(of, _)| *of == node);
        let Some((_, id)) = ids.next() else {
            return Named::NotListed;
        };
        if ids.all(|(_, other)| other == id) && only_node(nodes, id) == Some(node) {
            Named::Is(*id)
        } else {
            Named::Unclear
        }
    }
}

/// The node that `nodes` has under this id, when it is one and no more.
fn only_node(nodes: &[(u64, Id)], id: &Id) -> Option<u64> {
    let mut named = nodes.iter().filter(|(_, of)| of == id);
    let (first, _) = named.next()?;
    named.all(|(node, _)| node == first).then_some(*first)
}

/// This server's part in the links: its keys, and the servers that it lets in and calls.
#[derive(Clone)]
pub struct Net {
    me: Arc<Me>,
    nodes: Arc<Nodes>,
    /// Where somebody stands who has not proved yet which server it is.
    door: Door,
}

impl Net {
    /// With the keys that come from this node's seed. There is no list yet: nobody gets in before [`Nodes::set`].
    ///
    /// # Errors
    ///
    /// The system gave no randomness, or the TLS library lacks what a link needs.
    pub fn new(seed: &Seed) -> Result<Net, NoLinks> {
        let nodes = Arc::new(Nodes::default());
        let members = {
            let nodes = Arc::clone(&nodes);
            Arc::new(move |network: &str, id: &Id| {
                if network == NETWORK {
                    nodes.member(id)
                } else {
                    Member::No
                }
            })
        };
        let provider = Arc::new(super::tls::hybrid_provider());
        let me = Me::new(seed.mesh_keys(), provider, members).map_err(NoLinks)?;
        // The rows say who is in, not the other servers: none is asked for a list, and none gets in before the rows were read.
        let is_server = {
            let nodes = Arc::clone(&nodes);
            Arc::new(move |address| nodes.is_at(address))
        };
        let door = Door::new(vec![Begun::by_itself(NETWORK, is_server, 0, 0)]);
        Ok(Net {
            me: Arc::new(me),
            nodes,
            door,
        })
    }

    #[must_use]
    pub fn me(&self) -> &Arc<Me> {
        &self.me
    }

    #[must_use]
    pub const fn door(&self) -> &Door {
        &self.door
    }

    #[must_use]
    pub fn nodes(&self) -> &Nodes {
        &self.nodes
    }

    /// Whether the server with this id is another one of the cluster now: asked for every request.
    pub fn member(&self, id: &Id) -> Member {
        self.me.member(NETWORK, id)
    }
}

/// The id that a node with this seed has: what `azctl` writes into its row.
#[must_use]
pub fn id_of(seed: &Seed) -> Id {
    Id::of(&seed.mesh_keys().verify_keys())
}

#[cfg(test)]
#[path = "net_tests.rs"]
mod tests;
