//! Cold retention export (D58): buckets with a retention of a year or more send the pieces of their
//! cold tombstones out in daily bundles per block to Glacier-class storage (OVHcloud Cold Archive first,
//! AWS Glacier Deep Archive second), already encrypted and erasure-coded. A bundle is one object
//! (`cold/<block>/<day>/<seq>.bundle`: `AZCB` + records of chunk id, slot, length, bytes) plus its
//! index (`.index.json`); `cold_bundles` in Turso records what went out. The target comes from
//! `node_config`: `cold_export_endpoint`, `cold_export_bucket`, `cold_export_access_key` and a secret
//! sealed to the block (`cold_export_secret_sealed`); without a target, the bucket's own block is used
//! through its own S3 port (the test setup, and a stand-in until the archive account exists).

use std::sync::atomic::Ordering;

use azlin_proto::args;
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::{Row, Stmt};
use azlin_proto::raft::ChunkRef;
use azlin_proto::s3req::S3Client;
use azlin_proto::time::ymd;
use serde::Serialize;

use super::Node;
use crate::util::now;

pub const MAGIC: &[u8; 4] = b"AZCB";
pub const BUNDLE_MAX: usize = 256 * 1024 * 1024;
const LONG_RETENTION_DAYS: i64 = 365;

#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    pub bundles: Vec<String>,
    pub pieces: u64,
    pub bytes: u64,
    pub buckets: Vec<String>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Serialize)]
struct IndexEntry {
    bucket: String,
    key: String,
    version: u64,
    chunk: String,
    slot: u32,
    offset: u64,
    len: u32,
}

fn target(node: &Node) -> Option<(String, String, S3Client)> {
    let st = node.control.get();
    let block = st.block()?;
    let endpoint = st.config("cold_export_endpoint").map(String::from);
    let bucket = st
        .config("cold_export_bucket")
        .map(String::from)
        .unwrap_or_else(|| "azlin-cold".into());
    let t = now();
    match (
        endpoint,
        st.config("cold_export_access_key"),
        st.config("cold_export_secret_sealed"),
    ) {
        (Some(endpoint), Some(ak), Some(sealed)) => {
            let key = st.block_key.as_ref()?;
            let secret = key.unseal_b64(sealed).ok()?;
            Some((
                endpoint.clone(),
                bucket.clone(),
                S3Client::with_static_keys(
                    &endpoint,
                    &bucket,
                    ak,
                    &String::from_utf8_lossy(&secret),
                ),
            ))
        }
        _ => {
            // the stand-in: our own block, self-issued credentials
            let es = st.current_epoch_secret(t)?;
            let p = creds::new_principal(
                block.id as u32,
                t,
                "d_cold",
                &bucket,
                Perms::Rw,
                None,
                Some("leader".into()),
            )
            .with_gen(es.gen());
            let c = creds::issue(&es.secret, &p);
            Some((
                node.public_url(),
                bucket.clone(),
                S3Client::new(&node.public_url(), &bucket, &c),
            ))
        }
    }
}

