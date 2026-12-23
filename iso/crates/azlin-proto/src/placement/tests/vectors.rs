//! The placement test vectors: part of the format. Readers on x86_64, aarch64 and wasm32 must
//! compute exactly these disks, or they look for shards in the wrong place. The numbers come
//! from gen_vectors.py, which runs the same algorithm in Python integers (they cannot overflow
//! or round); CI runs this file on all three targets.

use sha2::{Digest, Sha256};

use crate::placement::draw::{cost, neg_log2_q32, LEVEL_DISK};
use crate::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server, ZERO_HASH};
use crate::placement::place::{Placement, Placer};
use crate::placement::{pg_of, PG_BITS, PG_COUNT};

/// A test map: `n_dc` datacenters of `n_srv` servers of `n_disk` disks, ids counting from 1 in
/// that order. `disk(k)` gives disk k's capacity, state and weight_milli.
pub fn grid(
    n_dc: u32,
    n_srv: u32,
    n_disk: u32,
    rule: Rule,
    disk: impl Fn(u32) -> (u32, DiskState, u32),
) -> ClusterMap {
    let mut m = ClusterMap {
        cluster: "test".into(),
        epoch: 1,
        prev: ZERO_HASH.into(),
        created_at: 0,
        pg_bits: PG_BITS,
        rule,
        dcs: Vec::new(),
        servers: Vec::new(),
        disks: Vec::new(),
        meta_voters: Vec::new(),
    };
    let (mut sid, mut kid) = (0u32, 0u32);
    for d in 1..=n_dc {
        m.dcs.push(Dc {
            id: d,
            name: format!("dc{d}"),
            metro: String::new(),
        });
        for _ in 0..n_srv {
            sid += 1;
            m.servers.push(Server {
                id: sid,
                dc: d,
                name: format!("s{sid}"),
                sign_pubkey: String::new(),
                state: Default::default(),
                cluster_addr: format!("10.0.0.{sid}:9001"),
                public_url: String::new(),
            });
            for _ in 0..n_disk {
                kid += 1;
                let (capacity_gb, state, weight_milli) = disk(kid);
                m.disks.push(Disk {
                    id: kid,
                    server: sid,
                    tag: format!("t{kid}"),
                    capacity_gb,
                    state,
                    weight_milli,
                });
            }
        }
    }
    m
}

pub fn even(_: u32) -> (u32, DiskState, u32) {
    (16_000, DiskState::In, 1000)
}

/// 16 and 12 TB alternating; disk 5 draining; disk 9 at half weight.
pub fn mixed(k: u32) -> (u32, DiskState, u32) {
    let cap = if k % 2 == 1 { 16_000 } else { 12_000 };
    match k {
        5 => (cap, DiskState::Draining, 1000),
        9 => (cap, DiskState::In, 500),
        _ => (cap, DiskState::In, 1000),
    }
}

/// The maps of gen_vectors.py, by name.
pub fn maps() -> Vec<(&'static str, ClusterMap)> {
    vec![
        ("one_server", grid(1, 1, 12, Rule::ONE_SERVER, even)),
        ("one_server_mixed", grid(1, 1, 12, Rule::ONE_SERVER, mixed)),
        ("three_servers", grid(1, 3, 12, Rule::THREE_SERVERS, even)),
        (
            "three_dcs_two_servers",
            grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even),
        ),
        (
            "three_dcs_three_servers",
            grid(3, 3, 12, Rule::THREE_DCS, even),
        ),
        ("four_dcs_two_servers", grid(4, 2, 12, Rule::MANY_DCS, even)),
        (
            "dc_three_out",
            grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, |k| {
                if k > 48 {
                    (16_000, DiskState::Out, 1000)
                } else {
                    even(k)
                }
            }),
        ),
    ]
}

