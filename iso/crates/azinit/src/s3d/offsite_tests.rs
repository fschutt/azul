//! The off-site copy: a WebDAV client that copes with a Storage Box's answers, and a copier that
//! follows the committed versions in order, drops purged ones, uploads verified snapshots and
//! keeps its place in the copy itself.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use azlin_proto::raft::{ObjectMeta, RaftRequest, RaftResponse};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};

use super::*;
use crate::s3d::meta::db::MetaDb;

/// An in-memory WebDAV server: PUT (409 when the parent collection is missing), GET with a
/// Range (or the whole file when `ignore_range`), DELETE, MKCOL, PROPFIND at depth 1.
#[derive(Default)]
struct Dav {
    files: BTreeMap<String, Vec<u8>>,
    dirs: std::collections::BTreeSet<String>,
    ignore_range: bool,
    /// Every request is answered with this status (a target that is down or full).
    refuse: Option<u16>,
    /// Every request waits this long first (a slow target).
    delay_ms: u64,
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
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let range = req
        .headers()
        .get("range")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    // what arrived, even of a body that broke off: some WebDAV servers keep a broken upload
    let mut incoming = req.into_body();
    let mut got = Vec::new();
    while let Some(frame) = incoming.frame().await {
        match frame {
            Ok(f) => {
                if let Some(d) = f.data_ref() {
                    got.extend_from_slice(d);
                }
            }
            Err(_) => break,
        }
    }
    let body = Bytes::from(got);
    let delay = dav.lock().unwrap().delay_ms;
    if delay > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
    }
    let mut d = dav.lock().unwrap();
    let reply = |st: StatusCode, b: Vec<u8>| {
        Ok(Response::builder()
            .status(st)
            .body(Full::new(Bytes::from(b)))
            .unwrap())
    };
    if let Some(code) = d.refuse {
        return reply(StatusCode::from_u16(code).unwrap(), vec![]);
    }
    match method.as_str() {
        "PUT" => {
            let par = parent(&path);
            if par != "/" && !d.dirs.contains(&par) {
                return reply(StatusCode::CONFLICT, vec![]);
            }
            d.files.insert(path, body.to_vec());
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
            Some(f) => match range.filter(|_| !d.ignore_range) {
                Some(r) => {
                    let (a, b) = r.trim_start_matches("bytes=").split_once('-').unwrap();
                    let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                    let end = (b + 1).min(f.len());
                    reply(StatusCode::PARTIAL_CONTENT, f[a..end].to_vec())
                }
                None => reply(StatusCode::OK, f.clone()),
            },
        },
        "DELETE" => {
            if d.files.remove(&path).is_some() {
                reply(StatusCode::NO_CONTENT, vec![])
            } else {
                reply(StatusCode::NOT_FOUND, vec![])
            }
        }
        "PROPFIND" => {
            let dir = format!("{}/", path.trim_end_matches('/'));
            if !d.dirs.contains(&dir) {
                return reply(StatusCode::NOT_FOUND, vec![]);
            }
            let mut xml = String::from("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">");
            xml.push_str(&format!("<d:response><d:href>{dir}</d:href></d:response>"));
            let kids = d
                .files
                .keys()
                .chain(d.dirs.iter())
                .filter(|k| parent(k) == dir && **k != dir)
                .cloned()
                .collect::<Vec<_>>();
            for k in kids {
                xml.push_str(&format!("<d:response><d:href>{k}</d:href></d:response>"));
            }
            xml.push_str("</d:multistatus>");
            reply(StatusCode::MULTI_STATUS, xml.into_bytes())
        }
        _ => reply(StatusCode::METHOD_NOT_ALLOWED, vec![]),
    }
}

/// Starts the stand-in; returns its base URL (with a `/copy/` prefix collection) and its state.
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

