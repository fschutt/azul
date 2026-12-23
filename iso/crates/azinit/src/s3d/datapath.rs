//! The data path. A write cuts the body into chunks, encodes each into k+m pieces and places one
//! piece per node, with the parity rotating over the nodes. A chunk counts once `k + m - 1` pieces
//! are synced. A read fetches the data pieces first (the local one first), checks their BLAKE3, and
//! rebuilds from parity when a piece is missing or corrupt.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::{ChunkRef, Locator, CHUNK_SIZE};
use azlin_proto::units::ByteSize;
use bytes::{Bytes, BytesMut};
use futures::stream::{FuturesUnordered, StreamExt};

use super::cluster::{NotStored, Wrote};
use super::ec::{self, Layout};
use super::memory::cache::Reader;
use super::store::StoreError;
use super::{Node, NodeError};

/// At most two chunks in flight per transfer, which bounds the memory one request holds.
pub const CHUNKS_IN_FLIGHT: usize = 2;

pub fn new_chunk_id() -> [u8; 16] {
    let mut id = [0u8; 16];
    azlin_proto::random_bytes(&mut id);
    id
}

/// What became of the pieces of one chunk, by slot. Only a piece that is stored has a place, and only the
/// places count.
#[derive(Debug)]
struct Pieces {
    places: Vec<Option<Locator>>,
    /// The pieces of which no answer said whether they are stored. They may lie on a disk, and nobody
    /// knows where: they are no part of the chunk.
    not_known: usize,
}

impl Pieces {
    fn of(n: usize) -> Pieces {
        Pieces {
            places: vec![None; n],
            not_known: 0,
        }
    }

    /// Takes the end of the piece for `slot` of chunk `id`.
    fn take(&mut self, id: &[u8; 16], slot: usize, wrote: Wrote<Locator>) {
        let failed = match wrote {
            Wrote::Stored(place) => {
                // slot < n: the pieces were placed on (piece + rot) % n
                if let Some(at) = self.places.get_mut(slot) {
                    *at = Some(place);
                }
                return;
            }
            Wrote::NotStored(why) => why.to_string(),
            Wrote::NotKnown(how) => {
                self.not_known = self.not_known.saturating_add(1);
                how.to_string()
            }
        };
        log::warn!(target: "azlin::piece_write", "piece for slot {slot} of chunk {}: {failed}", azlin_proto::hex(id));
    }

    fn stored(&self) -> usize {
        self.places.iter().flatten().count()
    }
}

/// Writes one piece to the node in `slot` (local or remote).
async fn put_piece(
    node: &Node,
    slot: usize,
    chunk_id: [u8; 16],
    data: Bytes,
    cold: bool,
) -> Wrote<Locator> {
    if slot as u32 == node.my_slot() {
        return node.store.put_piece(chunk_id, data, cold).await.into();
    }
    match node.node_for_slot(slot as u32) {
        Some(target) => node.cluster.put_piece(target, chunk_id, data, cold).await,
        None => Wrote::NotStored(NotStored::NotSent(format!("no node in slot {slot}"))),
    }
}

/// Encodes and stores one chunk; returns its reference with the locators that made it in time. A chunk
/// needs `layout.required()` pieces, else the write fails with `unavailable`.
pub async fn write_chunk(
    node: &Node,
    chunk_index: usize,
    data: Bytes,
) -> Result<ChunkRef, NodeError> {
    let id = new_chunk_id();
    if super::remote::client(node).is_some() {
        return super::remote::put_chunk(node, id, data).await;
    }
    let layout = node.layout();
    let n = layout.n();
    let pieces = ec::encode(layout, &data).map_err(|e| NodeError::Internal(e.to_string()))?;
    let piece_len = pieces.first().map_or(0, |p| p.len() as u32);
    let rot = (chunk_index % n) as u8;
    let mut futs = FuturesUnordered::new();
    for (piece_idx, piece) in pieces.into_iter().enumerate() {
        let slot = (piece_idx + rot as usize) % n;
        futs.push(async move {
            (
                slot,
                put_piece(node, slot, id, Bytes::from(piece), false).await,
            )
        });
    }
    let mut pieces = Pieces::of(n);
    while let Some((slot, wrote)) = futs.next().await {
        pieces.take(&id, slot, wrote);
    }
    let stored = pieces.stored();
    if stored < layout.required() {
        // Whatever landed is garbage now: tell the owners.
        for (slot, l) in pieces.places.iter().enumerate() {
            if let Some(l) = l {
                node.garbage(slot as u32, l).await;
            }
        }
        return Err(NodeError::Unavailable(format!(
            "only {stored} of {n} pieces written, need {} (not known of {})",
            layout.required(),
            pieces.not_known
        )));
    }
    Ok(ChunkRef {
        id,
        len: data.len() as u32,
        piece_len,
        rot,
        pieces: pieces.places,
        blake3: [0; 32],
        epoch: 0,
    })
}

