//! The operator's check of sampled chunks (`azctl check`), run by the servers that hold them.
//!
//! For each sampled chunk the acting server reads all 6 shards (each is checked against its own
//! BLAKE3 by the disk that holds it), compares their headers, rebuilds the chunk from 4 of them
//! and checks its BLAKE3, encodes it again and compares every stored shard with what it should
//! be, and, where the metadata is at hand, compares the chunk with the object's chunk list and
//! its receipts. No byte travels to the operator's machine: only the verdicts do.
//!
//! A shard found wrong on this server's disks (its bytes, its header against the other shards,
//! or the epoch its header names against the one the store recorded) is replaced at once (taken
//! out, rebuilt from the chunk), so the check repairs what it finds; the report still names it.

use azlin_proto::outcome;
use azlin_proto::pghealth::{ChunkCheck, ShardSeen, ShardState};
use azlin_proto::placement::{DiskId, DATA_SHARDS, SHARDS};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{Held, PutShard, ShardKey, MAX_LIST};
use bytes::Bytes;
use futures::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::heal::{code_of, solve, Code};
use super::members::{Members, ReadFail};
use super::plan::{survey, View};
use super::unsaved::Freshness;
use crate::s3d::cluster::Wrote;
use crate::s3d::ec::Layout;

/// The most chunks one check reads on one server.
pub const MAX_CHUNKS: usize = 10_000;
/// The sample when the operator names none.
pub const DEFAULT_SAMPLE: u32 = 20;

/// What a server knows of a chunk ([`Catalog::known`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Known {
    /// What the metadata says, or that it cannot be read because something is wrong with it.
    Is(outcome::Read<(u32, [u8; 32])>),
    /// The copy has no commit of it, and the copy is behind the others or nobody knows how far it is: the server has just
    /// started, or no leader speaks to it. A later look tells.
    NotYet,
}

/// What the metadata group knows about a chunk. It implements this once it runs here; until
/// then the check compares nothing with the metadata and says so (`catalog_ok: null`).
///
/// Each answer is a [`outcome::Read`]: absent is a chunk no commit references, failed is metadata
/// that did not read. The two never mix (K5-3: an unread chunk counted as an orphan was neither
/// repaired nor paged).
pub trait Catalog: Send + Sync {
    /// The chunk's length and BLAKE3 as the object's chunk list has them.
    fn chunk(&self, chunk: &[u8; 16]) -> BoxFuture<'_, outcome::Read<(u32, [u8; 32])>>;
    /// [`Catalog::chunk`], and apart from it whether this server's copy of the metadata may simply not have the commit yet.
    /// A catalog that has no copy of its own never says that.
    fn known<'a>(&'a self, chunk: &'a [u8; 16]) -> BoxFuture<'a, Known> {
        Box::pin(async move { Known::Is(self.chunk(chunk).await) })
    }
    /// The receipts the commit checked for the chunk.
    fn receipts(&self, chunk: &[u8; 16]) -> BoxFuture<'_, outcome::Read<Vec<Receipt>>>;
    /// Whether the two have every commit from before this question. A catalog that cannot say it may be behind.
    fn freshness(&self) -> BoxFuture<'_, Freshness> {
        Box::pin(std::future::ready(Freshness::MayBeBehind))
    }
}

/// `POST /admin/pg/check`'s body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRequest {
    /// Groups to sample (one chunk each), among the non-empty ones this server acts for.
    #[serde(default)]
    pub sample: Option<u32>,
    /// Only this group.
    #[serde(default)]
    pub pg: Option<u32>,
    /// Every chunk of the sampled groups instead of one each.
    #[serde(default)]
    pub deep: bool,
}

fn random_below(n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let mut b = [0u8; 8];
    azlin_proto::random_bytes(&mut b);
    // the remainder is below n, so it fits a usize
    (u64::from_le_bytes(b) % n as u64) as usize
}