fn client(url: &str) -> DavClient {
    // reqwest's TLS stack needs the process's crypto provider, even for plain http
    crate::util::install_crypto_provider();
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url.into()),
        user: Some("u1".into()),
        password: Some("pw".into()),
        roots: Vec::new(),
        restore_from: None,
    };
    DavClient::new(&cfg, reqwest::Client::new()).unwrap()
}

#[tokio::test]
async fn the_dav_client_puts_gets_ranges_lists_and_deletes() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    c.put_bytes("objects/ab/1.obj", Bytes::from_static(b"0123456789"))
        .await
        .unwrap();
    assert_eq!(
        c.get("objects/ab/1.obj", None, 1 << 20).await.unwrap(),
        Some(Bytes::from_static(b"0123456789"))
    );
    assert_eq!(
        c.get("objects/ab/1.obj", Some((2, 5)), 1 << 20)
            .await
            .unwrap(),
        Some(Bytes::from_static(b"2345"))
    );
    assert_eq!(
        c.list("objects/ab/").await.unwrap(),
        vec!["1.obj".to_string()]
    );
    assert_eq!(
        c.get("objects/ab/2.obj", None, 1 << 20).await.unwrap(),
        None
    );
    c.delete("objects/ab/1.obj").await.unwrap();
    c.delete("objects/ab/1.obj").await.unwrap();
    assert_eq!(
        c.get("objects/ab/1.obj", None, 1 << 20).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn a_ranged_get_answered_whole_is_cut_to_the_range() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    c.put_bytes("f", Bytes::from_static(b"abcdefgh"))
        .await
        .unwrap();
    dav.lock().unwrap().ignore_range = true;
    assert_eq!(
        c.get("f", Some((1, 3)), 1 << 20).await.unwrap(),
        Some(Bytes::from_static(b"bcd"))
    );
}

#[tokio::test]
async fn a_get_larger_than_its_cap_is_refused() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    c.put_bytes("big", Bytes::from(vec![7u8; 4096]))
        .await
        .unwrap();
    assert!(c.get("big", None, 1024).await.is_err());
}

#[test]
fn object_paths_sort_by_version_and_never_carry_the_key() {
    let p = object_path("drive-a", "data/secret-name", 42);
    assert!(p.starts_with("objects/"), "{p}");
    assert!(p.contains("/00000000000000000042-"), "{p}");
    assert!(!p.contains("secret"), "{p}");
    assert!(p.ends_with(".obj"));
    assert_ne!(p, object_path("drive-a", "data/other", 42));
    assert_ne!(p, object_path("drive-b", "data/secret-name", 42));
    assert!(object_path("drive-a", "k", 9) < object_path("drive-a", "k", 10));
}

#[test]
fn the_lag_is_the_age_of_the_oldest_version_not_yet_copied() {
    assert_eq!(lag_secs(None, 1000), 0, "caught up");
    assert_eq!(lag_secs(Some(400), 1000), 600);
    assert_eq!(lag_secs(Some(2000), 1000), 0, "a clock step back is no lag");
    assert!(lag_secs(Some(0), LAG_ALERT_SECS + 1) > LAG_ALERT_SECS);
}

/// A copier source over an in-memory meta.db and the objects' bytes by version.
struct Mem {
    db: Mutex<MetaDb>,
    bytes: Mutex<BTreeMap<u64, Vec<u8>>>,
    snapshot: Mutex<Option<crate::s3d::meta::sm::VerifiedSnapshot>>,
    index: Mutex<u64>,
    /// Versions whose bytes cannot be read now (a lost chunk): their stream breaks off.
    broken: Mutex<std::collections::BTreeSet<u64>>,
    /// The metadata group's id ([`Source::group_id`]); none for a group from before the ids.
    group: Mutex<Option<String>>,
}

