//! The signed map of the storage: which nodes it has.
//!
//! The client takes a map from a node, and believes the signature in it and not the node. The newest
//! one lies in the folder of the client as it came. An older one than that is refused, also after a
//! restart: a server that was taken out of the storage could otherwise come back with a map from the
//! time when it was still in.

use std::sync::Mutex;

use azlin_chain::{verify_record, RestoreNotice, RestoreRefusal, StrictTrust, VerifiedRestore};
use azlin_cluster_map::{
    keys::{KeyRow, MapTrust},
    open::{open, open_seeds, Anchors, Opened, Refused, Seen},
    seeds::SeedList,
};
use azlin_known::Read;
use azlin_wire::{ids::MapEpoch, verbs::HasMap};

use crate::{
    disk::Trouble,
    group::GroupKeys,
    node::{id_of, NodeAt},
    restored::ByMapKey,
    turns::held,
};

#[derive(Debug)]
struct Known {
    anchors: Anchors,
    seen: Seen,
    /// The map that the accepted list of the seeds was made from. It counts until the first map is here.
    met: Seen,
    /// The key that signed the newest map, with the word of the root for it.
    key: Option<KeyRow>,
    /// What the newest map says about the keys of the metadata groups.
    groups: Option<GroupKeys>,
    /// The newest number that a node has named. Nobody has proved it: it is a reason to ask.
    named: Option<MapEpoch>,
}

impl Known {
    /// The newest state of the storage that this device has seen, in a map or in a list of the seeds.
    const fn newest(&self) -> Seen {
        match self.seen {
            Seen::Never => self.met,
            seen @ Seen::At { .. } => seen,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Chart {
    known: Mutex<Known>,
    /// Held by the one who fetches a map, so that ten uploads do not fetch it ten times.
    pub(crate) fetching: tokio::sync::Mutex<()>,
}

/// Why the client does not begin with the map that it kept.
#[derive(Debug)]
pub(crate) enum NotKept {
    Disk(Trouble),
    Map(Refused),
}

impl Chart {
    /// Begins with the map that this device kept. A kept map that cannot be read is no reason to
    /// begin without one: this device would take an older map then.
    pub(crate) fn from_kept(
        anchors: Anchors,
        kept: Read<Vec<u8>>,
    ) -> Result<(Chart, Option<Vec<NodeAt>>), NotKept> {
        let chart = Chart {
            known: Mutex::new(Known {
                anchors,
                seen: Seen::Never,
                met: Seen::Never,
                key: None,
                groups: None,
                named: None,
            }),
            fetching: tokio::sync::Mutex::new(()),
        };
        let nodes = match kept {
            Read::NotThere => None,
            Read::NotKnown(why) => return Err(NotKept::Disk(Trouble::NotReadable(why))),
            Read::Known(bytes) => {
                let opened = chart.opener()(&bytes).map_err(NotKept::Map)?;
                chart.take(&opened);
                Some(nodes_of(&opened))
            }
        };
        Ok((chart, nodes))
    }

    /// The check of a map that a node has sent: the signature, the storage, and that it is not older
    /// than the one that is here now. For a thread that is there for such work
    /// ([`Tasks::blocking`](crate::tasks::Tasks::blocking)).
    pub(crate) fn opener(&self) -> impl FnOnce(&[u8]) -> Result<Opened, Refused> + Send + 'static {
        let (anchors, seen) = {
            let known = held(&self.known);
            (known.anchors.clone(), known.newest())
        };
        move |bytes| open(bytes, &anchors, &seen)
    }

    /// The same check for a list of the seeds, which a stranger gets in place of the map.
    pub(crate) fn seeds_opener(
        &self,
    ) -> impl FnOnce(&[u8]) -> Result<SeedList, Refused> + Send + 'static {
        let (anchors, seen) = {
            let known = held(&self.known);
            (known.anchors.clone(), known.newest())
        };
        move |bytes| open_seeds(bytes, &anchors, &seen)
    }

    /// From now on this list counts. The first map is one of the same storage, and no older one.
    pub(crate) fn meets(&self, list: &SeedList) {
        let mut known = held(&self.known);
        known.anchors.cluster = Some(list.cluster.clone());
        known.met = Seen::At {
            epoch: list.epoch,
            hash: list.map,
            // The list does not say which map key signed it. The first map does.
            key_gen: 0,
        };
    }

    /// From now on this map counts. The caller has written it to the disk before.
    pub(crate) fn take(&self, opened: &Opened) {
        let mut known = held(&self.known);
        known.seen = opened.seen();
        known.key = Some(opened.key.clone());
        known.groups = Some(GroupKeys::of(&opened.map));
        // An `azlin://` text does not name the storage. The first map does, and an operator can have
        // several storages under one key.
        known.anchors.cluster = Some(opened.map.cluster.clone());
        known.named = known.named.filter(|named| named.get() > opened.epoch());
    }

    /// The check of the notice of a restore: that the key of our newest map has signed it, and that
    /// each row stands in what was signed. For the same threads as [`Chart::opener`].
    pub(crate) fn checker(
        &self,
    ) -> impl FnOnce(&RestoreNotice) -> Result<VerifiedRestore, RestoreRefusal> + Send + 'static
    {
        let trust = {
            let known = held(&self.known);
            match &known.key {
                Some(key) => key.trust_alone(&known.anchors.root),
                None => MapTrust::default(),
            }
        };
        move |notice| verify_record(notice, &StrictTrust::new(&ByMapKey(trust)))
    }

    /// By what a signature of a metadata group is believed. None: there is no map yet.
    pub(crate) fn groups(&self) -> Option<GroupKeys> {
        held(&self.known).groups.clone()
    }

    pub(crate) fn epoch(&self) -> Option<MapEpoch> {
        match held(&self.known).seen {
            Seen::Never => None,
            Seen::At { epoch, .. } => MapEpoch::new(epoch),
        }
    }

    /// What a node hears about our map.
    pub(crate) fn has(&self) -> HasMap {
        match self.epoch() {
            Some(epoch) => HasMap::Epoch { epoch },
            None => HasMap::Never,
        }
    }

    /// A node goes by this map.
    pub(crate) fn hear_of(&self, epoch: MapEpoch) {
        let mut known = held(&self.known);
        known.named = known.named.max(Some(epoch));
    }

    /// Whether there is a reason to ask for a map.
    pub(crate) fn wants_one(&self) -> bool {
        let named = held(&self.known).named;
        match self.epoch() {
            None => true,
            Some(epoch) => named.is_some_and(|named| named > epoch),
        }
    }

    /// Nobody had a newer one. The next node that names one is a new reason.
    pub(crate) fn is_newest(&self) {
        held(&self.known).named = None;
    }
}

/// The nodes of a map with all of their addresses. Those that leave the storage come last: they
/// still answer, and soon they do not.
pub(crate) fn nodes_of(opened: &Opened) -> Vec<NodeAt> {
    use azlin_cluster_map::open::Standing;
    let mut servers = opened.servers();
    servers.sort_by_key(|server| match server.standing {
        Standing::Serving => 0,
        Standing::Leaving => 1,
    });
    servers
        .iter()
        .filter_map(|server| Some((id_of(&server.key)?, &server.udp)))
        .flat_map(|(id, addresses)| addresses.iter().map(move |&address| NodeAt { id, address }))
        .collect()
}
