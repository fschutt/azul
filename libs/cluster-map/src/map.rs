//! The cluster map: which datacenters, servers and disks exist, their weights and states, the
//! rules that say how many shards of a placement group one datacenter or server may hold, who may
//! vote in the metadata group, and the public keys that everybody checks something with.
//!
//! The map holds only what placement, dialing and checking need. What only the operator needs (disk
//! serials, providers, IPMI addresses, costs, notes) lives in the sealed operator inventory, so
//! a reader of Turso or of a client's cached map learns nothing about the hardware's owner.
//!
//! No field has a default and none is unknown: a map with a field more or a field less is refused
//! (`deny_unknown_fields`), so nobody reads half of what the operator signed.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::SocketAddr;

/// The kinds of accounts, as the registry has them.
pub use azlin_seams::vocab::AccountKind;
use azul_crypto::kem::KemPublic;
use serde::{Deserialize, Serialize};

use crate::keys::PublicKeys;
use crate::names::{BoxId, ClusterName, LinkId, MapHash, RootId};
use crate::pay_at::PayAt;
use crate::time_servers::TimeServers;
use crate::{DATA_SHARDS, PARITY_SHARDS, PG_BITS, SHARDS};

pub type DcId = u32;
/// A server's id is its `nodes.id` in the control plane, so the map and the node rows agree.
pub type ServerId = u32;
/// A disk's id is never reused: a replaced disk gets a new one.
pub type DiskId = u32;

/// The number of the form of a map: which fields it has. A program reads it before the fields, so it
/// can tell a map of a later release from a broken one. The number of the form goes up with every
/// field; an older form is not read.
pub const FORM: u32 = 2;

/// The formats that a node may write: every program of this release reads and writes the first one.
/// The operator raises the number of the map when every server runs a release that knows the next.
pub const CLUSTER_VERSION: u32 = 1;
/// The placement function of this program. A map that asks for another one is refused: a reader that
/// guesses looks for every piece in the wrong place.
pub const PLACEMENT_VERSION: u32 = 1;

/// Upper bounds a map must stay under. A signed map is still checked against them, so a mistake
/// in `azctl` cannot make every node allocate without bound.
pub const MAX_DCS: usize = 64;
pub const MAX_SERVERS: usize = 1024;
pub const MAX_DISKS: usize = 16_384;
/// The storage classes of one map.
pub const MAX_CLASSES: usize = 16;
/// The pieces one class may cut a chunk into, spare ones included.
pub const MAX_PIECES: u8 = 32;
/// The keys of the metadata groups, those that are no longer trusted included, and the payments keys.
pub const MAX_KEYS: usize = 256;
/// Names, addresses and keys are short; anything longer is refused.
pub const MAX_TEXT: usize = 256;
/// A disk's weight may be raised to at most 10x its capacity share (balancing later lowers more
/// than it raises).
pub const MAX_WEIGHT_MILLI: u32 = 10_000;

/// One signed epoch of the map. Placement is a pure function of this and a placement group, so
/// every server, client and the token server agree on where each shard lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClusterMap {
    /// The cluster (a region, `eu1`): one chain of maps per cluster.
    pub cluster: String,
    /// Who runs it, as an app shows it to a person before the first connection (`Azlin`).
    pub operator: String,
    /// The root key that vouches for the keys this map is signed with. It never changes along the
    /// chain: another root is another cluster.
    pub root: RootId,
    /// Strictly increasing; a node never goes back to a lower one.
    pub epoch: u64,
    /// The hash of the previous epoch's signed text ([`MapHash::NONE`] at epoch 1): the chain a
    /// node checks, so two different maps cannot claim the same history quietly.
    pub prev: MapHash,
    /// When `azctl` made the epoch, unix seconds; shown, never used for ordering.
    pub created_at: i64,
    /// The formats that nodes may write ([`CLUSTER_VERSION`]). It never goes back: a server of the old
    /// release could not read what was written since.
    pub cluster_version: u32,
    /// Which placement function readers and writers use ([`PLACEMENT_VERSION`]).
    pub placement_version: u32,
    /// Always [`PG_BITS`] in v1; kept in the map so a later change is an explicit, signed one.
    pub pg_bits: u8,
    /// Into how many pieces a chunk is cut and how they are spread, by the name of the class.
    pub classes: Classes,
    /// The datacenters, in any order (placement sorts by id).
    pub dcs: Vec<Dc>,
    /// The servers, each in one of the datacenters.
    pub servers: Vec<Server>,
    /// Every disk ever admitted, `Out` ones included: a disk that left keeps its seat in the
    /// placement and its id is never handed out again.
    pub disks: Vec<Disk>,
    /// How many servers vote in the metadata group.
    pub voters: VoterCount,
    /// How many different servers have to sign that they hold their part of an object before an app calls it stored, and frees the only
    /// other copy. With one server it is 1: nobody else can say it. [`ClusterMap::receipts_by_rule`] works it out.
    pub receipts_needed: u8,
    /// The servers that may vote in it, by the operator's choice. Empty: every server of the cluster.
    pub meta_eligible: Vec<ServerId>,
    /// The identity keys of the metadata groups: each certifies the keys that sign credentials.
    pub groups: Vec<GroupKey>,
    /// How far the keys of each metadata group are counted, one entry for each group. Group 0 is always
    /// there.
    pub key_numbers: Vec<GroupNumbers>,
    /// The payments keys: they sign what a customer has paid for, and nothing else.
    pub payments: Vec<PaymentsKey>,
    /// How somebody gets an account.
    pub sign_up: SignUp,
    /// Where somebody pays.
    pub pay_at: PayAt,
    /// Whom the servers ask for the time.
    pub time_servers: TimeServers,
    /// The servers that an app is told first, before it holds the map.
    pub seeds: Vec<ServerId>,
}