impl Mem {
    fn new() -> Mem {
        Mem {
            db: Mutex::new(MetaDb::open_memory().unwrap()),
            bytes: Mutex::new(BTreeMap::new()),
            snapshot: Mutex::new(None),
            index: Mutex::new(0),
            broken: Mutex::new(Default::default()),
            group: Mutex::new(None),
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

    fn put(&self, key: &str, body: &[u8], at: i64) -> u64 {
        let r = self.apply(RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: ObjectMeta {
                size: body.len() as u64,
                etag: "e".into(),
                created_at: at,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota_bytes: 0,
        });
        let RaftResponse::Written { version, .. } = r else {
            panic!("{r:?}")
        };
        self.bytes.lock().unwrap().insert(version, body.to_vec());
        version
    }
}

impl Source for Mem {
    fn versions_after(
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

    fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
        self.db
            .lock()
            .unwrap()
            .version(&row.bucket, &row.key, row.version)
            .map_err(|e| e.to_string())
    }

    fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
        self.db
            .lock()
            .unwrap()
            .purges_after(seq, limit)
            .map_err(|e| e.to_string())
    }

    fn snapshot(&self) -> Option<crate::s3d::meta::sm::VerifiedSnapshot> {
        self.snapshot.lock().unwrap().clone()
    }

    fn group_id(&self) -> Option<String> {
        self.group.lock().unwrap().clone()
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

#[tokio::test]
async fn the_copier_copies_every_committed_version_in_order_and_drops_purged_ones() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let v1 = src.put("a", b"first", 100);
    let v2 = src.put("a", b"second", 101);
    let mut st = CopyState::default();
    let done = round(&src, &c, &mut st, 200).await.unwrap();
    assert_eq!(done.objects, 2);
    assert_eq!(
        c.get(&object_path("b", "a", v1), None, 1 << 20)
            .await
            .unwrap(),
        Some(Bytes::from_static(b"first")),
        "the overwritten version stays restorable"
    );
    assert_eq!(
        c.get(&object_path("b", "a", v2), None, 1 << 20)
            .await
            .unwrap(),
        Some(Bytes::from_static(b"second"))
    );
    let side = c
        .get(&sidecar_path(&object_path("b", "a", v2)), None, 1 << 20)
        .await
        .unwrap()
        .unwrap();
    let side: Sidecar = serde_json::from_slice(&side).unwrap();
    assert_eq!(
        (side.bucket.as_str(), side.key.as_str(), side.version),
        ("b", "a", v2)
    );
    // the retention purges the overwritten version: the copy drops it only now
    src.apply(RaftRequest::Retention {
        at: 10_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 9_000)],
    });
    round(&src, &c, &mut st, 10_001).await.unwrap();
    assert_eq!(
        c.get(&object_path("b", "a", v1), None, 1 << 20)
            .await
            .unwrap(),
        None
    );
    assert!(c
        .get(&object_path("b", "a", v2), None, 1 << 20)
        .await
        .unwrap()
        .is_some());
    assert!(dav.lock().unwrap().files.contains_key("/copy/cursor.json"));
    assert_eq!(st.lag_secs, 0);
}

#[tokio::test]
async fn a_copier_that_lost_its_local_state_goes_on_from_the_cursor_in_the_copy() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.put("b", b"two", 300);
    let mut fresh = load_remote_state(&c)
        .await
        .unwrap()
        .expect("a cursor in the copy");
    assert_eq!(fresh.cursor, st.cursor);
    let done = round(&src, &c, &mut fresh, 400).await.unwrap();
    assert_eq!(done.objects, 1, "only the new version");
}

#[tokio::test]
async fn the_newest_verified_snapshot_goes_off_site_with_its_hash() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("snap-7.db");
    std::fs::write(&file, b"sqlite bytes").unwrap();
    let src = Mem::new();
    *src.snapshot.lock().unwrap() = Some(crate::s3d::meta::sm::VerifiedSnapshot {
        path: file,
        index: Some(7),
        blake3: azlin_proto::hex(blake3::hash(b"sqlite bytes").as_bytes()),
    });
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 5000).await.unwrap();
    assert_eq!(st.snapshot_index, Some(7));
    let got = c
        .get(&snapshot_path(7), None, 1 << 20)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&got[..], b"sqlite bytes");
    let info = c
        .get(&sidecar_path(&snapshot_path(7)), None, 1 << 20)
        .await
        .unwrap()
        .unwrap();
    let info: serde_json::Value = serde_json::from_slice(&info).unwrap();
    assert_eq!(
        info["blake3"],
        azlin_proto::hex(blake3::hash(b"sqlite bytes").as_bytes())
    );
}

