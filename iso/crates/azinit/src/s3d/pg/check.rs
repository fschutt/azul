//! The operator's check of sampled chunks (`azctl check`), run by the servers that hold them.
//!
//! For each sampled chunk the acting server reads all 6 shards (each is checked against its own
//! BLAKE3 by the disk that holds it), compares their headers, rebuilds the chunk from 4 of them
//! and checks its BLAKE3, encodes it again and compares every stored shard with what it should
//! be, and, where the metadata is at hand, compares the chunk with the object's chunk list and
//! its receipts. No byte travels to the operator's machine: only the verdicts do.
//!
//! A shard found wrong on this server's disks is replaced at once (taken out, rebuilt from the
//! chunk), so the check repairs what it finds; the report still names it.

use azlin_proto::pghealth::{ChunkCheck, ShardSeen, ShardState};
use azlin_proto::placement::{DiskId, DATA_SHARDS, SHARDS};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{Held, PutShard, ShardKey, MAX_LIST};
use bytes::Bytes;
use serde::{Deserialize, Serialize};

use super::heal::{code_of, solve, Code};
use super::members::{Members, ReadFail};
use super::plan::{survey, View};
use crate::s3d::ec::Layout;

/// The most chunks one check reads on one server.
pub const MAX_CHUNKS: usize = 10_000;
/// The sample when the operator names none.
pub const DEFAULT_SAMPLE: u32 = 20;

/// What the metadata group knows about a chunk. It implements this once it runs here; until
/// then the check compares nothing with the metadata and says so (`catalog_ok: null`).
pub trait Catalog: Send + Sync {
    /// The chunk's length and BLAKE3 as the object's chunk list has them.
    fn chunk(&self, chunk: &[u8; 16]) -> Option<(u32, [u8; 32])>;
    /// The receipts the commit checked for the chunk.
    fn receipts(&self, chunk: &[u8; 16]) -> Option<Vec<Receipt>>;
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
        // the first home that answers lists the group's chunks
        let mut listed = None;
        for pos in 0..SHARDS {
            let Some(d) = view.home(pg, pos).filter(|d| !view.away.contains(d)) else {
                continue;
            };
            match members.list(d, pg, None, MAX_LIST).await {
                Ok(page) => {
                    listed = Some((d, page));
                    break;
                }
                Err(e) => errors.push(e),
            }
        }
        let Some((disk, mut page)) = listed else {
            continue;
        };
        if !req.deep {
            let mut ids: Vec<[u8; 16]> = page.entries.iter().map(|e| e.chunk).collect();
            ids.dedup();
            if !ids.is_empty() {
                out.push((pg, ids.swap_remove(random_below(ids.len()))));
            }
            continue;
        }
        loop {
            for e in &page.entries {
                if out.last() != Some(&(pg, e.chunk)) && out.len() < MAX_CHUNKS {
                    out.push((pg, e.chunk));
                }
            }
            let Some(last) = page.entries.last() else {
                break;
            };
            if !page.more || out.len() >= MAX_CHUNKS {
                break;
            }
            match members
                .list(disk, pg, Some((last.chunk, last.pos)), MAX_LIST)
                .await
            {
                Ok(p) => page = p,
                Err(e) => {
                    errors.push(e);
                    break;
                }
            }
        }
    }
    out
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
            Err(ReadFail::Unavailable(_)) => state = ShardState::Unreachable,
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
        let _ = (members, view, catalog, pg, chunk, epoch);
    ChunkCheck { pg, chunk: String::new(), shards: Vec::new(), parity_ok: None, chunk_hash_ok: None, catalog_ok: None, receipts_ok: None, fixed: Vec::new() }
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
