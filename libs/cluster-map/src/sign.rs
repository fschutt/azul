//! The signature over a map, the chain of the maps, and what a server takes when it is offered new ones.
//!
//! - **What is signed:** the text of the map as it travels, JSON with the number of its form first. A reader checks the signature over
//!   exactly the bytes it got, and only then reads them. A map has one text: the reader writes the map again and refuses a text that
//!   says the same in another way.
//! - **Chain:** each epoch names the hash of the text before it (`prev`), and a node remembers the newest epoch and hash it took. A map
//!   at a lower epoch, or a different map at the same epoch (a fork), is refused, whatever the database lists later. The memory lies
//!   on the node's own disks, not in the database that delivers the maps: a database restored from an old backup changes nothing.
//! - **Two maps with one number:** neither wins. The node keeps the map it has and takes no later one until the root key says which
//!   one counts ([`crate::dispute`]).
//! - **Key:** a map key that only the operator holds, never the token master: a stolen token-server secret must not be able to add a
//!   rogue server that receives shards. The root key vouches for each generation of it ([`crate::keys`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::dispute::{Dispute, Settlement};
use crate::keys::NotSigned;
pub use crate::keys::{
    key_trust, Issuer, KeyFault, KeyRefusal, KeyRow, MapKey, MapKeyCard, MapPin, MapTrust, Order,
    PublicKeys, Purpose, RestoreSigRefusal, RootKey, Use, Uses, KEY_OVERLAP_SECS, PUBLIC_BYTES,
};
use crate::map::{
    ClusterMap, Disk, DiskId, DiskState, GroupNumbers, LaterRelease, MapError, ServerId,
    ServerState, FORM,
};
use crate::names::{LinkId, MapHash};
use crate::seeds::SeedList;

/// The text of a map may be at most this long (3 datacenters x 3 servers x 12 disks is about 15 KB).
pub const MAX_BODY: usize = 1 << 20;

/// The signed text of a map.
#[derive(Serialize)]
struct Written<'a> {
    form: u32,
    map: &'a ClusterMap,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    form: u32,
    map: ClusterMap,
}

/// The one thing that every form has. What else stands there is for later.
#[derive(Deserialize)]
struct Form {
    form: u32,
}

/// The text of `map`: what is signed, stored and hashed.
#[allow(
    clippy::expect_used,
    reason = "a map has numbers, texts and lists, and JSON writes each of them"
)]
pub(crate) fn text_of(map: &ClusterMap) -> String {
    serde_json::to_string(&Written { form: FORM, map }).expect("numbers, texts and lists")
}

fn broken(e: serde_json::Error) -> MapError {
    MapError::Invalid(format!("the body is not a map: {e}"))
}

/// Whether `body` has the form that this program reads. Looked at before the rest: a later form may have fields that nobody knows here.
pub(crate) fn form_of(body: &str) -> Result<(), MapError> {
    if body.len() > MAX_BODY {
        return Err(MapError::Invalid(format!(
            "the body is longer than {MAX_BODY} bytes"
        )));
    }
    let Form { form } = serde_json::from_str(body).map_err(broken)?;
    if form > FORM {
        return Err(MapError::Newer(LaterRelease::Form(form)));
    }
    if form < FORM {
        return Err(MapError::Invalid(format!(
            "the body has form {form}, and form {FORM} is the oldest that is read"
        )));
    }
    Ok(())
}

/// Reads the text of a map. The signature is checked before ([`verify_row`]).
pub(crate) fn read(body: &str) -> Result<ClusterMap, MapError> {
    form_of(body)?;
    let Read { form: _, map } = serde_json::from_str(body).map_err(broken)?;
    map.validate()?;
    if text_of(&map) != body {
        return Err(MapError::Invalid(
            "the body is not written the way a map is written".to_string(),
        ));
    }
    Ok(map)
}

/// The hash of a map's text: what the next epoch's `prev` names (`cluster_maps.hash`).
#[must_use]
pub fn map_hash(map: &ClusterMap) -> MapHash {
    MapHash::of(&text_of(map))
}

/// One `cluster_maps` row: append-only, one per (cluster, epoch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRow {
    /// The cluster and epoch, repeated outside the body so a reader can query by them; they
    /// must match the body's.
    pub cluster: String,
    pub epoch: u64,
    /// The signed text.
    pub body: String,
    /// The hash of the body: what the next epoch's `prev` names.
    pub hash: String,
    /// The map-key generation whose key signed it.
    pub key_gen: u32,
    /// Two signature sets, base64, with a dot between them: over the body, and over the list of the seeds that is made from it
    /// ([`SeedList`]). A map that settles which of two maps with one number counts has a third part, the word of the root key
    /// ([`RootKey::settle`]).
    pub sig: String,
    /// When it was signed (the body's created_at).
    pub created_at: i64,
}

impl MapRow {
    /// The map in the row, parsed and checked (not the signature: see [`verify_row`]).
    ///
    /// # Errors
    /// The body is no map, or one that must not be used.
    pub fn parse(&self) -> Result<ClusterMap, MapError> {
        read(&self.body)
    }

    /// The signature of the map and the one of its list of seeds; none when the row does not hold two.
    #[must_use]
    pub fn signatures(&self) -> Option<(&str, &str)> {
        let mut parts = self.sig.splitn(3, '.');
        Some((parts.next()?, parts.next()?))
    }

    /// The word of the root key about two maps with one number, unchecked.
    pub(crate) fn word(&self) -> Option<&str> {
        self.sig.splitn(3, '.').nth(2)
    }

    /// The hash of the body as it is, whatever the row says.
    #[must_use]
    pub fn hash_of_body(&self) -> MapHash {
        MapHash::of(&self.body)
    }
}

