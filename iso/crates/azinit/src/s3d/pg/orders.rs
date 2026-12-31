//! What the operator orders about the pieces on the disks ([`PiecesOrder`]), carried out on this server.

use std::cmp::Reverse;
use std::sync::Arc;

use azlin_proto::admin_doc::{
    KeyRequest, PgDiskEntry, PgDiskList, PgDiskRequest, PgIndexDoc, PgObjectChunk, PgObjectDoc,
};
use azlin_proto::hwcheck::Level;
use azlin_proto::pghealth::{ChunkCheck, NodeCheck};
use azlin_proto::placement::{ClusterMap, DiskId, ServerId, PG_COUNT};
use azlin_proto::shard::MAX_DIGESTS;
use azlin_proto::units::UnixSecs;

use super::check::CheckRequest;
use super::compact::off_runtime;
use super::members::Members;
use super::{my_server, Focus, DEFAULT_PAUSE_SECS};
use crate::contract::orders::pieces::{
    Chunks, First, Groups, Pause, PiecesDone, PiecesOrder, Reads,
};
use crate::contract::orders::StoreNo;
use crate::s3d::cluster::shards::ShardService;
use crate::s3d::placed::MetaCatalog;
use crate::s3d::Node;
use crate::util::now;

/// The shortest and the longest pause of the repair, in seconds.
const PAUSES: (i64, i64) = (60, 7 * 86_400);

/// The room that the chunks of a check have in an answer. The whole answer may be 1 MiB long.
const CHECKED_MOST: usize = 768 * 1024;

fn wrong(why: impl Into<String>) -> StoreNo {
    StoreNo::Wrong { why: why.into() }
}

fn not_now(why: impl Into<String>) -> StoreNo {
    StoreNo::NotNow { why: why.into() }
}

fn failed(why: impl Into<String>) -> StoreNo {
    StoreNo::Failed { why: why.into() }
}

/// What an order about pieces needs: the disks of this server, and the map that says where everything belongs.
struct Site {
    disks: Arc<ShardService>,
    map: Arc<ClusterMap>,
    me: ServerId,
}

impl Site {
    fn of(node: &Arc<Node>) -> Result<Site, StoreNo> {
        let map = node.control.map().and_then(|map| map.current());
        let map = map.ok_or_else(|| not_now("this server has no map yet"))?;
        Ok(Site {
            disks: disks(node)?,
            map: node.pg.map_arc(&map.map),
            me: my_server(node)
                .ok_or_else(|| failed("the number of this server is none that a map can have"))?,
        })
    }

    fn members(&self, node: &Node) -> Members {
        let cluster = Some(node.cluster.clone());
        Members::new(self.disks.store.clone(), cluster, &self.map, self.me)
    }
}

fn disks(node: &Node) -> Result<Arc<ShardService>, StoreNo> {
    let disks = node.shards.get().cloned();
    disks.ok_or_else(|| not_now("this server has no disks for pieces yet"))
}

/// The disks of this server, when `disk` is one of them.
fn with_disk(node: &Node, disk: DiskId) -> Result<Arc<ShardService>, StoreNo> {
    let disks = disks(node)?;
    if disks.store.has_disk(disk) {
        return Ok(disks);
    }
    let why = format!("disk {disk} is not open on this server");
    Err(StoreNo::NotThere { why })
}

