//! The overflow backend. A block with `backend = "remote-s3"` keeps Raft and `meta.db` on its
//! small nodes, but stores every 4 MiB chunk as one object in an external S3 bucket (a provider
//! of type s3-compatible in production; `s3s-fs` or MinIO in tests). That bucket keeps its own redundancy, so a remote
//! chunk is not erasure coded: it is a `ChunkRef` with `rot = REMOTE_ROT` and one locator on disk
//! `remote`.
//!
//! The bucket comes from `node_config`, per block: `remote_s3:<block_id>:endpoint`, `...:bucket`,
//! `...:access_key` and `...:secret_sealed` (sealed to the block key, set by
//! `azctl block remote-set`).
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

use azlin_proto::outcome::Read;
use azlin_proto::raft::{ChunkRef, Locator, UPLOAD_EXPIRY_SECS};
use azlin_proto::s3req::S3Client;
use bytes::Bytes;

use super::{Node, NodeError};
use crate::util::now;

/// The `rot` value that marks a chunk as stored in the remote bucket.
pub const REMOTE_ROT: u8 = 0xFF;
/// The disk name in a remote chunk's locator.
pub const REMOTE_DISK: &str = "remote";

pub fn is_remote(chunk: &ChunkRef) -> bool {
    chunk.rot == REMOTE_ROT
}

pub fn object_key(id: &[u8; 16]) -> String {
    format!("chunks/{}", azlin_proto::hex(id))
}

/// The remote client, when this node's block is an overflow block.
pub fn client(node: &Node) -> Option<S3Client> {
    let st = node.control.get();
    let block = st.block()?;
    if block.backend != "remote-s3" {
        return None;
    }
    let p = format!("remote_s3:{}:", block.id);
    let endpoint = st.config(&format!("{p}endpoint"))?.to_string();
    let bucket = st.config(&format!("{p}bucket"))?.to_string();
    let ak = st.config(&format!("{p}access_key"))?.to_string();
    let sealed = st.config(&format!("{p}secret_sealed"))?;
    let secret = st.block_key.as_ref()?.unseal_b64(sealed).ok()?;
    Some(S3Client::with_static_keys(
        &endpoint,
        &bucket,
        &ak,
        &String::from_utf8_lossy(&secret),
    ))
}

/// Uploads one chunk to the remote bucket and returns its `ChunkRef`.
pub async fn put_chunk(node: &Node, id: [u8; 16], data: Bytes) -> Result<ChunkRef, NodeError> {
    let c =
        client(node).ok_or_else(|| NodeError::Internal("remote backend not configured".into()))?;
    let hash = *blake3::hash(&data).as_bytes();
    let len = data.len() as u32;
    let req = c.put_object(
        now(),
        &object_key(&id),
        data.to_vec(),
        "application/octet-stream",
        vec![],
    );
    let (st, _, body) = crate::util::http::send_signed(&node.http, req)
        .await
        .map_err(NodeError::Unavailable)?;
    if st != 200 {
        return Err(NodeError::Unavailable(format!(
            "remote put {st}: {}",
            String::from_utf8_lossy(&body)
                .chars()
                .take(120)
                .collect::<String>()
        )));
    }
    Ok(ChunkRef {
        id,
        len,
        piece_len: len,
        rot: REMOTE_ROT,
        pieces: vec![Some(Locator {
            disk: REMOTE_DISK.into(),
            volume: 0,
            offset: 0,
            len,
            blake3: hash,
        })],
        blake3: [0; 32],
        epoch: 0,
    })
}

/// Downloads one chunk and checks it against its BLAKE3 hash.
pub async fn get_chunk(node: &Node, chunk: &ChunkRef) -> Result<Bytes, NodeError> {
    let c =
        client(node).ok_or_else(|| NodeError::Internal("remote backend not configured".into()))?;
    let loc = chunk
        .pieces
        .first()
        .and_then(|p| p.as_ref())
        .ok_or(NodeError::PieceMissing)?;
    let (st, _, body) = crate::util::http::send_signed(
        &node.http,
        c.get_object(now(), &object_key(&chunk.id), None, vec![]),
    )
    .await
    .map_err(NodeError::Unavailable)?;
    if st == 404 {
        return Err(NodeError::PieceMissing);
    }
    if st != 200 {
        return Err(NodeError::Unavailable(format!("remote get {st}")));
    }
    if blake3::hash(&body).as_bytes() != &loc.blake3 {
        return Err(NodeError::PieceCorrupt);
    }
    Ok(Bytes::from(body))
}

/// Whether a listed remote chunk object is garbage: no chunk row references it, and it is older
/// than an upload may take ([`UPLOAD_EXPIRY_SECS`]). Every chunk of a PUT is uploaded before the
/// Raft entry that references it commits, so a younger object may belong to a write still in
/// flight. A `LastModified` that does not parse is kept.
pub fn is_orphan(
    last_modified: &str,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    has_row: bool,
) -> bool {
    let now = now.get();
    if has_row {
        return false;
    }
    match azlin_proto::time::parse_iso(last_modified) {
        Some(t) => now.saturating_sub(t) > UPLOAD_EXPIRY_SECS.to_i64(),
        None => false,
    }
}