/// How many servers vote in the metadata group. Two or four would stop with the first server that is
/// gone, just as one or three do, and cost a write more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum VoterCount {
    /// One server decides alone.
    One,
    /// One of three may be gone.
    Three,
    /// Two of five may be gone.
    Five,
}

impl VoterCount {
    #[must_use]
    pub const fn count(self) -> usize {
        match self {
            VoterCount::One => 1,
            VoterCount::Three => 3,
            VoterCount::Five => 5,
        }
    }

    /// The most voters that `eligible` servers can be.
    #[must_use]
    pub const fn at_most(eligible: usize) -> VoterCount {
        match eligible {
            0..=2 => VoterCount::One,
            3 | 4 => VoterCount::Three,
            _ => VoterCount::Five,
        }
    }
}

impl TryFrom<u8> for VoterCount {
    type Error = String;

    fn try_from(count: u8) -> Result<VoterCount, String> {
        match count {
            1 => Ok(VoterCount::One),
            3 => Ok(VoterCount::Three),
            5 => Ok(VoterCount::Five),
            other => Err(format!(
                "{other} servers vote in the metadata group: it is 1, 3 or 5"
            )),
        }
    }
}

impl From<VoterCount> for u8 {
    fn from(voters: VoterCount) -> u8 {
        match voters {
            VoterCount::One => 1,
            VoterCount::Three => 3,
            VoterCount::Five => 5,
        }
    }
}

/// The identity key of one metadata group, and when it is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupKey {
    /// The number of the metadata group; the first one is 0.
    pub group: u16,
    pub key: PublicKeys,
    /// The first second it is trusted.
    pub from: i64,
    /// The first second it is no longer trusted; `null` until it is replaced.
    pub until: Option<i64>,
}

/// How far the keys of one metadata group are counted. No number is ever lower in a later map.
///
/// Every server that votes keeps these numbers outside the group's database, and one that joins takes
/// them from here. An example: key 5 was stolen and key 6 replaced it, then the database is set back
/// to last week, when key 5 was the good one. A server that knows "keys sign from 6 on" does not open
/// key 5 again, whatever the database says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupNumbers {
    /// The number of the metadata group; the first one is 0.
    pub group: u16,
    /// The identity key ([`GroupKey`]): it certifies the credential keys.
    pub identity: KeyNumbers,
    /// The key that signs credentials.
    pub credential: KeyNumbers,
}

/// The numbers of one kind of key. The first key has number 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyNumbers {
    /// The highest number that a key ever got; 0 while there was none.
    pub given_out: u32,
    /// The lowest number that may still sign; one above `given_out` when no key may.
    pub signs_from: u32,
}

impl GroupNumbers {
    /// The numbers of a group that has had no key yet.
    #[must_use]
    pub const fn none_yet(group: u16) -> GroupNumbers {
        GroupNumbers {
            group,
            identity: KeyNumbers::NONE_YET,
            credential: KeyNumbers::NONE_YET,
        }
    }

    /// Whether one of the four numbers of `next` is lower than here.
    #[must_use]
    pub const fn falls_to(&self, next: &GroupNumbers) -> bool {
        self.identity.falls_to(next.identity) || self.credential.falls_to(next.credential)
    }
}

impl KeyNumbers {
    /// There was no key of this kind yet.
    pub const NONE_YET: KeyNumbers = KeyNumbers {
        given_out: 0,
        signs_from: 0,
    };