/// Fetches one piece by slot: local store or a peer.
async fn fetch_piece(node: &Node, chunk: &ChunkRef, slot: usize) -> Result<Bytes, NodeError> {
    let loc = chunk
        .pieces
        .get(slot)
        .and_then(|p| p.as_ref())
        .ok_or(NodeError::PieceMissing)?;
    if slot as u32 == node.my_slot() {
        return node.store.get_piece(loc).await.map_err(|e| match e {
            StoreError::Corrupt { .. } => NodeError::PieceCorrupt,
            other => NodeError::Store(other),
        });
    }
    let target = node
        .node_for_slot(slot as u32)
        .ok_or(NodeError::PieceMissing)?;
    // a piece that did not reach this node (not sent, broken off, no answer in time) is
    // unavailable, not missing: only the peer's own answer says what it holds
    let data = node
        .cluster
        .get_piece(target, loc)
        .await
        .map_err(piece_fetch_error)?;
    if blake3::hash(&data).as_bytes() != &loc.blake3 {
        return Err(NodeError::PieceCorrupt);
    }
    Ok(data)
}

/// A piece fetch's failure: the peer's answer is an error of its own, anything else (not sent,
/// broken off, no answer in time) leaves the piece unavailable, not known missing. The peer's
/// "corrupt" (`/rpc/piece/get`, 422: its copy failed its check) is a damaged piece as one on this
/// node's own disk is: the read rebuilds from the others and [`read_chunk`] queues the repair.
/// Read as an internal error, it left the piece damaged for ever whenever the GET was served by
/// a node other than the one holding it (TESTROUND29 corrupt-needle).
pub fn piece_fetch_error(e: super::cluster::ClusterError) -> NodeError {
    match e {
        super::cluster::ClusterError::Remote(status, ref what)
            if status == super::cluster::PIECE_CORRUPT.0.as_u16()
                && what == super::cluster::PIECE_CORRUPT.1 =>
        {
            NodeError::PieceCorrupt
        }
        super::cluster::ClusterError::Remote(..) => NodeError::Internal(e.to_string()),
        other => NodeError::Unavailable(other.to_string()),
    }
}

/// The slots of a read's failed fetches whose piece is known damaged or gone, on this node's disk
/// or a peer's: the read queues each for repair. A fetch that did not answer says nothing of its
/// piece.
pub fn slots_to_repair(failed: &[(usize, NodeError)]) -> Vec<u32> {
    failed
        .iter()
        .filter(|(_, e)| matches!(e, NodeError::PieceCorrupt | NodeError::PieceMissing))
        .filter_map(|(slot, _)| u32::try_from(*slot).ok())
        .collect()
}

/// What a rebuild that got too few pieces failed of, from the fetches that failed: one that did
/// not reach this node makes it unreached; failures that all answered make it a failure.
pub fn shortfall(fetch_errors: Vec<NodeError>) -> RebuildFailed {
    match fetch_errors
        .into_iter()
        .find(|e| matches!(e, NodeError::Unavailable(_)))
    {
        Some(e) => RebuildFailed::Unreached(e),
        None => RebuildFailed::Failed(NodeError::Unavailable(
            "not enough pieces to rebuild".into(),
        )),
    }
}

async fn fetch_slot(
    node: &Node,
    chunk: &ChunkRef,
    slot: usize,
) -> (usize, Result<Bytes, NodeError>) {
    (slot, fetch_piece(node, chunk, slot).await)
}

/// A chunk's pieces are addressed by the block's layout: one whose piece list has another length (an
/// older layout, a damaged row) cannot be read or rebuilt by slot. An integrity error, logged, never
/// an index out of bounds.
fn fits_layout(chunk: &ChunkRef, layout: Layout) -> Result<(), NodeError> {
    if chunk.pieces.len() == layout.n() && !chunk.pieces.is_empty() {
        return Ok(());
    }
    log::error!(target: "azlin::integrity", "chunk {} has {} pieces, the block's {}+{} layout {}", azlin_proto::hex(&chunk.id), chunk.pieces.len(), layout.k, layout.m, layout.n());
    Err(NodeError::Integrity)
}

/// The slots to read a chunk from: my own slot, then the other slots holding data pieces, then
/// parity.
pub fn read_order(chunk: &ChunkRef, layout: Layout, my: usize) -> Result<Vec<usize>, NodeError> {
    fits_layout(chunk, layout)?;
    let n = layout.n();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&slot| {
        let piece = chunk.piece_for_slot(slot);
        let data_first = if layout.is_data_piece(piece) { 0 } else { 1 };
        let local_first = if slot == my { 0 } else { 1 };
        (data_first, local_first, slot)
    });
    Ok(order)
}

