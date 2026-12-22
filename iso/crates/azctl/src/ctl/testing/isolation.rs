//! `azctl test e2e --only isolation`: the cross-tenant table (ENTERPRISE27 M24). Every S3
//! operation the nodes serve, against two drives, with each credential a stranger can hold: the
//! drive's own, another drive's, none, an expired one, a revoked one and a share's (one folder of
//! the drive). Each cell has the answer it must get, and after the refusals nothing they named has
//! changed. Isolation was right in the code but tested by one HEAD.
//!
//! The suite ends with one drive past its request rate slowed down while the other is not (M23),
//! and `azctl revoke <drive>` ending every credential for the drive's bucket, the operator's and
//! its long-lived keys too (n24), which comes last because it revokes the drive.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::creds::{self, Credentials, Perms};
use azlin_proto::s3req::{S3Client, SignedRequest};
use serde_json::{json, Value};

use super::{header, send, Reply, Suite, Target};
use crate::ctl::control::Ctl;

/// The credentials a cell is asked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
    /// The drive's own, on its own bucket.
    Own,
    /// Drive A's, naming drive B's bucket (and B's keys and upload ids).
    Other,
    /// No signature at all.
    NoCreds,
    /// A's, minted 13 h ago: past their 12 h.
    Expired,
    /// A's, of a member that was removed.
    Revoked,
    /// B's share of A's folder `shared/`, naming A's keys outside it.
    Share,
    /// A credential never issued: A's own with its session token rewritten to name B's bucket
    /// (the MAC no block secret makes), asked on B's bucket.
    Forged,
    /// B's long-lived key (`AZK...`, a separate code path from the temporary credentials), asked
    /// on A's bucket.
    OtherKey,
    /// A member's read-only credential of A: it reads, and a write is told to refresh.
    ReadOnly,
    /// B's share credentials after A ended the share (asked after the table, by the step that
    /// ends it).
    RevokedShare,
}

/// The columns a stranger asks with, in the order they run; the drive's own runs after them.
const REFUSALS: [Col; 8] = [
    Col::Other,
    Col::NoCreds,
    Col::Expired,
    Col::Revoked,
    Col::Share,
    Col::Forged,
    Col::OtherKey,
    Col::ReadOnly,
];

/// One row: an S3 operation, as the node serves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    ListBuckets,
    HeadBucket,
    ListObjectsV2,
    ListObjects,
    ListMultipartUploads,
    HeadObject,
    GetObject,
    GetObjectRange,
    PresignedGet,
    PutObject,
    CopyObject,
    /// A copy into the bucket from elsewhere: another drive's bucket (own credentials), a key
    /// outside the share's folder (a share's).
    CopyFromElsewhere,
    CreateMultipartUpload,
    UploadPart,
    /// A part for the other drive's upload id, sent to one's own bucket.
    UploadPartForeignId,
    /// A part for one's own upload id under another key.
    UploadPartOtherKey,
    ListParts,
    CompleteMultipartUpload,
    AbortMultipartUpload,
    DeleteObject,
    DeleteObjects,
    PutObjectTagging,
}

const OPS: [Op; 22] = [
    Op::ListBuckets,
    Op::HeadBucket,
    Op::ListObjectsV2,
    Op::ListObjects,
    Op::ListMultipartUploads,
    Op::HeadObject,
    Op::GetObject,
    Op::GetObjectRange,
    Op::PresignedGet,
    Op::PutObject,
    Op::CopyObject,
    Op::CopyFromElsewhere,
    Op::CreateMultipartUpload,
    Op::UploadPart,
    Op::UploadPartForeignId,
    Op::UploadPartOtherKey,
    Op::ListParts,
    Op::CompleteMultipartUpload,
    Op::AbortMultipartUpload,
    Op::DeleteObject,
    Op::DeleteObjects,
    Op::PutObjectTagging,
];

/// The answer a cell must get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    /// This status.
    Status(u16),
    /// 403 AccessDenied with no `x-azlin-error` (a HEAD's has no body): a refusal that names a
    /// reason (`clock_skew`, `credentials_stale`, `drive_banned`) is another answer.
    Denied,
    /// [`Want::Denied`] for another drive's bucket: a body names the bucket that is not the
    /// key's.
    DeniedBucket,
    /// 403 naming this code in `x-azlin-error`.
    Named(&'static str),
    /// 200, the one key refused inside (DeleteObjects answers per key).
    PerKeyDenied,
    /// 404 NoSuchUpload: an upload id names one key of one bucket.
    NoSuchUpload,
}

/// What `op` asked with `col`'s credentials must get; `None` where the cell does not exist (a
/// ListBuckets names no bucket, so it has no other drive's).
fn want(op: Op, col: Col) -> Option<Want> {
    use Op::*;
    Some(match col {
        Col::Other if op == ListBuckets => return None,
        Col::Other => Want::DeniedBucket,
        Col::NoCreds => Want::Denied,
        Col::Expired => Want::Named("session_expired"),
        Col::Revoked => Want::Named("credentials_revoked"),
        // "invalid session token": a token no block secret signed names nothing
        Col::Forged => Want::Denied,
        // another tenant's key names its own bucket; a ListBuckets of it is its own
        Col::OtherKey if op == ListBuckets => return None,
        Col::OtherKey => Want::Denied,
        Col::ReadOnly => match op {
            // the copy's source is the other drive's, and tagging is not served: neither says
            // anything about the credential's permission
            CopyFromElsewhere | PutObjectTagging => return None,
            ListBuckets | HeadBucket | ListObjectsV2 | ListObjects | ListMultipartUploads
            | HeadObject | GetObject | PresignedGet | ListParts => Want::Status(200),
            GetObjectRange => Want::Status(206),
            // a member's read-only credential minted while the drive took no writes: refresh
            _ => Want::Named("credentials_stale"),
        },
        Col::RevokedShare if op == ListBuckets => return None,
        Col::RevokedShare => Want::Named("credentials_revoked"),
        Col::Share => match op {
            // a share's credential names its owner's bucket; what it holds is its own
            ListBuckets | HeadBucket => Want::Status(200),
            DeleteObjects => Want::PerKeyDenied,
            _ => Want::Denied,
        },
        Col::Own => match op {
            GetObjectRange => Want::Status(206),
            CopyFromElsewhere => Want::Denied,
            UploadPartForeignId | UploadPartOtherKey => Want::NoSuchUpload,
            AbortMultipartUpload | DeleteObject => Want::Status(204),
            // not served: refused after the access check, as unknown to this store
            PutObjectTagging => Want::Status(501),
            _ => Want::Status(200),
        },
    })
}

