//! The shard RPCs between servers. An ingest server, a repairing disk or a reader puts, gets and
//! checks shards on another server's disks over a link of the cluster. Bodies are postcard; a
//! put carries the shard's bytes after its head, and a get's answer carries them after its own
//! head ([`frame`]).
//!
//! Every request names the server that sends it (`from`). The receiving server compares that with
//! the one that proved itself on the link, so a server can only ever speak for itself.
//!
//! | path | request | answer |
//! |---|---|---|
//! | [`PUT`] | [`PutShard`] head + shard bytes | [`PutReply`] |
//! | [`GET`] | [`GetShard`] | [`GetReply`] head + shard bytes when found |
//! | [`HAS`] | [`HasShard`] | `Option<Receipt>`: a fresh receipt when a disk holds it |
//! | [`LIST`] | [`ListPg`] | [`ListReply`] |
//! | [`DIGEST`] | [`DigestPg`] | [`PgDigest`] |
//! | [`DIGESTS`] | [`DigestMany`] | [`DigestsReply`] |
//! | [`PEEK`] | [`Peek`] | [`PeekReply`] |

use serde::{Deserialize, Serialize};

use crate::placement::names::MapHash;
use crate::receipt::Receipt;

/// Every shard RPC's path starts with this.
pub const PREFIX: &str = "/rpc/shard/";
pub const PUT: &str = "/rpc/shard/put";
pub const GET: &str = "/rpc/shard/get";
pub const HAS: &str = "/rpc/shard/has";
pub const LIST: &str = "/rpc/shard/list";
pub const DIGEST: &str = "/rpc/shard/digest";
pub const DIGESTS: &str = "/rpc/shard/digests";
pub const PEEK: &str = "/rpc/shard/peek";

/// The most entries one page of a PG listing holds; a caller asking for more gets this many.
pub const MAX_LIST: u32 = 1000;
/// The most placement groups one [`DigestMany`] names.
pub const MAX_DIGESTS: usize = 1024;
/// The most keys one [`Peek`] names.
pub const MAX_PEEK: usize = 1024;
/// The largest head of a framed body. Heads are a few hundred bytes; a longer one is refused
/// before it is decoded.
pub const MAX_HEAD: usize = 16 * 1024;

/// Which shard: the chunk's placement group, the chunk and the position in its code. The PG comes
/// first because every disk's index is ordered by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ShardKey {
    /// The chunk's placement group, as the map's placement computes it from the chunk id.
    pub pg: u32,
    /// The chunk's id.
    pub chunk: [u8; 16],
    /// Which shard of the chunk.
    pub pos: u8,
}

/// The head of a put; the shard's bytes follow it in the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutShard {
    /// The calling server's node id; it must be the one the TLS handshake proved.
    pub from: u64,
    /// The map's id of the target disk.
    pub disk: u32,
    /// Which shard.
    pub key: ShardKey,
    /// The bucket (metadata group id) the chunk belongs to.
    pub bucket: u64,
    /// The map epoch the caller placed the shard under. An older one than the server's is
    /// answered with [`PutReply::StaleMap`].
    pub epoch: u64,
    /// Data shards of the chunk's code.
    pub k: u8,
    /// Parity shards of the chunk's code.
    pub m: u8,
    /// BLAKE3 of the shard's bytes; the server checks the bytes against it before writing.
    pub blake3: [u8; 32],
    /// Bytes of the whole chunk.
    pub chunk_len: u32,
    /// BLAKE3 of the whole chunk, stored in the shard's header for any later rebuild.
    pub chunk_blake3: [u8; 32],
}

/// The answer to a put.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PutReply {
    /// The shard is durable; here is the receipt. A repeat of a stored shard with the same bytes
    /// gets the receipt again, with the epoch the shard was first placed under.
    Stored(Receipt),
    /// The caller's map is older than the server's: the newest epoch the server knows and the
    /// hash of that map, so the caller can fetch it and place again.
    StaleMap { epoch: u64, hash: MapHash },
    /// The disk is not this server's, or not a place for this position at the current epoch.
    NotCandidate,
    /// The disk is full: use the next candidate.
    Full,
    /// Not now (the disk's queue is full, the disk failed, the server is fetching a newer map):
    /// retry later or use the next candidate.
    Busy(String),
    /// The disk holds this chunk and position with other bytes (this hash): refused.
    Conflict { blake3: [u8; 32] },
}

