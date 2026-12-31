//! The off-site copy: a WebDAV client that works with any server speaking RFC 4918 class 1 and
//! copes with the quirks of servers in the field, and a copier that follows the committed
//! versions in order, drops purged ones, uploads verified snapshots and keeps its place in the
//! copy itself.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use azlin_proto::admin_doc::RestoreProgress;
use azlin_proto::raft::{ObjectMeta, QuotaCheck, RaftRequest, RaftResponse, StoredBytes};
use azlin_proto::units::{deadline_for, Throughput};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};

use super::*;
use crate::s3d::meta::db::MetaDb;
use crate::s3d::meta::registry::SqlRegistry;

/// An in-memory WebDAV server as RFC 4918 has it: OPTIONS with its classes, PUT and MKCOL
/// answered 409 while the parent collection is missing, MKCOL 405 on one that exists, GET with a
/// Range, DELETE, MOVE, PROPFIND at Depth 0, 1 and infinity (a request without a Depth is one at
/// infinity). The quirks of servers in the field can be switched on.
#[derive(Default)]
pub(in crate::s3d) struct Dav {
    pub(super) files: BTreeMap<String, Vec<u8>>,
    dirs: std::collections::BTreeSet<String>,
    /// A ranged GET is answered with the whole file.
    ignore_range: bool,
    /// Every request is answered with this status (a target that is down or full).
    pub(super) refuse: Option<u16>,
    /// The login can only read: whatever writes is answered with 403.
    only_reads: bool,
    /// Every request waits this long first (a slow target).
    delay_ms: u64,
    /// OPTIONS answers without a DAV header: a plain HTTP server, not a WebDAV one.
    no_dav: bool,
    /// The methods OPTIONS names in its Allow header (empty: no Allow header); none: all of them.
    allow: Option<&'static str>,
    /// A PROPFIND at Depth: infinity is refused (403 propfind-finite-depth), as many servers do.
    finite_depth: bool,
    /// The bytes the target may hold: a PUT past them is answered 507 Insufficient Storage.
    quota: Option<usize>,
    /// The body of each PROPFIND, in order.
    propfinds: Vec<String>,
    /// A GET of this path is answered with this status (a target that fails now and then) while
    /// the count lasts: path -> (status, answers left; `u32::MAX` for good).
    pub(super) fail_get: BTreeMap<String, (u16, u32)>,
    /// A GET of this path waits this many milliseconds first (a target that is slow for one file).
    slow_get: BTreeMap<String, u64>,
    /// A PUT of a body larger than this is answered 413 (a provider's file-size cap).
    max_put: Option<usize>,
    /// Paths the PROPFIND of their directory lists although the GET answers 404 (a listing ahead
    /// of the provider's storage).
    phantom: std::collections::BTreeSet<String>,
}

/// Takes `dir` and everything in it away, as an operator tidying the target would.
fn remove_tree(d: &mut Dav, dir: &str) {
    d.dirs.retain(|k| !k.starts_with(dir));
    d.files.retain(|k, _| !k.starts_with(dir));
}

pub(in crate::s3d) type Shared = Arc<Mutex<Dav>>;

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
    // MOVE names its target as a whole URL: its path is what counts here
    let destination = req
        .headers()
        .get("destination")
        .and_then(|v| v.to_str().ok())
        .and_then(|u| u.split_once("://").map(|(_, rest)| rest.to_string()))
        .and_then(|rest| rest.find('/').map(|i| rest[i..].to_string()));
    let keeps = req.headers().get("overwrite").is_some_and(|v| v == "F");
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
    let delay = {
        let d = dav.lock().unwrap();
        d.delay_ms
            + if method == "GET" {
                d.slow_get.get(&path).copied().unwrap_or(0)
            } else {
                0
            }
    };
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
    if d.only_reads && ["PUT", "MKCOL", "MOVE", "DELETE"].contains(&method.as_str()) {
        return reply(StatusCode::FORBIDDEN, vec![]);
    }
    match method.as_str() {
        "OPTIONS" => {
            let mut r = Response::builder().status(StatusCode::OK);
            if !d.no_dav {
                r = r.header("dav", "1, 2");
            }
            let allow = d.allow.unwrap_or(
                "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, PROPFIND, PROPPATCH, COPY, MOVE, LOCK, UNLOCK",
            );
            if !allow.is_empty() {
                r = r.header("allow", allow);
            }
            Ok(r.body(Full::new(Bytes::new())).unwrap())
        }
        "PUT" => {
            let par = parent(&path);
            if par != "/" && !d.dirs.contains(&par) {
                return reply(StatusCode::CONFLICT, vec![]);
            }
            if d.max_put.is_some_and(|max| body.len() > max) {
                return reply(StatusCode::PAYLOAD_TOO_LARGE, vec![]);
            }
            if let Some(quota) = d.quota {
                let held: usize = d
                    .files
                    .iter()
                    .filter(|(k, _)| **k != path)
                    .map(|(_, f)| f.len())
                    .sum();
                if held + body.len() > quota {
                    return reply(StatusCode::INSUFFICIENT_STORAGE, vec![]);
                }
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
        "GET" if d.fail_get.get(&path).is_some_and(|(_, left)| *left > 0) => {
            let Some((status, left)) = d.fail_get.get_mut(&path) else {
                return reply(StatusCode::INTERNAL_SERVER_ERROR, vec![]);
            };
            let status = *status;
            if *left != u32::MAX {
                *left -= 1;
            }
            reply(StatusCode::from_u16(status).unwrap(), vec![])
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
        "HEAD" => match d.files.get(&path) {
            None => reply(StatusCode::NOT_FOUND, vec![]),
            // hyper sends the length of the body and leaves the body out
            Some(f) => reply(StatusCode::OK, f.clone()),
        },
        // RFC 4918 9.9.4: with Overwrite: F a file that has the name stays, and nothing moves
        "MOVE"
            if keeps
                && destination
                    .as_ref()
                    .is_some_and(|to| d.files.contains_key(to)) =>
        {
            reply(StatusCode::PRECONDITION_FAILED, vec![])
        }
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
            d.propfinds
                .push(String::from_utf8_lossy(&body).into_owned());
            // RFC 4918 9.1: a PROPFIND without a Depth is one at infinity
            let depth = depth.unwrap_or_else(|| "infinity".into());
            if depth == "infinity" && d.finite_depth {
                let xml = "<?xml version=\"1.0\"?><d:error xmlns:d=\"DAV:\"><d:propfind-finite-depth/></d:error>";
                return reply(StatusCode::FORBIDDEN, xml.as_bytes().to_vec());
            }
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
            let kids = d
                .files
                .keys()
                .chain(d.dirs.iter())
                .chain(d.phantom.iter())
                .filter(|k| match depth.as_str() {
                    "0" => false,
                    "1" => parent(k) == dir,
                    _ => k.starts_with(&dir),
                })
                .filter(|k| **k != dir && own == dir)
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
pub(in crate::s3d) async fn dav_server() -> (String, Shared) {
    let (root, dav) = dav_server_empty().await;
    dav.lock().unwrap().dirs.insert("/copy/".into());
    (format!("{root}copy/"), dav)
}

/// The stand-in without any collection; returns its root URL and its state.
async fn dav_server_empty() -> (String, Shared) {
    let dav: Shared = Arc::new(Mutex::new(Dav::default()));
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
    (format!("http://{addr}/"), dav)
}

/// Hands each connection to a program in this process, as the line of init does on a server.
struct Line(Arc<program::Program>);

impl crate::s3d::node_rows::talk::Opens for Line {
    fn open(&self) -> std::io::Result<Box<dyn crate::s3d::node_rows::talk::Stream>> {
        let (here, there) = tokio::io::duplex(4096);
        let program = self.0.clone();
        tokio::spawn(async move {
            // the store sees that the connection ended
            let _ = program.serve(Box::new(there)).await;
        });
        Ok(Box::new(here))
    }
}

/// node.toml of a server that copies to `url` and seals the copy when `key` is there.
pub(super) fn node_that_copies(
    url: &str,
    key: Option<[u8; 32]>,
) -> azlin_proto::node_toml::NodeToml {
    let seed = azlin_proto::b64(&[1u8; 32]);
    let mut node = azlin_proto::node_toml::NodeToml::parse(&format!(
        "node_id = 9\nseed = \"base64:{seed}\"\ncontrol_token = \"t\"\n"
    ))
    .unwrap();
    node.offsite = azlin_proto::node_toml::OffsiteToml {
        url: Some(url.into()),
        user: Some("u1".into()),
        password: Some("pw".into()),
        key: key.map(|key| azlin_proto::b64(&key).into()),
        ..Default::default()
    };
    node
}

/// The client of a store that has no login: a program obeys its orders, and lets `deletes_an_hour`
/// files leave the copy.
pub(in crate::s3d) fn beside(url: &str, key: Option<[u8; 32]>, deletes_an_hour: u32) -> DavClient {
    crate::util::install_crypto_provider();
    let node = node_that_copies(url, key);
    let settings = program::CopySettings::of(&node).unwrap();
    let http = crate::util::http::build_client(std::time::Duration::from_secs(30));
    let root = dav::Dav::new(&settings.target, http);
    let program = program::Program::new(root, settings.sealed, deletes_an_hour);
    let cfg = azlin_proto::node_toml::OffsiteToml {
        user: None,
        password: None,
        ..node.offsite
    };
    DavClient::beside(&cfg, Arc::new(Line(Arc::new(program)))).unwrap()
}

/// Puts the database at `file` into the copy as a snapshot that was made at `cut_at`.
pub(in crate::s3d) async fn has_snapshot(
    dav: &DavClient,
    file: &std::path::Path,
    index: u64,
    cut_at: i64,
) {
    let snapshot = VerifiedSnapshot {
        path: file.to_path_buf(),
        index: Some(index),
        blake3: crate::s3d::meta::sm::file_blake3(file).unwrap(),
        cut_at: Some(UnixSecs::new(cut_at)),
    };
    let put = upload_snapshot(dav, &snapshot, cut_at + 60);
    put.await.unwrap();
}

pub(super) fn client(url: &str) -> DavClient {
    // reqwest's TLS stack needs the process's crypto provider, even for plain http
    crate::util::install_crypto_provider();
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url.into()),
        user: Some("u1".into()),
        password: Some("pw".into()),
        roots: Vec::new(),
        ..Default::default()
    };
    DavClient::new(
        &cfg,
        crate::util::http::build_client(std::time::Duration::from_secs(30)),
    )
    .unwrap()
}

#[tokio::test]
async fn the_dav_client_puts_gets_ranges_lists_and_deletes() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    c.put_bytes("objects/ab/1.obj", Bytes::from_static(b"0123456789"))
        .await
        .unwrap();
    assert_eq!(
        c.get("objects/ab/1.obj", None, ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"0123456789"))
    );
    assert_eq!(
        c.get("objects/ab/1.obj", Some((2, 5)), ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"2345"))
    );
    assert_eq!(
        c.list("objects/ab/").await.unwrap(),
        vec!["1.obj".to_string()]
    );
    assert_eq!(
        c.get("objects/ab/2.obj", None, ByteSize::mib(1))
            .await
            .unwrap(),
        None
    );
    c.delete("objects/ab/1.obj").await.unwrap();
    c.delete("objects/ab/1.obj").await.unwrap();
    assert_eq!(
        c.get("objects/ab/1.obj", None, ByteSize::mib(1))
            .await
            .unwrap(),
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
        c.get("f", Some((1, 3)), ByteSize::mib(1)).await.unwrap(),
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
    assert!(c.get("big", None, ByteSize::kib(1)).await.is_err());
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
    assert_eq!(lag(None, 1000), Secs::ZERO, "caught up");
    assert_eq!(lag(Some(400), 1000), Secs::new(600));
    assert_eq!(
        lag(Some(2000), 1000),
        Secs::ZERO,
        "a clock step back is no lag"
    );
    assert!(lag(Some(0), LAG_ALERT.to_i64() + 1) > LAG_ALERT);
}

/// A copier source over an in-memory meta.db and the objects' bytes by version.
pub(super) struct Mem {
    pub(super) db: Mutex<MetaDb>,
    pub(super) bytes: Mutex<BTreeMap<u64, Vec<u8>>>,
    snapshot: Mutex<Option<crate::s3d::meta::sm::VerifiedSnapshot>>,
    index: Mutex<u64>,
    /// How many more writes this server leads the group, as a target of a restore.
    pub(super) leads_for: Mutex<usize>,
    /// The keys that a restore has written, in their order.
    pub(super) wrote: Mutex<Vec<String>>,
    /// Versions whose bytes cannot be read now (a lost chunk): their stream breaks off.
    broken: Mutex<std::collections::BTreeSet<u64>>,
    /// The metadata group's id ([`Source::group_id`]); absent for a group from before the ids.
    group: Mutex<Read<String>>,
    /// A key a client writes and deletes as a restore's write of it is about to commit (after
    /// the restore checked the key, before its commit applies: ST-34).
    before_commit: Mutex<Option<String>>,
    /// A key a client writes and deletes while a restore's bytes of it come (after the check
    /// before the download, before the check before the commit).
    during_download: Mutex<Option<String>>,
    /// A group with a node that does not read protocol 6 yet: the restore commits without
    /// PutIfAbsent.
    pub(super) before_protocol_6: Mutex<bool>,
    /// The bytes of each key's body written and not committed yet.
    pending: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The bodies given up ([`RestoreTarget::abort`]).
    aborts: Mutex<u32>,
    /// Each body written in parts: its key and whether its completion was absent-only.
    in_parts: Mutex<Vec<(String, bool)>>,
    /// What [`Source::purge_policy`] answers: how long a purge stays in the copy, and a hold.
    /// None leave the copy at once, the rule of every test that is not about the grace.
    purge_policy: Mutex<(Secs, bool)>,
    /// What [`Source::trash`] answers.
    trash: Mutex<Trash>,
    /// Where [`Source::snapshot_now`] cuts snapshots to (a directory that lives as long as the test
    /// does); none: this source cannot, as a `Source` that does not say.
    cut_dir: Mutex<Option<tempfile::TempDir>>,
    /// The snapshots [`Source::snapshot_now`] cut.
    cuts: Mutex<u32>,
    /// The monotonic clock this source gives the copier ([`Source::monotonic`]); none: the real one.
    mono: Mutex<Option<std::time::Instant>>,
    /// Whether this server's clock cannot be trusted now ([`Source::clock_untrusted`]).
    clock_untrusted: Mutex<bool>,
    /// What the node answers an ask for a snapshot with when it cannot cut one; none: it cuts.
    ask_error: Mutex<Option<String>>,
    /// The asks the copier made ([`Source::snapshot_now`]), cut or not.
    asks: Mutex<u32>,
    /// How often the copier had the newest snapshot read and hashed ([`Source::snapshot`]).
    hashed: Mutex<u32>,
}

impl Mem {
    pub(super) fn new() -> Mem {
        Mem {
            db: Mutex::new(MetaDb::open_memory().unwrap()),
            bytes: Mutex::new(BTreeMap::new()),
            snapshot: Mutex::new(None),
            index: Mutex::new(0),
            leads_for: Mutex::new(usize::MAX),
            wrote: Mutex::new(Vec::new()),
            broken: Mutex::new(Default::default()),
            group: Mutex::new(Read::Absent),
            before_commit: Mutex::new(None),
            during_download: Mutex::new(None),
            before_protocol_6: Mutex::new(false),
            pending: Mutex::new(BTreeMap::new()),
            aborts: Mutex::new(0),
            in_parts: Mutex::new(Vec::new()),
            purge_policy: Mutex::new((Secs::ZERO, false)),
            trash: Mutex::new(Trash::always()),
            cut_dir: Mutex::new(None),
            cuts: Mutex::new(0),
            mono: Mutex::new(None),
            clock_untrusted: Mutex::new(false),
            ask_error: Mutex::new(None),
            asks: Mutex::new(0),
            hashed: Mutex::new(0),
        }
    }

    /// This source cuts a snapshot when the copier asks for one (a node does: REVIEW28
    /// X-DELTA-NODE-DATA-4).
    fn cutting(self) -> Mem {
        *self.cut_dir.lock().unwrap() = Some(tempfile::tempdir().unwrap());
        self
    }

    /// A client's write and delete of `key` (bucket "b") at `at`: the key has a deleted version.
    fn client_put_delete(&self, key: &str, at: i64) {
        self.put(key, b"a client's", at);
        self.apply(RaftRequest::Delete {
            bucket: "b".into(),
            key: key.into(),
            at: at + 1,
            if_match: None,
        });
    }

    pub(super) fn apply(&self, req: RaftRequest) -> RaftResponse {
        let mut i = self.index.lock().unwrap();
        *i += 1;
        let mut db = self.db.lock().unwrap();
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, *i, &req).unwrap();
        tx.commit().unwrap();
        r
    }

    /// A version with the ETag a single-part upload of `body` has (its MD5), which a restore
    /// checks the bytes against.
    fn put(&self, key: &str, body: &[u8], at: i64) -> u64 {
        self.put_md5(key, body, at)
    }

    /// A version whose ETag is the MD5 of its bytes, as a single-part upload's is.
    fn put_md5(&self, key: &str, body: &[u8], at: i64) -> u64 {
        let mut md5 = crate::util::Md5::default();
        md5.update(body);
        self.put_etag(key, body, at, &azlin_proto::hex(&md5.finish()))
    }

    fn put_etag(&self, key: &str, body: &[u8], at: i64, etag: &str) -> u64 {
        let r = self.apply(RaftRequest::Put {
            bucket: "b".into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(body.len() as u64),
                etag: etag.into(),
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
}

impl Source for Mem {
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

    async fn purge_policy(&self) -> (Secs, bool) {
        *self.purge_policy.lock().unwrap()
    }

    fn trash(&self) -> Trash {
        self.trash.lock().unwrap().clone()
    }

    async fn purges_waiting(&self, seq: i64) -> Result<u64, String> {
        let max = self.db.lock().unwrap().purges_max_seq().unwrap();
        Ok(u64::try_from(max.saturating_sub(seq)).unwrap_or(0))
    }

    async fn snapshot(&self) -> Option<crate::s3d::meta::sm::VerifiedSnapshot> {
        *self.hashed.lock().unwrap() += 1;
        self.snapshot.lock().unwrap().clone()
    }

    async fn snapshot_index(&self) -> Option<u64> {
        self.snapshot.lock().unwrap().as_ref()?.index
    }

    async fn snapshot_cut_at(&self) -> Option<UnixSecs> {
        let cut_at = self.snapshot.lock().unwrap().as_ref()?.cut_at;
        cut_at.map(UnixSecs::on)
    }

    async fn applied_index(&self) -> Option<u64> {
        Some(*self.index.lock().unwrap())
    }

    fn monotonic(&self) -> std::time::Instant {
        self.mono
            .lock()
            .unwrap()
            .unwrap_or_else(std::time::Instant::now)
    }

    async fn clock_untrusted(&self) -> bool {
        *self.clock_untrusted.lock().unwrap()
    }

    async fn snapshot_now(&self) -> Result<(), String> {
        *self.asks.lock().unwrap() += 1;
        if let Some(e) = self.ask_error.lock().unwrap().clone() {
            return Err(e);
        }
        let dir = self.cut_dir.lock().unwrap();
        let Some(dir) = dir.as_ref() else {
            return Ok(());
        };
        let mut cuts = self.cuts.lock().unwrap();
        *cuts += 1;
        let path = dir.path().join(format!("cut-{}.db", *cuts));
        self.db
            .lock()
            .unwrap()
            .vacuum_into(&path)
            .map_err(|e| e.to_string())?;
        let blake3 = crate::s3d::meta::sm::file_blake3(&path).map_err(|e| e.to_string())?;
        *self.snapshot.lock().unwrap() = Some(crate::s3d::meta::sm::VerifiedSnapshot {
            path,
            index: Some(*self.index.lock().unwrap()),
            blake3,
            cut_at: None,
        });
        Ok(())
    }

    async fn group_id(&self) -> Read<String> {
        self.group.lock().unwrap().clone()
    }

    async fn writer(&self, row: &VersionRow) -> Result<Option<String>, String> {
        self.db
            .lock()
            .unwrap()
            .writer(&row.bucket, &row.key, row.version)
            .map_err(|e| e.to_string())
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
        c.get(&object_path("b", "a", v1), None, ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"first")),
        "the overwritten version stays restorable"
    );
    assert_eq!(
        c.get(&object_path("b", "a", v2), None, ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"second"))
    );
    let side = c
        .get(
            &sidecar_path(&object_path("b", "a", v2)),
            None,
            ByteSize::mib(1),
        )
        .await
        .unwrap()
        .unwrap();
    let side: Sidecar = serde_json::from_slice(&side).unwrap();
    assert_eq!(
        (side.bucket.as_str(), side.key.as_str(), side.version),
        ("b", "a", v2)
    );
    // the retention purges the overwritten version: the copy keeps it for the grace period
    // (REVIEW28 B4-5) and drops it only once that has passed
    *src.purge_policy.lock().unwrap() = (PURGE_GRACE, false);
    src.apply(RaftRequest::Retention {
        at: 10_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 9_000)],
    });
    let early = round(&src, &c, &mut st, 10_000 + 3_600).await.unwrap();
    assert_eq!(early.purged, 0, "a purge an hour old stays in the copy");
    assert!(
        c.get(&object_path("b", "a", v1), None, ByteSize::mib(1))
            .await
            .unwrap()
            .is_some(),
        "the purged version is still in the copy"
    );
    round(&src, &c, &mut st, 10_000 + PURGE_GRACE.to_i64() + 1)
        .await
        .unwrap();
    assert_eq!(
        c.get(&object_path("b", "a", v1), None, ByteSize::mib(1))
            .await
            .unwrap(),
        None
    );
    assert!(c
        .get(&object_path("b", "a", v2), None, ByteSize::mib(1))
        .await
        .unwrap()
        .is_some());
    assert!(dav.lock().unwrap().files.contains_key("/copy/cursor.json"));
    assert_eq!(st.lag.get(), 0);
}

/// REVIEW28 B4-5: a hold keeps every purge in the copy whatever its age (the operator saw a purge
/// that was not meant), and lifting it lets them go; and the grace is a policy of the node, not
/// of the round: a grace of zero is the old behaviour.
#[tokio::test]
async fn b4_5_a_hold_keeps_every_purge_in_the_copy_whatever_the_age() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let v1 = src.put("a", b"first", 100);
    src.put("a", b"second", 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.apply(RaftRequest::Retention {
        at: 10_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 9_000)],
    });
    // a year later, held: nothing leaves the copy
    *src.purge_policy.lock().unwrap() = (PURGE_GRACE, true);
    let year = 10_000 + 365 * 86_400;
    let held = round(&src, &c, &mut st, year).await.unwrap();
    assert_eq!(held.purged, 0);
    assert_eq!(Source::purges_waiting(&src, st.purge_seq).await, Ok(1));
    assert!(c
        .get(&object_path("b", "a", v1), None, ByteSize::mib(1))
        .await
        .unwrap()
        .is_some());
    // the hold lifted, the grace long past: it goes
    *src.purge_policy.lock().unwrap() = (PURGE_GRACE, false);
    let freed = round(&src, &c, &mut st, year + 1).await.unwrap();
    assert_eq!(freed.purged, 1);
    assert_eq!(Source::purges_waiting(&src, st.purge_seq).await, Ok(0));
    assert_eq!(
        c.get(&object_path("b", "a", v1), None, ByteSize::mib(1))
            .await
            .unwrap(),
        None
    );
}

/// The notice for a burst of purges: none within the limit or when it is off; the text names the
/// count, the grace in days and the way to stop it, and no key or bucket.
#[test]
fn b4_5_a_burst_of_purges_is_noticed() {
    let grace = PURGE_GRACE;
    assert_eq!(purge_burst_notice(10_000, PURGE_BURST, grace, None), None);
    assert_eq!(purge_burst_notice(5_000_000, 0, grace, None), None, "off");
    let n = purge_burst_notice(10_001, PURGE_BURST, grace, Some(Secs::hours(30)))
        .expect("over the limit");
    assert_eq!(n.kind, EventKind::OffsitePurgeBurst, "a paged kind");
    let text = n.text;
    assert!(
        text.contains("10001 purged versions")
            && text.contains("14 days")
            && text.contains("the oldest purged 30 h ago")
            && text.contains(PURGE_HOLD_KEY),
        "{text}"
    );
    // an oldest that did not read leaves the example out and the count stays
    let bare = purge_burst_notice(10_001, PURGE_BURST, grace, None).expect("over the limit");
    assert!(!bare.text.contains("the oldest purged"), "{}", bare.text);
}

/// REVIEW28 B4-5: the grace and its ceiling are one constant each and the days the design doc names
/// (OFFSITE.md "How long the copy keeps what"), and the grace is the 14 days a drive's deleted
/// versions are kept by default (azlin-token's drive and pool defaults, `retention_days` 14), so a
/// purge nobody meant can be stopped in the time its owner could have undeleted the files.
#[test]
fn b4_5_the_grace_and_its_ceiling_are_the_days_the_design_doc_names() {
    let doc = include_str!("../../../../docs/OFFSITE.md");
    let (grace, ceiling) = (PURGE_GRACE.get() / 86_400, PURGE_GRACE_MAX.get() / 86_400);
    assert_eq!(
        grace, 14,
        "the default retention of a drive's deleted versions"
    );
    assert_eq!(PURGE_GRACE.get() % 86_400, 0);
    assert!(
        doc.contains(&format!("| purged versions | {grace} days more")),
        "the table of how long the copy keeps what says {grace} days"
    );
    assert!(
        doc.contains(&format!("{grace} days after the server purged it"))
            && doc.contains(&format!("at most {ceiling} days")),
        "the doc names the grace and its ceiling of {ceiling} days"
    );
    // the restore paragraph itself names it (the doc names the days on three lines: a test of
    // "anywhere" could not fail), and the check fails on a paragraph that does not
    assert!(
        restore_paragraph_names_the_grace(doc, grace),
        "the restore paragraph names the grace"
    );
    assert!(
        !restore_paragraph_names_the_grace(
            "A restore ends with a report that is whole only when it lacks nothing.\n\nThe grace is 14 days elsewhere (14 days).",
            14
        ),
        "a paragraph that does not name it fails the check"
    );
    assert!(
        !restore_paragraph_names_the_grace("no restore paragraph at all (14 days)", 14),
        "a doc without the paragraph fails it"
    );
    // the burst notice and the page's todo say the same days
    let text = purge_burst_notice(PURGE_BURST + 1, PURGE_BURST, PURGE_GRACE, None)
        .expect("a burst")
        .text;
    assert!(text.contains(&format!("{grace} days")), "{text}");
}

/// Whether the doc's restore paragraph (the one that begins "A restore ends with a report") names the
/// purge grace in days, as "purge grace (N days)".
fn restore_paragraph_names_the_grace(doc: &str, grace: u64) -> bool {
    doc.split("\n\n")
        .find(|p| p.starts_with("A restore ends with a report"))
        .is_some_and(|p| p.contains(&format!("purge grace ({grace} days)")))
}

/// Rule 15 for the two fields REVIEW28 X-DELTA-NODE-DATA-4 added to the cursor the copy and this
/// server keep: a cursor written before them reads with both unset (an old writer), a new one that
/// has neither writes the document an older reader always saw, one that has them round-trips, and a
/// reader that does not know them (the struct has no `deny_unknown_fields`) takes the rest.
#[test]
fn x_delta_node_data_4_the_snapshot_fields_of_the_cursor_are_additive() {
    let before = CopyState {
        snapshot_index: Some(4),
        copied_objects: 3,
        ..CopyState::default()
    };
    let wire = serde_json::to_value(&before).unwrap();
    assert!(
        wire.get("snapshot_at").is_none() && wire.get("snapshot_asked_at").is_none(),
        "a cursor with neither field is the document of before: {wire}"
    );
    let old: CopyState = serde_json::from_value(wire).unwrap();
    assert_eq!((old.snapshot_at, old.snapshot_asked_at), (None, None));
    let now = CopyState {
        snapshot_at: Some(UnixSecs::new(5)),
        snapshot_asked_at: Some(UnixSecs::new(6)),
        ..before
    };
    let mut wire = serde_json::to_value(&now).unwrap();
    assert_eq!(
        serde_json::from_value::<CopyState>(wire.clone()).unwrap(),
        now
    );
    wire["a_field_of_a_later_release"] = serde_json::json!(1);
    assert!(serde_json::from_value::<CopyState>(wire).is_ok());
}

/// A node_config grace past 20 days is held to 20: the purge log keeps 30 days of rows, and a
/// copier that waits longer than that would never see them.
#[test]
fn b4_5_the_grace_stays_inside_the_purge_log() {
    assert!(PURGE_GRACE < PURGE_GRACE_MAX);
    assert!(
        PURGE_GRACE_MAX.get() < crate::s3d::meta::db::PURGE_LOG_SECS.get(),
        "the grace and the log's age"
    );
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
        cut_at: None,
    });
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 5000).await.unwrap();
    assert_eq!(st.snapshot_index, Some(7));
    let got = c
        .get(&snapshot_path(7), None, ByteSize::mib(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&got[..], b"sqlite bytes");
    let info = c
        .get(&sidecar_path(&snapshot_path(7)), None, ByteSize::mib(1))
        .await
        .unwrap()
        .unwrap();
    let info: serde_json::Value = serde_json::from_slice(&info).unwrap();
    assert_eq!(
        info["blake3"],
        azlin_proto::hex(blake3::hash(b"sqlite bytes").as_bytes())
    );
}

/// The key node.toml's `[offsite] key` names in the sealed tests.
const SEAL_KEY: [u8; 32] = [0x42; 32];