impl MapKey {
    /// The signed row of `map`. The map is checked first: a key never signs a map a node would
    /// refuse, and none of another cluster than its own.
    ///
    /// # Errors
    /// The map must not be used, names another root key or another cluster, or is too long; or the random source fails.
    pub fn sign(&self, map: &ClusterMap) -> Result<MapRow, MapError> {
        map.validate()?;
        if map.root != self.root() {
            return Err(MapError::Invalid(
                "it names another root key than the one that vouches for this map key".to_string(),
            ));
        }
        let ours = self.issuer().cluster;
        if map.cluster != ours.as_str() {
            return Err(MapError::Invalid(format!(
                "it is a map of the cluster {}, and this map key signs for {ours} alone",
                map.cluster
            )));
        }
        let body = text_of(map);
        if body.len() > MAX_BODY {
            return Err(MapError::Invalid(format!(
                "its text is longer than {MAX_BODY} bytes"
            )));
        }
        let hash = MapHash::of(&body);
        let unsigned = |e| MapError::Invalid(format!("it cannot be signed: {e}"));
        let over_map = self.sign_map(&body).map_err(unsigned)?;
        let over_seeds = self
            .sign_seeds(&SeedList::of(map, hash).text())
            .map_err(unsigned)?;
        Ok(MapRow {
            cluster: map.cluster.clone(),
            epoch: map.epoch,
            hash: hash.to_string(),
            body,
            key_gen: self.gen,
            sig: format!("{over_map}.{over_seeds}"),
            created_at: map.created_at,
        })
    }
}

/// Why a node does not take a map row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Refusal {
    /// The reader knows no root, or the root vouches for no key it was shown: no map counts.
    NoTrustedKey,
    Unsigned,
    UntrustedKey {
        key_gen: u32,
    },
    BadSignature {
        key_gen: u32,
    },
    RetiredKey {
        key_gen: u32,
    },
    /// The root key does not let this map key sign such a thing: a key for prices alone has signed a map.
    NotItsUse {
        key_gen: u32,
    },
    /// Signed by the operator, and of a release later than this program: it has to be updated.
    NewerRelease {
        raised: LaterRelease,
    },
    BadBody {
        why: String,
    },
    /// The row's hash is not the hash of its body.
    HashMismatch,
    /// The row's cluster or epoch differs from its body's.
    WrongRow {
        why: String,
    },
    /// The map names another root key than the one that vouched for its signature.
    OtherRoot,
    /// The map names another cluster than the one that its key signs for.
    OtherCluster,
    /// Lower than the epoch this node holds: the newer rows are gone from Turso, or a replay.
    Older {
        held: u64,
    },
    /// The database lists no map of the cluster at all, and this node holds one.
    AllGone {
        held: u64,
    },
    /// A different map at an epoch this node already has (or two at one epoch).
    Fork {
        held_hash: String,
        seen_hash: String,
    },
    /// Two or more valid maps have one number, and the root key has not said which one counts. No later map is taken. It is
    /// said on every look, also when the database lists only one of them by now.
    Disputed {
        dispute: Dispute,
    },
    /// The row says that it settles which one of two maps counts, and the root key of the cluster did not say so.
    BadSettlement {
        why: String,
    },
    /// `prev` does not name the hash of the epoch before it.
    BrokenChain {
        prev_epoch: u64,
    },
    /// A disk changes state in a way [`DiskState::may_become`] does not allow against the epoch
    /// before it: a disk that holds shards sent back to burn-in (which writes the whole disk), or
    /// one back from `Out`. azctl never signs such a move; a node that took it could wipe data.
    BadTransition {
        disk: DiskId,
        from: DiskState,
        to: DiskState,
    },
    /// A disk of the epoch below is not in the map any more. A map never drops a disk (`Out`
    /// keeps its seat, its id is never reused): a dropped disk could come back in a later epoch
    /// as a new one and be sent to burn-in with its data (TESTREVIEW27).
    DroppedDisk {
        disk: DiskId,
        was: DiskState,
    },
    /// A server that was removed is a server of the cluster again.
    ServerBack {
        server: ServerId,
    },
    /// A server of the epoch below is not in the map any more. A removed server stays listed: without
    /// its row, its key could join again under another number.
    DroppedServer {
        server: ServerId,
    },
    /// A server has another key than in the epoch below. A machine with new keys joins under a new
    /// number; with the old one it would take over what the others keep for that server.
    OtherKeys {
        server: ServerId,
    },
    /// The formats that nodes may write went back.
    OlderFormats {
        held: u32,
        seen: u32,
    },
    /// A number of a metadata group's keys went back. A server that begins with it would take a key again
    /// that was replaced.
    LowerKeyNumbers {
        held: GroupNumbers,
        seen: GroupNumbers,
    },
    /// The numbers of a metadata group's keys are not in the map any more.
    DroppedKeyNumbers {
        group: u16,
    },
}

