//! The mover's copy of one object, run against an S3 stand-in: a big object goes as the parts its
//! [`part_plan`] gives, each a range of the one version on the source, and what the destination then
//! holds is read back and compared.

use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use azlin_proto::s3req::S3Client;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};

use super::*;

/// What the stand-in holds and saw.
#[derive(Default)]
struct S3 {
    /// (bucket, key) to bytes.
    objects: BTreeMap<(String, String), Vec<u8>>,
    /// The multipart upload in progress: part number to bytes.
    parts: BTreeMap<u32, Vec<u8>>,
    /// Whether that upload was started with the mover's mark.
    upload_marked: bool,
    /// Every UploadPart's part number, in order.
    sent: Vec<u32>,
    /// Every range GET of the source: its first and last byte, in order.
    ranges: Vec<(u64, u64)>,
    /// The objects that carry the mover's mark.
    marked: BTreeSet<(String, String)>,
    /// What the stand-in does to an object that was just stored.
    after_store: Option<fn(&mut Vec<u8>)>,
    /// Somebody else writes over each object right after it was stored.
    overwritten: bool,
}

impl S3 {
    /// Stores an object as the test wants it, with the mover's mark if it came with one.
    fn store(&mut self, at: (String, String), mut bytes: Vec<u8>, marked: bool) {
        if let Some(change) = self.after_store {
            change(&mut bytes);
        }
        if marked && !self.overwritten {
            self.marked.insert(at.clone());
        }
        self.objects.insert(at, bytes);
    }
}

type Shared = Arc<Mutex<S3>>;

const ETAG: &str = "\"v1\"";

fn query(q: &str, name: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (k == name).then(|| v.to_string())
    })
}

/// Path-style S3 as far as the mover uses it: HEAD, GET with a Range and If-Match, PUT,
/// CreateMultipartUpload, UploadPart, CompleteMultipartUpload (the parts by number) and abort.
/// Signatures are not checked.
async fn serve(s3: Shared, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().as_str().to_string();
    let path = req.uri().path().trim_start_matches('/').to_string();
    let q = req.uri().query().unwrap_or("").to_string();
    let header = |n: &str| {
        req.headers()
            .get(n)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    let (range, if_match) = (header("range"), header("if-match"));
    let marked = header(azlin_proto::raft::MOVED_HEADER).is_some();
    let body = req.into_body().collect().await.unwrap().to_bytes().to_vec();
    let (bucket, key) = path.split_once('/').unwrap_or((path.as_str(), ""));
    let at = (bucket.to_string(), key.to_string());
    let mut s = s3.lock().unwrap();
    let answer = |status: u16, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header("etag", ETAG)
            .body(Full::new(Bytes::from(body)))
            .unwrap()
    };
    let r = match method.as_str() {
        "HEAD" => match s.objects.get(&at) {
            Some(o) => {
                let mut head = Response::builder()
                    .status(200)
                    .header("etag", ETAG)
                    .header("content-length", o.len());
                if s.marked.contains(&at) {
                    head = head.header(azlin_proto::raft::MOVED_HEADER, "1");
                }
                head.body(Full::new(Bytes::new())).unwrap()
            }
            None => answer(404, vec![]),
        },
        "GET" => match s.objects.get(&at).cloned() {
            None => answer(404, vec![]),
            Some(_) if if_match.as_deref().is_some_and(|m| m != ETAG) => answer(412, vec![]),
            Some(o) => match range.as_deref().and_then(|r| r.strip_prefix("bytes=")) {
                Some(r) => {
                    let (a, b) = r.split_once('-').unwrap();
                    let a: u64 = a.parse().unwrap();
                    // without a last byte: to the end
                    let b: u64 = b.parse().unwrap_or(o.len() as u64 - 1);
                    if bucket == "src" {
                        s.ranges.push((a, b));
                    }
                    answer(206, o[a as usize..=b as usize].to_vec())
                }
                None => answer(200, o),
            },
        },
        "POST" if query(&q, "uploads").is_some() => {
            s.parts.clear();
            s.upload_marked = marked;
            answer(
                200,
                b"<InitiateMultipartUploadResult><UploadId>u1</UploadId></InitiateMultipartUploadResult>"
                    .to_vec(),
            )
        }
        "PUT" if query(&q, "uploadId").is_some() => {
            let n: u32 = query(&q, "partNumber").unwrap().parse().unwrap();
            s.sent.push(n);
            s.parts.insert(n, body);
            answer(200, vec![])
        }
        "POST" if query(&q, "uploadId").is_some() => {
            let whole: Vec<u8> = s.parts.values().flatten().copied().collect();
            let marked = s.upload_marked;
            s.store(at, whole, marked);
            answer(200, b"<CompleteMultipartUploadResult/>".to_vec())
        }
        "DELETE" if query(&q, "uploadId").is_some() => answer(204, vec![]),
        "PUT" => {
            s.store(at, body, marked);
            answer(200, vec![])
        }
        _ => answer(405, vec![]),
    };
    Ok(r)
}