fn sealed_client(url: &str) -> DavClient {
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

/// M28: with `[offsite] key` nothing but the objects' own bytes (the client's ciphertext) reaches
/// the provider in the clear: the sidecars (bucket, key, headers, writer), the cursor (the last
/// key copied) and the metadata snapshots are sealed. The server opens them again, a client
/// without the key cannot, and the audit reads the sealed sidecars back and finds the copy whole.
/// n34: a share's write keeps its writer in its sidecar.
#[tokio::test]
async fn with_a_key_the_copys_metadata_reaches_the_provider_sealed() {
    let (url, dav) = dav_server().await;
    let c = sealed_client(&url);
    let src = Mem::new();
    let own = src.put_md5("photos/secret name.jpg", b"the client's ciphertext", 100);
    let r = src.apply(RaftRequest::Charged {
        share: "s1".into(),
        cap_bytes: 1 << 30,
        inner: Box::new(RaftRequest::Put {
            bucket: "b".into(),
            key: "shared/written by s1.txt".into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(3),
                etag: "e".into(),
                created_at: 101,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        }),
    });
    let RaftResponse::Written {
        version: shared, ..
    } = r
    else {
        panic!("{r:?}")
    };
    src.bytes.lock().unwrap().insert(shared, b"s1!".to_vec());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("snap-7.db");
    std::fs::write(&file, b"sqlite bytes naming photos/secret name.jpg").unwrap();
    *src.snapshot.lock().unwrap() = Some(crate::s3d::meta::sm::VerifiedSnapshot {
        path: file.clone(),
        index: Some(7),
        blake3: "ab".into(),
        cut_at: None,
    });
    let mut st = CopyState::default();
    let done = round(&src, &c, &mut st, 5000).await.unwrap();
    assert_eq!(done.objects, 2);
    assert!(
        !dir.path().join(SEALING_FILE).exists(),
        "the sealed snapshot's file beside the snapshot is gone"
    );
    let files = dav.lock().unwrap().files.clone();
    assert!(files.len() >= 6, "{:?}", files.keys());
    for (path, bytes) in &files {
        if path.ends_with(".obj") {
            continue;
        }
        assert!(seal::is_sealed(bytes), "{path} is not sealed");
        let text = String::from_utf8_lossy(bytes);
        for clear in ["secret name", "written by", "\"s1\"", "\"bucket\""] {
            assert!(!text.contains(clear), "{path} carries {clear} in the clear");
        }
    }
    // the server opens them: the cursor, the sidecars with the writer, the snapshot
    let back = load_remote_state(&c).await.unwrap().expect("the cursor");
    assert_eq!(back.cursor, st.cursor);
    let side = |v: u64, key: &str| sidecar_path(&object_path("b", key, v));
    let own_side: Sidecar = serde_json::from_slice(
        &c.get_meta(&side(own, "photos/secret name.jpg"), ByteSize::mib(1))
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(own_side.key, "photos/secret name.jpg");
    assert_eq!(own_side.writer, None, "the owner's");
    let shared_side: Sidecar = serde_json::from_slice(
        &c.get_meta(&side(shared, "shared/written by s1.txt"), ByteSize::mib(1))
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(shared_side.writer.as_deref(), Some("s1"), "n34");
    let snap = c
        .get(&snapshot_path(7), None, ByteSize::mib(1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        seal::open(
            Some(&SEAL_KEY),
            &snapshot_path(7),
            &snap,
            seal::PlainFiles::Refuse
        )
        .unwrap(),
        b"sqlite bytes naming photos/secret name.jpg"
    );
    // a client without the key reads nothing of it
    let e = client(&url)
        .get_meta(CURSOR, ByteSize::mib(1))
        .await
        .unwrap_err();
    assert!(matches!(e, DavError::Sealed(_)), "{e:?}");
    // the audit opens the sealed sidecars and finds the copy whole
    let s = audit_pass(&src, &c, &mut st, 6000, &audit_all()).await;
    assert_eq!((s.checked, s.found), (2, 0), "{s:?}");
    // a sidecar swapped into another object's place does not open there: a gap, written again
    let (a, b) = (
        format!("/copy/{}", side(own, "photos/secret name.jpg")),
        format!("/copy/{}", side(shared, "shared/written by s1.txt")),
    );
    {
        let mut d = dav.lock().unwrap();
        let other = d.files.get(&b).cloned().unwrap();
        d.files.insert(a.clone(), other);
    }
    let s = audit_pass(&src, &c, &mut st, 7000, &audit_all()).await;
    assert_eq!(s.found, 1, "{s:?}");
    assert!(
        matches!(s.gaps[0].kind, audit::GapKind::Damaged(_)),
        "{s:?}"
    );
}

/// TESTREVIEW27 (report 5, P3 on 6ddd7b6a): the `PlainFiles` rule was tested on `seal::open`
/// alone, so dropping node.toml's `[offsite] read_plain` on its way into the client the copier and
/// the restore use (`DavClient::new`, a group's `at`, `get_meta`, the snapshot's `open_file`)
/// failed nothing. Over the stand-in target, with a key: a plain cursor the provider put in place
/// of the sealed one is not believed (the copy starts again), also in a group's directory; a plain
/// sidecar is damage; a plain snapshot is passed over. With `read_plain = true` (a copy started
/// before the key) each reads as it is.
#[tokio::test]
async fn with_a_key_the_copys_plain_files_are_refused_unless_node_toml_says_read_plain() {
    let (url, _dav) = dav_server().await;
    let keyed = |read_plain: bool| {
        crate::util::install_crypto_provider();
        let cfg = azlin_proto::node_toml::OffsiteToml {
            url: Some(url.clone()),
            user: Some("u1".into()),
            password: Some("pw".into()),
            key: Some(azlin_proto::b64(&SEAL_KEY).into()),
            read_plain,
            ..Default::default()
        };
        DavClient::new(
            &cfg,
            crate::util::http::build_client(std::time::Duration::from_secs(30)),
        )
        .unwrap()
    };
    // what the provider puts there: plain files, through a client without the key
    let provider = client(&url);
    let state = CopyState {
        purge_seq: 3,
        copied_objects: 7,
        ..Default::default()
    };
    let cursor = serde_json::to_vec(&state).unwrap();
    provider.put_meta(CURSOR, &cursor).await.unwrap();
    provider.mkcol("g1/").await.unwrap();
    provider.at("g1/").put_meta(CURSOR, &cursor).await.unwrap();
    let side = sidecar_path(&object_path("b", "k", 9));
    provider
        .put_meta(&side, b"{\"bucket\":\"b\"}")
        .await
        .unwrap();
    // a plain snapshot beside a sealed .json naming its BLAKE3
    let snap = b"sqlite bytes from before the key";
    let info = serde_json::json!({ "blake3": azlin_proto::hex(blake3::hash(snap).as_bytes()) });
    keyed(false)
        .put_meta(
            &sidecar_path(&snapshot_path(5)),
            &serde_json::to_vec(&info).unwrap(),
        )
        .await
        .unwrap();
    provider
        .put_bytes(&snapshot_path(5), Bytes::from_static(snap))
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("snap.db");

    let strict = keyed(false);
    assert_eq!(
        load_remote_state(&strict).await.unwrap(),
        None,
        "a plain cursor"
    );
    assert_eq!(
        load_remote_state(&strict.at("g1/")).await.unwrap(),
        None,
        "a group's"
    );
    let e = strict.get_meta(&side, ByteSize::mib(1)).await.unwrap_err();
    assert!(matches!(e, DavError::Damaged(_)), "{e:?}");
    assert_eq!(newest_good_snapshot(&strict, &local).await.unwrap(), None);

    let before_key = keyed(true);
    assert_eq!(
        load_remote_state(&before_key).await.unwrap(),
        Some(state.clone())
    );
    assert_eq!(
        load_remote_state(&before_key.at("g1/")).await.unwrap(),
        Some(state)
    );
    assert_eq!(
        before_key
            .get_meta(&side, ByteSize::mib(1))
            .await
            .unwrap()
            .as_deref(),
        Some(&b"{\"bucket\":\"b\"}"[..])
    );
    assert_eq!(
        newest_good_snapshot(&before_key, &local).await.unwrap(),
        Some(5)
    );
    assert_eq!(std::fs::read(&local).unwrap(), snap);
}

/// R42: the copy cannot check a multipart object by its ETag; its sidecar keeps every chunk's
/// length and BLAKE3, and a restore's stream is checked against them: a changed byte ends it with an
/// error naming the chunk, the right bytes pass whole.
#[tokio::test]
async fn a_restore_checks_the_bytes_against_the_chunk_hashes_of_the_sidecar() {
    let body: Vec<u8> = (0..10_000u32).flat_map(|i| i.to_le_bytes()).collect();
    let (first, second) = body.split_at(20_000);
    let chunks = vec![
        ChunkHash {
            len: 20_000,
            blake3: azlin_proto::hex(blake3::hash(first).as_bytes()),
        },
        ChunkHash {
            len: 20_000,
            blake3: azlin_proto::hex(blake3::hash(second).as_bytes()),
        },
    ];
    let pieces = |b: &[u8]| -> BodyStream {
        let v: Vec<Result<Bytes, NodeError>> = b
            .chunks(7_000)
            .map(|p| Ok(Bytes::copy_from_slice(p)))
            .collect();
        Box::pin(futures::stream::iter(v))
    };
    let read = |s: BodyStream| async move {
        let mut s = s;
        let mut out = Vec::new();
        while let Some(p) = s.next().await {
            out.extend_from_slice(&p?);
        }
        Ok::<Vec<u8>, NodeError>(out)
    };
    let whole = read(checked_body(pieces(&body), chunks.clone(), "o".into())).await;
    assert_eq!(whole.unwrap(), body);
    let mut bad = body.clone();
    bad[30_000] ^= 1;
    let e = read(checked_body(pieces(&bad), chunks.clone(), "o".into()))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("chunk 1"), "{e}");
    let mut longer = body.clone();
    longer.push(0);
    assert!(read(checked_body(pieces(&longer), chunks, "o".into()))
        .await
        .is_err());
}

/// Sidecars written before n34 have no writer: they read as the owner's.
#[test]
fn a_sidecar_from_before_the_writer_reads_as_the_owners() {
    let old = r#"{"bucket":"b","key":"k","version":3,"size":1,"etag":"e","content_type":null,"user_meta":[],"created_at":0,"deleted_at":null,"cache_control":null,"content_disposition":null,"content_encoding":null}"#;
    let s: Sidecar = serde_json::from_str(old).unwrap();
    assert_eq!(s.writer, None);
    let mut with = s.clone();
    with.writer = Some("s1".into());
    let text = serde_json::to_string(&with).unwrap();
    assert!(text.contains(r#""writer":"s1""#), "{text}");
    assert!(!serde_json::to_string(&s).unwrap().contains("writer"));
}

#[test]
fn a_restore_takes_each_keys_newest_version_and_leaves_deleted_keys_deleted() {
    let side = |key: &str, version: u64, deleted: Option<i64>| Sidecar {
        bucket: "b".into(),
        key: key.into(),
        version,
        size: ByteSize::new(1),
        etag: "e".into(),
        content_type: None,
        user_meta: vec![],
        created_at: 0,
        deleted_at: deleted,
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        writer: None,
        chunks: Vec::new(),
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

// ---- the restore, key by key, into an in-memory server ----------------------------------------

/// A restore's target over the in-memory meta.db: [`restore_write`] runs on it as on the node;
/// a body is the bytes kept by key until its commit, the commit applies to the meta.db (the
/// node's leader would apply the same entry), a body in parts is committed as one Put.
impl RestoreTarget for Mem {
    async fn has_version(&self, bucket: &str, key: &str) -> Result<bool, String> {
        self.db
            .lock()
            .unwrap()
            .object(bucket, key, true)
            .map(|v| v.is_some())
            .map_err(|e| e.to_string())
    }

    async fn absent_only(&self) -> bool {
        !*self.before_protocol_6.lock().unwrap()
    }

    async fn charge(&self, _s: &Sidecar) -> Option<String> {
        None
    }

    async fn write_body(
        &self,
        s: &Sidecar,
        declared: u64,
        max_size: ByteSize,
        quota: QuotaCheck,
        body: BodyStream,
    ) -> Result<BodyWritten, String> {
        let bytes = read_all(body).await?;
        if ByteSize::of_len(bytes.len()) > max_size {
            return Err(format!(
                "{} bytes past the session's {}",
                bytes.len(),
                max_size.get()
            ));
        }
        assert_eq!(
            declared,
            s.size.get(),
            "the restore declares the object's length"
        );
        let mut md5 = crate::util::Md5::default();
        md5.update(&bytes);
        let size = ByteSize::of_len(bytes.len());
        self.pending.lock().unwrap().insert(s.key.clone(), bytes);
        let late = self.during_download.lock().unwrap().take();
        if let Some(key) = late {
            self.client_put_delete(&key, s.created_at + 1);
        }
        Ok(BodyWritten {
            chunks: Vec::new(),
            md5: azlin_proto::hex(&md5.finish()),
            sha256: String::new(),
            size,
            session: None,
            receipts: Vec::new(),
            quota,
        })
    }

    async fn write_in_parts(
        &self,
        s: &Sidecar,
        _share: Option<&str>,
        quota: QuotaCheck,
        body: BodyStream,
        absent_only: bool,
    ) -> Result<RaftResponse, String> {
        let bytes = read_all(body).await?;
        self.in_parts
            .lock()
            .unwrap()
            .push((s.key.clone(), absent_only));
        self.pending.lock().unwrap().insert(s.key.clone(), bytes);
        let put = RaftRequest::Put {
            bucket: s.bucket.clone(),
            key: s.key.clone(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(s.size.get()),
                etag: s.etag.clone(),
                created_at: s.created_at,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: true,
            quota,
        };
        self.propose(restore_commit(put, absent_only)).await
    }

    async fn leads(&self) -> bool {
        self.wrote.lock().unwrap().len() < *self.leads_for.lock().unwrap()
    }

    async fn look<R: Send + 'static>(
        &self,
        rows: impl FnOnce(&dyn RegistryRead) -> Result<R, StoreError> + Send + 'static,
    ) -> Result<R, String> {
        let db = self.db.lock().unwrap();
        let registry = SqlRegistry::new(&db.conn);
        rows(&registry).map_err(|why| registry.why(why).to_string())
    }

    async fn abort(&self, _written: &BodyWritten) {
        *self.aborts.lock().unwrap() += 1;
        self.pending.lock().unwrap().clear();
    }

    async fn propose(&self, req: RaftRequest) -> Result<RaftResponse, String> {
        let late = self.before_commit.lock().unwrap().take();
        if let Some(key) = late {
            self.client_put_delete(&key, 1);
        }
        if matches!(req, RaftRequest::Registry { .. }) {
            return Ok(self.apply(req));
        }
        let key = entry_key(&req);
        let r = self.apply(req);
        let body = self.pending.lock().unwrap().remove(&key);
        if let (RaftResponse::Written { version, .. }, Some(body)) = (&r, body) {
            self.bytes.lock().unwrap().insert(*version, body);
            self.wrote.lock().unwrap().push(key);
        }
        Ok(r)
    }
}

/// Every byte of `body`.
async fn read_all(body: BodyStream) -> Result<Vec<u8>, String> {
    let mut body = body;
    let mut bytes = Vec::new();
    while let Some(piece) = body.next().await {
        bytes.extend_from_slice(&piece.map_err(|e| e.to_string())?);
    }
    Ok(bytes)
}

/// The key a restore's commit writes.
fn entry_key(req: &RaftRequest) -> String {
    match req {
        RaftRequest::Put { key, .. } | RaftRequest::Commit { key, .. } => key.clone(),
        RaftRequest::PutIfAbsent { inner } | RaftRequest::Charged { inner, .. } => entry_key(inner),
        other => panic!("not a restore's commit: {other:?}"),
    }
}

/// `len` bytes no other seed gives.
pub(super) fn payload(seed: &str, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    blake3::Hasher::new()
        .update(seed.as_bytes())
        .finalize_xof()
        .fill(&mut out);
    out
}

/// The bytes `m` serves for `key` in bucket "b" now: its current version's; none when the key
/// has no live version.
fn stored(m: &Mem, key: &str) -> Option<Vec<u8>> {
    let meta = m.db.lock().unwrap().object("b", key, false).unwrap()?;
    m.bytes.lock().unwrap().get(&meta.version).cloned()
}

/// Everything the copy at `c` holds put back into `dst` as [`restore`] does it for one group:
/// the copy's newest snapshot that checks (downloaded to `local`), each bucket directory's
/// sidecars with the snapshot's deletions, each key's newest live version through
/// [`restore_one`]. What came of each key it tried.
async fn restore_into(
    dst: &Mem,
    c: &DavClient,
    local: &std::path::Path,
) -> BTreeMap<String, Restored> {
    let snapshot = newest_good_snapshot(c, local)
        .await
        .unwrap()
        .map(|index| (index, local.to_path_buf()));
    let mut out = BTreeMap::new();
    for b in c.list("objects/").await.unwrap() {
        let (mut sides, unread) = bucket_sidecars(c, &b).await.unwrap();
        assert!(unread.is_empty(), "sidecars that did not read: {unread:?}");
        apply_tombstones(&snapshot, &mut sides).await.unwrap();
        let live = newest_live_across(sides.into_iter().map(|s| (0, s)).collect());
        for (_, s) in live {
            let r = restore_one(dst, c, &s).await.unwrap();
            out.insert(s.key.clone(), r);
        }
    }
    out
}

/// A version's sidecar as the copy holds it.
async fn sidecar_of(c: &DavClient, key: &str, version: u64) -> Sidecar {
    let raw = c
        .get(
            &sidecar_path(&object_path("b", key, version)),
            None,
            ByteSize::mib(1),
        )
        .await
        .unwrap()
        .expect("a sidecar in the copy");
    serde_json::from_slice(&raw).unwrap()
}

/// TESTREVIEW27 (offsite.rs:2789): the restore's If-None-Match looked at live versions only, so
/// a second `POST /admin/offsite/restore` (after a first that reported a failure, say) brought
/// back every key a client deleted since the first. A key with any version here, a deleted one
/// too, is newer than the copy: the second run passes over it and writes nothing.
#[tokio::test]
async fn a_second_restore_brings_back_no_key_deleted_after_the_first() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let (a, k) = (payload("a", 3_000), payload("k", 5_000));
    src.put("a", &a, 100);
    src.put("k", &k, 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("restore-snapshot.db");
    // the server that took the lost one's place: the first restore puts both keys back
    let dst = Mem::new();
    let first = restore_into(&dst, &c, &local).await;
    assert_eq!(first.get("a"), Some(&Restored::Written));
    assert_eq!(first.get("k"), Some(&Restored::Written));
    assert_eq!(stored(&dst, "a"), Some(a.clone()));
    assert_eq!(stored(&dst, "k"), Some(k.clone()));
    // a client deletes k; the copy still has it live (no snapshot in the copy knows the delete)
    let r = dst.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "k".into(),
        at: 300,
        if_match: None,
    });
    assert_eq!(r, RaftResponse::Deleted { existed: true });
    assert_eq!(stored(&dst, "k"), None);
    let versions = dst.db.lock().unwrap().versions("b", "k").unwrap().len();
    // the operator runs the restore again
    let second = restore_into(&dst, &c, &local).await;
    assert_eq!(
        second.get("k"),
        Some(&Restored::Newer),
        "the delete is newer than the copy"
    );
    assert_eq!(second.get("a"), Some(&Restored::Newer));
    assert_eq!(stored(&dst, "k"), None, "the deleted key stays deleted");
    assert_eq!(stored(&dst, "a"), Some(a));
    assert_eq!(
        dst.db.lock().unwrap().versions("b", "k").unwrap().len(),
        versions,
        "nothing was written under k"
    );
}

/// TESTREVIEW27 (offsite.rs:2609): what a restore puts back, checked byte for byte. The copy is
/// the copier's own; its snapshot (taken after a delete and a purge, with no copier round after
/// it) keeps the deleted and the purged key out although their sidecars say live; versions newer
/// than the snapshot keep what their sidecars say.
#[tokio::test]
async fn an_offsite_restore_puts_back_every_live_key_byte_for_byte_and_no_deleted_one() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let (a1, a2) = (payload("a1", 4_096), payload("a2", 70_000));
    let (d, p) = (payload("d", 1_500), payload("p", 2_500));
    src.put("a", &a1, 100);
    src.put("a", &a2, 101);
    let vd = src.put("d", &d, 102);
    let vp = src.put("p", &p, 103);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    // d is deleted, p deleted and purged; the copy's sidecars still say live
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "d".into(),
        at: 5_000,
        if_match: None,
    });
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "p".into(),
        at: 150,
        if_match: None,
    });
    src.apply(RaftRequest::Retention {
        at: 6_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 1_000)],
    });
    assert!(src
        .db
        .lock()
        .unwrap()
        .object("b", "p", true)
        .unwrap()
        .is_none());
    assert!(src
        .db
        .lock()
        .unwrap()
        .object("b", "d", true)
        .unwrap()
        .is_some());
    assert_eq!(sidecar_of(&c, "d", vd).await.deleted_at, None);
    assert_eq!(sidecar_of(&c, "p", vp).await.deleted_at, None);
    // the copy's snapshot of that moment
    let dir = tempfile::tempdir().unwrap();
    let snap = dir.path().join("snap.db");
    src.db.lock().unwrap().vacuum_into(&snap).unwrap();
    let index = *src.index.lock().unwrap();
    let blake3 = crate::s3d::meta::sm::file_blake3(&snap).unwrap();
    let verified = VerifiedSnapshot {
        path: snap,
        index: Some(index),
        blake3,
        cut_at: None,
    };
    upload_snapshot(&c, &verified, 7_000).await.unwrap();
    let dst = Mem::new();
    let got = restore_into(&dst, &c, &dir.path().join("restore-1.db")).await;
    assert_eq!(
        got.keys().cloned().collect::<Vec<_>>(),
        vec!["a".to_string()],
        "d (deleted) and p (purged) stay out"
    );
    assert_eq!(stored(&dst, "a"), Some(a2.clone()), "the newest version");
    assert_eq!(stored(&dst, "d"), None);
    assert_eq!(stored(&dst, "p"), None);
    // versions after the snapshot: n live, x deleted before it was copied
    let n = payload("n", 9_000);
    let vn = src.put("n", &n, 7_100);
    let vx = src.put("x", &payload("x", 800), 7_200);
    assert!(vn > index && vx > index);
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "x".into(),
        at: 7_300,
        if_match: None,
    });
    round(&src, &c, &mut st, 8_000).await.unwrap();
    assert!(sidecar_of(&c, "x", vx).await.deleted_at.is_some());
    let fresh = Mem::new();
    let got = restore_into(&fresh, &c, &dir.path().join("restore-2.db")).await;
    assert_eq!(
        got.keys().cloned().collect::<Vec<_>>(),
        vec!["a".to_string(), "n".to_string()]
    );
    assert_eq!(stored(&fresh, "a"), Some(a2));
    assert_eq!(stored(&fresh, "n"), Some(n));
    for gone in ["d", "p", "x"] {
        assert_eq!(stored(&fresh, gone), None, "{gone}");
    }
}

/// Rounds of the copier during a dispute and after it. The copy has more snapshots than it keeps, and a purged version
/// whose grace is over. RED when the round does not ask: the oldest snapshots or the purged version go, and a restore may need
/// them. iso/mutants/S1112-snapshots.patch and S1112-copy-purges.patch take the two questions out.
#[tokio::test]
async fn snapshots_and_purged_versions_stay_in_the_copy_during_a_dispute() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let dir = tempfile::tempdir().unwrap();
    let src = Mem::new();
    let v = src.put("a", &payload("a", 3_000), 100);
    let path = dir.path().join("snap.db");
    src.db.lock().unwrap().vacuum_into(&path).unwrap();
    let blake3 = crate::s3d::meta::sm::file_blake3(&path).unwrap();
    let cut = |index: u64| {
        *src.snapshot.lock().unwrap() = Some(VerifiedSnapshot {
            path: path.clone(),
            index: Some(index),
            blake3: blake3.clone(),
            cut_at: None,
        });
    };
    let snapshots = || async {
        let listed = c.list("meta/").await.unwrap();
        listed.iter().filter(|n| n.ends_with(".db")).count()
    };
    let object = object_path("b", "a", v);
    let copied = || async {
        let most = ByteSize::mib(1);
        c.get(&object, None, most).await.unwrap().is_some()
    };
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    assert!(copied().await);
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "a".into(),
        at: 300,
        if_match: None,
    });
    src.apply(RaftRequest::Retention {
        at: 400,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 350)],
    });
    src.trash.lock().unwrap().may_delete = MayDelete::No(crate::s3d::store::shard::a_dispute());
    let most = u64::try_from(KEEP_SNAPSHOTS).unwrap();
    for index in 101..=102 + most {
        cut(index);
        // as if an hour had gone by
        st.snapshot_at = None;
        round(&src, &c, &mut st, 1_000).await.unwrap();
    }
    assert!(snapshots().await >= KEEP_SNAPSHOTS + 2);
    assert!(copied().await);

    // settled at 1000: the grace of 100 seconds counts from there, although the purge was at 400
    *src.trash.lock().unwrap() = Trash {
        may_delete: MayDelete::Yes,
        anew_from: Some(1_000),
    };
    *src.purge_policy.lock().unwrap() = (Secs::new(100), false);
    cut(103 + most);
    st.snapshot_at = None;
    round(&src, &c, &mut st, 1_099).await.unwrap();
    assert_eq!(snapshots().await, KEEP_SNAPSHOTS);
    assert!(copied().await, "a second is left");
    round(&src, &c, &mut st, 1_100).await.unwrap();
    assert!(!copied().await);
}

/// RED when a program that breaks the rows is noticed on Friday and the copy has nothing from before Monday any more, or when the copy keeps
/// each hour of a month.
#[test]
fn the_copy_keeps_the_newest_snapshots_and_the_last_one_of_each_day() {
    let hour = 3_600i64;
    // one for each hour of forty days, the index a hundred for each
    let first_day = 20_000i64;
    let cuts: BTreeMap<u64, UnixSecs> = (0..40 * 24)
        .map(|n| {
            let at = first_day * 86_400 + i64::from(n) * hour;
            (100 * (u64::from(n.unsigned_abs()) + 1), UnixSecs::new(at))
        })
        .collect();
    let there: Vec<u64> = cuts.keys().copied().collect();
    let go = old_ones(&there, &cuts);
    let stay: Vec<u64> = there.iter().copied().filter(|n| !go.contains(n)).collect();
    // the newest 48 are the last two days, and 28 days before them have one each
    assert_eq!(stay.len(), KEEP_SNAPSHOTS + KEEP_DAYS - 2, "{stay:?}");
    assert_eq!(stay.last(), there.last());
    let last_of = |day: u64| 100 * 24 * (day + 1);
    for day in 10..38 {
        assert!(stay.contains(&last_of(day)), "the last one of day {day}");
    }
    assert!(!stay.contains(&last_of(9)), "it is more than 30 days old");
    assert!(go.is_sorted(), "the oldest goes first");
    // the same again: what stayed stays
    assert_eq!(old_ones(&stay, &cuts), Vec::<u64>::new());
}

/// RED when a snapshot of which nobody knows the time stays for good, or goes while it is one of the newest.
#[test]
fn a_snapshot_without_a_time_goes_when_it_is_no_longer_among_the_newest() {
    let there: Vec<u64> = (1..=50).collect();
    assert_eq!(old_ones(&there, &BTreeMap::new()), [1, 2]);
    // a time in the copier's state whose snapshot is not in the copy takes no day from one that is
    let same_day = UnixSecs::new(100);
    let cuts = BTreeMap::from([(1, same_day), (60, same_day)]);
    assert_eq!(old_ones(&there, &cuts), [2]);
}

/// The leader changes and the new one's node has the same snapshot, and an upload broke off between the two files of a snapshot. RED when a
/// snapshot that is there is sent once more, which the program beside the store refuses, or when half a one stays half.
#[tokio::test]
async fn a_snapshot_goes_up_once_and_half_a_one_is_made_whole() {
    let (url, dav) = dav_server().await;
    let c = beside(&url, None, 100);
    let dir = tempfile::tempdir().unwrap();
    let src = Mem::new();
    src.put("a", &payload("a", 3_000), 100);
    let index = snapshot_of(&src, &c, dir.path(), "snap.db", 300).await;
    let path = format!("/copy/{}", snapshot_path(index));
    let info = sidecar_path(&path);
    let held = |path: &str| dav.lock().unwrap().files.get(path).cloned();
    let (file, says) = (held(&path).unwrap(), held(&info).unwrap());
    let again = || async {
        let snapshot = VerifiedSnapshot {
            path: dir.path().join("snap.db"),
            index: Some(index),
            blake3: crate::s3d::meta::sm::file_blake3(&dir.path().join("snap.db")).unwrap(),
            cut_at: None,
        };
        upload_snapshot(&c, &snapshot, 500).await.unwrap();
    };
    again().await;
    assert!(held(&info).unwrap() == says, "it was written once more");
    for lost in [&path, &info] {
        dav.lock().unwrap().files.remove(lost);
        again().await;
        assert!(
            held(&path).unwrap() == file && held(&info).is_some(),
            "{lost}"
        );
    }
}

/// A busy node cuts a snapshot of its own every few minutes. RED when the copier uploads each of them, or reads one through each round.
#[tokio::test]
async fn the_copy_takes_one_snapshot_an_hour_however_many_the_node_cuts() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new().cutting();
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 1_000).await.unwrap();
    let first = st.snapshot_index;
    for minutes in [10u8, 59] {
        src.put("a", &[minutes; 100], 2_000 + i64::from(minutes));
        src.snapshot_now().await.unwrap();
        let now = 1_000 + 60 * i64::from(minutes);
        round(&src, &c, &mut st, now).await.unwrap();
        assert_eq!(st.snapshot_index, first, "{minutes} minutes later");
    }
    // The node cut its last one half an hour after that of the copy, and it cannot cut another one now. Its age is known without a look at it.
    *src.ask_error.lock().unwrap() = Some("the disk is full".into());
    let cut_at = |at: i64| {
        let mut snapshot = src.snapshot.lock().unwrap();
        snapshot.as_mut().unwrap().cut_at = Some(azlin_proto::units::UnixSecs::new(at));
    };
    cut_at(1_000 + 1_800);
    let hashed = *src.hashed.lock().unwrap();
    for minutes in 60..65 {
        let now = 1_000 + 60 * minutes;
        round(&src, &c, &mut st, now).await.unwrap();
    }
    assert_eq!(*src.hashed.lock().unwrap(), hashed);
    assert_eq!(st.snapshot_index, first);
    cut_at(1_000 + 3_600);
    round(&src, &c, &mut st, 1_000 + 3_900).await.unwrap();
    assert!(st.snapshot_index > first);
}

