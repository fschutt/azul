//! The map for a program that holds nothing but bytes: an app that dialed a server from an `azlin://` text and asked it for the map,
//! or that reads the copy it kept. [`open`] takes the bytes and what the app knows beforehand, and gives the map or says why not.
//! There is no answer that gives a map together with a doubt about it.
//!
//! ```text
//! azlin://203.0.113.7:12611/<key of the server>?map=<name of the root key>
//!                                                   ^ Anchors::root
//! ```

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::keys::{key_trust, KeyRow, Purpose};
use crate::map::{ClusterMap, DiskState, MapError, ServerId};
use crate::names::{LinkId, MapHash, RootId};
use crate::sign::{MapRow, MAX_BODY};

/// The most bytes of a signed map, looked at before anything else is. The text of the map stands in it as a JSON string, which can
/// double it; the keys and the signatures take about 17,000 bytes.
pub const MAX_SIGNED: usize = 2 * MAX_BODY + 64 * 1024;

/// A signed map with everything that is needed to check it but the name of the root key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMap {
    /// The map key and the root's word for it.
    pub key: KeyRow,
    /// Its signature over `body`, base64.
    pub sig: String,
    /// The signed text.
    pub body: String,
}

/// Bytes that hold no signed map.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Unreadable(String);

impl SignedMap {
    /// The map of `row` for whoever holds only the name of the root. `key` is the row of the map key that signed it.
    #[must_use]
    pub fn of(row: &MapRow, key: &KeyRow) -> SignedMap {
        SignedMap {
            key: key.clone(),
            sig: row.sig.clone(),
            body: row.body.clone(),
        }
    }

    /// # Errors
    /// More than [`MAX_SIGNED`] bytes, which nobody would read.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Unreadable> {
        let bytes = serde_json::to_vec(self).map_err(|e| Unreadable(e.to_string()))?;
        if bytes.len() > MAX_SIGNED {
            return Err(Unreadable(format!(
                "a signed map of {} bytes, and {MAX_SIGNED} are read",
                bytes.len()
            )));
        }
        Ok(bytes)
    }

    /// # Errors
    /// Too long, cut, or something else.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignedMap, Unreadable> {
        if bytes.len() > MAX_SIGNED {
            return Err(Unreadable(format!(
                "{} bytes, and a signed map has at most {MAX_SIGNED}",
                bytes.len()
            )));
        }
        serde_json::from_slice(bytes).map_err(|e| Unreadable(format!("no signed map: {e}")))
    }
}

/// What a reader knows about a cluster before it has seen a map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchors {
    /// The root key, from the `azlin://` text or from `node.toml`.
    pub root: RootId,
    /// The name of the cluster. `None` only at the first contact: the `azlin://` text does not name it, and an operator can have
    /// several clusters under one root. Keep the name of the first map and give it from then on.
    pub cluster: Option<String>,
}

/// The newest map this reader has taken, kept where whoever delivers maps cannot change it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// None yet.
    Never,
    At {
        epoch: u64,
        hash: MapHash,
    },
}

/// Why a reader does not get a map.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// The root key does not vouch for the key that signed it, or one of the two signatures does not hold: it is not of this cluster.
    #[error("the map is not signed by the operator of this cluster")]
    NotSigned,
    /// Signed by the operator, for another cluster of his.
    #[error("the map is of the cluster {named}")]
    OtherCluster { named: String },
    /// This reader has seen a newer one.
    #[error("the map has number {offered}, and number {seen} was seen here before")]
    Older { seen: u64, offered: u64 },
    /// The operator signed two maps with one number. This reader has seen the other one.
    #[error("there are two different maps with number {epoch}")]
    Fork { epoch: u64 },
    /// Cut, broken, or against the rules of a map.
    #[error("the map cannot be read: {why}")]
    Unreadable { why: String },
    /// Signed by the operator, and made by a later release: this program needs an update.
    #[error("the map is newer than this program, which needs an update")]
    NewerThanThisProgram { form: u32 },
}

/// A map that counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opened {
    pub hash: MapHash,
    pub map: ClusterMap,
}

/// A server that an app can dial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dial {
    pub server: ServerId,
    /// The key it must prove itself with.
    pub key: LinkId,
    /// Its UDP addresses: one IPv4 address, one IPv6 address, or both.
    pub udp: Vec<SocketAddr>,
    pub standing: Standing,
}

/// Whether a server stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It serves.
    Serving,
    /// Its disks are being emptied: it answers still, and it is taken out soon.
    Leaving,
}

impl Opened {
    #[must_use]
    pub const fn epoch(&self) -> u64 {
        self.map.epoch
    }

    /// What to keep for the next call of [`open`].
    #[must_use]
    pub const fn seen(&self) -> Seen {
        Seen::At {
            epoch: self.map.epoch,
            hash: self.hash,
        }
    }

    /// The servers of the cluster, by number. A removed one is not among them.
    #[must_use]
    pub fn servers(&self) -> Vec<Dial> {
        let mut out: Vec<Dial> = self
            .map
            .members()
            .map(|s| Dial {
                server: s.id,
                key: s.link,
                udp: s.udp.clone(),
                standing: self.standing(s.id),
            })
            .collect();
        out.sort_by_key(|d| d.server);
        out
    }

    /// A server leaves when it has disks to empty and none that takes data or will.
    fn standing(&self, server: ServerId) -> Standing {
        let mut leaving = false;
        for disk in self.map.disks_of(server) {
            match disk.state {
                DiskState::New | DiskState::BurnIn | DiskState::In => return Standing::Serving,
                DiskState::Draining => leaving = true,
                DiskState::Out => {}
            }
        }
        if leaving {
            Standing::Leaving
        } else {
            Standing::Serving
        }
    }
}

/// The map in `signed`, if the root of `anchors` vouches for its signature and it is not older than what this reader has seen. The same
/// bytes again are the same map and no refusal. A program that keeps the bytes calls this again when it starts: a file that somebody
/// changed on the device is refused like any other.
///
/// # Errors
/// Why there is none.
pub fn open(signed: &[u8], anchors: &Anchors, seen: &Seen) -> Result<Opened, Refused> {
    let signed = SignedMap::from_bytes(signed).map_err(|e| Refused::Unreadable { why: e.0 })?;
    let trust = key_trust(Some(&anchors.root), &[], std::slice::from_ref(&signed.key));
    let key = trust.pin(signed.key.gen).ok_or(Refused::NotSigned)?;
    key.key
        .verify(Purpose::Map, signed.body.as_bytes(), &signed.sig)
        .map_err(|_| Refused::NotSigned)?;
    // the operator signed exactly this text; only now it is read
    let map = crate::sign::read(&signed.body).map_err(|e| match e {
        MapError::Newer { form } => Refused::NewerThanThisProgram { form },
        MapError::Invalid(why) => Refused::Unreadable { why },
    })?;
    if map.root != anchors.root {
        return Err(Refused::NotSigned);
    }
    if anchors.cluster.as_ref().is_some_and(|c| *c != map.cluster) {
        return Err(Refused::OtherCluster { named: map.cluster });
    }
    let hash = MapHash::of(&signed.body);
    match *seen {
        Seen::Never => {}
        Seen::At { epoch, .. } if map.epoch < epoch => {
            return Err(Refused::Older {
                seen: epoch,
                offered: map.epoch,
            });
        }
        Seen::At {
            epoch,
            hash: before,
        } if map.epoch == epoch && before != hash => {
            return Err(Refused::Fork { epoch });
        }
        Seen::At { .. } => {}
    }
    Ok(Opened { hash, map })
}

#[cfg(test)]
#[path = "open_test.rs"]
mod tests;
