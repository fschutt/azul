//! Cold retention export. Buckets with a retention of a year or more send the pieces of their cold
//! tombstones out, in bundles per block, to Glacier-class storage at an S3-compatible cold-archive
//! service. The pieces are already encrypted and erasure coded. A bundle is
//! one object (`cold/<block>/<day>/<pass start>-<seq>.bundle`: `AZCB` and then records of chunk id,
//! slot, length and bytes) plus its index (`.index.json`). `cold_bundles` in Turso records what
//! went out.
//!
//! The target comes from `node_config`: `cold_export_endpoint`, `cold_export_bucket`,
//! `cold_export_access_key` and a secret sealed to the block (`cold_export_secret_sealed`). Without
//! a target, the bucket's own block is used through its own S3 port (the test setup, and a
//! stand-in until the archive account exists).
//!
//! The cursor is a delete time: `cold_bundles.exported_until` of the newest bundle is the last
//! tombstone it holds whole, read back with an hour's overlap. The tombstones of all
//! long-retention buckets come in one delete-time order. A bundle is uploaded as soon as it is full
//! (at most [`BUNDLE_MAX`]) and recorded only once its upload succeeded. A tombstone whose chunks
//! did not all come together with k pieces holds the cursor before it.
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

use std::sync::atomic::Ordering;

use azlin_proto::args;
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::{Row, Stmt};
use azlin_proto::s3req::S3Client;
use azlin_proto::time::ymd;
use serde::Serialize;

use super::meta::db::ColdTombstone;
use super::Node;
use crate::util::now;

pub const MAGIC: &[u8; 4] = b"AZCB";
/// The largest bundle: it is held in memory and sent in one PUT.
pub const BUNDLE_MAX: usize = 32 * 1024 * 1024;
const LONG_RETENTION_DAYS: i64 = 365;
/// The cursor is read back this far (clock skew between leaders, tombstones of one second).
pub const CURSOR_OVERLAP_SECS: i64 = 3600;
/// Tombstones read at once (their chunk lists are in memory), and rounds in one pass: a day of
/// 2 M cold tombstones per block at most; more wait for the next day's pass.
const TOMBSTONES_PER_ROUND: usize = 2_000;
const ROUNDS_PER_PASS: usize = 1_000;

#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    /// The bundle object keys uploaded.
    pub bundles: Vec<String>,
    /// Pieces exported.
    pub pieces: u64,
    /// Bytes exported.
    pub bytes: u64,
    /// The long-retention buckets whose tombstones this pass read.
    pub buckets: Vec<String>,
    /// What did not go out, with the reason.
    pub skipped: Vec<String>,
    /// The delete time the next pass starts from (before the overlap).
    pub cursor: i64,
}

/// One record of a bundle's `.index.json`: which object version a piece belongs to, and where in
/// the bundle it is.
#[derive(Debug, Serialize)]
struct IndexEntry {
    /// The bucket of the tombstone.
    bucket: String,
    /// The object key.
    key: String,
    /// The object version.
    version: u64,
    /// The chunk id, hex.
    chunk: String,
    /// The slot whose piece this is.
    slot: u32,
    /// Where the piece's bytes start in the bundle.
    offset: u64,
    /// The piece's length.
    len: u32,
}

/// The object key of a pass's `seq`-th bundle. The pass start makes it unique, so a second pass on
/// the same day never writes over an earlier bundle.
pub fn bundle_key(block: &str, day: &str, pass_start: i64, seq: u32) -> String {
    format!("cold/{block}/{day}/{pass_start}-{seq:04}.bundle")
}

/// Where a pass starts reading: the cursor an hour back, or everything (`all`).
pub fn export_since(cursor: i64, all: bool) -> i64 {
    if all {
        0
    } else {
        cursor.saturating_sub(CURSOR_OVERLAP_SECS).max(0)
    }
}