/// What a read that got `have` of `n` pieces failed of, from the fetches that failed: a damaged piece
/// is an integrity error only when every failed fetch ANSWERED. One that did not reach this node
/// (a link that drops, a peer restarting) may come back, and the read is then unavailable - the 503
/// a client retries - not the 500 of a chunk that cannot be read (REVIEW28 X-AR6-cbb52257-2: any
/// damaged piece among the failures made it an integrity error, though the unreached one could have
/// completed the chunk).
pub fn read_failure(failed: &[(usize, NodeError)], have: usize, n: usize) -> NodeError {
    let unreached = failed
        .iter()
        .any(|(_, e)| matches!(e, NodeError::Unavailable(_)));
    let damaged = failed
        .iter()
        .any(|(_, e)| matches!(e, NodeError::PieceCorrupt));
    if damaged && !unreached {
        return NodeError::Integrity;
    }
    NodeError::Unavailable(format!("{have} of {n} pieces readable"))
}

/// Reads one chunk's bytes: data pieces first (local piece first), parity when one is missing.
/// A piece that is corrupt or missing is queued for repair.
pub async fn read_chunk(node: &Node, chunk: &ChunkRef) -> Result<Bytes, NodeError> {
    if chunk.is_placed() {
        return super::placed::read_part(node, chunk, 0, chunk.len as usize).await;
    }
    if super::remote::is_remote(chunk) {
        return super::remote::get_chunk(node, chunk).await;
    }
    let layout = node.layout();
    let n = layout.n();
    let my = node.my_slot() as usize;
    let order = read_order(chunk, layout, my)?;
    let mut have: Vec<(usize, Vec<u8>)> = Vec::with_capacity(layout.k);
    let mut failed: Vec<(usize, NodeError)> = Vec::new();
    let mut it = order.into_iter();
    // Fetch the first k candidates in parallel, then more one by one as needed.
    let mut inflight = FuturesUnordered::new();
    for _ in 0..layout.k {
        if let Some(slot) = it.next() {
            inflight.push(fetch_slot(node, chunk, slot));
        }
    }
    while have.len() < layout.k {
        let Some((slot, res)) = inflight.next().await else {
            break;
        };
        match res {
            Ok(b) => have.push((chunk.piece_for_slot(slot), b.to_vec())),
            Err(e) => {
                failed.push((slot, e));
                if let Some(slot) = it.next() {
                    inflight.push(fetch_slot(node, chunk, slot));
                }
            }
        }
    }
    for slot in slots_to_repair(&failed) {
        node.queue_repair(chunk, slot).await;
    }
    if have.len() < layout.k {
        return Err(read_failure(&failed, have.len(), n));
    }
    let data = ec::decode(layout, chunk.len as usize, &have)
        .map_err(|e| NodeError::Internal(e.to_string()))?;
    Ok(Bytes::from(data))
}

/// Why a rebuild failed, as the repair loop weighs it.
#[derive(Debug)]
pub enum RebuildFailed {
    /// Too few pieces answered: a piece that did not reach this node (a link that drops, a peer
    /// restarting) says nothing about the chunk, and a later pass tries again.
    Unreached(NodeError),
    /// Every piece answered and too few are good, or the chunk cannot be rebuilt by slot: what
    /// counts toward a chunk lost.
    Failed(NodeError),
}

impl std::fmt::Display for RebuildFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RebuildFailed::Unreached(e) => write!(f, "pieces unreachable: {e}"),
            RebuildFailed::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// Rebuilds the piece for `slot` from the other pieces (for repair).
pub async fn rebuild_piece(
    node: &Node,
    chunk: &ChunkRef,
    slot: u32,
) -> Result<Bytes, RebuildFailed> {
    if super::remote::is_remote(chunk) || chunk.is_placed() {
        return Err(RebuildFailed::Failed(NodeError::Unavailable(
            "remote and placed chunks are not rebuilt by slot".into(),
        )));
    }
    let layout = node.layout();
    fits_layout(chunk, layout).map_err(RebuildFailed::Failed)?;
    let want = chunk.piece_for_slot(slot as usize);
    let mut have: Vec<(usize, Vec<u8>)> = Vec::new();
    let mut errors: Vec<NodeError> = Vec::new();
    for s in 0..layout.n() {
        if s == slot as usize || chunk.pieces.get(s).is_none_or(|p| p.is_none()) {
            continue;
        }
        match fetch_piece(node, chunk, s).await {
            Ok(b) => have.push((chunk.piece_for_slot(s), b.to_vec())),
            Err(e) => {
                log::debug!("repair: piece in slot {s} unavailable: {e}");
                errors.push(e);
            }
        }
        if have.len() >= layout.k {
            break;
        }
    }
    let piece =
        ec::rebuild_piece(layout, chunk.len as usize, &have, want).map_err(|e| match e {
            ec::EcError::NotEnough { .. } => shortfall(errors),
            other => RebuildFailed::Failed(NodeError::Internal(other.to_string())),
        })?;
    Ok(Bytes::from(piece))
}