#[test]
fn a_restore_takes_each_keys_newest_version_and_leaves_deleted_keys_deleted() {
    let side = |key: &str, version: u64, deleted: Option<i64>| Sidecar {
        bucket: "b".into(),
        key: key.into(),
        version,
        size: 1,
        etag: "e".into(),
        content_type: None,
        user_meta: vec![],
        created_at: 0,
        deleted_at: deleted,
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
    };
    let all = vec![
        side("a", 1, Some(5)),
        side("a", 3, None),
        side("b", 2, None),
        side("b", 4, Some(9)),
        side("c", 5, None),
    ];
    let keep: Vec<(String, u64)> = newest_live(all)
        .into_iter()
        .map(|s| (s.key, s.version))
        .collect();
    assert_eq!(keep, vec![("a".to_string(), 3), ("c".to_string(), 5)]);
}

/// While the target refuses every request, the reported lag grows from the copier's last
/// success, not only from the versions still to copy: a full or dead target pages even when
/// little waits. A copier that never succeeded counts from its start. (A round with nothing new
/// asks nothing of the target, so a dead target shows with the next write.)
#[tokio::test]
async fn a_target_that_refuses_everything_shows_a_lag_from_the_last_success() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!((st.lag_secs, st.updated_at), (0, 200));
    dav.lock().unwrap().refuse = Some(507);
    src.put("b", b"two", 1_900);
    assert!(step(&src, &c, &mut st, 50, 2_000).await.is_err());
    assert_eq!(
        st.lag_secs, 1_800,
        "b waits 100 s, but nothing was copied for 1,800"
    );
    assert!(st.last_error.is_some());
    let mut fresh = CopyState::default();
    assert!(step(&Mem::new(), &c, &mut fresh, 1_500, 2_000)
        .await
        .is_err());
    assert_eq!(
        fresh.lag_secs, 500,
        "never copied: the age of the copier's start"
    );
    dav.lock().unwrap().refuse = None;
    step(&src, &c, &mut st, 50, 2_100).await.unwrap();
    assert_eq!((st.lag_secs, st.last_error.clone()), (0, None));
}

/// A round over a slow target stops after its time and says there is more, so the lag and the
/// cursor are published while the backlog is worked off instead of after it.
#[tokio::test]
async fn a_round_over_a_slow_target_stops_after_its_time() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    for i in 0..6 {
        src.put(&format!("k{i}"), b"bytes", 100 + i);
    }
    dav.lock().unwrap().delay_ms = 150;
    let mut st = CopyState::default();
    let done = round_within(
        &src,
        &c,
        &mut st,
        1_000,
        std::time::Duration::from_millis(500),
    )
    .await
    .unwrap();
    assert!(done.more, "{done:?}");
    assert!(done.objects < 6, "{done:?}");
    assert!(st.lag_secs > 0, "the versions left are pending");
}

/// The lag is read live: versions written since the copier's last round count at once, so "the
/// copy has everything" is never said of a copy a round behind. While rounds fail, the age of the
/// last success counts too, and keeps growing between attempts.
#[tokio::test]
async fn the_lag_counts_versions_written_since_the_last_round() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(live_lag(&src, &st, 250), 0);
    src.put("b", b"two", 300);
    assert_eq!(live_lag(&src, &st, 400), 100, "b waits since 300");
    dav.lock().unwrap().refuse = Some(503);
    assert!(step(&src, &c, &mut st, 50, 500).await.is_err());
    assert_eq!(live_lag(&src, &st, 900), 700, "no success since 200");
}

