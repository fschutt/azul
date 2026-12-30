//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The off-site copy's findings that show without a node: the copier (`round` / `step`) and the
//! WebDAV client against an in-memory WebDAV server of this file's own (the one in
//! `offsite_tests.rs` is private to that module), and a copier source over an in-memory meta.db.
//! A restore needs a whole node (placed storage, Raft): R15 and R44 are process-mode chaos
//! scenarios (`azctl test chaos --store`, the review27 group).

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::raft::{ChunkRef, ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use bytes::Bytes;
use futures::StreamExt;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Request, Response, StatusCode};

use super::*;
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::sm::VerifiedSnapshot;

// ---- an in-memory WebDAV server that counts what it is sent ----------------------------------

/// RFC 4918 class 1 as the copier uses it (OPTIONS, PUT, MKCOL, GET with a Range, MOVE, DELETE,
/// PROPFIND at Depth 0 and 1), plus what these tests watch: every PUT per path, the bytes each
/// PUT path received so far, a status for the PUTs of one path, a slow body for one path.
#[derive(Default)]
struct Dav {
    files: BTreeMap<String, Vec<u8>>,
    dirs: BTreeSet<String>,
    /// PUT requests per path (counted once the body ended, whole or broken off).
    puts: BTreeMap<String, u64>,
    /// Bytes received per PUT path, counted as they arrive.
    received: BTreeMap<String, u64>,
    /// PUT paths whose request ended (whole or broken off).
    finished: BTreeSet<String>,
    /// A PUT to a path containing this answers that status (a provider's per-file refusal: 413
    /// above its file size limit, 403 for a path rule).
    refuse_put: Option<(String, u16)>,
    /// A PUT to a path containing this reads its body slowly (5 ms per frame).
    slow_put: Option<String>,
    /// A PUT to a path containing this keeps only the first half of its body and fails (500): a
    /// write torn by a server that died mid-PUT, kept by a target that keeps broken uploads.
    tear_put: Option<String>,
}

type Shared = Arc<Mutex<Dav>>;

fn parent(path: &str) -> String {
    let p = path.trim_end_matches('/');
    match p.rfind('/') {
        Some(i) => p[..=i].to_string(),
        None => "/".to_string(),
    }
}