impl PutReply {
    /// The HTTP status a front for direct client uploads answers with: 409 for a stale map, 421
    /// for a disk that is no candidate, 507 for a full disk, 503 for busy, 412 for other bytes
    /// under the same chunk and position.
    pub fn status(&self) -> u16 {
        match self {
            PutReply::Stored(_) => 200,
            PutReply::StaleMap { .. } => 409,
            PutReply::NotCandidate => 421,
            PutReply::Full => 507,
            PutReply::Busy(_) => 503,
            PutReply::Conflict { .. } => 412,
        }
    }
}

/// Reads a shard, or a range inside it. Without a disk, every disk of the server is looked at (a
/// substitute may hold it on another disk than its home).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetShard {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk to read, or none for any disk of the server.
    pub disk: Option<u32>,
    /// Which shard.
    pub key: ShardKey,
    /// Only these bytes of the shard: (offset, length). The server reads and checks just the
    /// 64 KiB blocks they lie in. None reads the whole shard and checks its BLAKE3.
    pub range: Option<(u32, u32)>,
}

/// Part of a read inside a chunk: `len` bytes at `offset` of data shard `pos`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardRange {
    /// Which data shard, below k.
    pub pos: u8,
    /// Where in the shard the bytes start.
    pub offset: u32,
    /// How many bytes.
    pub len: u32,
}

/// Bytes per shard of a chunk of `chunk_len` bytes coded with `k` data shards: the chunk split
/// evenly, rounded up to 64 bytes for the Reed-Solomon coder. A k of 0 counts as 1.
pub fn shard_len(chunk_len: usize, k: usize) -> usize {
    let per = chunk_len.div_ceil(k.max(1)).max(1);
    per.div_ceil(64).saturating_mul(64)
}

/// The data shards, and the ranges in them, that hold bytes `offset .. offset + len` of a chunk
/// of `chunk_len` bytes. The code is systematic: data shard i holds the chunk's bytes from
/// i x [`shard_len`] on, so while the data shards are healthy a range is read from them alone,
/// with no decoding; a small range lies in one shard. A range past the chunk's end is cut there.
pub fn data_ranges(chunk_len: u32, k: u8, offset: u32, len: u32) -> Vec<ShardRange> {
    // at least 64, so the divisions below are safe
    let shard = shard_len(chunk_len as usize, usize::from(k)) as u64;
    let end = (u64::from(offset) + u64::from(len)).min(u64::from(chunk_len));
    let mut at = u64::from(offset);
    let mut out = Vec::new();
    // every step takes at least one byte and ends a shard or the range, so there are at most k
    while at < end {
        let in_shard = at % shard;
        let take = (shard - in_shard).min(end - at);
        // `at` is below the chunk's length, which is at most k shards, so the position is below k
        // and the offset and length fit a shard's u32
        out.push(ShardRange {
            pos: (at / shard) as u8,
            offset: in_shard as u32,
            len: take as u32,
        });
        at += take;
    }
    out
}

/// What a shard's header says, as a get returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShardInfo {
    /// The map's id of the disk that holds it.
    pub disk: u32,
    /// The bucket the chunk belongs to.
    pub bucket: u64,
    /// The epoch it was placed under.
    pub epoch: u64,
    /// Data shards of the chunk's code.
    pub k: u8,
    /// Parity shards of the chunk's code.
    pub m: u8,
    /// The shard's length.
    pub len: u32,
    /// BLAKE3 of the shard's bytes.
    pub blake3: [u8; 32],
    /// Bytes of the whole chunk, from the shard's header: only a whole-shard read reads it.
    pub chunk_len: Option<u32>,
    /// BLAKE3 of the whole chunk, from the shard's header (whole-shard reads only).
    pub chunk_blake3: Option<[u8; 32]>,
    /// When it was written, on the node's clock.
    pub written_at: crate::units::UnixSecs<crate::units::NodeClock>,
    /// The epoch the shard's header on the disk names (whole-shard reads only), which a whole
    /// read compares with `epoch`, the one the store recorded for it. Absent from older nodes.
    #[serde(default)]
    pub header_epoch: Option<u64>,
}