impl Refusal {
    /// Whether the operator must be alerted (someone signs or replays maps they should not),
    /// rather than a plain warning.
    #[must_use]
    pub const fn alerts(&self) -> bool {
        match self {
            Refusal::Fork { .. }
            | Refusal::Disputed { .. }
            | Refusal::BadSettlement { .. }
            | Refusal::BrokenChain { .. }
            | Refusal::Unsigned
            | Refusal::BadSignature { .. }
            | Refusal::HashMismatch
            | Refusal::WrongRow { .. }
            | Refusal::NotItsUse { .. }
            | Refusal::OtherCluster
            | Refusal::Older { .. }
            | Refusal::AllGone { .. }
            | Refusal::OtherRoot
            | Refusal::BadTransition { .. }
            | Refusal::DroppedDisk { .. }
            | Refusal::ServerBack { .. }
            | Refusal::DroppedServer { .. }
            | Refusal::OtherKeys { .. }
            | Refusal::OlderFormats { .. }
            | Refusal::LowerKeyNumbers { .. }
            | Refusal::DroppedKeyNumbers { .. } => true,
            Refusal::NoTrustedKey
            | Refusal::UntrustedKey { .. }
            | Refusal::RetiredKey { .. }
            | Refusal::NewerRelease { .. }
            | Refusal::BadBody { .. } => false,
        }
    }

    /// Whether a row that is refused for this says nothing about which map is the newest. Whoever can write into the database can make
    /// such a row, without a key that may sign maps. So a reader says that the row is there and goes on with the rows below it.
    /// Example: with a row of the number 900 and no signature on top, map 12 is still the newest one.
    ///
    /// False for the others: a key that may sign maps has signed the row, or this program has no key or is too old to judge it. A reader
    /// stops there and does not take an older map for the newest one.
    #[must_use]
    pub const fn proves_nothing(&self) -> bool {
        match self {
            Refusal::Unsigned
            | Refusal::UntrustedKey { .. }
            | Refusal::BadSignature { .. }
            | Refusal::RetiredKey { .. }
            | Refusal::NotItsUse { .. }
            | Refusal::BadBody { .. }
            | Refusal::HashMismatch
            | Refusal::WrongRow { .. }
            | Refusal::BadSettlement { .. } => true,
            Refusal::NoTrustedKey
            | Refusal::NewerRelease { .. }
            | Refusal::OtherRoot
            | Refusal::OtherCluster
            | Refusal::Older { .. }
            | Refusal::AllGone { .. }
            | Refusal::Fork { .. }
            | Refusal::Disputed { .. }
            | Refusal::BrokenChain { .. }
            | Refusal::BadTransition { .. }
            | Refusal::DroppedDisk { .. }
            | Refusal::ServerBack { .. }
            | Refusal::DroppedServer { .. }
            | Refusal::OtherKeys { .. }
            | Refusal::OlderFormats { .. }
            | Refusal::LowerKeyNumbers { .. }
            | Refusal::DroppedKeyNumbers { .. } => false,
        }
    }
}

impl From<MapError> for Refusal {
    fn from(e: MapError) -> Refusal {
        match e {
            MapError::Newer(raised) => Refusal::NewerRelease { raised },
            MapError::Invalid(_) => Refusal::BadBody { why: e.to_string() },
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoTrustedKey => write!(f, "the root key vouches for no map key known here"),
            Refusal::Unsigned => write!(f, "the row is not signed"),
            Refusal::UntrustedKey { key_gen } => {
                write!(f, "map key generation {key_gen} is not trusted")
            }
            Refusal::BadSignature { key_gen } => {
                write!(
                    f,
                    "the signature does not verify under map key generation {key_gen}"
                )
            }
            Refusal::RetiredKey { key_gen } => write!(f, "map key generation {key_gen} is retired"),
            Refusal::NotItsUse { key_gen } => {
                write!(f, "the root key does not let map key {key_gen} sign this")
            }
            Refusal::NewerRelease { raised } => write!(f, "{raised}: it needs an update"),
            Refusal::BadBody { why } => write!(f, "{why}"),
            Refusal::HashMismatch => write!(f, "the row's hash is not its body's"),
            Refusal::WrongRow { why } => write!(f, "{why}"),
            Refusal::OtherRoot => write!(f, "the map names another root key"),
            Refusal::OtherCluster => write!(f, "the map names another cluster than its key signs for"),
            Refusal::Older { held } => write!(f, "older than epoch {held}, which this node holds"),
            Refusal::AllGone { held } => write!(
                f,
                "the database lists no map of the cluster, and this node holds epoch {held}"
            ),
            Refusal::Fork {
                held_hash,
                seen_hash,
            } => write!(
                f,
                "a fork: this epoch is held with hash {}, the row has {}",
                short(held_hash),
                short(seen_hash)
            ),
            Refusal::Disputed { dispute } => write!(
                f,
                "{dispute}. Until the root key says which one counts, no new file is taken, and on an encrypted drive nothing can be saved, renamed or deleted. Reading goes on, taking a device or a person out works, and nothing is lost"
            ),
            Refusal::BadSettlement { why } => {
                write!(f, "it says which one of two maps counts, and {why}")
            }
            Refusal::BrokenChain { prev_epoch } => {
                write!(f, "its prev does not name the hash of epoch {prev_epoch}")
            }
            Refusal::BadTransition { disk, from, to } => write!(
                f,
                "disk {disk} cannot go from {} to {} (new -> burn-in -> in -> draining -> out; out is final)",
                from.as_str(),
                to.as_str()
            ),
            Refusal::DroppedDisk { disk, was } => write!(
                f,
                "disk {disk} ({}) is no longer in the map; a map never drops a disk (out keeps its seat, its id is never reused)",
                was.as_str()
            ),
            Refusal::ServerBack { server } => write!(
                f,
                "server {server} was removed, and a removed server never comes back: the machine joins as a new server"
            ),
            Refusal::DroppedServer { server } => write!(
                f,
                "server {server} is no longer in the map; a removed server stays listed as removed"
            ),
            Refusal::OtherKeys { server } => write!(
                f,
                "server {server} has other keys than before; a machine with new keys joins as a new server"
            ),
            Refusal::OlderFormats { held, seen } => write!(
                f,
                "the cluster version goes back from {held} to {seen}, and older programs cannot read what was written since"
            ),
            Refusal::LowerKeyNumbers { held, seen } => write!(
                f,
                "the numbers of the keys of metadata group {} go back, from {held} to {seen}: a key that was replaced would sign again",
                held.group
            ),
            Refusal::DroppedKeyNumbers { group } => write!(
                f,
                "the numbers of the keys of metadata group {group} are no longer in the map"
            ),
        }
    }
}

