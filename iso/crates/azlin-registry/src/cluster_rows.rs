//! Whose cluster this is, and the newest signed map that the group has taken.
//!
//! | row | written | what |
//! |---|---|---|
//! | [`Issuer`] | once, with the first map | the names of the root key and of the cluster |
//! | [`TakenMap`] | with every map | what keeps an older map out, and the keys that were revoked |
//!
//! Every server of the group checks a map against these two rows and not against a file of its own. So
//! all of them come to one answer, also one whose disk has an older map.
//!
//! The root key has a row of its own, and no map writes it. Otherwise a map could bring the key that
//! it is checked with.

use std::collections::{BTreeMap, BTreeSet};

use azlin_cluster_map::keys::Issuer;
use azlin_cluster_map::map::{GroupNumbers, KeyNumbers};
use azlin_cluster_map::names::{ClusterName, LinkId, RootId};
use azlin_cluster_map::sign::{Dispute, Gone, MapMemory};
use azlin_regbase::{AnchorSet, LeaderTime, MapHash, SignerId};

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

/// The most bytes of the name of a cluster that are read. [`ClusterName`] takes at most 32.
const NAME_MOST: usize = 256;

/// The newest map that the group has taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenMap {
    /// What a server keeps of a map on its disk too: its number and its hash, the generation of the key
    /// that signed it, the servers that are out for good. An open dispute about two maps with one
    /// number stands in it as well.
    pub memory: MapMemory,
    /// The keys of the payments service that no longer count, also those that the map leaves out.
    pub revoked: RevokedKeys,
}

/// The keys of the payments service that were revoked, each with the first second from which it does
/// not count.
///
/// The keys of the newest map say it too (`KeyWindow::revoked_from`). This list is for a key that a map
/// leaves out: when a later map names it again, it is still revoked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RevokedKeys(BTreeMap<SignerId, LeaderTime>);

impl RevokedKeys {
    /// The most keys in the list. A map that would need more is refused.
    pub const MOST: usize = 1_024;

    /// How many keys there are.
    pub fn count(&self) -> usize {
        self.0.len()
    }

    /// The first second from which `key` does not count. `None`: it was not revoked.
    pub fn since(&self, key: &SignerId) -> Option<LeaderTime> {
        self.0.get(key).copied()
    }

    /// Writes down which keys of `anchors` are revoked. A key that is in the list keeps the earlier of
    /// the two times.
    pub fn learn(&mut self, anchors: &AnchorSet) {
        for window in &anchors.payments {
            if let Some(from) = window.revoked_from {
                let held = self.0.entry(window.id()).or_insert(from);
                *held = from.min(*held);
            }
        }
    }

    /// Marks the keys of `anchors` that are in the list.
    pub fn mark(&self, anchors: &mut AnchorSet) {
        for window in &mut anchors.payments {
            if let Some(from) = self.since(&window.id()) {
                window.revoked_from = match window.revoked_from {
                    Some(held) => Some(from.min(held)),
                    None => Some(from),
                };
            }
        }
    }
}

// ---- the bytes ----------------------------------------------------------------------------------

macro_rules! names_in_bytes {
    ($($name:ty),+ $(,)?) => {
        $(
            impl Canon for $name {
                fn put(&self, w: &mut Writer) {
                    w.raw(self.bytes());
                }

                fn get(r: &mut Reader<'_>) -> Result<$name, CanonError> {
                    Ok(<$name>::from_bytes(r.array::<48>()?))
                }
            }
        )+
    };
}

names_in_bytes! { RootId, MapHash, LinkId }

/// A time as the map writes it: seconds, and below zero before 1970.
pub(crate) fn put_stamp(stamp: i64, w: &mut Writer) {
    w.raw(&stamp.to_be_bytes());
}

/// Reads [`put_stamp`].
pub(crate) fn get_stamp(r: &mut Reader<'_>) -> Result<i64, CanonError> {
    Ok(i64::from_be_bytes(r.array::<8>()?))
}

impl Canon for Issuer {
    fn put(&self, w: &mut Writer) {
        let Issuer { root, cluster } = self;
        root.put(w);
        w.blob(cluster.as_str().as_bytes());
    }

