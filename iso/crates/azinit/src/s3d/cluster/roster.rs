//! Which servers this node links to: the ones that the block's signed `nodes` rows name, and the servers of the signed map that no row
//! names. Read again with every poll of the control plane; a server that is in neither any more is refused from then on.

use azlin_mesh::Id;
use azlin_proto::control::Node;
use azlin_proto::placement::ClusterMap;

use super::Net;
use crate::s3d::control::Control;
use crate::s3d::placed::map_members;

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
    /// The nodes whose row names no id: nobody can link to them.
    without: Vec<u64>,
    own: OwnRow,
}

fn listed(rows: &[Node], map: Option<&ClusterMap>, me: i64, my_id: &Id) -> Listed {
    let mut listed = Listed {
        servers: Vec::new(),
        without: Vec::new(),
        own: OwnRow::NoRow,
    };
    for row in rows {
        // the database counts from one: a row below zero names no server
        let Ok(node) = u64::try_from(row.id) else {
            continue;
        };
        let id = Id::parse(&row.mesh_id);
        match id {
            Some(id) => listed.servers.push((node, id)),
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
    // a row says more than the map: what it lacks is not filled in from there
    let named = |node: u64| rows.iter().any(|row| u64::try_from(row.id) == Ok(node));
    let more = map.map(map_members).unwrap_or_default();
    listed
        .servers
        .extend(more.into_iter().filter(|(node, _)| !named(*node)));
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
}

impl Roster {
    /// Gives `net` the servers that hold now. Before anything was read of the control plane there is no list to give; from the first one on
    /// every reading counts, also one that names nobody.
    pub fn refresh(&mut self, control: &Control, net: &Net) {
        let state = control.get();
        let map = control.map().and_then(|map| map.current());
        let map = map.as_ref().map(|current| &current.map);
        if self.list != Given::Yes && !control.is_loaded() && map.is_none() {
            if self.list == Given::NotYet {
                log::warn!(target: "azlin::cluster", "nothing was read of the control plane yet, so no other server is let in or called");
                self.list = Given::Missing;
            }
            return;
        }
        self.list = Given::Yes;
        let now = listed(&state.snap.nodes, map, control.node_id, net.me().id());
        net.nodes().set(now.servers);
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