/// Runs daily on the leader. Deletes the remote objects no chunk references any more (left by
/// aborted uploads and purged tombstones), once they are older than an upload may take. Nothing
/// deletes a remote object eagerly: a purge only drops the chunk row, and this pass is what frees
/// the bytes.
pub async fn reconcile(node: &Node) -> Result<(u64, u64), String> {
    let c = client(node).ok_or("remote backend not configured")?;
    let (mut seen, mut deleted) = (0u64, 0u64);
    let mut token: Option<String> = None;
    loop {
        let (st, _, body) = crate::util::http::send_signed(
            &node.http,
            c.list_v2(now(), "chunks/", None, 1000, token.as_deref(), None),
        )
        .await?;
        if st != 200 {
            return Err(format!("remote list {st}"));
        }
        let page = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&body));
        let t = now();
        seen += page.contents.len() as u64;
        let listed: Vec<(String, String)> = page
            .contents
            .iter()
            .map(|o| (o.key.clone(), o.last_modified.clone()))
            .collect();
        let read = node
            .sm
            .read(move |db| {
                let mut orphans = Vec::new();
                for (key, last_modified) in &listed {
                    let Some(hex) = key.strip_prefix("chunks/") else {
                        continue;
                    };
                    let Some(id) =
                        azlin_proto::hex_decode(hex).and_then(|v| <[u8; 16]>::try_from(v).ok())
                    else {
                        continue;
                    };
                    // A row that does not read counts as present: never delete on a doubt.
                    let has_row = !matches!(db.chunk(&id), Read::Absent);
                    if is_orphan(
                        last_modified,
                        azlin_proto::units::UnixSecs::new(t),
                        has_row,
                    ) {
                        orphans.push(key.clone());
                    }
                }
                Ok::<_, String>(orphans)
            })
            .await;
        // a page meta.db did not read deletes nothing: every row may be there
        let orphans = read.unwrap_or_else(|e| {
            log::warn!(target: "azlin::remote", "remote reconcile: a page was not checked: {e}");
            Vec::new()
        });
        if !orphans.is_empty() {
            let (dst, _, body) =
                crate::util::http::send_signed(&node.http, c.delete_objects(now(), &orphans))
                    .await?;
            if dst == 200 {
                deleted += orphans.len() as u64;
            } else {
                log::warn!(
                    target: "azlin::remote",
                    "remote reconcile: deleting {} orphans answered {dst}: {}",
                    orphans.len(),
                    String::from_utf8_lossy(&body).chars().take(200).collect::<String>()
                );
            }
        }
        if !page.is_truncated {
            break;
        }
        token = page.next_token;
    }
    Ok((seen, deleted))
}

/// Runs [`reconcile`] once a day while this node is the leader of an overflow block: by when it
/// last ran here ([`super::leader_jobs`]), not by the process's start.
pub async fn reconcile_loop(node: std::sync::Arc<Node>) {
    const JOB: &str = "remote_reconcile";
    const DAY: i64 = 86_400;
    loop {
        tokio::time::sleep(super::leader_jobs::look_every()).await;
        let t = crate::util::now();
        if client(&node).is_none() || !node.jobs.due(JOB, DAY, t) || !node.raft.is_leader().await {
            continue;
        }
        match reconcile(&node).await {
            Ok((seen, deleted)) => {
                if deleted > 0 {
                    log::info!(target: "azlin::remote", "remote reconcile: {seen} objects, {deleted} orphans deleted")
                }
                node.jobs.ran(JOB, t);
            }
            Err(e) => {
                log::warn!(target: "azlin::remote", "remote reconcile: {e}");
                node.jobs.failed(JOB, DAY, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reconcile_never_deletes_a_chunk_a_write_may_still_commit() {
        let now = 1_800_000_000;
        let old = azlin_proto::time::rfc3339(now - 8 * 86_400);
        let fresh = azlin_proto::time::rfc3339(now - 60);
        // a chunk object without a row, uploaded a minute ago: the PUT that wrote it may not have
        // committed yet (a big single PUT uploads every chunk before its Raft entry)
        assert!(!is_orphan(
            &fresh,
            azlin_proto::units::UnixSecs::new(now),
            false
        ));
        // without a row for longer than an upload may take: garbage
        assert!(is_orphan(
            &old,
            azlin_proto::units::UnixSecs::new(now),
            false
        ));
        // a referenced chunk never goes
        assert!(!is_orphan(
            &old,
            azlin_proto::units::UnixSecs::new(now),
            true
        ));
        // a date that does not parse: kept
        assert!(!is_orphan(
            "yesterday",
            azlin_proto::units::UnixSecs::new(now),
            false
        ));
        assert!(!is_orphan(
            "",
            azlin_proto::units::UnixSecs::new(now),
            false
        ));
    }
}
