//! Which servers this node links to: the ones that a signed `nodes` row names, of its own block and of the cluster's others, less the
//! ones that the signed map says were removed. The map takes servers out and puts none in. One that the others need for the majority
//! that changes the voters goes when that change is through ([`has_to_agree`]). Looked up again whenever the node takes in
//! another copy of the rows or of the map; a server that is not among them any more is refused from then on.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, SocketAddr};

use azlin_mesh::Id;
use azlin_proto::control::{ControlSnapshot, Node};
use azlin_proto::placement::ClusterMap;

use super::Net;
use crate::s3d::control::Control;
use crate::s3d::placed::map_removed;
use crate::s3d::raft::Voters;

/// What this node's own row says of its id. The others let it in by that id and by no other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnRow {
    /// The id that this node proves.
    Right,
    /// The id of other keys.
    Another,
    /// A row without an id.
    NoId,
    /// No row was read, or none names this node.
    NoRow,
}

/// What the rows and the map say.
#[derive(Debug, PartialEq, Eq)]
struct Listed {
    servers: Vec<(u64, Id)>,
    /// Who is at which address. One that is written as a name is not looked up; of two at one address the first counts.
    at: BTreeMap<IpAddr, Id>,
    /// The nodes whose row names no id: nobody can link to them.
    without: Vec<u64>,
    /// The removed ones that are still in, until the voters were changed.
    leaving: Vec<u64>,
    own: OwnRow,
}

/// Whether the change of the voters needs `node`, which the map removed. Raft changes them only with a majority of the old ones too, and
/// it speaks over the same links: where the ones that stay are no such majority, a server that was cut off at once would leave a group
/// that never decides anything again. A dead one is no loss here, it has no word to give.
///
/// A node that is new in the group lets it in too. It may be the one that takes the place, and the removed server the leader that has to
/// send it the log: refused there, the change would wait for ever. The log says who votes, and from then on that counts. The price: a new
/// node lets in a server that was removed long ago and still has its row, until a leader has sent it the log.
///
/// A node that lost its log lets no removed server in. That one may still stand for election with the voters of its time: this node would
/// vote for it and take over its old log, and what the group decided since the removal would be overwritten in the others too.
pub fn has_to_agree(node: u64, now: &Voters, stay: &BTreeSet<u64>) -> bool {
    match now {
        Voters::Are(sets) => sets
            .iter()
            .any(|set| set.contains(&node) && set.intersection(stay).count() * 2 <= set.len()),
        Voters::Newcomer => true,
        // nor on a node without a core. Both are asked again soon
        Voters::NotSaid | Voters::NoCore => false,
    }
}

fn listed(
    rows: &ControlSnapshot,
    map: Option<&ClusterMap>,
    voters: &Voters,
    me: i64,
    my_id: &Id,
) -> Listed {
    // also the ones without a vote in this map: a server that voted until now goes on voting for the change itself
    let stay: BTreeSet<u64> = map
        .map(|map| map.members().map(|s| u64::from(s.id)).collect())
        .unwrap_or_default();
    let mut listed = Listed {
        servers: Vec::new(),
        at: BTreeMap::new(),
        without: Vec::new(),
        leaving: Vec::new(),
        own: OwnRow::NoRow,
    };
    let rows: [&[Node]; 2] = [&rows.nodes, &rows.cluster_nodes];
    for row in rows.into_iter().flatten() {
        // the database counts from one: a row below zero names no server
        let Ok(node) = u64::try_from(row.id) else {
            continue;
        };
        if map.is_some_and(|map| map_removed(map, node)) {
            if !has_to_agree(node, voters, &stay) {
                continue;
            }
            listed.leaving.push(node);
        }
        let id = Id::parse(&row.mesh_id);
        match id {
            Some(id) => {
                listed.servers.push((node, id));
                if let Ok(at) = row.cluster_addr.parse::<SocketAddr>() {
                    listed.at.entry(at.ip().to_canonical()).or_insert(id);
                }
            }
            None => listed.without.push(node),
        }
        if row.id == me {
            listed.own = match id {
                Some(id) if id == *my_id => OwnRow::Right,
                Some(_) => OwnRow::Another,
                None => OwnRow::NoId,
            };
        }
    }
    listed
}

/// Whether the links have a list of this node's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Given {
    /// Not one yet: they let nobody in, and say that they do not know who is in.
    #[default]
    NotYet,
    /// Not one yet, and the log says so.
    Missing,
    Yes,
}

/// Keeps the list of the links, and tells once what is wrong with it.
#[derive(Debug, Default)]
pub struct Roster {
    /// Whether the links have a list already.
    list: Given,
    own: Option<OwnRow>,
    without: Vec<u64>,
    leaving: Vec<u64>,
}

impl Roster {
    /// Gives `net` the servers that hold now. Before the rows were read, from the control plane or this node's copy of it, there is no
    /// list to give; from the first one on every reading counts, also one that names nobody.
    pub fn refresh(&mut self, control: &Control, voters: &Voters, net: &Net) {
        let state = control.get();
        let map = control.map().and_then(|map| map.current());
        let map = map.as_ref().map(|current| &current.map);
        if self.list != Given::Yes && !control.is_loaded() {
            if self.list == Given::NotYet {
                log::warn!(target: "azlin::cluster", "the rows of the control plane were not read yet, so no other server is let in or called");
                self.list = Given::Missing;
            }
            return;
        }
        self.list = Given::Yes;
        let now = listed(&state.snap, map, voters, control.node_id, net.me().id());
        net.nodes().set(now.servers, now.at);
        if self.own != Some(now.own) {
            match now.own {
                OwnRow::Right | OwnRow::NoRow => {}
                OwnRow::Another => crate::event!(
                    log::Level::Error,
                    "cluster_identity",
                    "this node's row names another id for the links than its seed gives ({}): the other servers do not let it in",
                    net.me().id()
                ),
                OwnRow::NoId => crate::event!(
                    log::Level::Error,
                    "cluster_identity",
                    "this node's row names no id for the links (its seed gives {}): the other servers do not let it in",
                    net.me().id()
                ),
            }
            self.own = Some(now.own);
        }
        if self.leaving != now.leaving {
            if !now.leaving.is_empty() {
                log::warn!(target: "azlin::cluster", "servers {:?} were removed and are let in until Raft has voters that decide without them", now.leaving);
            }
            self.leaving = now.leaving;
        }
        if self.without != now.without {
            if !now.without.is_empty() {
                log::warn!(target: "azlin::cluster", "the rows of nodes {:?} name no id for the links: no requests to them and none from them", now.without);
            }
            self.without = now.without;
        }
    }
}

#[cfg(test)]
#[path = "roster_tests.rs"]
mod tests;