async fn serve(dav: Shared, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().to_string();
    let destination = req
        .headers()
        .get("destination")
        .and_then(|v| v.to_str().ok())
        .and_then(|u| u.split_once("://").map(|(_, rest)| rest.to_string()))
        .and_then(|rest| rest.find('/').map(|i| rest[i..].to_string()));
    let range = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let depth = req
        .headers()
        .get("depth")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let slow = method == "PUT"
        && dav
            .lock()
            .unwrap()
            .slow_put
            .as_ref()
            .is_some_and(|s| path.contains(s.as_str()));
    // what arrived, even of a body that broke off: some WebDAV servers keep a broken upload
    let mut incoming = req.into_body();
    let mut got = Vec::new();
    while let Some(frame) = incoming.frame().await {
        match frame {
            Ok(f) => {
                if let Some(d) = f.data_ref() {
                    got.extend_from_slice(d);
                    if method == "PUT" {
                        *dav.lock()
                            .unwrap()
                            .received
                            .entry(path.clone())
                            .or_default() += d.len() as u64;
                    }
                }
            }
            Err(_) => break,
        }
        if slow {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    let mut d = dav.lock().unwrap();
    let reply = |st: StatusCode, b: Vec<u8>| {
        Ok(Response::builder()
            .status(st)
            .body(Full::new(Bytes::from(b)))
            .unwrap())
    };
    match method.as_str() {
        "OPTIONS" => Ok(Response::builder()
            .status(StatusCode::OK)
            .header("dav", "1, 2")
            .header(
                "allow",
                "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, PROPFIND, PROPPATCH, COPY, MOVE",
            )
            .body(Full::new(Bytes::new()))
            .unwrap()),
        "PUT" => {
            *d.puts.entry(path.clone()).or_default() += 1;
            d.finished.insert(path.clone());
            if let Some((part, status)) = d.refuse_put.clone() {
                if path.contains(part.as_str()) {
                    return reply(StatusCode::from_u16(status).unwrap(), vec![]);
                }
            }
            if d.tear_put
                .as_ref()
                .is_some_and(|t| path.contains(t.as_str()))
            {
                let half = got.len() / 2;
                got.truncate(half);
                d.files.insert(path, got);
                return reply(StatusCode::INTERNAL_SERVER_ERROR, vec![]);
            }
            let par = parent(&path);
            if par != "/" && !d.dirs.contains(&par) {
                return reply(StatusCode::CONFLICT, vec![]);
            }
            d.files.insert(path, got);
            reply(StatusCode::CREATED, vec![])
        }
        "MKCOL" => {
            let dir = format!("{}/", path.trim_end_matches('/'));
            let par = parent(&dir);
            if par != "/" && !d.dirs.contains(&par) {
                return reply(StatusCode::CONFLICT, vec![]);
            }
            if !d.dirs.insert(dir) {
                return reply(StatusCode::METHOD_NOT_ALLOWED, vec![]);
            }
            reply(StatusCode::CREATED, vec![])
        }
        "GET" => match d.files.get(&path) {
            None => reply(StatusCode::NOT_FOUND, vec![]),
            Some(f) => match range {
                Some(r) => {
                    let (a, b) = r.trim_start_matches("bytes=").split_once('-').unwrap();
                    let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                    let end = (b + 1).min(f.len());
                    reply(StatusCode::PARTIAL_CONTENT, f[a.min(end)..end].to_vec())
                }
                None => reply(StatusCode::OK, f.clone()),
            },
        },
        "MOVE" => match (d.files.remove(&path), destination) {
            (Some(f), Some(to)) => {
                let existed = d.files.insert(to, f).is_some();
                reply(
                    if existed {
                        StatusCode::NO_CONTENT
                    } else {
                        StatusCode::CREATED
                    },
                    vec![],
                )
            }
            (Some(f), None) => {
                d.files.insert(path, f);
                reply(StatusCode::BAD_REQUEST, vec![])
            }
            (None, _) => reply(StatusCode::NOT_FOUND, vec![]),
        },
        "DELETE" => {
            if d.files.remove(&path).is_some() {
                reply(StatusCode::NO_CONTENT, vec![])
            } else {
                reply(StatusCode::NOT_FOUND, vec![])
            }
        }
        "PROPFIND" => {
            let depth = depth.unwrap_or_else(|| "infinity".into());
            let dir = format!("{}/", path.trim_end_matches('/'));
            let own = if d.dirs.contains(&dir) {
                dir.clone()
            } else if d.files.contains_key(&path) {
                path.clone()
            } else {
                return reply(StatusCode::NOT_FOUND, vec![]);
            };
            let mut xml = String::from("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">");
            xml.push_str(&format!("<d:response><d:href>{own}</d:href></d:response>"));
            let kids: Vec<String> = d
                .files
                .keys()
                .chain(d.dirs.iter())
                .filter(|k| match depth.as_str() {
                    "0" => false,
                    "1" => parent(k) == dir,
                    _ => k.starts_with(&dir),
                })
                .filter(|k| **k != dir && own == dir)
                .cloned()
                .collect();
            for k in kids {
                xml.push_str(&format!("<d:response><d:href>{k}</d:href></d:response>"));
            }
            xml.push_str("</d:multistatus>");
            reply(StatusCode::MULTI_STATUS, xml.into_bytes())
        }
        _ => reply(StatusCode::METHOD_NOT_ALLOWED, vec![]),
    }
}

/// Starts the stand-in with a `/copy/` collection; returns the copy's base URL and the state.
async fn dav_server() -> (String, Shared) {
    let dav: Shared = Arc::new(Mutex::new(Dav::default()));
    dav.lock().unwrap().dirs.insert("/copy/".into());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = dav.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let d = shared.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| serve(d.clone(), req));
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    (format!("http://{addr}/copy/"), dav)
}

/// `[offsite] key` of these tests: the copy's metadata (sidecars, cursor, snapshots) is sealed
/// under it, as a production node.toml has it (M28).
const SEAL_KEY: [u8; 32] = [0x5e; 32];

/// The copier's client with node.toml's `[offsite]` as production has it: a key, so the copy's
/// metadata is sealed (M28); the objects' own bytes are not.
fn client(url: &str) -> DavClient {
    // reqwest's TLS stack needs the process's crypto provider, even for plain http
    crate::util::install_crypto_provider();
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url.into()),
        user: Some("u1".into()),
        password: Some("pw".into()),
        key: Some(azlin_proto::b64(&SEAL_KEY).into()),
        ..Default::default()
    };
    DavClient::new(
        &cfg,
        crate::util::http::build_client(std::time::Duration::from_secs(30)),
    )
    .unwrap()
}

/// The client of a node.toml without `[offsite] key` (an older release's): the copy's metadata
/// goes as it is.
fn plain_client(url: &str) -> DavClient {
    crate::util::install_crypto_provider();
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url.into()),
        user: Some("u1".into()),
        password: Some("pw".into()),
        ..Default::default()
    };
    DavClient::new(
        &cfg,
        crate::util::http::build_client(std::time::Duration::from_secs(30)),
    )
    .unwrap()
}

// ---- a copier source over an in-memory meta.db ------------------------------------------------

/// The committed versions in an in-memory meta.db, their bytes by version, a snapshot.
struct Mem {
    db: Mutex<MetaDb>,
    bytes: Mutex<BTreeMap<u64, Vec<u8>>>,
    snapshot: Mutex<Option<VerifiedSnapshot>>,
    index: Mutex<u64>,
    /// Versions whose bytes cannot be read now (a lost chunk): their stream breaks off.
    broken: Mutex<BTreeSet<u64>>,
}

impl Mem {
    fn new() -> Mem {
        Mem {
            db: Mutex::new(MetaDb::open_memory().unwrap()),
            bytes: Mutex::new(BTreeMap::new()),
            snapshot: Mutex::new(None),
            index: Mutex::new(0),
            broken: Mutex::new(BTreeSet::new()),
        }
    }

