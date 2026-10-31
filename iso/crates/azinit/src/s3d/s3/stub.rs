//! The S3 front without a node, for the front tests (`front_tests.rs`) and the fuzz targets
//! (`iso/fuzz`, feature `fuzzing`): s3s with [`super::s3_config`] in front of a stub store and one
//! stub key (AWS's documentation example), so the router, the signature checks, s3s's limits and our
//! query rules run as the listeners run them. Requests are signed by azlin-proto's signer, which
//! AWS's published vectors pin (`azlin_proto::sigv4` tests).
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]

use std::sync::{Arc, Mutex};

use bytes::Bytes;
use futures::StreamExt;
use http_body_util::BodyExt;
use s3s::access::{S3Access, S3AccessContext};
use s3s::auth::{S3Auth, SecretKey};
use s3s::dto::*;
use s3s::{S3Error, S3ErrorCode, S3Request, S3Response, S3Result, S3};

pub const AK: &str = "AKIDEXAMPLE";
pub const SK: &str = "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY";
pub const HOST: &str = "node.test";
pub const REGION: &str = "us-east-1";
pub const BUCKET: &str = "drive-a";

/// What reached the access hook and the store, in order.
#[derive(Clone, Default)]
pub struct Seen(Arc<Mutex<Vec<String>>>);

impl Seen {
    pub fn push(&self, s: String) {
        if let Ok(mut v) = self.0.lock() {
            // a fuzz run sends millions of requests through one front: keep the newest only
            if v.len() >= 4096 {
                v.drain(..2048);
            }
            v.push(s);
        }
    }

    pub fn all(&self) -> Vec<String> {
        self.0.lock().map(|v| v.clone()).unwrap_or_default()
    }

    /// Whether anything reached the store.
    pub fn stored(&self) -> bool {
        self.all().iter().any(|s| s.starts_with("store "))
    }
}

/// A store that records each call and answers with a fixed reply.
pub struct StubStore {
    /// Where it records each call, for the tests to read.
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

/// Knows only the stub key [`AK`] with secret [`SK`].
pub struct StubAuth;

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
pub struct StubAccess {
    /// Where it records each check, shared with the [`StubStore`].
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

/// An S3 front with `config` before the stub store, with `auth` and `access` as its hooks (the
/// real ones, [`super::auth::Auth`], in the tests of the access rules).
pub fn front_with<A, C>(
    config: s3s::config::S3Config,
    auth: A,
    access: C,
) -> (s3s::service::S3Service, Seen)
where
    A: S3Auth,
    C: S3Access,
{
    let seen = Seen::default();
    let mut b = s3s::service::S3ServiceBuilder::new(StubStore { seen: seen.clone() });
    let provider = s3s::config::StaticConfigProvider::new(Arc::new(config));
    b.set_config(Arc::new(provider));
    b.set_auth(auth);
    b.set_access(access);
    (b.build(), seen)
}

/// An S3 front with `config` before the stubs.
pub fn front(config: s3s::config::S3Config) -> (s3s::service::S3Service, Seen) {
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
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The XML error `<Code>`, empty on success.
    pub code: String,
    /// The whole response body.
    pub body: String,
    /// The `x-azlin-error` header.
    pub azlin: Option<String>,
    /// The `retry-after` header.
    pub retry_after: Option<String>,
}

pub async fn send(svc: &s3s::service::S3Service, req: http::Request<s3s::Body>) -> Answer {
    answer(svc.call(req).await).await
}

/// [`send`] through the front the listeners serve ([`super::Front`]).
pub async fn send_via(front: &super::Front, req: http::Request<s3s::Body>) -> Answer {
    answer(front.call(req).await).await
}

async fn answer(r: Result<s3s::HttpResponse, s3s::HttpError>) -> Answer {
    match r {
        Ok(resp) => {
            let header = |name: &str| {
                resp.headers()
                    .get(name)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from)
            };
            let azlin = header("x-azlin-error");
            let retry_after = header("retry-after");
            let status = resp.status().as_u16();
            let bytes = match BodyExt::collect(resp.into_body()).await {
                Ok(c) => c.to_bytes(),
                Err(_) => Bytes::new(),
            };
            let body = String::from_utf8_lossy(&bytes).to_string();
            let code = azlin_proto::s3req::xml_text(&body, "Code")
                .unwrap_or_default()
                .to_string();
            Answer {
                status,
                code,
                body,
                azlin,
                retry_after,
            }
        }
        Err(e) => Answer {
            status: 0,
            code: "HttpError".into(),
            body: format!("{e:?}"),
            azlin: None,
            retry_after: None,
        },
    }
}

/// `x-amz-date` for now.
pub fn now_amz() -> String {
    azlin_proto::time::amz_date(crate::util::now())
}

/// The signing parameters of key `ak` with secret `sk`, for `service` (the credential scope's).
fn params_of<'a>(
    ak: &'a str,
    sk: &'a str,
    service: &'a str,
    amz_date: &'a str,
) -> azlin_proto::sigv4::SigningParams<'a> {
    azlin_proto::sigv4::SigningParams {
        access_key_id: ak,
        secret_access_key: sk,
        region: REGION,
        service,
        amz_date,
    }
}

