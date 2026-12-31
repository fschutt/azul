//! The signed map of the storage: which nodes it has.
//!
//! The client takes a map from a node, and believes the signature in it and not the node. The newest
//! one lies in the folder of the client as it came. An older one than that is refused, also after a
//! restart: a server that was taken out of the storage could otherwise come back with a map from the
//! time when it was still in.

use std::sync::Mutex;

use azlin_cluster_map::{
    keys::{Issuer, KeyRow, MapTrust},
    map::SignUp,
    names::{ClusterName, RootId},
    open::{open, open_seeds, Anchors, Opened, Refused, Seen, SignedMap},
    pay_at::PayAt,
    seeds::SeedList,
};
use azlin_known::Read;
use azlin_regbase::MapBeside;
use azlin_wire::{ids::MapMark, verbs::HasMap};

use crate::{
    disk::Trouble,
    group::GroupKeys,
    node::{id_of, NodeAt},
    stored::Holders,
    turns::held,
};

/// Who sells room in this storage, as the operator has signed it: by the map, and on a device without one by the list of the seeds. No server can name
/// somebody else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seller {
    /// Whose prices count: the root key and the name of the cluster
    /// ([`PriceAnchor`](azlin_cluster_map::prices::PriceAnchor)).
    pub issuer: Issuer,
    /// How somebody gets an account: for money, for nothing, or with an invitation. For a free one the kind, the bytes and the seats stand here.
    pub sign_up: SignUp,
    /// Where a person pays. A program shows the name of the site before it opens it.
    pub pay_at: PayAt,
}

impl Seller {
    /// `None`: that is no name of a storage. A map and a list with such a name were refused before.
    fn of(root: RootId, cluster: &str, sign_up: SignUp, pay_at: &PayAt) -> Option<Seller> {
        let cluster = ClusterName::parse(cluster).ok()?;
        Some(Seller {
            issuer: Issuer { root, cluster },
            sign_up,
            pay_at: pay_at.clone(),
        })
    }
}

/// A list of the seeds that counts here, and the map key that has signed it.
#[derive(Debug)]
pub(crate) struct Listed {
    pub(crate) list: SeedList,
    key: KeyRow,
}