    fn apply(&self, req: RaftRequest) -> RaftResponse {
        let mut i = self.index.lock().unwrap();
        *i += 1;
        let mut db = self.db.lock().unwrap();
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, *i, &req).unwrap();
        tx.commit().unwrap();
        r
    }

    /// Writes `key` (bucket "b") with `body` at `at`; an older version of the key becomes
    /// deleted (overwritten) at `at`.
    fn put(&self, key: &str, body: &[u8], at: i64) -> u64 {
        let r = self.apply(RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(body.len() as u64),
                etag: "e".into(),
                created_at: at,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        });
        let RaftResponse::Written { version, .. } = r else {
            panic!("{r:?}")
        };
        self.bytes.lock().unwrap().insert(version, body.to_vec());
        version
    }

    /// The retention's tick at `at`: purges bucket "b"'s versions deleted before `before`
    /// (none when `before` is None) and cleans the purge log, as `retention_tick` proposes it.
    fn retention(&self, at: i64, before: Option<i64>) {
        self.apply(RaftRequest::Retention {
            at,
            uploads_before: 0,
            cold_before: 0,
            purge: before
                .map(|b| vec![("b".to_string(), b)])
                .unwrap_or_default(),
        });
    }
}

impl Source for Mem {
    fn trash(&self) -> crate::s3d::placed::Trash {
        crate::s3d::placed::Trash::always()
    }

    // these tests are about the copier's other rules; a purge leaves their copy at once
    async fn purge_policy(&self) -> (azlin_proto::units::Secs, bool) {
        (azlin_proto::units::Secs::ZERO, false)
    }

    async fn versions_after(
        &self,
        after: &VersionCursor,
        limit: usize,
    ) -> Result<Vec<VersionRow>, String> {
        self.db
            .lock()
            .unwrap()
            .versions_after(Some(after), limit)
            .map_err(|e| e.to_string())
    }

    async fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
        self.db
            .lock()
            .unwrap()
            .version(&row.bucket, &row.key, row.version)
            .map_err(|e| e.to_string())
    }

    async fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
        self.db
            .lock()
            .unwrap()
            .purges_after(seq, limit)
            .map_err(|e| e.to_string())
    }

    async fn snapshot(&self) -> Option<VerifiedSnapshot> {
        self.snapshot.lock().unwrap().clone()
    }

    fn read(&self, meta: &ObjectMeta) -> BodyStream {
        if self.broken.lock().unwrap().contains(&meta.version) {
            let half = Ok(Bytes::from_static(b"p"));
            let lost = Err(NodeError::Unavailable(
                "chunk x: 3 of 6 shards readable".into(),
            ));
            return Box::pin(futures::stream::iter(vec![half, lost]));
        }
        let b = self
            .bytes
            .lock()
            .unwrap()
            .get(&meta.version)
            .cloned()
            .unwrap_or_default();
        Box::pin(futures::stream::iter(vec![Ok(Bytes::from(b))]))
    }
}

/// Whether the copy holds `key`'s `version` (bucket "b").
async fn in_copy(c: &DavClient, key: &str, version: u64) -> bool {
    c.get(&object_path("b", key, version), None, ByteSize::mib(1))
        .await
        .unwrap()
        .is_some()
}

// ---- R13 ---------------------------------------------------------------------------------------

/// A month without purges empties `purges` (the 30-day cleanup), and SQLite numbers the next rows
/// from 1 again: the copier, whose `purge_seq` is the last rowid it applied, skipped that many new
/// purges, and their versions stayed at the provider forever. Every purged version must leave the
/// copy, whatever happened to the purge log's numbering. Here the copier runs through the quiet
/// month; since 5ef50fe0 the new purges are numbered past its `purge_seq` anyway, so the copier's
/// half (73fdbb06) is [`r13_copier_resets_when_its_cursors_row_is_gone`]'s;
/// [`r13_purges_after_a_quiet_month_the_copier_missed_all_reach_the_copy`] is the case only a
/// sequence that never restarts catches.
#[tokio::test]
async fn r13_purges_after_a_quiet_month_all_reach_the_copy() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    // three overwritten versions, purged and dropped from the copy: the copier's purge_seq is 3
    for k in ["p0", "p1", "p2"] {
        src.put(k, b"old", 100);
        src.put(k, b"new", 101);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.retention(1_000, Some(900));
    let done = round(&src, &c, &mut st, 1_001).await.unwrap();
    assert_eq!(done.purged, 3, "the setup: three purges applied ({done:?})");
    // a quiet month: the retention's tick purges nothing and cleans the log, which empties it
    let month = 1_000 + 31 * 86_400;
    src.retention(month, None);
    round(&src, &c, &mut st, month + 1).await.unwrap();
    // five versions overwritten, copied, then purged
    let t = month + 100;
    let mut old = Vec::new();
    for i in 0..5 {
        let key = format!("q{i}");
        old.push((key.clone(), src.put(&key, b"old", t)));
        src.put(&key, b"new", t + 1);
    }
    round(&src, &c, &mut st, t + 10).await.unwrap();
    for (key, v) in &old {
        assert!(
            in_copy(&c, key, *v).await,
            "the setup: {key} v{v} is in the copy"
        );
    }
    src.retention(t + 1_000, Some(t + 500));
    round(&src, &c, &mut st, t + 1_001).await.unwrap();
    let mut left = Vec::new();
    for (key, v) in &old {
        if in_copy(&c, key, *v).await {
            left.push(format!("{key} v{v}"));
        }
    }
    assert!(
        left.is_empty(),
        "R13: {} of 5 purged versions stay in the off-site copy after a quiet month (the purge \
         log's rowids restarted below the copier's purge_seq {}): {left:?}",
        left.len(),
        st.purge_seq
    );
}