pub(crate) fn short(h: &str) -> &str {
    h.get(..12).unwrap_or(h)
}

/// A refused row and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRefusal {
    /// The refused row's epoch; the held one when the database lists none.
    pub epoch: u64,
    /// Why it was refused.
    pub refusal: Refusal,
}

/// A server that was taken out: its number and its key are used up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gone {
    pub server: ServerId,
    pub link: LinkId,
}

/// What a node keeps of the newest map it took, on its own disks, so that deleting rows in Turso
/// cannot roll the node back. It is enough to refuse an older map, a fork, a retired key and a
/// removed server when the map itself no longer reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapMemory {
    /// The cluster the memory is of (a node reads one).
    pub cluster: String,
    /// The newest epoch taken: nothing lower is taken again.
    pub epoch: u64,
    /// Its hash: a different map at this epoch is a fork, and the next epoch's prev must name it.
    pub hash: MapHash,
    /// The key generation that signed that map. The generation that signs the chain never goes back
    /// ([`accept_over`], X-DELTA-EDGE-10).
    pub key_gen: u32,
    /// The formats that nodes may write since that map.
    pub cluster_version: u32,
    /// The servers that were removed up to that map.
    pub removed: Vec<Gone>,
    /// How far the keys of the metadata groups were counted in that map.
    pub key_numbers: Vec<GroupNumbers>,
    /// The map came with a word of the root key about a dispute. The root key has spoken about everything below it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settles: bool,
    /// Two valid maps with one number were seen, and the root key has not said which one counts. While it is open, this node takes no
    /// later map and deletes nothing. A file without the field is one without a dispute.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispute: Option<Dispute>,
}

impl MapMemory {
    /// Whether both are of the same map. A dispute may be open in one of them and not in the other, and a row in the database may have
    /// lost the word of the root key that it came with.
    #[must_use]
    pub fn same_map(&self, other: &MapMemory) -> bool {
        let without = |memory: &MapMemory| MapMemory {
            settles: false,
            dispute: None,
            ..memory.clone()
        };
        without(self) == without(other)
    }

    /// What to keep of `map`, which is the one in `row`, after [`verify_row`].
    #[must_use]
    pub fn of(row: &MapRow, map: &ClusterMap) -> MapMemory {
        MapMemory {
            cluster: map.cluster.clone(),
            epoch: map.epoch,
            hash: row.hash_of_body(),
            key_gen: row.key_gen,
            cluster_version: map.cluster_version,
            removed: map
                .servers
                .iter()
                .filter(|s| match s.state {
                    ServerState::Removed => true,
                    ServerState::Member => false,
                })
                .map(|s| Gone {
                    server: s.id,
                    link: s.link,
                })
                .collect(),
            key_numbers: map.key_numbers.clone(),
            settles: row.word().is_some(),
            dispute: None,
        }
    }
}

/// Whether `sig` is the signature of `bytes` by the map key `key_gen`, and that key is trusted, may sign such a thing and
/// still signs at `now`. For a map and for the operator's price lists.
///
/// # Errors
/// Why it does not count.
pub fn check_signature(
    trust: &MapTrust,
    purpose: Purpose,
    key_gen: u32,
    bytes: &[u8],
    sig: &str,
    now: i64,
) -> Result<(), Refusal> {
    signature_of(trust, purpose, key_gen, bytes, sig, KeyHas::ToSignAt(now))
}

/// What a check asks of a key besides its signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyHas {
    /// It still signs at this time, unix seconds.
    ToSignAt(i64),
    /// Nothing: the map is known to be of the time when the key was good.
    SignedBefore,
}

fn signature_of(
    trust: &MapTrust,
    purpose: Purpose,
    key_gen: u32,
    bytes: &[u8],
    sig: &str,
    has: KeyHas,
) -> Result<(), Refusal> {
    if trust.trusted().is_empty() {
        return Err(Refusal::NoTrustedKey);
    }
    if sig.trim().is_empty() {
        return Err(Refusal::Unsigned);
    }
    let Some(pin) = trust.pin(key_gen) else {
        return Err(Refusal::UntrustedKey { key_gen });
    };
    pin.verify(purpose, bytes, sig).map_err(|why| match why {
        NotSigned::NotItsUse => Refusal::NotItsUse { key_gen },
        NotSigned::BadSignature => Refusal::BadSignature { key_gen },
    })?;
    match has {
        KeyHas::ToSignAt(now) if !trust.accepts(key_gen, now) => {
            Err(Refusal::RetiredKey { key_gen })
        }
        KeyHas::ToSignAt(_) | KeyHas::SignedBefore => Ok(()),
    }
}

/// A row's map, after every check but the chain: the signature by a trusted, not retired key over the
/// body as it came, then the body's form and content, then the row around it, the word of the root key included.
///
/// # Errors
/// Why the row does not count.
pub fn verify_row(trust: &MapTrust, row: &MapRow, now: i64) -> Result<ClusterMap, Refusal> {
    checked_row(trust, row, KeyHas::ToSignAt(now)).map(|(map, _)| map)
}

