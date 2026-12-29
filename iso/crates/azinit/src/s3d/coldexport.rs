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
use azlin_proto::hrana::{HranaError, Row, Rows, Stmt};
use azlin_proto::outcome::Read;
use azlin_proto::raft::Locator;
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
pub const CURSOR_OVERLAP_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);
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
        cursor.saturating_sub(CURSOR_OVERLAP_SECS.to_i64()).max(0)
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

/// What a read of the staged bundles' keys found: the keys, or - `Absent` - a database that lacks
/// `cold_bundle_bodies` (or a column of it: the schema is behind this release, the one classifier
/// is [`HranaError::is_schema_gap`]), or a failure. `Absent` is no "nothing staged" (X-AR3-N6,
/// class A): bundles older releases staged and recorded are uploaded from that table, and an
/// export that went on without it would pass their cursor and never send them.
fn staged_keys(answer: Result<Rows, HranaError>) -> Read<Vec<String>> {
    match answer {
        Ok(rows) => Read::Found(rows.iter().map(|r: Row<'_>| r.str("object_key")).collect()),
        Err(e) if e.is_schema_gap() => Read::Absent,
        Err(e) => Read::Failed(e.to_string()),
    }
}

/// The keys of the bundles staged in `cold_bundle_bodies`. A table the database lacks stops the pass
/// and pages: the node says `schema_behind` (a paged kind; the job is tried again in
/// [`super::leader_jobs::RETRY_SECS`], an hour, so it says so once an hour while that lasts) and the
/// error is the pass's. Any other failure is an error, never "nothing staged" (K5, ARCH27 PATTERN
/// coldexport.rs:227: the export went on as if the staged bundles were uploaded).
async fn staged<H: azlin_proto::hrana::HttpPost>(
    client: &azlin_proto::hrana::Client<H>,
) -> Result<Vec<String>, String> {
    let read = client
        .query(
            "select object_key from cold_bundle_bodies limit 100",
            vec![],
        )
        .await;
    match staged_keys(read) {
        Read::Found(keys) => Ok(keys),
        Read::Absent => {
            crate::event!(
                log::Level::Error,
                "schema_behind",
                "the control database lacks a table or a column the cold export reads (cold_bundle_bodies): this leader's export waits, and bundles an earlier release staged are not uploaded, until `azctl schema apply` has brought the database to the schema of this release; it tries again in an hour"
            );
            Err("the staged bundles do not read: the control database lacks cold_bundle_bodies or a column of it (`azctl schema apply`)".to_string())
        }
        Read::Failed(why) => Err(format!("the staged bundles do not read: {why}")),
    }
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
    let keys = staged(client).await?;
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

type Fut<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// The `cold_bundles` row of one uploaded bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRow {
    pub block_id: i64,
    pub day: String,
    pub object_key: String,
    /// `endpoint/bucket` of the target.
    pub target: String,
    pub bytes: i64,
    pub pieces: i64,
    /// The cursor: the last tombstone the bundle holds whole.
    pub exported_until: i64,
    /// The pass start.
    pub created_at: i64,
}

/// What a pass reads and writes: meta.db, the block's pieces, the export target and the control
/// plane's `cold_bundles` (the node; tests use a stand-in).
pub trait ColdSource: Sync {
    /// Cold tombstones of `long` deleted after `since`, or after the tombstone `tie` names when it
    /// was deleted at `since`, in delete-time order.
    fn tombstones<'a>(
        &'a self,
        long: &'a [String],
        since: i64,
        tie: Option<(&'a str, &'a str, u64)>,
        limit: usize,
    ) -> Fut<'a, Result<Vec<ColdTombstone>, String>>;
    /// The piece in `slot` at `loc`, matching its hash.
    fn piece<'a>(&'a self, slot: u32, loc: &'a Locator) -> Fut<'a, Result<bytes::Bytes, String>>;
    /// Uploads a bundle and its index; `Err` when either is not stored.
    fn upload<'a>(
        &'a self,
        key: &'a str,
        body: Vec<u8>,
        index: Vec<u8>,
    ) -> Fut<'a, Result<(), String>>;
    /// `exported_until` of the block's newest bundle; 0 for none.
    fn cursor(&self, block_id: i64) -> Fut<'_, Result<i64, String>>;
    /// Records an uploaded bundle.
    fn record<'a>(&'a self, row: &'a BundleRow) -> Fut<'a, Result<(), String>>;
}

