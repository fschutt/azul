//! The list of the seeds: what a server gives somebody who shows no credential. He needs to know whom he can ask, and the map would
//! tell him more, such as the addresses between the servers and every disk.
//!
//! The list is made from the map and says nothing of its own: the name of the cluster, who runs it, how somebody gets an account and
//! where he pays, and the key and the addresses of each seed. Whoever opens an account has none yet and never gets the map, so this list
//! is where he reads under the signature of the operator what an account costs him and which site takes his money. The map key signs it together with the map ([`crate::sign::MapKey::sign`]), so a server cannot put an address of its own
//! into it, and a server that takes a map has checked the list as well.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::map::{account_ways_ok, ClusterMap, MapError, SignUp, FORM};
use crate::names::{LinkId, MapHash, RootId};
use crate::pay_at::PayAt;

/// The seeds of a cluster as its map names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedList {
    pub cluster: String,
    /// Who runs the cluster, as an app shows it before somebody signs up.
    pub operator: String,
    pub root: RootId,
    /// How somebody gets an account.
    pub sign_up: SignUp,
    /// Where somebody pays.
    pub pay_at: PayAt,
    /// The map that the list was made from: its number and its hash.
    pub epoch: u64,
    pub map: MapHash,
    pub seeds: Vec<Seed>,
}

/// A server that a stranger can ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seed {
    /// The key it must prove itself with.
    pub key: LinkId,
    /// Its UDP addresses: one IPv4 address, one IPv6 address, or both.
    pub udp: Vec<SocketAddr>,
}

/// The signed text of a list.
#[derive(Serialize)]
struct Written<'a> {
    form: u32,
    seeds: &'a SeedList,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    form: u32,
    seeds: SeedList,
}

impl SeedList {
    /// The list of `map`, whose text has the hash `hash`.
    #[must_use]
    pub fn of(map: &ClusterMap, hash: MapHash) -> SeedList {
        SeedList {
            cluster: map.cluster.clone(),
            operator: map.operator.clone(),
            root: map.root,
            sign_up: map.sign_up,
            pay_at: map.pay_at.clone(),
            epoch: map.epoch,
            map: hash,
            seeds: map
                .seeds
                .iter()
                .filter_map(|id| map.server(*id))
                .map(|s| Seed {
                    key: s.link,
                    udp: s.udp.clone(),
                })
                .collect(),
        }
    }

    /// The text of the list: what is signed.
    #[allow(
        clippy::expect_used,
        reason = "a list has numbers and texts, and JSON writes each of them"
    )]
    #[must_use]
    pub fn text(&self) -> String {
        serde_json::to_string(&Written {
            form: FORM,
            seeds: self,
        })
        .expect("numbers and texts")
    }
}

/// Reads the text of a list. The signature is checked before ([`crate::open::open_seeds`]).
pub(crate) fn read(body: &str) -> Result<SeedList, MapError> {
    crate::sign::form_of(body)?;
    let Read { form: _, seeds } = serde_json::from_str(body)
        .map_err(|e| MapError::Invalid(format!("it is no list of seeds: {e}")))?;
    account_ways_ok(seeds.sign_up, &seeds.pay_at)?;
    if seeds.text() != body {
        return Err(MapError::Invalid(
            "it is not written the way a list of seeds is written".to_string(),
        ));
    }
    Ok(seeds)
}

#[cfg(test)]
#[path = "seeds_test.rs"]
mod tests;