/// A version whose bytes cannot be read (a chunk lost before it was copied, or a disk away) does
/// not stop the copy: it is set aside with an error, every version after it is copied, the cursor
/// moves on, and each round tries the set-aside versions again until one copies. Before, the
/// round failed at that version forever and nothing written after it reached the copy.
#[tokio::test]
async fn an_unreadable_version_is_set_aside_and_the_copy_goes_on() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let bad = src.put("b", b"two", 101);
    let after = src.put("c", b"three", 102);
    src.broken.lock().unwrap().insert(bad);
    let mut st = CopyState::default();
    let done = step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(done.objects, 2, "{done:?}");
    assert_eq!(st.unreadable.len(), 1, "{:?}", st.unreadable);
    assert_eq!(st.unreadable[0].version, bad);
    assert!(c
        .get(&object_path("b", "c", after), None, 1 << 20)
        .await
        .unwrap()
        .is_some());
    assert_eq!(live_lag(&src, &st, 300), 0, "nothing waits behind it");
    src.broken.lock().unwrap().clear();
    step(&src, &c, &mut st, 50, 400).await.unwrap();
    assert!(st.unreadable.is_empty(), "{:?}", st.unreadable);
    assert_eq!(
        c.get(&object_path("b", "b", bad), None, 1 << 20)
            .await
            .unwrap(),
        Some(Bytes::from_static(b"two"))
    );
}

/// An upload that breaks off on a read leaves no part of the object in the copy: the copier
/// deletes what the target kept of it, so a restore or a repair never meets a truncated object.
#[tokio::test]
async fn a_version_whose_read_breaks_off_leaves_nothing_in_the_copy() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let bad = src.put("b", b"two", 101);
    src.broken.lock().unwrap().insert(bad);
    // the stand-in keeps whatever a PUT sent, as some WebDAV servers do with a broken upload
    let path = format!("/copy/{}", object_path("b", "b", bad));
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(st.unreadable.len(), 1);
    assert!(!dav.lock().unwrap().files.contains_key(&path), "{path}");
}

/// A round with nothing new writes nothing to the target: the copier can look often (its lag
/// is the window a disaster loses) without a request to the Storage Box every few seconds.
#[tokio::test]
async fn a_round_with_nothing_new_writes_nothing_to_the_target() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    let before = dav.lock().unwrap().files.clone();
    dav.lock().unwrap().refuse = Some(503);
    step(&src, &c, &mut st, 50, 210).await.unwrap();
    assert_eq!(dav.lock().unwrap().files, before);
    assert_eq!(st.last_error, None, "nothing was asked of the target");
}

/// A lost chunk the copy could not give back is asked for again as soon as the copier finished a
/// round since: a chunk written moments before its disks died is in the copy one round later,
/// and the group heals then, not ten minutes on. While the copy stands still it is not fetched
/// every pass; after [`REPAIR_AGAIN_SECS`] it is asked again anyway (a target that failed one
/// fetch).
#[test]
fn a_lost_chunk_is_asked_again_once_the_copy_moved_on() {
    let asked = Asked {
        at: 1000,
        copy_at: 990,
    };
    assert!(!ask_again(asked, 1010, 990), "the copy stood still");
    assert!(ask_again(asked, 1010, 1005), "a round ended since");
    assert!(
        ask_again(asked, 1000 + REPAIR_AGAIN_SECS, 990),
        "long enough"
    );
}

/// Only the leader of a server that is still in its block copies (or reports a missing copy): a
/// fenced server (its row gone after a replace) must not write into the copy its replacement
/// restores from, and must not page about a copy it no longer owns.
#[test]
fn a_fenced_server_neither_copies_nor_reports_a_missing_copy() {
    assert!(super::copier_may_run(false, true, false));
    assert!(!super::copier_may_run(false, true, true), "fenced");
    assert!(!super::copier_may_run(true, true, false), "draining");
    assert!(!super::copier_may_run(false, false, false), "not the leader");
}