/// R13 with the copier down while the log empties and the next purges come (REVIEW27: "a copier
/// down"): when it comes back, the new rows numbered from 1 again run past its `purge_seq`, so the
/// rows above it look new and the ones below are skipped; nothing tells it the numbering
/// restarted. Only a purge sequence that never restarts or renumbers (META27's schema half)
/// brings every purged version out of the copy.
#[tokio::test]
async fn r13_purges_after_a_quiet_month_the_copier_missed_all_reach_the_copy() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    // three overwritten versions, purged and dropped from the copy: the copier's purge_seq is 3
    for k in ["p0", "p1", "p2"] {
        src.put(k, b"old", 100);
        src.put(k, b"new", 101);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.retention(1_000, Some(900));
    let done = round(&src, &c, &mut st, 1_001).await.unwrap();
    assert_eq!(done.purged, 3, "the setup: three purges applied ({done:?})");
    // five versions overwritten and copied
    let mut old = Vec::new();
    for i in 0..5 {
        let key = format!("q{i}");
        old.push((key.clone(), src.put(&key, b"old", 2_000)));
        src.put(&key, b"new", 2_001);
    }
    round(&src, &c, &mut st, 2_100).await.unwrap();
    for (key, v) in &old {
        assert!(
            in_copy(&c, key, *v).await,
            "the setup: {key} v{v} is in the copy"
        );
    }
    // the copier is down: a quiet month empties the log, then the five versions are purged
    let month = 2_000 + 31 * 86_400;
    src.retention(month, None);
    src.retention(month + 100, Some(month));
    // it comes back
    round(&src, &c, &mut st, month + 200).await.unwrap();
    round(&src, &c, &mut st, month + 300).await.unwrap();
    let mut left = Vec::new();
    for (key, v) in &old {
        if in_copy(&c, key, *v).await {
            left.push(format!("{key} v{v}"));
        }
    }
    assert!(
        left.is_empty(),
        "R13: {} of 5 purged versions stay in the off-site copy: the purge log numbered them from \
         1 again while the copier was down, below its purge_seq {}: {left:?}",
        left.len(),
        st.purge_seq
    );
}

/// A copier source whose purge log is the test's own: the versions are a [`Mem`]'s, the purge
/// rows numbered as the test says, so they can start again at 1 as a rowid table's do once
/// emptied (a meta.db from before the purge sequence, 5ef50fe0, or one a VACUUM renumbered).
struct Renumbered {
    mem: Mem,
    log: Mutex<Vec<PurgeRow>>,
}

impl Renumbered {
    /// The log now holds the versions `purged` (bucket "b"), numbered from `first` up.
    fn set_log(&self, first: i64, purged: &[(String, u64)]) {
        *self.log.lock().unwrap() = purged
            .iter()
            .zip(first..)
            .map(|((key, version), seq)| PurgeRow {
                seq,
                bucket: "b".into(),
                key: key.clone(),
                version: *version,
                at: 0,
            })
            .collect();
    }
}

impl Source for Renumbered {
    fn trash(&self) -> crate::s3d::placed::Trash {
        self.mem.trash()
    }

    async fn versions_after(
        &self,
        after: &VersionCursor,
        limit: usize,
    ) -> Result<Vec<VersionRow>, String> {
        self.mem.versions_after(after, limit).await
    }

    async fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
        self.mem.version(row).await
    }

    async fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
        Ok(self
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.seq > seq)
            .take(limit)
            .cloned()
            .collect())
    }

    // these tests pin the purge log's numbering, not the grace: their purges leave at once
    async fn purge_policy(&self) -> (azlin_proto::units::Secs, bool) {
        self.mem.purge_policy().await
    }

    async fn snapshot(&self) -> Option<VerifiedSnapshot> {
        None
    }

    fn read(&self, meta: &ObjectMeta) -> BodyStream {
        self.mem.read(meta)
    }
}

/// R13, the copier's half alone (73fdbb06): the purge log numbers its rows from 1 again below the
/// copier's `purge_seq` (a meta.db from before the purge sequence). The copier runs through the
/// quiet month, finds its cursor's own row gone and reads the log from its start again, so the
/// purges numbered from 1 reach the copy. Without the reset it skips the first `purge_seq` of
/// them for good. [`r13_purges_after_a_quiet_month_all_reach_the_copy`] runs on a meta.db whose
/// sequence never restarts (5ef50fe0), so it passes without this half.
#[tokio::test]
async fn r13_copier_resets_when_its_cursors_row_is_gone() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Renumbered {
        mem: Mem::new(),
        log: Mutex::new(Vec::new()),
    };
    // three overwritten versions, copied, purged as 1..3: the copier's purge_seq is 3
    let mut first = Vec::new();
    for k in ["p0", "p1", "p2"] {
        first.push((k.to_string(), src.mem.put(k, b"old", 100)));
        src.mem.put(k, b"new", 101);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    for (key, v) in &first {
        assert!(
            in_copy(&c, key, *v).await,
            "the setup: {key} v{v} is in the copy"
        );
    }
    src.set_log(1, &first);
    let done = round(&src, &c, &mut st, 1_001).await.unwrap();
    assert_eq!(
        (done.purged, st.purge_seq),
        (3, 3),
        "the setup: three purges applied ({done:?})"
    );
    // a quiet month empties the log; the copier runs through it
    src.log.lock().unwrap().clear();
    let month = 1_000 + 31 * 86_400;
    round(&src, &c, &mut st, month).await.unwrap();
    // five versions overwritten, copied, then purged: the log numbers them from 1 again
    let t = month + 100;
    let mut old = Vec::new();
    for i in 0..5 {
        let key = format!("q{i}");
        old.push((key.clone(), src.mem.put(&key, b"old", t)));
        src.mem.put(&key, b"new", t + 1);
    }
    round(&src, &c, &mut st, t + 10).await.unwrap();
    for (key, v) in &old {
        assert!(
            in_copy(&c, key, *v).await,
            "the setup: {key} v{v} is in the copy"
        );
    }
    src.set_log(1, &old);
    let done = round(&src, &c, &mut st, t + 1_001).await.unwrap();
    let mut left = Vec::new();
    for (key, v) in &old {
        if in_copy(&c, key, *v).await {
            left.push(format!("{key} v{v}"));
        }
    }
    assert!(
        left.is_empty() && done.purged == 5,
        "R13: {} of 5 purges numbered from 1 again were applied, {} purged versions stay in the \
         off-site copy (the copier kept purge_seq past the emptied log): {left:?}",
        done.purged,
        left.len()
    );
}

