//! Which servers may talk to each other on the cluster port, and as whom. A server is known there by the id of its signing keys
//! (`mesh_id` in its signed `nodes` row), and both ends of a link prove theirs ([`azlin_mesh`]). [`Nodes`] is the
//! list that holds now; a link asks it when it is made and whenever something comes or goes on it, and every request asks it again.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use azlin_mesh::door::{Begun, Door};
use azlin_mesh::me::{Members, NoMe};
use azlin_mesh::{Id, Me, Member, NetworkKind};
use azlin_proto::keys::Seed;
use azlin_regbase::KeyFault;

use crate::s3d::stored::ReceiptKey;

/// The name of the network in the proofs. The kind, [`NetworkKind::Storage`], keeps a proof for another program of the same owner from counting here.
pub const NETWORK: &str = "azlin-storage";

/// Why this server can make no links at all.
#[derive(Debug, thiserror::Error)]
pub enum NoLinks {
    #[error("the links to the other servers: {0}")]
    Me(#[from] NoMe),
    #[error("the keys that sign the receipts: {0}")]
    Receipts(#[from] KeyFault),
}

/// The servers of the cluster now, by node.
#[derive(Debug, Default)]
enum List {
    /// The control plane was not read yet: nobody gets in and nobody is called.
    #[default]
    NotRead,
    Is {
        nodes: Vec<(u64, Id)>,
        /// Who is at which address, as far as the rows name addresses and no names.
        at: BTreeMap<IpAddr, Id>,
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
    pub fn set(&self, nodes: Vec<(u64, Id)>, at: BTreeMap<IpAddr, Id>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = List::Is { nodes, at };
    }

    /// The server that the list has at this address: one that is let in, and nobody else.
    fn server_at(&self, address: IpAddr) -> Option<Id> {
        match &*self.0.read().unwrap_or_else(PoisonError::into_inner) {
            List::NotRead => None,
            List::Is { nodes, at } => {
                let id = at.get(&address)?;
                only_node(nodes, id).map(|_| *id)
            }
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

/// What came of the question who is in the cluster, when this server started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlPlane {
    Answered,
    /// The server goes on with its copy of the rows. Who was taken out meanwhile is in until the next look that succeeds.
    NotReached,
}

/// This server's part in the links: its keys, and the servers that it lets in and calls.
#[derive(Clone)]
pub struct Net {
    me: Arc<Me>,
    nodes: Arc<Nodes>,
    members: Members,
    receipts: Arc<ReceiptKey>,
    /// Where somebody stands who has not proved yet which server it is. There is none before [`Net::begin`].
    door: Arc<OnceLock<Door>>,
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
            Members::new(NetworkKind::Storage, move |network, id| {
                if network == NETWORK {
                    nodes.member(id)
                } else {
                    Member::No
                }
            })
        };
        let provider = Arc::new(super::tls::hybrid_provider());
        let me = Me::new(seed.mesh_keys(), provider, members.clone())?;
        Ok(Net {
            receipts: Arc::new(ReceiptKey::of(seed)?),
            me: Arc::new(me),
            nodes,
            members,
            door: Arc::default(),
        })
    }

    /// Opens the door. With this the server says that it has asked who is in the cluster now, or that nobody could be reached and it goes
    /// on with its copy of the rows: so after the first look at the control plane and after the first [`Nodes::set`], and not before. It
    /// is the control plane that is asked, not the other servers: `answered` says whether it did.
    pub fn begin(&self, answered: ControlPlane) {
        let nodes = Arc::clone(&self.nodes);
        let answered = match answered {
            ControlPlane::Answered => 1,
            ControlPlane::NotReached => 0,
        };
        let begun = Begun::by_itself(
            NETWORK,
            self.members.clone(),
            Arc::new(move |address| nodes.server_at(address)),
            1,
            answered,
        );
        self.door.get_or_init(|| Door::new(vec![begun]));
    }

    #[must_use]
    pub fn me(&self) -> &Arc<Me> {
        &self.me
    }

    /// What signs that this server has pieces of an object.
    #[must_use]
    pub fn receipts(&self) -> &Arc<ReceiptKey> {
        &self.receipts
    }

    /// None before [`Net::begin`]: then nobody is answered.
    #[must_use]
    pub fn door(&self) -> Option<&Door> {
        self.door.get()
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