async fn s3_standin() -> (String, Shared) {
    let s3: Shared = Arc::new(Mutex::new(S3::default()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = s3.clone();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let s = shared.clone();
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| serve(s.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    (format!("http://{addr}"), s3)
}

/// TESTREVIEW27 (report 6, on ba3c46df): the K8-4 test repeated azlin-proto's `PartPlan` checks,
/// and the copy loop that now takes its ranges from `plan.range(i)` never ran. Here
/// `copy_object` copies an object of two parts and a tail between two buckets of a stand-in: it
/// sends exactly the plan's part numbers, each GET is the plan's range of the one version, and
/// the destination's bytes are the source's.
#[tokio::test]
async fn k8_4_copy_object_sends_the_plan_s_parts_and_the_bytes_reassemble_equal() {
    azinit::util::install_crypto_provider();
    let (endpoint, s3) = s3_standin().await;
    let part = azlin_proto::raft::MIN_PART_SIZE;
    let size = 2 * part.get() + 12_345;
    let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    s3.lock()
        .unwrap()
        .objects
        .insert(("src".into(), "big.bin".into()), data.clone());
    let src = S3Client::with_static_keys(&endpoint, "src", "ak", "sk");
    let dst = S3Client::with_static_keys(&endpoint, "dst", "ak", "sk");
    let o = Listed {
        key: "big.bin".into(),
        etag: ETAG.into(),
        size,
        last_modified: 0,
    };
    let mark = ("x-amz-meta-azlin-moved".to_string(), "1".to_string());
    let copied = copy_object(
        &azinit::util::http::build_client(std::time::Duration::from_secs(30)),
        &src,
        &dst,
        &o,
        vec![],
        &mark,
        part,
    )
    .await
    .unwrap();
    assert!(matches!(copied, Copied::Bytes(n) if n == size));
    let plan = part_plan(&o.key, ByteSize::new(size), part).unwrap();
    assert_eq!(plan.parts, 3);
    let s = s3.lock().unwrap();
    let want: Vec<u32> = (1..=plan.parts).collect();
    assert_eq!(s.sent, want, "the plan's part numbers, each once, in order");
    let ranges: Vec<(u64, u64)> = (0..plan.parts)
        .map(|i| {
            let (start, len) = plan.range(i).unwrap();
            (start.get(), start.get() + len.get() - 1)
        })
        .collect();
    assert_eq!(s.ranges, ranges);
    assert_eq!(
        s.objects.get(&("dst".to_string(), "big.bin".to_string())),
        Some(&data),
        "the destination's bytes are the source's"
    );
}

/// Copies an object of `size` bytes in parts of `part` with the conditions `cond`, on a stand-in that
/// `prepare` made ready.
async fn copy_one(
    size: u64,
    cond: Vec<(String, String)>,
    prepare: impl FnOnce(&mut S3),
) -> anyhow::Result<Copied> {
    azinit::util::install_crypto_provider();
    let (endpoint, s3) = s3_standin().await;
    {
        let mut s = s3.lock().unwrap();
        let bytes = (0..size).map(|i| (i % 251) as u8).collect();
        s.objects.insert(("src".into(), "f".into()), bytes);
        prepare(&mut s);
    }
    let o = Listed {
        key: "f".into(),
        etag: ETAG.into(),
        size,
        last_modified: 0,
    };
    copy_object(
        &azinit::util::http::build_client(std::time::Duration::from_secs(30)),
        &S3Client::with_static_keys(&endpoint, "src", "ak", "sk"),
        &S3Client::with_static_keys(&endpoint, "dst", "ak", "sk"),
        &o,
        cond,
        &("x-amz-meta-azlin-moved".to_string(), "1".to_string()),
        azlin_proto::raft::MIN_PART_SIZE,
    )
    .await
}

/// A small file, an empty one, and one that goes in three parts.
fn sizes() -> [u64; 3] {
    [
        1_000,
        0,
        2 * azlin_proto::raft::MIN_PART_SIZE.get() + 12_345,
    ]
}

/// Later the old copy is deleted, so a copy that is not what was sent must end the move before the
/// switch: one byte is another one, the end is missing, or there is something behind the end.
#[tokio::test]
async fn a_copy_that_is_not_what_was_sent_is_an_error() {
    let changes: [fn(&mut Vec<u8>); 3] = [
        |b| match b.last_mut() {
            Some(last) => *last ^= 1,
            None => b.push(0),
        },
        |b| {
            if b.pop().is_none() {
                b.push(0);
            }
        },
        |b| b.push(0),
    ];
    for size in sizes() {
        let good = copy_one(size, vec![], |_| ()).await.unwrap();
        assert!(matches!(good, Copied::Bytes(n) if n == size), "{size}");
        for (i, change) in changes.into_iter().enumerate() {
            let e = copy_one(size, vec![], |s| s.after_store = Some(change))
                .await
                .err()
                .unwrap_or_else(|| panic!("{size} bytes, change {i}: taken for a good copy"));
            assert!(
                format!("{e:#}").contains("other bytes than were sent"),
                "{size} bytes, change {i}: {e:#}"
            );
        }
    }
}

/// Before the switch only this run writes on the destination, so a copy that somebody replaced is an
/// error. After the switch the users of the bucket write there, and what they wrote stays.
#[tokio::test]
async fn a_copy_that_somebody_replaced_is_an_error_only_before_the_switch() {
    for size in sizes() {
        let e = copy_one(size, vec![], |s| s.overwritten = true)
            .await
            .err()
            .unwrap_or_else(|| panic!("{size} bytes: nobody but the run may write there"));
        assert!(format!("{e:#}").contains("gone or replaced"), "{e:#}");
        let after = copy_one(size, if_moved(), |s| s.overwritten = true)
            .await
            .unwrap();
        assert!(matches!(after, Copied::Conflict), "{size} bytes");
    }
}