/// The chunks a byte range touches: `(chunk index, offset within chunk, length)`.
pub fn chunks_for_range(
    chunks: &[ChunkRef],
    start: u64,
    end_exclusive: u64,
) -> Vec<(usize, usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0u64;
    for (i, c) in chunks.iter().enumerate() {
        let clen = c.len as u64;
        let cstart = pos;
        let cend = pos + clen;
        pos = cend;
        if cend <= start {
            continue;
        }
        if cstart >= end_exclusive {
            break;
        }
        let from = start.max(cstart) - cstart;
        let to = end_exclusive.min(cend) - cstart;
        out.push((i, from as usize, to.saturating_sub(from) as usize));
    }
    out
}

/// Bytes `from .. from + len` of a chunk from the disks. A placed chunk reads just the range from
/// its data shards when it can; any other chunk is read whole and cut.
async fn fetch_range(
    node: &Node,
    chunk: &ChunkRef,
    from: usize,
    len: usize,
) -> Result<Bytes, NodeError> {
    if chunk.is_placed() {
        return super::placed::read_part(node, chunk, from, len).await;
    }
    let b = read_chunk(node, chunk).await?;
    match from.checked_add(len) {
        Some(to) if to <= b.len() => Ok(b.slice(from..to)),
        _ => Err(NodeError::Integrity),
    }
}

/// How long a GET's next piece waits for its client to take the one before (REVIEW27 R24): a
/// reader that stopped is cut off after it, so it holds no chunks, no key slot and no task for
/// ever. A client that reads at all, however slowly, takes a piece (a few MiB) well within it.
pub const GET_SEND_DEADLINE: Duration = Duration::from_secs(60);

/// Streams `[start, end)` of an object, at most two chunks in flight, in order. Each chunk goes
/// through the node's object cache; `reader` says whether its misses are admitted.
pub fn read_stream(
    node: Arc<Node>,
    chunks: Vec<ChunkRef>,
    start: u64,
    end_exclusive: u64,
    reader: Reader,
) -> tokio::sync::mpsc::Receiver<Result<Bytes, NodeError>> {
    let (tx, rx) = tokio::sync::mpsc::channel(CHUNKS_IN_FLIGHT);
    let plan = chunks_for_range(&chunks, start, end_exclusive);
    tokio::spawn(stream_parts(
        plan,
        move |i, from, len| {
            let node = node.clone();
            let reader = reader.clone();
            // the plan indexes `chunks` (chunks_for_range); `get` keeps it panic-free anyway
            let chunk = chunks.get(i).cloned();
            async move {
                let Some(chunk) = chunk else {
                    return Err(NodeError::Integrity);
                };
                // only a placed chunk can be read in part; the others come whole
                let whole_only = !chunk.is_placed();
                node.cache
                    .read_through(&chunk, from, len, &reader, whole_only, |f, l| {
                        fetch_range(&node, &chunk, f, l)
                    })
                    .await
            }
        },
        tx,
        GET_SEND_DEADLINE,
    ));
    rx
}

/// What became of one item handed to the client's channel.
#[derive(Debug, PartialEq, Eq)]
enum Handed {
    /// The channel took it.
    Taken,
    /// The receiver is gone: the client left.
    Gone,
    /// The receiver took nothing for the whole deadline.
    Stalled,
}

/// Hands `item` to the client's channel, waiting at most `deadline` for room: a reader that
/// stopped must not hold the task that feeds it (REVIEW27 R24). The answer's pieces and its error
/// go through this one function (REVIEW28 B3-10: the error was sent with no deadline at all).
async fn hand_over(
    tx: &tokio::sync::mpsc::Sender<Result<Bytes, NodeError>>,
    item: Result<Bytes, NodeError>,
    deadline: Duration,
) -> Handed {
    match tokio::time::timeout(deadline, tx.send(item)).await {
        Ok(Ok(())) => Handed::Taken,
        Ok(Err(_)) => Handed::Gone,
        Err(_) => Handed::Stalled,
    }
}