// ---- one copy directory per metadata group -------------------------------------------------------

/// A source standing for one metadata group: `Mem` with its group id and its log starting at `from`.
fn group_src(id: Option<&str>, from: u64) -> Mem {
    let m = Mem::new();
    *m.index.lock().unwrap() = from;
    *m.group.lock().unwrap() = id.map(String::from);
    m
}

/// After a replace the new metadata group's log starts near 1, far below the lost group's
/// cursor. It copies into a directory of its own, a generation above the lost group's, so its
/// writes go to the copy at once instead of waiting for its log to pass the old cursor.
#[tokio::test]
async fn after_a_replace_the_new_group_s_writes_are_copied_below_the_old_cursor() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    // the lost server: a group from before (no id, the copy's root: generation 0)
    let lost = group_src(None, 500);
    lost.put("a", b"old a", 100);
    lost.put("b", b"old b", 101);
    let mut g = open_group(&lost, &c, None).await.unwrap().expect("a legacy group copies");
    assert_eq!(g.dir, GroupDir::legacy());
    round(&lost, &g.dav, &mut g.state, 200).await.unwrap();
    assert!(g.state.cursor.version > 500);
    // the replacement: a new group, its versions start at 1
    let new = group_src(Some("1f2e3d4c5b6a7980"), 0);
    let v = new.put("a", b"new a", 300);
    assert!(v < 10);
    let mut n = open_group(&new, &c, None).await.unwrap().expect("its group is known");
    assert_eq!(n.dir.generation, 1);
    assert_eq!(n.dir.dir, "groups/000001-1f2e3d4c5b6a7980/");
    let done = round(&new, &n.dav, &mut n.state, 400).await.unwrap();
    assert_eq!(done.objects, 1, "copied, below the lost group's cursor");
    let files = dav.lock().unwrap().files.keys().cloned().collect::<Vec<_>>();
    assert!(
        files
            .iter()
            .any(|f| f.starts_with("/copy/groups/000001-1f2e3d4c5b6a7980/objects/")),
        "{files:?}"
    );
    assert!(
        files.contains(&"/copy/cursor.json".to_string()),
        "the lost group's cursor is left alone"
    );
    // a third group comes a generation above both
    let third = group_src(Some("aaaaaaaaaaaaaaaa"), 0);
    let t = open_group(&third, &c, None).await.unwrap().unwrap();
    assert_eq!(t.dir.generation, 2);
    // and the new group finds its own directory again (a restart, a new leader)
    let again = open_group(&new, &c, None).await.unwrap().unwrap();
    assert_eq!(again.dir, n.dir);
    assert_eq!(again.state.cursor, n.state.cursor, "its own cursor, from its own directory");
}

/// A group formed by this release waits for its id (the founding entry) before it copies, so it
/// never writes into the copy's root, which belongs to the groups from before.
#[tokio::test]
async fn a_new_group_without_its_id_yet_copies_nothing() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let fresh = group_src(None, 0);
    assert!(open_group(&fresh, &c, None).await.unwrap().is_none());
    assert!(dav.lock().unwrap().files.is_empty());
}