/// The copy lost its cursor, or it was damaged, and the copier begins at the first version. RED when each version that is in the copy already
/// counts as one that left it: the hour's files are used up after a few hundred, and the copy stands still for days. Two of the files were
/// deleted since they were copied.
#[tokio::test]
async fn a_lost_cursor_uses_up_none_of_the_files_that_may_leave() {
    let (url, dav) = dav_server().await;
    let c = beside(&url, None, 0);
    let src = Mem::new();
    let versions: Vec<u64> = (0..5)
        .map(|n| src.put(&format!("file {n}"), &[n; 500], 100 + i64::from(n)))
        .collect();
    round(&src, &c, &mut CopyState::default(), 200)
        .await
        .unwrap();
    for n in 1..3 {
        src.apply(RaftRequest::Delete {
            bucket: "b".into(),
            key: format!("file {n}"),
            at: 250,
            if_match: None,
        });
    }
    let mut before = dav.lock().unwrap().files.clone();
    let mut anew = CopyState::default();
    let done = round(&src, &c, &mut anew, 300).await.unwrap();
    assert_eq!((done.objects, anew.last_error.clone()), (5, None));
    assert_eq!(anew.cursor.version, *versions.last().unwrap());
    let mut after = dav.lock().unwrap().files.clone();
    for files in [&mut before, &mut after] {
        files.remove(&format!("/copy/{CURSOR}"));
    }
    assert!(before == after, "{:?}", after.keys());
}

/// The provider damaged a version and kept its length. RED when the good one does not take its place: a file with the same name and length is
/// taken for the same one, unless the audit has read it.
#[tokio::test]
async fn a_damaged_version_of_the_same_length_is_replaced() {
    let (url, dav) = dav_server().await;
    let c = beside(&url, None, 2);
    let src = Mem::new();
    let good = payload("a", 3_000);
    let version = src.put("a", &good, 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let path = format!("/copy/{}", object_path("b", "a", version));
    let spoil = || {
        let mut dav = dav.lock().unwrap();
        dav.files.get_mut(&path).unwrap()[7] ^= 1;
    };
    spoil();
    let rows = src.versions_after(&VersionCursor::default(), 1).await;
    let row = rows.unwrap().remove(0);
    let meta = src.version(&row).await.unwrap().unwrap();
    let put = |held: Held| copy_version(&src, &c, &row, &meta, held);
    assert!(put(Held::NothingOrGood).await.is_ok());
    assert!(dav.lock().unwrap().files[&path] != good);
    assert!(put(Held::Damaged).await.is_ok());
    assert!(dav.lock().unwrap().files[&path] == good);
    // and it counts, with its sidecar: the program lets two files leave within an hour
    let Err(CopyFailure::Later(why)) = put(Held::Damaged).await else {
        panic!("a third file left the copy");
    };
    assert!(why.contains("within the last hour"), "{why}");
    assert!(dav.lock().unwrap().files[&path] == good);
}

/// The daily export has older ones beside it that are past their days. RED when they go during a dispute, or right after it: the
/// question comes before each one, also when the dispute begins or ends in between. iso/mutants/S1112-exports.patch takes it out.
#[tokio::test]
async fn old_exports_stay_in_the_copy_during_a_dispute() {
    use crate::s3d::store::shard::a_dispute;
    use crate::s3d::turso_export::{plan_of, prune_old};
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let cfg = azlin_proto::node_toml::OffsiteToml {
        url: Some(url),
        env: Some("trial".into()),
        recipients: vec!["age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p".into()],
        ..Default::default()
    };
    let plan = plan_of(&cfg, azlin_proto::units::Days::new(1)).unwrap();
    let now = 1_791_590_400;
    let name = |ago: i64| azlin_proto::backup::file_name("trial", now - ago * 86_400);
    for ago in [0, 10, 11, 12] {
        let at = format!("{}{}", azlin_proto::backup::OFFSITE_DIR, name(ago));
        c.put_bytes(&at, Bytes::from_static(b"an export"))
            .await
            .unwrap();
    }
    let there = || async {
        let listed = c.list(azlin_proto::backup::OFFSITE_DIR).await.unwrap();
        listed.iter().filter(|n| n.ends_with(".azlb")).count()
    };
    let open = || Trash {
        may_delete: MayDelete::No(a_dispute()),
        anew_from: None,
    };
    let settled = |at: i64| Trash {
        may_delete: MayDelete::Yes,
        anew_from: Some(at),
    };
    assert_eq!(
        prune_old(&c, &plan, UnixSecs::new(now), open).await,
        [""; 0]
    );
    assert_eq!(there().await, 4);
    // the dispute comes up after the first one is gone
    let asked = std::sync::atomic::AtomicU32::new(0);
    let once = || match asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) {
        0 => Trash::always(),
        _ => open(),
    };
    assert_eq!(
        prune_old(&c, &plan, UnixSecs::new(now), once).await.len(),
        1
    );
    assert_eq!(there().await, 3);
    // settled today: the older ones get their days again
    assert_eq!(
        prune_old(&c, &plan, UnixSecs::new(now), || settled(now)).await,
        [""; 0]
    );
    let gone = prune_old(&c, &plan, UnixSecs::new(now), || settled(now - 86_400)).await;
    assert_eq!(gone.len(), 2);
    assert_eq!(there().await, 1);
}

// ---- REVIEW28 B4-2: a snapshot that could not be fetched is no snapshot passed over -----------------

/// The copy of two keys `a` and `d` with two snapshots: snapshot 1 (both live) and snapshot 2
/// (taken after `d` was deleted; the copier does not rewrite a sidecar for a delete, so snapshot
/// 2 is the only place the delete is in). The indexes of both, the source and the client.
async fn copy_with_two_snapshots(
    url: &str,
    dir: &std::path::Path,
) -> (Mem, DavClient, (u64, u64), Vec<u8>) {
    let c = client(url);
    let src = Mem::new();
    let (a, d) = (payload("a", 3_000), payload("d", 2_000));
    src.put("a", &a, 100);
    src.put("d", &d, 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let snapshot = |name: &str| {
        let snap = dir.join(name);
        src.db.lock().unwrap().vacuum_into(&snap).unwrap();
        let index = *src.index.lock().unwrap();
        let blake3 = crate::s3d::meta::sm::file_blake3(&snap).unwrap();
        (
            VerifiedSnapshot {
                path: snap,
                index: Some(index),
                blake3,
                cut_at: None,
            },
            index,
        )
    };
    let (first, i1) = snapshot("snap-a.db");
    // the cursor of the copy was written by the round at 200, and a snapshot of the copy is never
    // taken after the round whose cursor describes it (a verdict reads one that is as having no age:
    // X-DELTA-NODE5-5), so both go up before it
    upload_snapshot(&c, &first, 150).await.unwrap();
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "d".into(),
        at: 2_000,
        if_match: None,
    });
    let (second, i2) = snapshot("snap-b.db");
    assert!(i2 > i1, "the delete is a later log entry");
    upload_snapshot(&c, &second, 180).await.unwrap();
    (src, c, (i1, i2), a)
}

/// The provider says 503 for the newest snapshot, for good: the restore passed over it, took the
/// older snapshot's deletions (the delete of `d` is only in the newer one), brought `d` back and
/// reported "done, 0 failed". A fetch that failed is not a snapshot that did not check: the
/// restore stops, and writes nothing.
#[tokio::test]
async fn b4_2_a_snapshot_fetch_error_stops_the_restore_instead_of_passing_over_it() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, (_, newest), _) = copy_with_two_snapshots(&url, dir.path()).await;
    let c = c.with_limits_div(1000);
    dav.lock()
        .unwrap()
        .fail_get
        .insert(format!("/copy/{}", snapshot_path(newest)), (503, u32::MAX));
    let dst = Mem::new();
    let e = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect_err("the restore went on without the newest snapshot");
    assert!(e.contains("snap-") && e.contains("503"), "{e}");
    assert_eq!(stored(&dst, "d"), None, "the deleted key came back");
    assert_eq!(stored(&dst, "a"), None, "nothing was written");
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("restore-"))
        .collect();
    assert!(left.is_empty(), "downloads left on the disk: {left:?}");
}

/// A 503 that passes: the fetch is asked again, the newest snapshot is used, `d` stays deleted,
/// and the report is whole.
#[tokio::test]
async fn b4_2_a_503_that_passes_is_retried_and_the_newest_snapshot_is_used() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, (_, newest), a) = copy_with_two_snapshots(&url, dir.path()).await;
    let c = c.with_limits_div(1000);
    dav.lock()
        .unwrap()
        .fail_get
        .insert(format!("/copy/{}", snapshot_path(newest)), (503, 1));
    let dst = Mem::new();
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        stored(&dst, "d"),
        None,
        "the delete is in the newest snapshot"
    );
    assert_eq!(stored(&dst, "a"), Some(a));
    assert!(report.passes().is_ok(), "{report:?}");
    assert!(report.unverified.is_empty() && report.passed_over.is_empty());
}

/// A snapshot that cannot be written here (no room, a path in the way) is this server's problem,
/// not a damaged snapshot: the restore stops instead of taking an older one.
#[tokio::test]
async fn b4_2_a_snapshot_that_cannot_be_written_here_fails_the_restore() {
    let (url, _dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, _, _) = copy_with_two_snapshots(&url, dir.path()).await;
    // the file the first group's snapshot goes to is a directory
    std::fs::create_dir(dir.path().join("restore-snapshot-0.db")).unwrap();
    let dst = Mem::new();
    let e = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect_err("the restore went on without a snapshot it could not write");
    assert!(e.contains("restore-snapshot-0.db"), "{e}");
    assert_eq!(stored(&dst, "d"), None);
}

/// Snapshots in the copy and none checks (torn at the provider: no `.json`, nor a name that
/// reads): the restore would bring back everything deleted since each object was copied. It
/// stops, unless the operator accepts that; accepted, the report says so and does not pass.
#[tokio::test]
async fn b4_2_no_snapshot_that_checks_is_unverified() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    {
        let mut d = dav.lock().unwrap();
        d.dirs.insert("/copy/meta/".into());
        d.files
            .insert(format!("/copy/{}", snapshot_path(7)), vec![1, 2, 3]);
    }
    let dir = tempfile::tempdir().unwrap();
    let dst = Mem::new();
    let e = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect_err("a restore on a copy no snapshot of which checks");
    assert!(
        e.contains("no snapshot of the copy checks") && e.contains(ACCEPT_UNVERIFIED_KEY),
        "{e}"
    );
    assert_eq!(stored(&dst, "a"), None);
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions {
            accept_unverified_deletions: true,
            ..RestoreOptions::default()
        },
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(report.done, 1, "{report:?}");
    assert_eq!(report.unverified.len(), 1, "{report:?}");
    assert!(report.unverified[0].contains("no snapshot checks"));
    assert_eq!(report.passed_over.len(), 1, "{report:?}");
    let why = report
        .passes()
        .expect_err("an unverified restore is not whole");
    assert!(why.contains("cannot confirm"), "{why}");
}

/// The login in the recovery kit can only read. The provider says 403 to everything that writes, and the copy comes back all the same.
#[tokio::test]
async fn a_login_that_can_only_read_is_enough_for_a_restore() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, _c, _, a) = copy_with_two_snapshots(&url, dir.path()).await;
    dav.lock().unwrap().only_reads = true;
    // a client that has seen nothing of the target yet
    let kit = client(&url);
    let refused = kit.put_bytes("probe", Bytes::from_static(b"x")).await;
    assert!(refused.is_err(), "the login writes");
    let dst = Mem::new();
    let options = RestoreOptions::default();
    let report = restore_with(&dst, &kit, None, options, dir.path(), &|_| {}).await;
    assert!(report.unwrap().passes().is_ok());
    assert_eq!(stored(&dst, "a"), Some(a));
}

/// A typing error in the address. "Nothing to restore" would be a green report about a storage that is gone.
#[tokio::test]
async fn an_address_without_a_copy_is_no_empty_copy() {
    let (root, _dav) = dav_server_empty().await;
    let dir = tempfile::tempdir().unwrap();
    let options = RestoreOptions::default();
    let nowhere = client(&format!("{root}cpoy/"));
    let refused = restore_with(&Mem::new(), &nowhere, None, options, dir.path(), &|_| {}).await;
    let why = refused.expect_err("a restore out of nothing");
    assert!(why.contains("there is no copy at"), "{why}");
}

/// A snapshot torn at the provider is passed over for the older one, said (the report keeps the
/// line), and the restore is whole: the torn newest snapshot of a server that died mid-upload is
/// the normal disaster and must still fall back to the one before (an hour older than the one
/// that tore: the copier refreshes it hourly). Whole is not "nothing was deleted since": the deletion
/// only the newer snapshot recorded comes back, and the report that calls the restore whole says so
/// (X-DELTA-NODE5-7).
#[tokio::test]
async fn b4_2_a_torn_newest_snapshot_is_passed_over_and_the_report_names_it() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, (_, newest), a) = copy_with_two_snapshots(&url, dir.path()).await;
    dav.lock()
        .unwrap()
        .files
        .remove(&format!("/copy/{}", sidecar_path(&snapshot_path(newest))));
    let dst = Mem::new();
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(stored(&dst, "a"), Some(a));
    assert_eq!(report.passed_over.len(), 1, "{report:?}");
    assert!(report.passed_over[0].contains("no .json"), "{report:?}");
    assert!(report.unverified.is_empty());
    // the object only the NEWER (torn) snapshot records as deleted came back, and the line says so
    assert!(
        stored(&dst, "d").is_some(),
        "an object deleted only in the newer snapshot comes back from the older one"
    );
    let line = report
        .passes()
        .expect("a fall back to the snapshot before loses no object");
    // the bound names its base, the copy's last round (the copier's round at 200 here, as `copy_with_two_snapshots`
    // ran it), and says that the deletions made after that round come back too (X-DELTA-OFFSITE4-2)
    assert_eq!(report.last_round, Some(UnixSecs::new(200)), "{report:?}");
    assert!(
        line.contains("deletions made since the copy's snapshot come back: up to 3 h before the copy's last round at 1970-01-01T00:03:20Z, and every deletion the server made after that round"),
        "{line}"
    );
    let left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with("restore-"))
        .collect();
    assert!(left.is_empty(), "downloads left on the disk: {left:?}");
}

/// What a snapshot means for the restore, from what the copy says of itself (REVIEW28 B4-2, as
/// `judge_snapshot` read it; [`restore_verdict`] is its one judge now).
#[test]
fn b4_2_a_snapshot_far_behind_the_copy_s_last_round_is_a_note_and_a_missing_one_a_refusal() {
    let found = |index: Option<u64>, listed: usize, taken_at: Option<i64>| {
        Read::Found(SnapshotPick {
            index,
            listed,
            passed_over: vec![],
            taken_at: taken_at.map(UnixSecs::new),
        })
    };
    let copy = |updated_at: i64, snapshot_index: Option<u64>| CopyState {
        updated_at,
        snapshot_index,
        ..CopyState::default()
    };
    let hour = 3_600;
    // a snapshot of the last hours: nothing to say
    let fresh = restore_verdict(
        "g",
        &found(Some(5), 3, Some(1_000)),
        Some(&copy(1_000 + 2 * hour, Some(5))),
        true,
        Accept::No,
    );
    assert_eq!(fresh, Verdict::Whole);
    // two hours behind the copy's last round is within the limit: nothing
    assert_eq!(
        restore_verdict(
            "g",
            &found(Some(5), 3, Some(1_000)),
            Some(&copy(1_000 + 2 * hour, Some(5))),
            true,
            Accept::No,
        ),
        Verdict::Whole
    );
    // two days and an hour behind: a note for the report
    let Verdict::NotWhole(late) = restore_verdict(
        "g",
        &found(Some(5), 3, Some(1_000)),
        Some(&copy(1_000 + 4 * hour, Some(5))),
        true,
        Accept::No,
    ) else {
        panic!("a snapshot two days behind is not whole");
    };
    assert!(
        late.contains("snapshot 5") && late.contains("49 h older"),
        "{late}"
    );
    // X-DELTA-NODE5-7: no time in its .json (one from an older release): its age cannot be told,
    // which is no whole (it read as Whole for a snapshot of any age)
    let Verdict::NotWhole(no_time) = restore_verdict(
        "g",
        &found(Some(5), 1, None),
        Some(&copy(1_000_000, Some(5))),
        true,
        Accept::No,
    ) else {
        panic!("a snapshot with no time is not whole");
    };
    assert!(no_time.contains("no time in its .json"), "{no_time}");
    // the copy's own state does not read (its cursor is missing or damaged), with a snapshot that checks
    let Verdict::NotWhole(no_copy) =
        restore_verdict("g", &found(Some(5), 3, Some(1_000)), None, true, Accept::No)
    else {
        panic!("a snapshot whose age against the copy cannot be had is not whole");
    };
    assert!(no_copy.contains("does not read"), "{no_copy}");
    // the cursor names a newer snapshot than the one that checks (the newest is gone from the
    // provider, or damaged): the deletions of everything since come back
    let Verdict::NotWhole(newer) = restore_verdict(
        "g",
        &found(Some(5), 3, Some(1_000)),
        Some(&copy(1_000 + hour, Some(8))),
        true,
        Accept::No,
    ) else {
        panic!("a copy whose newest snapshot is gone is not whole");
    };
    assert!(
        newer.contains("names snapshot 8") && newer.contains("newest that checks is 5"),
        "{newer}"
    );
    // a cursor that names the snapshot that checks, or an older one, is as it was
    assert_eq!(
        restore_verdict(
            "g",
            &found(Some(5), 3, Some(1_000)),
            Some(&copy(1_000 + hour, Some(5))),
            true,
            Accept::No
        ),
        Verdict::Whole
    );
    // X-DELTA-NODE5-5: a snapshot taken AFTER the copy's last round (a clock that was wrong) has
    // no age; the saturating difference read 0 s and Whole
    let Verdict::NotWhole(ahead) = restore_verdict(
        "g",
        &found(Some(5), 3, Some(1_000 + 5 * hour)),
        Some(&copy(1_000, Some(5))),
        true,
        Accept::No,
    ) else {
        panic!("a snapshot from after the copy's last round is not whole");
    };
    assert!(
        ahead.contains("time is after the copy's last round"),
        "{ahead}"
    );
    // none listed although the cursor names one: refused, or noted when accepted
    let Verdict::Unknown(missing) = restore_verdict(
        "g",
        &found(None, 0, None),
        Some(&copy(10, Some(9))),
        true,
        Accept::No,
    ) else {
        panic!("the copy names a snapshot it does not list");
    };
    assert!(missing.contains("names snapshot 9"), "{missing}");
    let Verdict::NotWhole(accepted) = restore_verdict(
        "g",
        &found(None, 0, None),
        Some(&copy(10, Some(9))),
        true,
        Accept::DeletionsMayComeBack,
    ) else {
        panic!("accepted, the restore goes on and says so");
    };
    assert!(accepted.contains("every deletion since an object was copied comes back"));
    // a group without objects has nothing to restore
    assert_eq!(
        restore_verdict("g", &found(None, 4, None), None, false, Accept::No),
        Verdict::Whole
    );
}

/// REVIEW28 X-DELTA-NODE-DATA-4 and B4-2: the verdict of a group's deletions over every cell of its
/// table. A copy that holds objects and no snapshot at all was silent ("a young copy"): every
/// deletion since each object was copied came back and the report was whole; it is a stop now,
/// unless the operator accepts it. A look that failed is unknown, never damage and never absence.
#[test]
fn x_delta_node_data_4_the_verdict_has_a_cell_for_no_snapshot_and_for_an_unread_one() {
    let copy = CopyState {
        updated_at: 10,
        ..CopyState::default()
    };
    let none = || {
        Read::Found(SnapshotPick {
            index: None,
            listed: 0,
            passed_over: vec![],
            taken_at: None,
        })
    };
    // the young copy with objects and no snapshot: unknown (the old code: Whole, silent)
    let Verdict::Unknown(young) = restore_verdict("g", &none(), Some(&copy), true, Accept::No)
    else {
        panic!("a copy with objects and no snapshot reads as whole");
    };
    assert!(
        young.contains("no snapshot of the copy checks")
            && young.contains("no snapshot of it yet")
            && young.contains(ACCEPT_UNVERIFIED_KEY),
        "{young}"
    );
    // the same, accepted: not whole, and it says what comes back
    let Verdict::NotWhole(note) = restore_verdict(
        "g",
        &none(),
        Some(&copy),
        true,
        Accept::DeletionsMayComeBack,
    ) else {
        panic!("accepted, the restore goes on");
    };
    assert!(note.contains("every deletion since an object was copied comes back"));
    // the same copy with no objects: nothing to doubt
    assert_eq!(
        restore_verdict("g", &none(), Some(&copy), false, Accept::No),
        Verdict::Whole
    );
    // every snapshot listed is torn or damaged: no snapshot checks, and the lines name them
    let damaged = Read::Found(SnapshotPick {
        index: None,
        listed: 2,
        passed_over: vec![
            "snap-2.db: its bytes give BLAKE3 a, its .json says b".into(),
            "snap-1.db: no .json beside it".into(),
        ],
        taken_at: None,
    });
    let Verdict::Unknown(why) = restore_verdict("g", &damaged, Some(&copy), true, Accept::No)
    else {
        panic!("damaged snapshots are no evidence");
    };
    assert!(
        why.contains("BLAKE3") && why.contains("no .json"),
        "a damaged snapshot is named, not failed: {why}"
    );
    // a look that failed (a 503 after its retries, a timeout, a body cut off): unknown whatever
    // the operator accepted, and the sentence names what to do
    for accept in [Accept::No, Accept::DeletionsMayComeBack] {
        let failed = Read::Failed(
            "snapshot meta/snap-00000000000000000007.db: GET meta/snap-7.db: status 503".into(),
        );
        let Verdict::Unknown(why) = restore_verdict("g", &failed, Some(&copy), true, accept) else {
            panic!("a failed look is unknown");
        };
        assert!(
            why.contains("503") && why.contains("snap-") && why.contains("run the restore again"),
            "{why}"
        );
    }
    // a failed look is unknown for a group that lists no object too: it may have lost its
    // directory, which only the snapshot says (B4-4)
    assert!(matches!(
        restore_verdict("g", &Read::Failed("x".into()), None, false, Accept::No),
        Verdict::Unknown(_)
    ));
}

// ---- REVIEW28 X-DELTA-NODE-DATA-4: the copier takes the snapshot a restore's deletions come from ---------

/// `snapshot_due`, cell by cell: nothing is asked while the copy holds no version, the first
/// snapshot is asked for at once, an hourly refresh needs entries applied since, and the node is
/// not asked again within a quarter of an hour of the MONOTONIC clock. A stamp of the copy's own
/// that is ahead of the wall clock - a clock that stepped back, a leader whose clock is behind the
/// last one's - is as old as it can be, never fresh (X-DELTA-NODE5-5).
#[test]
fn x_delta_node_data_4_the_copier_asks_for_a_snapshot_when_the_copy_has_none_and_every_hour() {
    let now = 1_000_000i64;
    // a monotonic instant far enough from the origin to have asks before it
    let mono = std::time::Instant::now() + Duration::from_secs(86_400);
    let at = |ago: i64| Some(UnixSecs::new(now - ago));
    let copy =
        |version: u64, snapshot: Option<u64>, up_ago: Option<i64>, asked_ago: Option<u64>| {
            CopyState {
                cursor: VersionCursor {
                    version,
                    ..VersionCursor::default()
                },
                snapshot_index: snapshot,
                snapshot_at: up_ago.and_then(at),
                snapshot_asked: asked_ago.map(|s| mono - Duration::from_secs(s)),
                ..CopyState::default()
            }
        };
    let due =
        |st: &CopyState, applied: Option<u64>| snapshot_due(st, applied, UnixSecs::new(now), mono);
    let hour = SNAPSHOT_EVERY.to_i64();
    // no version copied: nothing to judge, nothing asked
    assert!(!due(&copy(0, None, None, None), Some(50)));
    // versions and no snapshot: asked, unless it was asked a moment ago
    assert!(due(&copy(5, None, None, None), Some(5)));
    assert!(!due(&copy(5, None, None, Some(300)), Some(5)));
    assert!(due(
        &copy(5, None, None, Some(SNAPSHOT_ASK_EVERY.get() + 1)),
        Some(5)
    ));
    // a snapshot up less than an hour ago: not asked however much was applied since
    assert!(!due(&copy(50, Some(10), Some(60), None), Some(9_999)));
    assert!(!due(&copy(50, Some(10), Some(hour - 1), None), Some(9_999)));
    // an hour old: asked when entries were applied after it, or the node cannot say
    assert!(due(&copy(50, Some(10), Some(hour), None), Some(11)));
    assert!(due(&copy(50, Some(10), Some(hour), None), None));
    assert!(
        !due(&copy(50, Some(10), Some(hour), None), Some(10)),
        "nothing applied since"
    );
    // ... and not twice in a quarter of an hour
    assert!(!due(&copy(50, Some(10), Some(hour), Some(60)), Some(11)));
    // a copy from a release that did not record the time: as old as it can be
    assert!(due(&copy(50, Some(10), None, None), Some(11)));
    // X-DELTA-NODE5-5: a snapshot time AHEAD of the clock is as old as it can be (a clock that
    // stepped back, a leader on a node whose clock is behind): asked when entries were applied
    // since, a second ahead and a year ahead alike; nothing applied since, nothing to ask
    for ahead in [1, 3_600, 365 * 86_400] {
        assert!(
            due(&copy(50, Some(10), Some(-ahead), None), Some(11)),
            "a snapshot {ahead} s ahead of the clock counts as fresh"
        );
        assert!(due(&copy(50, Some(10), Some(-ahead), None), None));
        assert!(!due(&copy(50, Some(10), Some(-ahead), None), Some(10)));
    }
    // the stored stamp of the last ask paces nothing: one ahead of the clock, or one a minute old
    // beside no monotonic ask, blocked every ask until the clock caught up
    let mut stamped = copy(50, Some(10), Some(hour), None);
    stamped.snapshot_asked_at = Some(UnixSecs::new(now + 365 * 86_400));
    assert!(due(&stamped, Some(11)), "an ask stamped a year ahead");
    stamped.snapshot_asked_at = Some(UnixSecs::new(now - 60));
    assert!(due(&stamped, Some(11)), "an ask stamped a minute ago");
}

/// X-DELTA-NODE5-5 through `round`, the function production calls, on a source whose clocks the
/// test moves. (1) The wall clock STEPS BACK a year after a snapshot went up (a node that started
/// under a failed time sync; a leader that moved to a node whose clock is behind): the copy's
/// snapshot time is ahead of it, which the old code read as 0 s old, and the ask for the hourly
/// refresh never came; a stored stamp of the last ask, ahead of the clock too, blocked it twice
/// over. (2) The quarter of an hour between two asks is the monotonic clock's: a node that cannot
/// cut one is asked again after 15 minutes of it whatever the wall clock did. (3) While the clock
/// cannot be trusted the copier asks nothing. On the old code (1) fails at the second `asks` count.
#[tokio::test]
async fn x_delta_node5_5_a_snapshot_ask_follows_the_monotonic_clock_and_reads_a_future_stamp_as_old(
) {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let year = 365 * 86_400i64;
    let t0 = 20 * year;
    let src = Mem::new().cutting();
    let base = std::time::Instant::now();
    let mono = |secs: u64| *src.mono.lock().unwrap() = Some(base + Duration::from_secs(secs));
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    mono(0);
    round(&src, &c, &mut st, t0).await.unwrap();
    assert_eq!(*src.asks.lock().unwrap(), 1, "the first round asks");
    assert_eq!(st.snapshot_at, Some(UnixSecs::new(t0)));
    // (1) a year back on the wall clock, entries applied, 16 minutes of monotonic time later
    src.put("b", &payload("b", 2_000), 4_000);
    mono(16 * 60);
    round(&src, &c, &mut st, t0 - year).await.unwrap();
    assert_eq!(
        *src.asks.lock().unwrap(),
        2,
        "a snapshot whose time is a year ahead of the clock is old: asked again"
    );
    assert_eq!(st.snapshot_at, Some(UnixSecs::new(t0 - year)));
    // (2) the node cannot cut one: asked, not again within a quarter of an hour of monotonic
    // time - the wall clock may do what it likes - and again after it
    *src.ask_error.lock().unwrap() = Some("no core running".into());
    src.put("c", &payload("c", 1_000), 5_000);
    mono(40 * 60);
    round(&src, &c, &mut st, t0 - year + 2 * 86_400)
        .await
        .unwrap();
    assert_eq!(
        *src.asks.lock().unwrap(),
        3,
        "a day old with entries since: asked"
    );
    mono(50 * 60);
    round(&src, &c, &mut st, t0 - 7 * year).await.unwrap();
    assert_eq!(
        *src.asks.lock().unwrap(),
        3,
        "ten minutes of monotonic time after the last ask, whatever the wall clock says"
    );
    mono(57 * 60);
    round(&src, &c, &mut st, t0 + 9 * year).await.unwrap();
    assert_eq!(*src.asks.lock().unwrap(), 4, "sixteen minutes after it");
    // (3) held while the clock cannot be trusted
    *src.clock_untrusted.lock().unwrap() = true;
    mono(80 * 60);
    round(&src, &c, &mut st, t0 + 9 * year + 3_600)
        .await
        .unwrap();
    assert_eq!(
        *src.asks.lock().unwrap(),
        4,
        "no ask while the time sync fails"
    );
    *src.clock_untrusted.lock().unwrap() = false;
    round(&src, &c, &mut st, t0 + 9 * year + 3_700)
        .await
        .unwrap();
    assert_eq!(*src.asks.lock().unwrap(), 5, "and again once it is trusted");
}

// ---- X-DELTA-NODE5-12: a failing ask for a snapshot, and one that ages, are seen ------------------

