//! Keys and maps made up for tests: one place, so that a new field of the map changes one place. Every key comes from a fixed seed, so
//! nothing here protects anything, and no program is built with it (feature `fixtures`).

use std::net::{Ipv4Addr, SocketAddr};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

use crate::keys::{Issuer, KeyRow, MapKey, RootKey, Uses};
use crate::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Founding, Rule, Server, ServerId, ServerState,
};
use crate::names::{digest, BoxId, ClusterName, LinkId};

/// The cluster that the keys here sign for ([`issuer_for`] is one of another cluster).
pub const CLUSTER: &str = "eu1";

/// The UDP port of the servers here, the one a server has.
pub const PORT: u16 = 12_611;

/// The root key of every cluster here.
#[must_use]
pub fn root() -> RootKey {
    root_of(1)
}

/// A root key of its own for each `n`; [`root`] is number 1.
#[must_use]
pub fn root_of(n: u8) -> RootKey {
    RootKey::from_seed(&[n; 32]).expect("a root key")
}

/// [`root`] and [`CLUSTER`].
#[must_use]
pub fn issuer() -> Issuer {
    issuer_for(&root(), CLUSTER)
}

#[must_use]
pub fn issuer_for(root: &RootKey, cluster: &str) -> Issuer {
    Issuer {
        root: root.id(),
        cluster: ClusterName::parse(cluster).expect("the name of a cluster"),
    }
}

/// The map key of generation `gen` of [`issuer`].
#[must_use]
pub fn map_key(gen: u32) -> MapKey {
    map_key_of(&root(), gen, 1)
}

/// A map key of generation `gen` that says it is of `root`; another one for each `n`. The root vouches for it only with [`vouched_by`].
#[must_use]
pub fn map_key_of(root: &RootKey, gen: u32, n: u8) -> MapKey {
    map_key_for(issuer_for(root, CLUSTER), gen, n)
}

/// The same for another cluster.
#[must_use]
pub fn map_key_for(issuer: Issuer, gen: u32, n: u8) -> MapKey {
    let mut seed = [n; 32];
    seed[..4].copy_from_slice(&gen.to_be_bytes());
    MapKey::from_seed(gen, issuer, &seed).expect("a map key")
}

/// The row of `key` with the word of [`root`] for it: it may sign everything that a map key signs, and it ends no generation at once.
#[must_use]
pub fn vouched(key: &MapKey, activated_at: i64) -> KeyRow {
    vouched_by(&root(), key, activated_at)
}

#[must_use]
pub fn vouched_by(root: &RootKey, key: &MapKey, activated_at: i64) -> KeyRow {
    root.vouch(key, Uses::ALL, 0, activated_at)
        .expect("a vouch")
}

/// The first map of `cluster`, without a server.
#[must_use]
pub fn first(cluster: &str, rule: Rule, created_at: i64) -> ClusterMap {
    ClusterMap::first(Founding {
        cluster,
        operator: "Test",
        root: root().id(),
        rule,
        created_at,
    })
}

/// Server `id` in datacenter `dc`: `s<id>` at 10.x.y.z, where x.y.z is its number, with keys of its own.
#[must_use]
pub fn server(id: ServerId, dc: DcId) -> Server {
    let [_, b, c, d] = id.to_be_bytes();
    let ip = Ipv4Addr::new(10, b, c, d);
    Server {
        id,
        dc,
        name: format!("s{id}"),
        sign_pubkey: STANDARD.encode(&digest("fixture signer", &id.to_be_bytes())[..32]),
        link: link(id),
        seal: BoxId::from_bytes(digest("fixture box", &id.to_be_bytes())),
        state: ServerState::Member,
        cluster_addr: format!("{ip}:9001"),
        udp: vec![SocketAddr::from((ip, PORT))],
    }
}

/// The name of the link key of server `id`.
#[must_use]
pub fn link(id: ServerId) -> LinkId {
    LinkId::from_bytes(digest("fixture link", &id.to_be_bytes()))
}

#[must_use]
pub fn dc(id: DcId) -> Dc {
    Dc {
        id,
        name: format!("dc{id}"),
        metro: String::new(),
    }
}

/// Disk `id` of `server`: 16 TB, taking data.
#[must_use]
pub fn disk(id: DiskId, server: ServerId) -> Disk {
    Disk {
        id,
        server,
        tag: format!("t{id}"),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    }
}

/// A map of [`CLUSTER`]: `n_dc` datacenters of `n_srv` servers of `n_disk` disks, ids counting from 1 in that order. `disk(k)` gives disk k's capacity,
/// state and weight_milli.
#[must_use]
pub fn grid(
    n_dc: u32,
    n_srv: u32,
    n_disk: u32,
    rule: Rule,
    of_disk: impl Fn(DiskId) -> (u32, DiskState, u32),
) -> ClusterMap {
    let mut m = first(CLUSTER, rule, 0);
    let (mut sid, mut kid) = (0u32, 0u32);
    for d in 1..=n_dc {
        m.dcs.push(dc(d));
        for _ in 0..n_srv {
            sid += 1;
            m.servers.push(server(sid, d));
            for _ in 0..n_disk {
                kid += 1;
                let (capacity_gb, state, weight_milli) = of_disk(kid);
                m.disks.push(Disk {
                    capacity_gb,
                    state,
                    weight_milli,
                    ..disk(kid, sid)
                });
            }
        }
    }
    m
}

/// 16 TB, taking data, a full share: every disk alike.
#[must_use]
pub fn even(_: DiskId) -> (u32, DiskState, u32) {
    (16_000, DiskState::In, 1000)
}
