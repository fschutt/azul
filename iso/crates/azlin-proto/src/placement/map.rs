//! The cluster map: which datacenters, servers and disks exist, their weights and states, and
//! the rule that says how many shards of a placement group one datacenter or server may hold.
//!
//! The map holds only what placement and dialing need. What only the operator needs (disk
//! serials, providers, IPMI addresses, costs, notes) lives in the sealed operator inventory, so
//! a reader of Turso or of a client's cached map learns nothing about the hardware's owner.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{PG_BITS, SHARDS};

pub type DcId = u32;
/// A server's id is its `nodes.id` in the control plane, so the map and the node rows agree.
pub type ServerId = u32;
/// A disk's id is never reused: a replaced disk gets a new one.
pub type DiskId = u32;

/// The hash of "no previous epoch", for epoch 1.
pub const ZERO_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// Upper bounds a map must stay under. A signed map is still checked against them, so a mistake
/// in `azctl` cannot make every node allocate without bound.
pub const MAX_DCS: usize = 64;
pub const MAX_SERVERS: usize = 1024;
pub const MAX_DISKS: usize = 16_384;
/// Names, addresses and keys are short; anything longer is refused.
pub const MAX_TEXT: usize = 256;
/// A disk's weight may be raised to at most 10x its capacity share (balancing later lowers more
/// than it raises).
pub const MAX_WEIGHT_MILLI: u32 = 10_000;

/// One signed epoch of the map. Placement is a pure function of this and a placement group, so
/// every server, client and the token server agree on where each shard lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterMap {
    /// The cluster (a region, `eu1`): one chain of maps per cluster.
    pub cluster: String,
    /// Strictly increasing; a node never goes back to a lower one.
    pub epoch: u64,
    /// Hex BLAKE3 of the previous epoch's canonical bytes ([`ZERO_HASH`] at epoch 1): the chain a
    /// node checks, so two different maps cannot claim the same history quietly.
    pub prev: String,
    /// When `azctl` made the epoch, unix seconds; shown, never used for ordering.
    pub created_at: i64,
    /// Always [`PG_BITS`] in v1; kept in the map so a later change is an explicit, signed one.
    pub pg_bits: u8,
    /// How many shards one datacenter or server may hold, and which levels are used whole.
    pub rule: Rule,
    /// The datacenters, in any order (placement sorts by id).
    pub dcs: Vec<Dc>,
    /// The servers, each in one of the datacenters.
    pub servers: Vec<Server>,
    /// Every disk ever admitted, `Out` ones included: a disk that left keeps its seat in the
    /// placement and its id is never handed out again.
    pub disks: Vec<Disk>,
    /// The servers that vote in the metadata group.
    #[serde(default)]
    pub meta_voters: Vec<ServerId>,
}

/// The placement rule. A disk never holds two shards of one group; the rule limits the levels
/// above it. Stage 0 (one server) is 6 / 6: the failure domain is the disk. Three datacenters
/// with three or more servers each is 2 / 1, datacenters used whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    /// At most this many shards of a group in one datacenter (1..=6).
    pub max_per_dc: u8,
    /// At most this many shards of a group on one server (1..=max_per_dc).
    pub max_per_server: u8,
    /// Every datacenter takes its share whatever its weight: with three datacenters and 2 per
    /// datacenter each holds a third anyway, and weights there would only shuffle positions.
    #[serde(default)]
    pub whole_dc: bool,
    /// The same for the servers of a datacenter (two servers per datacenter, 1 each).
    #[serde(default)]
    pub whole_server: bool,
}

