//! The S3 front as the listeners run it: s3s with [`super::s3_config`] in front of a stub store and one
//! stub key (AWS's documentation example), so the router, the signature checks, s3s's limits and our
//! query rules are tested without a node. Requests are signed by azlin-proto's signer, which AWS's
//! published vectors pin (`azlin_proto::sigv4` tests).

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures::StreamExt;
use http_body_util::BodyExt;
use s3s::access::{S3Access, S3AccessContext};
use s3s::auth::{S3Auth, SecretKey};
use s3s::dto::*;
use s3s::{S3Error, S3ErrorCode, S3Request, S3Response, S3Result, S3};

pub(super) const AK: &str = "AKIDEXAMPLE";
pub(super) const SK: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
pub(super) const HOST: &str = "node.test";
pub(super) const REGION: &str = "us-east-1";
pub(super) const BUCKET: &str = "drive-a";

/// What reached the access hook and the store, in order.
#[derive(Clone, Default)]
pub(super) struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    fn push(&self, s: String) {
        if let Ok(mut v) = self.0.lock() {
            v.push(s);
        }
    }

    pub(super) fn all(&self) -> Vec<String> {
        self.0.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// Whether anything reached the store.
    pub(super) fn stored(&self) -> bool {
        self.all().iter().any(|s| s.starts_with("store "))
    }
}

struct StubStore {
    seen: Seen,
}

#[async_trait::async_trait]
impl S3 for StubStore {
    async fn put_object(
        &self,
        req: S3Request<PutObjectInput>,
    ) -> S3Result<S3Response<PutObjectOutput>> {
        let mut n = 0usize;
        if let Some(body) = req.input.body {
            let mut body = body.boxed();
            while let Some(chunk) = body.next().await {
                match chunk {
                    Ok(b) => n += b.len(),
                    Err(e) => {
                        return Err(S3Error::with_message(
                            S3ErrorCode::IncompleteBody,
                            e.to_string(),
                        ))
                    }
                }
            }
        }
        self.seen.push(format!(
            "store PutObject {}/{} {n}",
            req.input.bucket, req.input.key
        ));
        Ok(S3Response::new(PutObjectOutput::default()))
    }

    async fn get_object(
        &self,
        req: S3Request<GetObjectInput>,
    ) -> S3Result<S3Response<GetObjectOutput>> {
        self.seen.push(format!(
            "store GetObject {}/{}",
            req.input.bucket, req.input.key
        ));
        Ok(S3Response::new(GetObjectOutput {
            body: Some(StreamingBlob::from_bytes(Bytes::from_static(b"hello"))),
            content_length: Some(5),
            ..Default::default()
        }))
    }

    async fn list_objects_v2(
        &self,
        req: S3Request<ListObjectsV2Input>,
    ) -> S3Result<S3Response<ListObjectsV2Output>> {
        self.seen.push(format!(
            "store ListObjectsV2 {} prefix={:?}",
            req.input.bucket,
            req.input.prefix.as_deref().unwrap_or("")
        ));
        Ok(S3Response::new(ListObjectsV2Output {
            name: Some(req.input.bucket),
            ..Default::default()
        }))
    }

    async fn delete_objects(
        &self,
        req: S3Request<DeleteObjectsInput>,
    ) -> S3Result<S3Response<DeleteObjectsOutput>> {
        self.seen.push(format!(
            "store DeleteObjects {} {}",
            req.input.bucket,
            req.input.delete.objects.len()
        ));
        Ok(S3Response::new(DeleteObjectsOutput::default()))
    }
}

struct StubAuth;

#[async_trait::async_trait]
impl S3Auth for StubAuth {
    async fn get_secret_key(&self, access_key: &str) -> S3Result<SecretKey> {
        if access_key == AK {
            Ok(SecretKey::from(SK))
        } else {
            Err(S3Error::new(S3ErrorCode::InvalidAccessKeyId))
        }
    }
}

/// Records the operation and whether our ban rule sees a presigned request, then lets every
/// authenticated request through (the real hook is `auth::Auth`, which needs a node).
struct StubAccess {
    seen: Seen,
}

#[async_trait::async_trait]
impl S3Access for StubAccess {
    async fn check(&self, cx: &mut S3AccessContext<'_>) -> S3Result<()> {
        let presigned = super::auth::is_presigned(cx.uri().query());
        self.seen.push(format!(
            "access {} presigned={presigned}",
            cx.s3_op().name()
        ));
        if cx.credentials().is_none() {
            return Err(S3Error::new(S3ErrorCode::AccessDenied));
        }
        Ok(())
    }
}