/// [`verify_row`] for a map that counted in its time: its key may have ended since, also at once, after a theft. The caller knows from
/// something else that it is such a map: its hash stands in what the reader has written down, or a person looks at it and decides. A
/// new map that somebody signs with an ended key passes here as well.
///
/// # Errors
/// Why the row does not count.
pub fn verify_taken(trust: &MapTrust, row: &MapRow) -> Result<ClusterMap, Refusal> {
    checked_row(trust, row, KeyHas::SignedBefore).map(|(map, _)| map)
}

/// Whether `row` can be the newest map of its cluster. A reader looks for it from the newest row down, and the first row that passes is
/// the one to judge by the rules of the chain ([`accept_over`]). `held`: the map that this reader has. Its row passes also after the end
/// of its key.
///
/// # Errors
/// The row says nothing about the newest map ([`Refusal::proves_nothing`]).
pub fn may_be_newest(
    trust: &MapTrust,
    held: Option<&MapMemory>,
    row: &MapRow,
    now: i64,
) -> Result<(), Refusal> {
    let is_held = held.is_some_and(|h| h.epoch == row.epoch && h.hash == row.hash_of_body());
    let read = if is_held {
        verify_taken(trust, row)
    } else {
        verify_row(trust, row, now)
    };
    match read {
        Err(refusal) if refusal.proves_nothing() => Err(refusal),
        Err(_) | Ok(_) => Ok(()),
    }
}

fn checked_row(
    trust: &MapTrust,
    row: &MapRow,
    has: KeyHas,
) -> Result<(ClusterMap, Option<Settlement>), Refusal> {
    if row.body.len() > MAX_BODY {
        return Err(Refusal::BadBody {
            why: format!("the body is longer than {MAX_BODY} bytes"),
        });
    }
    let key_gen = row.key_gen;
    // with one signature where two belong, the second one counts as missing
    let (over_map, over_seeds) = row.signatures().unwrap_or((row.sig.as_str(), ""));
    let body = row.body.as_bytes();
    signature_of(trust, Purpose::Map, key_gen, body, over_map, has)?;
    let map = row.parse()?;
    let seeds = SeedList::of(&map, row.hash_of_body()).text();
    let seeds = seeds.as_bytes();
    signature_of(trust, Purpose::Seeds, key_gen, seeds, over_seeds, has)?;
    if map.cluster != row.cluster || map.epoch != row.epoch {
        return Err(Refusal::WrongRow {
            why: format!(
                "the row says {} epoch {}, its body {} epoch {}",
                row.cluster, row.epoch, map.cluster, map.epoch
            ),
        });
    }
    if row.hash_of_body().to_string() != row.hash.trim() {
        return Err(Refusal::HashMismatch);
    }
    let Some(issuer) = trust.issuer() else {
        return Err(Refusal::NoTrustedKey);
    };
    if map.root != issuer.root {
        return Err(Refusal::OtherRoot);
    }
    if map.cluster != issuer.cluster.as_str() {
        return Err(Refusal::OtherCluster);
    }
    let settles = Settlement::of(trust, row).map_err(|why| Refusal::BadSettlement {
        why: why.to_string(),
    })?;
    Ok((map, settles))
}

/// What a poll's rows give a node.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The newest good map above the one held, to install and remember.
    pub take: Option<(MapRow, ClusterMap)>,
    /// Every row not taken for a reason worth an event (older history below the held epoch is
    /// not listed unless every row is below it).
    pub refused: Vec<MapRefusal>,
    /// The dispute that is open after this look: one that the memory had already, or a new one. The node writes it down with the
    /// map it has, or with the one in `take`.
    pub dispute: Option<Dispute>,
    /// The time of everything in the trash starts anew at this moment: a map up to the one in `take` has settled a dispute, or may have,
    /// because this reader did not see the maps before it, e.g. a server that has just joined. None: nothing starts anew.
    ///
    /// It is the time of this look. When the date in the map that settles the dispute is later, it is that date: a server may start with a
    /// clock that is ten days behind. The date of any other map does not count, since the root key has not vouched for it: whoever
    /// has a stolen map key could write the year 2100 there, and then no file would ever leave the trash.
    pub anew_from: Option<i64>,
}

/// What `next`, the epoch right after `below`, changes that no map may change: a disk moves in a way
/// [`DiskState::may_become`] does not allow or is no longer listed, a removed server is back, a server
/// has other keys or is no longer listed, the formats or the numbers of the metadata groups' keys go
/// back, the root is another one. A disk or a server that `below` does not have is new and may enter as
/// the operator gave it.
#[must_use]
pub fn bad_transition(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    changed(below, next, DiskState::may_become)
}

/// [`bad_transition`] between `below` and a `next` any number of epochs later, whose epochs
/// between the node does not have (it was more than one poll behind, or rows were deleted): each
/// disk's state must be reachable in moves the table allows ([`DiskState::may_reach`]), and no
/// disk may be gone. A disk dropped and added back in the epochs between is caught here too. For the
/// servers the same holds over any number of epochs: none leaves the list, none comes back.
#[must_use]
pub fn bad_transition_across(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    changed(below, next, DiskState::may_reach)
}

fn changed(
    below: &ClusterMap,
    next: &ClusterMap,
    allowed: fn(DiskState, DiskState) -> bool,
) -> Option<Refusal> {
    if below.root != next.root {
        return Some(Refusal::OtherRoot);
    }
    older_formats(below.cluster_version, next)
        .or_else(|| lower_key_numbers(&below.key_numbers, next))
        .or_else(|| server_moves(below, next))
        .or_else(|| disk_moves(below, next, allowed))
}

fn older_formats(held: u32, next: &ClusterMap) -> Option<Refusal> {
    (next.cluster_version < held).then_some(Refusal::OlderFormats {
        held,
        seen: next.cluster_version,
    })
}

