//! The leader brings the newest signed map into the registry.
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

use azlin_regbase::MapBeside;
use azlin_registry::dispatch::map::{MapCmd, MapRefused, MapReply, SentMap};
use azlin_registry::dispatch::{Answer, Command};
use azlin_registry::{RegistryRead, StoreError};

use super::issue::Leads;
use crate::s3d::map::{Current, MapState};
use crate::s3d::NodeError;

/// The leader's side of it. It remembers what the registry has refused, because the same map would be refused again.
#[derive(Debug, Default)]
pub struct Bringer {
    refused: Option<SentMap>,
}

/// What came of one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brought {
    /// The registry has the newest map that this server knows, or a newer one.
    IsThere,
    /// It has taken the one of this server now.
    Taken,
    /// It does not take the one of this server. That is said once for each map.
    Refused(MapRefused),
    /// It has refused this very map before, and nothing was sent.
    RefusedBefore,
    /// This server has no map, or two of one number, and the root key has not said which one counts.
    Waits,
}

impl Bringer {
    /// Sends the map of this server if the registry has an older one.
    ///
    /// # Errors
    /// The rows were not read, or the order was not logged. The next look tries again.
    pub async fn look(
        &mut self,
        leader: &impl Leads,
        maps: &MapState,
    ) -> Result<Brought, NodeError> {
        // while two maps with one number are open, one of them may be a thief's
        if maps.dispute().is_some() {
            return Ok(Brought::Waits);
        }
        let Some(current) = maps.current() else {
            return Ok(Brought::Waits);
        };
        let order = leader.look(move |view| order_for(view, &current)).await?;
        let Some(order) = order else {
            return Ok(Brought::IsThere);
        };
        if self.refused.as_ref() == Some(map_of(&order)) {
            return Ok(Brought::RefusedBefore);
        }
        match leader.log(&Command::Map(order.clone())).await? {
            Answer::Map(MapReply::Taken | MapReply::Settled) => {
                self.refused = None;
                Ok(Brought::Taken)
            }
            // another leader was faster
            Answer::Map(MapReply::Same | MapReply::Refused(MapRefused::Older)) => {
                Ok(Brought::IsThere)
            }
            Answer::Map(MapReply::Refused(why)) => {
                crate::event!(
                    log::Level::Error,
                    "map_refused",
                    "the metadata group does not take map {}: {why:?}",
                    map_of(&order).row.epoch
                );
                self.refused = Some(map_of(&order).clone());
                Ok(Brought::Refused(why))
            }
            other => Err(NodeError::Internal(format!(
                "the registry gave the answer to another order: {other:?}"
            ))),
        }
    }
}

const fn map_of(order: &MapCmd) -> &SentMap {
    match order {
        MapCmd::First { map, .. } | MapCmd::Next(map) => map,
    }
}

/// The order that brings `current` in. `None`: the registry has this map, or a newer one.
fn order_for(view: &dyn RegistryRead, current: &Current) -> Result<Option<MapCmd>, StoreError> {
    let map = || SentMap {
        row: current.row.clone(),
        key: current.key.clone(),
    };
    if view.issuer()?.is_none() {
        // the key of this map has the root key's word, and this server has checked it against its own root key
        let issuer = current.key.claimed_issuer();
        return Ok(issuer.map(|issuer| MapCmd::First { issuer, map: map() }));
    }
    let Ok(mine) = current.memory.mark() else {
        return Ok(None);
    };
    Ok(match view.anchors()?.from.beside(&mine) {
        MapBeside::Older | MapBeside::AnotherWithThisNumber => Some(MapCmd::Next(map())),
        MapBeside::Same | MapBeside::Newer => None,
    })
}

#[cfg(test)]
#[path = "map_test.rs"]
mod tests;