/// The loop of [`read_stream`]: reads the planned ranges, two chunks ahead, and hands their parts
/// to `tx` in order. `fetch(chunk index, offset, length)` reads one range. It ends when the plan is
/// done, the client is gone, an error went out, or the client took nothing for `deadline`; the
/// chunk reads still in flight are then abandoned, not left to run for nobody.
async fn stream_parts<F, Fut>(
    plan: Vec<(usize, usize, usize)>,
    fetch: F,
    tx: tokio::sync::mpsc::Sender<Result<Bytes, NodeError>>,
    deadline: Duration,
) where
    F: Fn(usize, usize, usize) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<Bytes>, NodeError>> + Send + 'static,
{
    let mut pending = std::collections::VecDeque::new();
    let mut plan_it = plan.into_iter();
    loop {
        while pending.len() < CHUNKS_IN_FLIGHT {
            let Some((i, from, len)) = plan_it.next() else {
                break;
            };
            pending.push_back(tokio::spawn(fetch(i, from, len)));
        }
        let Some(h) = pending.pop_front() else { break };
        let res = match h.await {
            Ok(r) => r,
            Err(e) => Err(NodeError::Internal(e.to_string())),
        };
        match res {
            Ok(parts) => {
                for part in parts {
                    // REVIEW27 R24: a client that stops reading holds this task, its chunks and
                    // its key's slot only until the deadline, then its response ends
                    match hand_over(&tx, Ok(part), deadline).await {
                        Handed::Taken => {}
                        Handed::Gone => return,
                        Handed::Stalled => {
                            log::info!(target: "azlin::s3", "a GET's client took nothing for {} s: its response ends", deadline.as_secs());
                            for h in pending {
                                h.abort();
                            }
                            return;
                        }
                    }
                }
            }
            Err(e) => {
                // the same deadline as a piece, and the same end: a client that stopped reading
                // (the channel holds two parts and is full) must not keep this task and the chunk
                // reads behind it for as long as its connection lives (REVIEW28 B3-10)
                if hand_over(&tx, Err(e), deadline).await == Handed::Stalled {
                    log::info!(target: "azlin::s3", "a GET's client took nothing for {} s: its response ends", deadline.as_secs());
                }
                for h in pending {
                    h.abort();
                }
                return;
            }
        }
    }
}

/// A body cut into chunks and written: what each chunk's writer gave back, in order, and the
/// body's digests and size.
pub struct Chunked<T> {
    /// One result per chunk, in body order.
    pub chunks: Vec<T>,
    /// MD5 of the whole body, hex: the S3 ETag of a single PUT.
    pub md5: String,
    /// SHA-256 of the whole body, hex: checked against `x-amz-content-sha256`.
    pub sha256: String,
    /// Bytes in the body.
    pub size: ByteSize,
}

/// Cuts a streamed body into 4 MiB chunks and starts `spawn(index, bytes)` for each as it is
/// complete, at most [`CHUNKS_IN_FLIGHT`] at once, which bounds the memory one request holds.
/// Computes MD5 and SHA-256 of the whole body on the way. On any error (the body broke off or
/// grew past `max_size`, a chunk failed) the chunks written so far, those in flight included once
/// they end, come back with the error so the caller can clean them up. Both write paths use it:
/// the block write and the placed (mode b) write.
pub async fn chunked<S, T, F>(
    mut body: S,
    max_size: ByteSize,
    mut spawn: F,
) -> Result<Chunked<T>, (NodeError, Vec<T>)>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
    T: Send + 'static,
    F: FnMut(usize, Bytes) -> tokio::task::JoinHandle<Result<T, NodeError>>,
{
    use sha2::Digest;
    let mut md5 = crate::util::Md5::default();
    let mut sha = sha2::Sha256::new();
    let mut buf = BytesMut::with_capacity(CHUNK_SIZE.to_usize());
    let mut size = 0u64;
    let mut index = 0usize;
    let mut inflight: std::collections::VecDeque<tokio::task::JoinHandle<Result<T, NodeError>>> =
        Default::default();
    let mut chunks: Vec<T> = Vec::new();
    loop {
        match body.next().await {
            Some(Ok(bytes)) => {
                size += bytes.len() as u64;
                if size > max_size.get() {
                    return Err(failed(NodeError::TooLarge, chunks, inflight).await);
                }
                md5.update(&bytes);
                sha.update(&bytes);
                let mut rest = bytes;
                while !rest.is_empty() {
                    let room = CHUNK_SIZE.to_usize() - buf.len();
                    let take = room.min(rest.len());
                    buf.extend_from_slice(rest.get(..take).unwrap_or_default());
                    rest = rest.slice(take..);
                    if buf.len() == CHUNK_SIZE.to_usize() {
                        inflight.push_back(spawn(index, buf.split().freeze()));
                        index += 1;
                        while inflight.len() >= CHUNKS_IN_FLIGHT {
                            let Some(h) = inflight.pop_front() else {
                                break;
                            };
                            match join_chunk(h).await {
                                Ok(c) => chunks.push(c),
                                Err(e) => return Err(failed(e, chunks, inflight).await),
                            }
                        }
                    }
                }
            }
            // the client closed mid-stream: nothing is committed, and what was written is garbage
            Some(Err(e)) => return Err(failed(e, chunks, inflight).await),
            None => break,
        }
    }
    if !buf.is_empty() {
        inflight.push_back(spawn(index, buf.split().freeze()));
    }
    while let Some(h) = inflight.pop_front() {
        match join_chunk(h).await {
            Ok(c) => chunks.push(c),
            Err(e) => return Err(failed(e, chunks, inflight).await),
        }
    }
    Ok(Chunked {
        chunks,
        md5: azlin_proto::hex(&md5.finish()),
        sha256: azlin_proto::hex(&sha.finalize()),
        size: ByteSize::new(size),
    })
}