/// The cursor a bundle records: the last tombstone it holds whole, never past one that was held
/// back (`held`, a chunk without k pieces), never backwards.
pub fn bundle_cursor(prev: i64, last_whole: Option<i64>, held: Option<i64>) -> i64 {
    let mut c = last_whole.unwrap_or(prev);
    if let Some(h) = held {
        c = c.min(h.saturating_sub(1));
    }
    c.max(prev)
}

/// The export target: `(endpoint recorded, bucket, client, HTTP client)`. The stand-in is this
/// node's own S3 port, dialled on the loopback.
fn target(node: &Node) -> Option<(String, String, S3Client, reqwest::Client)> {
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
                node.http.clone(),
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
            let c = creds::issue(es.secret.expose(), &p);
            let (url, http) = node.self_target();
            Some((
                node.public_url(),
                bucket.clone(),
                S3Client::new(&url, &bucket, &c),
                http,
            ))
        }
    }
}

/// Uploads a bundle and its index; `Err` when either is not stored.
async fn upload(
    http: &reqwest::Client,
    s3: &S3Client,
    key: &str,
    body: Vec<u8>,
    index: Vec<u8>,
) -> Result<(), String> {
    let put = s3.put_object(now(), key, body, "application/octet-stream", vec![]);
    let (st1, _, b1) = crate::util::http::send_signed(http, put).await?;
    if st1 != 200 {
        return Err(format!(
            "{key}: {st1} {}",
            String::from_utf8_lossy(&b1)
                .chars()
                .take(200)
                .collect::<String>()
        ));
    }
    let idx_key = format!("{key}.index.json");
    let put = s3.put_object(now(), &idx_key, index, "application/json", vec![]);
    let (st2, _, b2) = crate::util::http::send_signed(http, put).await?;
    if st2 != 200 {
        return Err(format!(
            "{idx_key}: {st2} {}",
            String::from_utf8_lossy(&b2)
                .chars()
                .take(200)
                .collect::<String>()
        ));
    }
    Ok(())
}

/// Bundles still staged in Turso's `cold_bundle_bodies`, as older releases left them: each is
/// uploaded, one row at a time, and then dropped.
async fn drain_staged(
    node: &Node,
    s3: &S3Client,
    http: &reqwest::Client,
    out: &mut Outcome,
) -> Result<(), String> {
    let client = node.control.client().ok_or("no control plane")?;
    let keys = match client
        .query(
            "select object_key from cold_bundle_bodies limit 100",
            vec![],
        )
        .await
    {
        Ok(rows) => rows
            .iter()
            .map(|r: Row<'_>| r.str("object_key"))
            .collect::<Vec<_>>(),
        // a database without the staging table has nothing staged
        Err(_) => return Ok(()),
    };
    for key in keys {
        let rows = client
            .query(
                "select body, index_json from cold_bundle_bodies where object_key = ?",
                args![key.clone()],
            )
            .await
            .map_err(|e| e.to_string())?;
        let Some(r) = rows.first() else { continue };
        match upload(http, s3, &key, r.blob("body"), r.blob("index_json")).await {
            Ok(()) => {
                let done = vec![
                    Stmt::new(
                        "delete from cold_bundle_bodies where object_key = ?",
                        args![key.clone()],
                    ),
                    Stmt::new(
                        "update cold_bundles set uploaded_at = ? where object_key = ?",
                        args![now(), key.clone()],
                    ),
                ];
                client
                    .execute_many(&done)
                    .await
                    .map_err(|e| e.to_string())?;
                out.bundles.push(key);
            }
            Err(e) => out.skipped.push(format!("staged {e}")),
        }
    }
    Ok(())
}

/// One bundle being filled.
struct Bundle {
    /// `AZCB` and the records so far, at most [`BUNDLE_MAX`].
    body: Vec<u8>,
    /// The index records of the pieces in `body`.
    index: Vec<IndexEntry>,
    /// The delete time of the last tombstone this bundle holds whole.
    last_whole: Option<i64>,
}

impl Bundle {
    fn new() -> Bundle {
        Bundle {
            body: MAGIC.to_vec(),
            index: Vec::new(),
            last_whole: None,
        }
    }

    /// Appends one piece: its record (chunk id, slot, length as u32 LE, bytes) and its index
    /// entry, whose offset is where the record starts.
    fn push(&mut self, tomb: (&str, &str, u64), id: &[u8; 16], slot: u8, data: &[u8]) {
        let offset = self.body.len() as u64;
        self.body.extend_from_slice(id);
        self.body.push(slot);
        self.body
            .extend_from_slice(&(data.len() as u32).to_le_bytes());
        self.body.extend_from_slice(data);
        self.index.push(IndexEntry {
            bucket: tomb.0.to_string(),
            key: tomb.1.to_string(),
            version: tomb.2,
            chunk: azlin_proto::hex(id),
            slot: u32::from(slot),
            offset,
            len: data.len() as u32,
        });
    }
}

/// One piece read back from a bundle: where its record starts, its chunk, its slot, its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundlePiece {
    pub offset: u64,
    pub chunk: [u8; 16],
    pub slot: u8,
    pub bytes: Vec<u8>,
}