/// The pages the watcher opens from `node_events` rows of `kinds` on node n1 (the REAL consumer:
/// `watcher::facts_from`, `alerts::evaluate`).
fn pages_for(kinds: &[&str]) -> Vec<String> {
    use azlin_proto::alerts::{evaluate, Alert};
    use azlin_proto::hrana::{Rows, Value};
    let now = 1_800_000_000i64;
    let rows = |cols: &[&str], data: Vec<Vec<Value>>| Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows: data,
        ..Default::default()
    };
    let tables = azlin_proto::watcher::Tables {
        blocks: rows(
            &[
                "id",
                "name",
                "endpoint",
                "box_pubkey",
                "k",
                "m",
                "created_at",
            ],
            vec![azlin_proto::args![
                1i64,
                "b1",
                "https://b1.example",
                "pk",
                2i64,
                1i64,
                now - 90 * 86_400
            ]],
        ),
        nodes: rows(
            &[
                "id",
                "block_id",
                "slot",
                "name",
                "cluster_addr",
                "datacenter",
                "created_at",
            ],
            vec![azlin_proto::args![
                1i64,
                1i64,
                0i64,
                "n1",
                "203.0.113.9:7000",
                "DC-A",
                now - 30 * 86_400
            ]],
        ),
        events: rows(
            &["node_id", "kind", "at"],
            kinds
                .iter()
                .map(|k| azlin_proto::args![1i64, *k, now - 600])
                .collect(),
        ),
        ..Default::default()
    };
    let facts =
        azlin_proto::watcher::facts_from(&tables, now, Secs::new(120), Some(now + 3 * 86_400));
    evaluate(&facts).iter().map(Alert::key).collect()
}

/// `snapshot_judgement`, cell by cell: the node's one reading of the copy's newest snapshot, which
/// the status, the drill and the page share. Nothing is stale while nothing was copied, while the
/// node applied nothing after the snapshot (an idle cluster: its snapshot is as current as the
/// metadata), or while it is no older than the limit; it is stale once it is older than 3 h with
/// entries applied since (or the node cannot say), when its time cannot be aged (none, or ahead of
/// the clock), and for a copy with no snapshot once the asks have failed for as long.
#[test]
fn x_delta_node5_12_the_newest_snapshot_is_judged_once_for_the_status_the_drill_and_the_page() {
    let now = UnixSecs::new(1_000 * 86_400);
    let hour = 3_600i64;
    let copy =
        |version: u64, snapshot: Option<u64>, up_ago: Option<i64>, failing_for: Option<i64>| {
            CopyState {
                cursor: VersionCursor {
                    version,
                    ..VersionCursor::default()
                },
                snapshot_index: snapshot,
                snapshot_at: up_ago.map(|a| UnixSecs::new(now.get() - a)),
                snapshot_ask_failing: failing_for.map(|a| AskFailure {
                    since: UnixSecs::new(now.get() - a),
                    error: "no core running".into(),
                }),
                ..CopyState::default()
            }
        };
    let judge = |st: &CopyState, applied: Option<u64>| snapshot_judgement(st, applied, now);
    // nothing copied: nothing to judge
    assert!(!judge(&copy(0, None, None, Some(100 * hour)), Some(9)).stale);
    // a copy with versions and no snapshot: not stale for a young failure, stale at the limit
    assert!(!judge(&copy(5, None, None, None), Some(9)).stale);
    assert!(!judge(&copy(5, None, None, Some(2 * hour)), Some(9)).stale);
    assert!(judge(&copy(5, None, None, Some(3 * hour)), Some(9)).stale);
    // a snapshot inside the limit: its age, not stale however much was applied since
    let young = judge(&copy(5, Some(3), Some(2 * hour), None), Some(99));
    assert_eq!(young.age, Some(Secs::new(2 * 3_600)));
    assert!(!young.stale);
    assert!(!judge(&copy(5, Some(3), Some(3 * hour), None), Some(99)).stale);
    // older than the limit: stale when entries were applied since, or the node cannot say
    assert!(judge(&copy(5, Some(3), Some(3 * hour + 1), None), Some(4)).stale);
    assert!(judge(&copy(5, Some(3), Some(100 * hour), None), None).stale);
    // an idle cluster: nothing applied after the snapshot, so it is as current as the metadata
    assert!(!judge(&copy(5, Some(3), Some(100 * hour), None), Some(3)).stale);
    // no time, or a time ahead of the clock: no age, and stale (a future stamp is never fresh)
    let none = judge(&copy(5, Some(3), None, None), Some(4));
    assert!(none.age.is_none() && none.stale);
    let ahead = judge(&copy(5, Some(3), Some(-3_600), None), Some(4));
    assert!(ahead.age.is_none() && ahead.stale);
    assert!(!judge(&copy(5, Some(3), Some(-3_600), None), Some(3)).stale);
}

/// X-DELTA-NODE5-12 through `round`, the function production calls: a node that cannot cut a snapshot
/// (the ask fails every time) and a copy whose newest snapshot ages past 3 h while entries are
/// applied. The failed ask is IN THE STATE (it was one log line a quarter of an hour and nothing
/// else), the status fields read it, the notice says how old the snapshot is and what the node
/// answered, and the REAL consumer opens `offsite-snapshot-stale:n1` from the kind the producer chose;
/// a cluster that applied nothing since is not stale however old the snapshot; a snapshot cut at last
/// ends the spell. On the old code the state holds no failure and nothing is told: the first
/// assertion (`snapshot_ask_failing`) fails.
#[tokio::test]
async fn x_delta_node5_12_a_node_that_cannot_cut_a_snapshot_is_seen_by_the_status_and_the_page() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let year = 365 * 86_400i64;
    let t0 = 20 * year;
    let hour = 3_600i64;
    let src = Mem::new().cutting();
    let base = std::time::Instant::now();
    let mono = |minutes: u64| {
        *src.mono.lock().unwrap() = Some(base + std::time::Duration::from_secs(60 * minutes))
    };
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    mono(0);
    round(&src, &c, &mut st, t0).await.unwrap();
    let first = st.snapshot_index.expect("the first snapshot went up");
    assert!(st.snapshot_ask_failing.is_none());
    // the node can no longer cut one, and entries are applied
    *src.ask_error.lock().unwrap() = Some("no core running".into());
    src.put("b", &payload("b", 2_000), 200);
    let applied = src.applied_index().await;
    assert!(applied.is_some_and(|a| a > first));
    // two hours on: asked, refused. The failure is kept; a snapshot of 2 h is inside the limit
    mono(30);
    round(&src, &c, &mut st, t0 + 2 * hour).await.unwrap();
    let failing = st
        .snapshot_ask_failing
        .clone()
        .expect("the failed ask is in the state");
    assert_eq!(failing.since, UnixSecs::new(t0 + 2 * hour));
    assert_eq!(failing.error, "no core running");
    let at = |h: i64| UnixSecs::new(t0 + h * hour);
    let (age, stale, error) = snapshot_status(&st, applied, at(2));
    assert_eq!(age, Some(Secs::new(2 * 3_600)));
    assert_eq!(
        (stale, error.as_deref()),
        (Some(false), Some("no core running"))
    );
    assert!(snapshot_stale_notice(&st, applied, at(2)).is_none());
    // five hours on: asked again, refused again (the spell started at the first refusal); the
    // snapshot is older than 3 h and entries were applied since: stale
    mono(50);
    round(&src, &c, &mut st, t0 + 5 * hour).await.unwrap();
    assert_eq!(
        st.snapshot_ask_failing.as_ref().map(|f| f.since),
        Some(UnixSecs::new(t0 + 2 * hour)),
        "the spell is the first failure's"
    );
    let (age, stale, error) = snapshot_status(&st, applied, at(5));
    assert_eq!(age, Some(Secs::new(5 * 3_600)));
    assert_eq!(
        (stale, error.as_deref()),
        (Some(true), Some("no core running"))
    );
    let notice = snapshot_stale_notice(&st, applied, at(5)).expect("a stale snapshot is told");
    assert_eq!(notice.kind, EventKind::OffsiteSnapshotStale);
    assert_eq!(notice.kind.class(), azlin_proto::events::EventClass::Paged);
    assert!(
        notice.text.contains("is 5 h old")
            && notice.text.contains("no core running")
            && notice.text.contains("could not call it whole"),
        "{}",
        notice.text
    );
    // the REAL consumer opens the page from the kind the producer chose; a kind nobody reads does not
    let pages = pages_for(&[notice.kind.as_str()]);
    assert!(
        pages.contains(&"offsite-snapshot-stale:n1".to_string()),
        "{pages:?}"
    );
    assert!(
        !pages_for(&["offsite_error"])
            .iter()
            .any(|k| k.starts_with("offsite-snapshot")),
        "a kind nobody reads opens no snapshot page"
    );
    // an idle cluster: nothing was applied after the snapshot, so it is not stale however old
    let (_, idle, _) = snapshot_status(&st, Some(first), at(200));
    assert_eq!(idle, Some(false));
    // the node cuts one at last: the spell is over and the status says so
    *src.ask_error.lock().unwrap() = None;
    mono(70);
    round(&src, &c, &mut st, t0 + 7 * hour).await.unwrap();
    assert!(st.snapshot_ask_failing.is_none());
    let (age, stale, error) = snapshot_status(&st, src.applied_index().await, at(7));
    assert_eq!((age, stale, error), (Some(Secs::new(0)), Some(false), None));
}

/// X-DELTA-OFFSITE4-3: a node that ACCEPTS the ask and cuts nothing. The real ask (`trigger().snapshot()`)
/// returns once the node has the command; a build that fails after (a full disk, a quick check) leaves the
/// node's snapshot where it was and the node answered Ok all the same. The copy held versions and no
/// snapshot, no ask ever failed, so it was never stale and nothing paged. Through `round`, with a source
/// that says Ok and cuts nothing: asks that leave the node's snapshot where it was are counted, two in a row
/// are a spell of their own (in the state, the status and the notice); the copy that has held versions
/// without a snapshot for 3 h is stale whatever the asks answered, the notice names its age and the node's
/// non-answer, and the real watcher opens the page. A copy that holds no version is never stale, and one ask
/// that left the node where it was is no spell. On the old code the state holds no spell and the copy is
/// never stale: the first assertion about the spell fails.
#[tokio::test]
async fn x_delta_offsite4_3_a_node_that_accepts_the_ask_and_cuts_nothing_is_stale_and_says_so() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let year = 365 * 86_400i64;
    let (t0, hour) = (20 * year, 3_600i64);
    let src = Mem::new();
    let base = std::time::Instant::now();
    let mono = |minutes: u64| {
        *src.mono.lock().unwrap() = Some(base + std::time::Duration::from_secs(60 * minutes))
    };
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    // the first round: the copy holds a version and no snapshot, and the first ask is accepted
    mono(0);
    round(&src, &c, &mut st, t0).await.unwrap();
    assert_eq!(st.held_without_snapshot_since, Some(UnixSecs::new(t0)));
    assert!(st.snapshot_ask_failing.is_none() && st.snapshot_index.is_none());
    assert_eq!(*src.asks.lock().unwrap(), 1);
    // one more ask that left the node where it was is no spell
    mono(20);
    round(&src, &c, &mut st, t0 + 20 * 60).await.unwrap();
    assert_eq!(st.snapshot_idle_asks, 1);
    assert!(st.snapshot_ask_failing.is_none(), "one ask: {st:?}");
    // two in a row: the node accepts and cuts nothing, and the state says so
    mono(40);
    round(&src, &c, &mut st, t0 + 40 * 60).await.unwrap();
    let spell = st
        .snapshot_ask_failing
        .clone()
        .expect("two asks that cut nothing are a spell of their own");
    assert!(
        spell.error.contains("accepted the ask and cut nothing")
            && spell.error.contains("is still missing"),
        "{}",
        spell.error
    );
    let applied = src.applied_index().await;
    let at = |h: i64| UnixSecs::new(t0 + h * hour);
    // two hours on: inside the limit, the spell kept
    mono(2 * 60);
    round(&src, &c, &mut st, t0 + 2 * hour).await.unwrap();
    assert_eq!(
        st.snapshot_ask_failing.as_ref().map(|f| f.since),
        Some(UnixSecs::new(t0 + 40 * 60)),
        "the spell is the first note's"
    );
    let (age, stale, _) = snapshot_status(&st, applied, at(2));
    assert_eq!((age, stale), (None, Some(false)));
    assert!(snapshot_stale_notice(&st, applied, at(2)).is_none());
    // five hours on, the copy has held versions without a snapshot for longer than 3 h: stale
    mono(5 * 60);
    round(&src, &c, &mut st, t0 + 5 * hour).await.unwrap();
    let (age, stale, error) = snapshot_status(&st, applied, at(5));
    assert_eq!(
        (age, stale),
        (None, Some(true)),
        "stale after 3 h of no snapshot whatever the asks answered"
    );
    assert!(
        error
            .as_deref()
            .is_some_and(|e| e.contains("accepted the ask and cut nothing")),
        "{error:?}"
    );
    let notice = snapshot_stale_notice(&st, applied, at(5)).expect("a stale copy is told");
    assert_eq!(notice.kind, EventKind::OffsiteSnapshotStale);
    assert!(
        notice.text.contains("no snapshot for 5 h")
            && notice.text.contains("accepted the ask and cut nothing"),
        "{}",
        notice.text
    );
    let pages = pages_for(&[notice.kind.as_str()]);
    assert!(
        pages.contains(&"offsite-snapshot-stale:n1".to_string()),
        "{pages:?}"
    );
    // the controls: a copy that holds no version is never stale, however long its node cuts nothing
    let empty = Mem::new();
    let mut fresh = CopyState::default();
    mono(0);
    round(&empty, &c, &mut fresh, t0).await.unwrap();
    assert_eq!(fresh.held_without_snapshot_since, None);
    assert!(
        !snapshot_status(&fresh, empty.applied_index().await, at(100))
            .1
            .unwrap()
    );
}

/// X-DELTA-OFFSITE4-3, the copy's own want: a copy that holds versions and no snapshot is stale after three
/// hours of it whatever the asks answered (the node may accept every ask and cut nothing, so no failed ask
/// ever starts a clock). The judgement over the state, cell by cell: young, at the limit, long, nothing held,
/// a clock not started, a stamp ahead of the clock (no age to tell), and a snapshot that ends it. On the old
/// judgement a copy with no failed ask is never stale: the second assertion fails.
#[test]
fn x_delta_offsite4_3_versions_held_without_a_snapshot_for_three_hours_are_stale_whatever_the_asks_answered(
) {
    let now = UnixSecs::new(1_000 * 86_400);
    let hour = 3_600i64;
    let held = |version: u64, for_hours: Option<i64>| CopyState {
        cursor: VersionCursor {
            version,
            ..VersionCursor::default()
        },
        held_without_snapshot_since: for_hours.map(|h| UnixSecs::new(now.get() - h * hour)),
        ..CopyState::default()
    };
    let judge = |st: &CopyState| snapshot_judgement(st, Some(9), now);
    assert!(!judge(&held(5, Some(2))).stale, "inside the limit");
    assert!(judge(&held(5, Some(3))).stale, "at the limit");
    assert!(judge(&held(5, Some(500))).stale, "long");
    assert!(
        !judge(&held(0, Some(500))).stale,
        "nothing held, nothing wanted"
    );
    assert!(!judge(&held(5, None)).stale, "the clock is not started");
    assert!(
        !judge(&held(5, Some(-1))).stale,
        "a stamp ahead of the clock has no age to tell (the next round starts it again)"
    );
    let with_snapshot = CopyState {
        snapshot_index: Some(3),
        snapshot_at: Some(UnixSecs::new(now.get() - hour)),
        ..held(5, Some(100))
    };
    assert!(!judge(&with_snapshot).stale, "a snapshot ends it");
}

/// X-DELTA-OFFSITE4-3: a snapshot is as old as its CUT, not its upload. The copier uploaded the node's newest
/// snapshot the first time it saw its index and stamped it with the time of that round: a snapshot cut three
/// days ago, seen first now (a new leader, a copier that was away), counted as fresh, and the `.json`
/// carried that time for a restore's verdict. The node's info file records the cut now, and the copier stamps
/// the snapshot with it and keeps the upload time beside it. Through `round` with a node whose newest snapshot
/// was cut three days ago while entries were applied since: the state's time is the cut, the status reads the
/// copy as stale at once, and the `.json` carries both times. On the old code the state holds the upload's time
/// (first failing assertion: `snapshot_at`).
#[tokio::test]
async fn x_delta_offsite4_3_a_snapshot_is_as_old_as_its_cut_not_its_upload() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let (t0, day) = (20 * 365 * 86_400i64, 86_400i64);
    let dir = tempfile::tempdir().unwrap();
    let src = Mem::new();
    src.put("a", &payload("a", 3_000), 100);
    let snap = dir.path().join("snap.db");
    src.db.lock().unwrap().vacuum_into(&snap).unwrap();
    let index = *src.index.lock().unwrap();
    let blake3 = crate::s3d::meta::sm::file_blake3(&snap).unwrap();
    *src.snapshot.lock().unwrap() = Some(VerifiedSnapshot {
        path: snap,
        index: Some(index),
        blake3,
        cut_at: Some(UnixSecs::new(t0 - 3 * day)),
    });
    // entries applied since the cut
    src.put("b", &payload("b", 2_000), 200);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, t0).await.unwrap();
    assert_eq!(st.snapshot_index, Some(index), "the copier uploaded it");
    assert_eq!(
        st.snapshot_at,
        Some(UnixSecs::new(t0 - 3 * day)),
        "aged from its cut, not from the round that uploaded it"
    );
    let (age, stale, _) = snapshot_status(&st, src.applied_index().await, UnixSecs::new(t0));
    assert_eq!(
        (age, stale),
        (Some(Secs::new(3 * 86_400)), Some(true)),
        "stale at once"
    );
    // the .json carries both: the cut a restore ages its deletions by, and the upload
    let info = c
        .get(&sidecar_path(&snapshot_path(index)), None, ByteSize::mib(1))
        .await
        .unwrap()
        .unwrap();
    let info: serde_json::Value = serde_json::from_slice(&info).unwrap();
    assert_eq!(info["at"], t0 - 3 * day);
    assert_eq!(info["uploaded_at"], t0);
}

/// The new fields of the copy's state are additive: absent from a default state's document, read back
/// from one that has them, and a document from before them reads as none of them.
#[test]
fn x_delta_offsite4_3_the_new_fields_of_the_state_are_additive() {
    let none = serde_json::to_value(CopyState::default()).unwrap();
    for key in [
        "held_without_snapshot_since",
        "snapshot_asked_index",
        "snapshot_idle_asks",
    ] {
        assert!(none.get(key).is_none(), "{key} in {none}");
    }
    let st = CopyState {
        held_without_snapshot_since: Some(UnixSecs::new(9)),
        snapshot_asked_index: Some(4),
        snapshot_idle_asks: 2,
        ..CopyState::default()
    };
    let wire = serde_json::to_value(&st).unwrap();
    assert_eq!(wire["held_without_snapshot_since"], 9);
    assert_eq!(wire["snapshot_asked_index"], 4);
    assert_eq!(wire["snapshot_idle_asks"], 2);
    let back: CopyState = serde_json::from_value(wire).unwrap();
    assert_eq!(back, st);
    let old: CopyState = serde_json::from_value(none).unwrap();
    assert_eq!(old.held_without_snapshot_since, None);
    assert_eq!(old.snapshot_idle_asks, 0);
}

/// The failing spell is kept in the cursor: it reads back, and a cursor from before it (and the
/// monotonic stamp, which is never kept) reads as no spell.
#[test]
fn x_delta_node5_12_the_failing_spell_is_an_additive_field_of_the_cursor() {
    let st = CopyState {
        snapshot_ask_failing: Some(AskFailure {
            since: UnixSecs::new(5),
            error: "no core running".into(),
        }),
        snapshot_asked: Some(std::time::Instant::now()),
        ..CopyState::default()
    };
    let wire = serde_json::to_value(&st).unwrap();
    assert_eq!(
        wire["snapshot_ask_failing"],
        serde_json::json!({"since": 5, "error": "no core running"})
    );
    assert!(
        wire.get("snapshot_asked").is_none(),
        "the monotonic stamp is no state"
    );
    let back: CopyState = serde_json::from_value(wire).unwrap();
    assert_eq!(back.snapshot_ask_failing, st.snapshot_ask_failing);
    assert_eq!(back.snapshot_asked, None);
    // a cursor without the spell is the document of before, and reads as no spell
    let before = CopyState {
        snapshot_index: Some(4),
        copied_objects: 3,
        ..CopyState::default()
    };
    let wire = serde_json::to_value(&before).unwrap();
    assert!(wire.get("snapshot_ask_failing").is_none(), "{wire}");
    let old: CopyState = serde_json::from_value(wire).unwrap();
    assert_eq!(old.snapshot_ask_failing, None);
}

// ---- X-DELTA-NODE5-13 (b): the loop's notices, entered through the function the loop calls ---------

/// The hourly gate of the notices: said at once the first time, not again within the hour, again at
/// the hour; and a stamp of the last telling that is ahead of the clock (it stepped back) is due, not
/// fresh.
#[test]
fn x_delta_node5_13_a_notice_is_due_once_an_hour_and_a_future_stamp_is_due() {
    let t = 20 * 365 * 86_400i64;
    let due = |last: Option<i64>| notice_due(UnixSecs::new(t), last.map(UnixSecs::new));
    assert!(due(None), "never said");
    assert!(!due(Some(t)), "just said");
    assert!(!due(Some(t - 3_599)));
    assert!(due(Some(t - 3_600)));
    assert!(due(Some(t - 86_400)));
    assert!(
        due(Some(t + 1)),
        "said a second from now: the clock stepped back"
    );
    assert!(due(Some(t + 86_400 * 365)));
}

/// X-DELTA-NODE5-13 (b): `copier_loop`'s notices were entered by no test - deleting both `say_notice`
/// calls left every test green and B4-3 open again. Through `say_round_notices`, the function the loop
/// calls every round: a copy with purges waiting past the knob, a version set aside for seven hours and
/// a snapshot a hundred hours old while entries were applied says all three at the first round
/// (the lag is under its limit: not said), says nothing more within the hour, says all three again at
/// the hour, says nothing without a cursor (`keep` false), and says the snapshot's not while the clock
/// cannot be trusted. Mutants by hand, each seen red: deleting the `say_notice` of the burst, of the
/// set-aside versions or of the snapshot (the first assertion, naming the kind), the gate always true
/// (the "nothing more within the hour" assertion), `keep` ignored (the last).
#[tokio::test]
async fn x_delta_node5_13_the_loops_notices_are_said_once_an_hour_by_a_copier_with_a_cursor() {
    let src = Mem::new();
    for body in [&b"first"[..], b"second", b"third"] {
        src.put("a", body, 100);
    }
    src.apply(RaftRequest::Retention {
        at: 10_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 9_000)],
    });
    assert!(
        Source::purges_waiting(&src, 0).await.unwrap() >= 2,
        "setup: purges wait"
    );
    let t0 = 20 * 365 * 86_400i64;
    let state = CopyState {
        cursor: VersionCursor {
            version: 3,
            ..VersionCursor::default()
        },
        snapshot_index: Some(1),
        snapshot_at: Some(UnixSecs::new(t0 - 100 * 3_600)),
        unreadable: vec![SetAside {
            bucket: "b".into(),
            key: "k".into(),
            version: 7,
            size: ByteSize::new(4_096),
            created_at: 1,
            error: "chunk x: 3 of 6 shards readable".into(),
            since: t0 - 7 * 3_600,
            tries: 3,
            next_at: 0,
            refused: false,
        }],
        ..CopyState::default()
    };
    let knobs = NoticeKnobs {
        lag_alert: Secs::new(3_600),
        purge_burst: 1,
        set_aside: Secs::hours(6),
    };
    let kinds = || -> Vec<String> {
        let mut k: Vec<String> = crate::util::logging::tapped()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        k.sort();
        k
    };
    let all = [
        "offsite_purge_burst",
        "offsite_snapshot_stale",
        "offsite_unreadable",
    ];
    let mut said = Said::default();
    crate::util::logging::tap();
    say_round_notices(&src, &knobs, &state, true, UnixSecs::new(t0), &mut said).await;
    assert_eq!(kinds(), all, "the first round says all three");
    // a quarter of an hour on, and again at 59 minutes: nothing more
    for minutes in [15, 59] {
        crate::util::logging::tap();
        say_round_notices(
            &src,
            &knobs,
            &state,
            true,
            UnixSecs::new(t0 + minutes * 60),
            &mut said,
        )
        .await;
        assert_eq!(
            kinds(),
            Vec::<String>::new(),
            "{minutes} minutes on: nothing more"
        );
    }
    // at the hour: all three again
    crate::util::logging::tap();
    say_round_notices(
        &src,
        &knobs,
        &state,
        true,
        UnixSecs::new(t0 + 3_600),
        &mut said,
    )
    .await;
    assert_eq!(kinds(), all, "an hour on: again");
    // a copier whose state holds no real cursor says none of them (its lag alert is not tied to it)
    crate::util::logging::tap();
    say_round_notices(
        &src,
        &knobs,
        &state,
        false,
        UnixSecs::new(t0 + 7_200),
        &mut said,
    )
    .await;
    assert_eq!(kinds(), Vec::<String>::new(), "no cursor, no notice");
    // while this clock cannot be trusted the snapshot's notice is held, the others go on
    *src.clock_untrusted.lock().unwrap() = true;
    crate::util::logging::tap();
    say_round_notices(
        &src,
        &knobs,
        &state,
        true,
        UnixSecs::new(t0 + 7_300),
        &mut said,
    )
    .await;
    assert_eq!(
        kinds(),
        ["offsite_purge_burst", "offsite_unreadable"],
        "a clock that cannot be trusted holds the snapshot's notice"
    );
    // the lag alert is independent of the cursor and hourly like the others
    let late = CopyState {
        lag: Secs::new(7_200),
        last_error: Some("502 from the box".into()),
        ..CopyState::default()
    };
    let mut lag_said = Said::default();
    crate::util::logging::tap();
    say_round_notices(&src, &knobs, &late, false, UnixSecs::new(t0), &mut lag_said).await;
    assert_eq!(kinds(), ["offsite_lag"]);
    crate::util::logging::tap();
    say_round_notices(
        &src,
        &knobs,
        &late,
        false,
        UnixSecs::new(t0 + 600),
        &mut lag_said,
    )
    .await;
    assert_eq!(kinds(), Vec::<String>::new());
}

/// REVIEW28 X-DELTA-NODE-DATA-4: the copier asked the node for nothing, so the copy's only snapshot
/// came with the node's own cadence, one per 50,000 log entries: weeks at a quiet cluster's traffic.
/// Through `round`: the first round that copies a version asks for a snapshot and uploads it; a later
/// one within the hour does not ask; one after an hour with entries applied since asks again; one
/// after hours with nothing applied does not.
#[tokio::test]
async fn x_delta_node_data_4_a_round_takes_the_copys_snapshot_and_refreshes_it_hourly() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new().cutting();
    src.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    let hour = SNAPSHOT_EVERY.to_i64();
    // the monotonic clock the asks are paced on moves with the wall clock a test moves (an hour that
    // passes is an hour of both: the quarter of an hour between two asks is the monotonic one's)
    let base = std::time::Instant::now();
    let passed = |secs: i64| {
        *src.mono.lock().unwrap() = Some(base + std::time::Duration::from_secs(secs as u64))
    };
    passed(0);
    round(&src, &c, &mut st, 1_000).await.unwrap();
    assert_eq!(
        *src.cuts.lock().unwrap(),
        1,
        "the first round asked the node for a snapshot"
    );
    let first = st
        .snapshot_index
        .expect("the snapshot went up in the same round");
    assert_eq!(st.snapshot_at, Some(UnixSecs::new(1_000)));
    let listed = c.list("meta/").await.unwrap();
    assert!(
        listed.iter().any(|n| n == &format!("snap-{first:020}.db")),
        "{listed:?}"
    );
    // half an hour later, more written: no new ask, the hour is not over
    src.put("b", &payload("b", 2_000), 2_000);
    passed(1_800);
    round(&src, &c, &mut st, 1_000 + 1_800).await.unwrap();
    assert_eq!(*src.cuts.lock().unwrap(), 1);
    assert_eq!(st.snapshot_index, Some(first));
    // an hour and a half later: entries were applied since, so it asks again and uploads
    passed(hour + 1_800);
    round(&src, &c, &mut st, 1_000 + hour + 1_800)
        .await
        .unwrap();
    assert_eq!(*src.cuts.lock().unwrap(), 2);
    let second = st.snapshot_index.expect("the refresh went up");
    assert!(second > first, "{second} > {first}");
    assert_eq!(st.snapshot_at, Some(UnixSecs::new(1_000 + hour + 1_800)));
    // two hours on with nothing applied since: nothing to refresh
    passed(4 * hour);
    round(&src, &c, &mut st, 1_000 + 4 * hour).await.unwrap();
    assert_eq!(*src.cuts.lock().unwrap(), 2);
    assert_eq!(st.snapshot_index, Some(second));
}

/// A node that cannot cut a snapshot now (the ask fails) does not stop the round: the copy goes on,
/// the ask is remembered so the node is not asked every five seconds, and the restore says what the
/// copy lacks.
#[tokio::test]
async fn x_delta_node_data_4_a_snapshot_the_node_cannot_cut_does_not_stop_the_round() {
    struct Refusing(Mem);
    impl Source for Refusing {
        fn trash(&self) -> Trash {
            self.0.trash()
        }

        async fn versions_after(
            &self,
            after: &VersionCursor,
            limit: usize,
        ) -> Result<Vec<VersionRow>, String> {
            self.0.versions_after(after, limit).await
        }
        async fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
            self.0.version(row).await
        }
        async fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
            self.0.purges_after(seq, limit).await
        }
        async fn snapshot(&self) -> Option<crate::s3d::meta::sm::VerifiedSnapshot> {
            None
        }
        async fn snapshot_now(&self) -> Result<(), String> {
            Err("no core running".into())
        }
        fn read(&self, meta: &ObjectMeta) -> BodyStream {
            self.0.read(meta)
        }
    }
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Refusing(Mem::new());
    src.0.put("a", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    let done = round(&src, &c, &mut st, 1_000)
        .await
        .expect("a node that cannot cut a snapshot does not fail the round");
    assert_eq!(done.objects, 1);
    assert_eq!(st.snapshot_index, None);
    assert_eq!(st.snapshot_asked_at, Some(UnixSecs::new(1_000)));
}