fn lower_key_numbers(held: &[GroupNumbers], next: &ClusterMap) -> Option<Refusal> {
    held.iter().find_map(|held| {
        let group = held.group;
        match next.key_numbers.iter().find(|n| n.group == group) {
            None => Some(Refusal::DroppedKeyNumbers { group }),
            Some(seen) if held.falls_to(seen) => Some(Refusal::LowerKeyNumbers {
                held: *held,
                seen: *seen,
            }),
            Some(_) => None,
        }
    })
}

fn server_moves(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    below.servers.iter().find_map(|was| {
        let server = was.id;
        let Some(now) = next.server(server) else {
            return Some(Refusal::DroppedServer { server });
        };
        if !now.same_keys(was) {
            return Some(Refusal::OtherKeys { server });
        }
        came_back(server, was.state, now.state)
    })
}

fn came_back(server: ServerId, was: ServerState, now: ServerState) -> Option<Refusal> {
    match (was, now) {
        (ServerState::Removed, ServerState::Member) => Some(Refusal::ServerBack { server }),
        (ServerState::Member, ServerState::Member | ServerState::Removed)
        | (ServerState::Removed, ServerState::Removed) => None,
    }
}

/// [`bad_transition_across`] with the memory alone, when the map it is of no longer reads.
fn against_memory(held: &MapMemory, next: &ClusterMap) -> Option<Refusal> {
    older_formats(held.cluster_version, next)
        .or_else(|| lower_key_numbers(&held.key_numbers, next))
        .or_else(|| {
            held.removed.iter().find_map(|gone| {
                let server = gone.server;
                let Some(now) = next.server(server) else {
                    return Some(Refusal::DroppedServer { server });
                };
                if now.link != gone.link {
                    return Some(Refusal::OtherKeys { server });
                }
                came_back(server, ServerState::Removed, now.state)
            })
        })
}

/// A disk that has been in use and is to be written from the beginning, as a new one is, or is not listed any more: there may be
/// pieces on it that no other disk has.
fn emptied(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    let fresh = |state| matches!(state, DiskState::New | DiskState::BurnIn);
    let used = |was: &&Disk| !fresh(was.state);
    below.disks.iter().filter(used).find_map(|was| {
        let (disk, from) = (was.id, was.state);
        match next.disk(disk).map(|now| now.state) {
            None => Some(Refusal::DroppedDisk { disk, was: from }),
            Some(to) if fresh(to) => Some(Refusal::BadTransition { disk, from, to }),
            Some(_) => None,
        }
    })
}

fn disk_moves(
    below: &ClusterMap,
    next: &ClusterMap,
    allowed: fn(DiskState, DiskState) -> bool,
) -> Option<Refusal> {
    let listed: BTreeMap<DiskId, DiskState> = next.disks.iter().map(|k| (k.id, k.state)).collect();
    below
        .disks
        .iter()
        .find_map(|was| match listed.get(&was.id) {
            None => Some(Refusal::DroppedDisk {
                disk: was.id,
                was: was.state,
            }),
            Some(&to) if !allowed(was.state, to) => Some(Refusal::BadTransition {
                disk: was.id,
                from: was.state,
                to,
            }),
            Some(_) => None,
        })
}

/// [`accept_over`] for a node that knows only the memory of the map it holds.
#[must_use]
pub fn accept(
    trust: &MapTrust,
    held: Option<&MapMemory>,
    cluster: &str,
    rows: &[MapRow],
    now: i64,
) -> Outcome {
    accept_over(trust, held, None, cluster, rows, now)
}

/// A row that verifies.
struct Good {
    row: MapRow,
    map: ClusterMap,
    hash: MapHash,
    settles: Option<Settlement>,
}

/// The newest map a node knows while it goes up the chain: the one it holds, then each that it takes.
struct Last<'a> {
    /// 0 when it has none.
    epoch: u64,
    hash: Option<MapHash>,
    /// The generation that signed it.
    key_gen: Option<u32>,
    /// None when only the memory of it is left.
    map: Option<&'a ClusterMap>,
}

impl Last<'_> {
    /// Why `next` may not follow, if so. `memory`: what the node keeps of the map it holds.
    fn refuses(&self, memory: Option<&MapMemory>, next: &Good) -> Option<Refusal> {
        let below = next.map.epoch.saturating_sub(1);
        let adjacent = self.epoch == below;
        // a map that the root key put on top of a dispute follows on every one of its sides
        let settles = next.settles.is_some();
        let lost = match (&next.settles, &self.hash) {
            (Some(word), Some(hash)) => word.lost(self.epoch, hash),
            (Some(_) | None, _) => false,
        };
        if lost {
            // what the lost map said does not count. What the node did under it does: pieces and formats lie on its disks
            return memory
                .and_then(|held| older_formats(held.cluster_version, &next.map))
                .or_else(|| self.map.and_then(|map| emptied(map, &next.map)))
                .or_else(|| self.retired(next));
        }
        if self.parted(next).is_some() {
            let broken = Refusal::BrokenChain { prev_epoch: below };
            return self.retired(next).or(Some(broken));
        }
        // no disk makes a move that the table forbids. When the epochs between are missing (TESTREVIEW27), it is over any
        // number of moves, so a gap is no way around the table
        let moved = match self.map {
            Some(map) if adjacent && !settles => bad_transition(map, &next.map),
            Some(map) => bad_transition_across(map, &next.map),
            None => None,
        };
        // the memory as well: it speaks for the held map when that one no longer reads
        moved
            .or_else(|| memory.and_then(|held| against_memory(held, &next.map)))
            .or_else(|| self.retired(next))
    }

    /// The two maps with the number of this one, when `next` is built on another: this one, and the one that `next` names.
    fn parted(&self, next: &Good) -> Option<[MapHash; 2]> {
        let held = self.hash?;
        let follows = self.epoch.saturating_add(1) == next.map.epoch;
        (follows && next.settles.is_none() && held != next.map.prev)
            .then_some([held, next.map.prev])
    }

    /// The generation never goes back along the chain: no clock brings a retired key's epoch in.
    fn retired(&self, next: &Good) -> Option<Refusal> {
        let key_gen = next.row.key_gen;
        self.key_gen
            .is_some_and(|last| key_gen < last)
            .then_some(Refusal::RetiredKey { key_gen })
    }
}