/// The pieces of bundle `body` in order (`AZCB`, then records of chunk id, slot, length and
/// bytes): what the archive's restore reads. A body that is not one, or is cut short, is an
/// error, never fewer pieces.
pub fn read_bundle(body: &[u8]) -> Result<Vec<BundlePiece>, String> {
    let mut rest = body
        .strip_prefix(MAGIC.as_slice())
        .ok_or("not a bundle: no AZCB at its start")?;
    let mut out = Vec::new();
    let mut at = MAGIC.len();
    while !rest.is_empty() {
        let cut = || format!("a record cut short at byte {at}");
        let (chunk, after) = rest.split_first_chunk::<16>().ok_or_else(cut)?;
        let (slot, after) = after.split_first().ok_or_else(cut)?;
        let (len, after) = after.split_first_chunk::<4>().ok_or_else(cut)?;
        let len = u32::from_le_bytes(*len) as usize;
        let (bytes, after) = after
            .split_at_checked(len)
            .ok_or_else(|| format!("the piece at byte {at} is cut short"))?;
        out.push(BundlePiece {
            offset: at as u64,
            chunk: *chunk,
            slot: *slot,
            bytes: bytes.to_vec(),
        });
        at += 21 + len;
        rest = after;
    }
    Ok(out)
}

/// One export pass: cold tombstones of long-retention buckets from the cursor on, bundled.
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
    let (endpoint, target_bucket, s3, http) =
        target(node).ok_or("no export target and no epoch secret")?;
    drain_staged(node, &s3, &http, &mut out).await?;
    let cursor = client
        .query(
            "select max(exported_until) as t from cold_bundles where block_id = ?",
            args![block.id],
        )
        .await
        .map_err(|e| e.to_string())?
        .first()
        .and_then(|r: Row<'_>| r.opt_i64("t"))
        .unwrap_or(0);
    let since = export_since(cursor, all);
    let t = now();
    let day = ymd(t);
    let k = node.layout().k;
    let mut bundle = Bundle::new();
    let mut seq = 0u32;
    let mut done_cursor = cursor;
    let mut held: Option<i64> = None;
    // the last tombstone read in this call: rounds continue right after it (the overlap is for the
    // next call only)
    let mut after: Option<(i64, String, String, u64)> = None;
    for _round in 0..ROUNDS_PER_PASS {
        let page = {
            let db = node.sm.lock();
            match &after {
                None => db.cold_tombstones(&long, since, TOMBSTONES_PER_ROUND),
                Some((d, b, key, v)) => db.cold_tombstones_after(
                    &long,
                    *d,
                    Some((b.as_str(), key.as_str(), *v)),
                    TOMBSTONES_PER_ROUND,
                ),
            }
        };
        let tombstones: Vec<ColdTombstone> = page.map_err(|e| e.to_string())?;
        let full_page = tombstones.len() >= TOMBSTONES_PER_ROUND;
        'rows: for tomb in tombstones {
            if !out.buckets.contains(&tomb.bucket) {
                out.buckets.push(tomb.bucket.clone());
            }
            for c in &tomb.chunks {
                let mut got = 0usize;
                for (slot, loc) in c.pieces.iter().enumerate() {
                    let Some(loc) = loc else { continue };
                    let fetched = if slot as u32 == node.my_slot() {
                        node.store.get_piece(loc).await.map_err(|e| e.to_string())
                    } else {
                        match st.snap.node_by_slot(slot as u32).map(|n| n.id as u64) {
                            None => Err("no node in the slot".to_string()),
                            Some(p) => match node.cluster.get_piece(p, loc).await {
                                Ok(b) if blake3::hash(&b).as_bytes() == &loc.blake3 => Ok(b),
                                Ok(_) => Err("corrupt".to_string()),
                                Err(e) => Err(e.to_string()),
                            },
                        }
                    };
                    let data = match fetched {
                        Ok(d) => d,
                        Err(e) => {
                            out.skipped.push(format!(
                                "chunk {} in {}: slot {slot}: {e}",
                                azlin_proto::hex(&c.id),
                                tomb.bucket
                            ));
                            continue;
                        }
                    };
                    if bundle.body.len() + data.len() + 32 > BUNDLE_MAX && !bundle.index.is_empty()
                    {
                        flush(
                            node,
                            &s3,
                            &http,
                            &block,
                            &day,
                            t,
                            &mut seq,
                            &mut bundle,
                            &mut done_cursor,
                            held,
                            &endpoint,
                            &target_bucket,
                            &mut out,
                        )
                        .await?;
                    }
                    bundle.push(
                        (&tomb.bucket, &tomb.key, tomb.version),
                        &c.id,
                        slot as u8,
                        &data,
                    );
                    got += 1;
                }
                if got < k {
                    // not restorable from what went out: this tombstone and everything after it
                    // wait for the next pass (the cursor stops before it)
                    log::warn!(target: "azlin::cold_export", "cold export: chunk {} of a deleted object in {} has {got} of the {k} pieces it needs; held for the next pass", azlin_proto::hex(&c.id), tomb.bucket);
                    held = Some(tomb.deleted_at);
                    break 'rows;
                }
            }
            bundle.last_whole = Some(tomb.deleted_at);
            after = Some((tomb.deleted_at, tomb.bucket, tomb.key, tomb.version));
        }
        if held.is_some() || !full_page {
            break;
        }
    }
    flush(
        node,
        &s3,
        &http,
        &block,
        &day,
        t,
        &mut seq,
        &mut bundle,
        &mut done_cursor,
        held,
        &endpoint,
        &target_bucket,
        &mut out,
    )
    .await?;
    out.cursor = done_cursor;
    if !out.skipped.is_empty() {
        log::warn!(target: "azlin::cold_export", "cold export: {} piece(s) or bundle(s) skipped, the first: {}", out.skipped.len(), out.skipped.first().map(String::as_str).unwrap_or(""));
    }
    super::status::status_event(
        "cold_export",
        format!(
            "cold export: {} bundle(s), {} pieces, {} bytes to {endpoint}/{target_bucket}; cursor {}",
            out.bundles.len(),
            out.pieces,
            out.bytes,
            out.cursor
        ),
    );
    Ok(out)
}