// ---- R16 ---------------------------------------------------------------------------------------

/// Whether every `meta/snap-*.db` in the copy is whole: it opens (sealed under [`SEAL_KEY`] for
/// its place, M28), its `.json` is there and opens, and the snapshot's BLAKE3 is the one the
/// `.json` names. A restore takes the newest `snap-*.db` it lists.
fn torn_snapshots(dav: &Shared) -> Vec<String> {
    let d = dav.lock().unwrap();
    let mut bad = Vec::new();
    for (path, bytes) in d.files.iter() {
        let name = path.rsplit('/').next().unwrap_or_default();
        if !(path.starts_with("/copy/meta/") && name.starts_with("snap-") && name.ends_with(".db"))
        {
            continue;
        }
        // the places the files are sealed for: their paths below the group directory
        let at = path.trim_start_matches("/copy/");
        let side = format!("{}.json", path.trim_end_matches(".db"));
        let side_at = side.trim_start_matches("/copy/");
        let plain = match seal::open(Some(&SEAL_KEY), at, bytes, seal::PlainFiles::Refuse) {
            Ok(p) => p,
            Err(e) => {
                bad.push(format!(
                    "{path}: {} bytes that do not open: {e}",
                    bytes.len()
                ));
                continue;
            }
        };
        let named = d
            .files
            .get(&side)
            .and_then(|j| seal::open(Some(&SEAL_KEY), side_at, j, seal::PlainFiles::Refuse).ok())
            .and_then(|j| serde_json::from_slice::<serde_json::Value>(&j).ok())
            .and_then(|v| v.get("blake3").and_then(|h| h.as_str()).map(String::from));
        let actual = azlin_proto::hex(blake3::hash(&plain).as_bytes());
        match named {
            Some(h) if h == actual => {}
            Some(_) => bad.push(format!("{path}: {} bytes, not its BLAKE3", bytes.len())),
            None => bad.push(format!("{path}: {} bytes, no {side}", bytes.len())),
        }
    }
    bad
}