/// The chunks to check: the groups asked for or sampled, and in each one chunk (or all, deep).
async fn pick(
    members: &Members,
    view: &View,
    req: &CheckRequest,
    errors: &mut Vec<String>,
) -> Vec<(u32, [u8; 16])> {
    let groups: Vec<u32> = match req.pg {
        Some(pg) => {
            if view.acting(pg) != Some(view.me) {
                errors.push(format!(
                    "group {pg} is checked by server {:?}, not this one",
                    view.acting(pg)
                ));
                return Vec::new();
            }
            vec![pg]
        }
        None => {
            let (states, errs) = survey(members, view, &view.acting_pgs()).await;
            errors.extend(errs);
            let mut nonempty: Vec<u32> = states
                .iter()
                .filter(|g| g.shards > 0)
                .map(|g| g.pg)
                .collect();
            let want = req.sample.unwrap_or(DEFAULT_SAMPLE) as usize;
            let mut out = Vec::new();
            while out.len() < want && !nonempty.is_empty() {
                out.push(nonempty.swap_remove(random_below(nonempty.len())));
            }
            out
        }
    };
    let mut out = Vec::new();
    for pg in groups {
        // every home that answers lists the group's chunks: a chunk missing from one home (the
        // very fault the check is there to find) is still listed by the others
        let mut ids: Vec<[u8; 16]> = Vec::new();
        let mut answered = false;
        for pos in 0..SHARDS {
            let Some(d) = view.home(pg, pos).filter(|d| !view.away.contains(d)) else {
                continue;
            };
            match list_all(members, d, pg, req.deep, errors).await {
                Some(listed) => {
                    answered = true;
                    ids.extend(listed);
                }
                None => continue,
            }
        }
        if !answered {
            continue;
        }
        ids.sort_unstable();
        ids.dedup();
        if !req.deep {
            if !ids.is_empty() {
                out.push((pg, ids.swap_remove(random_below(ids.len()))));
            }
            continue;
        }
        for id in ids {
            if out.len() >= MAX_CHUNKS {
                break;
            }
            out.push((pg, id));
        }
    }
    out
}

/// The chunks disk `d` holds of group `pg`: its first page, or every page for a deep check (at
/// most [`MAX_CHUNKS`]); `None` when the disk does not answer (the error is noted).
async fn list_all(
    members: &Members,
    d: DiskId,
    pg: u32,
    deep: bool,
    errors: &mut Vec<String>,
) -> Option<Vec<[u8; 16]>> {
    let mut page = match members.list(d, pg, None, MAX_LIST).await {
        Ok(page) => page,
        Err(e) => {
            errors.push(e);
            return None;
        }
    };
    let mut ids = Vec::new();
    loop {
        ids.extend(page.entries.iter().map(|e| e.chunk));
        let Some(last) = page.entries.last() else {
            break;
        };
        if !deep || !page.more || ids.len() >= MAX_CHUNKS {
            break;
        }
        match members
            .list(d, pg, Some((last.chunk, last.pos)), MAX_LIST)
            .await
        {
            Ok(p) => page = p,
            Err(e) => {
                errors.push(e);
                break;
            }
        }
    }
    Some(ids)
}

/// Where one position's shard was read from, and what came back.
struct Read {
    pos: u8,
    disk: Option<DiskId>,
    state: ShardState,
    got: Option<(Code, Bytes)>,
}