/// The error of a cut-short body, with every chunk that was written: the ones done, and those in
/// flight once they end.
async fn failed<T>(
    e: NodeError,
    mut chunks: Vec<T>,
    inflight: std::collections::VecDeque<tokio::task::JoinHandle<Result<T, NodeError>>>,
) -> (NodeError, Vec<T>) {
    for h in inflight {
        if let Ok(Ok(c)) = h.await {
            chunks.push(c);
        }
    }
    (e, chunks)
}

/// Accumulates a streamed body into 4 MiB chunks, writing each as it completes ([`chunked`]);
/// returns `(chunks, md5 hex, sha256 hex, size)`. A failed write marks what it wrote as garbage.
pub async fn write_body<S>(
    node: &Node,
    body: S,
    max_size: ByteSize,
) -> Result<(Vec<ChunkRef>, String, String, ByteSize), NodeError>
where
    S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
{
    let me: Arc<Node> = node.self_arc();
    let spawn = |i: usize, data: Bytes| {
        let n = me.clone();
        tokio::spawn(async move { write_chunk(&n, i, data).await })
    };
    match chunked(body, max_size, spawn).await {
        Ok(c) => Ok((c.chunks, c.md5, c.sha256, c.size)),
        Err((e, written)) => {
            abort_chunks(node, &written, Default::default()).await;
            Err(e)
        }
    }
}

async fn join_chunk<T>(h: tokio::task::JoinHandle<Result<T, NodeError>>) -> Result<T, NodeError> {
    h.await
        .unwrap_or_else(|e| Err(NodeError::Internal(e.to_string())))
}