/// A copier whose directory holds another group's cursor (a mix-up, a hand-copied directory)
/// refuses loudly instead of going on from it; the error makes the lag grow, which pages.
#[tokio::test]
async fn a_copier_pointed_at_a_foreign_group_s_cursor_refuses() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let foreign = CopyState {
        group: Some("ffffffffffffffff".into()),
        cursor: VersionCursor {
            version: 900,
            bucket: "b".into(),
            key: "z".into(),
        },
        ..CopyState::default()
    };
    c.put_bytes(
        "groups/000001-1f2e3d4c5b6a7980/cursor.json",
        Bytes::from(serde_json::to_vec(&foreign).unwrap()),
    )
    .await
    .unwrap();
    let mine = group_src(Some("1f2e3d4c5b6a7980"), 0);
    mine.put("a", b"x", 10);
    let e = open_group(&mine, &c, None).await.err().expect("refused");
    assert!(e.contains("another metadata group"), "{e}");
    // a local state of another group is refused the same way
    assert!(check_group(&foreign, Some("1f2e3d4c5b6a7980")).is_err());
    assert!(check_group(&foreign, Some("ffffffffffffffff")).is_ok());
    let legacy = CopyState::default();
    assert!(check_group(&legacy, None).is_ok());
    assert!(
        check_group(&legacy, Some("1f2e3d4c5b6a7980")).is_err(),
        "a group with an id never takes a cursor without one"
    );
}

fn gen_side(key: &str, version: u64, deleted: Option<i64>) -> Sidecar {
    Sidecar {
        bucket: "b".into(),
        key: key.into(),
        version,
        size: 1,
        etag: "e".into(),
        content_type: None,
        user_meta: vec![],
        created_at: 0,
        deleted_at: deleted,
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
    }
}

/// A restore across groups orders by generation first and by version within one: the lost
/// group's high version numbers never beat the replacement's low ones, so it returns the newest
/// data and never an older version; a key the newer group deleted stays deleted.
#[test]
fn a_restore_across_two_groups_returns_the_newest_data_and_never_an_older_version() {
    let all = vec![
        (0, gen_side("a", 900, None)),
        (1, gen_side("a", 2, None)),
        (0, gen_side("b", 901, None)),
        (0, gen_side("c", 905, None)),
        (1, gen_side("c", 3, Some(50))),
        (0, gen_side("d", 800, Some(40))),
        (1, gen_side("e", 4, None)),
        (1, gen_side("e", 7, None)),
    ];
    let keep: Vec<(String, u64, u64)> = newest_live_across(all)
        .into_iter()
        .map(|(g, s)| (s.key, g, s.version))
        .collect();
    assert_eq!(
        keep,
        vec![
            ("a".to_string(), 1, 2),
            ("b".to_string(), 0, 901),
            ("e".to_string(), 1, 7),
        ]
    );
}

/// `[offsite] restore_from` names the directory a restore starts at: that group and every newer
/// one; unset, every group of the copy. An unknown name is an error, not a silent empty restore.
#[test]
fn restore_from_starts_the_restore_at_the_named_group() {
    let groups = vec![
        GroupDir::legacy(),
        GroupDir::named(1, "1111111111111111"),
        GroupDir::named(2, "2222222222222222"),
    ];
    let gens = |from: Option<&str>| {
        restore_groups(&groups, from).map(|v| v.iter().map(|g| g.generation).collect::<Vec<_>>())
    };
    assert_eq!(gens(None), Ok(vec![0, 1, 2]));
    assert_eq!(gens(Some("groups/000001-1111111111111111/")), Ok(vec![1, 2]));
    assert_eq!(gens(Some("groups/000001-1111111111111111")), Ok(vec![1, 2]));
    assert_eq!(gens(Some("")), Ok(vec![0, 1, 2]), "the root: generation 0");
    assert!(gens(Some("groups/000009-nope/")).is_err());
}

/// The group's id comes from its founding entry, applied once: a second founding entry (a race of
/// two founders) changes nothing, and every member reads the same id.
#[test]
fn a_group_keeps_the_id_of_its_first_founding_entry() {
    let src = Mem::new();
    assert_eq!(src.db.lock().unwrap().group_id(), None);
    src.apply(RaftRequest::FoundGroup {
        id: "1f2e3d4c5b6a7980".into(),
    });
    src.apply(RaftRequest::FoundGroup {
        id: "ffffffffffffffff".into(),
    });
    assert_eq!(
        src.db.lock().unwrap().group_id().as_deref(),
        Some("1f2e3d4c5b6a7980")
    );
}