/// Uploads the bundle (if it holds anything) and records it with its cursor; an upload that fails
/// stops the pass before the record, so the cursor stays where the last stored bundle left it.
#[allow(clippy::too_many_arguments)]
async fn flush(
    node: &Node,
    s3: &S3Client,
    http: &reqwest::Client,
    block: &azlin_proto::control::Block,
    day: &str,
    pass_start: i64,
    seq: &mut u32,
    bundle: &mut Bundle,
    done_cursor: &mut i64,
    held: Option<i64>,
    endpoint: &str,
    target_bucket: &str,
    out: &mut Outcome,
) -> Result<(), String> {
    if bundle.index.is_empty() {
        return Ok(());
    }
    let client = node.control.client().ok_or("no control plane")?;
    let full = std::mem::replace(bundle, Bundle::new());
    // the row that continues in the next bundle starts it whole again: carry its time forward
    bundle.last_whole = None;
    let key = bundle_key(&block.name, day, pass_start, *seq);
    *seq += 1;
    let idx_json = serde_json::to_vec(&full.index).map_err(|e| e.to_string())?;
    let (pieces, bytes) = (full.index.len(), full.body.len());
    upload(http, s3, &key, full.body, idx_json).await?;
    let cursor = bundle_cursor(*done_cursor, full.last_whole, held);
    let row = Stmt::new(
        "insert or replace into cold_bundles(block_id, day, object_key, target, bytes, pieces, exported_until, created_at, uploaded_at) values(?,?,?,?,?,?,?,?,?)",
        args![block.id, day.to_string(), key.clone(), format!("{endpoint}/{target_bucket}"), bytes as i64, pieces as i64, cursor, pass_start, now()],
    );
    client
        .execute_many(&[row])
        .await
        .map_err(|e| e.to_string())?;
    *done_cursor = cursor;
    out.bundles.push(key);
    out.pieces += pieces as u64;
    out.bytes += bytes as u64;
    Ok(())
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
        // A second pass the same day (a new leader, /admin/cold-export) must not write bundle
        // 0000 again.
        let a = bundle_key("b1", "2026-10-10", 1_800_000_000, 0);
        let b = bundle_key("b1", "2026-10-10", 1_800_000_100, 0);
        assert_ne!(a, b);
        assert_eq!(a, "cold/b1/2026-10-10/1800000000-0000.bundle");
        const {
            assert!(
                BUNDLE_MAX <= 32 * 1024 * 1024,
                "a bundle fits a 768 MB node's memory"
            )
        };
    }

    /// TESTREVIEW27 (coldexport.rs:516): nothing read the AZCB format back. Every piece a bundle
    /// holds reads back whole, at the offset its index names; a body cut short or not a bundle
    /// is an error.
    #[test]
    fn a_bundle_reads_back_every_piece_it_holds() {
        let mut b = Bundle::new();
        let pieces: Vec<([u8; 16], u8, Vec<u8>)> = (0..5u8)
            .map(|i| {
                let bytes: Vec<u8> = (0..(1000 + 37 * u32::from(i)))
                    .map(|n| (n as u8) ^ i)
                    .collect();
                ([i; 16], i % 3, bytes)
            })
            .collect();
        for (id, slot, bytes) in &pieces {
            b.push(("d-x", "k", 7), id, *slot, bytes);
        }
        b.push(("d-x", "empty", 8), &[9; 16], 1, &[]);
        let back = read_bundle(&b.body).expect("reads");
        assert_eq!(back.len(), 6);
        for ((id, slot, bytes), got) in pieces.iter().zip(&back) {
            assert_eq!((&got.chunk, got.slot, &got.bytes), (id, *slot, bytes));
        }
        assert!(back[5].bytes.is_empty());
        for (entry, got) in b.index.iter().zip(&back) {
            assert_eq!(entry.offset, got.offset, "the index points at the record");
            assert_eq!(entry.len as usize, got.bytes.len());
            assert_eq!(entry.chunk, azlin_proto::hex(&got.chunk));
        }
        assert!(
            read_bundle(&b.body[..b.body.len() - 1]).is_err(),
            "cut short"
        );
        assert!(read_bundle(b"ZZCB").is_err(), "not a bundle");
        assert_eq!(read_bundle(MAGIC).unwrap(), vec![], "an empty bundle");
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