    const fn falls_to(self, next: KeyNumbers) -> bool {
        next.given_out < self.given_out || next.signs_from < self.signs_from
    }
}

impl std::fmt::Display for GroupNumbers {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "identity key {}, credential key {}",
            self.identity, self.credential
        )
    }
}

impl std::fmt::Display for KeyNumbers {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            out,
            "{} (signs from {} on)",
            self.given_out, self.signs_from
        )
    }
}

/// A payments key, and when it is trusted. It never signs a map, so a stolen one adds no server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentsKey {
    pub key: PublicKeys,
    /// The first second it is trusted.
    pub from: i64,
    /// The first second it is no longer trusted; `null` until it is replaced.
    pub until: Option<i64>,
}

/// How somebody gets an account in this cluster. A free account comes with no paper, so the operator's word for it stands in the map, which
/// every voter of the metadata group checks: a server that somebody took over gives no storage away.
///
/// Written `"paid"`, `"invited"`, or `{"free":{"kind":"personal","bytes":5000000000,"seats":1}}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignUp {
    /// Whoever pays, with the paper of the payments key.
    Paid,
    /// Whoever has an invitation, a paper of the operator. This is how every cluster begins.
    Invited,
    /// Whoever asks gets this much. The other two ways are open as well.
    Free(FreeAccount),
}

impl SignUp {
    /// A free account without room or without a person is a slip of the operator: nobody could use it.
    ///
    /// # Errors
    /// Such a one.
    pub fn check(self) -> Result<(), MapError> {
        match self {
            SignUp::Free(FreeAccount { bytes: 0, .. } | FreeAccount { seats: 0, .. }) => {
                invalid("a free account has at least one byte and one seat")
            }
            SignUp::Free(_) | SignUp::Paid | SignUp::Invited => Ok(()),
        }
    }
}

/// What an account has that nobody paid for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreeAccount {
    /// Written as its word, `personal`.
    #[serde(with = "account_kind")]
    pub kind: AccountKind,
    /// How much can be stored.
    pub bytes: u64,
    /// How many people can belong to it.
    pub seats: u32,
}

/// The word of the kind of an account in a map.
mod account_kind {
    use super::AccountKind;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(kind: &AccountKind, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(kind.as_str())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<AccountKind, D::Error> {
        let word = String::deserialize(from)?;
        word.parse().map_err(serde::de::Error::custom)
    }
}

/// The storage classes. `standard` is always there and always the first: a map without it cannot be
/// made and does not read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<StorageClass>", into = "Vec<StorageClass>")]
pub struct Classes {
    standard: StorageClass,
    more: Vec<StorageClass>,
}

/// One storage class: how a chunk is cut, and how its pieces are spread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageClass {
    /// 1 to 32 of `a-z`, `0-9`, `-`.
    pub name: String,
    /// The pieces that together give the data back.
    pub k: u8,
    /// The spare pieces: so many may be lost.
    pub m: u8,
    pub rule: Rule,
}

/// The class every chunk is stored in today.
pub const STANDARD: &str = "standard";

impl StorageClass {
    /// The pieces of one chunk.
    #[must_use]
    pub const fn pieces(&self) -> u8 {
        self.k.saturating_add(self.m)
    }

    fn check(&self) -> Result<(), MapError> {
        if !cluster_name_ok(&self.name) {
            return invalid("the name of a storage class is 1-32 of a-z, 0-9 and -");
        }
        let pieces = self.pieces();
        if self.k == 0 || pieces > MAX_PIECES {
            return invalid(format!(
                "class {}: {} pieces with data and {} spare ones (at least one with data, at most {MAX_PIECES} in all)",
                self.name, self.k, self.m
            ));
        }
        let r = self.rule;
        if !(1..=pieces).contains(&r.max_per_dc) || !(1..=r.max_per_dc).contains(&r.max_per_server)
        {
            return invalid(format!(
                "class {}: the rule needs 1 <= max_per_server <= max_per_dc <= {pieces}",
                self.name
            ));
        }
        Ok(())
    }
}

impl Classes {
    /// `standard` alone, spread by `rule`.
    #[must_use]
    pub fn standard_by(rule: Rule) -> Classes {
        Classes {
            standard: StorageClass {
                name: STANDARD.to_string(),
                k: DATA_SHARDS as u8,
                m: PARITY_SHARDS as u8,
                rule,
            },
            more: Vec::new(),
        }
    }

    #[must_use]
    pub const fn standard(&self) -> &StorageClass {
        &self.standard
    }

    /// Every class, `standard` first.
    pub fn iter(&self) -> impl Iterator<Item = &StorageClass> {
        std::iter::once(&self.standard).chain(&self.more)
    }

