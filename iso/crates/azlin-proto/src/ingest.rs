//! What the metadata group checks before a placed write counts as saved.
//!
//! A write in placed storage cuts the object into 4 MiB chunks, codes each into 6 shards and sends
//! every shard to the disk the cluster map places it on. Each disk's server answers with a signed
//! receipt once the shard is synced. The commit brings the receipts along, and the metadata group
//! counts a chunk as saved only with five valid ones: so it never has to trust whoever uploaded
//! the object (an ingest server today, a client coding by itself later).
//!
//! A receipt is valid when the key the map lists for its disk's server signed it, it names this
//! chunk, bucket and the shard length the chunk's code gives, its disk is a candidate for its
//! position (the home, or a substitute further down the same order) and holds no other position,
//! and its epoch is not newer than the checker's map. The valid receipts must also keep the rule's
//! datacenter limit: three shards in one datacenter are only right while another is out.
//!
//! Chunk ids come from the session's nonce, which a server picks: a client cannot choose ids that
//! all land in one placement group, a retried chunk gets its id again, and an expired session's
//! possible ids can be listed for cleanup.

use std::collections::BTreeMap;

use ed25519_dalek::VerifyingKey;

use crate::placement::liveness::OutSet;
use crate::placement::map::{ClusterMap, Rule, ServerId};
use crate::placement::{pg_of, Placement, Placer, DATA_SHARDS, SHARDS};
use crate::raft::ChunkRef;
use crate::receipt::Receipt;

/// Receipts a chunk needs before it counts as saved: all but one, never k alone.
pub const ACK_RECEIPTS: usize = SHARDS - 1;
/// The most receipts a commit may bring per chunk: one per position, once more for a position
/// that went to a substitute after its home answered late. More is refused before any signature
/// is checked.
pub const MAX_RECEIPTS_PER_CHUNK: usize = 2 * SHARDS;
/// Bytes of a session nonce.
pub const NONCE_LEN: usize = 32;
/// How many disks of a position's candidate order a receipt may come from: every live disk.
const ALL_CANDIDATES: usize = crate::placement::map::MAX_DISKS;

/// One saved shard as the metadata group keeps it: (position, disk, BLAKE3 of its bytes).
pub type ShardRecord = (u8, u32, [u8; 32]);

/// The 64-bit id of a bucket as shard headers and receipts carry it: the first eight bytes of
/// BLAKE3 over a fixed prefix and the name, little endian. Ids may collide in theory; nothing
/// relies on them being unique, the metadata group keeps the names.
pub fn bucket_id(name: &str) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(b"azlin-bucket-v1\0");
    h.update(name.as_bytes());
    let out = h.finalize();
    let mut first = [0u8; 8];
    first.copy_from_slice(&out.as_bytes()[..8]);
    u64::from_le_bytes(first)
}

/// The id of chunk `index` of object `object` of the session with this nonce: BLAKE3 keyed with
/// the nonce over a fixed prefix and both numbers, cut to 128 bits.
pub fn chunk_id(nonce: &[u8; NONCE_LEN], object: u32, index: u32) -> [u8; 16] {
    let mut msg = [0u8; 22];
    msg[..14].copy_from_slice(b"azlin-chunk-v1");
    msg[14..18].copy_from_slice(&object.to_be_bytes());
    msg[18..].copy_from_slice(&index.to_be_bytes());
    let h = blake3::keyed_hash(nonce, &msg);
    let mut id = [0u8; 16];
    id.copy_from_slice(&h.as_bytes()[..16]);
    id
}

/// The servers' receipt keys, from the map's `sign_pubkey`s. A server whose key does not parse
/// has none, so its receipts never count.
#[derive(Debug, Clone, Default)]
pub struct ServerKeys(BTreeMap<ServerId, VerifyingKey>);

impl ServerKeys {
    pub fn of(map: &ClusterMap) -> ServerKeys {
        let keys = map
            .servers
            .iter()
            .filter_map(|s| {
                crate::keys::ed::verifying_key_from_b64(&s.sign_pubkey)
                    .ok()
                    .map(|k| (s.id, k))
            })
            .collect();
        ServerKeys(keys)
    }

    pub fn get(&self, server: ServerId) -> Option<&VerifyingKey> {
        self.0.get(&server)
    }
}

