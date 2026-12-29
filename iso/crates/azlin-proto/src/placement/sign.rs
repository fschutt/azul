//! The map's canonical bytes, its hash chain, the operator's map key, and what a node accepts.
//!
//! - **Bytes:** the map's fields in a fixed order, typed and length-prefixed with
//!   [`crate::rowsig::Msg`], so no serializer version can change what was signed. Turso stores
//!   the map as JSON next to the signature; a reader parses it and rebuilds the bytes.
//! - **Chain:** each epoch names the BLAKE3 of the previous epoch's bytes (`prev`), and a node
//!   remembers the newest epoch and hash it took. A map at a lower epoch, or a different map at
//!   the same epoch (a fork), is refused, whatever Turso lists later.
//! - **Key:** a map key (Ed25519) that only the operator holds, never the token master: a stolen
//!   token-server secret must not be able to add a rogue server that receives shards. Map keys
//!   form generations like the token masters' ([`crate::master`]): node.toml anchors the first,
//!   and each generation vouches for the next under the [`MAP_VOUCH`] domain.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::map::{ClusterMap, DiskId, DiskState, MapError};
use crate::keys::ed;
use crate::master::{self, GenerationRow, Pin, Trust};
use crate::rowsig::Msg;

/// The vouch domain of map keys (the token masters use [`master::MASTER_VOUCH`]).
pub const MAP_VOUCH: &[u8] = b"azlin-map-key-vouch-v1";

/// A map's JSON may be at most this long (3 datacenters x 3 servers x 12 disks is about 15 KB).
pub const MAX_BODY: usize = 1 << 20;

/// A superseded map key still signs new epochs this long after the next one's activation.
/// `azctl map key rotate` re-signs the current map with the new key at once, so a node never
/// depends on a retired key for long.
pub const KEY_OVERLAP_SECS: crate::units::Secs = crate::units::Secs::new(86_400);

/// How many map rows a node reads per poll: the newest at or above the epoch it holds.
pub const POLL_ROWS: usize = 16;

/// The most bytes of map bodies one poll asks for, the newest row's always (ARCH27 K8 PATTERN:
/// [`POLL_ROWS`] rows of up to [`MAX_BODY`] each are 16 MiB, past sqld's answer limit, and a poll
/// refused for its size kept the node on its old map for good). The bodies travel as escaped
/// JSON strings: a quarter more still fits the limit.
pub const POLL_BUDGET: crate::units::ByteSize = crate::units::ByteSize::mib(6);

const _: () = assert!(
    POLL_BUDGET.get() / 4 * 5 < crate::release::SQLD_MAX_RESPONSE_BYTES.get()
        && MAX_BODY as u64 <= POLL_BUDGET.get()
);

/// The canonical bytes of a map: what the signature and the hash chain cover. Lists are written
/// in id order, so the bytes do not depend on the order the JSON lists things in.
pub fn canonical(map: &ClusterMap) -> Vec<u8> {
    let r = map.rule;
    let mut m = Msg::new("cluster_maps")
        .text(&map.cluster)
        .int(i64::try_from(map.epoch).unwrap_or(-1))
        .text(&map.prev)
        .int(map.created_at)
        .int(i64::from(map.pg_bits))
        .int(i64::from(r.max_per_dc))
        .int(i64::from(r.max_per_server))
        .int(i64::from(r.whole_dc))
        .int(i64::from(r.whole_server));
    let mut dcs: Vec<_> = map.dcs.iter().collect();
    dcs.sort_by_key(|d| d.id);
    m = m.int(dcs.len() as i64);
    for d in dcs {
        m = m.int(i64::from(d.id)).text(&d.name).text(&d.metro);
    }
    let mut servers: Vec<_> = map.servers.iter().collect();
    servers.sort_by_key(|s| s.id);
    m = m.int(servers.len() as i64);
    for s in servers {
        m = m
            .int(i64::from(s.id))
            .int(i64::from(s.dc))
            .text(&s.name)
            .text(&s.sign_pubkey)
            .text(s.state.as_str())
            .text(&s.cluster_addr)
            .text(&s.public_url);
    }
    let mut disks: Vec<_> = map.disks.iter().collect();
    disks.sort_by_key(|k| k.id);
    m = m.int(disks.len() as i64);
    for k in disks {
        m = m
            .int(i64::from(k.id))
            .int(i64::from(k.server))
            .text(&k.tag)
            .int(i64::from(k.capacity_gb))
            .text(k.state.as_str())
            .int(i64::from(k.weight_milli));
    }
    let mut voters = map.meta_voters.clone();
    voters.sort_unstable();
    m = m.int(voters.len() as i64);
    for v in voters {
        m = m.int(i64::from(v));
    }
    m.bytes()
}