    /// The same classes and one more.
    ///
    /// # Errors
    /// A class of that name is there, or the class makes no sense.
    pub fn with(mut self, class: StorageClass) -> Result<Classes, MapError> {
        self.more.push(class);
        self.check()?;
        Ok(self)
    }

    fn check(&self) -> Result<(), MapError> {
        let s = &self.standard;
        if s.name != STANDARD {
            return invalid("the first storage class is `standard`");
        }
        if usize::from(s.k) != DATA_SHARDS || usize::from(s.m) != PARITY_SHARDS {
            return invalid(format!(
                "class standard has {DATA_SHARDS} pieces with data and {PARITY_SHARDS} spare ones, not {} and {}",
                s.k, s.m
            ));
        }
        if self.more.len() >= MAX_CLASSES {
            return invalid(format!("at most {MAX_CLASSES} storage classes"));
        }
        let mut names = BTreeSet::new();
        for class in self.iter() {
            class.check()?;
            if !names.insert(class.name.as_str()) {
                return invalid(format!("storage class {} is listed twice", class.name));
            }
        }
        Ok(())
    }
}

impl TryFrom<Vec<StorageClass>> for Classes {
    type Error = MapError;

    fn try_from(classes: Vec<StorageClass>) -> Result<Classes, MapError> {
        let mut classes = classes.into_iter();
        let Some(standard) = classes.next() else {
            return invalid("the map has no storage class");
        };
        let out = Classes {
            standard,
            more: classes.collect(),
        };
        out.check()?;
        Ok(out)
    }
}

impl From<Classes> for Vec<StorageClass> {
    fn from(classes: Classes) -> Vec<StorageClass> {
        std::iter::once(classes.standard)
            .chain(classes.more)
            .collect()
    }
}

/// The placement rule. A disk never holds two shards of one group; the rule limits the levels
/// above it. Stage 0 (one server) is 6 / 6: the failure domain is the disk. Three datacenters
/// with three or more servers each is 2 / 1, datacenters used whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// At most this many shards of a group in one datacenter (1..=6).
    pub max_per_dc: u8,
    /// At most this many shards of a group on one server (1..=max_per_dc).
    pub max_per_server: u8,
    /// Every datacenter takes its share whatever its weight: with three datacenters and 2 per
    /// datacenter each holds a third anyway, and weights there would only shuffle positions.
    pub whole_dc: bool,
    /// The same for the servers of a datacenter (two servers per datacenter, 1 each).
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
#[serde(deny_unknown_fields)]
pub struct Dc {
    /// Never reused, like every id of the map.
    pub id: DcId,
    /// The operator's name for it (`ams1`).
    pub name: String,
    /// The metro region it is in (`ams`): three datacenters may share one.
    pub metro: String,
}

/// Whether a server is one of the cluster. Its disks do not say so: a server whose only disk is being
/// replaced has none in either, and goes on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ServerState {
    #[default]
    Member,
    /// The operator took it out (`server remove`, a replace), for good: no later map makes it a server
    /// again, and its key joins no more under another number either. It stays in the map for the ids of
    /// its disks and for its key; the others let it in no more and do not call it.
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
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The node id (`nodes.id`).
    pub id: ServerId,
    /// The datacenter it stands in: the failure domain the rule's datacenter limit counts.
    pub dc: DcId,
    /// The operator's name for it (`ams1-s1`).
    pub name: String,
    /// The node's Ed25519 identity, base64: what shard RPCs and receipts are checked against.
    pub sign_pubkey: String,
    /// The key it proves itself with on the links between the servers and to an app (`azlin/1`).
    pub link: LinkId,
    /// The key that secrets for this server are sealed to, such as a key of the metadata group or the token of a database.
    pub seal: BoxId,
    /// Whether it is still a server of the cluster.
    pub state: ServerState,
    /// host:port of its cluster RPC.
    pub cluster_addr: String,
    /// Where an app dials it over UDP: one IPv4 address, one IPv6 address, or both.
    pub udp: Vec<SocketAddr>,
}

/// Why nothing is sealed to a key for a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoSeal {
    /// The server was taken out of the cluster: it gets no secret any more.
    #[error("the server was removed from the cluster")]
    Removed,
    /// The map names another key for it.
    #[error("the map names another key for this server")]
    OtherKey,
}

impl Server {
    /// Whether both have the same three keys. A machine makes all of them from one secret, so a server with another one is another
    /// server.
    #[must_use]
    pub fn same_keys(&self, other: &Server) -> bool {
        self.sign_pubkey == other.sign_pubkey && self.link == other.link && self.seal == other.seal
    }