/// Why a write does not count as saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AckRefusal {
    /// A chunk without an epoch (a block chunk) in a commit that needs receipts.
    #[error("chunk {chunk} is not a placed chunk")]
    NotPlaced { chunk: String },
    /// The map cannot place the chunk's group (too few disks take shards).
    #[error("the map cannot place chunk {chunk}: {why}")]
    Unplaceable { chunk: String, why: String },
    /// More receipts than the chunks can have.
    #[error("{receipts} receipts for {chunks} chunks, at most {max} each")]
    TooMany {
        receipts: usize,
        chunks: usize,
        max: usize,
    },
    /// Fewer than [`ACK_RECEIPTS`] valid receipts; `dropped` says why each other one did not
    /// count.
    #[error("chunk {chunk}: {have} valid receipts, {ACK_RECEIPTS} needed ({})", .dropped.join("; "))]
    TooFew {
        chunk: String,
        have: u8,
        dropped: Vec<String>,
    },
    /// The valid receipts put more shards into one datacenter than the rule allows now.
    #[error("chunk {chunk}: {shards} shards in datacenter {dc}, at most {limit}")]
    Spread {
        chunk: String,
        dc: u32,
        shards: u8,
        limit: u8,
    },
    /// A receipt came under a newer map than the checker's: the checker fetches it, the writer
    /// retries.
    #[error("a receipt of map epoch {receipt}, newer than this server's {mine}")]
    NewerEpoch { receipt: u64, mine: u64 },
}

/// The check, prepared for one map and the out set of the liveness overlay (empty while nothing
/// is out). The placer is built once and reused for every chunk of every commit until the map
/// changes.
#[derive(Debug, Clone)]
pub struct AckCheck {
    /// The placement the receipts' disks are judged against, with the overlay's outs.
    placer: Placer,
    /// The map's rule: the datacenter limit after the placement's loosening.
    rule: Rule,
    /// The servers' receipt keys.
    keys: ServerKeys,
    /// The map's epoch: receipts of newer epochs are refused until the checker has that map.
    epoch: u64,
    /// What writers go around ([`crate::placement::liveness::skip_set`]): the substitutes they
    /// take for it may loosen the datacenter limit, and so may the receipts.
    skip: OutSet,
}

impl AckCheck {
    pub fn new(map: &ClusterMap, out: &OutSet) -> AckCheck {
        AckCheck::with_skip(map, out, OutSet::default())
    }

