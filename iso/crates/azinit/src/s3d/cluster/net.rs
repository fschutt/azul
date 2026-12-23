//! Which servers may talk to each other on the cluster port, and as whom. A server is known there by the id of its signing keys
//! (`mesh_id` in its signed `nodes` row, and in the signed map), and both ends of a link prove theirs ([`azlin_mesh`]). [`Nodes`] is the
//! list that holds now; a link asks it when it is made, and every request on the link asks it again.

use std::sync::{Arc, PoisonError, RwLock};

use azlin_mesh::{Id, Me};
use azlin_proto::keys::Seed;

/// The name of the network in the proofs: a proof for another program of the same owner is none here.
pub const NETWORK: &str = "azlin-storage";

/// Why this server can make no links at all.
#[derive(Debug, thiserror::Error)]
#[error("the links to the other servers: {0}")]
pub struct NoLinks(String);

/// The servers of the cluster now, by node: written again with every poll of the control plane.
#[derive(Debug, Default)]
pub struct Nodes(RwLock<Vec<(u64, Id)>>);

impl Nodes {
    /// Takes `nodes` as all there are. A server that is not among them any more is refused from the next request on.
    pub fn set(&self, nodes: Vec<(u64, Id)>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = nodes;
    }

    /// Whether a server with this id is one of them.
    #[must_use]
    pub fn has(&self, id: &Id) -> bool {
        let nodes = self.0.read().unwrap_or_else(PoisonError::into_inner);
        nodes.iter().any(|(_, of)| of == id)
    }

    /// The node with this id. None for a stranger, and for an id that two nodes have: then nobody can tell which of them it is.
    #[must_use]
    pub fn node_of(&self, id: &Id) -> Option<u64> {
        let nodes = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let mut named = nodes
            .iter()
            .filter(|(_, of)| of == id)
            .map(|(node, _)| *node);
        let first = named.next()?;
        named.all(|node| node == first).then_some(first)
    }

    /// The id of a node, to which it must prove itself when it is called. None for a node that has none or two, and for one that shares
    /// its id with another.
    #[must_use]
    pub fn id_of(&self, node: u64) -> Option<Id> {
        let id = {
            let nodes = self.0.read().unwrap_or_else(PoisonError::into_inner);
            let mut ids = nodes
                .iter()
                .filter(|(of, _)| *of == node)
                .map(|(_, id)| *id);
            let first = ids.next()?;
            ids.all(|id| id == first).then_some(first)?
        };
        (self.node_of(&id) == Some(node)).then_some(id)
    }
}

/// This server's part in the links: its keys, and the servers that it lets in and calls.
#[derive(Clone)]
pub struct Net {
    me: Arc<Me>,
    nodes: Arc<Nodes>,
}

impl Net {
    /// With the keys that come from this node's seed. The list starts empty: nobody gets in before [`Nodes::set`].
    ///
    /// # Errors
    ///
    /// The system gave no randomness, or the TLS library lacks what a link needs.
    pub fn new(seed: &Seed) -> Result<Net, NoLinks> {
        let nodes = Arc::new(Nodes::default());
        let members = {
            let nodes = Arc::clone(&nodes);
            Arc::new(move |network: &str, id: &Id| network == NETWORK && nodes.has(id))
        };
        let provider = Arc::new(super::tls::hybrid_provider());
        let me = Me::new(seed.mesh_keys(), provider, members).map_err(NoLinks)?;
        Ok(Net {
            me: Arc::new(me),
            nodes,
        })
    }

    #[must_use]
    pub fn me(&self) -> &Arc<Me> {
        &self.me
    }

    #[must_use]
    pub fn nodes(&self) -> &Nodes {
        &self.nodes
    }

    /// Whether the server with this id is another one of the cluster now: asked for every request.
    #[must_use]
    pub fn has(&self, id: &Id) -> bool {
        self.me.is_member(NETWORK, id)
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