/// The server dies while it uploads its hourly snapshot: the target keeps what the PUT sent.
/// The snapshot is streamed straight to `meta/snap-N.db` (no `.part` + MOVE, its `.json` after
/// it), so the copy's newest snapshot is now a torn one, and a restore, which takes the newest
/// `snap-*.db` unchecked, fails on it ("malformed") and aborts. The copy must never list a
/// snapshot that is not whole.
#[tokio::test]
async fn r16_a_snapshot_upload_cut_off_leaves_no_torn_snapshot_in_the_copy() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let src = Arc::new(Mem::new());
    src.put("a", b"one", 100);
    // an older snapshot, uploaded whole
    let older = dir.path().join("snap-5.db");
    let older_bytes: Vec<u8> = (0..(1u32 << 18)).flat_map(|i| i.to_le_bytes()).collect();
    std::fs::write(&older, &older_bytes).unwrap();
    *src.snapshot.lock().unwrap() = Some(VerifiedSnapshot {
        path: older,
        index: Some(5),
        blake3: azlin_proto::hex(blake3::hash(&older_bytes).as_bytes()),
        cut_at: None,
    });
    let mut st = CopyState::default();
    round(&*src, &client(&url), &mut st, 1_000).await.unwrap();
    assert_eq!(
        st.snapshot_index,
        Some(5),
        "the setup: snapshot 5 in the copy"
    );
    assert!(
        torn_snapshots(&dav).is_empty(),
        "{:?}",
        torn_snapshots(&dav)
    );
    // the next hour's snapshot, 16 MiB, read slowly by the target
    let newer = dir.path().join("snap-9.db");
    let newer_bytes: Vec<u8> = (0..(1u32 << 22))
        .flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes())
        .collect();
    std::fs::write(&newer, &newer_bytes).unwrap();
    *src.snapshot.lock().unwrap() = Some(VerifiedSnapshot {
        path: newer,
        index: Some(9),
        blake3: azlin_proto::hex(blake3::hash(&newer_bytes).as_bytes()),
        cut_at: None,
    });
    let nine = snapshot_path(9);
    dav.lock().unwrap().slow_put = Some(nine.clone());
    let task = {
        let src = src.clone();
        let c = client(&url);
        let mut st = st.clone();
        tokio::spawn(async move { round(&*src, &c, &mut st, 4_600).await })
    };
    // the server dies once the upload is under way
    let started = |d: &Shared| {
        d.lock()
            .unwrap()
            .received
            .iter()
            .any(|(p, n)| p.contains(nine.as_str()) && *n > 0)
    };
    // (the snapshot is sealed into a file beside it first: seconds in a debug build)
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    while !started(&dav) {
        assert!(
            std::time::Instant::now() < deadline,
            "the setup: the snapshot upload never started"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    task.abort();
    let _ = task.await;
    // the target ends the broken-off PUT and keeps what it got
    let ended = |d: &Shared| {
        d.lock()
            .unwrap()
            .finished
            .iter()
            .any(|p| p.contains(nine.as_str()))
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !ended(&dav) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(ended(&dav), "the setup: the target never ended the PUT");
    let torn = torn_snapshots(&dav);
    assert!(
        torn.is_empty(),
        "R16: a snapshot upload cut off by the server's death left a snapshot in the copy that \
         is not whole (a restore takes the newest snap-*.db unchecked and aborts on it): {torn:?}"
    );
    // and a torn newest snapshot the copy holds anyway (one an older release left, or damage at
    // the provider: no .json beside it) is passed over: the restore takes the newest that checks
    dav.lock().unwrap().files.insert(
        format!("/copy/{nine}"),
        newer_bytes.get(..1 << 20).unwrap().to_vec(),
    );
    let local = dir.path().join("restore-snapshot.db");
    let taken = newest_good_snapshot(&client(&url), &local).await;
    assert_eq!(
        taken,
        Ok(Some(5)),
        "R16: the restore does not fall back to the newest snapshot that checks"
    );
}

/// The newest snapshot's `.json` is there, but its bytes are not the ones it names (damage at the
/// provider): restored from, it is a metadata state nobody snapshotted (REVIEW27: live versions
/// look purged). The restore must check the bytes against the `.json` and take the older one. The
/// client has no `[offsite] key`, so the flipped byte is caught by the BLAKE3 alone, not by a seal
/// that does not open.
#[tokio::test]
async fn r16_a_snapshot_whose_bytes_do_not_match_its_json_is_passed_over() {
    let (url, dav) = dav_server().await;
    let c = plain_client(&url);
    let dir = tempfile::tempdir().unwrap();
    let src = Mem::new();
    src.put("a", b"one", 100);
    let snapshot = |index: u64, bytes: &[u8]| {
        let path = dir.path().join(format!("snap-{index}.db"));
        std::fs::write(&path, bytes).unwrap();
        VerifiedSnapshot {
            path,
            index: Some(index),
            blake3: azlin_proto::hex(blake3::hash(bytes).as_bytes()),
            cut_at: None,
        }
    };
    // two snapshots, uploaded whole with their .json
    let older: Vec<u8> = (0..(1u32 << 18)).flat_map(|i| i.to_le_bytes()).collect();
    let newer: Vec<u8> = (0..(1u32 << 18))
        .flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes())
        .collect();
    let mut st = CopyState::default();
    *src.snapshot.lock().unwrap() = Some(snapshot(5, &older));
    round(&src, &c, &mut st, 1_000).await.unwrap();
    *src.snapshot.lock().unwrap() = Some(snapshot(9, &newer));
    round(&src, &c, &mut st, 4_600).await.unwrap();
    assert_eq!(
        st.snapshot_index,
        Some(9),
        "the setup: snapshot 9 in the copy"
    );
    let taken = newest_good_snapshot(&c, &dir.path().join("restore-whole.db")).await;
    assert_eq!(
        taken,
        Ok(Some(9)),
        "the setup: snapshot 9 checks while whole"
    );
    // one byte of snapshot 9 flips at the provider; its .json stays
    {
        let mut d = dav.lock().unwrap();
        let side = format!("/copy/{}", sidecar_path(&snapshot_path(9)));
        assert!(
            d.files.contains_key(&side),
            "the setup: {side} is in the copy"
        );
        let f = d
            .files
            .get_mut(&format!("/copy/{}", snapshot_path(9)))
            .expect("the setup: snapshot 9 in the copy");
        let mid = f.len() / 2;
        *f.get_mut(mid).unwrap() ^= 0x01;
    }
    let taken = newest_good_snapshot(&c, &dir.path().join("restore-damaged.db")).await;
    assert_eq!(
        taken,
        Ok(Some(5)),
        "R16: the restore takes a snapshot whose bytes are not the ones its .json names"
    );
}

// ---- R17 ---------------------------------------------------------------------------------------

/// The target refuses one version for good (413 above the provider's file size limit): the
/// round returns at that version every time and its cursor never passes it, so nothing written
/// after it is ever copied. After repeated refusals the version must be set aside (and listed),
/// and the copy go on.
#[tokio::test]
async fn r17_a_version_the_target_refuses_is_set_aside_and_later_ones_copy() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("ka", b"aaa", 100);
    let vb = src.put("kb", b"bbb", 101);
    let vc = src.put("kc", b"ccc", 102);
    dav.lock().unwrap().refuse_put = Some((object_path("b", "kb", vb), 413));
    let mut st = CopyState::default();
    // two hours of rounds, ten minutes apart
    for i in 0..12i64 {
        let _ = step(&src, &c, &mut st, 50, 200 + i * 600).await;
    }
    assert!(
        in_copy(&c, "kc", vc).await,
        "R17: the version written after the refused one never reached the copy after 12 rounds \
         (cursor {:?}, last error {:?})",
        st.cursor,
        st.last_error
    );
    let listed = serde_json::to_string(&st).unwrap();
    assert!(
        listed.contains("\"kb\""),
        "R17: the refused version is not listed as set aside: {listed}"
    );
}