/// The node as a pass sees it: its snapshot, meta.db, store and cluster, the target's client.
struct Live<'a> {
    node: &'a Node,
    st: std::sync::Arc<super::control::Unsealed>,
    client: &'a crate::util::http::ControlClient,
    s3: &'a S3Client,
    http: &'a reqwest::Client,
}

impl ColdSource for Live<'_> {
    fn tombstones<'a>(
        &'a self,
        long: &'a [String],
        since: i64,
        tie: Option<(&'a str, &'a str, u64)>,
        limit: usize,
    ) -> Fut<'a, Result<Vec<ColdTombstone>, String>> {
        let long = long.to_vec();
        let tie = tie.map(|(b, k, v)| (b.to_string(), k.to_string(), v));
        Box::pin(async move {
            self.node
                .sm
                .read(move |db| {
                    let tie = tie.as_ref().map(|(b, k, v)| (b.as_str(), k.as_str(), *v));
                    db.cold_tombstones_after(&long, since, tie, limit)
                        .map_err(|e| e.to_string())
                })
                .await
        })
    }

    fn piece<'a>(&'a self, slot: u32, loc: &'a Locator) -> Fut<'a, Result<bytes::Bytes, String>> {
        Box::pin(async move {
            if slot == self.node.my_slot() {
                return self
                    .node
                    .store
                    .get_piece(loc)
                    .await
                    .map_err(|e| e.to_string());
            }
            let Some(peer) = self.st.snap.node_by_slot(slot).map(|n| n.id as u64) else {
                return Err("no node in the slot".to_string());
            };
            match self.node.cluster.get_piece(peer, loc).await {
                Ok(b) if blake3::hash(&b).as_bytes() == &loc.blake3 => Ok(b),
                Ok(_) => Err("corrupt".to_string()),
                Err(e) => Err(e.to_string()),
            }
        })
    }

    fn upload<'a>(
        &'a self,
        key: &'a str,
        body: Vec<u8>,
        index: Vec<u8>,
    ) -> Fut<'a, Result<(), String>> {
        Box::pin(upload(self.http, self.s3, key, body, index))
    }

    fn cursor(&self, block_id: i64) -> Fut<'_, Result<i64, String>> {
        Box::pin(async move {
            Ok::<i64, String>(
                self.client
                    .query(
                        "select max(exported_until) as t from cold_bundles where block_id = ?",
                        args![block_id],
                    )
                    .await
                    .map_err(|e| e.to_string())?
                    .first()
                    .and_then(|r: Row<'_>| r.opt_i64("t"))
                    .unwrap_or(0),
            )
        })
    }

    fn record<'a>(&'a self, r: &'a BundleRow) -> Fut<'a, Result<(), String>> {
        Box::pin(async move {
            let row = Stmt::new(
                "insert or replace into cold_bundles(block_id, day, object_key, target, bytes, pieces, exported_until, created_at, uploaded_at) values(?,?,?,?,?,?,?,?,?)",
                args![r.block_id, r.day.clone(), r.object_key.clone(), r.target.clone(), r.bytes, r.pieces, r.exported_until, r.created_at, now()],
            );
            self.client
                .execute_many(&[row])
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }
}

/// One pass's fixed inputs.
pub struct Pass<'a> {
    pub block_id: i64,
    pub block_name: &'a str,
    /// The long-retention buckets.
    pub long: &'a [String],
    /// Pieces a chunk needs to be restored.
    pub k: usize,
    /// `endpoint/bucket` of the target, as `cold_bundles` records it.
    pub target: String,
    /// The pass start: the bundles' keys and day.
    pub started: i64,
    /// From the start, not the cursor.
    pub all: bool,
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
        .filter(|b| b.retention_days.to_i64() >= LONG_RETENTION_DAYS && b.deleted_at.is_none())
        .map(|b| b.name.clone())
        .collect();
    let mut out = Outcome::default();
    if long.is_empty() {
        return Ok(out);
    }
    let (endpoint, target_bucket, s3, http) =
        target(node).ok_or("no export target and no epoch secret")?;
    drain_staged(node, &s3, &http, &mut out).await?;
    let live = Live {
        node,
        st,
        client,
        s3: &s3,
        http: &http,
    };
    let pass = Pass {
        block_id: block.id,
        block_name: &block.name,
        long: &long,
        k: node.layout().k,
        target: format!("{endpoint}/{target_bucket}"),
        started: now(),
        all,
    };
    run(&live, &pass, &mut out).await?;
    if !out.skipped.is_empty() {
        log::warn!(target: "azlin::cold_export", "cold export: {} piece(s) or bundle(s) skipped, the first: {}", out.skipped.len(), out.skipped.first().map(String::as_str).unwrap_or(""));
    }
    super::status::status_event(
        azlin_proto::events::EventKind::ColdExport,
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

/// The pass itself over `src`: reads every piece of the tombstones from the cursor on, uploads
/// full bundles, records each uploaded one with its cursor, and sets `out.cursor`.
pub async fn run<S: ColdSource>(src: &S, pass: &Pass<'_>, out: &mut Outcome) -> Result<(), String> {
    let cursor = src.cursor(pass.block_id).await?;
    let since = export_since(cursor, pass.all);
    let day = ymd(pass.started);
    let mut bundle = Bundle::new();
    let mut seq = 0u32;
    let mut done_cursor = cursor;
    let mut held: Option<i64> = None;
    // the last tombstone read in this call: rounds continue right after it (the overlap is for the
    // next call only)
    let mut after: Option<(i64, String, String, u64)> = None;
    for _round in 0..ROUNDS_PER_PASS {
        let page = match &after {
            None => {
                src.tombstones(pass.long, since, None, TOMBSTONES_PER_ROUND)
                    .await
            }
            Some((d, b, key, v)) => {
                src.tombstones(
                    pass.long,
                    *d,
                    Some((b.as_str(), key.as_str(), *v)),
                    TOMBSTONES_PER_ROUND,
                )
                .await
            }
        };
        let tombstones: Vec<ColdTombstone> = page?;
        let full_page = tombstones.len() >= TOMBSTONES_PER_ROUND;
        'rows: for tomb in tombstones {
            if !out.buckets.contains(&tomb.bucket) {
                out.buckets.push(tomb.bucket.clone());
            }
            for c in &tomb.chunks {
                let mut got = 0usize;
                for (slot, loc) in c.pieces.iter().enumerate() {
                    let Some(loc) = loc else { continue };
                    let data = match src.piece(slot as u32, loc).await {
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
                            src,
                            pass,
                            &day,
                            &mut seq,
                            &mut bundle,
                            &mut done_cursor,
                            held,
                            out,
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
                if got < pass.k {
                    // not restorable from what went out: this tombstone and everything after it
                    // wait for the next pass (the cursor stops before it)
                    log::warn!(target: "azlin::cold_export", "cold export: chunk {} of a deleted object in {} has {got} of the {} pieces it needs; held for the next pass", azlin_proto::hex(&c.id), tomb.bucket, pass.k);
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
        src,
        pass,
        &day,
        &mut seq,
        &mut bundle,
        &mut done_cursor,
        held,
        out,
    )
    .await?;
    out.cursor = done_cursor;
    Ok(())
}

/// Uploads the bundle (if it holds anything) and records it with its cursor; an upload that fails
/// stops the pass before the record, so the cursor stays where the last stored bundle left it.
#[allow(clippy::too_many_arguments)]
async fn flush<S: ColdSource>(
    src: &S,
    pass: &Pass<'_>,
    day: &str,
    seq: &mut u32,
    bundle: &mut Bundle,
    done_cursor: &mut i64,
    held: Option<i64>,
    out: &mut Outcome,
) -> Result<(), String> {
    if bundle.index.is_empty() {
        return Ok(());
    }
    let full = std::mem::replace(bundle, Bundle::new());
    // the row that continues in the next bundle starts it whole again: carry its time forward
    bundle.last_whole = None;
    let key = bundle_key(pass.block_name, day, pass.started, *seq);
    *seq += 1;
    let idx_json = serde_json::to_vec(&full.index).map_err(|e| e.to_string())?;
    let (pieces, bytes) = (full.index.len(), full.body.len());
    src.upload(&key, full.body, idx_json).await?;
    let cursor = bundle_cursor(*done_cursor, full.last_whole, held);
    let row = BundleRow {
        block_id: pass.block_id,
        day: day.to_string(),
        object_key: key.clone(),
        target: pass.target.clone(),
        bytes: bytes as i64,
        pieces: pieces as i64,
        exported_until: cursor,
        created_at: pass.started,
    };
    src.record(&row).await?;
    *done_cursor = cursor;
    out.bundles.push(key);
    out.pieces += pieces as u64;
    out.bytes += bytes as u64;
    Ok(())
}

/// Daily, from the leader, after the compaction.
pub async fn export_loop(node: std::sync::Arc<Node>) {
    const JOB: &str = "cold_export";
    const DAY: i64 = 86_400;
    loop {
        tokio::time::sleep(super::leader_jobs::look_every(&node.intervals())).await;
        let t = crate::util::now();
        if !node.jobs.due(JOB, DAY, t)
            || !node.raft.is_leader().await
            || node.draining.load(Ordering::Relaxed)
        {
            continue;
        }
        match export(&node, false).await {
            Ok(_) => node.jobs.ran(JOB, t),
            Err(e) => {
                log::warn!(target: "azlin::cold_export", "cold export: {e}");
                node.jobs.failed(JOB, DAY, t);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// K5 (ARCH27 PATTERN coldexport.rs:227): a staging table that does not read is an error of
    /// the export, never "nothing staged". Before the fix any error read as none and the run went on
    /// as if the staged bundles were uploaded. X-AR3-N6: a database that lacks the table - or a
    /// column of it - is `Absent`, which stops the pass and pages (the production path is
    /// `x_ar3_n6_a_cold_export_over_a_database_without_its_staging_table_stops_and_pages`).
    #[test]
    fn k5_a_staging_table_that_does_not_read_is_no_empty_one() {
        for gap in [
            "no such table: cold_bundle_bodies",
            "no such column: object_key",
        ] {
            let missing = HranaError::Stmt(gap.into(), "select object_key".into());
            assert_eq!(staged_keys(Err(missing)), Read::Absent, "{gap}");
        }
        assert_eq!(
            staged_keys(Ok(Rows::default())),
            Read::Found(Vec::new()),
            "a whole table with nothing staged"
        );
        for e in [
            HranaError::Transport("connection reset".into()),
            HranaError::Http(503, "unavailable".into()),
            HranaError::Stmt("database is locked".into(), "select object_key".into()),
        ] {
            assert!(
                staged_keys(Err(e)).is_failed(),
                "K5: a staging table that does not read reads as nothing staged"
            );
        }
    }

    /// X-AR3-N6 (class A, the arm of this file): the export drained the bundles older releases staged
    /// with `Ok(Vec::new())` when the table was not there, and went on: their cursor was passed and
    /// they were never sent. Through the function the pass calls first: over a database that lacks the
    /// table the pass stops with an error and the node says `schema_behind` (a paged kind); a column
    /// the same; the table back reads again (the failed answer was not kept as "none"); a database
    /// that is down is a failure and no page of the schema. On the old code the answer is
    /// `Ok([])` and no event: "a database without the table stops the drain: Ok([])".
    #[tokio::test]
    async fn x_ar3_n6_a_cold_export_over_a_database_without_its_staging_table_stops_and_pages() {
        use crate::util::http::control_double::{Control, Mode};
        let said = || -> Vec<crate::util::logging::Event> {
            crate::util::logging::tapped()
                .into_iter()
                .filter(|e| e.kind == "schema_behind")
                .collect()
        };
        let db = Control::new(Mode::LacksTable("cold_bundle_bodies"));
        let client = db.client(Some("t".into()));
        crate::util::logging::tap();
        let stopped = staged(&client)
            .await
            .expect_err("a database without the table stops the drain");
        assert!(
            stopped.contains("cold_bundle_bodies") && stopped.contains("azctl schema apply"),
            "{stopped}"
        );
        let told = said();
        assert_eq!(told.len(), 1, "told once per pass: {told:?}");
        assert!(told[0].message.contains("cold_bundle_bodies"), "{told:?}");
        db.set(Mode::LacksColumn("object_key"));
        crate::util::logging::tap();
        assert!(staged(&client).await.is_err(), "a column that is not there");
        assert_eq!(said().len(), 1);
        db.set(Mode::Down);
        crate::util::logging::tap();
        assert!(staged(&client).await.is_err(), "a 503 stops the drain too");
        assert!(said().is_empty(), "but it is no page of the schema");
        // the schema is applied between two passes: the same function reads, nothing staged
        db.set(Mode::Whole);
        assert_eq!(staged(&client).await, Ok(Vec::new()));
    }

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

    /// A stand-in node: a real meta.db, pieces by disk name (a disk in `down` answers an error),
    /// the uploads and the `cold_bundles` rows it was given.
    struct Stand {
        db: std::sync::Mutex<super::super::meta::db::MetaDb>,
        pieces: std::collections::HashMap<String, Vec<u8>>,
        down: std::sync::Mutex<Vec<String>>,
        uploads: std::sync::Mutex<Vec<(String, Vec<u8>, Vec<u8>)>>,
        rows: std::sync::Mutex<Vec<BundleRow>>,
        upload_fails: std::sync::atomic::AtomicBool,
    }

    impl ColdSource for Stand {
        fn tombstones<'a>(
            &'a self,
            long: &'a [String],
            since: i64,
            tie: Option<(&'a str, &'a str, u64)>,
            limit: usize,
        ) -> Fut<'a, Result<Vec<ColdTombstone>, String>> {
            let r = self
                .db
                .lock()
                .unwrap()
                .cold_tombstones_after(long, since, tie, limit)
                .map_err(|e| e.to_string());
            Box::pin(std::future::ready(r))
        }

        fn piece<'a>(
            &'a self,
            _slot: u32,
            loc: &'a Locator,
        ) -> Fut<'a, Result<bytes::Bytes, String>> {
            Box::pin(async move {
                if self.down.lock().unwrap().contains(&loc.disk) {
                    return Err::<bytes::Bytes, String>("disk down".to_string());
                }
                let Some(b) = self.pieces.get(&loc.disk) else {
                    return Err("no such piece".to_string());
                };
                if blake3::hash(b).as_bytes() != &loc.blake3 {
                    return Err("corrupt".to_string());
                }
                Ok(bytes::Bytes::from(b.clone()))
            })
        }

        fn upload<'a>(
            &'a self,
            key: &'a str,
            body: Vec<u8>,
            index: Vec<u8>,
        ) -> Fut<'a, Result<(), String>> {
            Box::pin(async move {
                if self.upload_fails.load(Ordering::Relaxed) {
                    return Err::<(), String>(format!("{key}: 503"));
                }
                self.uploads
                    .lock()
                    .unwrap()
                    .push((key.to_string(), body, index));
                Ok(())
            })
        }

        fn cursor(&self, block_id: i64) -> Fut<'_, Result<i64, String>> {
            let rows = self.rows.lock().unwrap();
            let c = rows
                .iter()
                .filter(|r| r.block_id == block_id)
                .map(|r| r.exported_until)
                .max()
                .unwrap_or(0);
            Box::pin(async move { Ok::<i64, String>(c) })
        }

        fn record<'a>(&'a self, row: &'a BundleRow) -> Fut<'a, Result<(), String>> {
            self.rows.lock().unwrap().push(row.clone());
            Box::pin(async { Ok::<(), String>(()) })
        }
    }

    /// TESTREVIEW27 (coldexport.rs:589): the pass itself never ran. It runs here over a real
    /// meta.db: every piece of an uploaded bundle is the piece meta.db's chunk names (its hash),
    /// a short bucket's tombstone never goes out, a chunk with fewer than k pieces read holds
    /// the cursor before its tombstone (and the next pass takes it), and an upload that fails
    /// records nothing.
    #[tokio::test]
    async fn the_pass_uploads_the_pieces_meta_db_names_and_holds_a_chunk_short_of_k() {
        use super::super::meta::db::MetaDb;
        use azlin_proto::raft::{ChunkRef, ObjectMeta, QuotaCheck, RaftRequest, StoredBytes};
        let mut db = MetaDb::open_memory().unwrap();
        let mut pieces = std::collections::HashMap::new();
        let mut index = 0u64;
        let mut apply = |db: &mut MetaDb, req: RaftRequest| {
            index += 1;
            let tx = db.conn.transaction().unwrap();
            MetaDb::apply(&tx, index, &req).unwrap();
            tx.commit().unwrap();
        };
        // (bucket, key, chunk id byte, pieces stored of 6, delete time)
        let objects = [
            ("long", "a", 1u8, 6usize, 100i64),
            ("short", "s", 2, 6, 150),
            ("long", "b", 3, 5, 200),
            ("long", "c", 4, 6, 300),
        ];
        for (bucket, key, id, stored, at) in objects {
            let locs = (0..6usize)
                .map(|slot| {
                    (slot < stored).then(|| {
                        let bytes = vec![id ^ (slot as u8) ^ 0x5a; 40 + slot];
                        let disk = format!("c{id}s{slot}");
                        let loc = Locator {
                            disk: disk.clone(),
                            volume: 1,
                            offset: 0,
                            len: bytes.len() as u32,
                            blake3: *blake3::hash(&bytes).as_bytes(),
                        };
                        pieces.insert(disk, bytes);
                        loc
                    })
                })
                .collect();
            let chunk = ChunkRef {
                id: [id; 16],
                len: 100,
                piece_len: 64,
                rot: 0,
                pieces: locs,
                blake3: [0; 32],
                epoch: 0,
            };
            let put = RaftRequest::Put {
                bucket: bucket.into(),
                key: key.into(),
                meta: ObjectMeta {
                    size: azlin_proto::units::ByteSize::new(100),
                    etag: format!("e{id}"),
                    chunks: vec![chunk],
                    ..Default::default()
                },
                if_match: None,
                if_none_match_any: false,
                quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
            };
            apply(&mut db, put);
            let del = RaftRequest::Delete {
                bucket: bucket.into(),
                key: key.into(),
                at,
                if_match: None,
            };
            apply(&mut db, del);
        }
        let ret = RaftRequest::Retention {
            at: 1000,
            uploads_before: 0,
            cold_before: 500,
            purge: vec![],
        };
        apply(&mut db, ret);
        let long = vec!["long".to_string()];
        // meta.db's own word on each chunk's pieces
        let named: std::collections::HashMap<[u8; 16], ChunkRef> = db
            .cold_tombstones(&long, 0, 10)
            .unwrap()
            .into_iter()
            .flat_map(|t| t.chunks)
            .map(|c| (c.id, c))
            .collect();
        assert_eq!(
            named.len(),
            3,
            "a, b and c are cold tombstones of the long bucket"
        );
        let stand = Stand {
            db: std::sync::Mutex::new(db),
            pieces,
            down: std::sync::Mutex::new(vec!["c3s0".into(), "c3s1".into()]),
            uploads: Default::default(),
            rows: Default::default(),
            upload_fails: Default::default(),
        };
        let started = 1_800_000_000;
        let pass = |started: i64, all: bool| Pass {
            block_id: 7,
            block_name: "blk",
            long: &long,
            k: 4,
            target: "https://cold.test/azlin-cold".into(),
            started,
            all,
        };
        // every piece read back is the one meta.db names for its chunk and slot
        let check = |body: &[u8], index: &[u8]| -> Vec<BundlePiece> {
            let back = read_bundle(body).expect("an AZCB bundle");
            let idx: Vec<serde_json::Value> = serde_json::from_slice(index).unwrap();
            assert_eq!(idx.len(), back.len(), "one index entry per piece");
            for (p, e) in back.iter().zip(&idx) {
                let loc = named[&p.chunk].pieces[usize::from(p.slot)]
                    .as_ref()
                    .expect("meta.db names a piece in that slot");
                assert_eq!(blake3::hash(&p.bytes).as_bytes(), &loc.blake3);
                assert_eq!(e["offset"], p.offset);
                assert_eq!(e["chunk"], azlin_proto::hex(&p.chunk));
                assert_eq!(e["bucket"], "long");
            }
            back
        };

        let mut out = Outcome::default();
        run(&stand, &pass(started, false), &mut out).await.unwrap();
        assert_eq!(out.cursor, 100, "held before b (200), past a (100)");
        assert_eq!(out.buckets, vec!["long".to_string()]);
        assert_eq!(out.skipped.len(), 2, "{:?}", out.skipped);
        assert!(out.skipped[0].contains("slot 0") && out.skipped[1].contains("slot 1"));
        {
            let up = stand.uploads.lock().unwrap();
            assert_eq!(up.len(), 1);
            assert_eq!(up[0].0, bundle_key("blk", &ymd(started), started, 0));
            let back = check(&up[0].1, &up[0].2);
            let of = |id: u8| back.iter().filter(|p| p.chunk == [id; 16]).count();
            assert_eq!(of(1), 6, "a whole");
            assert_eq!(of(2), 0, "the short bucket's tombstone never goes out");
            assert_eq!(of(4), 0, "nothing after the held tombstone");
            let rows = stand.rows.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(
                (
                    rows[0].exported_until,
                    rows[0].pieces as usize,
                    rows[0].bytes as usize
                ),
                (100, back.len(), up[0].1.len())
            );
            assert_eq!(rows[0].target, "https://cold.test/azlin-cold");
        }

        // the disks are back: the next pass reads from the cursor (an hour back) and takes b and c
        stand.down.lock().unwrap().clear();
        let mut out = Outcome::default();
        run(&stand, &pass(started + 60, false), &mut out)
            .await
            .unwrap();
        assert_eq!(out.cursor, 300);
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        {
            let up = stand.uploads.lock().unwrap();
            assert_eq!(up.len(), 2);
            let back = check(&up[1].1, &up[1].2);
            let of = |id: u8| back.iter().filter(|p| p.chunk == [id; 16]).count();
            assert_eq!((of(3), of(4)), (5, 6), "b's five stored pieces, c whole");
            assert_eq!(stand.rows.lock().unwrap()[1].exported_until, 300);
        }

        // an upload that fails records nothing: the cursor stays
        stand.upload_fails.store(true, Ordering::Relaxed);
        let mut out = Outcome::default();
        let e = run(&stand, &pass(started + 120, true), &mut out).await;
        assert!(e.is_err_and(|e| e.contains("503")));
        assert_eq!(stand.rows.lock().unwrap().len(), 2);
        assert!(out.bundles.is_empty());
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