/// Judges the rows of one poll against what the node holds: every row is verified
/// ([`verify_row`]), and one that fails is listed and stops no other. A row whose `prev` does not match the epoch below it (when
/// that one is known) breaks the chain, and so does a map that changes against the one below it what no map may
/// change ([`bad_transition`]; `held_map` is the held epoch's map, when the node has it). When the
/// epoch below is missing, the newest map the node knows below is the reference, over any number of
/// moves ([`bad_transition_across`]), and without any map the memory is ([`MapMemory::removed`]):
/// no map above such a one is taken. When every good row is below the held epoch,
/// the newest of them is reported as older (the newer rows were deleted); when the database lists no
/// row at all, that is reported ([`Refusal::AllGone`]). The newest row left above the held epoch is
/// taken.
///
/// **Two different good maps with one number** ([`crate::dispute`]), in these rows or one of them held, open a dispute at that number.
/// So does a map that names another one before it than the one the node has: it is built on a second map with that number.
/// The maps below it are taken and none from it on, in this look and in every later one that is given the memory with the
/// dispute. Only a later map with the word of the root key about this number goes on, and it is taken on every side of the
/// dispute. Example: a node that holds 1 and is shown 2, 2' and 3 stays at 1; one that holds 2 stays at 2.
///
/// The generation that signs the chain never goes back (X-DELTA-EDGE-10): a row above the held map
/// signed by an OLDER generation than the held one ([`MapMemory::key_gen`]) is refused
/// ([`Refusal::RetiredKey`]) whatever `now` says - and so is one that follows, in the same poll, a
/// row signed by a newer generation. Such a row opens no dispute either. A retirement decided by the clock alone
/// ([`MapTrust::accepts`]) lets a generation that was retired back in for as long as the node's clock is behind its end: the
/// epoch chain refused an older EPOCH, but the retired key's NEXT epoch was taken.
///
/// The metadata group judges the maps in its log by the same rules, and again whenever a server starts. So another rule here is
/// another answer to an old entry, and the servers of a group would no longer agree: it needs a new [`crate::map::FORM`].
#[must_use]
pub fn accept_over(
    trust: &MapTrust,
    held: Option<&MapMemory>,
    held_map: Option<&ClusterMap>,
    cluster: &str,
    rows: &[MapRow],
    now: i64,
) -> Outcome {
    let held = held.filter(|h| h.cluster == cluster);
    let mut out = Outcome {
        dispute: held.and_then(|h| h.dispute.clone()),
        ..Outcome::default()
    };
    let rows: Vec<&MapRow> = rows.iter().filter(|r| r.cluster == cluster).collect();
    match held {
        Some(h) if rows.is_empty() => out.refused.push(MapRefusal {
            epoch: h.epoch,
            refusal: Refusal::AllGone { held: h.epoch },
        }),
        Some(_) | None => {
            let good = good_rows(trust, &rows, now, &mut out);
            take_from(&good, held, held_map, now, &mut out);
        }
    }
    if let Some(dispute) = &out.dispute {
        out.refused.push(MapRefusal {
            epoch: dispute.epoch,
            refusal: Refusal::Disputed {
                dispute: dispute.clone(),
            },
        });
    }
    out
}

/// The rows that verify, by their epoch, and each map once.
fn good_rows(
    trust: &MapTrust,
    rows: &[&MapRow],
    now: i64,
    out: &mut Outcome,
) -> BTreeMap<u64, Vec<Good>> {
    let mut good: BTreeMap<u64, Vec<Good>> = BTreeMap::new();
    for row in rows {
        match checked_row(trust, row, KeyHas::ToSignAt(now)) {
            Ok((map, settles)) => {
                let hash = row.hash_of_body();
                let maps = good.entry(row.epoch).or_default();
                if !maps.iter().any(|g| g.hash == hash) {
                    maps.push(Good {
                        row: (*row).clone(),
                        map,
                        hash,
                        settles,
                    });
                }
            }
            Err(refusal) => out.refused.push(MapRefusal {
                epoch: row.epoch,
                refusal,
            }),
        }
    }
    good
}

/// The two maps at `epoch` as a refusal.
fn fork(epoch: u64, held: MapHash, seen: MapHash) -> MapRefusal {
    MapRefusal {
        epoch,
        refusal: Refusal::Fork {
            held_hash: held.to_string(),
            seen_hash: seen.to_string(),
        },
    }
}