/// BLAKE3 of the canonical bytes.
pub fn map_hash(map: &ClusterMap) -> [u8; 32] {
    *blake3::hash(&canonical(map)).as_bytes()
}

/// [`map_hash`] as lowercase hex (`prev`, `cluster_maps.hash`).
pub fn map_hash_hex(map: &ClusterMap) -> String {
    crate::hex(&map_hash(map))
}

/// One `cluster_maps` row: append-only, one per (cluster, epoch).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRow {
    /// The cluster and epoch, repeated outside the body so a reader can query by them; they
    /// must match the body's.
    pub cluster: String,
    pub epoch: u64,
    /// The map as JSON.
    pub body: String,
    /// Hex BLAKE3 of the canonical bytes: what the next epoch's `prev` names.
    pub hash: String,
    /// The map-key generation whose key signed it.
    pub key_gen: u32,
    /// Ed25519 over the canonical bytes, base64.
    pub sig: String,
    /// When it was signed (the body's created_at).
    pub created_at: i64,
}

impl MapRow {
    /// The map in the row, parsed and checked (not the signature: see [`verify_row`]).
    pub fn parse(&self) -> Result<ClusterMap, MapError> {
        if self.body.len() > MAX_BODY {
            return Err(MapError::Invalid(format!(
                "the body is longer than {MAX_BODY} bytes"
            )));
        }
        let map: ClusterMap = serde_json::from_str(&self.body)
            .map_err(|e| MapError::Invalid(format!("the body is not a map: {e}")))?;
        map.validate()?;
        Ok(map)
    }
}

/// An operator map key of one generation. Never printed: `Debug` shows the generation only.
#[derive(Clone)]
pub struct MapKey {
    /// The generation: rows name it (`key_gen`), anchors carry it (`g<N>:`).
    pub gen: u32,
    /// The Ed25519 key; private so it cannot be printed or copied out by accident.
    key: ed25519_dalek::SigningKey,
}

impl std::fmt::Debug for MapKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MapKey(generation {})", self.gen)
    }
}

fn split_gen(s: &str) -> Option<(u32, &str)> {
    let rest = s.trim().strip_prefix('g')?;
    let (n, value) = rest.split_once(':')?;
    Some((n.parse().ok()?, value))
}

impl MapKey {
    /// A fresh random key of generation `gen`.
    pub fn generate(gen: u32) -> MapKey {
        let mut seed = [0u8; 32];
        crate::random_bytes(&mut seed);
        MapKey::from_seed(gen, seed)
    }

    pub fn from_seed(gen: u32, seed: [u8; 32]) -> MapKey {
        MapKey {
            gen,
            key: ed25519_dalek::SigningKey::from_bytes(&seed),
        }
    }

    /// `g<N>:<base64 seed>`, the keychain's form.
    pub fn from_entry(s: &str) -> Result<MapKey, String> {
        let (gen, value) = split_gen(s).ok_or("a map key is g<N>:<base64 seed>")?;
        let key = ed::signing_key_from_b64(value).map_err(|e| format!("map key g{gen}: {e}"))?;
        Ok(MapKey { gen, key })
    }