/// An S3 front with `config` before the stubs.
pub(super) fn front(config: s3s::config::S3Config) -> (s3s::service::S3Service, Seen) {
    let seen = Seen::default();
    let mut b = s3s::service::S3ServiceBuilder::new(StubStore { seen: seen.clone() });
    let provider = s3s::config::StaticConfigProvider::new(Arc::new(config));
    b.set_config(Arc::new(provider));
    b.set_auth(StubAuth);
    b.set_access(StubAccess { seen: seen.clone() });
    (b.build(), seen)
}

/// A response as a client reads it.
#[derive(Debug)]
pub(super) struct Answer {
    pub status: u16,
    /// The XML error `<Code>`, empty on success.
    pub code: String,
    pub body: String,
}

pub(super) async fn send(svc: &s3s::service::S3Service, req: http::Request<s3s::Body>) -> Answer {
    match svc.call(req).await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let bytes = match resp.into_body().collect().await {
                Ok(c) => c.to_bytes(),
                Err(_) => Bytes::new(),
            };
            let body = String::from_utf8_lossy(&bytes).to_string();
            let code = azlin_proto::s3req::xml_text(&body, "Code")
                .unwrap_or_default()
                .to_string();
            Answer { status, code, body }
        }
        Err(e) => Answer {
            status: 0,
            code: "HttpError".into(),
            body: format!("{e:?}"),
        },
    }
}

/// `x-amz-date` for now.
pub(super) fn now_amz() -> String {
    azlin_proto::time::amz_date(crate::util::now())
}

fn params(amz_date: &str) -> azlin_proto::sigv4::SigningParams<'_> {
    azlin_proto::sigv4::SigningParams {
        access_key_id: AK,
        secret_access_key: SK,
        region: REGION,
        service: "s3",
        amz_date,
    }
}

/// A header-signed request: `path` is the path as sent, `query` the raw pairs, `headers` signed
/// besides `host`, `x-amz-date` and `x-amz-content-sha256`. The canonical URI is what an AWS SDK
/// signs: the decoded path, encoded once (so a path sent as `%2e%2e` is signed as `..`).
pub(super) fn signed(
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
    amz_date: &str,
) -> http::Request<s3s::Body> {
    let payload = azlin_proto::sigv4::sha256_hex(body);
    let mut all: Vec<(String, String)> = vec![
        ("host".into(), HOST.into()),
        ("x-amz-content-sha256".into(), payload.clone()),
        ("x-amz-date".into(), amz_date.into()),
    ];
    all.extend(headers.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let query: Vec<(String, String)> = query
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let canonical = azlin_proto::sigv4::uri_decode(path)
        .map(|d| azlin_proto::sigv4::uri_encode(&d, false))
        .unwrap_or_else(|| path.to_string());
    let s = azlin_proto::sigv4::sign(
        &params(amz_date),
        method,
        &canonical,
        &query,
        &all,
        &payload,
    );
    let qs = azlin_proto::sigv4::canonical_query(&query);
    let uri = if qs.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{qs}")
    };
    let mut b = http::Request::builder().method(method).uri(uri);
    for (k, v) in &all {
        b = b.header(k.as_str(), v.as_str());
    }
    b = b.header("authorization", s.authorization.as_str());
    b = b.header("content-length", body.len().to_string());
    b.body(s3s::Body::from(body.to_vec()))
        .expect("a test request")
}

/// A presigned GET of `path` (query auth), as `path?query`.
pub(super) fn presigned_get(path: &str, amz_date: &str) -> String {
    let url = azlin_proto::sigv4::presign(
        &params(amz_date),
        "GET",
        &format!("http://{HOST}"),
        path,
        Vec::new(),
        600,
        None,
    );
    url.strip_prefix(&format!("http://{HOST}"))
        .unwrap_or(&url)
        .to_string()
}

pub(super) fn plain(method: &str, path_and_query: &str) -> http::Request<s3s::Body> {
    http::Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", HOST)
        .body(s3s::Body::empty())
        .expect("a test request")
}