/// Marks every piece of these chunks as garbage (a write that will never be committed).
pub async fn abort_chunks(
    node: &Node,
    chunks: &[ChunkRef],
    inflight: std::collections::VecDeque<tokio::task::JoinHandle<Result<ChunkRef, NodeError>>>,
) {
    let mut all: Vec<ChunkRef> = chunks.to_vec();
    for h in inflight {
        if let Ok(Ok(c)) = h.await {
            all.push(c);
        }
    }
    for c in &all {
        for (slot, l) in c.pieces.iter().enumerate() {
            if let Some(l) = l {
                node.garbage(slot as u32, l).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CHAOSBLOCK28 packet-loss: a piece fetch that broke off or got no answer leaves the rebuild
    /// unreached, never a failure toward "chunk lost": five such passes with the peers' pings
    /// ready called a chunk lost on links that dropped its fetches, and a lost chunk is never tried
    /// again. A peer's own error answer still counts.
    #[test]
    fn a_rebuild_short_of_pieces_that_did_not_answer_is_unreached_not_failed() {
        use super::super::cluster::ClusterError;
        for transport in [
            ClusterError::Unsent("refused".into()),
            ClusterError::Unreachable("reset".into()),
            ClusterError::Timeout("rpc".into()),
        ] {
            let e = piece_fetch_error(transport);
            assert!(matches!(e, NodeError::Unavailable(_)), "{e:?}");
            assert!(
                matches!(
                    shortfall(vec![NodeError::PieceMissing, e]),
                    RebuildFailed::Unreached(_)
                ),
                "a piece that did not answer"
            );
        }
        let answered = piece_fetch_error(ClusterError::Remote(500, "io".into()));
        assert!(matches!(answered, NodeError::Internal(_)), "{answered:?}");
        assert!(matches!(
            shortfall(vec![answered, NodeError::PieceCorrupt]),
            RebuildFailed::Failed(_)
        ));
        assert!(
            matches!(shortfall(vec![]), RebuildFailed::Failed(_)),
            "too few pieces on record"
        );
    }

    /// TESTROUND29 corrupt-needle: the node that serves a GET is any of the three (the balancer
    /// picks), and the damaged piece lies on another one. That peer's "corrupt" (422) answer makes
    /// the read queue the repair of its slot, as a piece damaged on the reader's own disk does; read
    /// as an internal error it queued nothing, so no `piece_missing` came in 120 s.
    #[test]
    fn a_read_queues_the_repair_of_a_piece_a_peer_found_damaged() {
        use super::super::cluster::ClusterError;
        use http::StatusCode;
        // the reader holds slot 1 and gets slot 2 (parity); slot 0 is the peer's, damaged
        let failed = vec![(
            0usize,
            piece_fetch_error(ClusterError::Remote(422, "corrupt".into())),
        )];
        assert_eq!(slots_to_repair(&failed), vec![0]);
        // and the two halves agree: what the node's handler answers for a copy that failed its
        // check is what the reader takes for a damaged piece (REVIEW28 X-AR6-cbb52257-1)
        let corrupt = StoreError::Corrupt {
            disk: "azlin-data1".into(),
            volume: 1,
            offset: 4096,
        };
        let Err((status, body)) = crate::s3d::piece_get_answer(Err(corrupt)) else {
            panic!("a copy that failed its check was answered with bytes");
        };
        assert!(matches!(
            piece_fetch_error(ClusterError::Remote(status.as_u16(), body)),
            NodeError::PieceCorrupt
        ));
        // any other store error is an internal one on the node, and not a damaged piece to the reader
        let Err((status, body)) = crate::s3d::piece_get_answer(Err(StoreError::NoDisk)) else {
            panic!("a failed read was answered with bytes");
        };
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(matches!(
            piece_fetch_error(ClusterError::Remote(status.as_u16(), body)),
            NodeError::Internal(_)
        ));
        assert_eq!(
            crate::s3d::piece_get_answer(Ok(Bytes::from_static(b"piece"))),
            Ok(Bytes::from_static(b"piece"))
        );
        // the peer's other answers and links that did not answer say nothing of the piece
        for e in [
            ClusterError::Remote(500, "io".into()),
            ClusterError::Remote(422, "something else".into()),
            ClusterError::Unreachable("reset".into()),
            ClusterError::Timeout("rpc".into()),
            ClusterError::Unsent("refused".into()),
        ] {
            let failed = vec![(0usize, piece_fetch_error(e))];
            assert!(slots_to_repair(&failed).is_empty(), "{failed:?}");
        }
        // a piece damaged or gone on the reader's own disk still queues
        let own = vec![
            (1usize, NodeError::PieceCorrupt),
            (2, NodeError::PieceMissing),
        ];
        assert_eq!(slots_to_repair(&own), vec![1, 2]);
    }

    /// Of three pieces one is stored, one was sent without an answer and one never left: one place counts,
    /// and a chunk that needs two is not written.
    #[test]
    fn a_piece_that_nobody_can_say_anything_of_never_counts() {
        use super::super::cluster::NotKnown;
        let place = Locator {
            disk: "azlin-data1".into(),
            volume: 1,
            offset: 4096,
            len: 10,
            blake3: [1; 32],
        };
        let mut pieces = Pieces::of(3);
        let no_answer = NotKnown::NoAnswer("rpc".into());
        pieces.take(&[0; 16], 1, Wrote::NotKnown(no_answer));
        pieces.take(
            &[0; 16],
            2,
            Wrote::NotStored(NotStored::NotSent("refused".into())),
        );
        assert_eq!((pieces.stored(), pieces.not_known), (0, 1));
        pieces.take(&[0; 16], 0, Wrote::Stored(place.clone()));
        assert_eq!((pieces.stored(), pieces.not_known), (1, 1));
        assert_eq!(pieces.places, vec![Some(place), None, None]);
        assert!(pieces.stored() < Layout::new(2, 1).required());
    }

    fn chunk(len: u32) -> ChunkRef {
        ChunkRef {
            id: [0; 16],
            len,
            piece_len: 0,
            rot: 0,
            pieces: vec![],
            blake3: [0; 32],
            epoch: 0,
        }
    }

    #[test]
    fn a_chunk_whose_piece_list_does_not_match_the_layout_is_an_integrity_error_not_a_panic() {
        let layout = Layout::new(2, 1);
        let mut c = chunk(10);
        c.pieces = vec![None, None];
        assert!(matches!(
            read_order(&c, layout, 0),
            Err(NodeError::Integrity)
        ));
        c.pieces = vec![];
        assert!(matches!(
            read_order(&c, layout, 0),
            Err(NodeError::Integrity)
        ));
        c.pieces = vec![None, None, None];
        assert_eq!(read_order(&c, layout, 1).map(|o| o.len()).ok(), Some(3));
    }

    /// REVIEW28 X-AR6-cbb52257-2: a read with one damaged piece and one piece that did not answer
    /// ended as an integrity error (500) though the piece that did not answer may come back; it is
    /// unavailable (503, retry) until every failure answered. RED by reasoning: on the old code the
    /// damaged piece alone decided, and the first case below was `Integrity`.
    #[test]
    fn x_ar6_cbb52257_2_a_damaged_piece_is_integrity_only_when_every_failure_answered() {
        let unreached = || NodeError::Unavailable("rpc: timeout".into());
        // damaged and unreached: the unreached piece may complete the chunk
        let mixed = read_failure(&[(0, NodeError::PieceCorrupt), (1, unreached())], 1, 3);
        assert!(matches!(mixed, NodeError::Unavailable(_)), "{mixed:?}");
        // damaged and gone, both answered: the chunk cannot be read
        let answered = read_failure(
            &[(0, NodeError::PieceCorrupt), (1, NodeError::PieceMissing)],
            1,
            3,
        );
        assert!(matches!(answered, NodeError::Integrity), "{answered:?}");
        assert!(matches!(
            read_failure(&[(2, NodeError::PieceCorrupt)], 0, 3),
            NodeError::Integrity
        ));
        // nothing damaged: unavailable, with the count
        let missing = read_failure(&[(0, unreached()), (1, NodeError::PieceMissing)], 1, 3);
        assert!(
            matches!(&missing, NodeError::Unavailable(m) if m.contains("1 of 3")),
            "{missing:?}"
        );
        assert!(matches!(read_failure(&[], 0, 3), NodeError::Unavailable(_)));
    }

    /// A flag set when the future that holds it is dropped: what a read abandoned looks like.
    struct Dropped(Arc<std::sync::atomic::AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// REVIEW28 B3-10: R24 gave a GET's pieces a send deadline and left its error with none: a
    /// chunk that cannot be read, while the client has stopped reading (the channel holds two parts
    /// and is full), waited in `tx.send(Err(e))` for ever, holding the task and the chunk reads
    /// behind it until the connection closed. The error goes out under the same deadline as a piece
    /// and ends the stream; the reads in flight are abandoned. RED by reasoning: on the old code
    /// the task never ends, and the timeout below fires.
    #[tokio::test(start_paused = true)]
    async fn b3_10_an_error_for_a_client_that_stopped_reading_ends_the_stream_and_abandons_the_reads(
    ) {
        use std::sync::atomic::{AtomicBool, Ordering};
        let abandoned = Arc::new(AtomicBool::new(false));
        let (tx, rx) = tokio::sync::mpsc::channel(CHUNKS_IN_FLIGHT);
        let flag = abandoned.clone();
        // chunk 0 gives two parts (they fill the channel), chunk 1 cannot be read, chunk 2 hangs
        let fetch = move |i: usize, _from: usize, _len: usize| {
            let flag = flag.clone();
            async move {
                match i {
                    0 => Ok(vec![Bytes::from_static(b"a"), Bytes::from_static(b"b")]),
                    1 => Err(NodeError::Integrity),
                    _ => {
                        let _abandoned = Dropped(flag);
                        std::future::pending::<Result<Vec<Bytes>, NodeError>>().await
                    }
                }
            }
        };
        let task = tokio::spawn(stream_parts(
            vec![(0, 0, 1), (1, 0, 1), (2, 0, 1)],
            fetch,
            tx,
            Duration::from_secs(60),
        ));
        // nobody reads `rx`: the error finds no room and must give up on its own
        let ended = tokio::time::timeout(Duration::from_secs(300), task).await;
        assert!(
            ended.is_ok(),
            "the error path waited for a client that stopped reading, for ever"
        );
        for _ in 0..50 {
            if abandoned.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            abandoned.load(Ordering::SeqCst),
            "the chunk read behind the error was left running"
        );
        drop(rx);
    }

    /// The error goes to a client that does read, in order after the parts that came before it.
    #[tokio::test]
    async fn b3_10_an_error_reaches_a_client_that_reads_after_the_parts_before_it() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(CHUNKS_IN_FLIGHT);
        let fetch = |i: usize, _from: usize, _len: usize| async move {
            if i == 0 {
                Ok(vec![Bytes::from_static(b"a")])
            } else {
                Err(NodeError::Integrity)
            }
        };
        tokio::spawn(stream_parts(
            vec![(0, 0, 1), (1, 0, 1)],
            fetch,
            tx,
            Duration::from_secs(60),
        ));
        assert_eq!(rx.recv().await.unwrap().unwrap(), Bytes::from_static(b"a"));
        assert!(matches!(rx.recv().await, Some(Err(NodeError::Integrity))));
        assert!(rx.recv().await.is_none(), "the stream ended with the error");
    }

    /// `hand_over` tells a taken item, a client that left, and a channel that stayed full.
    #[tokio::test(start_paused = true)]
    async fn hand_over_tells_taken_gone_and_stalled() {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let d = Duration::from_secs(60);
        assert_eq!(hand_over(&tx, Ok(Bytes::new()), d).await, Handed::Taken);
        assert_eq!(hand_over(&tx, Ok(Bytes::new()), d).await, Handed::Stalled);
        drop(rx);
        assert_eq!(hand_over(&tx, Ok(Bytes::new()), d).await, Handed::Gone);
    }

    #[test]
    fn range_plan() {
        let chunks = vec![chunk(10), chunk(10), chunk(5)];
        assert_eq!(
            chunks_for_range(&chunks, 0, 25),
            vec![(0, 0, 10), (1, 0, 10), (2, 0, 5)]
        );
        assert_eq!(chunks_for_range(&chunks, 8, 12), vec![(0, 8, 2), (1, 0, 2)]);
        assert_eq!(chunks_for_range(&chunks, 20, 21), vec![(2, 0, 1)]);
        assert!(chunks_for_range(&chunks, 25, 30).is_empty());
    }
}