/// The head of a get's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GetReply {
    /// The shard's bytes follow the head; the server checked them against their BLAKE3.
    Found(ShardInfo),
    /// No disk asked about holds it.
    Missing,
    /// A disk holds it, but its bytes no longer match their hash: count it as missing.
    Corrupt,
    /// Not now: retry, or read another position.
    Busy(String),
}

/// Asks whether a disk holds a shard; the answer is a fresh receipt if one does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HasShard {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk to look at, or none for any disk of the server.
    pub disk: Option<u32>,
    /// Which shard.
    pub key: ShardKey,
}

/// One page of the live shards of a PG on a disk, in (chunk, position) order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListPg {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk.
    pub disk: u32,
    /// The placement group.
    pub pg: u32,
    /// Start after this (chunk, position); none for the first page.
    pub after: Option<([u8; 16], u8)>,
    /// At most this many entries, capped at [`MAX_LIST`].
    pub limit: u32,
}

/// One live shard in a PG listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListEntry {
    /// The chunk's id.
    pub chunk: [u8; 16],
    /// Which shard of the chunk.
    pub pos: u8,
    /// The bucket the chunk belongs to.
    pub bucket: u64,
    /// The shard's length.
    pub len: u32,
    /// BLAKE3 of the shard's bytes.
    pub blake3: [u8; 32],
    /// The epoch it was placed under.
    pub epoch: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListReply {
    /// The entries in (chunk, position) order.
    pub entries: Vec<ListEntry>,
    /// More entries follow the last one: ask again with it as `after`.
    pub more: bool,
}

/// Asks for a PG's digest on a disk (the light scrub compares the six members' digests).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestPg {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk.
    pub disk: u32,
    /// The placement group.
    pub pg: u32,
}

/// The live shards of a PG on one disk and a digest of their chunk ids: the sum of
/// BLAKE3(chunk id) as 256-bit little-endian numbers, mod 2^256. A sum does not depend on the
/// order shards were written in, and every member of a PG holds one shard of each of its chunks,
/// so the members agree exactly when they hold the same chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PgDigest {
    /// Live shards of the PG on the disk.
    pub shards: u64,
    /// The sum of BLAKE3(chunk id) over them.
    pub digest: [u8; 32],
}

impl PgDigest {
    /// Counts one more live shard of `chunk`.
    pub fn add(&mut self, chunk: &[u8; 16]) {
        let h = blake3::hash(chunk);
        let mut carry = 0u16;
        for (d, b) in self.digest.iter_mut().zip(h.as_bytes()) {
            let sum = u16::from(*d) + u16::from(*b) + carry;
            *d = (sum & 0xff) as u8;
            carry = sum >> 8;
        }
        // the carry out of the top byte is dropped: the sum is mod 2^256
        self.shards = self.shards.saturating_add(1);
    }

    /// Takes one live shard of `chunk` away again (it was deleted or moved).
    pub fn remove(&mut self, chunk: &[u8; 16]) {
        let h = blake3::hash(chunk);
        let mut borrow = 0i16;
        for (d, b) in self.digest.iter_mut().zip(h.as_bytes()) {
            let diff = i16::from(*d) - i16::from(*b) - borrow;
            borrow = i16::from(diff < 0);
            *d = (diff + 256 * borrow) as u8;
        }
        // a borrow out of the top byte wraps, as the sum does
        self.shards = self.shards.saturating_sub(1);
    }
}

/// Asks for the digests of many placement groups on one disk at once: the repair's survey
/// compares the members of every group it acts for, and one request per group would be 16,384.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestMany {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk.
    pub disk: u32,
    /// The placement groups, at most [`MAX_DIGESTS`].
    pub pgs: Vec<u32>,
}

/// One digest per placement group asked, in the order asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestsReply {
    pub digests: Vec<PgDigest>,
}

/// Asks what one disk holds under some keys. The repair asks before it rebuilds (a deleted shard
/// must not come back, a shard written a moment ago is still on its way), and a substitute asks
/// the home before it deletes its own copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peek {
    /// The calling server's node id.
    pub from: u64,
    /// The map's id of the disk.
    pub disk: u32,
    /// The shards, at most [`MAX_PEEK`].
    pub keys: Vec<ShardKey>,
}