impl Rule {
    /// One server: shards spread over its disks.
    pub const ONE_SERVER: Rule = Rule {
        max_per_dc: 6,
        max_per_server: 6,
        whole_dc: false,
        whole_server: false,
    };
    /// Three servers in one datacenter, two shards each.
    pub const THREE_SERVERS: Rule = Rule {
        max_per_dc: 6,
        max_per_server: 2,
        whole_dc: false,
        whole_server: true,
    };
    /// Three datacenters with one server each.
    pub const THREE_DCS_ONE_SERVER: Rule = Rule {
        max_per_dc: 2,
        max_per_server: 2,
        whole_dc: true,
        whole_server: true,
    };
    /// Three datacenters with two servers each.
    pub const THREE_DCS_TWO_SERVERS: Rule = Rule {
        max_per_dc: 2,
        max_per_server: 1,
        whole_dc: true,
        whole_server: true,
    };
    /// Three datacenters with three or more servers each.
    pub const THREE_DCS: Rule = Rule {
        max_per_dc: 2,
        max_per_server: 1,
        whole_dc: true,
        whole_server: false,
    };
    /// Four or more datacenters: three of them chosen by weight for each group.
    pub const MANY_DCS: Rule = Rule {
        max_per_dc: 2,
        max_per_server: 1,
        whole_dc: false,
        whole_server: false,
    };

    /// The named stages `azctl map rule <name>` takes.
    pub fn named(name: &str) -> Option<Rule> {
        Some(match name {
            "one-server" => Rule::ONE_SERVER,
            "three-servers" => Rule::THREE_SERVERS,
            "three-dcs-one-server" => Rule::THREE_DCS_ONE_SERVER,
            "three-dcs-two-servers" => Rule::THREE_DCS_TWO_SERVERS,
            "three-dcs" => Rule::THREE_DCS,
            "many-dcs" => Rule::MANY_DCS,
            _ => return None,
        })
    }

    /// The stage's name, or `custom`.
    pub fn name(&self) -> &'static str {
        const ALL: [(&str, Rule); 6] = [
            ("one-server", Rule::ONE_SERVER),
            ("three-servers", Rule::THREE_SERVERS),
            ("three-dcs-one-server", Rule::THREE_DCS_ONE_SERVER),
            ("three-dcs-two-servers", Rule::THREE_DCS_TWO_SERVERS),
            ("three-dcs", Rule::THREE_DCS),
            ("many-dcs", Rule::MANY_DCS),
        ];
        ALL.iter()
            .find(|(_, r)| r == self)
            .map(|(n, _)| *n)
            .unwrap_or("custom")
    }

    /// The limits after `relax` loosening steps, innermost level first: step 1 allows one more
    /// shard per server, step 2 one more per datacenter as well, and so on up to 6 / 6. A
    /// placement loosens only as far as it must to find room for all 6 shards (a whole server or
    /// datacenter out); a disk never takes two shards of one group.
    pub fn limits(&self, relax: u8) -> (u8, u8) {
        let dc = self.max_per_dc.saturating_add(relax / 2).min(SHARDS as u8);
        let server = self
            .max_per_server
            .saturating_add(relax.saturating_add(1) / 2)
            .min(SHARDS as u8);
        (dc, server)
    }
}

/// The loosening steps there are: from 1 / 1 every limit reaches 6 by step 10.
pub const MAX_RELAX: u8 = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dc {
    /// Never reused, like every id of the map.
    pub id: DcId,
    /// The operator's name for it (`ams1`).
    pub name: String,
    /// The metro region it is in (`ams`): three datacenters may share one.
    #[serde(default)]
    pub metro: String,
}

/// Whether a server is one of the cluster. Its disks do not say so: a server whose only disk is being
/// replaced has none in either, and goes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerState {
    #[default]
    Member,
    /// The operator took it out (`server remove`, a replace). It stays in the map for the ids of its
    /// disks; the others let it in no more and do not call it.
    Removed,
}

impl ServerState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ServerState::Member => "member",
            ServerState::Removed => "removed",
        }
    }
}

/// A server as placement and dialing need it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    /// The node id (`nodes.id`).
    pub id: ServerId,
    /// The datacenter it stands in: the failure domain the rule's datacenter limit counts.
    pub dc: DcId,
    /// The operator's name for it (`ams1-s1`).
    pub name: String,
    /// The node's Ed25519 identity, base64: what shard RPCs and receipts are checked against.
    pub sign_pubkey: String,
    /// Whether it is still a server of the cluster.
    #[serde(default)]
    pub state: ServerState,
    /// host:port of its cluster RPC.
    pub cluster_addr: String,
    /// Its direct URL for clients.
    #[serde(default)]
    pub public_url: String,
}