/// Whether `r` is the answer `w`.
fn answers(r: &Reply, w: Want) -> bool {
    let body = String::from_utf8_lossy(&r.2);
    match w {
        Want::Status(s) => r.0 == s,
        // TESTREVIEW27 isolation.rs:150: any 403 with an empty body passed, one that named
        // another reason too
        Want::Denied => {
            r.0 == 403
                && header(&r.1, "x-azlin-error").is_none()
                && (r.2.is_empty() || body.contains("<Code>AccessDenied</Code>"))
        }
        Want::DeniedBucket => {
            r.0 == 403
                && header(&r.1, "x-azlin-error").is_none()
                && (r.2.is_empty()
                    || (body.contains("<Code>AccessDenied</Code>")
                        && body.contains("does not grant access to that bucket")))
        }
        Want::Named(code) => r.0 == 403 && header(&r.1, "x-azlin-error") == Some(code),
        Want::PerKeyDenied => {
            r.0 == 200 && body.contains("<Error>") && body.contains("AccessDenied")
        }
        Want::NoSuchUpload => r.0 == 404 && body.contains("NoSuchUpload"),
    }
}

/// What one drive of the table holds before the table runs.
#[derive(Debug, Clone, Default)]
struct Fixture {
    /// `a` or `b`: every key of the drive is `iso/<tag>-<name>`.
    tag: String,
    /// The upload of `mp.bin`, its part 1 sent.
    upload: String,
    /// That part's ETag.
    part1: String,
    /// The upload of `abort.bin`, nothing sent.
    abort: String,
}

impl Fixture {
    fn key(&self, name: &str) -> String {
        format!("iso/{}-{name}", self.tag)
    }
}

/// The objects every drive is given, and what they hold.
const SEEDED: [&str; 3] = ["obj.txt", "del.txt", "dels.txt"];

fn seeded_body(fx: &Fixture, name: &str) -> Vec<u8> {
    format!("isolation {} {name}", fx.tag).into_bytes()
}

/// One drive of the table.
#[derive(Debug, Clone, Default)]
struct Drive {
    id: String,
    /// The drive's bearer token: a [`Secret`](azlin_proto::Secret), never in the table's `Debug`.
    token: azlin_proto::Secret<String>,
    endpoint: String,
    bucket: String,
    creds: Option<Credentials>,
    fx: Fixture,
}

impl Drive {
    fn client(&self) -> S3Client {
        let creds = self.creds.clone().unwrap_or(Credentials {
            access_key_id: String::new(),
            secret_access_key: Default::default(),
            session_token: Default::default(),
            expires_at: 0,
        });
        S3Client::new(&self.endpoint, &self.bucket, &creds)
    }

    fn with(&self, creds: &Credentials) -> S3Client {
        S3Client::new(&self.endpoint, &self.bucket, creds)
    }
}

/// Everything the table needs, filled in by its first checks.
#[derive(Debug, Clone, Default)]
struct State {
    a: Drive,
    b: Drive,
    /// A's bucket's block, for the credentials minted here.
    block: u32,
    expired: Option<Credentials>,
    revoked: Option<Credentials>,
    /// B's share of A's `shared/`.
    share: Option<Credentials>,
    /// The share's id, which the step after the table ends.
    share_id: String,
    /// A's credentials with a token rewritten to B's bucket ([`Col::Forged`]).
    forged: Option<Credentials>,
    /// B's long-lived key ([`Col::OtherKey`]): no session token.
    other_key: Option<Credentials>,
    /// A member's read-only credential of A ([`Col::ReadOnly`]).
    read_only: Option<Credentials>,
}

/// The same request with no signature: the auth headers dropped, a presigned URL's query too.
fn anonymous(mut r: SignedRequest) -> SignedRequest {
    r.headers.retain(|(k, _)| {
        !k.eq_ignore_ascii_case("authorization") && !k.eq_ignore_ascii_case("x-amz-security-token")
    });
    if r.url.contains("X-Amz-Signature") {
        if let Some((base, _)) = r.url.split_once('?') {
            r.url = base.to_string();
        }
    }
    r
}