    pub fn entry(&self) -> String {
        format!("g{}:{}", self.gen, crate::b64(&self.key.to_bytes()))
    }

    pub fn public_b64(&self) -> String {
        crate::b64(self.key.verifying_key().as_bytes())
    }

    /// node.toml's `[map] keys` entry: `g<N>:<base64 public key>`.
    pub fn anchor(&self) -> String {
        format!("g{}:{}", self.gen, self.public_b64())
    }

    pub fn pin(&self, activated_at: i64) -> Pin {
        Pin {
            gen: self.gen,
            pubkey: self.public_b64(),
            activated_at,
        }
    }

    /// The first generation's `map_keys` row: vouched for by nobody (node.toml anchors it).
    pub fn root_row(&self, activated_at: i64) -> GenerationRow {
        GenerationRow {
            gen: self.gen,
            pubkey: self.public_b64(),
            vouched_by: None,
            vouch: None,
            activated_at,
        }
    }

    /// `next`'s `map_keys` row, vouched for by this key.
    pub fn vouch(&self, next: &MapKey, activated_at: i64) -> GenerationRow {
        let pubkey = next.public_b64();
        let msg = master::vouch_message_in(MAP_VOUCH, next.gen, &pubkey, self.gen, activated_at);
        GenerationRow {
            gen: next.gen,
            vouch: Some(ed::sign_b64(&self.key, &msg)),
            pubkey,
            vouched_by: Some(self.gen),
            activated_at,
        }
    }

    /// The signature (base64) of another operator document's canonical bytes. The price ladders
    /// are signed with this key too; their rowsig table name keeps their bytes apart from a map's.
    pub fn sign_bytes(&self, msg: &[u8]) -> String {
        ed::sign_b64(&self.key, msg)
    }

    /// The signed row of `map`. The map is checked first: a key never signs a map a node would
    /// refuse.
    pub fn sign(&self, map: &ClusterMap) -> Result<MapRow, MapError> {
        map.validate()?;
        let body = serde_json::to_string(map)
            .map_err(|e| MapError::Invalid(format!("the map does not serialize: {e}")))?;
        let bytes = canonical(map);
        Ok(MapRow {
            cluster: map.cluster.clone(),
            epoch: map.epoch,
            body,
            hash: crate::hex(blake3::hash(&bytes).as_bytes()),
            key_gen: self.gen,
            sig: ed::sign_b64(&self.key, &bytes),
            created_at: map.created_at,
        })
    }
}

/// Which map keys a node trusts: node.toml's anchors, else its pins (trust on first use, dev
/// builds only), then every newer generation vouched for by the newest trusted one.
pub fn key_trust(anchors: &[Pin], pins: &[Pin], rows: &[GenerationRow], allow_tofu: bool) -> Trust {
    master::evaluate_with_in(MAP_VOUCH, anchors, pins, rows, allow_tofu)
}

/// Whether `row` was vouched for by the older map key `voucher`: what the row says, its time included,
/// then comes from somebody who held that key.
pub fn vouched_by(row: &GenerationRow, voucher: &Pin) -> bool {
    row.vouched_by == Some(voucher.gen) && row.vouch_verifies_in(MAP_VOUCH, &voucher.pubkey)
}

/// The key rows a node remembers (so deleting a newer key's row cannot bring back an older key).
pub fn keys_to_remember(trust: &Trust, rows: &[GenerationRow]) -> Vec<GenerationRow> {
    trust.rows_to_remember_in(MAP_VOUCH, rows)
}