/// Does what the operator ordered.
///
/// # Errors
/// It was not done. The reason says whether it can work later.
pub async fn carry_out(node: &Arc<Node>, order: PiecesOrder) -> Result<PiecesDone, StoreNo> {
    let engine = &node.pg;
    Ok(match order {
        PiecesOrder::Health => PiecesDone::Health(Box::new(engine.health())),
        PiecesOrder::Check { groups, chunks } => {
            let asked = asked(groups, chunks);
            PiecesDone::Checked(Box::new(check(node, &asked).await?))
        }
        PiecesOrder::Where { chunk } => {
            let chunk = chunk_id(chunk.trim()).ok_or_else(|| wrong("a chunk is 32 hex digits"))?;
            let site = Site::of(node)?;
            let members = site.members(node);
            PiecesDone::At(engine.locate(&members, site.map, now(), chunk).await)
        }
        PiecesOrder::OnDisk(page) => {
            let site = Site::of(node)?;
            PiecesDone::OnDisk(on_disk(&site.members(node), &site.map, &page).await?)
        }
        PiecesOrder::OfObject(object) => PiecesDone::OfObject(of_object(node, object).await?),
        PiecesOrder::Repair(first) => {
            engine.repair_now(match first {
                First::TheWorst => None,
                First::Disk(disk) => Some(Focus::Disk(disk)),
                First::Group(group) => Some(Focus::Pg(group)),
            });
            PiecesDone::Repairs
        }
        PiecesOrder::Pause { how_long } => {
            let secs = match how_long {
                Pause::AsUsual => DEFAULT_PAUSE_SECS,
                Pause::For(secs) => secs,
            };
            let until = now().saturating_add(secs.to_i64().clamp(PAUSES.0, PAUSES.1));
            engine.pause(until);
            let until = UnixSecs::new(until);
            PiecesDone::Pauses { until }
        }
        PiecesOrder::Resume => {
            engine.resume();
            PiecesDone::CopiesAgain
        }
        PiecesOrder::Scrub { disk, reads } => {
            with_disk(node, disk)?;
            let deep = match reads {
                Reads::Heads => false,
                Reads::Everything => true,
            };
            engine.scrub.request(disk, deep);
            PiecesDone::Scrubs
        }
        PiecesOrder::MayCompact { disk } => {
            let (engine, site) = (Arc::clone(engine), Site::of(node)?);
            let store = Arc::clone(&site.disks.store);
            let may = move || engine.may_compact(&store, &site.map, site.me, disk, now());
            off_runtime(may).await.map_err(not_now)?;
            PiecesDone::MayCompact
        }
        PiecesOrder::Compact { disk } => {
            let (engine, site) = (Arc::clone(engine), Site::of(node)?);
            let store = Arc::clone(&site.disks.store);
            let begin = move || engine.start_compaction(store, &site.map, site.me, disk, now());
            PiecesDone::Compacts(off_runtime(begin).await.map_err(not_now)?)
        }
        PiecesOrder::StopCompacting { disk } => {
            engine.abort_compaction(disk, "the operator asked");
            PiecesDone::StopsCompacting(engine.compaction(disk))
        }
        PiecesOrder::Index { disk } => {
            let disks = with_disk(node, disk)?;
            let (rows, blake3) = disks.store.index_digest(disk).await.map_err(|why| {
                // the disk failed, and its list is not read
                not_now(format!("disk {disk}: {why}"))
            })?;
            PiecesDone::Index(PgIndexDoc { disk, rows, blake3 })
        }
    })
}

fn chunk_id(hex: &str) -> Option<[u8; 16]> {
    <[u8; 16]>::try_from(azlin_proto::hex_decode(hex)?).ok()
}

// ---- the check ------------------------------------------------------------------------------------------------------------------

fn asked(groups: Groups, chunks: Chunks) -> CheckRequest {
    let (sample, pg) = match groups {
        Groups::ByChance(most) => (Some(most), None),
        Groups::This(group) => (None, Some(group)),
    };
    let deep = match chunks {
        Chunks::OneOfEach => false,
        Chunks::All => true,
    };
    CheckRequest { sample, pg, deep }
}

async fn check(node: &Arc<Node>, asked: &CheckRequest) -> Result<NodeCheck, StoreNo> {
    let site = Site::of(node)?;
    let members = site.members(node);
    let epoch = Some(site.map.epoch);
    let catalog = MetaCatalog::new(node);
    let checked = node
        .pg
        .check(&members, site.map, now(), asked, Some(&catalog));
    let (chunks, mut errors) = checked.await;
    let (chunks, also_fine) = that_fit(chunks, CHECKED_MOST, &mut errors);
    Ok(NodeCheck {
        node: node.node_id,
        name: node.name.clone(),
        epoch,
        chunks,
        also_fine,
        health: node.pg.health(),
        errors,
    })
}

/// The chunks that fit into `most` bytes of an answer, those with a fault first, and how many more were checked and are fine. When not even all
/// that have a fault fit, `errors` says how many are left out.
fn that_fit(
    mut chunks: Vec<ChunkCheck>,
    most: usize,
    errors: &mut Vec<String>,
) -> (Vec<ChunkCheck>, u64) {
    chunks.sort_by_key(|chunk| Reverse(chunk.level()));
    let mut room = most;
    let fits = chunks.iter().take_while(|chunk| {
        let long = serde_json::to_vec(chunk).map_or(usize::MAX, |text| text.len() + 1);
        room.checked_sub(long).map(|left| room = left).is_some()
    });
    let fits = fits.count();
    let left_out = chunks.split_off(fits);
    let (fine, faulty): (Vec<_>, Vec<_>) = left_out
        .iter()
        .partition(|chunk| chunk.level() == Level::Green);
    if !faulty.is_empty() {
        errors.push(format!(
            "{} more chunks have a fault. Only the first {fits} are listed",
            faulty.len()
        ));
    }
    (chunks, fine.len() as u64)
}