/// Reads position `pos` of a chunk: from its home, else from a holder that has it (a
/// substitute, an old holder).
async fn read_pos(members: &Members, view: &View, key: ShardKey) -> Read {
    let pos = key.pos;
    let home = view.home(key.pg, usize::from(pos));
    let mut tried: Vec<DiskId> = Vec::new();
    let mut state = ShardState::Missing;
    let mut candidates: Vec<DiskId> = home.into_iter().collect();
    for d in view.holders(key.pg) {
        if Some(d) != home {
            candidates.push(d);
        }
    }
    for d in candidates {
        if view.away.contains(&d) || tried.contains(&d) {
            continue;
        }
        tried.push(d);
        if Some(d) != home {
            // ask before reading: most holders do not have it
            match members.peek(d, vec![key]).await {
                Ok(h) if matches!(h.first(), Some(Held::Live { .. })) => {}
                _ => continue,
            }
        }
        match members.get(d, &key).await {
            // the header on the disk names another epoch than the store recorded: not the write
            // the store indexed; the chunk is decoded from the others and this one replaced
            Ok((info, _)) if info.header_epoch.is_some_and(|e| e != info.epoch) => {
                return Read {
                    pos,
                    disk: Some(d),
                    state: ShardState::Stale,
                    got: None,
                }
            }
            Ok((info, bytes)) => match code_of(&info) {
                Some(code) => {
                    return Read {
                        pos,
                        disk: Some(d),
                        state: ShardState::Ok,
                        got: Some((code, bytes)),
                    }
                }
                None => state = ShardState::Mismatch,
            },
            Err(ReadFail::Missing) => {}
            Err(ReadFail::Corrupt) => {
                return Read {
                    pos,
                    disk: Some(d),
                    state: ShardState::Corrupt,
                    got: None,
                }
            }
            Err(ReadFail::Unavailable(_)) | Err(ReadFail::Unreadable(_)) => {
                state = ShardState::Unreachable
            }
        }
    }
    Read {
        pos,
        disk: None,
        state,
        got: None,
    }
}