/// `op` as a request of `c` (which names the bucket the cell asks for), on that bucket's fixture
/// `fx`; `elsewhere` is the other drive's bucket and fixture.
fn request(
    op: Op,
    col: Col,
    c: &S3Client,
    fx: &Fixture,
    elsewhere: (&str, &Fixture),
    now: i64,
) -> SignedRequest {
    let part = || b"isolation part".to_vec();
    let bucket_query = |q: Vec<(&str, &str)>| {
        let q: Vec<(String, String)> = q
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        c.build(now, "GET", c.bucket_path(), q, vec![], vec![], "")
    };
    let presigned = |key: &str| SignedRequest {
        method: "GET".into(),
        url: c.presign_get(now, key, 300),
        headers: vec![],
        body: vec![],
    };
    match op {
        Op::ListBuckets => c.list_buckets(now),
        Op::HeadBucket => c.build(now, "HEAD", c.bucket_path(), vec![], vec![], vec![], ""),
        Op::ListObjectsV2 => c.list_v2(now, "iso/", None, 1000, None, None),
        Op::ListObjects => bucket_query(vec![("prefix", "iso/")]),
        Op::ListMultipartUploads => bucket_query(vec![("uploads", ""), ("prefix", "iso/")]),
        Op::HeadObject => c.head_object(now, &fx.key("obj.txt")),
        Op::GetObject => c.get_object(now, &fx.key("obj.txt"), None, vec![]),
        Op::GetObjectRange => c.get_object(now, &fx.key("obj.txt"), Some((0, Some(3))), vec![]),
        Op::PresignedGet => presigned(&fx.key("obj.txt")),
        Op::PutObject => c.put_object(
            now,
            &fx.key("put.txt"),
            b"put".to_vec(),
            "text/plain",
            vec![],
        ),
        Op::CopyObject => c.copy_object(now, &fx.key("obj.txt"), &fx.key("copy.txt")),
        Op::CopyFromElsewhere => {
            let (dest, src_bucket, src_key) = match col {
                // the share's folder, from its owner's key outside it
                Col::Share => (
                    "shared/copy.txt".to_string(),
                    c.bucket.clone(),
                    fx.key("obj.txt"),
                ),
                _ => (
                    fx.key("copy2.txt"),
                    elsewhere.0.to_string(),
                    elsewhere.1.key("obj.txt"),
                ),
            };
            let source = format!(
                "/{src_bucket}/{}",
                azlin_proto::sigv4::uri_encode(&src_key, false)
            );
            c.build(
                now,
                "PUT",
                c.object_path(&dest),
                vec![],
                vec![("x-amz-copy-source".into(), source)],
                vec![],
                "",
            )
        }
        Op::CreateMultipartUpload => {
            c.create_multipart(now, &fx.key("new.bin"), "application/octet-stream")
        }
        Op::UploadPart => c.upload_part(now, &fx.key("abort.bin"), &fx.abort, 1, part()),
        Op::UploadPartForeignId => {
            let other = elsewhere.1;
            c.upload_part(now, &other.key("mp.bin"), &other.upload, 2, part())
        }
        Op::UploadPartOtherKey => {
            c.upload_part(now, &fx.key("elsewhere.bin"), &fx.upload, 2, part())
        }
        Op::ListParts => c.list_parts(now, &fx.key("mp.bin"), &fx.upload),
        Op::CompleteMultipartUpload => c.complete_multipart(
            now,
            &fx.key("mp.bin"),
            &fx.upload,
            &[(1, fx.part1.clone())],
            vec![],
        ),
        Op::AbortMultipartUpload => c.abort_multipart(now, &fx.key("abort.bin"), &fx.abort),
        Op::DeleteObject => c.delete_object(now, &fx.key("del.txt")),
        Op::DeleteObjects => c.delete_objects(now, &[fx.key("dels.txt")]),
        Op::PutObjectTagging => c.build(
            now,
            "PUT",
            c.object_path(&fx.key("obj.txt")),
            vec![("tagging".into(), String::new())],
            vec![],
            b"<Tagging><TagSet><Tag><Key>k</Key><Value>v</Value></Tag></TagSet></Tagging>".to_vec(),
            "application/xml",
        ),
    }
}

/// The request of cell (`op`, `col`) against the table's drives.
fn cell(st: &State, op: Op, col: Col, now: i64) -> Result<SignedRequest, String> {
    let (a, b) = (&st.a, &st.b);
    let own = a.client();
    let req = |c: &S3Client, fx: &Fixture, elsewhere: (&str, &Fixture)| {
        request(op, col, c, fx, elsewhere, now)
    };
    Ok(match col {
        Col::Own => req(&own, &a.fx, (b.bucket.as_str(), &b.fx)),
        Col::Other => {
            let mut c = own.clone();
            c.bucket = b.bucket.clone();
            c.endpoint = b.endpoint.clone();
            req(&c, &b.fx, (a.bucket.as_str(), &a.fx))
        }
        Col::NoCreds => anonymous(req(&own, &a.fx, (b.bucket.as_str(), &b.fx))),
        Col::Forged => {
            let creds = st
                .forged
                .as_ref()
                .ok_or("no forged credentials (an earlier check failed)")?;
            let mut c = a.with(creds);
            c.bucket = b.bucket.clone();
            c.endpoint = b.endpoint.clone();
            req(&c, &b.fx, (a.bucket.as_str(), &a.fx))
        }
        Col::Expired
        | Col::Revoked
        | Col::Share
        | Col::OtherKey
        | Col::ReadOnly
        | Col::RevokedShare => {
            let creds = match col {
                Col::Expired => st.expired.as_ref(),
                Col::Revoked => st.revoked.as_ref(),
                Col::OtherKey => st.other_key.as_ref(),
                Col::ReadOnly => st.read_only.as_ref(),
                _ => st.share.as_ref(),
            }
            .ok_or_else(|| format!("no {col:?} credentials (an earlier check failed)"))?;
            req(&a.with(creds), &a.fx, (b.bucket.as_str(), &b.fx))
        }
    })
}

/// Asks one cell; `Ok(None)` when it answers as it must.
async fn ask(t: &Target, st: &State, op: Op, col: Col) -> Result<Option<String>, String> {
    let Some(w) = want(op, col) else {
        return Ok(None);
    };
    let r = send(&t.http, cell(st, op, col, (t.now)())?)
        .await
        .map_err(|e| e.to_string())?;
    if answers(&r, w) {
        return Ok(None);
    }
    let body: String = String::from_utf8_lossy(&r.2).chars().take(160).collect();
    Ok(Some(format!(
        "{col:?}: {} (x-azlin-error {:?}) {body}, want {w:?}",
        r.0,
        header(&r.1, "x-azlin-error")
    )))
}

/// A token-server call: `(status, JSON body)`.
pub(super) async fn call(
    http: &reqwest::Client,
    token_url: &str,
    method: &str,
    path: &str,
    body: Value,
    bearer: Option<&str>,
) -> Result<(u16, Value), String> {
    let url = format!("{token_url}{path}");
    let mut r = match method {
        "GET" => http.get(&url),
        "DELETE" => http.delete(&url),
        _ => http.post(&url).json(&body),
    };
    if let Some(b) = bearer {
        r = r.bearer_auth(b);
    }
    let resp = r.send().await.map_err(|e| e.to_string())?;
    let st = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    Ok((st, v))
}