    /// Whether one of the three keys is the same: then both are one machine, or one of them took a key that is not its own.
    #[must_use]
    pub fn shares_a_key(&self, other: &Server) -> bool {
        self.sign_pubkey == other.sign_pubkey || self.link == other.link || self.seal == other.seal
    }

    /// Whether a secret for this server may be sealed to `key`. The key comes from the server or from a row of a database, and neither
    /// is believed: only the key that the signed map names is this server's.
    ///
    /// # Errors
    /// Why not.
    pub fn takes_secrets_by(&self, key: &KemPublic) -> Result<(), NoSeal> {
        match self.state {
            ServerState::Removed => Err(NoSeal::Removed),
            ServerState::Member if BoxId::of(key) == self.seal => Ok(()),
            ServerState::Member => Err(NoSeal::OtherKey),
        }
    }
}

/// A disk as placement needs it. The node finds its own disks by `tag`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    /// Never reused: a replaced disk gets a new one, so old shards are never looked for on it.
    pub id: DiskId,
    /// The server it is in: the failure domain the rule's server limit counts.
    pub server: ServerId,
    /// The node's tag for the physical disk (`azlin_proto::inventory::disk_tag`): derived from the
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

/// Why the metadata group takes no accounts by a map that is good for everything else
/// ([`ClusterMap::fits_the_registry`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotForTheRegistry {
    #[error("the map names no payments key, so nobody could open an account")]
    NoPaymentsKey,
    #[error("the map has no server that votes, so nobody could keep the accounts")]
    NoVoters,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MapError {
    #[error("the map is invalid: {0}")]
    Invalid(String),
    /// It was made with a later release. Said only of a map whose signature was checked.
    #[error("{0}: it needs an update")]
    Newer(LaterRelease),
}

/// What a later release raised in a map, with the number it stands at. A program that knows only the number
/// before it would read the map, or what the servers wrote since, in the wrong way. An example: version 2 of
/// the placement function spreads the pieces of a file over other disks, and a program with version 1 looks
/// for every piece in the wrong place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LaterRelease {
    /// The way the map itself is written ([`FORM`]).
    Form(u32),
    /// The formats that the servers write ([`CLUSTER_VERSION`]).
    ClusterVersion(u32),
    /// The function that says where a piece lies ([`PLACEMENT_VERSION`]).
    PlacementVersion(u32),
}

impl fmt::Display for LaterRelease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaterRelease::Form(n) => {
                write!(f, "the map has form {n}, and this program reads form {FORM}")
            }
            LaterRelease::ClusterVersion(n) => write!(
                f,
                "the servers write formats of version {n}, and this program reads version {CLUSTER_VERSION}"
            ),
            LaterRelease::PlacementVersion(n) => write!(
                f,
                "the map places by version {n} of the placement function, and this program has version {PLACEMENT_VERSION}"
            ),
        }
    }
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

/// Whether somebody can get an account in this way, and hears where to pay when it costs money. The list of the seeds says both as well
/// ([`crate::seeds`]) and keeps the same rule.
pub(crate) fn account_ways_ok(sign_up: SignUp, pay_at: &PayAt) -> Result<(), MapError> {
    sign_up.check()?;
    pay_at
        .fits(sign_up)
        .map_err(|why| MapError::Invalid(why.to_string()))
}

/// Whether `s` is a [`ClusterName`]. The names of storage classes keep the same rule.
fn cluster_name_ok(s: &str) -> bool {
    ClusterName::parse(s).is_ok()
}

/// Where a UDP packet to a server can go to: a real address and a port. IPv4 and IPv6 one each.
fn udp_ok(server: ServerId, udp: &[SocketAddr]) -> Result<(), MapError> {
    if udp.is_empty() {
        return invalid(format!("server {server} has no address for apps"));
    }
    for (at, addr) in udp.iter().enumerate() {
        if addr.port() == 0 || addr.ip().is_unspecified() || addr.ip().is_multicast() {
            return invalid(format!(
                "server {server}: {addr} is no address that can be dialed"
            ));
        }
        if udp
            .iter()
            .take(at)
            .any(|before| before.is_ipv4() == addr.is_ipv4())
        {
            return invalid(format!(
                "server {server} has two addresses of the same kind: one IPv4 and one IPv6 address at most"
            ));
        }
    }
    Ok(())
}

/// When a key is trusted: from a second to a later one, or on.
fn dates_ok(what: &str, from: i64, until: Option<i64>) -> Result<(), MapError> {
    if until.is_some_and(|until| until <= from) {
        return invalid(format!("{what} is trusted until before it is trusted"));
    }
    Ok(())
}