/// A header-signed request: `path` is the path as sent, `query` the raw pairs, `headers` signed
/// besides `host`, `x-amz-date` and `x-amz-content-sha256`. The canonical URI is what an AWS SDK
/// signs: the decoded path, encoded once (so a path sent as `%2e%2e` is signed as `..`).
pub fn signed(
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
    amz_date: &str,
) -> http::Request<s3s::Body> {
    try_signed(method, path, query, headers, body, amz_date).expect("a test request")
}

/// [`signed`], or `None` when the pieces make no HTTP request (an invalid header name or URI).
pub fn try_signed(
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
    amz_date: &str,
) -> Option<http::Request<s3s::Body>> {
    try_signed_by(AK, SK, method, path, query, headers, body, amz_date)
}

/// [`signed`] with key `ak` and secret `sk` (a temporary credential's session token goes in
/// `headers`, as `x-amz-security-token`, and is signed with them).
#[allow(clippy::too_many_arguments)]
pub fn signed_by(
    ak: &str,
    sk: &str,
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
    amz_date: &str,
) -> http::Request<s3s::Body> {
    try_signed_by(ak, sk, method, path, query, headers, body, amz_date).expect("a test request")
}

/// [`try_signed`] with key `ak` and secret `sk`.
#[allow(clippy::too_many_arguments)]
pub fn try_signed_by(
    ak: &str,
    sk: &str,
    method: &str,
    path: &str,
    query: &[(&str, &str)],
    headers: &[(&str, &str)],
    body: &[u8],
    amz_date: &str,
) -> Option<http::Request<s3s::Body>> {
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
        &params_of(ak, sk, "s3", amz_date),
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
    b.body(s3s::Body::from(body.to_vec())).ok()
}

/// A presigned GET of `path` (query auth), as `path?query`.
pub fn presigned_get(path: &str, amz_date: &str) -> String {
    presigned("GET", path, amz_date, 600, "s3")
}

/// A presigned `method` of `path` signed at `amz_date`, valid `expires` seconds from then
/// (`X-Amz-Expires`), its credential scope naming `service`; as `path?query`.
pub fn presigned(method: &str, path: &str, amz_date: &str, expires: u32, service: &str) -> String {
    let url = azlin_proto::sigv4::presign(
        &params_of(AK, SK, service, amz_date),
        method,
        &format!("http://{HOST}"),
        path,
        Vec::new(),
        expires,
        None,
    );
    url.strip_prefix(&format!("http://{HOST}"))
        .unwrap_or(&url)
        .to_string()
}

pub fn plain(method: &str, path_and_query: &str) -> http::Request<s3s::Body> {
    http::Request::builder()
        .method(method)
        .uri(path_and_query)
        .header("host", HOST)
        .body(s3s::Body::empty())
        .expect("a test request")
}

/// A browser form upload of `key` (`POST /bucket`, multipart form with a SigV4 POST policy), valid
/// for the stub key.
pub fn post_form(amz_date: &str, key: &str) -> http::Request<s3s::Body> {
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