/// A disk as placement needs it. The node finds its own disks by `tag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    /// Never reused: a replaced disk gets a new one, so old shards are never looked for on it.
    pub id: DiskId,
    /// The server it is in: the failure domain the rule's server limit counts.
    pub server: ServerId,
    /// The node's tag for the physical disk ([`crate::inventory::disk_tag`]): derived from the
    /// serial with a key only the node has, so the map does not carry serials.
    pub tag: String,
    /// Usable size in GB (10^9 bytes): the weight's base.
    pub capacity_gb: u32,
    /// Whether it takes shards (`In`), gives them away (`Draining`), or neither.
    pub state: DiskState,
    /// 1000 = the full share for its capacity; lower for a suspect or overfull disk.
    pub weight_milli: u32,
}

/// Only `In` disks receive shards. A draining disk keeps serving what it holds until its shards
/// are copied away, so taking a disk out never lowers redundancy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiskState {
    /// Known, untested.
    New,
    /// Being written and read end to end before it gets data.
    BurnIn,
    /// Takes shards.
    In,
    /// Weight 0: its shards are copied away while it still serves reads.
    Draining,
    /// Gone (failed or retired); its id is never reused.
    Out,
}

impl DiskState {
    pub fn as_str(self) -> &'static str {
        match self {
            DiskState::New => "new",
            DiskState::BurnIn => "burn-in",
            DiskState::In => "in",
            DiskState::Draining => "draining",
            DiskState::Out => "out",
        }
    }

    pub fn parse(s: &str) -> Option<DiskState> {
        Some(match s.trim() {
            "new" => DiskState::New,
            "burn-in" | "burnin" => DiskState::BurnIn,
            "in" => DiskState::In,
            "draining" => DiskState::Draining,
            "out" => DiskState::Out,
            _ => return None,
        })
    }

    /// The moves the operator may make. Every state may go `Out` (a disk can die at any time);
    /// a disk never comes back from `Out` (its replacement is a new disk with a new id).
    pub fn may_become(self, next: DiskState) -> bool {
        use DiskState::*;
        if self == next {
            return true;
        }
        matches!(
            (self, next),
            (New, BurnIn)
                | (BurnIn, In)
                | (BurnIn, New)
                | (In, Draining)
                | (Draining, In)
                | (_, Out)
        ) && self != Out
    }

    /// Whether `next` follows in any number of moves [`DiskState::may_become`] allows: what a node
    /// that missed epochs checks between the map it holds and the newest (TESTREVIEW27). A disk
    /// with data never reaches burn-in or new again, and nothing leaves `Out`.
    pub fn may_reach(self, next: DiskState) -> bool {
        use DiskState::*;
        let all = [New, BurnIn, In, Draining, Out];
        let mut seen = vec![self];
        let mut i = 0;
        while let Some(&at) = seen.get(i) {
            i += 1;
            for n in all {
                if at.may_become(n) && !seen.contains(&n) {
                    seen.push(n);
                }
            }
        }
        seen.contains(&next)
    }
}

impl Disk {
    /// The disk's placement weight: `capacity_gb * weight_milli / 1000` while `In`, else 0.
    pub fn weight(&self) -> u64 {
        if self.state != DiskState::In {
            return 0;
        }
        self.nominal_weight()
    }