/// REVIEW28 X-DELTA-NODE-DATA-4 end to end: a copy that holds objects and no snapshot (a copier
/// that cannot have one taken) stops the restore, which was silent and whole before; the operator may
/// accept it, and the report then says every deletion since the copy came back. A copy whose copier
/// took the snapshot restores whole with the deletion made after the first snapshot kept.
#[tokio::test]
async fn x_delta_node_data_4_a_restore_of_a_young_copy_stops_without_its_snapshot_and_is_whole_with_it(
) {
    let dir = tempfile::tempdir().unwrap();
    // 1. a copy with objects and no snapshot: the old code restored it, whole, deletions and all
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let a = payload("a", 3_000);
    src.put("a", &a, 100);
    src.put("d", &payload("d", 2_000), 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    assert_eq!(st.snapshot_index, None, "setup: this source cannot cut one");
    let dst = Mem::new();
    let e = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect_err("a copy with objects and no snapshot restored, and reported whole");
    assert!(
        e.contains("no snapshot of the copy checks")
            && e.contains("no snapshot of it yet")
            && e.contains(ACCEPT_UNVERIFIED_KEY),
        "{e}"
    );
    assert_eq!(stored(&dst, "a"), None, "nothing was written");
    // accepted: it goes on, and the report is not whole
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions {
            accept_unverified_deletions: true,
            ..RestoreOptions::default()
        },
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(report.unverified.len(), 1, "{report:?}");
    assert!(report.passes().is_err());
    // 2. a copy whose copier took the snapshot: the delete after it is in the refreshed one
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new().cutting();
    src.put("a", &a, 100);
    src.put("d", &payload("d", 2_000), 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "d".into(),
        at: 300,
        if_match: None,
    });
    // an hour and a minute later on both clocks: the quarter of an hour between two asks is the
    // monotonic clock's
    *src.mono.lock().unwrap() =
        Some(std::time::Instant::now() + Duration::from_secs(SNAPSHOT_EVERY.get() + 60));
    round(&src, &c, &mut st, 200 + SNAPSHOT_EVERY.to_i64() + 60)
        .await
        .unwrap();
    assert_eq!(*src.cuts.lock().unwrap(), 2);
    let fresh = Mem::new();
    let report = restore_with(
        &fresh,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(stored(&fresh, "a"), Some(a));
    assert_eq!(
        stored(&fresh, "d"),
        None,
        "the delete is in the refreshed snapshot"
    );
    assert!(report.passes().is_ok(), "{report:?}");
    assert!(report.unverified.is_empty(), "{report:?}");
}

// ---- REVIEW28 B4-2: a failed read is not a damaged snapshot ---------------------------------------

/// The provider answers a snapshot's `.json` so late that the client gives up, every time: the
/// restore is not done. It stops, names the snapshot, says to run it again, and writes nothing
/// (a timeout is a failed read; the code before a782d830 passed over the snapshot as if it were
/// torn and took the older one's deletions, reporting whole). Through `restore_with`, the function
/// `restore` and `start_restore` run; the state `start_restore` sets on this error is Failed.
#[tokio::test]
async fn b4_2_a_snapshot_fetch_that_times_out_ends_the_restore_not_done_naming_the_object() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, (_, newest), _) = copy_with_two_snapshots(&url, dir.path()).await;
    let c = c.with_limits_div(1000);
    dav.lock().unwrap().slow_get.insert(
        format!("/copy/{}", sidecar_path(&snapshot_path(newest))),
        600,
    );
    let dst = Mem::new();
    let e = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect_err("the restore went on without a snapshot it could not fetch");
    assert!(
        e.contains(&snapshot_path(newest)) && e.contains("run the restore again"),
        "the object and what to do: {e}"
    );
    assert_eq!(stored(&dst, "d"), None, "the deleted key came back");
    assert_eq!(stored(&dst, "a"), None, "nothing was written");
}

/// A snapshot whose bytes do not give the BLAKE3 its `.json` names is damaged, which is another
/// verdict than a failed fetch: it is passed over for the older one, the report names it, and the
/// restore ends (it is not an error). Both ways round the same snapshot: failed stops, damaged is
/// named.
#[tokio::test]
async fn b4_2_a_snapshot_whose_bytes_do_not_match_its_hash_is_damaged_and_named_not_failed() {
    let (url, dav) = dav_server().await;
    let dir = tempfile::tempdir().unwrap();
    let (_src, c, (_, newest), a) = copy_with_two_snapshots(&url, dir.path()).await;
    {
        let mut d = dav.lock().unwrap();
        let file = d
            .files
            .get_mut(&format!("/copy/{}", snapshot_path(newest)))
            .expect("the newest snapshot");
        let last = file.len() - 1;
        file[last] ^= 0xff;
    }
    let dst = Mem::new();
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .expect("a damaged snapshot is passed over, not a failed restore");
    assert_eq!(stored(&dst, "a"), Some(a));
    assert_eq!(report.passed_over.len(), 1, "{report:?}");
    assert!(
        report.passed_over[0].contains("its bytes give BLAKE3"),
        "{report:?}"
    );
}

// ---- the off-site repair of a lost placed chunk --------------------------------------------------

/// One server (id 1) with twelve shard disks in one datacenter, as the ingest tests build it: the
/// shards of a placed chunk land on the disks its placement names.
struct TwelveDisks {
    _dir: tempfile::TempDir,
    shards: Arc<crate::s3d::ingest::StoreShards>,
    view: Arc<crate::s3d::ingest::Placed>,
}

fn twelve_disks() -> TwelveDisks {
    use crate::s3d::store::faults::Faults;
    use crate::s3d::store::shard::index::IndexConfig;
    use crate::s3d::store::shard::reader::ReadConfig;
    use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};
    use azlin_proto::placement::liveness::OutSet;
    use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
    let key = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let mut m = azlin_proto::placement::fixture::first("test", Rule::ONE_SERVER, 0);
    m.epoch = 1;
    m.dcs.push(Dc {
        id: 1,
        name: "dc1".into(),
        metro: String::new(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "s1".into(),
        sign_pubkey: azlin_proto::b64(key.verifying_key().as_bytes()),
        cluster_addr: "127.0.0.1:1".into(),
        ..azlin_proto::placement::fixture::server(1, 1)
    });
    for id in 1..=12 {
        m.disks.push(Disk {
            id,
            server: 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m.meta_eligible = vec![1];
    let dir = tempfile::tempdir().unwrap();
    let specs = (1..=12)
        .map(|id| DiskSpec {
            id,
            dir: dir.path().join(format!("azlin-data{id}")),
            index: None,
            tag: format!("t{id}"),
        })
        .collect();
    let cfg = ShardConfig {
        volume_bytes: 64 << 20,
        preallocate: false,
        queue_bytes: 64 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 2,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        burnin: BurnInGate::Off,
    };
    let store = Arc::new(ShardStore::open(specs, key, Arc::new(Faults::default()), cfg).unwrap());
    let shards = Arc::new(crate::s3d::ingest::StoreShards {
        me: 1,
        store,
        cluster: None,
    });
    let view = Arc::new(crate::s3d::ingest::Placed::new(m, &OutSet::default()));
    TwelveDisks {
        _dir: dir,
        shards,
        view,
    }
}

/// TESTREVIEW27 (offsite.rs:2177): a placed chunk below four shards comes back from the copy: its
/// range of the copied version, checked against the chunk's BLAKE3, written as six new shards,
/// and it reads back as the bytes the client wrote. A range that is not the chunk's fails its
/// hash and writes nothing; a version the copy lacks is named as not in the copy.
#[tokio::test]
async fn a_lost_chunk_comes_back_from_the_copy_byte_for_byte() {
    use crate::s3d::ingest::{read_chunk, write_body};
    use azlin_proto::shard::ShardKey;
    let s = twelve_disks();
    let body = payload("a three-chunk object", 10 << 20);
    let pieces = vec![Ok::<Bytes, NodeError>(Bytes::from(body.clone()))];
    let w = write_body(
        s.shards.clone(),
        s.view.clone(),
        "drive-a",
        [9; 32],
        3,
        futures::stream::iter(pieces),
        azlin_proto::units::ByteSize::tib(1),
    )
    .await
    .unwrap();
    assert_eq!(w.chunks.len(), 3);
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let version = 7;
    c.put_bytes(
        &object_path("drive-a", "k", version),
        Bytes::from(body.clone()),
    )
    .await
    .unwrap();
    // chunk 1 loses three of its six shards: it no longer reads
    let lost = w.chunks[1].clone();
    let pg = azlin_proto::placement::pg_of(&lost.id);
    let cut: Vec<(u32, ShardKey)> = w
        .receipts
        .iter()
        .filter(|r| r.chunk == lost.id && r.pos < 3)
        .map(|r| {
            let key = ShardKey {
                pg,
                chunk: r.chunk,
                pos: r.pos,
            };
            (r.disk, key)
        })
        .collect();
    assert_eq!(cut.len(), 3);
    for (disk, key) in &cut {
        assert!(s.shards.store.delete(*disk, key).await.unwrap());
    }
    assert!(read_chunk(&s.shards, &s.view, &lost).await.is_err());
    let ctx = crate::s3d::placed::PlacedCtx {
        shards: s.shards.clone(),
    };
    let offset = u64::from(w.chunks[0].len);
    let at = |offset: u64, version: u64| ChunkUse {
        bucket: "drive-a".into(),
        key: "k".into(),
        version,
        offset,
        chunk: lost.clone(),
    };
    // a wrong range (chunk 0's bytes) does not hash to chunk 1: nothing is written
    let wrong = repair_chunk(&c, &ctx, &s.view, &at(0, version)).await;
    assert!(matches!(wrong, Err(Miss::Other(_))));
    for (disk, key) in &cut {
        assert_eq!(s.shards.store.has(Some(*disk), key).await.unwrap(), None);
    }
    assert!(read_chunk(&s.shards, &s.view, &lost).await.is_err());
    // a version the copy does not hold
    let absent = repair_chunk(&c, &ctx, &s.view, &at(offset, version + 1)).await;
    assert!(matches!(absent, Err(Miss::NotInCopy(_))));
    // the chunk's own range brings it back, byte for byte
    if let Err(e) = repair_chunk(&c, &ctx, &s.view, &at(offset, version)).await {
        panic!("{}", String::from(e));
    }
    let from = usize::try_from(offset).unwrap();
    let to = from + lost.len as usize;
    let back = read_chunk(&s.shards, &s.view, &lost).await.unwrap();
    assert_eq!(&back[..], &body[from..to]);
    for (disk, key) in &cut {
        assert!(
            s.shards
                .store
                .has(Some(*disk), key)
                .await
                .unwrap()
                .is_some(),
            "position {} is back on disk {disk}",
            key.pos
        );
    }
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
    assert_eq!((st.lag.get(), st.updated_at), (0, 200));
    dav.lock().unwrap().refuse = Some(507);
    src.put("b", b"two", 1_900);
    assert!(step(&src, &c, &mut st, 50, 2_000).await.is_err());
    assert_eq!(
        st.lag.get(),
        1_800,
        "b waits 100 s, but nothing was copied for 1,800"
    );
    assert!(st.last_error.is_some());
    let mut fresh = CopyState::default();
    assert!(step(&Mem::new(), &c, &mut fresh, 1_500, 2_000)
        .await
        .is_err());
    assert_eq!(
        fresh.lag.get(),
        500,
        "never copied: the age of the copier's start"
    );
    dav.lock().unwrap().refuse = None;
    step(&src, &c, &mut st, 50, 2_100).await.unwrap();
    assert_eq!((st.lag.get(), st.last_error.clone()), (0, None));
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
    assert!(st.lag.get() > 0, "the versions left are pending");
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
    assert_eq!(live_lag(&src, &st, 250).await.get(), 0);
    src.put("b", b"two", 300);
    assert_eq!(
        live_lag(&src, &st, 400).await.get(),
        100,
        "b waits since 300"
    );
    dav.lock().unwrap().refuse = Some(503);
    assert!(step(&src, &c, &mut st, 50, 500).await.is_err());
    assert_eq!(
        live_lag(&src, &st, 900).await.get(),
        700,
        "no success since 200"
    );
}

/// "The copy has every version" is a fact, not an age: a version written in the current second
/// has a lag of 0 and still waits. The store catalogue's three-disks-die waited for a lag of 0
/// before its disks died, and a multipart upload completed that second was not in the copy when
/// its chunk lost three shards: the chunk stayed lost until the disks came back.
#[tokio::test]
async fn a_version_written_this_second_waits_though_its_lag_is_0() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let mut st = CopyState::default();
    assert_eq!(waiting(&src, &st).await, Some(false), "nothing written yet");
    src.put("a", b"one", 100);
    assert_eq!(
        live_lag(&src, &st, 100).await.get(),
        0,
        "written this second"
    );
    assert_eq!(waiting(&src, &st).await, Some(true));
    step(&src, &c, &mut st, 50, 100).await.unwrap();
    assert_eq!(waiting(&src, &st).await, Some(false), "copied");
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
        .get(&object_path("b", "c", after), None, ByteSize::mib(1))
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        live_lag(&src, &st, 300).await.get(),
        0,
        "nothing waits behind it"
    );
    src.broken.lock().unwrap().clear();
    // tried again once its wait is over (R18), not at every round before
    step(&src, &c, &mut st, 50, 400).await.unwrap();
    assert_eq!(st.unreadable.len(), 1, "not due yet: {:?}", st.unreadable);
    step(&src, &c, &mut st, 50, 200 + REPAIR_AGAIN_SECS.to_i64())
        .await
        .unwrap();
    assert!(st.unreadable.is_empty(), "{:?}", st.unreadable);
    assert_eq!(
        c.get(&object_path("b", "b", bad), None, ByteSize::mib(1))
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
    let before: Vec<String> = dav.lock().unwrap().files.keys().cloned().collect();
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(st.unreadable.len(), 1);
    // TESTREVIEW27 offsite_tests.rs:954: an upload goes to `<path>.part` first, so the final
    // path alone was never written whatever happened; no stump of it stays either, and no
    // object file came or went
    let after: Vec<String> = dav.lock().unwrap().files.keys().cloned().collect();
    assert!(
        after.iter().all(|k| !k.ends_with(".part")),
        "a stump stays: {after:?}"
    );
    assert!(
        !after.iter().any(|k| k.starts_with(&path)),
        "{path}: {after:?}"
    );
    let objects = |keys: &[String]| -> Vec<String> {
        keys.iter()
            .filter(|k| k.contains("/objects/"))
            .cloned()
            .collect()
    };
    assert_eq!(
        objects(&after),
        objects(&before),
        "the copy's object files are unchanged"
    );
}

/// A version the copy holds whole is never lost to a later copy of it that breaks off. After a
/// restart the copier went over versions it had copied before (its cursor in the copy stood
/// behind), and one whose chunk had meanwhile lost three shards broke off mid-upload: the
/// target kept the stump in place of the good copy, the copier deleted it, and the chunk could
/// never come back from the copy (chaos offsite-single-chunk-repair: 416, then "not in the
/// copy", for 300 s).
#[tokio::test]
async fn a_copy_that_breaks_off_never_takes_the_place_of_a_whole_one() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let v = src.put("b", b"two", 101);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    let path = object_path("b", "b", v);
    assert_eq!(
        c.get(&path, None, ByteSize::mib(1)).await.unwrap(),
        Some(Bytes::from_static(b"two"))
    );
    // the copier goes over it again with a cursor from before it, and now its read breaks off
    src.broken.lock().unwrap().insert(v);
    let mut again = CopyState::default();
    step(&src, &c, &mut again, 50, 300).await.unwrap();
    assert_eq!(again.unreadable.len(), 1, "set aside");
    assert_eq!(
        c.get(&path, None, ByteSize::mib(1)).await.unwrap(),
        Some(Bytes::from_static(b"two")),
        "the whole copy stays"
    );
    assert!(
        dav.lock()
            .unwrap()
            .files
            .keys()
            .all(|k| !k.ends_with(".part")),
        "no stump stays behind"
    );
}

/// A round with nothing new writes nothing to the target: the copier can look often (its lag
/// is the window a disaster loses) without a request to the target every few seconds.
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

/// R18: a set-aside version waits 10 minutes, then twice as long after every failed try, at most
/// 6 hours; R17: the waits of a version the target refused are the same.
#[test]
fn a_set_aside_version_waits_longer_after_every_failed_try() {
    assert_eq!(retry_after(0), REPAIR_AGAIN_SECS.to_i64());
    assert_eq!(retry_after(1), REPAIR_AGAIN_SECS.to_i64());
    assert_eq!(retry_after(2), 2 * REPAIR_AGAIN_SECS.to_i64());
    assert_eq!(retry_after(4), 8 * REPAIR_AGAIN_SECS.to_i64());
    assert_eq!(retry_after(40), 6 * 3600);
}

/// R14: what came of asking the copy for a lost chunk decides when it is asked again. A failed
/// fetch waits [`REPAIR_AGAIN_SECS`]; a chunk whose newest version the copier has not passed yet
/// is asked again as soon as it has (a chunk written moments before its disks died is in the copy
/// a round later), not at every pass; a chunk no version holds (garbage) is never asked again and
/// is named unrecoverable, so the PG engine stops spending its passes on it.
#[test]
fn a_lost_chunk_is_asked_again_as_its_outcome_says() {
    let failed = Asked {
        at: 1000,
        outcome: Outcome::Failed,
    };
    assert!(!ask_again(failed, 1010, 99));
    assert!(
        ask_again(failed, 1000 + REPAIR_AGAIN_SECS.to_i64(), 0),
        "long enough"
    );
    let waits = Asked {
        at: 1000,
        outcome: Outcome::NotYet { version: 50 },
    };
    assert!(!ask_again(waits, 1010, 49), "the copier stands before it");
    assert!(ask_again(waits, 1010, 50), "the copier passed it");
    assert!(
        ask_again(waits, 1000 + REPAIR_AGAIN_SECS.to_i64(), 0),
        "at the latest"
    );
    let gone = Asked {
        at: 1000,
        outcome: Outcome::Gone,
    };
    assert!(!ask_again(
        gone,
        1000 + 100 * REPAIR_AGAIN_SECS.to_i64(),
        u64::MAX
    ));
    // the outcomes: back, no holder, only set-aside holders, not copied yet, failed
    assert_eq!(outcome_of(true, &[7], &[], 0), None);
    assert_eq!(outcome_of(false, &[], &[], 100), Some(Outcome::Gone));
    assert_eq!(outcome_of(false, &[7], &[7], 100), Some(Outcome::Gone));
    assert_eq!(
        outcome_of(false, &[7, 60], &[], 50),
        Some(Outcome::NotYet { version: 60 })
    );
    assert_eq!(
        outcome_of(false, &[7, 60], &[60], 50),
        Some(Outcome::Failed),
        "the newer holder is set aside: the copier passed the one it copied"
    );
    assert_eq!(outcome_of(false, &[7], &[], 50), Some(Outcome::Failed));
    // the engine is told which chunks to leave out
    let o = Offsite::default();
    o.tried.lock().unwrap().insert([1; 16], gone);
    o.tried.lock().unwrap().insert([2; 16], failed);
    assert_eq!(o.unrecoverable(), vec![[1u8; 16]]);
}

/// Only the leader of a server that is still in its block copies (or reports a missing copy): a
/// fenced server (its row gone after a replace) must not write into the copy its replacement
/// restores from, and must not page about a copy it no longer owns.
#[test]
fn a_fenced_server_neither_copies_nor_reports_a_missing_copy() {
    assert!(super::copier_may_run(false, true, false));
    assert!(!super::copier_may_run(false, true, true), "fenced");
    assert!(!super::copier_may_run(true, true, false), "draining");
    assert!(
        !super::copier_may_run(false, false, false),
        "not the leader"
    );
}

// ---- one copy directory per metadata group -------------------------------------------------------

/// A source standing for one metadata group: `Mem` with its group id and its log starting at `from`.
fn group_src(id: Option<&str>, from: u64) -> Mem {
    let m = Mem::new();
    *m.index.lock().unwrap() = from;
    *m.group.lock().unwrap() = match id {
        Some(id) => Read::Found(id.into()),
        None => Read::Absent,
    };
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
    let mut g = open_group(&lost, &c, None)
        .await
        .unwrap()
        .expect("a legacy group copies");
    assert_eq!(g.dir, GroupDir::legacy());
    round(&lost, &g.dav, &mut g.state, 200).await.unwrap();
    assert!(g.state.cursor.version > 500);
    // the replacement: a new group, its versions start at 1
    let new = group_src(Some("1f2e3d4c5b6a7980"), 0);
    let v = new.put("a", b"new a", 300);
    assert!(v < 10);
    let mut n = open_group(&new, &c, None)
        .await
        .unwrap()
        .expect("its group is known");
    assert_eq!(n.dir.generation, 1);
    assert_eq!(n.dir.dir, "groups/000001-1f2e3d4c5b6a7980/");
    let done = round(&new, &n.dav, &mut n.state, 400).await.unwrap();
    assert_eq!(done.objects, 1, "copied, below the lost group's cursor");
    let files = dav
        .lock()
        .unwrap()
        .files
        .keys()
        .cloned()
        .collect::<Vec<_>>();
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
    assert_eq!(
        again.state.cursor, n.state.cursor,
        "its own cursor, from its own directory"
    );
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

/// K5-5: a group whose id does not read (meta.db fails) is not a group from before the ids. It
/// copies nothing, and nothing goes into the copy's root, which belongs to those groups. Before the
/// fix the failed read was `None`, and the group's versions were uploaded into the root.
#[tokio::test]
async fn k5_5_a_group_whose_id_does_not_read_copies_nothing_into_the_root() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = group_src(None, 500);
    src.put("a", b"a group's write", 100);
    *src.group.lock().unwrap() = Read::Failed("database disk image is malformed".into());
    let opened = open_group(&src, &c, None).await;
    let e = opened
        .err()
        .expect("K5-5: a group whose id does not read was opened");
    assert!(e.contains("does not read"), "{e}");
    assert!(
        dav.lock().unwrap().files.is_empty(),
        "K5-5: something was written into the copy"
    );
    // the same source with the id read as absent: the legacy root (the hazard the fix avoids)
    *src.group.lock().unwrap() = Read::Absent;
    let g = open_group(&src, &c, None)
        .await
        .unwrap()
        .expect("a legacy group copies");
    assert_eq!(g.dir, GroupDir::legacy(), "setup: absent is the root");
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
        size: ByteSize::new(1),
        etag: "e".into(),
        content_type: None,
        user_meta: vec![],
        created_at: 0,
        deleted_at: deleted,
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        writer: None,
        chunks: Vec::new(),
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
    assert_eq!(
        gens(Some("groups/000001-1111111111111111/")),
        Ok(vec![1, 2])
    );
    assert_eq!(gens(Some("groups/000001-1111111111111111")), Ok(vec![1, 2]));
    assert_eq!(gens(Some("")), Ok(vec![0, 1, 2]), "the root: generation 0");
    assert!(gens(Some("groups/000009-nope/")).is_err());
}

/// The group's id comes from its founding entry, applied once: a second founding entry (a race of
/// two founders) changes nothing, and every member reads the same id.
#[test]
fn a_group_keeps_the_id_of_its_first_founding_entry() {
    let src = Mem::new();
    assert_eq!(src.db.lock().unwrap().group_id(), Read::Absent);
    src.apply(RaftRequest::FoundGroup {
        id: "1f2e3d4c5b6a7980".into(),
    });
    src.apply(RaftRequest::FoundGroup {
        id: "ffffffffffffffff".into(),
    });
    assert_eq!(
        src.db.lock().unwrap().group_id(),
        Read::Found("1f2e3d4c5b6a7980".to_string())
    );
}

/// A WebDAV server (RFC 4918 class 1) with the verbs the copy uses is what the probe wants; a
/// target that is not one is refused before anything is written to it.
#[tokio::test]
async fn the_probe_wants_webdav_class_1_and_the_verbs_the_copy_uses() {
    let (url, dav) = dav_server().await;
    let caps = client(&url).probe().await.unwrap();
    assert!(caps.classes.iter().any(|c| c == "1"), "{caps:?}");
    dav.lock().unwrap().no_dav = true;
    let e = client(&url).probe().await.unwrap_err().to_string();
    assert!(e.contains("not a WebDAV server"), "{e}");
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    assert!(round(&src, &client(&url), &mut st, 200).await.is_err());
    assert!(
        dav.lock().unwrap().files.is_empty(),
        "nothing is written to a target that is not WebDAV"
    );
    {
        let mut d = dav.lock().unwrap();
        d.no_dav = false;
        d.allow = Some("OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, PROPFIND");
    }
    let e = client(&url).probe().await.unwrap_err().to_string();
    assert!(e.contains("MOVE"), "{e}");
}

/// A base collection that is not there yet is made, its parents first: a strict server answers
/// MKCOL with 409 while the parent is missing.
#[tokio::test]
async fn a_missing_base_collection_is_made_parents_first() {
    let (root, dav) = dav_server_empty().await;
    let c = client(&format!("{root}a/b/copy/"));
    c.probe().await.unwrap();
    let dirs = dav.lock().unwrap().dirs.clone();
    for d in ["/a/", "/a/b/", "/a/b/copy/"] {
        assert!(dirs.contains(d), "{d}: {dirs:?}");
    }
    let src = Mem::new();
    src.put("a", b"one", 100);
    round(&src, &c, &mut CopyState::default(), 200)
        .await
        .unwrap();
    assert!(dav
        .lock()
        .unwrap()
        .files
        .contains_key("/a/b/copy/cursor.json"));
}

/// A full target (507 Insufficient Storage) is named full, in the copier's error too, so the
/// operator frees space or raises the quota instead of looking for a network fault.
#[tokio::test]
async fn a_full_target_is_named_full() {
    let (url, dav) = dav_server().await;
    dav.lock().unwrap().quota = Some(64);
    let c = client(&url);
    let e = c
        .put_bytes("big", Bytes::from(vec![1u8; 100]))
        .await
        .unwrap_err();
    assert!(matches!(e, DavError::Full { .. }), "{e:?}");
    let src = Mem::new();
    src.put("a", &[2u8; 200], 100);
    let e = round(&src, &c, &mut CopyState::default(), 200)
        .await
        .unwrap_err();
    assert!(e.contains("full"), "{e}");
}

/// A listing asks for one level and the resource type only: many servers refuse a PROPFIND at
/// Depth: infinity, and an allprop answer grows with every property the server keeps.
#[tokio::test]
async fn a_listing_asks_one_level_for_the_resource_type_only() {
    let (url, dav) = dav_server().await;
    dav.lock().unwrap().finite_depth = true;
    let c = client(&url);
    c.put_bytes("objects/ab/1.obj", Bytes::from_static(b"x"))
        .await
        .unwrap();
    assert_eq!(
        c.list("objects/ab/").await.unwrap(),
        vec!["1.obj".to_string()]
    );
    let bodies = dav.lock().unwrap().propfinds.clone();
    assert!(
        bodies
            .last()
            .is_some_and(|b| b.contains("resourcetype") && !b.contains("allprop")),
        "{bodies:?}"
    );
}

/// A collection taken away behind the client's back (the operator tidied the target): the PUT
/// into it is refused with 409 once, and the next one makes it again; the base too.
#[tokio::test]
async fn a_collection_removed_behind_the_clients_back_is_made_again() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    c.ready().await.unwrap();
    c.put_bytes("objects/ab/1.obj", Bytes::from_static(b"1"))
        .await
        .unwrap();
    remove_tree(&mut dav.lock().unwrap(), "/copy/objects/");
    assert!(c
        .put_bytes("objects/ab/2.obj", Bytes::from_static(b"2"))
        .await
        .is_err());
    c.put_bytes("objects/ab/2.obj", Bytes::from_static(b"2"))
        .await
        .unwrap();
    // the base itself: the round that meets the conflict fails, the next one makes it again
    let src = Mem::new();
    src.put("a", b"one", 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    remove_tree(&mut dav.lock().unwrap(), "/copy/");
    src.put("b", b"two", 300);
    assert!(round(&src, &c, &mut st, 400).await.is_err());
    round(&src, &c, &mut st, 500).await.unwrap();
    assert!(dav.lock().unwrap().files.contains_key("/copy/cursor.json"));
}

/// Credentials travel only over https, or over plain http to this machine; and never in the URL,
/// which the status shows.
#[test]
fn credentials_go_only_over_https_or_to_this_machine() {
    crate::util::install_crypto_provider();
    let new = |url: &str, user: Option<&str>| {
        let cfg = azlin_proto::node_toml::OffsiteToml {
            url: Some(url.into()),
            user: user.map(String::from),
            password: Some("pw".into()),
            ..Default::default()
        };
        DavClient::new(
            &cfg,
            crate::util::http::build_client(std::time::Duration::from_secs(30)),
        )
        .map(|_| ())
    };
    assert!(new("https://dav.example.net/azlin/", Some("u")).is_ok());
    for local in [
        "http://127.0.0.1:8797/",
        "http://localhost:8797/",
        "http://[::1]:8797/",
    ] {
        assert!(new(local, Some("u")).is_ok(), "{local}");
    }
    let e = new("http://dav.example.net/azlin/", Some("u")).unwrap_err();
    assert!(e.contains("https"), "{e}");
    assert!(
        new("http://dav.example.net/azlin/", None).is_ok(),
        "without credentials there is nothing to protect"
    );
    let e = new("https://u:secret@dav.example.net/azlin/", None).unwrap_err();
    assert!(e.contains("own fields") && !e.contains("secret"), "{e}");
}

/// The quirks of servers in the field, each alone and all at once, with the base there or not:
/// the copy, the listing a restore walks and a ranged read work on every one.
#[tokio::test]
async fn the_copy_works_on_every_known_server_quirk() {
    type Quirk = fn(&mut Dav);
    let quirks: [(&str, Quirk); 5] = [
        ("strict RFC 4918", |_| {}),
        ("no PROPFIND at Depth: infinity", |d| d.finite_depth = true),
        ("ranges answered whole", |d| d.ignore_range = true),
        ("OPTIONS without an Allow header", |d| d.allow = Some("")),
        ("all of them", |d| {
            d.finite_depth = true;
            d.ignore_range = true;
            d.allow = Some("");
        }),
    ];
    for (name, quirk) in quirks {
        for base_there in [true, false] {
            let case = format!("{name}, base there: {base_there}");
            let (root, dav) = dav_server_empty().await;
            if base_there {
                dav.lock().unwrap().dirs.insert("/copy/".into());
            }
            quirk(&mut dav.lock().unwrap());
            let c = client(&format!("{root}copy/"));
            let src = Mem::new();
            let v1 = src.put("a", b"0123456789", 100);
            src.put("b", b"second", 101);
            let done = round(&src, &c, &mut CopyState::default(), 200)
                .await
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert_eq!(done.objects, 2, "{case}");
            // what a restore walks: the buckets, their groups, the files of a group
            let buckets = c.list("objects/").await.unwrap();
            assert_eq!(buckets.len(), 1, "{case}: {buckets:?}");
            let groups = c.list(&format!("objects/{}/", buckets[0])).await.unwrap();
            let files = c
                .list(&format!("objects/{}/{}/", buckets[0], groups[0]))
                .await
                .unwrap();
            assert_eq!(
                files.len(),
                4,
                "{case}: two objects, two sidecars: {files:?}"
            );
            assert_eq!(
                c.get(&object_path("b", "a", v1), Some((2, 5)), ByteSize::mib(1))
                    .await
                    .unwrap(),
                Some(Bytes::from_static(b"2345")),
                "{case}"
            );
        }
    }
}

// ---- the audit of the copy -----------------------------------------------------------------------

/// A plan that audits at once and reads every version back.
fn audit_all() -> audit::Plan {
    audit::Plan {
        every_secs: 1,
        sample_one_in: 1,
        ..audit::Plan::default()
    }
}

/// Runs audit steps until a pass ends; panics after many.
async fn audit_pass(
    src: &Mem,
    c: &DavClient,
    st: &mut CopyState,
    now: i64,
    plan: &audit::Plan,
) -> audit::Summary {
    for _ in 0..100 {
        if let Some(s) = audit::step(src, c, st, now, plan).await.unwrap() {
            return s;
        }
    }
    panic!("the pass did not end");
}

/// A provider that lost a copied file (srv-offsite-copy-audit): the audit sees the copy no
/// longer lists it, writes it again from the server and names it. Before, the copier never read
/// back what it copied and the gap showed only in a restore's failed list.
#[tokio::test]
async fn the_audit_finds_a_file_the_target_lost_and_writes_it_again() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put_md5("a", b"one", 100);
    let lost = src.put_md5("b", b"two", 101);
    src.put_md5("c", b"three", 102);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let path = object_path("b", "b", lost);
    dav.lock().unwrap().files.remove(&format!("/copy/{path}"));
    let s = audit_pass(&src, &c, &mut st, 300, &audit_all()).await;
    assert_eq!((s.checked, s.found, s.rewritten), (3, 1, 1), "{s:?}");
    assert_eq!(s.gaps[0].path, path);
    assert_eq!(s.gaps[0].kind, audit::GapKind::Missing);
    assert_eq!(
        c.get(&path, None, ByteSize::mib(1)).await.unwrap(),
        Some(Bytes::from_static(b"two")),
        "written again"
    );
    let again = audit_pass(&src, &c, &mut st, 400, &audit_all()).await;
    assert_eq!(
        again.found, 0,
        "the next pass finds the copy whole: {again:?}"
    );
}