#[derive(Debug)]
struct Known {
    anchors: Anchors,
    seen: Seen,
    /// The map that the accepted list of the seeds was made from. It counts until the first map is here.
    met: Seen,
    /// The key that signed the newest map, or the list of the seeds before the first map is here, with the word of the root for it.
    key: Option<KeyRow>,
    /// What the newest map says about the keys of the metadata groups.
    groups: Option<GroupKeys>,
    /// What it says about receipts.
    holders: Option<Holders>,
    /// What the newest map says about paying, or the list of the seeds before the first map is here.
    seller: Option<Seller>,
    /// Which map this device has, its number and its hash.
    mark: Option<MapMark>,
    /// A map that a node has named and that this device does not have. Nobody has proved it: it is a
    /// reason to ask.
    named: Option<MapMark>,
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
                holders: None,
                seller: None,
                mark: None,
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
        let (anchors, seen) = self.by_what();
        move |bytes| open(bytes, &anchors, &seen)
    }

    /// By what a map is checked here, for a proof that somebody else will check in the same way.
    pub(crate) fn by_what(&self) -> (Anchors, Seen) {
        let known = held(&self.known);
        (known.anchors.clone(), known.newest())
    }

    /// The same check for a list of the seeds, which a stranger gets in place of the map.
    pub(crate) fn seeds_opener(
        &self,
    ) -> impl FnOnce(&[u8]) -> Result<Listed, Refused> + Send + 'static {
        let (anchors, seen) = self.by_what();
        move |bytes| {
            let list = open_seeds(bytes, &anchors, &seen)?;
            let signed = SignedMap::from_bytes(bytes);
            let signed = signed.map_err(|why| Refused::Unreadable {
                why: why.to_string(),
            })?;
            Ok(Listed {
                list,
                key: signed.key,
            })
        }
    }

    /// From now on this list counts. The first map is one of the same storage, and no older one.
    ///
    /// It is not by an older key either. Example: somebody stole map key 1, and the operator has replaced it. The list is by key 2. A map with a
    /// higher number by key 1 is refused, also when it is the first one that this device sees.
    pub(crate) fn meets(&self, Listed { list, key }: &Listed) {
        let mut known = held(&self.known);
        known.anchors.cluster = Some(list.cluster.clone());
        known.met = Seen::At {
            epoch: list.epoch,
            hash: list.map,
            key_gen: key.gen,
        };
        if matches!(known.seen, Seen::Never) {
            known.key = Some(key.clone());
            known.seller = Seller::of(list.root, &list.cluster, list.sign_up, &list.pay_at);
        }
    }

    /// From now on this map counts. The caller has written it to the disk before.
    pub(crate) fn take(&self, opened: &Opened) {
        let mut known = held(&self.known);
        known.seen = opened.seen();
        known.key = Some(opened.key.clone());
        known.groups = Some(GroupKeys::of(&opened.map));
        known.holders = Some(Holders::of(&opened.map));
        let map = &opened.map;
        known.seller = Seller::of(map.root, &map.cluster, map.sign_up, &map.pay_at);
        // An `azlin://` text does not name the storage. The first map does, and an operator can have
        // several storages under one key.
        known.anchors.cluster = Some(opened.map.cluster.clone());
        // A map that was opened has a number and a hash. Without them no upload could name it, and every
        // question for a pack would fail with "no map yet".
        known.mark = opened.mark().ok();
        known.named = known
            .named
            .filter(|named| is_news(named, known.mark.as_ref()));
    }

    /// The key of our newest map, by which the notice of a restore is checked. Without a map and a list no signature counts.
    pub(crate) fn trust(&self) -> MapTrust {
        let known = held(&self.known);
        match &known.key {
            Some(key) => key.trust_alone(&known.anchors.root),
            None => MapTrust::default(),
        }
    }

    /// The same for a stranger, who has no map: the key under a list of the seeds, when the list counts here. For the same threads as [`Chart::opener`].
    pub(crate) fn trust_of_list(
        &self,
    ) -> impl FnOnce(&[u8]) -> Result<MapTrust, Refused> + Send + 'static {
        let (open, (anchors, _)) = (self.seeds_opener(), self.by_what());
        move |bytes| Ok(open(bytes)?.key.trust_alone(&anchors.root))
    }

    /// By what a signature of a metadata group is believed. None: there is no map yet.
    pub(crate) fn groups(&self) -> Option<GroupKeys> {
        held(&self.known).groups.clone()
    }

    /// Whose receipts count, and how many are enough. None: there is no map yet.
    pub(crate) fn holders(&self) -> Option<Holders> {
        held(&self.known).holders.clone()
    }

    /// Whom a person pays. None: there is no map yet, and no list of the seeds.
    pub(crate) fn seller(&self) -> Option<Seller> {
        held(&self.known).seller.clone()
    }

    /// Which map this device goes by.
    pub(crate) fn mark(&self) -> Option<MapMark> {
        held(&self.known).mark
    }

    /// What a node hears about our map.
    pub(crate) fn has(&self) -> HasMap {
        match self.mark() {
            Some(map) => HasMap::Map { map },
            None => HasMap::Never,
        }
    }

    /// A node goes by this map.
    pub(crate) fn hear_of(&self, map: MapMark) {
        let mut known = held(&self.known);
        if is_news(&map, known.mark.as_ref()) && is_news(&map, known.named.as_ref()) {
            known.named = Some(map);
        }
    }

    /// Whether there is a reason to ask for a map.
    pub(crate) fn wants_one(&self) -> bool {
        let known = held(&self.known);
        known.mark.is_none() || known.named.is_some()
    }

    /// Nobody had a newer one. The next node that names one is a new reason.
    pub(crate) fn is_newest(&self) {
        held(&self.known).named = None;
    }
}

/// Whether a map that a node has named is a reason to ask for it, when this device has `ours`.
///
/// Another map with the same number is none. To ask for it would change nothing: this device refuses it
/// ([`Refused::Fork`]), and a node that goes by it says so to each question that names a map
/// (`map_stale`).
fn is_news(named: &MapMark, ours: Option<&MapMark>) -> bool {
    match ours.map(|ours| named.beside(ours)) {
        None | Some(MapBeside::Newer) => true,
        Some(MapBeside::Same | MapBeside::Older | MapBeside::AnotherWithThisNumber) => false,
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

#[cfg(test)]
#[path = "chart_test.rs"]
mod tests;