    fn get(r: &mut Reader<'_>) -> Result<Issuer, CanonError> {
        let root = RootId::get(r)?;
        let cluster = ClusterName::parse(r.text(NAME_MOST)?)
            .map_err(|_| CanonError::BadValue("ClusterName"))?;
        Ok(Issuer { root, cluster })
    }
}

impl Canon for RevokedKeys {
    fn put(&self, w: &mut Writer) {
        w.count(self.0.len());
        for (key, from) in &self.0 {
            key.put(w);
            from.put(w);
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<RevokedKeys, CanonError> {
        let bad = CanonError::BadValue("RevokedKeys");
        let count = r.count()?;
        if count > RevokedKeys::MOST {
            return Err(bad);
        }
        let mut keys = BTreeMap::new();
        for _ in 0..count {
            let key = SignerId::get(r)?;
            // the list has one order, and each key stands in it once
            if keys.last_key_value().is_some_and(|(last, _)| *last >= key) {
                return Err(bad);
            }
            keys.insert(key, LeaderTime::get(r)?);
        }
        Ok(RevokedKeys(keys))
    }
}

impl Canon for TakenMap {
    fn put(&self, w: &mut Writer) {
        let TakenMap { memory, revoked } = self;
        memory.put(w);
        revoked.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<TakenMap, CanonError> {
        Ok(TakenMap {
            memory: MapMemory::get(r)?,
            revoked: RevokedKeys::get(r)?,
        })
    }
}

impl Canon for MapMemory {
    fn put(&self, w: &mut Writer) {
        let MapMemory {
            cluster,
            epoch,
            hash,
            key_gen,
            cluster_version,
            removed,
            key_numbers,
            settles,
            dispute,
        } = self;
        w.blob(cluster.as_bytes());
        w.u64(*epoch);
        hash.put(w);
        w.u32(*key_gen);
        w.u32(*cluster_version);
        removed.put(w);
        key_numbers.put(w);
        settles.put(w);
        dispute.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<MapMemory, CanonError> {
        Ok(MapMemory {
            cluster: r.text(NAME_MOST)?.to_owned(),
            epoch: r.u64()?,
            hash: MapHash::get(r)?,
            key_gen: r.u32()?,
            cluster_version: r.u32()?,
            removed: Vec::<Gone>::get(r)?,
            key_numbers: Vec::<GroupNumbers>::get(r)?,
            settles: bool::get(r)?,
            dispute: Option::<Dispute>::get(r)?,
        })
    }
}

impl Canon for Gone {
    fn put(&self, w: &mut Writer) {
        let Gone { server, link } = self;
        w.u32(*server);
        link.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<Gone, CanonError> {
        Ok(Gone {
            server: r.u32()?,
            link: LinkId::get(r)?,
        })
    }
}

impl Canon for GroupNumbers {
    fn put(&self, w: &mut Writer) {
        let GroupNumbers {
            group,
            identity,
            credential,
        } = self;
        w.u16(*group);
        identity.put(w);
        credential.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<GroupNumbers, CanonError> {
        Ok(GroupNumbers {
            group: r.u16()?,
            identity: KeyNumbers::get(r)?,
            credential: KeyNumbers::get(r)?,
        })
    }
}

impl Canon for KeyNumbers {
    fn put(&self, w: &mut Writer) {
        let KeyNumbers {
            given_out,
            signs_from,
        } = self;
        w.u32(*given_out);
        w.u32(*signs_from);
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyNumbers, CanonError> {
        Ok(KeyNumbers {
            given_out: r.u32()?,
            signs_from: r.u32()?,
        })
    }
}

impl Canon for Dispute {
    fn put(&self, w: &mut Writer) {
        let Dispute {
            epoch,
            since,
            hashes,
        } = self;
        w.u64(*epoch);
        put_stamp(*since, w);
        w.count(hashes.len());
        for hash in hashes {
            hash.put(w);
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Dispute, CanonError> {
        let epoch = r.u64()?;
        let since = get_stamp(r)?;
        let mut hashes = BTreeSet::new();
        for _ in 0..r.count()? {
            let hash = MapHash::get(r)?;
            if hashes.last().is_some_and(|last| *last >= hash) {
                return Err(CanonError::BadValue("Dispute"));
            }
            hashes.insert(hash);
        }
        Ok(Dispute {
            epoch,
            since,
            hashes,
        })
    }
}