/// What a disk holds under one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Held {
    /// Nothing, live or deleted.
    Absent,
    /// A live shard.
    Live {
        len: u32,
        blake3: [u8; 32],
        /// The epoch it was placed under.
        epoch: u64,
        /// When it was written, unix seconds.
        written_at: i64,
    },
    /// A shard with this hash was deleted (its tombstone is on the disk).
    Dead { blake3: [u8; 32] },
}

/// One answer per key asked, in the order asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeekReply {
    pub held: Vec<Held>,
}

/// A body of a 4-byte big-endian head length, the postcard head, then the payload.
pub fn frame<T: Serialize>(head: &T, payload: &[u8]) -> Vec<u8> {
    let head = crate::rpc::encode(head);
    let mut out = Vec::with_capacity(4 + head.len() + payload.len());
    // heads are a few hundred bytes, far below u32::MAX
    out.extend_from_slice(&(head.len() as u32).to_be_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(payload);
    out
}

/// Splits a framed body: its head bytes and where its payload starts. A body too short for its
/// head, or a head longer than [`MAX_HEAD`], is refused.
pub fn unframe(body: &[u8]) -> Result<(&[u8], usize), String> {
    let len = body
        .get(..4)
        .and_then(|b| <[u8; 4]>::try_from(b).ok())
        .map(u32::from_be_bytes)
        .ok_or("the body is shorter than its head's length")?;
    let len = usize::try_from(len).map_err(|_| "the head is too long")?;
    if len > MAX_HEAD {
        return Err(format!("a head of {len} bytes, more than {MAX_HEAD}"));
    }
    let end = 4 + len;
    let head = body
        .get(4..end)
        .ok_or_else(|| format!("a head of {len} bytes in a body of {}", body.len()))?;
    Ok((head, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put() -> PutShard {
        PutShard {
            from: 2,
            disk: 7,
            key: ShardKey {
                pg: 99,
                chunk: [5; 16],
                pos: 1,
            },
            bucket: 3,
            epoch: 12,
            k: 4,
            m: 2,
            blake3: [1; 32],
            chunk_len: 4096,
            chunk_blake3: [2; 32],
        }
    }

    #[test]
    fn a_framed_body_splits_back_into_its_head_and_payload() {
        let head = put();
        let body = frame(&head, b"shard bytes");
        let (h, at) = unframe(&body).unwrap();
        assert_eq!(crate::rpc::decode::<PutShard>(h).unwrap(), head);
        assert_eq!(&body[at..], b"shard bytes");
        let empty = frame(&GetReply::Missing, &[]);
        let (h, at) = unframe(&empty).unwrap();
        assert_eq!(
            crate::rpc::decode::<GetReply>(h).unwrap(),
            GetReply::Missing
        );
        assert_eq!(at, empty.len(), "no payload");
    }

    #[test]
    fn a_body_too_short_for_its_head_or_with_a_huge_head_is_refused() {
        assert!(unframe(&[]).is_err());
        assert!(unframe(&[0, 0, 0]).is_err(), "no full length");
        assert!(unframe(&[0, 0, 0, 9, 1, 2]).is_err(), "head past the end");
        let mut huge = ((MAX_HEAD + 1) as u32).to_be_bytes().to_vec();
        huge.resize(4 + MAX_HEAD + 1, 0);
        assert!(unframe(&huge).is_err(), "a head past the cap");
        assert!(unframe(&[0xff, 0xff, 0xff, 0xff]).is_err());
    }

    #[test]
    fn the_pg_digest_does_not_depend_on_the_order_and_a_removal_undoes_an_add() {
        let (a, b, c) = ([1u8; 16], [2u8; 16], [3u8; 16]);
        let mut x = PgDigest::default();
        for id in [&a, &b, &c] {
            x.add(id);
        }
        let mut y = PgDigest::default();
        for id in [&c, &a, &b] {
            y.add(id);
        }
        assert_eq!(x, y);
        assert_eq!(x.shards, 3);
        assert_ne!(x.digest, [0; 32]);
        x.remove(&b);
        let mut ac = PgDigest::default();
        ac.add(&a);
        ac.add(&c);
        assert_eq!(x, ac, "removing b is as if it was never added");
        x.remove(&a);
        x.remove(&c);
        assert_eq!(x, PgDigest::default());
        let mut one = PgDigest::default();
        one.add(&a);
        let mut other = PgDigest::default();
        other.add(&b);
        assert_ne!(one.digest, other.digest, "another chunk, another digest");
    }

    /// A 256-bit sum carries across all 32 bytes and wraps at 2^256; removal borrows the same way.
    #[test]
    fn the_pg_digest_sum_carries_and_wraps() {
        let id = [9u8; 16];
        let h = *blake3::hash(&id).as_bytes();
        let mut d = PgDigest::default();
        for _ in 0..1000 {
            d.add(&id);
        }
        for _ in 0..1000 {
            d.remove(&id);
        }
        assert_eq!(d, PgDigest::default());
        let mut once = PgDigest::default();
        once.add(&id);
        assert_eq!(once.digest, h, "one chunk: its hash");
    }

    /// TESTREVIEW27 (shard.rs:486): adding then removing the same id returns to zero with or
    /// without carries. The sum is pinned against one computed apart, as two little-endian u128
    /// halves: two different ids, a sum that wraps past 2^256, and a removal that borrows.
    #[test]
    fn the_pg_digest_is_the_little_endian_sum_of_the_hashes_mod_2_256() {
        fn halves(x: &[u8; 32]) -> (u128, u128) {
            let lo = u128::from_le_bytes(x[..16].try_into().unwrap());
            let hi = u128::from_le_bytes(x[16..].try_into().unwrap());
            (lo, hi)
        }
        fn join(lo: u128, hi: u128) -> [u8; 32] {
            let mut out = [0u8; 32];
            out[..16].copy_from_slice(&lo.to_le_bytes());
            out[16..].copy_from_slice(&hi.to_le_bytes());
            out
        }
        fn add(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
            let ((al, ah), (bl, bh)) = (halves(a), halves(b));
            let (lo, carry) = al.overflowing_add(bl);
            join(lo, ah.wrapping_add(bh).wrapping_add(u128::from(carry)))
        }
        fn sub(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
            let ((al, ah), (bl, bh)) = (halves(a), halves(b));
            let (lo, borrow) = al.overflowing_sub(bl);
            join(lo, ah.wrapping_sub(bh).wrapping_sub(u128::from(borrow)))
        }
        let (a, b) = ([1u8; 16], [2u8; 16]);
        let (ha, hb) = (*blake3::hash(&a).as_bytes(), *blake3::hash(&b).as_bytes());
        let mut d = PgDigest::default();
        d.add(&a);
        d.add(&b);
        assert_eq!(d.digest, add(&ha, &hb), "two ids");
        assert_eq!(d.shards, 2);
        d.remove(&a);
        assert_eq!(d.digest, hb, "one taken away");
        // a sum that wraps: from 2^256 - 1
        let mut full = PgDigest {
            shards: 0,
            digest: [0xff; 32],
        };
        full.add(&a);
        assert_eq!(full.digest, add(&[0xff; 32], &ha));
        let mut one = [0u8; 32];
        one[0] = 1;
        assert_eq!(full.digest, sub(&ha, &one), "2^256 - 1 + h is h - 1");
        // a removal from nothing borrows round to 2^256 - h
        let mut empty = PgDigest::default();
        empty.remove(&b);
        assert_eq!(empty.digest, sub(&[0u8; 32], &hb));
        empty.add(&b);
        assert_eq!(empty.digest, [0u8; 32]);
    }

    #[test]
    fn a_put_reply_names_the_status_of_a_direct_upload() {
        let receipt = Receipt::decode(&[0u8; crate::receipt::RECEIPT_LEN]).unwrap();
        assert_eq!(PutReply::Stored(receipt).status(), 200);
        let stale = PutReply::StaleMap {
            epoch: 1,
            hash: MapHash::NONE,
        };
        assert_eq!(stale.status(), 409);
        assert_eq!(PutReply::NotCandidate.status(), 421);
        assert_eq!(PutReply::Full.status(), 507);
        assert_eq!(PutReply::Busy("queue".into()).status(), 503);
        let other = PutReply::Conflict { blake3: [0; 32] };
        assert_eq!(other.status(), 412);
    }

    #[test]
    fn a_shard_is_the_chunk_split_evenly_and_rounded_up_to_64_bytes() {
        assert_eq!(shard_len(4 << 20, 4), 1 << 20);
        assert_eq!(shard_len(4 << 20, 1), 4 << 20);
        assert_eq!(shard_len(100, 4), 64, "25 bytes, rounded up");
        assert_eq!(shard_len(0, 4), 64, "an empty chunk still has shards");
        assert_eq!(shard_len(1000, 0), 1024, "k of 0 counts as 1");
    }

    #[test]
    fn a_small_range_inside_one_data_shard_is_read_from_that_shard_alone() {
        let mib = 1u32 << 20;
        let one = data_ranges(4 * mib, 4, mib + mib / 2, 10_000);
        let expect = ShardRange {
            pos: 1,
            offset: mib / 2,
            len: 10_000,
        };
        assert_eq!(one, vec![expect]);
        let across = data_ranges(4 * mib, 4, mib - 100, 300);
        let first = ShardRange {
            pos: 0,
            offset: mib - 100,
            len: 100,
        };
        let second = ShardRange {
            pos: 1,
            offset: 0,
            len: 200,
        };
        assert_eq!(across, vec![first, second], "a range across two shards");
        let whole = data_ranges(4 * mib, 4, 0, 4 * mib);
        assert_eq!(whole.len(), 4);
        assert!(whole.iter().all(|r| r.offset == 0 && r.len == mib));
    }

    #[test]
    fn a_range_past_the_chunk_s_end_is_cut_there() {
        // 1000 bytes in 4 shards of 256: bytes 900.. are in shard 3 from 132 on
        let cut = data_ranges(1000, 4, 900, 500);
        let expect = ShardRange {
            pos: 3,
            offset: 132,
            len: 100,
        };
        assert_eq!(cut, vec![expect]);
        assert!(data_ranges(1000, 4, 1000, 10).is_empty());
        assert!(data_ranges(1000, 4, 5000, 10).is_empty());
        assert!(data_ranges(1000, 4, 10, 0).is_empty());
        let near_max = data_ranges(1000, 4, u32::MAX - 1, u32::MAX);
        assert!(near_max.is_empty(), "no overflow");
    }

    #[test]
    fn the_survey_requests_and_answers_round_trip_through_postcard() {
        let many = DigestMany {
            from: 1,
            disk: 2,
            pgs: vec![3, 4, 16_383],
        };
        let back: DigestMany = crate::rpc::decode(&crate::rpc::encode(&many)).unwrap();
        assert_eq!(back, many);
        let mut d = PgDigest::default();
        d.add(&[1; 16]);
        let reply = DigestsReply {
            digests: vec![d, PgDigest::default()],
        };
        let back: DigestsReply = crate::rpc::decode(&crate::rpc::encode(&reply)).unwrap();
        assert_eq!(back, reply);
        let key = ShardKey {
            pg: 5,
            chunk: [6; 16],
            pos: 4,
        };
        let peek = Peek {
            from: 1,
            disk: 2,
            keys: vec![key],
        };
        let back: Peek = crate::rpc::decode(&crate::rpc::encode(&peek)).unwrap();
        assert_eq!(back, peek);
        let held = PeekReply {
            held: vec![
                Held::Absent,
                Held::Live {
                    len: 7,
                    blake3: [8; 32],
                    epoch: 9,
                    written_at: 10,
                },
                Held::Dead { blake3: [11; 32] },
            ],
        };
        let back: PeekReply = crate::rpc::decode(&crate::rpc::encode(&held)).unwrap();
        assert_eq!(back, held);
    }

    #[test]
    fn the_requests_and_answers_round_trip_through_postcard() {
        let p = put();
        let back: PutShard = crate::rpc::decode(&crate::rpc::encode(&p)).unwrap();
        assert_eq!(back, p);
        let list = ListPg {
            from: 1,
            disk: 2,
            pg: 3,
            after: Some(([4; 16], 5)),
            limit: 10,
        };
        let back: ListPg = crate::rpc::decode(&crate::rpc::encode(&list)).unwrap();
        assert_eq!(back, list);
        let reply = ListReply {
            entries: vec![ListEntry {
                chunk: [1; 16],
                pos: 2,
                bucket: 3,
                len: 4,
                blake3: [5; 32],
                epoch: 6,
            }],
            more: true,
        };
        let back: ListReply = crate::rpc::decode(&crate::rpc::encode(&reply)).unwrap();
        assert_eq!(back, reply);
    }
}