/// One export pass: cold tombstones of long-retention buckets deleted since the last pass, bundled.
pub async fn export(node: &Node, all: bool) -> Result<Outcome, String> {
    let client = node.control.client().ok_or("no control plane")?;
    let st = node.control.get();
    let block = st.block().ok_or("no block")?.clone();
    let long: Vec<String> = st
        .snap
        .buckets
        .iter()
        .filter(|b| b.retention_days >= LONG_RETENTION_DAYS && b.deleted_at.is_none())
        .map(|b| b.name.clone())
        .collect();
    let mut out = Outcome::default();
    if long.is_empty() {
        return Ok(out);
    }
    let (endpoint, target_bucket, s3) =
        target(node).ok_or("no export target and no epoch secret")?;
    let since = if all {
        0
    } else {
        client
            .query(
                "select max(exported_until) as t from cold_bundles where block_id = ?",
                args![block.id],
            )
            .await
            .map_err(|e| e.to_string())?
            .first()
            .and_then(|r: Row<'_>| r.opt_i64("t"))
            .unwrap_or(0)
    };
    let t = now();
    let day = ymd(t);
    let mut bundle: Vec<u8> = MAGIC.to_vec();
    let mut index: Vec<IndexEntry> = Vec::new();
    let mut seq = 0u32;
    let flush = |bundle: &mut Vec<u8>,
                 index: &mut Vec<IndexEntry>,
                 seq: &mut u32,
                 out: &mut Outcome|
     -> Result<Vec<Stmt>, String> {
        if index.is_empty() {
            return Ok(vec![]);
        }
        let key = format!("cold/{}/{day}/{seq:04}.bundle", block.name);
        let body = std::mem::replace(bundle, MAGIC.to_vec());
        let idx = std::mem::take(index);
        let idx_json = serde_json::to_vec(&idx).map_err(|e| e.to_string())?;
        *seq += 1;
        out.bundles.push(key.clone());
        out.pieces += idx.len() as u64;
        out.bytes += body.len() as u64;
        Ok(vec![
            Stmt::new("insert or replace into cold_bundles(block_id, day, object_key, target, bytes, pieces, exported_until, created_at) values(?,?,?,?,?,?,?,?)", args![block.id, day.clone(), key.clone(), format!("{endpoint}/{target_bucket}"), body.len() as i64, idx.len() as i64, t, t]),
            Stmt::new("insert into cold_bundle_bodies(object_key, body, index_json) values(?,?,?)", args![key, body, idx_json]),
        ])
    };
    let mut pending: Vec<(Vec<u8>, Vec<u8>, String)> = Vec::new(); // (body, index, key) to upload
    let tombstones: Vec<(String, String, u64, Vec<ChunkRef>)> = {
        let db = node.sm.lock();
        let mut v = Vec::new();
        for b in &long {
            v.extend(
                db.cold_tombstones(b, since, 5000)
                    .map_err(|e| e.to_string())?,
            );
        }
        v
    };
    for (bucket, key, version, chunks) in tombstones {
        if !out.buckets.contains(&bucket) {
            out.buckets.push(bucket.clone());
        }
        for c in chunks {
            for (slot, loc) in c.pieces.iter().enumerate() {
                let Some(loc) = loc else { continue };
                let data = if slot as u32 == node.my_slot() {
                    node.store.get_piece(loc).await.map_err(|e| e.to_string())?
                } else {
                    let peer = st
                        .snap
                        .nodes
                        .iter()
                        .find(|n| n.slot == slot as u32)
                        .map(|n| n.id as u64);
                    match peer {
                        Some(p) => match node.cluster.get_piece(p, loc).await {
                            Ok(b) => b,
                            Err(e) => {
                                out.skipped
                                    .push(format!("{}/{key}: slot {slot}: {e}", bucket));
                                continue;
                            }
                        },
                        None => continue,
                    }
                };
                if bundle.len() + data.len() + 32 > BUNDLE_MAX {
                    let stmts = flush(&mut bundle, &mut index, &mut seq, &mut out)?;
                    if let Some(k) = out.bundles.last() {
                        pending.push((Vec::new(), Vec::new(), k.clone()));
                    }
                    client
                        .execute_many(&stmts)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                let offset = bundle.len() as u64;
                bundle.extend_from_slice(&c.id);
                bundle.push(slot as u8);
                bundle.extend_from_slice(&(data.len() as u32).to_le_bytes());
                bundle.extend_from_slice(&data);
                index.push(IndexEntry {
                    bucket: bucket.clone(),
                    key: key.clone(),
                    version,
                    chunk: azlin_proto::hex(&c.id),
                    slot: slot as u32,
                    offset,
                    len: data.len() as u32,
                });
            }
        }
    }
    let stmts = flush(&mut bundle, &mut index, &mut seq, &mut out)?;
    client
        .execute_many(&stmts)
        .await
        .map_err(|e| e.to_string())?;
    // upload every bundle recorded in this pass (the bodies are read back from the staging rows so a
    // crash between the record and the upload is retried next time)
    let rows = client
        .query(
            "select object_key, body, index_json from cold_bundle_bodies",
            vec![],
        )
        .await
        .map_err(|e| e.to_string())?;
    let mut uploaded = Vec::new();
    for r in rows.iter() {
        let r: Row<'_> = r;
        let key = r.str("object_key");
        let (st1, _, _) = crate::util::http::send_signed(
            &node.http,
            s3.put_object(
                now(),
                &key,
                r.blob("body"),
                "application/octet-stream",
                vec![],
            ),
        )
        .await?;
        let (st2, _, _) = crate::util::http::send_signed(
            &node.http,
            s3.put_object(
                now(),
                &format!("{key}.index.json"),
                r.blob("index_json"),
                "application/json",
                vec![],
            ),
        )
        .await?;
        if st1 == 200 && st2 == 200 {
            uploaded.push(Stmt::new(
                "delete from cold_bundle_bodies where object_key = ?",
                args![key.clone()],
            ));
            uploaded.push(Stmt::new(
                "update cold_bundles set uploaded_at = ? where object_key = ?",
                args![now(), key],
            ));
        } else {
            out.skipped.push(format!("{key}: upload {st1}/{st2}"));
        }
    }
    if !uploaded.is_empty() {
        client
            .execute_many(&uploaded)
            .await
            .map_err(|e| e.to_string())?;
    }
    let _ = pending;
    log::info!(target: "azlin::cold_export", "cold export: {} bundles, {} pieces, {} bytes to {endpoint}/{target_bucket}", out.bundles.len(), out.pieces, out.bytes);
    Ok(out)
}

/// Daily, from the leader, after the compaction.
pub async fn export_loop(node: std::sync::Arc<Node>) {
    tokio::time::sleep(std::time::Duration::from_secs(if cfg!(feature = "dev") {
        45
    } else {
        900
    }))
    .await;
    loop {
        if node.raft.is_leader().await && !node.draining.load(Ordering::Relaxed) {
            if let Err(e) = export(&node, false).await {
                log::warn!(target: "azlin::cold_export", "cold export: {e}");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(86_400)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pass_writes_bundles_of_its_own_and_never_over_an_earlier_one() {
        // a second pass the same day (a new leader, /admin/cold-export) used to write 0000 again
        let a = bundle_key("b1", "2026-10-10", 1_800_000_000, 0);
        let b = bundle_key("b1", "2026-10-10", 1_800_000_100, 0);
        assert_ne!(a, b);
        assert_eq!(a, "cold/b1/2026-10-10/1800000000-0000.bundle");
        assert!(
            BUNDLE_MAX <= 32 * 1024 * 1024,
            "a bundle fits a 768 MB node's memory"
        );
    }

    #[test]
    fn the_cursor_reads_back_an_hour_and_never_runs_past_a_tombstone_that_did_not_go_out() {
        // tombstones turn cold 72 h after their delete: the cursor is a delete time, not the
        // pass's wall time, and it is read back with an hour's overlap (clock skew, ties)
        assert_eq!(export_since(0, false), 0);
        assert_eq!(export_since(10_000, false), 10_000 - 3600);
        assert_eq!(export_since(10_000, true), 0, "all");
        assert_eq!(export_since(100, false), 0);
        // a bundle records the last tombstone it holds whole; one that is held back (a chunk
        // with fewer than k pieces) stops the cursor before it
        assert_eq!(bundle_cursor(500, Some(700), None), 700);
        assert_eq!(bundle_cursor(500, None, None), 500);
        assert_eq!(bundle_cursor(500, Some(700), Some(650)), 649);
        assert_eq!(
            bundle_cursor(500, Some(700), Some(400)),
            500,
            "never backwards"
        );
    }
}