/// A sidecar the provider lost is a gap too: a restore finds objects by their sidecars.
#[tokio::test]
async fn a_lost_sidecar_is_a_gap() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let v = src.put_md5("a", b"one", 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let side = sidecar_path(&object_path("b", "a", v));
    dav.lock().unwrap().files.remove(&format!("/copy/{side}"));
    let s = audit_pass(&src, &c, &mut st, 300, &audit_all()).await;
    assert_eq!(s.found, 1, "{s:?}");
    assert_eq!(s.gaps[0].kind, audit::GapKind::NoSidecar);
    assert!(c
        .get(&side, None, ByteSize::mib(1))
        .await
        .unwrap()
        .is_some());
}

/// Rot at the provider: a changed byte and a cut file are found by the read-back (the MD5 the
/// version's ETag is, the size) and the version is written again whole.
#[tokio::test]
async fn the_read_back_finds_changed_and_cut_files() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let flipped = src.put_md5("a", b"0123456789", 100);
    let cut = src.put_md5("b", b"abcdefghij", 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    {
        let mut d = dav.lock().unwrap();
        let f = d
            .files
            .get_mut(&format!("/copy/{}", object_path("b", "a", flipped)))
            .unwrap();
        f[3] ^= 0x01;
        let g = d
            .files
            .get_mut(&format!("/copy/{}", object_path("b", "b", cut)))
            .unwrap();
        g.truncate(4);
    }
    let s = audit_pass(&src, &c, &mut st, 300, &audit_all()).await;
    assert_eq!((s.found, s.rewritten, s.read_back), (2, 2, 0), "{s:?}");
    assert!(
        s.gaps
            .iter()
            .all(|g| matches!(g.kind, audit::GapKind::Damaged(_))),
        "{s:?}"
    );
    assert_eq!(
        c.get(&object_path("b", "a", flipped), None, ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"0123456789"))
    );
    assert_eq!(
        c.get(&object_path("b", "b", cut), None, ByteSize::mib(1))
            .await
            .unwrap(),
        Some(Bytes::from_static(b"abcdefghij"))
    );
}

/// The read-back checks placed chunks against their BLAKE3, wherever the stream's pieces fall.
#[tokio::test]
async fn the_read_back_checks_each_chunk_s_blake3() {
    let a = vec![1u8; 10];
    let b = vec![2u8; 7];
    let meta = ObjectMeta {
        size: azlin_proto::units::ByteSize::new(17),
        etag: "x-2".into(),
        chunks: vec![
            azlin_proto::raft::ChunkRef::placed([1; 16], 10, *blake3::hash(&a).as_bytes(), 1),
            azlin_proto::raft::ChunkRef::placed([2; 16], 7, *blake3::hash(&b).as_bytes(), 1),
        ],
        ..Default::default()
    };
    let whole: Vec<u8> = a.iter().chain(b.iter()).copied().collect();
    let pieces = |bytes: Vec<u8>| -> BodyStream {
        let (x, y) = bytes.split_at(13);
        Box::pin(futures::stream::iter(vec![
            Ok(Bytes::copy_from_slice(x)),
            Ok(Bytes::copy_from_slice(y)),
        ]))
    };
    assert_eq!(
        audit::verify_stream(pieces(whole.clone()), &meta)
            .await
            .unwrap(),
        Ok(audit::Verified {
            method: audit::VerifyMethod::Blake3,
            bytes: ByteSize::new(17)
        })
    );
    let mut bad = whole.clone();
    bad[12] ^= 0x80;
    let why = audit::verify_stream(pieces(bad), &meta)
        .await
        .unwrap()
        .unwrap_err();
    assert!(why.contains("chunk 1"), "{why}");
    let mut long = whole;
    long.push(0);
    assert!(audit::verify_stream(pieces(long), &meta)
        .await
        .unwrap()
        .is_err());
}

/// REVIEW28 X-AR3-NC4: `verify_stream` says how it verified, a closed enum, from what the metadata
/// holds to compare the bytes with: chunk hashes, else the MD5 an ETag is, else the size alone. A
/// stream of other bytes of the right length passes by its size alone, which is why a size alone is
/// no verification.
#[tokio::test]
async fn x_ar3_nc4_verify_stream_says_how_it_verified() {
    let body = b"0123456789".to_vec();
    let stream = |bytes: Vec<u8>| -> BodyStream {
        Box::pin(futures::stream::iter(vec![Ok(Bytes::from(bytes))]))
    };
    let mut md5 = crate::util::Md5::default();
    md5.update(&body);
    let md5_etag = azlin_proto::hex(&md5.finish());
    let meta = |etag: &str| ObjectMeta {
        size: azlin_proto::units::ByteSize::new(10),
        etag: etag.into(),
        ..Default::default()
    };
    let verified = |method| {
        Ok(audit::Verified {
            method,
            bytes: ByteSize::new(10),
        })
    };
    // an MD5 ETag: the bytes are compared with it
    assert_eq!(
        audit::verify_stream(stream(body.clone()), &meta(&md5_etag))
            .await
            .unwrap(),
        verified(audit::VerifyMethod::Md5)
    );
    let other = b"abcdefghij".to_vec();
    let why = audit::verify_stream(stream(other.clone()), &meta(&md5_etag))
        .await
        .unwrap()
        .unwrap_err();
    assert!(why.contains("MD5"), "{why}");
    // a multipart upload's ETag is no MD5 of the bytes, and no chunk hashes: the size alone
    let multipart = format!("{md5_etag}-2");
    assert_eq!(
        audit::verify_stream(stream(body.clone()), &meta(&multipart))
            .await
            .unwrap(),
        verified(audit::VerifyMethod::SizeOnly)
    );
    assert_eq!(
        audit::verify_stream(stream(other), &meta(&multipart))
            .await
            .unwrap(),
        verified(audit::VerifyMethod::SizeOnly),
        "other bytes of the right length pass by their size: it verifies nothing"
    );
    assert!(!audit::VerifyMethod::SizeOnly.verifies());
}

/// REVIEW28 X-AR3-NC4, through `audit::step` (the function the copier loop calls): the pass counts
/// each version read back by the way it was verified. A version with chunk hashes is BLAKE3, one
/// with an MD5 ETag is MD5, a multipart upload without chunk hashes only compared its size, and the
/// size alone is no verification: `read_back` counts the two the hashes vouched for. The old code
/// said 3 read back, whatever it had compared.
#[tokio::test]
async fn x_ar3_nc4_the_audit_says_how_each_version_was_verified() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put_md5("by-md5", b"0123456789", 100);
    src.put_etag(
        "by-size",
        b"0123456789",
        101,
        "9e107d9d372bb6826bd81d3542a419d6-2",
    );
    src.put_chunked("by-blake3", &[vec![7u8; 10], vec![8u8; 4]], 102);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let s = audit_pass(&src, &c, &mut st, 300, &audit_all()).await;
    assert_eq!((s.checked, s.found), (3, 0), "{s:?}");
    assert_eq!(
        (s.by_blake3, s.by_md5, s.size_only),
        (1, 1, 1),
        "how each was verified: {s:?}"
    );
    assert_eq!(
        s.read_back, 2,
        "a size alone is no verification (the old code counted 3): {s:?}"
    );
    assert_eq!(s.read_back, s.by_blake3 + s.by_md5);
    assert_eq!(
        s.read_bytes.get(),
        10 + 10 + 14,
        "every read counts toward the budget"
    );
}

/// What the copier has not reached, and what it set aside as unreadable here, are no gaps: the
/// lag and the set-aside list say so already.
#[tokio::test]
async fn versions_the_copier_has_not_copied_are_no_gaps() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put_md5("a", b"one", 100);
    let bad = src.put_md5("b", b"two", 101);
    src.broken.lock().unwrap().insert(bad);
    let mut st = CopyState::default();
    step(&src, &c, &mut st, 50, 200).await.unwrap();
    assert_eq!(st.unreadable.len(), 1);
    src.put_md5("c", b"three", 300);
    let s = audit_pass(&src, &c, &mut st, 310, &audit_all()).await;
    assert_eq!((s.checked, s.found), (1, 0), "{s:?}");
}

/// A pass is due only once its period has passed since the last one ended, works in bounded
/// steps (each moves on by at least one version), and a target that fails mid-pass keeps the
/// pass where it was.
#[tokio::test]
async fn the_audit_runs_when_due_in_steps_and_survives_a_failing_target() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    for (i, k) in ["a", "b", "c"].iter().enumerate() {
        src.put_md5(k, b"x", 100 + i as i64);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let plan = audit::Plan {
        every_secs: 1000,
        sample_one_in: 1,
        step_time: Duration::ZERO,
        ..audit::Plan::default()
    };
    assert!(audit::step(&src, &c, &mut st, 300, &plan)
        .await
        .unwrap()
        .is_none());
    assert_eq!(st.audit.running.checked, 1, "one version per step");
    dav.lock().unwrap().refuse = Some(503);
    assert!(audit::step(&src, &c, &mut st, 301, &plan).await.is_err());
    assert_eq!(
        st.audit.running.checked, 1,
        "the failed step checked nothing"
    );
    dav.lock().unwrap().refuse = None;
    let s = audit_pass(&src, &c, &mut st, 302, &plan).await;
    assert_eq!((s.checked, s.found), (3, 0), "{s:?}");
    assert!(audit::step(&src, &c, &mut st, 900, &plan)
        .await
        .unwrap()
        .is_none());
    assert!(st.audit.cursor.is_none(), "not due before its period");
    assert!(audit::step(&src, &c, &mut st, 1302, &plan)
        .await
        .unwrap()
        .is_none());
    assert!(st.audit.cursor.is_some(), "due after it");
}

/// D11 (`planning/architecture.md` 1.4 rule 2, clock faults, and 2.17, the off-site copy; a stamp from the future has no age): a pass
/// the audit recorded AHEAD of the clock - a clock that ran ahead wrote it, or this one stepped back - is no reason to wait. Before, such
/// a pass stalled the audit for as many days as the stamp was ahead plus its period, and the copy went unread (X-DELTA-DESYNC1-2). Through
/// `audit::step`, the function the copier loop calls: a pass that ended a step of the clock ahead is the present (not due before its
/// period); one further ahead - an hour, a week, a year - has no age and the audit starts a pass at once.
#[tokio::test]
async fn d11_an_audit_pass_stamped_in_the_future_is_due_at_any_distance() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    for (i, k) in ["a", "b", "c"].iter().enumerate() {
        src.put_md5(k, b"x", 100 + i as i64);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let plan = audit::Plan {
        every_secs: 1000,
        sample_one_in: 1,
        step_time: Duration::ZERO,
        ..audit::Plan::default()
    };
    let now = 1_000_000;
    let ended_at = |ahead: i64| audit::AuditState {
        last: Some(audit::Summary {
            done_at: UnixSecs::new(now + ahead),
            ..audit::Summary::default()
        }),
        ..audit::AuditState::default()
    };
    for ahead in [0, 1, 600] {
        st.audit = ended_at(ahead);
        let step = audit::step(&src, &c, &mut st, now, &plan).await.unwrap();
        assert!(step.is_none());
        assert!(
            st.audit.cursor.is_none(),
            "a pass that ended {ahead} s ahead is the present: not due before its period"
        );
    }
    for ahead in [601, 3_600, 6 * 86_400, 400 * 86_400] {
        st.audit = ended_at(ahead);
        audit::step(&src, &c, &mut st, now, &plan).await.unwrap();
        assert!(
            st.audit.cursor.is_some(),
            "a pass stamped {ahead} s ahead has no age: the audit is due, not stalled until the stamp is behind the clock"
        );
    }
}

/// The sample is a hash of the pass and the version: the same pass picks the same versions,
/// about one in `one_in`.
#[test]
fn the_sample_picks_about_one_in_n_and_the_same_ones_within_a_pass() {
    let row = |v: u64| VersionRow {
        bucket: "b".into(),
        key: format!("k{v}"),
        version: v,
        size: 1,
        created_at: 0,
        deleted_at: None,
    };
    let picked = (0..10_000u64)
        .filter(|v| audit::sampled(7, &row(*v), 100))
        .count();
    assert!((50..200).contains(&picked), "{picked}");
    assert!((0..100u64).all(|v| audit::sampled(7, &row(v), 100) == audit::sampled(7, &row(v), 100)));
    assert!((0..100u64).all(|v| audit::sampled(7, &row(v), 1)));
}

/// K4-14: a server that led before kept its own cursor locally (saved only while it leads). When
/// it led again it went on from that older cursor instead of the copy's, rewound the copy to its
/// previous term and uploaded every version since once more; new writes waited behind them and
/// `offsite_lag` paged. It now goes on from whichever stands further.
#[tokio::test]
async fn k4_14_a_server_that_leads_again_goes_on_from_the_copy_s_newer_cursor() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = group_src(Some("1f2e3d4c5b6a7980"), 0);
    src.put("a", b"one", 100);
    src.put("b", b"two", 101);
    // server A leads and copies; its state is what it saved locally
    let mut a = open_group(&src, &c, None).await.unwrap().unwrap();
    round(&src, &a.dav, &mut a.state, 200).await.unwrap();
    let a_local = a.state.clone();
    // server B leads meanwhile and copies further
    src.put("c", b"three", 300);
    src.put("d", b"four", 301);
    let mut b = open_group(&src, &c, None).await.unwrap().unwrap();
    assert_eq!(
        b.state.cursor, a_local.cursor,
        "B goes on from the copy's cursor"
    );
    round(&src, &b.dav, &mut b.state, 400).await.unwrap();
    assert!(further(&b.state, &a_local));
    // A leads again with its older local state
    let mut again = open_group(&src, &c, Some(a_local.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        again.state.cursor, b.state.cursor,
        "A rewound the copy to its own older cursor"
    );
    let done = round(&src, &again.dav, &mut again.state, 500)
        .await
        .unwrap();
    assert_eq!(done.objects, 0, "versions B copied were uploaded again");
    // a local state further than the copy's (its cursor did not reach the copy) still wins
    let mut ahead = b.state.clone();
    ahead.cursor.version += 1;
    let mine = open_group(&src, &c, Some(ahead.clone()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mine.state.cursor, ahead.cursor);
}

/// K4-6 (one half): what came of asking the copy for each lost chunk lived in memory. After a
/// restart every chunk the copy can never give back was searched in the metadata again and took
/// the repair's lost slots until it was classed again. The list is kept in the state home.
#[test]
fn k4_6_the_chunks_asked_of_the_copy_survive_a_restart() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(TRIED_FILE);
    let o = Offsite::kept_in(Some(p.clone()));
    o.tried.lock().unwrap().insert(
        [1; 16],
        Asked {
            at: 1000,
            outcome: Outcome::Gone,
        },
    );
    o.tried.lock().unwrap().insert(
        [2; 16],
        Asked {
            at: 1000,
            outcome: Outcome::NotYet { version: 60 },
        },
    );
    o.save_tried();
    drop(o);
    let again = Offsite::kept_in(Some(p));
    assert_eq!(
        again.unrecoverable(),
        vec![[1u8; 16]],
        "the restart forgot the gone chunk"
    );
    assert_eq!(
        again.tried.lock().unwrap().get(&[2; 16]).copied(),
        Some(Asked {
            at: 1000,
            outcome: Outcome::NotYet { version: 60 }
        })
    );
    // none kept, or a damaged file: an empty list, as before
    assert!(Offsite::kept_in(None).tried.lock().unwrap().is_empty());
    std::fs::write(d.path().join("torn.json"), b"{torn").unwrap();
    assert!(Offsite::kept_in(Some(d.path().join("torn.json")))
        .tried
        .lock()
        .unwrap()
        .is_empty());
}

/// K4-6 (the other half): only the leader's copier knew where the copy stood and which versions
/// it set aside, and every server repairs. On the others (and on the leader before its first
/// round) a chunk held only by set-aside versions counted as "not copied yet" instead of gone, and
/// such chunks filled the 16 lost slots of every pass (R14's starvation). They read the copier's
/// cursor from the copy now.
#[tokio::test]
async fn k4_6_a_server_that_does_not_copy_reads_where_the_copier_stands_from_the_copy() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let copier = CopyState {
        cursor: VersionCursor {
            version: 90,
            bucket: "b".into(),
            key: "k".into(),
        },
        unreadable: vec![SetAside {
            bucket: "b".into(),
            key: "old".into(),
            version: 60,
            size: ByteSize::new(10),
            created_at: 1000,
            error: "a lost chunk".into(),
            since: 1000,
            tries: 1,
            next_at: 0,
            refused: false,
        }],
        ..CopyState::default()
    };
    c.put_bytes(CURSOR, Bytes::from(serde_json::to_vec(&copier).unwrap()))
        .await
        .unwrap();
    let seen = copier_state(None, &c, true)
        .await
        .expect("the copy's cursor");
    let set_aside: Vec<u64> = seen.unreadable.iter().map(|a| a.version).collect();
    assert_eq!(seen.cursor.version, 90);
    // a chunk held only by the set-aside version is gone, not "not yet"
    assert_eq!(
        outcome_of(false, &[60], &set_aside, seen.cursor.version),
        Some(Outcome::Gone)
    );
    // nothing to ask: nothing read
    assert_eq!(copier_state(None, &c, false).await, None);
    // a server that copies now goes on from its own state
    let own = CopyState::default();
    assert_eq!(copier_state(Some(own.clone()), &c, true).await, Some(own));
}

/// ARCH27 K5-10 and R44: a bucket's sidecars are read several at a time (one GET at a time is a
/// day's restore for a million objects), and a sidecar that does not read as one is named, so
/// the restore counts its object as failed: it was logged and passed over, and the report said 0
/// failed with the object missing.
#[tokio::test]
async fn k5_10_r44_an_unreadable_sidecar_is_named_and_the_sidecars_are_read_at_once() {
    let (url, dav) = dav_server().await;
    {
        let mut d = dav.lock().unwrap();
        for dir in ["/copy/objects/", "/copy/objects/b/", "/copy/objects/b/g1/"] {
            d.dirs.insert(dir.into());
        }
        for i in 0..8u64 {
            let side = format!(
                r#"{{"bucket":"b","key":"k{i}","version":{},"size":1,"etag":"e","content_type":null,"user_meta":[],"created_at":0,"deleted_at":null,"cache_control":null,"content_disposition":null,"content_encoding":null}}"#,
                i + 1
            );
            d.files
                .insert(format!("/copy/objects/b/g1/{i}.json"), side.into_bytes());
        }
        d.files.insert(
            "/copy/objects/b/g1/9.json".into(),
            b"not a sidecar".to_vec(),
        );
        d.delay_ms = 300;
    }
    let started = std::time::Instant::now();
    let (sides, unread) = bucket_sidecars(&client(&url), "b").await.unwrap();
    let took = started.elapsed();
    assert_eq!(sides.len(), 8, "every readable sidecar");
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].contains("9.json"), "{unread:?}");
    // two listings and nine sidecars at 300 ms: 3.3 s one request at a time, about 1.2 s with
    // the sidecars 8 at once
    assert!(
        took < Duration::from_millis(2400),
        "the sidecars were read one at a time: {took:?}"
    );
}

/// Test review 3: a server that copied and then stopped (another leads now) kept its copier's
/// last state, which won over the copy's newer cursor: the chunks of versions set aside since read
/// "not yet" again. Stopping drops it, and the repair reads where the copier stands from the copy.
#[tokio::test]
async fn a_server_that_stopped_copying_reads_the_copier_s_cursor_from_the_copy() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let newer = CopyState {
        cursor: VersionCursor {
            version: 90,
            bucket: "b".into(),
            key: "k".into(),
        },
        unreadable: vec![SetAside {
            bucket: "b".into(),
            key: "old".into(),
            version: 60,
            size: ByteSize::new(10),
            created_at: 1000,
            error: "a lost chunk".into(),
            since: 1000,
            tries: 1,
            next_at: 0,
            refused: false,
        }],
        ..CopyState::default()
    };
    c.put_bytes(CURSOR, Bytes::from(serde_json::to_vec(&newer).unwrap()))
        .await
        .unwrap();
    // this server copied up to v10, then another took over
    let o = Offsite::default();
    *o.copy.lock().unwrap() = Some(CopyState {
        cursor: VersionCursor {
            version: 10,
            ..VersionCursor::default()
        },
        ..CopyState::default()
    });
    // what the copier loop does on a turn where this server does not lead, and what the repair
    // reads (test review 4: the call sites themselves, not the helper by hand)
    assert!(!o.copier_turn(false));
    assert_eq!(*o.copy.lock().unwrap(), None, "the stale state stayed");
    let seen = o.repair_view(&c, true).await.expect("the copy's cursor");
    assert_eq!(seen.cursor.version, 90);
    let set_aside: Vec<u64> = seen.unreadable.iter().map(|a| a.version).collect();
    assert_eq!(
        outcome_of(false, &[60], &set_aside, seen.cursor.version),
        Some(Outcome::Gone),
        "a chunk only the set-aside version holds read as not yet"
    );
    // a server that copies keeps its own state through its turn, and the repair reads it
    *o.copy.lock().unwrap() = Some(newer.clone());
    assert!(o.copier_turn(true));
    assert_eq!(o.repair_view(&c, true).await, Some(newer));
}

