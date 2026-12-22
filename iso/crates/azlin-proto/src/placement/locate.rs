//! Where a chunk's shards lie and how far they are spread, from the map alone: the facts
//! `azctl locate` reports and AzCtl's Locate page draws. Whether a disk actually holds a shard is
//! asked of the nodes separately ([`ChunkWhere`]); the two together say "this data lies on these
//! disks, servers and datacenters, as the rule wants, and the nodes have it".

use serde::{Deserialize, Serialize};

use super::{
    pg_of, ClusterMap, DcId, DiskId, PlaceError, Placement, Placer, ServerId, DATA_SHARDS, SHARDS,
};

/// One shard position of a chunk as the map places it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardPlace {
    pub pos: u8,
    pub disk: DiskId,
    /// The disk's tag in the map (the node names it so).
    pub disk_tag: String,
    pub server: ServerId,
    pub server_name: String,
    pub dc: DcId,
    pub dc_name: String,
}

/// How far a placement is spread: how many different disks, servers and datacenters hold it,
/// the most shards on any one of each, and whether that keeps the map's rule as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spread {
    pub disks: u8,
    pub servers: u8,
    pub datacenters: u8,
    pub max_per_disk: u8,
    pub max_per_server: u8,
    pub max_per_dc: u8,
    /// Every disk distinct and live, no server and no datacenter over the rule's limit.
    pub rule_kept: bool,
}

/// A chunk as the map places it: its group, its six positions and the spread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkPlace {
    /// The chunk id, hex.
    pub chunk: String,
    pub pg: u32,
    pub shards: Vec<ShardPlace>,
    pub spread: Spread,
    /// The loosening the placement needed (0: the rule as written).
    pub relax: u8,
}

/// What a node found for one shard position: the map's home, the disk that holds a live copy
/// (the home or a substitute), and its state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardFound {
    pub pos: u8,
    pub home: Option<DiskId>,
    /// The disk that holds a live copy; none when no reachable disk does.
    pub at: Option<DiskId>,
    /// `ok` (at its home), `substitute` (held elsewhere), `missing`, `unreachable`.
    pub state: String,
    pub len: Option<u32>,
    /// When the copy was written, on the holding node's clock.
    pub written_at: Option<crate::units::UnixSecs<crate::units::NodeClock>>,
}

/// What a node answers for `POST /admin/pg/locate`: the shards of one chunk as it finds them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkWhere {
    pub pg: u32,
    /// The chunk id, hex.
    pub chunk: String,
    pub epoch: u64,
    pub shards: Vec<ShardFound>,
    pub errors: Vec<String>,
}

impl ChunkWhere {
    /// Every shard at its home.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.shards.len() == SHARDS && self.shards.iter().all(|s| s.state == "ok")
    }

    /// Enough shards held to read the chunk: four of six.
    #[must_use]
    pub fn readable(&self) -> bool {
        self.shards.iter().filter(|s| s.at.is_some()).count() >= DATA_SHARDS
    }
}

fn count_u8(n: usize) -> u8 {
    u8::try_from(n).unwrap_or(u8::MAX)
}

/// The spread of `placement` under the placer's map.
#[must_use]
pub fn spread_of(placer: &Placer, placement: &Placement) -> Spread {
    let (max_per_disk, max_per_server, max_per_dc) = placer.spread(placement);
    let mut disks: Vec<DiskId> = placement.disks.to_vec();
    disks.sort_unstable();
    disks.dedup();
    let mut servers: Vec<ServerId> = Vec::new();
    let mut dcs: Vec<DcId> = Vec::new();
    for d in placement.disks {
        if let Some((s, dc)) = placer.location(d) {
            if !servers.contains(&s) {
                servers.push(s);
            }
            if !dcs.contains(&dc) {
                dcs.push(dc);
            }
        }
    }
    Spread {
        disks: count_u8(disks.len()),
        servers: count_u8(servers.len()),
        datacenters: count_u8(dcs.len()),
        max_per_disk,
        max_per_server,
        max_per_dc,
        rule_kept: placer.keeps_rule(placement),
    }
}

/// The six positions of `placement` with their disk, server and datacenter names.
#[must_use]
pub fn shards_of(map: &ClusterMap, placement: &Placement) -> Vec<ShardPlace> {
    placement
        .disks
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let disk = map.disk(*d);
            let server = disk.and_then(|k| map.server(k.server));
            let dc = server.and_then(|s| map.dc(s.dc));
            ShardPlace {
                pos: count_u8(i),
                disk: *d,
                disk_tag: disk.map(|k| k.tag.clone()).unwrap_or_default(),
                server: server.map_or(0, |s| s.id),
                server_name: server.map(|s| s.name.clone()).unwrap_or_default(),
                dc: dc.map_or(0, |x| x.id),
                dc_name: dc.map(|x| x.name.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

/// Where the map places `chunk`.
///
/// # Errors
/// The map cannot place its group (too few live disks).
pub fn locate(
    map: &ClusterMap,
    placer: &Placer,
    chunk: &[u8; 16],
) -> Result<ChunkPlace, PlaceError> {
    let pg = pg_of(chunk);
    let p = placer.place(pg)?;
    Ok(ChunkPlace {
        chunk: crate::hex(chunk),
        pg,
        shards: shards_of(map, &p),
        spread: spread_of(placer, &p),
        relax: p.relax,
    })
}