/// What the operator says once, when a cluster begins.
#[derive(Debug, Clone, Copy)]
pub struct Founding<'a> {
    pub cluster: &'a str,
    /// The operator's name, as apps show it.
    pub operator: &'a str,
    pub root: RootId,
    /// How the pieces of the class `standard` are spread.
    pub rule: Rule,
    pub created_at: i64,
}

impl ClusterMap {
    /// The empty first epoch of a cluster.
    #[must_use]
    pub fn first(founding: Founding<'_>) -> ClusterMap {
        ClusterMap {
            cluster: founding.cluster.to_string(),
            operator: founding.operator.to_string(),
            root: founding.root,
            epoch: 1,
            prev: MapHash::NONE,
            created_at: founding.created_at,
            cluster_version: CLUSTER_VERSION,
            placement_version: PLACEMENT_VERSION,
            pg_bits: PG_BITS,
            classes: Classes::standard_by(founding.rule),
            dcs: Vec::new(),
            servers: Vec::new(),
            disks: Vec::new(),
            voters: VoterCount::One,
            receipts_needed: 1,
            meta_eligible: Vec::new(),
            groups: Vec::new(),
            key_numbers: vec![GroupNumbers::none_yet(0)],
            payments: Vec::new(),
            sign_up: SignUp::Invited,
            pay_at: PayAt::Nobody,
            time_servers: TimeServers::OfTheProgram,
            seeds: Vec::new(),
        }
    }

    /// The rule of the class `standard`, by which every chunk is spread today.
    #[must_use]
    pub const fn rule(&self) -> Rule {
        self.classes.standard.rule
    }

    /// Another rule for the class `standard`. [`ClusterMap::validate`] checks it with the rest.
    pub fn set_rule(&mut self, rule: Rule) {
        self.classes.standard.rule = rule;
    }

    /// Everything a node checks before it uses a map, signed or not: sizes, unique ids, every
    /// reference resolves, the rule makes sense. A map that fails is never used.
    ///
    /// The metadata group asks this too, for every map in its log, and a server that starts goes through the log
    /// again. So another rule here is another answer to an old entry: it needs a new [`FORM`].
    ///
    /// # Errors
    /// It must not be used, or a later release made it: that is said first, because the later release may
    /// have other rules for the rest.
    pub fn validate(&self) -> Result<(), MapError> {
        if self.cluster_version > CLUSTER_VERSION {
            let version = LaterRelease::ClusterVersion(self.cluster_version);
            return Err(MapError::Newer(version));
        }
        if self.placement_version > PLACEMENT_VERSION {
            let version = LaterRelease::PlacementVersion(self.placement_version);
            return Err(MapError::Newer(version));
        }
        if !cluster_name_ok(&self.cluster) {
            return invalid("the cluster name is 1-32 of a-z, 0-9 and -");
        }
        text_ok("the operator's name", &self.operator)?;
        if self.operator.trim().is_empty() {
            return invalid("the map does not say who runs the cluster");
        }
        if self.epoch == 0 || i64::try_from(self.epoch).is_err() {
            return invalid("epochs start at 1 and stay below 2^63");
        }
        if self.cluster_version == 0 {
            return invalid("cluster versions start at 1");
        }
        if self.placement_version != PLACEMENT_VERSION {
            return invalid(format!(
                "version {} of the placement function is older than the first one",
                self.placement_version
            ));
        }
        if self.pg_bits != PG_BITS {
            return invalid(format!("pg_bits is {} (v1 has {PG_BITS})", self.pg_bits));
        }
        self.classes.check()?;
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
        self.servers_ok(&dcs)?;
        self.disks_ok()?;
        self.group_ok()?;
        self.receipts_ok()?;
        self.keys_ok()?;
        account_ways_ok(self.sign_up, &self.pay_at)?;
        self.time_servers
            .check()
            .map_err(|why| MapError::Invalid(why.to_string()))?;
        self.key_numbers_ok()
    }

