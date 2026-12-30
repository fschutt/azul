//! The leader brings the newest signed map and the map keys into the registry.
//!
//! The registry checks the credentials, the payments and the keys of the group with the keys that the map names, and it seals the keys of the
//! group to the servers that vote by the map. So it has to have the newest one. Each server gets the map from the control database, and the
//! leader compares its own with the one of the registry:
//!
//! ```text
//!  registry: none      server: 1      the first map, with the root key: a group is founded
//!  registry: 7         server: 8      send 8
//!  registry: 8         server: 7      another leader was faster, this server gets 8 soon
//!  registry: 7 (3fa9)  server: 7 (c0d1)   the operator signed two of them: the registry has to know that
//! ```
//!
//! The registry checks the signatures itself, against the root key that came with its first map. So the leader's word is not enough to bring
//! another map in, and the root key of this server's node.toml counts only while the registry has none.
//!
//! The map keys go in by themselves too. Example: map key 1 was stolen, and the operator has made key 2, whose word ends key 1. This server
//! has the row of key 2 with its next look at the control database, long before there is a map that key 2 has signed. The leader brings it at
//! once, and from then on the group takes no map of the thief.

use std::sync::Arc;

use azlin_proto::placement::sign::{KeyRow, MapRow};
use azlin_regbase::MapBeside;
use azlin_registry::dispatch::map::{MapCmd, MapRefused, MapReply, SentMap};
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::{RegistryRead, StoreError};

use super::issue::Leads;
use crate::s3d::map::{Current, MapState};
use crate::s3d::NodeError;

/// The leader's side of it. It remembers what the registry has refused, because the same would be refused again.
#[derive(Clone, Debug, Default)]
pub struct Bringer {
    /// The last map that it refused.
    map: Option<MapRow>,
    /// The map keys that it refused.
    keys: Vec<KeyRow>,
}

/// What came of one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brought {
    /// The registry has the newest map that this server knows, or a newer one, and every map key.
    IsThere,
    /// It has taken the one of this server now.
    Taken,
    /// It has taken map keys. There was no newer map to bring.
    TakenKeys,
    /// It does not take the map of this server, or its map keys. That is said once for each of them.
    Refused(MapRefused),
    /// It has refused this very map before, and nothing was sent.
    RefusedBefore,
    /// This server has no map, or two of one number, and the root key has not said which one counts.
    Waits,
}

/// What this server has.
struct Mine {
    /// The map that counts here.
    map: Option<Arc<Current>>,
    /// The map keys that it believes.
    keys: Vec<KeyRow>,
    refused: Bringer,
}

/// What a look at the registry says.
enum Next {
    /// This order goes into the log.
    Order(MapCmd),
    /// There is no order to send.
    Quiet(Brought),
}

impl Bringer {
    /// Sends the map of this server if the registry has an older one, and the map keys that the registry has not.
    ///
    /// # Errors
    /// The rows were not read, or the order was not logged. The next look tries again.
    pub async fn look(
        &mut self,
        leader: &impl Leads,
        maps: &MapState,
    ) -> Result<Brought, NodeError> {
        let mine = Mine {
            // While two maps with one number are open, one of them may be a thief's. The map keys come all the same: one of them can be
            // the one that ends his.
            map: match maps.dispute() {
                Some(_) => None,
                None => maps.current(),
            },
            keys: maps.key_rows(),
            refused: self.clone(),
        };
        let order = match leader.look(move |view| next(view, &mine)).await? {
            Next::Order(order) => order,
            Next::Quiet(brought) => return Ok(brought),
        };
        match leader.log(&Command::Map(order.clone())).await? {
            Answer::Map(MapReply::Taken | MapReply::Settled) => {
                self.map = None;
                Ok(Brought::Taken)
            }
            Answer::Map(MapReply::KeysTaken) => Ok(Brought::TakenKeys),
            // another leader was faster
            Answer::Map(MapReply::Same | MapReply::Refused(MapRefused::Older)) => {
                Ok(Brought::IsThere)
            }
            Answer::Map(MapReply::Refused(why)) => {
                self.remember(order, why);
                Ok(Brought::Refused(why))
            }
            other => Err(NodeError::Internal(format!(
                "the registry gave the answer to another order: {other:?}"
            ))),
        }
    }

    /// Writes down what the registry has refused, and says it.
    fn remember(&mut self, order: MapCmd, why: MapRefused) {
        match order {
            MapCmd::First { map, .. } | MapCmd::Next(map) => {
                crate::event!(
                    log::Level::Error,
                    "map_refused",
                    "the metadata group does not take map {}: {why:?}",
                    map.row.epoch
                );
                self.map = Some(map.row);
            }
            MapCmd::Keys(keys) => {
                let numbers: Vec<String> = keys.iter().map(|key| format!("g{}", key.gen)).collect();
                crate::event!(
                    log::Level::Error,
                    "map_refused",
                    "the metadata group does not take the map keys {}: {why:?}",
                    numbers.join(", ")
                );
                self.keys.extend(keys);
            }
        }
    }
}

/// The order that brings in what the registry has not.
fn next(view: &dyn RegistryRead, mine: &Mine) -> Result<Next, StoreError> {
    let there = view.map_keys()?;
    let is_new = |key: &&KeyRow| !there.contains(key) && !mine.refused.keys.contains(key);
    let mut keys: Vec<KeyRow> = mine.keys.iter().filter(is_new).cloned().collect();
    let is_founded = view.issuer()?.is_some();
    let Some(current) = &mine.map else {
        // a group is founded by its first map and by no key
        return Ok(if is_founded && !keys.is_empty() {
            Next::Order(MapCmd::Keys(keys))
        } else {
            Next::Quiet(Brought::Waits)
        });
    };
    let is_older = !is_founded || has_another(view, current)?;
    let refused_before = mine.refused.map.as_ref() == Some(&current.row);
    if is_older && !refused_before {
        // the key that signed the map comes with it in any case
        if !there.contains(&current.key) && !keys.contains(&current.key) {
            keys.push(current.key.clone());
        }
        let map = SentMap {
            row: current.row.clone(),
            keys,
        };
        if is_founded {
            return Ok(Next::Order(MapCmd::Next(map)));
        }
        // the key of this map has the root key's word, and this server has checked it against its own root key
        return Ok(match current.key.claimed_issuer() {
            Some(issuer) => Next::Order(MapCmd::First { issuer, map }),
            None => Next::Quiet(Brought::Waits),
        });
    }
    Ok(if is_founded && !keys.is_empty() {
        Next::Order(MapCmd::Keys(keys))
    } else if is_older {
        Next::Quiet(Brought::RefusedBefore)
    } else {
        Next::Quiet(Brought::IsThere)
    })
}

/// Whether the registry has an older map than `current`, or another one with its number.
fn has_another(view: &dyn RegistryRead, current: &Current) -> Result<bool, StoreError> {
    let Ok(mine) = current.memory.mark() else {
        return Ok(false);
    };
    Ok(match view.anchors()?.from.beside(&mine) {
        MapBeside::Older | MapBeside::AnotherWithThisNumber => true,
        MapBeside::Same | MapBeside::Newer => false,
    })
}

#[cfg(test)]
#[path = "map_test.rs"]
mod tests;