/// R15 (TESTREVIEW27): two POST /admin/offsite/restore at once both started a restore. The
/// check and the mark are one step under one lock: of many at once exactly one claims it, and
/// a later one does once the first is done. TESTREVIEW27 report 5: the threads are held at a
/// barrier and let go together, round after round (spawning them one by one ran them one after
/// another, which a check and a mark under two locks would pass too), from no restore yet and
/// from a finished one.
#[test]
fn r15_a_second_restore_post_while_one_runs_is_refused() {
    const THREADS: usize = 8;
    let state = Arc::new(Mutex::new(RestoreState::Idle));
    for round in 0..200 {
        let gate = std::sync::Barrier::new(THREADS);
        let claimed: usize = std::thread::scope(|sc| {
            let handles: Vec<_> = (0..THREADS)
                .map(|_| {
                    let (st, gate) = (state.clone(), &gate);
                    sc.spawn(move || {
                        gate.wait();
                        claim_restore(&st)
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| usize::from(h.join().unwrap()))
                .sum()
        });
        assert_eq!(
            claimed, 1,
            "R15: round {round}: {claimed} restores started at once"
        );
        assert!(!claim_restore(&state), "one runs");
        // the next round starts from a finished restore, or from none
        *state.lock().unwrap() = if round % 2 == 0 {
            RestoreState::Done(Default::default())
        } else {
            RestoreState::Idle
        };
    }
    *state.lock().unwrap() = RestoreState::Done(Default::default());
    assert!(claim_restore(&state), "the next after it is done");
    *state.lock().unwrap() = RestoreState::Failed {
        error: "the copy went away".into(),
    };
    assert!(claim_restore(&state), "the next after one failed");
}

/// TESTREVIEW27 (report 2, P2): `restore()` itself, as the node runs it ([`restore_with`] over a
/// target), over a copy of two groups: the lost group from before the ids (the root, generation
/// 0, its versions far above 500) and its replacement (generation 1, its versions near 1). A key
/// both hold comes back as the newer generation's; a key only one holds comes back from it; a
/// restore from the newer group on leaves the older out.
#[tokio::test]
async fn restore_runs_over_two_groups_and_the_newer_generation_wins() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    // each group's copier takes the snapshot its restore reads the deletions from
    let lost = group_src(None, 500).cutting();
    let (old_a, b) = (payload("old a", 2_000), payload("b", 3_000));
    lost.put("a", &old_a, 100);
    lost.put("b", &b, 101);
    let mut g = open_group(&lost, &c, None)
        .await
        .unwrap()
        .expect("the lost group");
    round(&lost, &g.dav, &mut g.state, 200).await.unwrap();
    let new = group_src(Some("1f2e3d4c5b6a7980"), 0).cutting();
    let (new_a, cc) = (payload("new a", 4_000), payload("c", 1_000));
    new.put("a", &new_a, 300);
    new.put("c", &cc, 301);
    let mut n = open_group(&new, &c, None)
        .await
        .unwrap()
        .expect("the new group");
    round(&new, &n.dav, &mut n.state, 400).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let dst = Mem::new();
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(report.done, 3, "{report:?}");
    assert_eq!(
        stored(&dst, "a"),
        Some(new_a.clone()),
        "the newer generation's a"
    );
    assert_eq!(stored(&dst, "b"), Some(b));
    assert_eq!(stored(&dst, "c"), Some(cc.clone()));
    let only = Mem::new();
    restore_with(
        &only,
        &c,
        Some("groups/000001-1f2e3d4c5b6a7980/"),
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(stored(&only, "b"), None, "the older group is left out");
    assert_eq!(stored(&only, "a"), Some(new_a));
    assert_eq!(stored(&only, "c"), Some(cc));
}

/// ST-34 (TESTREVIEW27, report 2): a client writes and deletes a key after the restore checked
/// it and before the restore's commit applies. The commit's If-None-Match: * sees live versions
/// only, so the deleted key came back; the commit as a PutIfAbsent finds the deleted version in
/// its own apply and writes nothing.
#[tokio::test]
async fn a_delete_between_download_and_commit_keeps_the_key_deleted() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new().cutting();
    src.put("k", &payload("k", 2_000), 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let dst = Mem::new();
    *dst.before_commit.lock().unwrap() = Some("k".into());
    let dir = tempfile::tempdir().unwrap();
    let report = restore_with(
        &dst,
        &c,
        None,
        RestoreOptions::default(),
        dir.path(),
        &|_| {},
    )
    .await
    .unwrap();
    assert_eq!(report.kept, 1, "{report:?}");
    assert_eq!(
        stored(&dst, "k"),
        None,
        "ST-34: the restore brought back a key deleted before its commit"
    );
}

/// A body of `bytes` as a restore downloads it.
fn body_of(bytes: &[u8]) -> BodyStream {
    let piece: Result<Bytes, NodeError> = Ok(Bytes::copy_from_slice(bytes));
    Box::pin(futures::stream::iter(vec![piece]))
}

/// The sidecar of a single-part version of `bytes` as key `key` (ETag = its MD5).
fn side_of(key: &str, bytes: &[u8]) -> Sidecar {
    let mut md5 = crate::util::Md5::default();
    md5.update(bytes);
    let mut s = gen_side(key, 1, None);
    s.size = ByteSize::new(bytes.len() as u64);
    s.etag = azlin_proto::hex(&md5.finish());
    s
}

/// TESTREVIEW27 (offsite_tests.rs:819, ST-34): the node target's own steps never ran: the check
/// right before the commit, the MD5 check with its abort, the commit's protocol-6 wrap. Both
/// targets run [`restore_write`] now. A client writes and deletes the key while the bytes come:
/// before protocol 6 the commit's If-None-Match: * sees live versions only, so it is the check
/// before the commit that keeps the key deleted, and the written body is given up. In the commit's
/// own window (after that check) only protocol 6 keeps it deleted: before it the key comes back,
/// the window this spec leaves open until every node reads protocol 6.
#[tokio::test]
async fn st34_a_delete_while_the_bytes_came_is_found_by_the_check_before_the_commit() {
    let bytes = payload("k", 2_000);
    for before_6 in [true, false] {
        let dst = Mem::new();
        *dst.before_protocol_6.lock().unwrap() = before_6;
        *dst.during_download.lock().unwrap() = Some("k".into());
        let r = restore_write(&dst, &side_of("k", &bytes), "p", body_of(&bytes))
            .await
            .unwrap();
        assert_eq!(r, Restored::Newer, "protocol 6: {}", !before_6);
        assert_eq!(stored(&dst, "k"), None, "the key stays deleted");
        assert_eq!(*dst.aborts.lock().unwrap(), 1, "the body is given up");
    }
    for (before_6, comes_back) in [(true, true), (false, false)] {
        let dst = Mem::new();
        *dst.before_protocol_6.lock().unwrap() = before_6;
        *dst.before_commit.lock().unwrap() = Some("k".into());
        let r = restore_write(&dst, &side_of("k", &bytes), "p", body_of(&bytes))
            .await
            .unwrap();
        if comes_back {
            assert_eq!(r, Restored::Written);
            assert_eq!(stored(&dst, "k"), Some(bytes.clone()));
        } else {
            assert_eq!(r, Restored::Newer, "ST-34: PutIfAbsent");
            assert_eq!(stored(&dst, "k"), None);
        }
        assert_eq!(*dst.aborts.lock().unwrap(), 0);
    }
}

/// TESTREVIEW27 (offsite_tests.rs:819): bytes that come back other than the copy's (another MD5,
/// or cut short) are refused: the body is given up and nothing is written. A multipart ETag
/// (with its "-") is no MD5 of the body and is not compared; the chunk hashes check those.
#[tokio::test]
async fn a_restored_body_unlike_the_copy_s_etag_or_length_is_given_up() {
    let bytes = payload("k", 3_000);
    let mut wrong_md5 = side_of("k", &bytes);
    wrong_md5.etag = azlin_proto::hex(&[0u8; 16]);
    let mut longer = side_of("k", &bytes);
    longer.size = ByteSize::new(3_001);
    for s in [wrong_md5, longer] {
        let dst = Mem::new();
        let e = restore_write(&dst, &s, "p", body_of(&bytes))
            .await
            .unwrap_err();
        assert!(e.contains("the copy says"), "{e}");
        assert_eq!(*dst.aborts.lock().unwrap(), 1, "{e}");
        assert!(
            !dst.has_version("b", "k").await.unwrap(),
            "nothing written: {e}"
        );
    }
    let mut multipart = side_of("k", &bytes);
    multipart.etag = "0123456789abcdef0123456789abcdef-3".into();
    let dst = Mem::new();
    let r = restore_write(&dst, &multipart, "p", body_of(&bytes))
        .await
        .unwrap();
    assert_eq!(r, Restored::Written);
    assert_eq!(stored(&dst, "k"), Some(bytes));
    assert_eq!(*dst.aborts.lock().unwrap(), 0);
}

/// TESTREVIEW27 (offsite_tests.rs:819): an object over one Commit entry goes in parts, and its
/// completion carries the protocol-6 check: a key with only a deleted version is not written; a
/// key with none is. One byte over the line goes in parts, one at it does not.
#[tokio::test]
async fn an_object_over_one_entry_is_restored_in_parts_absent_only() {
    let line = crate::s3d::placed::ONE_ENTRY_BYTES;
    let mut big = side_of("big", b"x");
    big.size = line.saturating_add(ByteSize::new(1));
    let dst = Mem::new();
    dst.client_put_delete("big", 10);
    let r = restore_write(&dst, &big, "p", body_of(b"x")).await.unwrap();
    assert_eq!(r, Restored::Newer, "ST-34 in parts");
    assert_eq!(
        *dst.in_parts.lock().unwrap(),
        vec![("big".to_string(), true)]
    );
    assert!(dst
        .db
        .lock()
        .unwrap()
        .object("b", "big", false)
        .unwrap()
        .is_none());
    let fresh = Mem::new();
    let r = restore_write(&fresh, &big, "p", body_of(b"x"))
        .await
        .unwrap();
    assert_eq!(r, Restored::Written);
    assert_eq!(fresh.in_parts.lock().unwrap().len(), 1);
    let mut at_line = side_of("k", b"x");
    at_line.size = line;
    let other = Mem::new();
    let e = restore_write(&other, &at_line, "p", body_of(b"x"))
        .await
        .unwrap_err();
    assert!(
        e.contains("the copy says"),
        "one Commit entry, its length checked: {e}"
    );
    assert!(other.in_parts.lock().unwrap().is_empty());
}

// ---- ARCH27 K8 (RF8): sizes and time limits of the copy -----------------------------------------

/// K8-2: a version's sidecar grows by about 92 bytes a chunk (R42), and the restore read it under
/// a fixed 4 MiB cap: the sidecar of an object over about 180 GB was refused, and the restore
/// stopped at its bucket. The cap now grows with the chunk list up to the largest object, and a
/// 50,000-chunk sidecar (an object of about 195 GB) is read back by the restore's listing.
#[tokio::test]
async fn k8_2_the_restore_reads_the_sidecar_of_an_object_over_180_gb() {
    // the worst chunk entry fits CHUNK_HASH_JSON, its comma included
    let worst = ChunkHash {
        len: u32::MAX,
        blake3: "f".repeat(64),
    };
    let one = serde_json::to_vec(&worst).unwrap().len() as u64 + 1;
    assert!(one <= CHUNK_HASH_JSON.get(), "{one}");
    let chunk = ByteSize::new(azlin_proto::raft::CHUNK_SIZE.to_usize() as u64);
    let at_180_gb = ChunkCount::of(ByteSize::gb(180), chunk);
    assert!(
        sidecar_max(at_180_gb) > ByteSize::mib(4),
        "the old cap is too small for 180 GB"
    );
    // the largest object's sidecar fits the cap the restore reads under
    let most = ChunkCount::most_in(ByteSize::tib(5), chunk, azlin_proto::raft::MAX_PARTS);
    assert_eq!(sidecar_max(most), SIDECAR_MAX);
    assert!(SIDECAR_MAX.get() >= most.get() * one, "{SIDECAR_MAX:?}");
    let n = 50_000u32;
    let side = Sidecar {
        bucket: "b".into(),
        key: "big".into(),
        version: 7,
        size: ByteSize::new(u64::from(n) * chunk.get()),
        etag: "e-1".into(),
        content_type: None,
        user_meta: vec![],
        created_at: 0,
        deleted_at: None,
        cache_control: None,
        content_disposition: None,
        content_encoding: None,
        writer: None,
        chunks: (0..n)
            .map(|_| ChunkHash {
                len: chunk.get() as u32,
                blake3: "a".repeat(64),
            })
            .collect(),
    };
    let json = serde_json::to_vec(&side).unwrap();
    assert!(
        json.len() > 4 << 20,
        "{} bytes: past the old cap",
        json.len()
    );
    assert!(ByteSize::of_len(json.len()) <= sidecar_max(ChunkCount::new(u64::from(n))));
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let path = object_path("b", "big", 7);
    c.put_meta(&sidecar_path(&path), &json).await.unwrap();
    let dir = path.split('/').nth(1).unwrap().to_string();
    let (sides, unread) = bucket_sidecars(&c, &dir).await.unwrap();
    assert!(unread.is_empty(), "{unread:?}");
    assert_eq!(sides.len(), 1, "the restore read the big sidecar");
    assert_eq!(sides[0].chunks.len(), n as usize);
}

/// K8-3: a restore download's time limit was its size at 5 MB/s plus 60 s, while the restore
/// runs 8 downloads at once: on 100 Mbit/s (1.56 MB/s each) every object over about 136 MB was
/// cut off at every restore. K8-15: the Turso export went up in one 30 s limit. The limits now
/// count the size at the slowest rate allowed, so any link of 100 Mbit/s finishes in them.
#[test]
fn k8_3_a_restore_download_on_100_mbit_s_finishes_within_its_limit() {
    let share = Throughput::mbit_per_sec(100).shared_by(RESTORE_PARALLEL as u64);
    for size in [
        ByteSize::mb(136),
        ByteSize::mb(200),
        ByteSize::gib(1),
        ByteSize::gib(100),
        ByteSize::tib(5),
    ] {
        let takes = share.time_for(size);
        let limit = deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK);
        assert!(limit > takes, "{size:?}: {limit:?} < {takes:?}");
        // the old limit, for the record: it was under what the link takes from 200 MB on
        let old = size.get() / 5_000_000 + 60;
        if size >= ByteSize::mb(200) {
            assert!(old < takes.get(), "{size:?}");
        }
    }
    // the export (up to 1 GiB) put in memory: 10 Mbit/s is 860 s for 1 GiB, past 30 s
    let export = azlin_proto::backup::MAX_EXPORT_BYTES;
    let takes = Throughput::mbit_per_sec(10).time_for(export);
    assert!(takes > SMALL, "{takes:?}");
    assert!(deadline_for(export, SLOWEST_RATE, SMALL) > takes);
}

/// K8-3: a download goes on at any pace while bytes come (here one byte every 100 s, 2,000 s in
/// all), and one that stops sending ends with an error after TRANSFER_IDLE instead of holding a
/// restore slot until its outer limit.
#[tokio::test(start_paused = true)]
async fn k8_3_a_slow_download_goes_on_and_a_stalled_one_ends() {
    let slow = futures::stream::unfold(0u32, |i| async move {
        if i == 20 {
            return None;
        }
        tokio::time::sleep(Duration::from_secs(100)).await;
        Some((Ok::<Bytes, NodeError>(Bytes::from_static(b"x")), i + 1))
    });
    let mut body = idle_bounded(Box::pin(slow), TRANSFER_IDLE, "GET slow".into());
    let mut pieces = 0;
    while let Some(piece) = body.next().await {
        piece.unwrap();
        pieces += 1;
    }
    assert_eq!(pieces, 20);
    let stalled = futures::stream::iter(vec![Ok::<Bytes, NodeError>(Bytes::from_static(b"x"))])
        .chain(futures::stream::pending());
    let started = tokio::time::Instant::now();
    let mut body = idle_bounded(Box::pin(stalled), TRANSFER_IDLE, "GET stalled".into());
    assert!(body.next().await.unwrap().is_ok());
    let e = body.next().await.unwrap().unwrap_err();
    assert!(e.to_string().contains("no byte came for 120 s"), "{e}");
    assert_eq!(started.elapsed(), TRANSFER_IDLE);
    assert!(body.next().await.is_none(), "it ends after the error");
}

/// A target that answers a GET with `len` bytes of `z`, `piece` bytes every `every` (and then
/// sends no more, holding the connection open, after `stall_after` pieces); any other request has
/// its body read whole and is answered 201. Returns its base URL.
async fn paced_server(
    len: usize,
    piece: usize,
    every: Duration,
    stall_after: Option<usize>,
) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| async move {
                    let get = req.method() == hyper::Method::GET;
                    let _ = req.into_body().collect().await;
                    let pieces = if get { len.div_ceil(piece) } else { 0 };
                    let body = futures::stream::unfold(0usize, move |i| async move {
                        if i == pieces {
                            return None;
                        }
                        if stall_after == Some(i) {
                            futures::future::pending::<()>().await;
                        }
                        tokio::time::sleep(every).await;
                        let n = piece.min(len - i * piece);
                        Some((
                            Ok::<_, Infallible>(hyper::body::Frame::data(Bytes::from(vec![
                                b'z';
                                n
                            ]))),
                            i + 1,
                        ))
                    });
                    let (status, length) = if get {
                        (StatusCode::OK, len)
                    } else {
                        (StatusCode::CREATED, 0)
                    };
                    Ok::<_, Infallible>(
                        Response::builder()
                            .status(status)
                            .header(hyper::header::CONTENT_LENGTH, length)
                            .body(http_body_util::StreamBody::new(body))
                            .unwrap(),
                    )
                });
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    format!("http://{addr}/copy/")
}

/// TESTREVIEW27 (report 6, MAJOR on 6fc36b1c): the K8-3 test above counted the limits itself and
/// ran `idle_bounded` alone, so `get_stream` back on its old limit (size at 5 MB/s + 60 s) or
/// without the idle bound, `get()` without `next_piece`, and `put_stream` without its
/// TRANSFER_IDLE all stayed green. Here the client's own calls talk to a target that sends 64 KiB
/// per piece far slower than the old limit allows: each transfer comes through whole, past the
/// old limit, and one that stalls ends TRANSFER_IDLE after its last byte, not at its outer limit.
///
/// F4 (TESTROUND28): on a paused clock with a loopback socket, tokio auto-advanced to the client's
/// request timeout while the target's bytes were in flight (alone it failed at once, in a full run
/// it took 230 s for 140 s). The client runs every limit divided by [`DIV`] instead, on the real
/// clock, so a piece every 200 ms stands for one every 10 s and the idle bound is 2.4 s.
#[tokio::test]
async fn k8_3_a_slow_dav_body_restores_and_a_stalled_one_ends() {
    const DIV: u32 = 50;
    let limits = Limits { div: DIV };
    let piece = 64 << 10;
    let len = 16 * piece;
    let size = ByteSize::of_len(len);
    let every = Duration::from_secs(10) / DIV;
    let idle = limits.idle();
    let want = vec![b'z'; len];
    let client = |url: &str| client(url).with_limits_div(DIV);
    // the old limit of a 1 MiB download, divided alike: the slow transfers below outlast it
    let old = Duration::from_secs_f64((size.get() as f64 / 5e6 + 60.0) / f64::from(DIV));
    let outer = limits.of(deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK));
    assert!(
        every * 16 > old && every * 16 < outer && every < idle,
        "{old:?} {outer:?}"
    );
    let ends = |e: String, what: &str| assert!(e.contains(&format!("{what} for 2.4 s")), "{e}");

    // get_stream (the restore's download): 16 pieces at the target's pace, whole
    let c = client(&paced_server(len, piece, every, None).await);
    let started = tokio::time::Instant::now();
    let mut body = c.get_stream("objects/o", size).await.unwrap().unwrap();
    let mut got = Vec::new();
    while let Some(p) = body.next().await {
        got.extend_from_slice(&p.unwrap());
    }
    assert_eq!(got, want, "the slow restore download came through whole");
    assert!(started.elapsed() >= every * 16, "it took the target's pace");

    // get_stream that stalls after 2 pieces: an error TRANSFER_IDLE after the second, not at
    // its outer limit
    let c = client(&paced_server(len, piece, every, Some(2)).await);
    let mut body = c.get_stream("objects/o", size).await.unwrap().unwrap();
    let (mut last, mut pieces) = (tokio::time::Instant::now(), 0);
    let e = loop {
        match body
            .next()
            .await
            .expect("the stream ends with an error, not quietly")
        {
            Ok(p) => {
                pieces += p.len();
                last = tokio::time::Instant::now();
            }
            Err(e) => break e,
        }
    };
    ends(e.to_string(), "no byte came");
    assert_eq!(pieces, 2 * piece, "both pieces came before the stall");
    let quiet = last.elapsed();
    assert!(quiet >= idle && quiet < outer, "{quiet:?}");

    // get() (metadata reads) under a 64 MiB cap: whole at this pace, and a stall ends the same way
    let cap = ByteSize::mib(64);
    let c = client(&paced_server(len, piece, every, None).await);
    let got = c.get("objects/o", None, cap).await.unwrap().unwrap();
    assert_eq!(got.as_ref(), want.as_slice());
    let c = client(&paced_server(len, piece, every, Some(2)).await);
    let started = tokio::time::Instant::now();
    let e = c.get("objects/o", None, cap).await.unwrap_err();
    ends(e.to_string(), "no byte came");
    let took = started.elapsed();
    assert!(took >= every * 2 + idle && took < outer, "{took:?}");

    // put_stream (the copier's upload): a body sent at the same pace goes up whole ...
    let c = client(&paced_server(0, piece, every, None).await);
    let slow: BodyStream = Box::pin(futures::stream::unfold(0usize, move |i| async move {
        if i == 16 {
            return None;
        }
        tokio::time::sleep(every).await;
        Some((Ok(Bytes::from(vec![b'z'; piece])), i + 1))
    }));
    let started = tokio::time::Instant::now();
    c.put_stream("objects/o", slow, size).await.unwrap();
    assert!(
        started.elapsed() >= every * 16,
        "the upload took the body's pace"
    );
    // ... and one that stops after its first piece is given up TRANSFER_IDLE on
    let stalled: BodyStream = Box::pin(
        futures::stream::iter(vec![Ok(Bytes::from(vec![b'z'; piece]))])
            .chain(futures::stream::pending()),
    );
    let started = tokio::time::Instant::now();
    let e = c.put_stream("objects/o2", stalled, size).await.unwrap_err();
    ends(e.to_string(), "no byte moved");
    let took = started.elapsed();
    assert!(took >= idle && took < outer, "{took:?}");
}

/// F4: the client in service runs the limits as they are written, and divided ones say their
/// span in the error as it is.
#[test]
fn f4_the_client_runs_its_limits_undivided_in_service() {
    assert_eq!(client("http://127.0.0.1:1/").limits, Limits::SERVICE);
    assert_eq!(Limits::SERVICE.idle(), TRANSFER_IDLE);
    assert_eq!(Limits::SERVICE.of(SMALL), Duration::from_secs(30));
    assert_eq!(secs_text(TRANSFER_IDLE), "120 s");
    assert_eq!(secs_text(Limits { div: 50 }.idle()), "2.4 s");
}

/// TESTREVIEW27 (report 5, P2 on daa8108a): the `Mem` target wrapped its own Put in a
/// PutIfAbsent, a copy of the node's wrap, so the race test above passed with the node's wrap
/// gone. Both targets build the commit with [`restore_commit`] now. From ST-34's spec: once the
/// group reads protocol 6 the commit over a key whose only version is deleted writes nothing
/// (PreconditionFailed, the key stays deleted); before it, the commit is the Put as it was, and its
/// If-None-Match: * sees live versions only (the window protocol 6 closes).
#[test]
fn st34_the_restore_commit_at_protocol_6_writes_nothing_over_a_deleted_version() {
    let put = |at: i64| RaftRequest::Put {
        bucket: "b".into(),
        key: "k".into(),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(1),
            etag: "e".into(),
            created_at: at,
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: true,
        quota: QuotaCheck::Exempt(ExemptReason::OffsiteRestore),
    };
    assert_eq!(restore_commit(put(1), false), put(1));
    assert_eq!(
        restore_commit(put(1), true),
        RaftRequest::PutIfAbsent {
            inner: Box::new(put(1))
        }
    );
    for (absent_only, want_written) in [(true, false), (false, true)] {
        let dst = Mem::new();
        dst.put("k", b"x", 100);
        let r = dst.apply(RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 200,
            if_match: None,
        });
        assert!(!matches!(r, RaftResponse::PreconditionFailed), "{r:?}");
        let r = dst.apply(restore_commit(put(300), absent_only));
        if want_written {
            assert!(matches!(r, RaftResponse::Written { .. }), "{r:?}");
        } else {
            assert_eq!(r, RaftResponse::PreconditionFailed, "ST-34");
            assert!(
                dst.db
                    .lock()
                    .unwrap()
                    .object("b", "k", false)
                    .unwrap()
                    .is_none(),
                "the deleted key stays deleted"
            );
        }
    }
}

/// TESTREVIEW27 (report 5, the regression of 55da336c): every placed write opens a session within
/// one entry's chunk ids, whatever its caller passes: the S3 front (5 GiB), a part of an object
/// built in parts (4 GiB), the largest object and a length past it with the length unknown; and
/// an off-site restore sizes its session by the object's own length, an empty one included.
#[test]
fn every_write_body_caller_opens_a_session_within_one_entry() {
    use azlin_proto::raft::{MAX_OBJECT_SIZE, MAX_PUT_SIZE};
    let most = crate::s3d::raft::MAX_CHUNKS_PER_ENTRY as u32;
    for max_size in [
        MAX_PUT_SIZE.get(),
        crate::s3d::placed::BUILD_PART_BYTES.get(),
        MAX_OBJECT_SIZE.get(),
        u64::MAX,
    ] {
        let limit = crate::s3d::placed::session_chunk_limit(0, ByteSize::new(max_size));
        assert!(limit <= most, "{max_size}: {limit} chunk ids");
        assert!(limit >= 1);
    }
    assert_eq!(
        crate::s3d::placed::session_chunk_limit(0, MAX_PUT_SIZE),
        1280
    );
    for size in [0, 1, 4 << 20, crate::s3d::placed::ONE_ENTRY_BYTES.get()] {
        let mut s = gen_side("k", 1, None);
        s.size = ByteSize::new(size);
        let (declared, max_size) = restore_sizes(&s);
        let limit = crate::s3d::placed::session_chunk_limit(declared, max_size);
        assert!(
            limit <= most,
            "a restore of {size} bytes: {limit} chunk ids"
        );
        assert!(
            u64::from(limit) * azlin_proto::raft::CHUNK_SIZE.to_usize() as u64 >= size,
            "{size} bytes fit"
        );
    }
}

/// TESTREVIEW27 (report 5): since 55da336c the leader refuses a session over one entry's chunk
/// ids, and an off-site restore of an empty object opened one sized for the largest object, so
/// every empty key failed to come back. Through what the node runs: the restore's session sizes,
/// the session write_body proposes, the leader's own seal and apply; then the restore's commit
/// (its BodyWritten's request, wrapped as the node wraps it) through the seal and apply. The
/// empty object is written.
#[test]
fn an_offsite_restore_of_an_empty_object_writes_it() {
    use crate::s3d::meta::db::MetaDb;
    use crate::s3d::placed::{session_open, BodyWritten};
    use crate::s3d::{seal_entry, LeaderView};
    use azlin_proto::control::{Bucket, ControlSnapshot};
    let snap = ControlSnapshot {
        buckets: vec![Bucket {
            name: "b".into(),
            block_id: 1,
            quota_bytes: azlin_proto::units::ByteSize::gib(1),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        }],
        ..Default::default()
    };
    let mut db = MetaDb::open_memory().unwrap();
    let mut index = 0u64;
    let mut log = |db: &mut MetaDb, req: RaftRequest| {
        let v = LeaderView {
            db,
            snap: &snap,
            frozen_bytes: &std::collections::HashMap::new(),
            now: 1000,
            sure: azlin_proto::raft::Sure::Agreed,
            me: 1,
            group_speaks_6: true,
        };
        let sealed = seal_entry(&v, req, 1, Some([index as u8; 16]))
            .unwrap_or_else(|e| panic!("the leader refused it: {e:?}"));
        index += 1;
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply_logged(&tx, index, Some(1), &sealed, &db.checker).unwrap();
        tx.commit().unwrap();
        r
    };
    let mut s = gen_side("empty", 1, None);
    s.size = ByteSize::new(0);
    s.etag = "d41d8cd98f00b204e9800998ecf8427e".into();
    let (declared, max_size) = restore_sizes(&s);
    let quota = QuotaCheck::Exempt(ExemptReason::OffsiteRestore);
    let open = session_open("b", None, Some(declared), max_size, quota, [7; 16], [7; 32]);
    assert_eq!(log(&mut db, open), RaftResponse::Ok, "the session opens");
    // an empty body: no chunk, no receipt
    let written = BodyWritten {
        chunks: Vec::new(),
        md5: s.etag.clone(),
        sha256: String::new(),
        size: ByteSize::ZERO,
        session: Some([7; 16]),
        receipts: Vec::new(),
        quota,
    };
    let meta = ObjectMeta {
        size: azlin_proto::units::ByteSize::new(0),
        etag: s.etag.clone(),
        ..Default::default()
    };
    let mut commit = restore_commit(
        written.put_request("b".into(), "empty".into(), meta, None, true),
        true,
    );
    // the leader's receipt check passes a commit of no chunks (check_proof); it marks it so
    if let Some((_, _, proof)) = commit.proof_mut() {
        proof.checked = true;
    }
    let r = log(&mut db, commit);
    assert!(matches!(r, RaftResponse::Written { size: 0, .. }), "{r:?}");
    let m = db
        .object("b", "empty", false)
        .unwrap()
        .expect("the empty object");
    assert_eq!(m.size, ByteSize::ZERO);
}

/// DURABLE27 round 2 (a K4 pattern): a restore's progress lived in memory. A restart in the middle
/// of one answered `restore: null`, and `azctl offsite restore --wait` (and the drill) waited for a
/// `done` that never came. It is kept in the state home; one the start finds unfinished is Failed
/// with an error that says the restart cut it off (never done: ARCH27 K5-12), and a new one may
/// start.
#[test]
fn round2_a_restore_cut_off_by_a_restart_is_failed_with_its_error() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(RESTORE_FILE);
    let o = Offsite::default().with_restore_file(p.clone());
    o.set_restore(RestoreState::Writing(RestoreProgress {
        done: 3,
        total: 9,
        ..Default::default()
    }));
    drop(o);
    let again = Offsite::default().with_restore_file(p.clone());
    let st = again.restore.lock().unwrap().clone();
    match &st {
        RestoreState::Failed { error } => assert!(error.contains("cut off"), "{st:?}"),
        other => panic!("the restore was forgotten or passes: {other:?}"),
    }
    assert!(st.passes().is_err());
    assert!(claim_restore(&again.restore), "a new restore may start");
    // a finished one reads as it was
    let report = RestoreReport {
        done: 5,
        total: 5,
        ..Default::default()
    };
    again.set_restore(RestoreState::Done(report.clone()));
    drop(again);
    let third = Offsite::default().with_restore_file(p);
    assert_eq!(*third.restore.lock().unwrap(), RestoreState::Done(report));
}

/// TESTREVIEW27 (DURABLE27, a194003f without a test): a damaged offsite-tried.json loaded as a
/// silent empty list, so every chunk the copy could never give back was asked again with nobody
/// told. Its load is an event naming the file, which says the chunks are asked again.
#[test]
fn a_damaged_offsite_tried_file_is_an_event_and_keeps_no_empty_list() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(TRIED_FILE);
    std::fs::write(&p, b"{torn").unwrap();
    crate::util::logging::tap();
    let o = Offsite::kept_in(Some(p.clone()));
    let ev = crate::util::logging::tapped();
    assert!(
        ev.iter().any(|e| e.kind == "offsite_error"
            && e.message.contains(TRIED_FILE)
            && e.message.contains("asked again")),
        "{ev:?}"
    );
    assert!(o.tried.lock().unwrap().is_empty());
    // a file that is not there (a first start) is no news
    crate::util::logging::tap();
    Offsite::kept_in(Some(d.path().join("none").join(TRIED_FILE)));
    assert!(crate::util::logging::tapped().is_empty());
}

/// ARCH27 K4 ("copier lag counted from this start"): when the copy does not answer, not even the
/// cursor loads, and the failure counted from the round's own start, so after a restart (or at
/// every round) the failure age was 0 and an empty or caught-up group showed no lag at all. It
/// counts from the last success this server kept in its saved state now.
#[tokio::test]
async fn k4_a_copy_that_does_not_answer_lags_from_the_last_success_kept_here() {
    let src = Mem::new();
    let saved = CopyState {
        updated_at: 1_000,
        ..CopyState::default()
    };
    let st = unloaded_state(&src, "the copy's cursor: 503", Some(&saved), 9_000, 9_500).await;
    assert_eq!(st.failing_since, Some(1_000));
    assert_eq!(st.lag.get(), 8_500, "nothing is pending; the failure is");
    assert_eq!(st.last_error.as_deref(), Some("the copy's cursor: 503"));
    // a saved state that was failing already keeps its first failure
    let failing = CopyState {
        updated_at: 1_000,
        failing_since: Some(500),
        ..CopyState::default()
    };
    let st = unloaded_state(&src, "e", Some(&failing), 9_000, 9_500).await;
    assert_eq!(st.lag.get(), 9_000);
    // none saved here: from when this server's copier took its turn
    let st = unloaded_state(&src, "e", None, 9_000, 9_500).await;
    assert_eq!(st.lag.get(), 500);
    // pending versions still count from the start of the group
    src.put("a", b"one", 100);
    let st = unloaded_state(&src, "e", Some(&saved), 9_000, 9_500).await;
    assert_eq!(st.lag.get(), 9_400);
}

/// ARCH27 RF3 (`Volatile<T>`): what a restart drops on purpose says so in its type. The copier's
/// published state is rebuilt from the saved cursor and the copy at its next turn, and the
/// restore's write window only paces writes; the restore itself is kept.
#[test]
fn rf3_a_restart_keeps_the_restore_and_drops_only_what_is_volatile() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join(RESTORE_FILE);
    let o = Offsite::default().with_restore_file(p.clone());
    let copy: &Volatile<Mutex<Option<CopyState>>> = &o.copy;
    *copy.lock().unwrap() = Some(CopyState {
        updated_at: 7,
        ..CopyState::default()
    });
    let _: &Volatile<Mutex<(String, i64)>> = &o.restore_saved;
    let done = RestoreState::Done(RestoreReport {
        done: 2,
        total: 2,
        ..Default::default()
    });
    o.set_restore(done.clone());
    drop(o);
    let again = Offsite::default().with_restore_file(p);
    assert_eq!(*again.copy.lock().unwrap(), None);
    assert_eq!(*again.restore.lock().unwrap(), done);
}

/// K5 (ARCH27 PATTERN offsite.rs:718): a 2xx answer to a listing that names nothing, not even
/// the directory, is no listing. Before the fix it read as an empty directory, and a restore took
/// a bucket's objects for none and reported done.
#[tokio::test]
async fn k5_a_listing_answer_without_a_single_href_is_an_error_not_an_empty_directory() {
    // a target that answers everything 200 with bytes that are no multistatus
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(|_req: Request<Incoming>| async {
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from_static(
                        b"<html>no multistatus</html>",
                    ))))
                });
                let io = hyper_util::rt::TokioIo::new(stream);
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(io, svc)
                    .await;
            });
        }
    });
    let url = format!("http://{addr}/copy/");
    let c = client(&url);
    let r = c.list("objects/").await;
    assert!(
        r.is_err(),
        "K5: a listing that names nothing reads as empty: {r:?}"
    );
    // a real empty directory still lists as empty
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    c.put_bytes("objects/ab/1.obj", Bytes::from_static(b"x"))
        .await
        .unwrap();
    assert_eq!(
        c.list("objects/ab/").await.unwrap(),
        vec!["1.obj".to_string()]
    );
}

// ---- REVIEW28 B4-3 and B4-4: what the copy lacks, said by the copier and by the restore ----------------