// ---- what is where --------------------------------------------------------------------------------------------------------------

/// The live pieces on a disk, a page at a time over the groups that are not empty, and how many there are in all.
async fn on_disk(
    members: &Members,
    map: &ClusterMap,
    page: &PgDiskRequest,
) -> Result<PgDiskList, StoreNo> {
    let limit = page.limit.unwrap_or(200).clamp(1, 2000) as usize;
    // where the first group goes on: after the piece with which the last page ended
    let resume = match (&page.after_chunk, page.after_pos, page.after_pg) {
        (None, None, _) => None,
        (Some(chunk), Some(pos), Some(group)) => {
            let chunk = chunk_id(chunk).ok_or_else(|| wrong("after_chunk is 32 hex digits"))?;
            Some((group, chunk, pos))
        }
        _ => return Err(wrong("after_chunk, after_pos and after_pg go together")),
    };
    // the store answers at most MAX_DIGESTS groups at once
    let all: Vec<u32> = (0..PG_COUNT).collect();
    let mut digests = Vec::with_capacity(all.len());
    for part in all.chunks(MAX_DIGESTS) {
        let read = members.digests(page.disk, part.to_vec()).await;
        digests.extend(read.map_err(not_now)?);
    }
    let mut list = PgDiskList {
        disk: page.disk,
        epoch: map.epoch,
        total_shards: digests.iter().map(|group| group.shards).sum(),
        groups: digests.iter().filter(|group| group.shards > 0).count() as u64,
        ..PgDiskList::default()
    };
    let begin = page.after_pg.map_or(0, |group| group as usize);
    for (at, digest) in digests.iter().enumerate().skip(begin) {
        if digest.shards == 0 {
            continue;
        }
        let group = u32::try_from(at).unwrap_or(u32::MAX);
        let room = limit.saturating_sub(list.entries.len());
        if room == 0 {
            list.more = true;
            list.next_pg = Some(group);
            break;
        }
        // only the group in which the last page ended begins after a piece
        let after = resume
            .filter(|(of, _, _)| *of == group)
            .map(|(_, chunk, pos)| (chunk, pos));
        let room = u32::try_from(room).unwrap_or(u32::MAX);
        let read = match members.list(page.disk, group, after, room).await {
            Ok(read) => read,
            Err(why) => {
                list.errors.push(format!("group {group}: {why}"));
                continue;
            }
        };
        let last = read.entries.last();
        let last = last.map(|piece| (azlin_proto::hex(&piece.chunk), piece.pos));
        list.entries
            .extend(read.entries.iter().map(|piece| PgDiskEntry {
                pg: group,
                chunk: azlin_proto::hex(&piece.chunk),
                pos: piece.pos,
                len: piece.len,
                epoch: piece.epoch,
                bucket: piece.bucket,
            }));
        if read.more {
            // the page ends inside the group
            list.more = true;
            list.next_pg = Some(group);
            (list.next_chunk, list.next_pos) = last.unzip();
            break;
        }
    }
    list.shown = list.entries.len() as u64;
    Ok(list)
}

/// The newest version of an object, and its chunks.
async fn of_object(node: &Node, object: KeyRequest) -> Result<PgObjectDoc, StoreNo> {
    let KeyRequest { bucket, key } = object.clone();
    let read = node.sm.read(move |db| db.object(&bucket, &key, true)).await;
    let read = read.map_err(|why| failed(why.to_string()))?;
    let found = read.ok_or_else(|| StoreNo::NotThere {
        why: "there is no such object".into(),
    })?;
    let chunks = found.chunks.iter().map(|chunk| PgObjectChunk {
        chunk: azlin_proto::hex(&chunk.id),
        pg: azlin_proto::placement::pg_of(&chunk.id),
        len: chunk.len,
        epoch: chunk.epoch,
        placed: chunk.is_placed(),
    });
    Ok(PgObjectDoc {
        bucket: object.bucket,
        key: object.key,
        version: found.version,
        size: found.size,
        created_at: UnixSecs::new(found.created_at),
        deleted_at: found.deleted_at.map(UnixSecs::new),
        chunks: chunks.collect(),
    })
}

#[cfg(test)]
#[path = "orders_test.rs"]
mod tests;