/// Checks one chunk end to end and replaces what is wrong on this server's disks.
pub async fn check_chunk(
    members: &Members,
    view: &View,
    catalog: Option<&dyn Catalog>,
    pg: u32,
    chunk: [u8; 16],
    epoch: u64,
) -> ChunkCheck {
    let mut reads = Vec::with_capacity(SHARDS);
    for pos in 0..SHARDS as u8 {
        reads.push(read_pos(members, view, ShardKey { pg, chunk, pos }).await);
    }
    // the header the most shards agree on; the others do not belong to this chunk's codeword
    let mut codes: Vec<(Code, usize)> = Vec::new();
    for (c, _) in reads.iter().filter_map(|r| r.got.as_ref()) {
        match codes.iter_mut().find(|(x, _)| x == c) {
            Some((_, n)) => *n += 1,
            None => codes.push((*c, 1)),
        }
    }
    let code = codes.iter().max_by_key(|(_, n)| *n).map(|(c, _)| *c);
    for r in reads.iter_mut() {
        if let (Some(c), Some((x, _))) = (code, &r.got) {
            if *x != c {
                r.state = ShardState::Mismatch;
            }
        }
    }
    let have: Vec<(u8, Bytes)> = reads
        .iter()
        .filter(|r| r.state == ShardState::Ok)
        .filter_map(|r| r.got.as_ref().map(|(_, b)| (r.pos, b.clone())))
        .collect();
    let mut out = ChunkCheck {
        pg,
        chunk: azlin_proto::hex(&chunk),
        shards: reads
            .iter()
            .map(|r| ShardSeen {
                pos: r.pos,
                disk: r.disk,
                state: r.state,
            })
            .collect(),
        parity_ok: None,
        chunk_hash_ok: None,
        catalog_ok: None,
        receipts_ok: None,
        fixed: Vec::new(),
    };
    let Some(c) = code else {
        return out;
    };
    if let Some(cat) = catalog {
        // metadata that does not read confirms nothing: the check says so (red, with the reason
        // in the log), never "no metadata to compare with"
        let unread = |what: &str, e: &str| {
            log::warn!(target: "azlin::pg_check", "chunk {}: its {what} in the metadata does not read: {e}", azlin_proto::hex(&chunk));
            Some(false)
        };
        out.catalog_ok = match cat.chunk(&chunk).await {
            outcome::Read::Found((len, hash)) => Some(len == c.chunk_len && hash == c.chunk_blake3),
            outcome::Read::Absent => None,
            outcome::Read::Failed(e) => unread("chunk row", &e),
        };
        // every shard read matches its receipt; a shard not read (a dead disk's) is the
        // repair's, counted as missing by `present`, not a receipt that fails
        out.receipts_ok = match cat.receipts(&chunk).await {
            outcome::Read::Found(rs) => Some(rs.iter().all(|r| {
                have.iter()
                    .filter(|(p, _)| *p == r.pos)
                    .all(|(_, b)| blake3::hash(b).as_bytes() == &r.blake3)
            })),
            outcome::Read::Absent => None,
            outcome::Read::Failed(e) => unread("receipts", &e),
        };
    }
    if have.len() < DATA_SHARDS {
        return out;
    }
    let layout = Layout::new(u32::from(c.k), u32::from(c.m));
    let solved = match solve(layout, c.chunk_len as usize, &c.chunk_blake3, &have) {
        Ok(s) => s,
        Err(_) => {
            out.chunk_hash_ok = Some(false);
            return out;
        }
    };
    out.chunk_hash_ok = Some(true);
    let mismatched = reads.iter().any(|r| r.state == ShardState::Mismatch);
    out.parity_ok = Some(solved.wrong.is_empty() && !mismatched);
    // replace the wrong, corrupt and mismatched shards this server holds on their homes
    for r in &reads {
        let wrong = solved.wrong.contains(&r.pos)
            || matches!(
                r.state,
                ShardState::Corrupt | ShardState::Mismatch | ShardState::Stale
            );
        let Some(d) = r.disk else {
            continue;
        };
        if !wrong || !members.is_mine(d) || view.home(pg, usize::from(r.pos)) != Some(d) {
            continue;
        }
        let key = ShardKey {
            pg,
            chunk,
            pos: r.pos,
        };
        let Some(bytes) = solved.shards.get(usize::from(r.pos)) else {
            continue;
        };
        if r.state == ShardState::Corrupt {
            // A shard that read corrupt is `get()`'s to take out: it did - the row is gone, absent
            // now, and the shard is written again below - or the writer found the needle whole on the
            // device (a flaky cable) and kept it: live, nothing to replace. A forget with no place
            // here voided what the writer had just overruled (X-DELTA-NODE3-3). The others (a wrong
            // shard of the codeword, a mismatched or a stale one) are the group's decision.
            match members.peek(d, vec![key]).await {
                Ok(held) if matches!(held.first(), Some(Held::Absent)) => {}
                _ => continue,
            }
        } else if members.forget_local(d, &key, None).await.is_err() {
            continue;
        }
        let req = PutShard {
            from: u64::from(members.me),
            disk: d,
            key,
            bucket: c.bucket,
            epoch,
            k: c.k,
            m: c.m,
            blake3: *blake3::hash(bytes).as_bytes(),
            chunk_len: c.chunk_len,
            chunk_blake3: c.chunk_blake3,
        };
        let failed = match members.put(req, Bytes::copy_from_slice(bytes)).await {
            Wrote::Stored(_) => {
                out.fixed.push(r.pos);
                crate::event!(
                    log::Level::Warn,
                    "shard_wrong",
                    "the check replaced shard {} of chunk {} in group {pg} on disk {d}",
                    r.pos,
                    out.chunk
                );
                continue;
            }
            Wrote::NotStored(why) => why.to_string(),
            Wrote::NotKnown(how) => how.to_string(),
        };
        // it is not among the replaced ones, so the check still tells of it
        log::warn!(target: "azlin::shard_wrong", "shard {} of chunk {} in group {pg} was not replaced on disk {d}: {failed}", r.pos, out.chunk);
    }
    out
}

/// The check of this server's sample: the chunks picked, each checked.
pub async fn check(
    members: &Members,
    view: &View,
    catalog: Option<&dyn Catalog>,
    req: &CheckRequest,
) -> (Vec<ChunkCheck>, Vec<String>) {
    let mut errors = Vec::new();
    let picked = pick(members, view, req, &mut errors).await;
    let mut out = Vec::with_capacity(picked.len());
    for (pg, chunk) in picked {
        out.push(check_chunk(members, view, catalog, pg, chunk, view.epoch()).await);
    }
    (out, errors)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