    /// The check of writers that go around `skip` (down, or in maintenance) with substitutes.
    pub fn with_skip(map: &ClusterMap, out: &OutSet, skip: OutSet) -> AckCheck {
        AckCheck {
            placer: Placer::with_out(map, out),
            rule: map.rule(),
            keys: ServerKeys::of(map),
            epoch: map.epoch,
            skip,
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The placement this check judges against: writers use the same one.
    pub fn placer(&self) -> &Placer {
        &self.placer
    }

    /// Whether `disk` may hold shard `pos` of group `pg`: it is the position's home, or a
    /// substitute further down the position's candidate order (which never includes another
    /// position's home). The shard RPCs refuse a put anywhere else.
    pub fn may_hold(&self, pg: u32, pos: u8, disk: u32) -> bool {
        if usize::from(pos) >= SHARDS {
            return false;
        }
        match self.placer.place(pg) {
            Ok(p) => self.holds(pg, &p, pos, disk),
            Err(_) => false,
        }
    }

    fn holds(&self, pg: u32, placement: &Placement, pos: u8, disk: u32) -> bool {
        placement.disks.get(usize::from(pos)) == Some(&disk)
            || self
                .placer
                .candidates(pg, placement, pos, ALL_CANDIDATES)
                .contains(&disk)
    }

    /// Checks the receipts of one chunk (receipts of other chunks are ignored) and returns the
    /// positions with a valid receipt as a bitmap (bit i = position i).
    pub fn chunk(
        &self,
        bucket: u64,
        chunk: &ChunkRef,
        receipts: &[Receipt],
    ) -> Result<u8, AckRefusal> {
        self.chunk_shards(bucket, chunk, receipts)
            .map(|(have, _)| have)
    }

    /// [`AckCheck::chunk`], with the shards the valid receipts name: (position, disk, BLAKE3),
    /// in the receipts' order. The metadata group keeps them for the check that later compares
    /// what the disks hold with what was acknowledged.
    pub fn chunk_shards(
        &self,
        bucket: u64,
        chunk: &ChunkRef,
        receipts: &[Receipt],
    ) -> Result<(u8, Vec<ShardRecord>), AckRefusal> {
        let name = crate::hex(&chunk.id);
        if !chunk.is_placed() {
            return Err(AckRefusal::NotPlaced { chunk: name });
        }
        let pg = pg_of(&chunk.id);
        let placement = self.placer.place(pg).map_err(|e| AckRefusal::Unplaceable {
            chunk: name.clone(),
            why: e.to_string(),
        })?;
        let shard_len = crate::shard::shard_len(chunk.len as usize, DATA_SHARDS);
        let mut have = 0u8;
        let mut accepted: Vec<ShardRecord> = Vec::with_capacity(SHARDS);
        let mut disks: Vec<u32> = Vec::with_capacity(SHARDS);
        let mut per_dc: BTreeMap<u32, u8> = BTreeMap::new();
        let mut dropped = Vec::new();
        for r in receipts.iter().filter(|r| r.chunk == chunk.id) {
            if r.epoch > self.epoch {
                return Err(AckRefusal::NewerEpoch {
                    receipt: r.epoch,
                    mine: self.epoch,
                });
            }
            let why = |what: &str| format!("position {} on disk {}: {what}", r.pos, r.disk);
            if usize::from(r.pos) >= SHARDS {
                dropped.push(why("no such position"));
                continue;
            }
            let bit = 1u8 << r.pos;
            if have & bit != 0 {
                // a second receipt for a position already counted (a late home and its
                // substitute): one shard per position counts
                continue;
            }
            if r.bucket != bucket {
                dropped.push(why("another bucket"));
                continue;
            }
            if r.epoch == 0 {
                dropped.push(why("no epoch"));
                continue;
            }
            if usize::try_from(r.len).ok() != Some(shard_len) {
                dropped.push(why(&format!("{} bytes, the code gives {shard_len}", r.len)));
                continue;
            }
            if disks.contains(&r.disk) {
                dropped.push(why("the disk holds another position"));
                continue;
            }
            let Some((server, dc)) = self.placer.location(r.disk) else {
                dropped.push(why("not a disk of the map"));
                continue;
            };
            let Some(key) = self.keys.get(server) else {
                dropped.push(why("its server has no key in the map"));
                continue;
            };
            if r.verify(key).is_err() {
                dropped.push(why("the signature is not its server's"));
                continue;
            }
            if !self.holds(pg, &placement, r.pos, r.disk) {
                dropped.push(why("no candidate for the position"));
                continue;
            }
            have |= bit;
            disks.push(r.disk);
            accepted.push((r.pos, r.disk, r.blake3));
            let n = per_dc.entry(dc).or_insert(0);
            *n = n.saturating_add(1);
        }
        let count = have.count_ones() as u8;
        if usize::from(count) < ACK_RECEIPTS {
            return Err(AckRefusal::TooFew {
                chunk: name,
                have: count,
                dropped,
            });
        }
        // the substitutes of what writers go around loosen the limit as far as they needed:
        // a datacenter of three away for 5 minutes, its shards go 3 + 3 into the other two
        // (CHAOSSTORE28 dc-down-substitutes: every such write was refused as a spread of 3)
        let relax = if self.skip.is_empty() {
            placement.relax
        } else {
            self.placer.substituted(pg, &placement, &self.skip).1
        };
        let (dc_limit, _) = self.rule.limits(relax);
        if let Some((dc, n)) = per_dc.iter().find(|(_, n)| **n > dc_limit) {
            return Err(AckRefusal::Spread {
                chunk: name,
                dc: *dc,
                shards: *n,
                limit: dc_limit,
            });
        }
        Ok((have, accepted))
    }

    /// Checks every chunk of a commit; all must be saved. Returns the chunks saved with a position
    /// missing: (chunk id, bitmap of the positions without a valid receipt), in chunk order.
    pub fn commit(
        &self,
        bucket: u64,
        chunks: &[ChunkRef],
        receipts: &[Receipt],
    ) -> Result<Vec<([u8; 16], u8)>, AckRefusal> {
        self.commit_shards(bucket, chunks, receipts)
            .map(|(missing, _)| missing)
    }

    /// [`AckCheck::commit`], with each chunk's saved shards ([`AckCheck::chunk_shards`]).
    #[allow(clippy::type_complexity)]
    pub fn commit_shards(
        &self,
        bucket: u64,
        chunks: &[ChunkRef],
        receipts: &[Receipt],
    ) -> Result<(Vec<([u8; 16], u8)>, Vec<([u8; 16], Vec<ShardRecord>)>), AckRefusal> {
        let max = chunks.len().saturating_mul(MAX_RECEIPTS_PER_CHUNK);
        if receipts.len() > max {
            return Err(AckRefusal::TooMany {
                receipts: receipts.len(),
                chunks: chunks.len(),
                max: MAX_RECEIPTS_PER_CHUNK,
            });
        }
        if let Some(c) = chunks.iter().find(|c| !c.is_placed()) {
            return Err(AckRefusal::NotPlaced {
                chunk: crate::hex(&c.id),
            });
        }
        let mut by_chunk: BTreeMap<[u8; 16], Vec<Receipt>> = BTreeMap::new();
        for r in receipts {
            by_chunk.entry(r.chunk).or_default().push(*r);
        }
        let all = (1u8 << SHARDS) - 1;
        let mut missing = Vec::new();
        let mut shards = Vec::with_capacity(chunks.len());
        for c in chunks {
            let rs = by_chunk.get(&c.id).map(|v| v.as_slice()).unwrap_or(&[]);
            let (have, saved) = self.chunk_shards(bucket, c, rs)?;
            if have != all {
                missing.push((c.id, all & !have));
            }
            shards.push((c.id, saved));
        }
        Ok((missing, shards))
    }
}