/// One group's bytes in the digest: the loosening steps, then the 6 disk ids little endian; a
/// group that cannot be placed is 255 and zeros.
fn encode(p: Option<&Placement>) -> Vec<u8> {
    let mut v = Vec::with_capacity(25);
    match p {
        Some(p) => {
            v.push(p.relax);
            for d in p.disks {
                v.extend_from_slice(&d.to_le_bytes());
            }
        }
        None => {
            v.push(255);
            v.extend_from_slice(&[0u8; 24]);
        }
    }
    v
}

pub fn digest(map: &ClusterMap) -> String {
    let placer = Placer::new(map);
    let mut h = Sha256::new();
    for pg in 0..PG_COUNT {
        h.update(encode(placer.place(pg).ok().as_ref()));
    }
    crate::hex(&h.finalize())
}

const SAMPLE_PGS: [u32; 8] = [0, 1, 2, 77, 4095, 8191, 12345, 16383];

/// (map, the placements of SAMPLE_PGS with their loosening, candidates(77, position 2, 5),
/// SHA-256 over all 16,384 placements)
#[allow(clippy::type_complexity)]
const VECTORS: [(&str, [([u32; 6], u8); 8], [u32; 5], &str); 7] = [
    (
        "one_server",
        [
            ([5, 7, 3, 9, 1, 6], 0),
            ([5, 4, 2, 11, 12, 6], 0),
            ([5, 3, 1, 11, 6, 4], 0),
            ([12, 2, 4, 11, 6, 9], 0),
            ([4, 12, 2, 11, 7, 10], 0),
            ([7, 4, 2, 1, 9, 11], 0),
            ([6, 2, 5, 1, 8, 3], 0),
            ([5, 9, 12, 8, 3, 7], 0),
        ],
        [4, 7, 10, 5, 1],
        "104a79bdb83d82b312057e9f20d00d353d700a9690b01d3f518a7131e7037a43",
    ),
    (
        "one_server_mixed",
        [
            ([12, 7, 3, 9, 1, 11], 0),
            ([7, 4, 2, 11, 12, 6], 0),
            ([7, 3, 1, 11, 6, 4], 0),
            ([9, 2, 4, 11, 12, 6], 0),
            ([3, 12, 2, 11, 7, 10], 0),
            ([7, 4, 2, 1, 9, 11], 0),
            ([7, 2, 4, 1, 8, 6], 0),
            ([1, 9, 12, 8, 3, 7], 0),
        ],
        [4, 7, 10, 1, 3],
        "ec46cab77b3f487e108c5129db56d3c8083e48756ef717f382b12b92b2b5cbed",
    ),
    (
        "three_servers",
        [
            ([5, 14, 22, 30, 33, 6], 0),
            ([5, 4, 35, 16, 17, 29], 0),
            ([34, 4, 20, 11, 18, 30], 0),
            ([26, 2, 20, 22, 30, 9], 0),
            ([7, 28, 2, 33, 22, 16], 0),
            ([18, 27, 28, 1, 9, 20], 0),
            ([21, 2, 29, 34, 13, 6], 0),
            ([5, 21, 12, 27, 30, 20], 0),
        ],
        [20, 21, 19, 15, 16],
        "43bfcce3c473728e16c0c59444fd8825e9ff178f4d58283929e38f33ad2313fa",
    ),
    (
        "three_dcs_two_servers",
        [
            ([33, 14, 52, 62, 1, 47], 0),
            ([39, 4, 61, 34, 17, 53], 0),
            ([14, 40, 64, 11, 35, 54], 0),
            ([26, 2, 20, 71, 57, 43], 0),
            ([32, 57, 2, 14, 64, 48], 0),
            ([18, 54, 64, 42, 9, 34], 0),
            ([39, 2, 29, 52, 13, 72], 0),
            ([13, 39, 12, 27, 49, 72], 0),
        ],
        [20, 21, 19, 15, 16],
        "770df082d869decd92f768c0952a123a925c7b9eb4b87ab44a2583b5f95cb3ea",
    ),
    (
        "three_dcs_three_servers",
        [
            ([43, 33, 80, 86, 1, 61], 0),
            ([51, 4, 73, 46, 17, 85], 0),
            ([34, 61, 99, 11, 37, 80], 0),
            ([49, 28, 20, 86, 75, 43], 0),
            ([48, 93, 2, 33, 107, 65], 0),
            ([31, 82, 100, 71, 24, 54], 0),
            ([55, 15, 46, 88, 8, 78], 0),
            ([33, 50, 22, 68, 81, 102], 0),
        ],
        [20, 4, 7, 11, 10],
        "f4fc4018166e686b4bc231ebdb9a3b857bd44dbd2b728ed19dd88b76789414cc",
    ),
    (
        "four_dcs_two_servers",
        [
            ([74, 33, 22, 62, 55, 6], 0),
            ([51, 4, 19, 91, 76, 29], 0),
            ([34, 61, 37, 11, 78, 54], 0),
            ([26, 90, 69, 22, 75, 43], 0),
            ([48, 21, 73, 11, 26, 86], 0),
            ([44, 70, 17, 93, 9, 54], 0),
            ([73, 61, 29, 1, 90, 49], 0),
            ([93, 21, 76, 68, 3, 30], 0),
        ],
        [69, 66, 68, 4, 7],
        "b30fc419a5ea82bb51a92201d101c39983849d24838daa06f8ae94e5f8ee6cba",
    ),
    (
        "dc_three_out",
        [
            ([33, 14, 25, 13, 1, 47], 2),
            ([39, 4, 19, 34, 17, 38], 2),
            ([14, 40, 20, 11, 35, 30], 2),
            ([26, 2, 20, 44, 11, 43], 2),
            ([32, 12, 2, 14, 26, 48], 2),
            ([18, 4, 28, 42, 9, 34], 2),
            ([39, 2, 29, 34, 13, 17], 2),
            ([13, 39, 12, 27, 20, 44], 2),
        ],
        [20, 21, 19, 15, 16],
        "4cf29f9d05f89b72e0fadf25c5551ad7d700b3412fe67a39e91e29abb95b0b58",
    ),
];