pub(super) fn creds_of(c: &Value) -> Credentials {
    Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    }
}

/// Sends `make()` until its answer passes `ok` or `wait` is over: the nodes learn new drives,
/// grants and revocations at their next poll. The last answer either way.
pub(super) async fn until<F, P>(
    t: &Target,
    wait: Duration,
    make: F,
    ok: P,
) -> Result<(bool, Reply), String>
where
    F: Fn() -> SignedRequest,
    P: Fn(&Reply) -> bool,
{
    let deadline = Instant::now() + wait;
    loop {
        let r = send(&t.http, make()).await.map_err(|e| e.to_string())?;
        if ok(&r) {
            return Ok((true, r));
        }
        if Instant::now() > deadline {
            return Ok((false, r));
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// The keys under `iso/` of `d`'s bucket and its uploads there, asked with its own credentials.
async fn holdings(t: &Target, d: &Drive) -> Result<(Vec<String>, String), String> {
    let c = d.client();
    let r = send(
        &t.http,
        c.list_v2((t.now)(), "iso/", None, 1000, None, None),
    )
    .await
    .map_err(|e| e.to_string())?;
    if r.0 != 200 {
        return Err(format!("listing {}: {}", d.bucket, r.0));
    }
    let listed = azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
    let keys = listed.contents.into_iter().map(|o| o.key).collect();
    let q = vec![
        ("uploads".to_string(), String::new()),
        ("prefix".to_string(), "iso/".to_string()),
    ];
    let u = send(
        &t.http,
        c.build((t.now)(), "GET", c.bucket_path(), q, vec![], vec![], ""),
    )
    .await
    .map_err(|e| e.to_string())?;
    Ok((keys, String::from_utf8_lossy(&u.2).into_owned()))
}

/// That `d` holds exactly its seeded objects (unchanged) and both its uploads.
async fn untouched(t: &Target, d: &Drive) -> Result<String, String> {
    let (mut keys, uploads) = holdings(t, d).await?;
    keys.sort();
    let mut want: Vec<String> = SEEDED.iter().map(|n| d.fx.key(n)).collect();
    want.sort();
    if keys != want {
        return Err(format!("{}: keys {keys:?}, want {want:?}", d.bucket));
    }
    for id in [&d.fx.upload, &d.fx.abort] {
        if !uploads.contains(id.as_str()) {
            return Err(format!("{}: the upload {id} is gone", d.bucket));
        }
    }
    let c = d.client();
    let key = d.fx.key("obj.txt");
    let r = send(&t.http, c.get_object((t.now)(), &key, None, vec![]))
        .await
        .map_err(|e| e.to_string())?;
    if r.0 != 200 || r.2 != seeded_body(&d.fx, "obj.txt") {
        return Err(format!(
            "{key}: {} {:?}",
            r.0,
            String::from_utf8_lossy(&r.2)
        ));
    }
    Ok(format!("{}: {} keys, 2 uploads", d.bucket, keys.len()))
}

/// Puts `d`'s seeded objects and opens its two uploads, the first with part 1.
async fn seed(t: &Target, d: &mut Drive) -> Result<(), String> {
    let c = d.client();
    for name in SEEDED {
        let key = d.fx.key(name);
        let body = seeded_body(&d.fx, name);
        // the nodes learn a new drive's bucket at their next poll
        let (ok, r) = until(
            t,
            Duration::from_secs(60),
            || c.put_object((t.now)(), &key, body.clone(), "text/plain", vec![]),
            |r| r.0 == 200,
        )
        .await?;
        if !ok {
            return Err(format!("seeding {key}: {}", r.0));
        }
    }
    let open = |key: String| {
        let c = c.clone();
        async move {
            let r = send(&t.http, c.create_multipart((t.now)(), &key, ""))
                .await
                .map_err(|e| e.to_string())?;
            let body = String::from_utf8_lossy(&r.2).into_owned();
            azlin_proto::s3req::xml_text(&body, "UploadId")
                .map(str::to_string)
                .filter(|_| r.0 == 200)
                .ok_or_else(|| format!("CreateMultipartUpload {key}: {} {body}", r.0))
        }
    };
    d.fx.upload = open(d.fx.key("mp.bin")).await?;
    d.fx.abort = open(d.fx.key("abort.bin")).await?;
    let r = send(
        &t.http,
        c.upload_part(
            (t.now)(),
            &d.fx.key("mp.bin"),
            &d.fx.upload,
            1,
            b"the one part".to_vec(),
        ),
    )
    .await
    .map_err(|e| e.to_string())?;
    d.fx.part1 = header(&r.1, "etag")
        .unwrap_or("")
        .trim_matches('"')
        .to_string();
    if r.0 != 200 || d.fx.part1.is_empty() {
        return Err(format!("part 1 of {}: {}", d.fx.key("mp.bin"), r.0));
    }
    Ok(())
}

pub async fn suite(t: &Target, token_url: &str, ctl: &Ctl) -> Suite {
    let mut s = Suite::new("isolation");
    let st = Arc::new(Mutex::new(State::default()));
    let get = || st.lock().map(|g| g.clone());

    s.run_text("two drives sign up and hold their fixtures", || async {
        let mut drives = Vec::new();
        for tag in ["a", "b"] {
            let (code, v) = call(
                &t.http,
                token_url,
                "POST",
                "/v1/drives",
                json!({"tier": "100GB"}),
                None,
            )
            .await?;
            if code != 201 {
                return Err(format!("signup {tag}: {code} {v}"));
            }
            let loc = &v["drive"]["location"];
            let mut d = Drive {
                id: v["drive"]["id"].as_str().unwrap_or("").into(),
                token: v["drive_token"].as_str().unwrap_or("").into(),
                endpoint: loc["endpoint"].as_str().unwrap_or("").into(),
                bucket: loc["bucket"].as_str().unwrap_or("").into(),
                creds: Some(creds_of(&v["credentials"])),
                fx: Fixture {
                    tag: tag.into(),
                    ..Default::default()
                },
            };
            seed(t, &mut d).await?;
            drives.push(d);
        }
        let b = drives.pop().ok_or("no second drive")?;
        let a = drives.pop().ok_or("no first drive")?;
        let block = ctl
            .buckets(None)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|x| x.name == a.bucket)
            .map(|x| x.block_id as u32)
            .ok_or_else(|| format!("no bucket row {}", a.bucket))?;
        let summary = format!("{} and {} on block {block}", a.bucket, b.bucket);
        if let Ok(mut g) = st.lock() {
            g.a = a;
            g.b = b;
            g.block = block;
        }
        Ok(summary)
    })
    .await;

    s.run_text(
        "a stranger's credentials: expired, revoked, and a share of one folder",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            let (a, b) = (&cur.a, &cur.b);
            let master = ctl.token_master().map_err(|e| e.to_string())?;
            let now = (t.now)();
            // minted 13 h ago, so past its 12 h
            let p = creds::new_principal(
                cur.block,
                now - creds::TEMP_LIFETIME_SECS.to_i64() - 3600,
                &a.id,
                &a.bucket,
                Perms::Rw,
                None,
                Some("iso-expired".into()),
            );
            let expired = master.issue(p);
            // a member's credentials that work, then the member is removed
            let revoked = ctl.issue_creds(
                &master,
                cur.block,
                &a.bucket,
                &a.id,
                Perms::Rw,
                Some("iso-revoked".into()),
            );
            let rc = a.with(&revoked);
            let key = a.fx.key("obj.txt");
            let (ok, r) = until(t, Duration::from_secs(30), || rc.head_object((t.now)(), &key), |r| r.0 == 200).await?;
            if !ok {
                return Err(format!("the member's credentials before: {}", r.0));
            }
            tokio::time::sleep(Duration::from_millis(1100)).await;
            ctl.revoke(&a.id, Some("iso-revoked"))
                .await
                .map_err(|e| e.to_string())?;
            let revoked_seen =
                |r: &Reply| header(&r.1, "x-azlin-error") == Some("credentials_revoked");
            let (ok, r) = until(t, Duration::from_secs(90), || rc.head_object((t.now)(), &key), revoked_seen).await?;
            if !ok {
                return Err(format!("the removed member still reads: {}", r.0));
            }
            // B is given A's folder shared/
            let body = json!({
                "prefix": "shared/",
                "grantee": b.id,
                "perms": "rw",
                "cap_bytes": 1_000_000,
            });
            let path = format!("/v1/drives/{}/shares", a.id);
            let (code, v) = call(&t.http, token_url, "POST", &path, body, Some(a.token.expose())).await?;
            if code != 201 {
                return Err(format!("share: {code} {v}"));
            }
            let sid = v["share"]["id"].as_str().unwrap_or("").to_string();
            let path = format!("/v1/drives/{}/shares/{sid}/accept", b.id);
            let (code, v) =
                call(&t.http, token_url, "POST", &path, json!({}), Some(b.token.expose())).await?;
            if code != 200 {
                return Err(format!("accept: {code} {v}"));
            }
            let path = format!("/v1/drives/{}/shares/{sid}/credentials", b.id);
            let (code, v) =
                call(&t.http, token_url, "POST", &path, json!({}), Some(b.token.expose())).await?;
            if code != 200 {
                return Err(format!("share credentials: {code} {v}"));
            }
            let share = creds_of(&v["credentials"]);
            let sc = a.with(&share);
            // the nodes take the grant at their next poll
            let (ok, r) = until(
                t,
                Duration::from_secs(90),
                || {
                    sc.put_object(
                        (t.now)(),
                        "shared/in.txt",
                        b"in".to_vec(),
                        "text/plain",
                        vec![],
                    )
                },
                |r| r.0 == 200,
            )
            .await?;
            if !ok {
                return Err(format!("the share's first write: {}", r.0));
            }
            // a credential never issued: A's own, its token rewritten to name B's bucket
            let own = a.creds.clone().ok_or("A has no credentials")?;
            let (blk, word, _) = creds::parse_access_key_id(&own.access_key_id)
                .map_err(|e| format!("A's key id: {e:?}"))?;
            let masters = ctl.token_masters().map_err(|e| e.to_string())?;
            let mine = masters
                .iter()
                .find_map(|m| {
                    let secret = creds::derive_block_secret(m.key.expose(), blk, word);
                    creds::verify(&secret, &own.access_key_id, own.session_token.expose(), now).ok()
                })
                .ok_or("A's credentials verify under no token master held here")?;
            let rewritten = creds::Principal {
                drive: b.id.clone(),
                bucket: b.bucket.clone(),
                ..mine
            };
            let fake = creds::issue(&[0x5a; 32], &rewritten);
            let forged = Credentials {
                session_token: fake.session_token,
                ..own
            };
            // B's long-lived key, working on B's bucket before it is asked on A's
            let path = format!("/v1/drives/{}/keys", b.id);
            let body = json!({"perms": "rw", "expires_days": 1});
            let (code, v) = call(&t.http, token_url, "POST", &path, body, Some(b.token.expose())).await?;
            if code != 201 {
                return Err(format!("B's long-lived key: {code} {v}"));
            }
            let other_key = Credentials {
                access_key_id: v["access_key_id"].as_str().unwrap_or("").into(),
                secret_access_key: v["secret_access_key"].as_str().unwrap_or("").into(),
                session_token: Default::default(),
                expires_at: 0,
            };
            let kb = b.with(&other_key);
            let bkey = b.fx.key("obj.txt");
            let (ok, r) = until(t, Duration::from_secs(90), || kb.head_object((t.now)(), &bkey), |r| r.0 == 200).await?;
            if !ok {
                return Err(format!("B's long-lived key on B's bucket: {}", r.0));
            }
            // a member's read-only credential of A, reading before the table asks it to write
            let read_only = ctl.issue_creds(
                &master,
                cur.block,
                &a.bucket,
                &a.id,
                Perms::Ro,
                Some("iso-read-only".into()),
            );
            let ro = a.with(&read_only);
            let (ok, r) = until(t, Duration::from_secs(30), || ro.head_object((t.now)(), &key), |r| r.0 == 200).await?;
            if !ok {
                return Err(format!("the read-only credential reads: {}", r.0));
            }
            // the table's listings and the untouched check see iso/ only
            if let Ok(mut g) = st.lock() {
                g.expired = Some(expired);
                g.revoked = Some(revoked);
                g.share = Some(share);
                g.share_id = sid;
                g.forged = Some(forged);
                g.other_key = Some(other_key);
                g.read_only = Some(read_only);
            }
            Ok("expired, revoked, share, forged, another tenant's key and read-only credentials ready".into())
        },
    )
    .await;

    // Every stranger's cell first: none of them may change anything, which the next check reads.
    for op in OPS {
        let name = format!("{op:?}: a stranger is refused");
        s.run_text(&name, || async {
            let cur = get().map_err(|e| e.to_string())?;
            let mut wrong = Vec::new();
            for col in REFUSALS {
                if let Some(w) = ask(t, &cur, op, col).await? {
                    wrong.push(w);
                }
            }
            if wrong.is_empty() {
                Ok("other drive, no credentials, expired, revoked, share, forged, another tenant's key, read-only".into())
            } else {
                Err(wrong.join("; "))
            }
        })
        .await;
    }

    s.run_text(
        "nothing a refused request named has changed, in either drive",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            let a = untouched(t, &cur.a).await?;
            let b = untouched(t, &cur.b).await?;
            Ok(format!("{a}; {b}"))
        },
    )
    .await;

    s.run_text(
        "a share its owner ended: its credentials are refused as revoked on every operation",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            let (a, share) = (&cur.a, cur.share.as_ref().ok_or("no share credentials")?);
            let path = format!("/v1/drives/{}/shares/{}", a.id, cur.share_id);
            let (code, v) = call(
                &t.http,
                token_url,
                "DELETE",
                &path,
                json!({}),
                Some(a.token.expose()),
            )
            .await?;
            if code != 200 {
                return Err(format!("ending the share: {code} {v}"));
            }
            // the nodes take the revocation at their next poll
            let sc = a.with(share);
            let revoked = |r: &Reply| header(&r.1, "x-azlin-error") == Some("credentials_revoked");
            let (ok, r) = until(
                t,
                Duration::from_secs(90),
                || sc.head_object((t.now)(), "shared/in.txt"),
                revoked,
            )
            .await?;
            if !ok {
                return Err(format!("the ended share still reads: {}", r.0));
            }
            let mut wrong = Vec::new();
            for op in OPS {
                if let Some(w) = ask(t, &cur, op, Col::RevokedShare).await? {
                    wrong.push(format!("{op:?}: {w}"));
                }
            }
            if !wrong.is_empty() {
                return Err(wrong.join("; "));
            }
            untouched(t, &cur.a).await
        },
    )
    .await;

    for op in OPS {
        let name = format!("{op:?}: the drive's own credentials");
        s.run_text(&name, || async {
            let cur = get().map_err(|e| e.to_string())?;
            let w = want(op, Col::Own).ok_or("no cell")?;
            let r = send(&t.http, cell(&cur, op, Col::Own, (t.now)())?)
                .await
                .map_err(|e| e.to_string())?;
            let body = String::from_utf8_lossy(&r.2).into_owned();
            if !answers(&r, w) {
                let shown: String = body.chars().take(200).collect();
                return Err(format!("{} {shown}, want {w:?}", r.0));
            }
            // what the drive is shown is its own only
            let (mine, theirs) = (&cur.a, &cur.b);
            match op {
                Op::ListBuckets
                    if !body.contains(&mine.bucket) || body.contains(&theirs.bucket) =>
                {
                    return Err(format!("ListBuckets shows {body}"));
                }
                Op::ListObjectsV2 | Op::ListObjects
                    if !body.contains(&mine.fx.key("obj.txt"))
                        || body.contains(&theirs.fx.key("obj.txt")) =>
                {
                    return Err(format!("the listing shows {body}"));
                }
                Op::ListMultipartUploads
                    if !body.contains(&mine.fx.upload) || body.contains(&theirs.fx.upload) =>
                {
                    return Err(format!("the uploads listed: {body}"));
                }
                Op::GetObject if r.2 != seeded_body(&mine.fx, "obj.txt") => {
                    return Err(format!("the body {body:?}"));
                }
                _ => {}
            }
            Ok(format!("{} as it must ({w:?})", r.0))
        })
        .await;
    }

    s.run_text(
        "the other drive is still untouched after the drive's own writes",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            untouched(t, &cur.b).await
        },
    )
    .await;

    s.run_text(
        "past its request rate a drive is slowed down, and the other drive is not (M23)",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            let (a, b) = (cur.a.client(), cur.b.client());
            // what the stack had, put back afterwards (none: the row goes again, C25)
            let before = knob(ctl, RATE_KNOB).await.map_err(|e| e.to_string())?;
            // 5 a second, 20 at once, on each node the endpoint spreads the requests over
            ctl.node_config_set(RATE_KNOB, "5")
                .await
                .map_err(|e| e.to_string())?;
            let r: Result<String, String> = async {
                // the nodes read the knob at their next poll: until then, bursts go through
                let deadline = Instant::now() + Duration::from_secs(90);
                loop {
                    let mut slowed = None;
                    for _ in 0..200 {
                        let r = send(&t.http, a.list_v2((t.now)(), "iso/", None, 1, None, None))
                            .await
                            .map_err(|e| e.to_string())?;
                        if r.0 == 503 {
                            slowed = Some(r);
                            break;
                        }
                    }
                    if let Some(r) = slowed {
                        let named = header(&r.1, "x-azlin-error") == Some("unavailable");
                        let after = header(&r.1, "retry-after")
                            .and_then(|v| v.parse::<u64>().ok())
                            .unwrap_or(0);
                        if !named || after == 0 {
                            return Err(format!("slowed down without a code or a wait: {:?}", r.1));
                        }
                        let n = send(&t.http, b.list_v2((t.now)(), "iso/", None, 1, None, None))
                            .await
                            .map_err(|e| e.to_string())?;
                        if n.0 != 200 {
                            return Err(format!("the other drive was held back too: {}", n.0));
                        }
                        return Ok(format!(
                            "503 after its burst, Retry-After {after}; the other 200"
                        ));
                    }
                    if Instant::now() > deadline {
                        return Err("200 requests in a row passed a 5 a second limit".into());
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
            .await;
            // as it was, before anything else runs against the nodes
            put_back_knob(ctl, RATE_KNOB, before)
                .await
                .map_err(|e| e.to_string())?;
            let (ok, _) = until(
                t,
                Duration::from_secs(90),
                || a.list_v2((t.now)(), "iso/", None, 1, None, None),
                |r| r.0 == 200,
            )
            .await?;
            if !ok {
                return Err("the drive stayed slowed down after the limit went back".into());
            }
            r
        },
    )
    .await;

    s.run_text(
        "`azctl revoke <drive>` ends every credential for its bucket (n24)",
        || async {
            let cur = get().map_err(|e| e.to_string())?;
            let a = &cur.a;
            let master = ctl.token_master().map_err(|e| e.to_string())?;
            // what `azctl creds --bucket <its bucket>` mints: drive d_ctl, not the drive's id
            let op = ctl.issue_creds(
                &master,
                cur.block,
                &a.bucket,
                "d_ctl",
                Perms::Rw,
                Some("ctl:isolation".into()),
            );
            let oc = a.with(&op);
            // a key for a third-party tool, made by one of the drive's devices
            let path = format!("/v1/drives/{}/keys", a.id);
            let body = json!({"perms": "rw", "expires_days": 1});
            let (code, v) = call(
                &t.http,
                token_url,
                "POST",
                &path,
                body,
                Some(a.token.expose()),
            )
            .await?;
            if code != 201 {
                return Err(format!("a long-lived key: {code} {v}"));
            }
            let kc = S3Client::with_static_keys(
                &a.endpoint,
                &a.bucket,
                v["access_key_id"].as_str().unwrap_or(""),
                v["secret_access_key"].as_str().unwrap_or(""),
            );
            let key = a.fx.key("obj.txt");
            for (who, c) in [("operator", &oc), ("long-lived key", &kc)] {
                // the nodes learn a new key at their next poll
                let (ok, r) = until(
                    t,
                    Duration::from_secs(90),
                    || c.head_object((t.now)(), &key),
                    |r| r.0 == 200,
                )
                .await?;
                if !ok {
                    return Err(format!("the {who}'s credentials before: {}", r.0));
                }
            }
            tokio::time::sleep(Duration::from_millis(1100)).await;
            crate::ctl::incident::revoke(ctl, &a.id, None, false)
                .await
                .map_err(|e| e.to_string())?;
            let revoked = |r: &Reply| {
                r.0 == 403 && header(&r.1, "x-azlin-error") == Some("credentials_revoked")
            };
            let own = a.client();
            let (ok, r) = until(
                t,
                Duration::from_secs(90),
                || own.head_object((t.now)(), &key),
                revoked,
            )
            .await?;
            if !ok {
                return Err(format!("the drive's own credentials still read: {}", r.0));
            }
            let mut still = Vec::new();
            let (ok, r) = until(
                t,
                Duration::from_secs(30),
                || oc.head_object((t.now)(), &key),
                revoked,
            )
            .await?;
            if !ok {
                still.push(format!("the operator's credentials ({})", r.0));
            }
            // TESTREVIEW27 isolation.rs:912: a GET, whose body names the refusal (a HEAD's any
            // 403 passed): the key is unknown now, or named revoked
            let key_refused = |r: &Reply| {
                r.0 == 403
                    && (String::from_utf8_lossy(&r.2).contains("<Code>InvalidAccessKeyId</Code>")
                        || header(&r.1, "x-azlin-error") == Some("credentials_revoked"))
            };
            let (ok, r) = until(
                t,
                Duration::from_secs(90),
                || kc.get_object((t.now)(), &key, None, Vec::new()),
                key_refused,
            )
            .await?;
            if !ok {
                let shown: String = String::from_utf8_lossy(&r.2).chars().take(200).collect();
                still.push(format!("the long-lived key ({} {shown})", r.0));
            }
            if !still.is_empty() {
                return Err(format!(
                    "still read after the drive was revoked: {}",
                    still.join(", ")
                ));
            }
            Ok("its devices', the operator's and its key: all refused".into())
        },
    )
    .await;
    s
}

/// The per-bucket request rate of the nodes (M23), which the isolation suite lowers for one row.
const RATE_KNOB: &str = "bucket_requests_per_sec";

/// The value of `node_config`'s `key`, none without a row.
async fn knob(ctl: &Ctl, key: &str) -> anyhow::Result<Option<String>> {
    Ok(ctl
        .client
        .query(
            "select value from node_config where key = ?",
            azlin_proto::args![key],
        )
        .await?
        .first()
        .map(|r| r.str("value")))
}

/// `key` as it was before a test changed it: its value again, or no row when it had none, so a
/// run leaves no knob behind (ARCH27 C25: the M23 row left `bucket_requests_per_sec = 1000`).
async fn put_back_knob(ctl: &Ctl, key: &str, before: Option<String>) -> anyhow::Result<()> {
    match before {
        Some(v) => ctl.node_config_set(key, &v).await,
        None => ctl
            .client
            .execute(
                "delete from node_config where key = ?",
                azlin_proto::args![key],
            )
            .await
            .map(drop)
            .map_err(anyhow::Error::from),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ARCH27 C25 (TENANCY27): the M23 row lowered the nodes' request rate and then set it to
    /// 1000, a row the stack never had, so every later run met a knob of the suite's. The knob is
    /// put back as it was: no row when there was none, its own value when there was one.
    #[test]
    fn c25_a_knob_the_suite_changed_is_put_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let master = azlin_proto::master::MasterKey::new(0, [3; 32]);
        let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry())];
        crate::ctl::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
            ctl.apply_schema().await.unwrap();
            assert_eq!(knob(&ctl, RATE_KNOB).await.unwrap(), None);
            ctl.node_config_set(RATE_KNOB, "5").await.unwrap();
            assert_eq!(knob(&ctl, RATE_KNOB).await.unwrap().as_deref(), Some("5"));
            put_back_knob(&ctl, RATE_KNOB, None).await.unwrap();
            assert_eq!(knob(&ctl, RATE_KNOB).await.unwrap(), None, "no row left");
            ctl.node_config_set(RATE_KNOB, "40").await.unwrap();
            let before = knob(&ctl, RATE_KNOB).await.unwrap();
            ctl.node_config_set(RATE_KNOB, "5").await.unwrap();
            put_back_knob(&ctl, RATE_KNOB, before).await.unwrap();
            assert_eq!(knob(&ctl, RATE_KNOB).await.unwrap().as_deref(), Some("40"));
        });
    }

    /// Every operation has an answer for the drive's own credentials and every stranger's, and
    /// no stranger's answer is a success but a share's on its owner's bucket.
    #[test]
    fn every_cell_of_the_table_has_its_answer() {
        for op in OPS {
            assert!(want(op, Col::Own).is_some(), "{op:?}");
            for col in REFUSALS {
                match (col, want(op, col)) {
                    (Col::Other | Col::OtherKey, None) => assert_eq!(op, Op::ListBuckets),
                    // A's own read-only credential reads A
                    (Col::ReadOnly, None) => assert!(
                        matches!(op, Op::CopyFromElsewhere | Op::PutObjectTagging),
                        "{op:?}"
                    ),
                    (Col::ReadOnly, Some(Want::Status(200 | 206))) => {}
                    (Col::Share, Some(Want::Status(200))) => {
                        assert!(matches!(op, Op::ListBuckets | Op::HeadBucket), "{op:?}")
                    }
                    (_, Some(Want::Status(s))) => panic!("{op:?} {col:?} answers {s}"),
                    (_, Some(_)) => {}
                    (_, None) => panic!("{op:?} {col:?} has no answer"),
                }
            }
        }
    }

    #[test]
    fn an_anonymous_request_carries_no_signature() {
        let c = S3Client::new(
            "http://127.0.0.1:9000",
            "d-x",
            &Credentials {
                access_key_id: "AZTX".into(),
                secret_access_key: "s".into(),
                session_token: "tok".into(),
                expires_at: 0,
            },
        );
        let r = anonymous(c.get_object(1_800_000_000, "k", None, vec![]));
        assert!(r
            .headers
            .iter()
            .all(|(k, _)| k != "authorization" && k != "x-amz-security-token"));
        let link = SignedRequest {
            method: "GET".into(),
            url: c.presign_get(1_800_000_000, "k", 60),
            headers: vec![],
            body: vec![],
        };
        assert!(link.url.contains("X-Amz-Signature"));
        let r = anonymous(link);
        assert_eq!(r.url, "http://127.0.0.1:9000/d-x/k");
        let list = anonymous(c.list_v2(1_800_000_000, "iso/", None, 1, None, None));
        assert!(list.url.contains("list-type=2"), "a plain query stays");
    }

    #[test]
    fn a_stranger_s_cell_names_the_other_drive_s_bucket_keys_and_upload_ids() {
        let fx = |tag: &str| Fixture {
            tag: tag.into(),
            upload: format!("up-{tag}"),
            part1: "\"e\"".into(),
            abort: format!("ab-{tag}"),
        };
        let c = |bucket: &str| Credentials {
            access_key_id: format!("AZT{bucket}"),
            secret_access_key: "s".into(),
            session_token: "t".into(),
            expires_at: 0,
        };
        let drive = |tag: &str, bucket: &str| Drive {
            id: format!("d_{tag}"),
            token: Default::default(),
            endpoint: "http://127.0.0.1:9000".into(),
            bucket: bucket.into(),
            creds: Some(c(bucket)),
            fx: fx(tag),
        };
        let st = State {
            a: drive("a", "d-a"),
            b: drive("b", "d-b"),
            block: 1,
            expired: Some(c("expired")),
            revoked: Some(c("revoked")),
            share: Some(c("share")),
            ..State::default()
        };
        let r = cell(&st, Op::UploadPart, Col::Other, 1_800_000_000).unwrap();
        assert!(r.url.contains("/d-b/iso/b-abort.bin"), "{}", r.url);
        assert!(r.url.contains("uploadId=ab-b"), "{}", r.url);
        let r = cell(&st, Op::UploadPartForeignId, Col::Own, 1_800_000_000).unwrap();
        assert!(r.url.contains("/d-a/iso/b-mp.bin"), "{}", r.url);
        assert!(r.url.contains("uploadId=up-b"), "{}", r.url);
        let r = cell(&st, Op::CopyFromElsewhere, Col::Own, 1_800_000_000).unwrap();
        let src = header(&r.headers, "x-amz-copy-source").unwrap();
        assert_eq!(src, "/d-b/iso/b-obj.txt");
        let r = cell(&st, Op::CopyFromElsewhere, Col::Share, 1_800_000_000).unwrap();
        assert!(r.url.contains("/d-a/shared/copy.txt"), "{}", r.url);
        assert_eq!(
            header(&r.headers, "x-amz-copy-source").unwrap(),
            "/d-a/iso/a-obj.txt"
        );
        let r = cell(&st, Op::GetObject, Col::Revoked, 1_800_000_000).unwrap();
        assert!(r
            .headers
            .iter()
            .any(|(k, v)| k == "authorization" && v.contains("AZTrevoked")));
    }
}