/// A browser form upload of `key` (`POST /bucket`, multipart form with a SigV4 POST policy), valid
/// for the stub key.
pub(super) fn post_form(amz_date: &str, key: &str) -> http::Request<s3s::Body> {
    let day = amz_date.get(..8).unwrap_or(amz_date);
    let credential = format!("{AK}/{day}/{REGION}/s3/aws4_request");
    let policy = format!(
        r#"{{"expiration":"2099-01-01T00:00:00.000Z","conditions":[["starts-with","$key",""],{{"x-amz-algorithm":"AWS4-HMAC-SHA256"}},{{"x-amz-credential":"{credential}"}},{{"x-amz-date":"{amz_date}"}}]}}"#
    );
    let policy = azlin_proto::b64(policy.as_bytes());
    let signing_key = azlin_proto::sigv4::signing_key(SK, day, REGION, "s3");
    let signature = azlin_proto::hex(&azlin_proto::hmac_sha256(&signing_key, policy.as_bytes()));
    let boundary = "azlinform";
    let mut body = String::new();
    for (name, value) in [
        ("key", key),
        ("x-amz-algorithm", "AWS4-HMAC-SHA256"),
        ("x-amz-credential", credential.as_str()),
        ("x-amz-date", amz_date),
        ("policy", policy.as_str()),
        ("x-amz-signature", signature.as_str()),
    ] {
        body.push_str(&format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        ));
    }
    body.push_str(&format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"x.txt\"\r\nContent-Type: text/plain\r\n\r\nhello\r\n--{boundary}--\r\n"
    ));
    http::Request::builder()
        .method("POST")
        .uri(format!("/{BUCKET}"))
        .header("host", HOST)
        .header(
            "content-type",
            format!("multipart/form-data; boundary={boundary}"),
        )
        .header("content-length", body.len().to_string())
        .body(s3s::Body::from(body))
        .expect("a test request")
}

#[tokio::test]
async fn a_signed_browser_form_upload_never_reaches_put_object() {
    let date = now_amz();
    // the fixture is a form s3s takes: with s3s's own defaults it is stored
    let (open, seen) = front(s3s::config::S3Config::default());
    let a = send(&open, post_form(&date, "outside/x.txt")).await;
    assert!(a.status < 300, "the fixture is a valid form: {a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
    // ours refuses it before the store ever sees it
    let (ours, seen) = front(super::s3_config());
    let a = send(&ours, post_form(&date, "outside/x.txt")).await;
    assert_eq!(a.status, 403, "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn a_presigned_link_with_an_encoded_signature_name_is_still_a_presigned_link() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let link = presigned_get(&format!("/{BUCKET}/photo.jpg"), &date);
    let a = send(&svc, plain("GET", &link)).await;
    assert_eq!(a.status, 200, "{a:?}");
    // the same link with its signature's name percent-encoded: s3s decodes it and verifies it
    let encoded = link.replace("X-Amz-Signature=", "X-Amz-%53ignature=");
    assert_ne!(encoded, link);
    let a = send(&svc, plain("GET", &encoded)).await;
    assert_eq!(a.status, 200, "s3s takes it as query auth: {a:?}");
    let seen = seen.all();
    let access: Vec<&String> = seen.iter().filter(|s| s.starts_with("access")).collect();
    assert_eq!(access.len(), 2, "{seen:?}");
    assert!(
        access.iter().all(|s| s.ends_with("presigned=true")),
        "the ban's link rule sees both: {seen:?}"
    );
}

#[tokio::test]
async fn a_client_that_never_finishes_its_request_head_is_cut_off() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (svc, _) = front(super::s3_config());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        if let Ok((stream, _)) = listener.accept().await {
            let io = hyper_util::rt::TokioIo::new(stream);
            let conn = crate::s3d::serve_builder(Duration::from_millis(200));
            let _ = conn.serve_connection_with_upgrades(io, svc).await;
        }
    });
    let mut c = tokio::net::TcpStream::connect(addr).await.expect("connect");
    c.write_all(b"GET /drive-a HTTP/1.1\r\nHost: node.test\r\n")
        .await
        .expect("write");
    // the server closes the half-sent request (or answers it with an error) well before 5 s
    let mut buf = [0u8; 512];
    let ended = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match c.read(&mut buf).await {
                Ok(0) | Err(_) => return,
                Ok(_) => continue,
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "the half-sent head is still open after 5 s");
}

// ---- conformance: what the front does today, pinned (these pass on the reviewed code) ----------