#[test]
fn the_fixed_point_logarithm_matches_the_reference_values() {
    assert_eq!(neg_log2_q32(1), 32 << 32, "-log2(1 / 2^32) = 32");
    assert_eq!(neg_log2_q32(1 << 32), 0, "-log2(1) = 0");
    assert_eq!(neg_log2_q32(1 << 31), 1 << 32, "-log2(1/2) = 1");
    assert_eq!(neg_log2_q32(3), 130_631_591_367);
    assert_eq!(cost(7, 3, LEVEL_DISK, 11), 9_897_665_874);
}

#[test]
fn a_chunk_id_maps_to_the_same_placement_group_everywhere() {
    let ids: [([u8; 16], u32); 3] = [
        ([0u8; 16], 8427),
        ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], 8435),
        ([0xff; 16], 7800),
    ];
    for (id, pg) in ids {
        assert_eq!(pg_of(&id), pg, "{id:?}");
    }
}

#[test]
fn every_platform_places_the_sample_groups_on_the_same_disks() {
    let maps = maps();
    for (name, sample, cands, _) in VECTORS {
        let (_, map) = maps
            .iter()
            .find(|(n, _)| *n == name)
            .expect("the map exists");
        let placer = Placer::new(map);
        for (pg, (disks, relax)) in SAMPLE_PGS.iter().zip(sample) {
            let p = placer.place(*pg).expect("placeable");
            assert_eq!((p.disks, p.relax), (disks, relax), "{name}, group {pg}");
        }
        let p77 = placer.place(77).expect("placeable");
        assert_eq!(
            placer.candidates(77, &p77, 2, 5),
            cands.to_vec(),
            "{name}: candidates"
        );
    }
}

#[test]
fn every_platform_places_all_16384_groups_the_same() {
    let maps = maps();
    for (name, _, _, want) in VECTORS {
        let (_, map) = maps
            .iter()
            .find(|(n, _)| *n == name)
            .expect("the map exists");
        assert_eq!(digest(map), want, "{name}");
    }
}