// ---- R18 ---------------------------------------------------------------------------------------

/// A version that cannot be read here (a chunk lost before it was copied) is set aside, and
/// every round (5 s apart when idle) reads it from offset 0 and uploads its bytes up to the bad
/// chunk again, forever: a 5 GB object lost at 3 GB costs 3 GB of reads and egress every 5 s.
/// The retries must back off: over 100 s of rounds it is tried at most twice.
#[tokio::test]
async fn r18_a_set_aside_version_is_not_uploaded_again_every_round() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("ka", b"one", 100);
    let bad = src.put("kb", b"two", 101);
    src.broken.lock().unwrap().insert(bad);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(st.unreadable.len(), 1, "the setup: kb is set aside");
    for i in 1..=20i64 {
        step(&src, &c, &mut st, 50, 200 + 5 * i).await.unwrap();
    }
    let prefix = format!("/copy/{}", object_path("b", "kb", bad));
    let (attempts, bytes) = {
        let d = dav.lock().unwrap();
        let attempts: u64 = d
            .puts
            .iter()
            .filter(|(p, _)| p.starts_with(&prefix))
            .map(|(_, n)| *n)
            .sum();
        let bytes: u64 = d
            .received
            .iter()
            .filter(|(p, _)| p.starts_with(&prefix))
            .map(|(_, n)| *n)
            .sum();
        (attempts, bytes)
    };
    assert!(
        attempts <= 2,
        "R18: the set-aside version was uploaded {attempts} times ({bytes} bytes) in 21 rounds \
         over 100 s: it is read and sent again every round"
    );
}

// ---- R41 ---------------------------------------------------------------------------------------

/// A target that answers every request with a 207 whose body is `mib` MiB of filler, streamed;
/// returns its base URL and the bytes the body handed to the connection so far.
async fn huge_listing_server(mib: u64) -> (String, Arc<AtomicU64>) {
    let pulled = Arc::new(AtomicU64::new(0));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let p = pulled.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let p = p.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let p = p.clone();
                    async move {
                        let _ = req.into_body().collect().await;
                        let piece = Bytes::from(vec![b' '; 1 << 20]);
                        let body = futures::stream::iter(0..mib).map(move |_| {
                            p.fetch_add(1 << 20, Ordering::Relaxed);
                            Ok::<_, Infallible>(Frame::data(piece.clone()))
                        });
                        Ok::<_, Infallible>(
                            Response::builder()
                                .status(StatusCode::MULTI_STATUS)
                                .body(StreamBody::new(body))
                                .unwrap(),
                        )
                    }
                });
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    (format!("http://{addr}/copy/"), pulled)
}

/// A broken or hostile target answers a PROPFIND with gigabytes: the listing is read whole
/// (`resp.bytes()`) before its 64 MiB cap is checked, so the leader holds it all in memory. The
/// read must stop at the cap.
#[tokio::test]
async fn r41_a_huge_listing_is_cut_off_at_its_cap() {
    let (url, pulled) = huge_listing_server(192).await;
    let c = client(&url);
    let listed = c.list("objects/").await;
    assert!(listed.is_err(), "a 192 MiB listing is refused");
    let read = pulled.load(Ordering::Relaxed);
    assert!(
        read < 128 << 20,
        "R41: {} MiB of a PROPFIND answer were taken before the listing was refused (its cap is \
         64 MiB): it is read whole, then checked",
        read >> 20
    );
}

// ---- R42 ---------------------------------------------------------------------------------------

/// A source with one version: its metadata as given, its bytes.
struct OneVersion {
    row: VersionRow,
    meta: ObjectMeta,
    body: Vec<u8>,
}

impl Source for OneVersion {
    fn trash(&self) -> crate::s3d::placed::Trash {
        crate::s3d::placed::Trash::always()
    }

    async fn versions_after(
        &self,
        after: &VersionCursor,
        _limit: usize,
    ) -> Result<Vec<VersionRow>, String> {
        Ok(if after.version < self.row.version {
            vec![self.row.clone()]
        } else {
            Vec::new()
        })
    }

    async fn version(&self, _row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
        Ok(Some(self.meta.clone()))
    }

    async fn purges_after(&self, _seq: i64, _limit: usize) -> Result<Vec<PurgeRow>, String> {
        Ok(Vec::new())
    }

    async fn snapshot(&self) -> Option<VerifiedSnapshot> {
        None
    }

    fn read(&self, _meta: &ObjectMeta) -> BodyStream {
        Box::pin(futures::stream::iter(vec![Ok(Bytes::from(
            self.body.clone(),
        ))]))
    }
}

/// Whether `v` holds `h` anywhere: as hex (either case), as standard base64, or as an array of
/// its bytes.
fn holds_hash(v: &serde_json::Value, h: &[u8]) -> bool {
    use base64::Engine;
    match v {
        serde_json::Value::String(s) => {
            s.eq_ignore_ascii_case(&azlin_proto::hex(h))
                || *s == base64::engine::general_purpose::STANDARD.encode(h)
        }
        serde_json::Value::Array(a) => {
            let bytes: Option<Vec<u8>> = a
                .iter()
                .map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect();
            bytes.as_deref() == Some(h) || a.iter().any(|x| holds_hash(x, h))
        }
        serde_json::Value::Object(m) => m.values().any(|x| holds_hash(x, h)),
        _ => false,
    }
}