/// Why a node does not take a map row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum Refusal {
    /// No map key is anchored or pinned: no map counts until one is.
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
    BadBody {
        why: String,
    },
    /// The row's hash is not the hash of its body.
    HashMismatch,
    /// The row's cluster or epoch differs from its body's.
    WrongRow {
        why: String,
    },
    /// Lower than the epoch this node holds: the newer rows are gone from Turso, or a replay.
    Older {
        held: u64,
    },
    /// A different map at an epoch this node already has (or two at one epoch).
    Fork {
        held_hash: String,
        seen_hash: String,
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
}

impl Refusal {
    /// Whether the operator must be alerted (someone signs or replays maps they should not),
    /// rather than a plain warning.
    pub fn alerts(&self) -> bool {
        matches!(
            self,
            Refusal::Fork { .. }
                | Refusal::BrokenChain { .. }
                | Refusal::BadSignature { .. }
                | Refusal::Older { .. }
                | Refusal::BadTransition { .. }
                | Refusal::DroppedDisk { .. }
        )
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoTrustedKey => write!(f, "no map key is anchored or pinned"),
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
            Refusal::BadBody { why } => write!(f, "{why}"),
            Refusal::HashMismatch => write!(f, "the row's hash is not its body's"),
            Refusal::WrongRow { why } => write!(f, "{why}"),
            Refusal::Older { held } => write!(f, "older than epoch {held}, which this node holds"),
            Refusal::Fork {
                held_hash,
                seen_hash,
            } => write!(
                f,
                "a fork: this epoch is held with hash {}, the row has {}",
                short(held_hash),
                short(seen_hash)
            ),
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
        }
    }
}

fn short(h: &str) -> &str {
    h.get(..12).unwrap_or(h)
}

/// A refused row and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRefusal {
    /// The refused row's epoch.
    pub epoch: u64,
    /// Why it was refused.
    pub refusal: Refusal,
}

/// The newest epoch a node took and its hash, kept on disk so that deleting rows in Turso cannot
/// roll the node back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapMemory {
    /// The cluster the memory is of (a node reads one).
    pub cluster: String,
    /// The newest epoch taken: nothing lower is taken again.
    pub epoch: u64,
    /// Its hash: a different map at this epoch is a fork, and the next epoch's prev must name it.
    pub hash: String,
    /// The key generation that signed that map. The generation that signs the chain never goes back
    /// ([`accept_over`], X-DELTA-EDGE-10), and the memory is what survives when the held map itself does
    /// not (a cached body that no longer matches its hash, X-DELTA-NODE5-11): it carries the generation
    /// with the epoch and the hash. None in a memory written before the field was there, and where the
    /// caller keeps no generation (the token server's): the guard then has nothing to go on and the
    /// clock decides, as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_gen: Option<u32>,
}

/// A row's map, after every check but the chain: the signature by a trusted, not retired key,
/// the body's size and content, the hash.
pub fn verify_row(trust: &Trust, row: &MapRow, now: i64) -> Result<ClusterMap, Refusal> {
    if trust.trusted.is_empty() {
        return Err(Refusal::NoTrustedKey);
    }
    if row.sig.trim().is_empty() {
        return Err(Refusal::Unsigned);
    }
    let map = row
        .parse()
        .map_err(|e| Refusal::BadBody { why: e.to_string() })?;
    if map.cluster != row.cluster || map.epoch != row.epoch {
        return Err(Refusal::WrongRow {
            why: format!(
                "the row says {} epoch {}, its body {} epoch {}",
                row.cluster, row.epoch, map.cluster, map.epoch
            ),
        });
    }
    let bytes = canonical(&map);
    let hash = crate::hex(blake3::hash(&bytes).as_bytes());
    if !crate::ct_eq(hash.as_bytes(), row.hash.trim().as_bytes()) {
        return Err(Refusal::HashMismatch);
    }
    let Some(pin) = trust.pin(row.key_gen) else {
        return Err(Refusal::UntrustedKey {
            key_gen: row.key_gen,
        });
    };
    if ed::verify_b64(&pin.pubkey, &bytes, row.sig.trim()).is_err() {
        return Err(Refusal::BadSignature {
            key_gen: row.key_gen,
        });
    }
    if !trust.accepts(row.key_gen, now, KEY_OVERLAP_SECS.to_i64()) {
        return Err(Refusal::RetiredKey {
            key_gen: row.key_gen,
        });
    }
    Ok(map)
}

