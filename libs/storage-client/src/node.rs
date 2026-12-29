//! Which storage server, and where it is.

use std::{fmt, net::SocketAddr};

/// Which storage server ("node"): the digest of its public signing keys. It comes from the signed
/// map or from an `azlin://` text, never from the server itself.
pub use azlin_mesh::Id as NodeId;

/// A node and an address at which it answers. A node with two addresses stands in a list twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeAt {
    pub id: NodeId,
    pub address: SocketAddr,
}

impl fmt::Display for NodeAt {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The first digits are enough for a person; the whole id is in `Debug`.
        let id = self.id.to_string();
        write!(out, "{} at {}", id.get(..12).unwrap_or(&id), self.address)
    }
}

/// The id that the protocol and the signed map write as 48 bytes. `text` is their hexadecimal form.
pub(crate) fn id_of(text: &impl fmt::Display) -> Option<NodeId> {
    NodeId::parse(&text.to_string())
}