    fn servers_ok(&self, dcs: &BTreeSet<DcId>) -> Result<(), MapError> {
        let mut servers = BTreeSet::new();
        // the removed servers stand in these three as well: the key of one that was taken out joins no
        // more under another number
        let mut links: BTreeMap<LinkId, ServerId> = BTreeMap::new();
        let mut seals: BTreeMap<BoxId, ServerId> = BTreeMap::new();
        let mut signers: BTreeMap<&str, ServerId> = BTreeMap::new();
        let mut dialed: BTreeMap<SocketAddr, ServerId> = BTreeMap::new();
        for s in &self.servers {
            text_ok("a server name", &s.name)?;
            text_ok("a server key", &s.sign_pubkey)?;
            text_ok("a cluster address", &s.cluster_addr)?;
            udp_ok(s.id, &s.udp)?;
            if s.sign_pubkey.trim().is_empty() {
                return invalid(format!("server {} has no key", s.id));
            }
            if !dcs.contains(&s.dc) {
                return invalid(format!(
                    "server {} is in datacenter {}, which is not in the map",
                    s.id, s.dc
                ));
            }
            if !servers.insert(s.id) {
                return invalid(format!("server {} is listed twice", s.id));
            }
            let shared = links
                .insert(s.link, s.id)
                .or_else(|| seals.insert(s.seal, s.id))
                .or_else(|| signers.insert(s.sign_pubkey.as_str(), s.id));
            if let Some(other) = shared {
                return invalid(format!("servers {other} and {} have the same key", s.id));
            }
            match s.state {
                ServerState::Member => {
                    for addr in &s.udp {
                        if let Some(other) = dialed.insert(*addr, s.id) {
                            return invalid(format!(
                                "servers {other} and {} have the same address {addr}",
                                s.id
                            ));
                        }
                    }
                }
                ServerState::Removed => {
                    if let Some(k) = self.disks_of(s.id).find(|k| k.state != DiskState::Out) {
                        return invalid(format!(
                            "server {} is removed, and its disk {} is still {}",
                            s.id,
                            k.id,
                            k.state.as_str()
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn disks_ok(&self) -> Result<(), MapError> {
        let servers: BTreeSet<ServerId> = self.servers.iter().map(|s| s.id).collect();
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
        Ok(())
    }

    /// The metadata group and the seeds name servers of the cluster, each once, and there are as many
    /// that may vote as shall vote.
    fn group_ok(&self) -> Result<(), MapError> {
        for (what, listed) in [
            ("may vote in the metadata group", &self.meta_eligible),
            ("is a seed", &self.seeds),
        ] {
            let mut seen = BTreeSet::new();
            for id in listed {
                match self.server(*id).map(|s| s.state) {
                    Some(ServerState::Member) => {}
                    Some(ServerState::Removed) => {
                        return invalid(format!("server {id} {what}, and it is removed"));
                    }
                    None => {
                        return invalid(format!("server {id} {what}, and it is not in the map"));
                    }
                }
                if !seen.insert(*id) {
                    return invalid(format!("server {id} {what}: it is listed twice"));
                }
            }
        }
        let eligible = self.eligible().count();
        if self.members().next().is_some() && self.voters.count() > eligible {
            return invalid(format!(
                "{} servers shall vote in the metadata group, and {eligible} may",
                self.voters.count()
            ));
        }
        Ok(())
    }

    /// The servers that take a part now: those of the cluster with a disk that takes data. At least 1, for a cluster whose first disk
    /// is still being tested.
    fn takers(&self) -> u8 {
        let with_a_disk = |s: &&Server| self.disks_of(s.id).any(|k| k.weight() > 0);
        let takers = self.members().filter(with_a_disk).count();
        u8::try_from(takers).unwrap_or(u8::MAX).max(1)
    }

    /// How many receipts are enough by the rule: as many servers as hold, at the least, the pieces that give the data back. An object
    /// is in 6 pieces, and 4 give it back. Three servers with 2 pieces each: 2. Three datacenters with 1 piece on a server: 4. So one
    /// server that lies cannot say "stored" for all, and an upload is still called stored while one server or one datacenter is away.
    /// Never more than the servers that take a part.
    #[must_use]
    pub fn receipts_by_rule(&self) -> u8 {
        let class = self.classes.standard();
        let most = class.rule.max_per_server.max(1);
        class.k.div_ceil(most).clamp(1, self.takers())
    }

    /// A map that asks for more receipts than there can be is one under which no app ever frees a copy.
    fn receipts_ok(&self) -> Result<(), MapError> {
        let class = self.classes.standard();
        let holders = class.pieces().div_ceil(class.rule.max_per_server.max(1));
        let most = holders.min(self.takers());
        if self.receipts_needed == 0 || self.receipts_needed > most {
            return invalid(format!(
                "it asks for the receipts of {} servers, and it is 1 to {most} here",
                self.receipts_needed
            ));
        }
        Ok(())
    }

    fn keys_ok(&self) -> Result<(), MapError> {
        if self.groups.len() > MAX_KEYS || self.payments.len() > MAX_KEYS {
            return invalid(format!(
                "at most {MAX_KEYS} keys of metadata groups and {MAX_KEYS} payments keys"
            ));
        }
        for (at, g) in self.groups.iter().enumerate() {
            let what = format!("a key of metadata group {}", g.group);
            dates_ok(&what, g.from, g.until)?;
            // the key of one group is never the key of another one: it would sign for both
            if self
                .groups
                .iter()
                .take(at)
                .any(|before| before.key == g.key)
            {
                return invalid(format!("{what} is listed twice"));
            }
        }
        for (at, p) in self.payments.iter().enumerate() {
            dates_ok("a payments key", p.from, p.until)?;
            let known = self
                .payments
                .iter()
                .take(at)
                .any(|before| before.key == p.key);
            if known || self.groups.iter().any(|g| g.key == p.key) {
                return invalid(
                    "a payments key is listed twice, or is the key of a metadata group",
                );
            }
        }
        Ok(())
    }

    /// Each metadata group has its numbers, once, and they fit together. A missing entry is never read as
    /// "no key yet": a server would begin with zeros and take every key that the group ever had.
    ///
    /// Zeros beside an identity key that `groups` names are right: the map names the key first, and only
    /// then does the group take it and give it a number.
    fn key_numbers_ok(&self) -> Result<(), MapError> {
        if self.key_numbers.len() > MAX_KEYS {
            return invalid(format!("at most {MAX_KEYS} metadata groups"));
        }
        let mut counted = BTreeSet::new();
        for n in &self.key_numbers {
            let group = n.group;
            for (what, kind) in [("identity", n.identity), ("credential", n.credential)] {
                if kind.signs_from.saturating_sub(kind.given_out) > 1 {
                    return invalid(format!(
                        "metadata group {group}: {what} keys sign from number {} on, and {} were given out",
                        kind.signs_from, kind.given_out
                    ));
                }
            }
            if !counted.insert(group) {
                return invalid(format!(
                    "the numbers of the keys of metadata group {group} are listed twice"
                ));
            }
        }
        if !counted.contains(&0) {
            return invalid("the numbers of the keys of metadata group 0 are missing");
        }
        for GroupKey { group, .. } in &self.groups {
            if !counted.contains(group) {
                return invalid(format!(
                    "the numbers of the keys of metadata group {group} are missing"
                ));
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

    /// The servers that may vote in the metadata group: those the operator named, or all of them.
    pub fn eligible(&self) -> impl Iterator<Item = &Server> {
        self.members()
            .filter(|s| self.meta_eligible.is_empty() || self.meta_eligible.contains(&s.id))
    }

    /// The servers that vote in the metadata group, by id. Everybody who has the map names the same
    /// ones: of those that may vote, one of each datacenter as far as the number goes, the lowest id
    /// first, then the others. Three voters of `ams1: 1, 2`, `fra1: 3`, `hel1: 4` are 1, 3 and 4.
    #[must_use]
    pub fn voting(&self) -> Vec<ServerId> {
        let mut eligible: Vec<&Server> = self.eligible().collect();
        eligible.sort_by_key(|s| s.id);
        let mut places = BTreeSet::new();
        let (first_of_place, others): (Vec<&Server>, Vec<&Server>) =
            eligible.into_iter().partition(|s| places.insert(s.dc));
        let mut out: Vec<ServerId> = first_of_place
            .into_iter()
            .chain(others)
            .take(self.voters.count())
            .map(|s| s.id)
            .collect();
        out.sort_unstable();
        out
    }

    /// Whether the registry of the metadata group takes this map, one that is valid ([`ClusterMap::validate`]). It needs somebody who
    /// says what an account may use, and servers that keep it. `azctl` asks before it signs, and the registry asks the same: so no
    /// map is signed that every server takes for its files and the registry refuses.
    ///
    /// There is no rule about the number of keys here: a valid map has at most [`MAX_KEYS`] of each kind.
    ///
    /// # Errors
    /// What is missing.
    pub fn fits_the_registry(&self) -> Result<(), NotForTheRegistry> {
        if self.payments.is_empty() {
            return Err(NotForTheRegistry::NoPaymentsKey);
        }
        if self.voting().is_empty() {
            return Err(NotForTheRegistry::NoVoters);
        }
        Ok(())
    }

    /// The next epoch's map: the same content, `epoch + 1`, `prev` = this epoch's hash.
    #[must_use]
    pub fn successor(&self, created_at: i64) -> ClusterMap {
        let mut next = self.clone();
        next.epoch = self.epoch.saturating_add(1);
        next.prev = crate::sign::map_hash(self);
        next.created_at = created_at;
        next
    }
}

#[cfg(test)]
#[path = "map_test.rs"]
mod tests;