/// What a poll's rows give a node.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The newest good map above the one held, to install and remember.
    pub take: Option<(MapRow, ClusterMap)>,
    /// Every row not taken for a reason worth an event (older history below the held epoch is
    /// not listed unless every row is below it).
    pub refused: Vec<MapRefusal>,
}

/// The first disk of `below` that `next`, the epoch right after it, moves in a way
/// [`DiskState::may_become`] does not allow ([`Refusal::BadTransition`]) or no longer lists
/// ([`Refusal::DroppedDisk`]). A disk `below` does not have is new and may enter in any state the
/// operator gave it.
pub fn bad_transition(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    disk_moves(below, next, DiskState::may_become)
}

/// [`bad_transition`] between `below` and a `next` any number of epochs later, whose epochs
/// between the node does not have (it was more than one poll behind, or rows were deleted): each
/// disk's state must be reachable in moves the table allows ([`DiskState::may_reach`]), and no
/// disk may be gone. A disk dropped and added back in the epochs between is caught here too.
pub fn bad_transition_across(below: &ClusterMap, next: &ClusterMap) -> Option<Refusal> {
    disk_moves(below, next, DiskState::may_reach)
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
pub fn accept(
    trust: &Trust,
    held: Option<&MapMemory>,
    cluster: &str,
    rows: &[MapRow],
    now: i64,
) -> Outcome {
    accept_over(trust, held, None, None, cluster, rows, now)
}

/// Judges the rows of one poll against what the node holds: every row is verified
/// ([`verify_row`]); a different map at an epoch already held, or two different good maps at one
/// epoch, is a fork; a row whose `prev` does not match the epoch below it (when that one is
/// known) breaks the chain, and so does a disk that changes state in a way the table forbids
/// against the map below it, or is dropped ([`bad_transition`]; `held_map` is the held epoch's
/// map, when the node has it). When the epoch below is missing, the newest map the node knows
/// below is the reference, over any number of moves ([`bad_transition_across`]): nothing at or
/// above a refusal is taken. When every good row is below the held epoch,
/// the newest of them is reported as older (the newer rows were deleted). The newest row left
/// above the held epoch is taken.
///
/// The generation that signs the chain never goes back (X-DELTA-EDGE-10): `held_gen` is the key
/// generation that signed the held map - or, when the caller has only the memory of the map (its body
/// no longer matches its hash), the generation the memory carries ([`MapMemory::key_gen`],
/// X-DELTA-NODE5-11) - and a row above it signed by an OLDER generation is refused
/// ([`Refusal::RetiredKey`]) whatever `now` says - and so is one that follows, in the same poll, a
/// row signed by a newer generation. A retirement decided by the clock alone ([`Trust::accepts`]) lets
/// a generation that was retired back in for as long as the node's clock is behind its end: the epoch
/// chain refused an older EPOCH, but the retired key's NEXT epoch was taken.
pub fn accept_over(
    trust: &Trust,
    held: Option<&MapMemory>,
    held_map: Option<&ClusterMap>,
    held_gen: Option<u32>,
    cluster: &str,
    rows: &[MapRow],
    now: i64,
) -> Outcome {
    let mut out = Outcome::default();
    let held = held.filter(|h| h.cluster == cluster);
    // the held epoch's map, only when it is the one the memory names
    let held_map = held_map.filter(|m| {
        held.is_some_and(|h| {
            m.cluster == h.cluster && m.epoch == h.epoch && map_hash_hex(m) == h.hash
        })
    });
    // epoch -> (row, map, hash) of the rows that verify
    let mut good: BTreeMap<u64, (MapRow, ClusterMap, String)> = BTreeMap::new();
    let mut forked: Vec<u64> = Vec::new();
    for row in rows.iter().filter(|r| r.cluster == cluster) {
        let map = match verify_row(trust, row, now) {
            Ok(m) => m,
            Err(refusal) => {
                out.refused.push(MapRefusal {
                    epoch: row.epoch,
                    refusal,
                });
                continue;
            }
        };
        let hash = row.hash.trim().to_ascii_lowercase();
        if let Some((_, _, other)) = good.get(&row.epoch) {
            if *other != hash {
                out.refused.push(MapRefusal {
                    epoch: row.epoch,
                    refusal: Refusal::Fork {
                        held_hash: other.clone(),
                        seen_hash: hash,
                    },
                });
                forked.push(row.epoch);
            }
            continue;
        }
        good.insert(row.epoch, (row.clone(), map, hash));
    }
    for e in &forked {
        good.remove(e);
    }
    if let Some(h) = held {
        if let Some((_, _, hash)) = good.get(&h.epoch) {
            if *hash != h.hash {
                out.refused.push(MapRefusal {
                    epoch: h.epoch,
                    refusal: Refusal::Fork {
                        held_hash: h.hash.clone(),
                        seen_hash: hash.clone(),
                    },
                });
                // a fork at the held epoch: nothing above it chains onto what this node has
                return out;
            }
        }
        let newest = good.keys().next_back().copied();
        if let Some(n) = newest {
            if n < h.epoch {
                out.refused.push(MapRefusal {
                    epoch: n,
                    refusal: Refusal::Older { held: h.epoch },
                });
            }
        }
    }
    let floor = held.map(|h| h.epoch).unwrap_or(0);
    // the generation that signed the epoch below the one being judged: the held map's, then each taken
    let mut last_gen: Option<u32> = held.and(held_gen.or_else(|| held.and_then(|h| h.key_gen)));
    let mut take: Option<u64> = None;
    // the newest map this node knows below the epoch being judged: the held one, then each taken
    let mut last_known: Option<&ClusterMap> = held_map;
    for (&epoch, (row, map, _)) in good.range(floor.saturating_add(1)..) {
        // the hash of the epoch below, when this node knows it
        let below = epoch.saturating_sub(1);
        let known = match held {
            Some(h) if h.epoch == below => Some(h.hash.clone()),
            _ => good.get(&below).map(|(_, _, hash)| hash.clone()),
        };
        if let Some(prev) = known {
            if prev != map.prev.to_ascii_lowercase() {
                out.refused.push(MapRefusal {
                    epoch,
                    refusal: Refusal::BrokenChain { prev_epoch: below },
                });
                break;
            }
        }
        // the map below, when this node knows it: no disk makes a move the table forbids
        let below_map = match held_map {
            Some(m) if m.epoch == below => Some(m),
            _ => good.get(&below).map(|(_, m, _)| m),
        };
        let moved = match below_map {
            Some(b) => bad_transition(b, map),
            // the epochs between are missing (TESTREVIEW27): the newest map known below, over
            // any number of moves, so a gap is no way around the table
            None => last_known.and_then(|k| bad_transition_across(k, map)),
        };
        if let Some(refusal) = moved {
            out.refused.push(MapRefusal { epoch, refusal });
            break;
        }
        // the generation never goes back along the chain: no clock brings a retired key's epoch in
        if last_gen.is_some_and(|g| row.key_gen < g) {
            out.refused.push(MapRefusal {
                epoch,
                refusal: Refusal::RetiredKey {
                    key_gen: row.key_gen,
                },
            });
            break;
        }
        last_gen = Some(row.key_gen);
        take = Some(epoch);
        last_known = Some(map);
    }
    if let Some(e) = take {
        if let Some((row, map, _)) = good.remove(&e) {
            out.take = Some((row, map));
        }
    }
    out
}
