//! The mark of a switch, in the database itself: one row that says which server became the primary, and with which epoch. A switch
//! writes it on the new primary, and the replication carries it to every server that follows.
//!
//! A proxy that was not told of a switch still has the topology of before. It looks at its servers once a second, finds the mark on one of
//! them and writes nothing from then on. The positions of the servers do not say this: an old primary that is started again, a replica with
//! a write of its own and a new primary look alike there. What a proxy cannot reach it cannot know: one that reaches the old primary and
//! none of the servers that have the mark goes on.

use std::{collections::BTreeMap, sync::Mutex, thread};

use super::{
    config::{valid_name, Kind, Node, Role, Topology},
    router::{held, mysql_code, Connect, Use},
};
use crate::relay::backend::{BackendKind, BindValue, RelayError, SqlBackend};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS azproxy_topology (site VARCHAR(253) NOT NULL PRIMARY KEY, epoch BIGINT NOT NULL, server VARCHAR(40) NOT NULL) ENGINE=InnoDB DEFAULT CHARACTER SET ascii";
const WRITE: &str = "REPLACE INTO azproxy_topology (site, epoch, server) VALUES (?, ?, ?)";
const READ: &str = "SELECT epoch, server FROM azproxy_topology WHERE site = ?";
/// The table does not exist: nobody has switched yet.
const NO_TABLE: u16 = 1146;

/// Which server became the primary of its shard, and the epoch of the topology that says so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub epoch: u64,
    pub server: String,
}

impl Mark {
    /// Whether `topology` is from before this switch. `shard` is the one of the server that has the mark.
    #[must_use]
    pub fn is_news(&self, topology: &Topology, shard: &str) -> bool {
        self.epoch > topology.epoch || (self.epoch == topology.epoch && !self.names(topology, shard))
    }

    /// Whether the primary of the shard is the server of the mark.
    #[must_use]
    pub fn names(&self, topology: &Topology, shard: &str) -> bool {
        topology.primary(shard).is_some_and(|primary| primary.name == self.server)
    }

    /// The sentence for a proxy that missed the switch.
    #[must_use]
    pub fn news(&self, topology: &Topology) -> String {
        format!("{} became the primary with epoch {}, and this proxy has epoch {}: it was not told of the switch, and writes nothing until it has the new topology", self.server, self.epoch, topology.epoch)
    }
}

/// Whether a server of this topology can have a mark: only a primary with replicas is ever switched here.
#[must_use]
pub fn can_have(topology: &Topology, node: &Node) -> bool {
    topology.kind != Kind::MultiPrimary && node.role != Role::Router && node.engine() != BackendKind::LibSql
}

/// The mark for the site `site` on a server; `None` when there is none.
///
/// # Errors
///
/// The error of the server.
pub fn read(server: &dyn SqlBackend, site: &str) -> Result<Option<Mark>, RelayError> {
    let rows = match server.execute(READ, &[BindValue::Text(site.to_string())], 1) {
        Ok(rows) => rows,
        Err(error) if mysql_code(&error) == Some(NO_TABLE) => return Ok(None),
        Err(error) => return Err(error),
    };
    let text = |column: usize| match rows.rows.first().and_then(|row| row.get(column)) {
        Some(BindValue::Text(text) | BindValue::Decimal(text)) => Some(text.clone()),
        Some(BindValue::Int(number)) => Some(number.to_string()),
        Some(BindValue::Blob(bytes)) => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    };
    // Whoever writes to this database can write anything here, so only a name and a number are taken.
    Ok(text(0).and_then(|epoch| epoch.parse().ok()).zip(text(1).filter(|name| valid_name(name))).map(|(epoch, server)| Mark { epoch, server }))
}

/// Writes the mark on the new primary, after it was opened.
///
/// # Errors
///
/// The error of the server.
pub fn write(server: &dyn SqlBackend, site: &str, mark: &Mark) -> Result<(), RelayError> {
    server.execute(TABLE, &[], 1)?;
    let epoch = i64::try_from(mark.epoch).map_err(|_| RelayError::BadConfig("the epoch is too high".to_string()))?;
    server.execute(WRITE, &[BindValue::Text(site.to_string()), BindValue::Int(epoch), BindValue::Text(mark.server.clone())], 1).map(|_| ())
}

/// Asks every server of the topology at once: the highest mark of each shard. A server that does not answer has none.
#[must_use]
pub fn all(topology: &Topology, site: &str, connect: &Connect) -> BTreeMap<String, Mark> {
    let found: Mutex<BTreeMap<String, Mark>> = Mutex::new(BTreeMap::new());
    let ask = |node: &Node| {
        if let Ok(Some(mark)) = connect(node, Use::Probe).and_then(|server| read(&*server, site)) {
            let mut found = held(&found);
            if found.get(&node.shard).is_none_or(|have| have.epoch < mark.epoch) {
                found.insert(node.shard.clone(), mark);
            }
        }
    };
    thread::scope(|scope| {
        for node in topology.nodes.iter().filter(|node| can_have(topology, node)) {
            // A system that gives no thread is no reason to say that there is no mark.
            if thread::Builder::new().spawn_scoped(scope, || ask(node)).is_err() {
                ask(node);
            }
        }
    });
    found.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why this topology must not be used any more: a switch was made after it. `None` when no server says so.
#[must_use]
pub fn missed(topology: &Topology, site: &str, connect: &Connect) -> Option<String> {
    all(topology, site, connect).iter().find(|(shard, mark)| mark.is_news(topology, shard)).map(|(_, mark)| mark.news(topology))
}

#[cfg(test)]
#[path = "mark_test.rs"]
mod tests;