/// A multipart object's ETag (`<md5 of the parts' md5s>-N`) says nothing a restore can check its
/// bytes against, and the sidecar carries no hash: the restore skips the check for an ETag with
/// a `-`, so damage at the provider is restored silently and reported as success. The copy must
/// carry a hash of a multipart version's bytes (each chunk's BLAKE3, or one over the whole
/// object) for the restore to check. (The restore's own check needs a whole node; this is the
/// half the copier writes.)
#[tokio::test]
async fn r42_the_copy_of_a_multipart_object_carries_a_hash_to_check_it_by() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let body: Vec<u8> = (0..10_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let (first, second) = body.split_at(20_000);
    let chunks = vec![
        ChunkRef::placed([1; 16], 20_000, *blake3::hash(first).as_bytes(), 1),
        ChunkRef::placed([2; 16], 20_000, *blake3::hash(second).as_bytes(), 1),
    ];
    let src = OneVersion {
        row: VersionRow {
            bucket: "b".into(),
            key: "big".into(),
            version: 7,
            size: body.len() as u64,
            created_at: 100,
            deleted_at: None,
        },
        meta: ObjectMeta {
            version: 7,
            size: azlin_proto::units::ByteSize::new(body.len() as u64),
            // two parts: the MD5 of their MD5s, which the bytes alone cannot be checked against
            etag: "0123456789abcdef0123456789abcdef-2".into(),
            created_at: 100,
            chunks: chunks.clone(),
            ..Default::default()
        },
        body: body.clone(),
    };
    let mut st = CopyState::default();
    let done = round(&src, &c, &mut st, 200).await.unwrap();
    assert_eq!(done.objects, 1, "the setup: the version is copied");
    // the sidecar as a restore reads it: opened under the key (M28)
    let raw = c
        .get_meta(&sidecar_path(&object_path("b", "big", 7)), ByteSize::mib(1))
        .await
        .unwrap()
        .expect("the sidecar is in the copy");
    let side: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let mut md5 = crate::util::Md5::default();
    md5.update(&body);
    let whole =
        holds_hash(&side, blake3::hash(&body).as_bytes()) || holds_hash(&side, &md5.finish());
    let per_chunk = chunks.iter().all(|ch| holds_hash(&side, &ch.blake3));
    assert!(
        whole || per_chunk,
        "R42: the copy of a multipart object holds nothing to check its bytes against (a restore \
         restores provider-side damage silently): sidecar {side}"
    );
}

// ---- R43 ---------------------------------------------------------------------------------------

/// The cursor was written in place (a PUT of `cursor.json`): a server that died mid-PUT left it
/// torn, `load_remote_state` failed, and a leader without local state (a new leader, a replaced
/// server) failed `open_group` on every round, so the copy stood still for good. Now (fb27c028)
/// a write that breaks off leaves the last whole cursor in place, and a torn one an older release
/// left (written in place, before `[offsite] key`) starts the copy over instead of stopping it.
/// (A sealed cursor that does not open stays an error: a wrong key is the operator's to fix.)
#[tokio::test]
async fn r43_a_torn_cursor_in_the_copy_does_not_stop_the_copier() {
    // today's release: the cursor's write breaks off half way, the target keeps what it got
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let whole = st.cursor.clone();
    let vb = src.put("b", b"two", 300);
    dav.lock().unwrap().tear_put = Some(CURSOR.to_string());
    let torn = round(&src, &c, &mut st, 400).await;
    assert!(torn.is_err(), "the setup: the cursor's write broke off");
    dav.lock().unwrap().tear_put = None;
    // a leader without local state opens the group from the copy
    let mut g = match open_group(&src, &c, None).await {
        Ok(Some(g)) => g,
        Ok(None) => panic!("R43: no group opened though versions exist"),
        Err(e) => panic!("R43: a cursor write that broke off stops the copier for good: {e}"),
    };
    assert_eq!(
        g.state.cursor, whole,
        "R43: the copy's cursor is not the last one written whole"
    );
    let next = round(&src, &g.dav, &mut g.state, 500).await;
    assert!(
        next.is_ok(),
        "R43: the round after a torn cursor write fails: {next:?}"
    );
    assert!(
        in_copy(&c, "b", vb).await,
        "R43: the version written after the torn cursor write is not in the copy"
    );

    // an older release's cursor, written in place without a key and torn
    let (url, dav) = dav_server().await;
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    round(&src, &plain_client(&url), &mut st, 200)
        .await
        .unwrap();
    {
        let mut d = dav.lock().unwrap();
        let f = d
            .files
            .get_mut("/copy/cursor.json")
            .expect("the setup: a cursor in the copy");
        let half = f.len() / 2;
        f.truncate(half);
    }
    let vb = src.put("b", b"two", 300);
    let c = client(&url);
    let mut g = match open_group(&src, &c, None).await {
        Ok(Some(g)) => g,
        Ok(None) => panic!("R43: no group opened though versions exist"),
        Err(e) => panic!("R43: a torn cursor.json stops the copier for good: {e}"),
    };
    let next = round(&src, &g.dav, &mut g.state, 400).await;
    assert!(
        next.is_ok(),
        "R43: the round after a torn cursor fails: {next:?}"
    );
    assert!(
        in_copy(&c, "b", vb).await,
        "R43: the version written after the torn cursor is not in the copy"
    );
}