/// A version set aside is passed by the cursor: the lag stays 0 and the audit skips it, so nothing
/// told the operator that the copy was incomplete (REVIEW28 B4-3). Three rounds of a target that
/// refuses a big file set it aside; the notice comes after six hours and not before, counts the
/// versions and their bytes, and names no key and no bucket.
#[tokio::test]
async fn b4_3_a_version_the_target_refuses_is_noticed_after_six_hours() {
    let (url, dav) = dav_server().await;
    dav.lock().unwrap().max_put = Some(4_000);
    let c = client(&url);
    let src = Mem::new();
    src.put("tax-return-2025.pdf", &payload("big", 5_000), 100);
    src.put("small.txt", &payload("s", 100), 101);
    let mut st = CopyState::default();
    for n in 1..TARGET_TRIES {
        assert!(round(&src, &c, &mut st, 200).await.is_err(), "round {n}");
    }
    round(&src, &c, &mut st, 200)
        .await
        .expect("the third round sets it aside and goes on");
    assert_eq!(st.unreadable.len(), 1);
    assert!(st.unreadable[0].refused);
    assert_eq!(st.lag.get(), 0, "the cursor passed it: no lag");
    assert_eq!(st.copied_objects, 1, "the small file after it was copied");
    let since = st.unreadable[0].since;
    let at = |after: i64| UnixSecs::new(since + after);
    assert_eq!(unreadable_notice(&st, at(0), SET_ASIDE_ALERT), None);
    assert_eq!(unreadable_notice(&st, at(3_600), SET_ASIDE_ALERT), None);
    assert_eq!(
        unreadable_notice(&st, at(6 * 3_600 - 1), SET_ASIDE_ALERT),
        None
    );
    let notice = unreadable_notice(&st, at(6 * 3_600 + 1), SET_ASIDE_ALERT).expect("six hours");
    assert_eq!(
        notice.kind,
        EventKind::OffsiteUnreadable,
        "a paged kind (it was offsite_error, which nothing reads)"
    );
    let text = notice.text;
    assert!(
        text.contains("1 version(s) (5000 bytes)") && text.contains("1 of them the target refuses"),
        "{text}"
    );
    // the first example: the oldest's version and size, no key
    assert!(
        text.contains(&format!(
            "the first: version {} (5000 bytes)",
            st.unreadable[0].version
        )),
        "{text}"
    );
    assert!(
        !text.contains("tax-return") && !text.contains("bucket b"),
        "the notice names a key or a bucket: {text}"
    );
    // a notice off (0) is the caller's rule; an empty list says nothing
    assert_eq!(
        unreadable_notice(&CopyState::default(), at(100 * 3_600), SET_ASIDE_ALERT),
        None
    );
}

/// REVIEW28 X-DELTA-NODE-DATA-1 (B4-3, B4-5): the copier's two notices through the watcher. The REAL
/// producers (`unreadable_notice`, `purge_burst_notice`) make the notices; the kind of each is the
/// `node_events` row a node writes; the REAL consumer (`watcher::facts_from`, `alerts::evaluate`)
/// opens a page from each. The kind the notices went out under before, `offsite_error`, opens none:
/// the old code's first failing assertion is the missing page. Both kinds are the paged class.
#[test]
fn x_delta_node_data_1_a_set_aside_version_and_a_purge_burst_page_through_the_watcher() {
    use azlin_proto::alerts::{evaluate, Alert};
    use azlin_proto::events::EventClass;
    use azlin_proto::hrana::{Rows, Value};
    let now = 1_800_000_000i64;
    let aside = CopyState {
        unreadable: vec![SetAside {
            bucket: "b".into(),
            key: "k".into(),
            version: 7,
            size: ByteSize::new(4_096),
            created_at: 1,
            error: "chunk x: 3 of 6 shards readable".into(),
            since: now - 7 * 3_600,
            tries: 3,
            next_at: 0,
            refused: false,
        }],
        ..CopyState::default()
    };
    let unreadable = unreadable_notice(&aside, UnixSecs::new(now), SET_ASIDE_ALERT)
        .expect("seven hours set aside");
    let burst =
        purge_burst_notice(PURGE_BURST + 1, PURGE_BURST, PURGE_GRACE, None).expect("a burst");
    for kind in [unreadable.kind, burst.kind] {
        assert_eq!(kind.class(), EventClass::Paged, "{kind}");
    }
    let rows = |cols: &[&str], data: Vec<Vec<Value>>| Rows {
        cols: cols.iter().map(|c| c.to_string()).collect(),
        rows: data,
        ..Default::default()
    };
    let keys = |kinds: &[&str]| -> Vec<String> {
        let tables = azlin_proto::watcher::Tables {
            blocks: rows(
                &[
                    "id",
                    "name",
                    "endpoint",
                    "box_pubkey",
                    "k",
                    "m",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    "b1",
                    "https://b1.example",
                    "pk",
                    2i64,
                    1i64,
                    now - 90 * 86_400
                ]],
            ),
            nodes: rows(
                &[
                    "id",
                    "block_id",
                    "slot",
                    "name",
                    "cluster_addr",
                    "datacenter",
                    "created_at",
                ],
                vec![azlin_proto::args![
                    1i64,
                    1i64,
                    0i64,
                    "n1",
                    "203.0.113.9:7000",
                    "DC-A",
                    now - 30 * 86_400
                ]],
            ),
            events: rows(
                &["node_id", "kind", "at"],
                kinds
                    .iter()
                    .map(|k| azlin_proto::args![1i64, *k, now - 600])
                    .collect(),
            ),
            ..Default::default()
        };
        let facts =
            azlin_proto::watcher::facts_from(&tables, now, Secs::new(120), Some(now + 3 * 86_400));
        evaluate(&facts).iter().map(Alert::key).collect()
    };
    let both = keys(&[unreadable.kind.as_str(), burst.kind.as_str()]);
    assert!(
        both.contains(&"offsite-unreadable:n1".to_string()),
        "a set-aside version pages: {both:?}"
    );
    assert!(
        both.contains(&"offsite-purge-burst:n1".to_string()),
        "a purge burst pages: {both:?}"
    );
    // the kind the notices were before: Info, nothing reads it, no page
    let before = keys(&["offsite_error"]);
    assert!(
        !before.iter().any(|k| k.starts_with("offsite-")),
        "{before:?}"
    );
}

/// A count of waiting purges that does not read is not a 0: the status says it cannot say and the
/// burst notice is not decided from it (K5). A source whose log reads gives its count.
#[tokio::test]
async fn b4_5_a_purge_count_that_does_not_read_is_no_zero() {
    struct NoCount(Mem);
    impl Source for NoCount {
        fn trash(&self) -> Trash {
            self.0.trash()
        }

        async fn versions_after(
            &self,
            after: &VersionCursor,
            limit: usize,
        ) -> Result<Vec<VersionRow>, String> {
            self.0.versions_after(after, limit).await
        }
        async fn version(&self, row: &VersionRow) -> Result<Option<ObjectMeta>, String> {
            self.0.version(row).await
        }
        async fn purges_after(&self, seq: i64, limit: usize) -> Result<Vec<PurgeRow>, String> {
            self.0.purges_after(seq, limit).await
        }
        async fn purges_waiting(&self, _seq: i64) -> Result<u64, String> {
            Err("the read of meta.db did not finish".into())
        }
        async fn snapshot(&self) -> Option<crate::s3d::meta::sm::VerifiedSnapshot> {
            None
        }
        fn read(&self, meta: &ObjectMeta) -> BodyStream {
            self.0.read(meta)
        }
    }
    assert_eq!(waiting_purges(&NoCount(Mem::new()), 0).await, None);
    assert_eq!(waiting_purges(&Mem::new(), 0).await, Some(0));
}

impl Mem {
    /// [`Mem::put_etag`] into any bucket: a version with the ETag a single-part upload of `body` has.
    fn put_to(&self, bucket: &str, key: &str, body: &[u8], at: i64) -> u64 {
        let mut md5 = crate::util::Md5::default();
        md5.update(body);
        let r = self.apply(RaftRequest::Put {
            bucket: bucket.into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(body.len() as u64),
                etag: azlin_proto::hex(&md5.finish()),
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
}

/// The copy's snapshot of `src` as it stands (a vacuumed copy of its meta.db), uploaded as taken at
/// `at`; its index.
pub(super) async fn snapshot_of(
    src: &Mem,
    c: &DavClient,
    dir: &std::path::Path,
    name: &str,
    at: i64,
) -> u64 {
    let snap = dir.join(name);
    src.db.lock().unwrap().vacuum_into(&snap).unwrap();
    let index = *src.index.lock().unwrap();
    let blake3 = crate::s3d::meta::sm::file_blake3(&snap).unwrap();
    let verified = VerifiedSnapshot {
        path: snap,
        index: Some(index),
        blake3,
        cut_at: None,
    };
    upload_snapshot(c, &verified, at).await.unwrap();
    index
}

/// How many shortfalls of `kind` a report counts, in whatever shape it keeps them.
fn short_of(report: &RestoreReport, kind: ShortfallKind) -> u64 {
    report
        .all_shortfalls()
        .iter()
        .filter(|s| s.kind == kind)
        .map(|s| s.count)
        .sum()
}

/// A restore of the copy at `c` into a fresh server, with `dir` for its scratch files.
async fn restore_fresh(c: &DavClient, dir: &std::path::Path) -> (Mem, RestoreReport) {
    let dst = Mem::new();
    let report = restore_with(&dst, c, None, RestoreOptions::default(), dir, &|_| {})
        .await
        .unwrap();
    (dst, report)
}

/// REVIEW28 B4-4 (A): a sidecar the copy's listing names and the provider's GET answers 404 for was
/// passed over without a word, and the report counted what survived and passed. It is an object the
/// copy lists and does not have.
#[tokio::test]
async fn b4_4_a_sidecar_the_copy_lists_and_answers_404_for_is_a_shortfall() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new().cutting();
    src.put("a.txt", &payload("a", 3_000), 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    dav.lock().unwrap().phantom.insert(format!(
        "/copy/{}",
        sidecar_path(&object_path("b", "tax-return-2025.pdf", 5))
    ));
    let dir = tempfile::tempdir().unwrap();
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(report.done, 1, "{report:?}");
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        1,
        "{report:?}"
    );
    let why = report
        .passes()
        .expect_err("a restore that lacks an object the copy lists is not whole");
    assert!(
        why.contains("object(s) the copy lists are not in it"),
        "{why}"
    );
    assert!(!why.contains("tax-return"), "{why}");
}

/// REVIEW28 B4-4: the keys a, b and c were copied and the copy's snapshot lists all three live;
/// the provider lost c's `.json`. The restore compared survivors with survivors (2 of 2, whole);
/// it now compares the snapshot's live objects with the copy and reports c.
#[tokio::test]
async fn b4_4_an_object_whose_sidecar_the_provider_lost_is_reported_missing() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a.txt", &payload("a", 2_000), 100);
    src.put("b.txt", &payload("b", 2_000), 101);
    let lost = src.put("tax-return-2025.pdf", &payload("t", 2_000), 102);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    snapshot_of(&src, &c, dir.path(), "snap.db", 300).await;
    let gone = format!(
        "/copy/{}",
        sidecar_path(&object_path("b", "tax-return-2025.pdf", lost))
    );
    assert!(dav.lock().unwrap().files.remove(&gone).is_some());
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(
        (report.done, report.total),
        (2, 2),
        "the restore writes what survived: {report:?}"
    );
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        1,
        "{report:?}"
    );
    let why = report
        .passes()
        .expect_err("a restore that lacks an object the snapshot has live is not whole");
    assert!(why.contains("not in it"), "{why}");
    assert!(why.contains(&format!("version {lost}")), "{why}");
    assert!(!why.contains("tax-return"), "no key in the report: {why}");
}

/// REVIEW28 B4-4: k was copied, then overwritten, and the provider lost the newer version's `.json`.
/// The snapshot after the overwrite has the old version deleted, so the restore brought back
/// nothing under k and said nothing; the newer version is live in the snapshot and not in the copy.
#[tokio::test]
async fn b4_4_a_newer_version_whose_sidecar_is_lost_is_reported_not_restored_stale() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a.txt", &payload("a", 1_500), 100);
    src.put("k.txt", &payload("k1", 1_000), 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let newer = src.put("k.txt", &payload("k2", 2_000), 300);
    round(&src, &c, &mut st, 400).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    snapshot_of(&src, &c, dir.path(), "snap.db", 500).await;
    let gone = format!("/copy/{}", sidecar_path(&object_path("b", "k.txt", newer)));
    assert!(dav.lock().unwrap().files.remove(&gone).is_some());
    let (dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(
        stored(&dst, "k.txt"),
        None,
        "the old version is not put back"
    );
    assert_eq!(report.done, 1, "{report:?}");
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        1,
        "{report:?}"
    );
    assert!(report.passes().is_err());
}

/// REVIEW28 B4-4 with B4-3: a version the copier set aside (its bytes do not read here) is not in
/// the copy by construction, and the restore says so by name of the cause, not as a lost file.
#[tokio::test]
async fn b4_4_a_version_the_copier_set_aside_is_reported_by_the_restore() {
    let (url, _dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a.txt", &payload("a", 2_000), 100);
    let bad = src.put("big-video.mp4", &payload("v", 4_000), 101);
    src.broken.lock().unwrap().insert(bad);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    assert_eq!(st.unreadable.len(), 1, "the setup: it was set aside");
    let dir = tempfile::tempdir().unwrap();
    snapshot_of(&src, &c, dir.path(), "snap.db", 300).await;
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(report.done, 1, "{report:?}");
    assert_eq!(
        short_of(&report, ShortfallKind::VersionsSetAside),
        1,
        "{report:?}"
    );
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        0,
        "one cause, counted once: {report:?}"
    );
    let why = report.passes().expect_err("the copy lacks a version");
    assert!(why.contains("set aside"), "{why}");
    let line = report
        .shortfalls
        .iter()
        .find(|s| s.kind == ShortfallKind::VersionsSetAside)
        .and_then(|s| s.first.first())
        .expect("a line for it");
    assert!(line.contains("set aside by the copier since"), "{line}");
    assert!(!line.contains("big-video"), "{line}");
}

/// REVIEW28 B4-4: the provider lost the whole directory of a bucket. Nothing in the copy lists it,
/// and no snapshot comparison caught it: the snapshot has live objects in a bucket the copy has no
/// directory for.
#[tokio::test]
async fn b4_4_a_bucket_directory_the_provider_lost_is_reported() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a.txt", &payload("a", 2_000), 100);
    src.put_to("c", "x.bin", &payload("x", 1_000), 101);
    src.put_to("c", "y.bin", &payload("y", 1_000), 102);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    snapshot_of(&src, &c, dir.path(), "snap.db", 300).await;
    remove_tree(
        &mut dav.lock().unwrap(),
        &format!(
            "/copy/objects/{:016x}/",
            azlin_proto::ingest::bucket_id("c")
        ),
    );
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(report.done, 1, "bucket b came back: {report:?}");
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        2,
        "{report:?}"
    );
    assert!(report.passes().is_err());
}

/// REVIEW28 B4-4: a snapshot more than the purge grace older than the copy's last round is not
/// compared with the copy (a key deleted and purged since would read as missing); the report says
/// the comparison did not run.
#[tokio::test]
async fn b4_4_a_snapshot_older_than_the_purge_grace_is_not_compared_with_the_copy() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    src.put("a.txt", &payload("a", 2_000), 100);
    let lost = src.put("b.txt", &payload("b", 2_000), 101);
    let mut st = CopyState::default();
    let late = 100 + PURGE_GRACE.to_i64() + 86_400;
    round(&src, &c, &mut st, late).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    snapshot_of(&src, &c, dir.path(), "snap.db", 100).await;
    let gone = format!("/copy/{}", sidecar_path(&object_path("b", "b.txt", lost)));
    assert!(dav.lock().unwrap().files.remove(&gone).is_some());
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert_eq!(
        short_of(&report, ShortfallKind::ObjectsMissing),
        0,
        "not compared: {report:?}"
    );
    assert_eq!(
        short_of(&report, ShortfallKind::SnapshotOlderThanCopy),
        1,
        "{report:?}"
    );
    assert!(
        report.passes().is_err(),
        "an unverified restore is not whole"
    );
}

// ---- REVIEW28 B4-1: the audit's read-back rotates over the whole copy ---------------------------------

impl Mem {
    /// A live version of `parts` (one chunk each, with the BLAKE3 the chunk has), as a big object is:
    /// its ETag is a multipart one, so only the chunk hashes check its bytes. A placed chunk enters
    /// meta.db only through the checked commit of an upload session (a plain `Put` naming one that
    /// was never committed is refused: "placed chunk .. was never committed"), and its id is the one
    /// the session's nonce gives, so the version is written the way the node writes it.
    fn put_chunked(&self, key: &str, parts: &[Vec<u8>], at: i64) -> u64 {
        let body: Vec<u8> = parts.concat();
        let nonce = *blake3::hash(format!("{key}@{at}").as_bytes()).as_bytes();
        let mut session = [0u8; 16];
        session.copy_from_slice(&nonce[..16]);
        let chunks = parts
            .iter()
            .enumerate()
            .map(|(i, p)| {
                azlin_proto::raft::ChunkRef::placed(
                    azlin_proto::ingest::chunk_id(&nonce, 0, i as u32),
                    p.len() as u32,
                    *blake3::hash(p).as_bytes(),
                    1,
                )
            })
            .collect();
        let roomy = QuotaCheck::Enforce(StoredBytes(u64::MAX));
        let opened = self.apply(RaftRequest::SessionOpen {
            bucket: "b".into(),
            session,
            nonce,
            reserved: body.len() as u64,
            chunk_limit: parts.len() as u32,
            ttl_secs: 3600,
            at,
            quota: roomy,
            replaces: None,
        });
        assert_eq!(opened, RaftResponse::Ok, "the session of {key}");
        let r = self.apply(RaftRequest::Commit {
            bucket: "b".into(),
            key: key.into(),
            meta: ObjectMeta {
                size: azlin_proto::units::ByteSize::new(body.len() as u64),
                etag: format!("x-{}", parts.len()),
                created_at: at,
                chunks,
                ..Default::default()
            },
            if_match: None,
            if_none_match_any: false,
            quota: roomy,
            proof: azlin_proto::raft::Proof {
                session,
                object: 0,
                checked: true,
                ..Default::default()
            },
        });
        let RaftResponse::Written { version, .. } = r else {
            panic!("{r:?}")
        };
        self.bytes.lock().unwrap().insert(version, body);
        version
    }
}

/// Flips one byte of a version's file in the stand-in (rot at the provider).
fn rot(dav: &Shared, key: &str, version: u64, at: usize) {
    let path = format!("/copy/{}", object_path("b", key, version));
    dav.lock().unwrap().files.get_mut(&path).expect("the file")[at] ^= 0x01;
}

/// The audit read the first 2 GiB of the oldest versions (1 in 100 of them) and nothing after that,
/// for ever: rot in a newer version stayed unseen, and the documented "each is read about once a
/// month" was false above 200 GiB. A pass that runs out of budget goes on from there in the next
/// one. Six 10-byte versions and a 25-byte budget read two a pass; the newest is read in the third.
#[tokio::test]
async fn b4_1_the_read_back_budget_rotates_so_the_newest_version_is_read_back() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let mut newest = 0;
    for (i, k) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        newest = src.put_md5(k, b"0123456789", 100 + i as i64);
    }
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    rot(&dav, "f", newest, 3);
    let plan = audit::Plan {
        every_secs: 1,
        sample_one_in: 1,
        read_budget: 25,
        ..audit::Plan::default()
    };
    let mut found = Vec::new();
    for pass in 0..4i64 {
        let s = audit_pass(&src, &c, &mut st, 300 + 100 * pass, &plan).await;
        assert!(
            s.read_back <= 2,
            "pass {pass} read {} back: {s:?}",
            s.read_back
        );
        if pass == 2 {
            assert!(
                matches!(
                    s.gaps.first().map(|g| &g.kind),
                    Some(audit::GapKind::Damaged(_))
                ),
                "{s:?}"
            );
        }
        found.push(s.found);
    }
    assert_eq!(
        found,
        [0, 0, 1, 0],
        "found in the pass that reached the newest"
    );
    assert!(
        st.audit.swept_at.is_some(),
        "the third pass reached the end of the copy: a rotation is complete"
    );
}

/// A version bigger than the pass's whole budget is read back all the same: a pass reads at least
/// one version, so a rotation always moves on. The old test (`0 + size <= budget`) never read it.
#[tokio::test]
async fn b4_1_a_version_over_the_budget_is_not_skipped() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let v = src.put_md5("a", b"0123456789", 100);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    rot(&dav, "a", v, 5);
    let plan = audit::Plan {
        every_secs: 1,
        sample_one_in: 1,
        read_budget: 5,
        ..audit::Plan::default()
    };
    let s = audit_pass(&src, &c, &mut st, 300, &plan).await;
    assert_eq!(s.found, 1, "{s:?}");
}

/// A version over `whole_read_max` is checked by a few of its chunks instead of being skipped (a
/// 5 TiB object read whole would hold the copier for hours), and a rotten chunk is found; one with
/// no chunk hashes is said (`unverified`), not read.
#[tokio::test]
async fn b4_1_a_big_version_is_checked_by_slices_and_one_without_hashes_is_said() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let parts: Vec<Vec<u8>> = (0..3u8).map(|i| vec![i + 7; 10]).collect();
    let big = src.put_chunked("big", &parts, 100);
    let nohash = src.put_md5("plain", b"01234567890123456789", 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    let plan = audit::Plan {
        every_secs: 1,
        sample_one_in: 1,
        whole_read_max: ByteSize::new(8),
        ..audit::Plan::default()
    };
    // whole: the slices of 3 chunks are all 3
    let whole = audit_pass(&src, &c, &mut st, 300, &plan).await;
    assert_eq!(whole.found, 0, "{whole:?}");
    assert_eq!(whole.read_back, 1, "the big one by slices: {whole:?}");
    assert_eq!(whole.read_bytes.get(), 30, "{whole:?}");
    assert_eq!(whole.unverified, 1, "the one with no hashes: {whole:?}");
    let _ = nohash;
    // chunk 2 rots at the provider
    rot(&dav, "big", big, 25);
    let s = audit_pass(&src, &c, &mut st, 400, &plan).await;
    assert_eq!(s.found, 1, "{s:?}");
    assert!(
        matches!(&s.gaps[0].kind, audit::GapKind::Damaged(why) if why.contains("chunk 2")),
        "{s:?}"
    );
}

/// The chunks a pass picks of a big version: four consecutive ones (all of a smaller one), and
/// the passes' seeds come round to every chunk.
#[test]
fn b4_1_slices_cover_every_chunk_of_a_big_object_over_passes() {
    let row = VersionRow {
        bucket: "b".into(),
        key: "big".into(),
        version: 9,
        size: 10,
        created_at: 0,
        deleted_at: None,
    };
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..40i64 {
        let picked = audit::slice_indices(seed, &row, 10);
        assert_eq!(picked.len(), 4, "{picked:?}");
        let distinct: std::collections::BTreeSet<_> = picked.iter().collect();
        assert_eq!(distinct.len(), 4, "{picked:?}");
        assert_eq!(
            picked,
            audit::slice_indices(seed, &row, 10),
            "deterministic"
        );
        seen.extend(picked);
    }
    assert_eq!(
        seen.len(),
        10,
        "every chunk is picked by some pass: {seen:?}"
    );
    assert_eq!(audit::slice_indices(1, &row, 2).len(), 2);
    assert!(audit::slice_indices(1, &row, 0).is_empty());
}

/// A deleted or overwritten version waiting for its purge is checked by name only: a restore writes
/// the newest live one, and these would eat the budget.
#[tokio::test]
async fn b4_1_a_version_waiting_for_its_purge_is_checked_by_name_only() {
    let (url, dav) = dav_server().await;
    let c = client(&url);
    let src = Mem::new();
    let gone = src.put_md5("gone", b"0123456789", 100);
    let live = src.put_md5("live", b"0123456789", 101);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.apply(RaftRequest::Delete {
        bucket: "b".into(),
        key: "gone".into(),
        at: 250,
        if_match: None,
    });
    rot(&dav, "gone", gone, 2);
    let s = audit_pass(&src, &c, &mut st, 300, &audit_all()).await;
    assert_eq!((s.checked, s.found, s.read_back), (2, 0, 1), "{s:?}");
    rot(&dav, "live", live, 2);
    let s = audit_pass(&src, &c, &mut st, 400, &audit_all()).await;
    assert_eq!(s.found, 1, "the live one is read back: {s:?}");
}

/// The pass's budget follows the live bytes: the floor for a small copy, and what reads the whole
/// copy back in the coverage window for a big one (about 66 GB a pass at 4 TB, every 6 h, 30 days).
#[test]
fn b4_1_the_pass_budget_follows_the_stored_bytes() {
    let plan = audit::Plan::default();
    assert_eq!(
        audit::pass_budget(&plan, ByteSize::ZERO).get(),
        audit::READ_BUDGET
    );
    assert_eq!(
        audit::pass_budget(&plan, ByteSize::gib(100)).get(),
        audit::READ_BUDGET,
        "100 GiB: the floor reads it in time"
    );
    let big = audit::pass_budget(&plan, ByteSize::tb(4));
    assert!(
        (60_000_000_000..70_000_000_000).contains(&big.get()),
        "{big:?}"
    );
    assert!(audit::pass_budget(&plan, ByteSize::MAX).get() > big.get());
    let fast = audit::Plan {
        every_secs: 1,
        ..plan
    };
    assert_eq!(
        audit::pass_budget(&fast, ByteSize::tb(4)).get(),
        audit::READ_BUDGET
    );
}

/// An audit state written before the rotation (or by an older leader) reads with its defaults: the
/// rotation starts at the first version.
#[test]
fn b4_1_an_audit_state_from_before_the_rotation_reads_with_defaults() {
    let old: audit::AuditState = serde_json::from_str("{}").unwrap();
    assert_eq!(old.read_from, VersionCursor::default());
    assert_eq!(old.next_from, None);
    assert_eq!(old.swept_at, None);
    assert!(old.budget.is_zero());
}

/// D11 (X-DELTA-NODE-INIT-26; ARCH29 9.10.10; `planning/architecture.md` S40): a lost chunk asked of the copy at a
/// stamp AHEAD of the clock (a clock that stepped back) is asked again, whatever came of the ask: before, the wait
/// saturated to zero and the chunk was not asked for the days the clock needed to catch up, plus ten minutes. A
/// step of the clock is no reason to ask twice, and a chunk no version holds is never asked again.
#[test]
fn d11_a_lost_chunk_asked_at_a_stamp_in_the_future_is_asked_again() {
    let now = 1_800_000_000;
    for ahead in [601, 3_600, 86_400, 30 * 86_400] {
        for outcome in [Outcome::Failed, Outcome::NotYet { version: 50 }] {
            let asked = Asked {
                at: now + ahead,
                outcome,
            };
            assert!(ask_again(asked, now, 49), "{ahead} s ahead, {outcome:?}");
        }
    }
    for ahead in [0, 5, 600] {
        let asked = Asked {
            at: now + ahead,
            outcome: Outcome::Failed,
        };
        assert!(
            !ask_again(asked, now, 0),
            "{ahead} s ahead was asked a moment ago"
        );
    }
    let gone = Asked {
        at: now + 86_400,
        outcome: Outcome::Gone,
    };
    assert!(!ask_again(gone, now, u64::MAX), "gone stays gone");
}

/// RED when a copy or a restore does not get through the program that has the login: the copier says a
/// name that the program does not take, or bytes are lost on the way.
#[tokio::test]
async fn a_whole_copy_and_its_restore_go_through_the_program() {
    let (url, dav) = dav_server().await;
    let c = beside(&url, Some(SEAL_KEY), 100);
    let src = Mem::new().cutting();
    *src.group.lock().unwrap() = Read::Found("01ABCdef".to_string());
    let large = payload("large", 3 * 1024 * 1024 + 5);
    src.put("a.txt", &payload("a", 3_000), 100);
    src.put("empty", b"", 101);
    let version = src.put("large", &large, 102);
    let group = c.at(&GroupDir::named(1, "01ABCdef").dir);
    let mut st = CopyState::default();
    let done = round(&src, &group, &mut st, 200).await.unwrap();
    assert_eq!((done.objects, st.last_error.clone()), (3, None));
    {
        let held = dav.lock().unwrap();
        let below = "/copy/groups/000001-01ABCdef/";
        assert!(held
            .files
            .keys()
            .all(|k| k.starts_with(below) && !k.ends_with(layout::PART)));
        let object = object_path("b", "large", version);
        assert!(held.files[&format!("{below}{object}")] == large);
        for path in [CURSOR.to_string(), sidecar_path(&object)] {
            assert!(
                held.files[&format!("{below}{path}")].starts_with(seal::MAGIC),
                "{path}"
            );
        }
        assert!(
            held.files.keys().any(|k| k.ends_with(".db")),
            "{:?}",
            held.files.keys()
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let (_dst, report) = restore_fresh(&c, dir.path()).await;
    assert!(report.done == 3 && report.failed.is_empty(), "{report:?}");
    assert_eq!(
        copy_groups(&c).await.unwrap().len(),
        2,
        "the root and the group"
    );
}

/// RED when the copier forgets a version that may leave the copy only later, or stops copying for it.
#[tokio::test]
async fn what_may_not_leave_the_copy_yet_leaves_it_in_a_later_round() {
    let (url, dav) = dav_server().await;
    let c = beside(&url, None, 3);
    let src = Mem::new();
    let old: Vec<u64> = (0..2)
        .map(|n| src.put("a", &[n; 9], 100 + i64::from(n)))
        .collect();
    src.put("a", b"the newest", 103);
    let mut st = CopyState::default();
    round(&src, &c, &mut st, 200).await.unwrap();
    src.apply(RaftRequest::Retention {
        at: 10_000,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![("b".into(), 9_000)],
    });
    src.put("b", b"after it", 10_001);
    let done = round(&src, &c, &mut st, 10_100).await.unwrap();
    assert_eq!(
        (done.objects, done.purged),
        (1, 1),
        "two files of three went, then one more"
    );
    assert_eq!((st.last_error.clone(), st.lag), (None, Secs::ZERO));
    let holds = |version: u64| {
        let path = format!("/copy/{}", object_path("b", "a", version));
        dav.lock().unwrap().files.contains_key(&path)
    };
    assert_eq!(
        old.iter().map(|v| holds(*v)).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(
        Source::purges_waiting(&src, st.purge_seq).await,
        Ok(1),
        "it is not forgotten"
    );
    // an hour later, which is a program that has let none go yet
    let c = beside(&url, None, 3);
    let done = round(&src, &c, &mut st, 13_800).await.unwrap();
    assert_eq!((done.purged, holds(old[1])), (1, false));
}