#[tokio::test]
async fn keys_are_names_never_paths_whatever_their_bytes() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    // (the path as sent, the key the store is handed)
    let cases: &[(&str, &str)] = &[
        ("/drive-a/../etc/passwd", "../etc/passwd"),
        ("/drive-a/%2e%2e/x", "../x"),
        ("/drive-a/%252e%252e/x", "%2e%2e/x"),
        ("/drive-a/a%00b", "a\u{0}b"),
        ("/drive-a/back%5Cslash", "back\\slash"),
        ("/drive-a//abs", "/abs"),
        ("/drive-a/e%CC%81", "e\u{301}"),
        ("/drive-a/%C3%A9", "\u{e9}"),
        ("/drive-a/.azlin/shares/x.azs", ".azlin/shares/x.azs"),
        ("/drive-a/volumes/v00000001.dat", "volumes/v00000001.dat"),
        ("/drive-a/meta/meta.db", "meta/meta.db"),
    ];
    for (path, key) in cases {
        let a = send(&svc, signed("PUT", path, &[], &[], b"hello", &date)).await;
        assert_eq!(a.status, 200, "{path}: {a:?}");
        let want = format!("store PutObject {BUCKET}/{key} 5");
        assert!(seen.all().contains(&want), "{path}: {:?}", seen.all());
    }
}

#[tokio::test]
async fn the_front_refuses_bad_encodings_long_keys_tampering_skew_and_unsigned_headers() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let put = |path: &str| signed("PUT", path, &[], &[], b"hello", &date);
    let a = send(&svc, put("/drive-a/%C0%AE%C0%AE/x")).await;
    assert_eq!((a.status, a.code.as_str()), (400, "InvalidURI"), "overlong UTF-8: {a:?}");
    let a = send(&svc, put(&format!("/drive-a/{}", "k".repeat(1025)))).await;
    assert_eq!((a.status, a.code.as_str()), (400, "KeyTooLongError"), "{a:?}");
    // a signed request with one query value changed
    let list = [("list-type", "2"), ("prefix", "a")];
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    *r.uri_mut() = "/drive-a?list-type=2&prefix=b".parse().expect("uri");
    let a = send(&svc, r).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (403, "SignatureDoesNotMatch"),
        "{a:?}"
    );
    // signed 16 minutes ago
    let old = azlin_proto::time::amz_date(crate::util::now() - 16 * 60);
    let a = send(&svc, signed("GET", "/drive-a", &list, &[], b"", &old)).await;
    assert_eq!(
        (a.status, a.code.as_str()),
        (403, "RequestTimeTooSkewed"),
        "{a:?}"
    );
    // an x-amz-* header added after signing
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    r.headers_mut()
        .insert("x-amz-meta-sneaky", http::HeaderValue::from_static("1"));
    let a = send(&svc, r).await;
    assert_eq!((a.status, a.code.as_str()), (403, "AccessDenied"), "{a:?}");
    // another key than the one signed with
    let mut r = signed("GET", "/drive-a", &list, &[], b"", &date);
    let auth = r
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .replace(AK, "AKIDOTHER");
    r.headers_mut().insert(
        "authorization",
        http::HeaderValue::from_str(&auth).expect("header"),
    );
    let a = send(&svc, r).await;
    assert_eq!((a.status, a.code.as_str()), (403, "InvalidAccessKeyId"), "{a:?}");
    assert!(!seen.stored(), "{:?}", seen.all());
}

#[tokio::test]
async fn the_query_is_decoded_once_and_signed_as_aws_encodes_it() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let prefix = "a b+c%/\u{fc}~*";
    let q = [("list-type", "2"), ("prefix", prefix)];
    let a = send(&svc, signed("GET", "/drive-a", &q, &[], b"", &date)).await;
    assert_eq!(a.status, 200, "{a:?}");
    let want = format!("store ListObjectsV2 {BUCKET} prefix={prefix:?}");
    assert!(seen.all().contains(&want), "{:?}", seen.all());
}

#[tokio::test]
async fn header_values_are_folded_and_repeated_headers_joined_as_aws_signs_them() {
    let date = now_amz();
    let (svc, seen) = front(super::s3_config());
    let headers = [
        ("x-amz-meta-note", "hello    world  "),
        ("x-amz-test-dup", "one"),
        ("x-amz-test-dup", "two"),
    ];
    let a = send(
        &svc,
        signed("PUT", "/drive-a/folded", &[], &headers, b"hello", &date),
    )
    .await;
    assert_eq!(a.status, 200, "{a:?}");
    assert!(seen.stored(), "{:?}", seen.all());
}