    /// The weight its seat keeps in the placement's first pass: `capacity_gb * weight_milli /
    /// 1000` for a disk that is or was `In` (`Draining`, `Out` included), 0 for one that never
    /// took data. A disk that leaves keeps its seat so the other disks' positions stay where they
    /// are; only its own positions move to substitutes.
    pub fn nominal_weight(&self) -> u64 {
        match self.state {
            DiskState::New | DiskState::BurnIn => 0,
            DiskState::In | DiskState::Draining | DiskState::Out => {
                u64::from(self.capacity_gb) * u64::from(self.weight_milli) / 1000
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MapError {
    #[error("the map is invalid: {0}")]
    Invalid(String),
}

fn invalid<T>(why: impl Into<String>) -> Result<T, MapError> {
    Err(MapError::Invalid(why.into()))
}

fn text_ok(what: &str, s: &str) -> Result<(), MapError> {
    if s.len() > MAX_TEXT || s.chars().any(|c| c.is_control()) {
        return invalid(format!(
            "{what} is longer than {MAX_TEXT} bytes or has control characters"
        ));
    }
    Ok(())
}

/// A cluster name: 1 to 32 of `a-z`, `0-9`, `-`.
pub fn cluster_name_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl ClusterMap {
    /// An empty first epoch of `cluster` with `rule`.
    pub fn first(cluster: &str, rule: Rule, created_at: i64) -> ClusterMap {
        ClusterMap {
            cluster: cluster.to_string(),
            epoch: 1,
            prev: ZERO_HASH.to_string(),
            created_at,
            pg_bits: PG_BITS,
            rule,
            dcs: Vec::new(),
            servers: Vec::new(),
            disks: Vec::new(),
            meta_voters: Vec::new(),
        }
    }

    /// Everything a node checks before it uses a map, signed or not: sizes, unique ids, every
    /// reference resolves, the rule makes sense. A map that fails is never used.
    pub fn validate(&self) -> Result<(), MapError> {
        if !cluster_name_ok(&self.cluster) {
            return invalid("the cluster name is 1-32 of a-z, 0-9 and -");
        }
        if self.epoch == 0 || i64::try_from(self.epoch).is_err() {
            return invalid("epochs start at 1 and stay below 2^63");
        }
        if self.prev.len() != 64 || !self.prev.bytes().all(|b| b.is_ascii_hexdigit()) {
            return invalid("prev is not 64 hex characters");
        }
        if self.pg_bits != PG_BITS {
            return invalid(format!("pg_bits is {} (v1 has {PG_BITS})", self.pg_bits));
        }
        let r = self.rule;
        if !(1..=SHARDS as u8).contains(&r.max_per_dc)
            || !(1..=r.max_per_dc).contains(&r.max_per_server)
        {
            return invalid("the rule needs 1 <= max_per_server <= max_per_dc <= 6");
        }
        if self.dcs.len() > MAX_DCS
            || self.servers.len() > MAX_SERVERS
            || self.disks.len() > MAX_DISKS
        {
            return invalid(format!(
                "at most {MAX_DCS} datacenters, {MAX_SERVERS} servers and {MAX_DISKS} disks"
            ));
        }
        let mut dcs = BTreeSet::new();
        for d in &self.dcs {
            text_ok("a datacenter name", &d.name)?;
            text_ok("a metro", &d.metro)?;
            if !dcs.insert(d.id) {
                return invalid(format!("datacenter {} is listed twice", d.id));
            }
        }
        let mut servers = BTreeSet::new();
        for s in &self.servers {
            text_ok("a server name", &s.name)?;
            text_ok("a server key", &s.sign_pubkey)?;
            text_ok("a cluster address", &s.cluster_addr)?;
            text_ok("a public URL", &s.public_url)?;
            if !dcs.contains(&s.dc) {
                return invalid(format!(
                    "server {} is in datacenter {}, which is not in the map",
                    s.id, s.dc
                ));
            }
            if !servers.insert(s.id) {
                return invalid(format!("server {} is listed twice", s.id));
            }
            match s.state {
                ServerState::Member => {}
                ServerState::Removed => {
                    if let Some(k) = self.disks_of(s.id).find(|k| k.state != DiskState::Out) {
                        return invalid(format!(
                            "server {} is removed, and its disk {} is still {}",
                            s.id,
                            k.id,
                            k.state.as_str()
                        ));
                    }
                    if self.meta_voters.contains(&s.id) {
                        return invalid(format!(
                            "server {} is removed, and still a voter of the metadata group",
                            s.id
                        ));
                    }
                }
            }
        }
        let mut disks = BTreeSet::new();
        let mut tags: BTreeMap<(ServerId, &str), DiskId> = BTreeMap::new();
        for k in &self.disks {
            text_ok("a disk tag", &k.tag)?;
            if !servers.contains(&k.server) {
                return invalid(format!(
                    "disk {} is on server {}, which is not in the map",
                    k.id, k.server
                ));
            }
            if !disks.insert(k.id) {
                return invalid(format!("disk {} is listed twice", k.id));
            }
            if k.weight_milli > MAX_WEIGHT_MILLI {
                return invalid(format!(
                    "disk {}: weight_milli above {MAX_WEIGHT_MILLI}",
                    k.id
                ));
            }
            if k.state != DiskState::Out {
                if let Some(other) = tags.insert((k.server, k.tag.as_str()), k.id) {
                    return invalid(format!(
                        "disks {other} and {} on server {} have the same tag",
                        k.id, k.server
                    ));
                }
            }
        }
        for v in &self.meta_voters {
            if !servers.contains(v) {
                return invalid(format!("metadata voter {v} is not a server of the map"));
            }
        }
        Ok(())
    }

    pub fn dc(&self, id: DcId) -> Option<&Dc> {
        self.dcs.iter().find(|d| d.id == id)
    }

    pub fn server(&self, id: ServerId) -> Option<&Server> {
        self.servers.iter().find(|s| s.id == id)
    }

    pub fn disk(&self, id: DiskId) -> Option<&Disk> {
        self.disks.iter().find(|k| k.id == id)
    }

    pub fn disk_mut(&mut self, id: DiskId) -> Option<&mut Disk> {
        self.disks.iter_mut().find(|k| k.id == id)
    }

    /// The map as a node acts on it while its disk monitor advises draining `disks`: those of
    /// them that are In count as Draining (their positions move to new homes, they keep serving
    /// reads until emptied). The signed map is not changed; the operator's `disk state` makes
    /// it lasting.
    #[must_use]
    pub fn with_draining(&self, disks: &BTreeSet<DiskId>) -> ClusterMap {
        let mut m = self.clone();
        for k in m.disks.iter_mut() {
            if k.state == DiskState::In && disks.contains(&k.id) {
                k.state = DiskState::Draining;
            }
        }
        m
    }

    /// The datacenter a disk is in.
    pub fn dc_of_disk(&self, id: DiskId) -> Option<DcId> {
        let k = self.disk(id)?;
        Some(self.server(k.server)?.dc)
    }

    /// The disks of one server.
    pub fn disks_of(&self, server: ServerId) -> impl Iterator<Item = &Disk> {
        self.disks.iter().filter(move |k| k.server == server)
    }

    /// A server's weight: the sum of its disks'.
    pub fn server_weight(&self, server: ServerId) -> u64 {
        self.disks_of(server).map(Disk::weight).sum()
    }

    /// A datacenter's weight: the sum of its servers'.
    pub fn dc_weight(&self, dc: DcId) -> u64 {
        self.servers
            .iter()
            .filter(|s| s.dc == dc)
            .map(|s| self.server_weight(s.id))
            .sum()
    }

    /// Disks that take shards now.
    pub fn in_disks(&self) -> usize {
        self.disks.iter().filter(|k| k.weight() > 0).count()
    }

    /// The next free ids: one more than the highest ever used. Disk ids include `Out` disks,
    /// which stay in the map, so an id is never handed out twice.
    pub fn next_disk_id(&self) -> DiskId {
        self.disks
            .iter()
            .map(|k| k.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    pub fn next_dc_id(&self) -> DcId {
        self.dcs
            .iter()
            .map(|d| d.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// The servers of the cluster: every one of the map but the removed ones, which it goes on listing.
    /// Whoever is asked, waited for or counted is one of these. The map's disks do not say who is one: a
    /// server whose only disk is being replaced goes on.
    pub fn members(&self) -> impl Iterator<Item = &Server> {
        self.servers.iter().filter(|s| match s.state {
            ServerState::Member => true,
            ServerState::Removed => false,
        })
    }

    /// The next epoch's map: the same content, `epoch + 1`, `prev` = this epoch's hash.
    pub fn successor(&self, created_at: i64) -> ClusterMap {
        let mut next = self.clone();
        next.epoch = self.epoch.saturating_add(1);
        next.prev = super::sign::map_hash_hex(self);
        next.created_at = created_at;
        next
    }
}
