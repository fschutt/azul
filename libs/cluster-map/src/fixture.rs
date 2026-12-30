//! Keys and maps made up for tests: one place, so that a new field of the map changes one place. Every key comes from a fixed seed, so
//! nothing here protects anything, and no program is built with it (feature `fixtures`).

use std::net::{Ipv4Addr, SocketAddr};

use azul_crypto::kem::{kem_keygen_from_seed, KemPublic, KemSecret};
use azul_crypto::registry::SUITE_STRONG_1024;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use zeroize::Zeroizing;

use crate::endpoints::{
    access, Database, Draft, OpenAddress, OpenAuth, OpenPlace, Principal, RemoteKind, Roots,
    ServerSeal, SignedDatabases, TokenScope,
};
use crate::keys::{Issuer, KeyRow, MapKey, PublicKeys, RootKey, Uses, PUBLIC_BYTES};
use crate::map::{
    ClusterMap, Dc, DcId, Disk, DiskId, DiskState, Founding, PaymentsKey, Rule, Server, ServerId,
    ServerState,
};
use crate::names::{digest, BoxId, ClusterName, HostName, LinkId};
use crate::pay_at::PayAt;
use crate::time_servers::{TimeKey, TimeServer};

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

/// The row of `key` with the word of [`root`] that it may sign `uses`, whatever stands there: also what only a later release knows.
#[must_use]
pub fn vouched_for(key: &MapKey, uses: &str, activated_at: i64) -> KeyRow {
    root()
        .vouch_in_words(key, uses.to_string(), 0, activated_at)
        .expect("a vouch")
}

/// A payments key that counts from `from` on. Nobody has its secret half.
#[must_use]
pub fn payments_key(from: i64) -> PaymentsKey {
    PaymentsKey {
        key: PublicKeys::from_bytes(&[0x70; PUBLIC_BYTES]).expect("a public key"),
        from,
        until: None,
    }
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

/// The key to which the token of server `id` is sealed.
#[must_use]
pub fn box_key(id: ServerId) -> (KemPublic, KemSecret) {
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&digest("fixture box", &id.to_be_bytes())[..32]);
    kem_keygen_from_seed(SUITE_STRONG_1024, &seed).expect("suite 3 is built in")
}

/// Opens what is sealed to [`box_key`] of server `id`: it gets what the envelope is bound to, and then the envelope.
pub fn unseal_of(
    id: ServerId,
) -> impl Fn(&[u8], &[u8]) -> Result<Zeroizing<Vec<u8>>, azul_crypto::CryptoError> {
    let (_, secret) = box_key(id);
    move |bound, envelope| {
        azul_crypto::seal::open(&azul_crypto::Policy::strongest(), &secret, bound, envelope)
    }
}

/// List `number` of server `id`: every database that a server opens, each at a provider named `host`, signed by `key`.
#[must_use]
pub fn databases(id: ServerId, number: u64, host: &str, key: &MapKey) -> SignedDatabases {
    databases_at(id, number, key, |db| {
        format!("libsql://{}.{host}", db.name())
    })
}

/// The same with the address that `url` names for each database, for example one address for all.
#[must_use]
pub fn databases_at(
    id: ServerId,
    number: u64,
    key: &MapKey,
    url: impl Fn(Database) -> String,
) -> SignedDatabases {
    let mut map = first(CLUSTER, Rule::ONE_SERVER, 1);
    map.servers.push(Server {
        seal: BoxId::of(&box_key(id).0),
        ..server(id, 1)
    });
    let seal = ServerSeal::in_map(&map, id, box_key(id).0).expect("the key of the map");
    let opened =
        Database::ALL
            .iter()
            .copied()
            .filter(|db| match access(Principal::Node, *db).token() {
                TokenScope::None => false,
                TokenScope::ReadOnly | TokenScope::ReadWrite => true,
            });
    let place = |db: Database| OpenPlace::Remote {
        kind: RemoteKind::Libsql,
        at: OpenAddress {
            url: url(db),
            roots: Roots::Turso,
            auth: OpenAuth::Bearer(Zeroizing::new(format!("token {number} of {}", db.name()))),
        },
        older: Vec::new(),
    };
    let draft = Draft {
        number,
        made: 1_760_000_000,
        databases: &opened.map(|db| (db, place(db))).collect(),
    };
    SignedDatabases::make(&draft, &seal, key).expect("a list")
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

/// A site where somebody pays.
#[must_use]
pub fn pay_at() -> PayAt {
    PayAt::Site {
        host: HostName::parse("pay.azlin.example").expect("a name"),
    }
}

/// The public keys of the first three tests of RFC 8032, section 7.1: keys that anybody can look up, and nobody's time server.
pub const TIME_KEYS: [&str; 3] = [
    "11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=",
    "PUAXw+hDiVqStwqnTRt+vJyYLM8uxJaMwM1V8Sr0Zgw=",
    "/FHNjmIYoaONpH7QAjDwWAgW7RO6MwOsXeuRFUiQgCU=",
];

/// Three time servers of three operators, the fewest that a map can name.
#[must_use]
pub fn time_servers() -> Vec<TimeServer> {
    let of = |operator: &str, host: &str, key: &str| TimeServer {
        operator: operator.into(),
        host: host.into(),
        key: TimeKey::parse(key).expect("a key"),
    };
    vec![
        of("one", "time.one.example", TIME_KEYS[0]),
        of("two", "time.two.example", TIME_KEYS[1]),
        of("three", "2001:db8::7", TIME_KEYS[2]),
    ]
}

/// 16 TB, taking data, a full share: every disk alike.
#[must_use]
pub fn even(_: DiskId) -> (u32, DiskState, u32) {
    (16_000, DiskState::In, 1000)
}