fn take_from(
    good: &BTreeMap<u64, Vec<Good>>,
    held: Option<&MapMemory>,
    held_map: Option<&ClusterMap>,
    now: i64,
    out: &mut Outcome,
) {
    let mut last = Last {
        epoch: held.map_or(0, |h| h.epoch),
        hash: held.map(|h| h.hash),
        key_gen: held.map(|h| h.key_gen),
        map: None,
    };
    if let Some(h) = held {
        let listed = good.get(&h.epoch).map(Vec::as_slice).unwrap_or_default();
        // the held epoch's map, only when it is the one the memory names; from the database when the node lost it
        last.map = held_map
            .filter(|m| m.cluster == h.cluster && m.epoch == h.epoch && map_hash(m) == h.hash)
            .or_else(|| listed.iter().find(|g| g.hash == h.hash).map(|g| &g.map));
        for seen in listed.iter().filter(|g| g.hash != h.hash) {
            if let Some(refusal) = last.retired(seen) {
                out.refused.push(MapRefusal {
                    epoch: h.epoch,
                    refusal,
                });
                continue;
            }
            out.refused.push(fork(h.epoch, h.hash, seen.hash));
            Dispute::note(&mut out.dispute, h.epoch, &[h.hash, seen.hash], now);
        }
        if let Some((newest, maps)) = good.last_key_value().filter(|(n, _)| **n < h.epoch) {
            out.refused.push(MapRefusal {
                epoch: *newest,
                refusal: Refusal::Older { held: h.epoch },
            });
            // the held map names the one before it. One that settled a dispute does not ask again: the map that lost has a good
            // signature, and whoever writes the database could put it back
            let below = newest.saturating_add(1) == h.epoch && !h.settles;
            if let Some(prev) = last.map.filter(|_| below).map(|map| map.prev) {
                let others = maps.iter().filter(|g| g.hash != prev);
                for seen in others.filter(|g| last.retired(g).is_none()) {
                    Dispute::note(&mut out.dispute, *newest, &[prev, seen.hash], now);
                }
            }
        }
    }
    let open = out.dispute.as_ref().map(|d| d.epoch);
    if let Some((epoch, seen)) = open.and_then(|epoch| Some((epoch, good.get(&epoch)?))) {
        let hashes: Vec<MapHash> = seen.iter().map(|g| g.hash).collect();
        Dispute::note(&mut out.dispute, epoch, &hashes, now);
    }

    let mut take: Option<&Good> = None;
    // the newest map that did not fit what this node holds. After one like that only a map with a word of the root key goes on
    let mut unfit = 0;
    loop {
        let next = match &out.dispute {
            Some(dispute) => {
                let from = last.epoch.max(dispute.epoch).max(unfit);
                settling(good, from, |word| word.ends(dispute))
            }
            None if unfit > 0 => settling(good, unfit, |word| {
                last.hash.is_some_and(|hash| word.lost(last.epoch, &hash))
            }),
            None => {
                let from = last.epoch.saturating_add(1);
                let Some((epoch, maps)) = good.range(from..).next() else {
                    break;
                };
                match maps.as_slice() {
                    [one] => Some(one),
                    several => match one_of(*epoch, several, &last, now, out) {
                        One::Left(one) => Some(one),
                        One::Disputed => continue,
                        One::Retired => {
                            unfit = *epoch;
                            continue;
                        }
                    },
                }
            }
        };
        let Some(next) = next else { break };
        if let Some(refusal) = last.refuses(held, next) {
            out.refused.push(MapRefusal {
                epoch: next.map.epoch,
                refusal,
            });
            if let Some(hashes) = last.parted(next).filter(|_| last.retired(next).is_none()) {
                Dispute::note(&mut out.dispute, last.epoch, &hashes, now);
            }
            // the operator may have signed a further one that fits
            unfit = next.map.epoch;
            continue;
        }
        out.dispute = None;
        unfit = 0;
        let unseen_below = next.map.epoch > 1 && last.hash != Some(next.map.prev);
        let anew_from = match &next.settles {
            Some(_) => Some(now.max(next.map.created_at)),
            None => unseen_below.then_some(now),
        };
        out.anew_from = out.anew_from.max(anew_from);
        last = Last {
            epoch: next.map.epoch,
            hash: Some(next.hash),
            key_gen: Some(next.row.key_gen),
            map: Some(&next.map),
        };
        take = Some(next);
    }
    out.take = take.map(|g| (g.row.clone(), g.map.clone()));
}

/// The first map above the number `from` with a word of the root key that `fits`.
fn settling(
    good: &BTreeMap<u64, Vec<Good>>,
    from: u64,
    fits: impl Fn(&Settlement) -> bool,
) -> Option<&Good> {
    let fits = |g: &&Good| g.settles.as_ref().is_some_and(&fits);
    let mut above = good.range(from.saturating_add(1)..);
    above.find_map(|(_, maps)| match maps.as_slice() {
        [one] => Some(one).filter(fits),
        _ => None,
    })
}

/// What is left of several maps with one number.
enum One<'a> {
    /// All others are signed by a generation that the chain has left behind.
    Left(&'a Good),
    Disputed,
    /// All of them are signed by such a generation.
    Retired,
}

/// Looks at `several` maps with the number `epoch`, and opens a dispute when two of them count.
fn one_of<'a>(
    epoch: u64,
    several: &'a [Good],
    last: &Last<'_>,
    now: i64,
    out: &mut Outcome,
) -> One<'a> {
    let mut left: Vec<&Good> = Vec::new();
    for map in several {
        match last.retired(map) {
            Some(refusal) => out.refused.push(MapRefusal { epoch, refusal }),
            None => left.push(map),
        }
    }
    match left.as_slice() {
        [] => One::Retired,
        [one] => One::Left(one),
        [first, others @ ..] => {
            for other in others {
                out.refused.push(fork(epoch, first.hash, other.hash));
                Dispute::note(&mut out.dispute, epoch, &[first.hash, other.hash], now);
            }
            One::Disputed
        }
    }
}

#[cfg(test)]
#[path = "sign_test.rs"]
mod tests;
