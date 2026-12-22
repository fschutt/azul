//! A minimal S3 client's request builder, sending exactly what `azul-storage` sends (§10.2): path-style,
//! `x-amz-content-sha256` = the real body hash, `x-amz-date`, `host`, plus `range` / `x-amz-copy-source` /
//! `x-amz-security-token` when present; `Content-Type` sent but not signed. The HTTP transport is the
//! caller's (reqwest in `ctl` and the tests). Also the few XML shapes the tests and `ctl` need.

use crate::creds::Credentials;
use crate::sigv4::{self, SigningParams, EMPTY_SHA256};
use crate::time::amz_date;

/// The ALPN of "S3 over iroh" (one HTTP/1.1 request and its response per bi-directional stream):
/// the node serves it, azlin-client dials it; one definition for both (ARCH27 K1 PATTERN).
pub const IROH_ALPN: &[u8] = b"azlin/s3/1";

#[derive(Clone)]
pub struct SignedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// Shown without what signs it: the headers by name only (`authorization`, the session token in
/// `x-amz-security-token`), the URL through the scrubber's secret rules (a presigned URL's
/// signature and token), the body by its length (ARCH27 RF10).
impl std::fmt::Debug for SignedRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.headers.iter().map(|(k, _)| k.as_str()).collect();
        f.debug_struct("SignedRequest")
            .field("method", &self.method)
            .field("url", &crate::scrub::scrub_secrets(&self.url))
            .field("headers", &names)
            .field("body", &self.body.len())
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct S3Client {
    /// `http://127.0.0.1:9000`, with an optional base path, no trailing slash.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    pub access_key_id: String,
    /// `Debug` shows neither the secret key nor the session token (ARCH27 RF10).
    pub secret_access_key: crate::secret::Secret<String>,
    pub session_token: Option<crate::secret::Secret<String>>,
}

impl S3Client {
    pub fn new(endpoint: &str, bucket: &str, creds: &Credentials) -> Self {
        S3Client {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            region: "us-east-1".into(),
            bucket: bucket.into(),
            path_style: true,
            access_key_id: creds.access_key_id.clone(),
            secret_access_key: creds.secret_access_key.clone(),
            session_token: Some(creds.session_token.clone()).filter(|t| !t.is_empty()),
        }
    }

    pub fn with_static_keys(endpoint: &str, bucket: &str, akid: &str, secret: &str) -> Self {
        S3Client {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            region: "us-east-1".into(),
            bucket: bucket.into(),
            path_style: true,
            access_key_id: akid.into(),
            secret_access_key: secret.into(),
            session_token: None,
        }
    }

    fn scheme_host_base(&self) -> (String, String, String) {
        let (scheme, rest) = self
            .endpoint
            .split_once("://")
            .unwrap_or(("http", &self.endpoint));
        let (host, base) = match rest.find('/') {
            Some(i) => (&rest[..i], rest[i..].trim_end_matches('/')),
            None => (rest, ""),
        };
        let host = if self.path_style {
            host.to_string()
        } else {
            format!("{}.{host}", self.bucket)
        };
        (scheme.to_string(), host, base.to_string())
    }

    pub fn bucket_path(&self) -> String {
        let (_, _, base) = self.scheme_host_base();
        if self.path_style {
            format!("{base}/{}", sigv4::uri_encode(&self.bucket, true))
        } else {
            format!("{base}/")
        }
    }

    pub fn object_path(&self, key: &str) -> String {
        let (_, _, base) = self.scheme_host_base();
        if self.path_style {
            format!(
                "{base}/{}/{}",
                sigv4::uri_encode(&self.bucket, true),
                sigv4::uri_encode(key, false)
            )
        } else {
            format!("{base}/{}", sigv4::uri_encode(key, false))
        }
    }

    /// One signed request at time `now`. `extra` are further headers to send and sign.
    pub fn build(
        &self,
        now: i64,
        method: &str,
        path: String,
        query: Vec<(String, String)>,
        extra: Vec<(String, String)>,
        body: Vec<u8>,
        content_type: &str,
    ) -> SignedRequest {
        let date = amz_date(now);
        let payload_hash = if body.is_empty() {
            EMPTY_SHA256.to_string()
        } else {
            sigv4::sha256_hex(&body)
        };
        let (scheme, host, _) = self.scheme_host_base();
        let mut headers = vec![
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), date.clone()),
        ];
        headers.extend(extra);
        if let Some(token) = &self.session_token {
            headers.push(("x-amz-security-token".to_string(), token.expose_owned()));
        }
        let mut signed_headers = headers.clone();
        signed_headers.push(("host".to_string(), host.clone()));
        let signed = sigv4::sign(
            &SigningParams {
                access_key_id: &self.access_key_id,
                secret_access_key: self.secret_access_key.expose(),
                region: &self.region,
                service: "s3",
                amz_date: &date,
            },
            method,
            &path,
            &query,
            &signed_headers,
            &payload_hash,
        );
        headers.push(("authorization".to_string(), signed.authorization));
        // an empty object keeps its type too (CHAOSBLOCK28 e2e-archive: an empty PUT was sent
        // without it, so the object had none to keep); once, when `extra` names none
        if !content_type.is_empty()
            && !headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
        {
            headers.push(("content-type".to_string(), content_type.to_string()));
        }
        let qs = sigv4::canonical_query(&query);
        let url = if qs.is_empty() {
            format!("{scheme}://{host}{path}")
        } else {
            format!("{scheme}://{host}{path}?{qs}")
        };
        SignedRequest {
            method: method.to_string(),
            url,
            headers,
            body,
        }
    }

    pub fn put_object(
        &self,
        now: i64,
        key: &str,
        body: Vec<u8>,
        content_type: &str,
        extra: Vec<(String, String)>,
    ) -> SignedRequest {
        self.build(
            now,
            "PUT",
            self.object_path(key),
            vec![],
            extra,
            body,
            content_type,
        )
    }

    pub fn get_object(
        &self,
        now: i64,
        key: &str,
        range: Option<(u64, Option<u64>)>,
        extra: Vec<(String, String)>,
    ) -> SignedRequest {
        let mut h = extra;
        if let Some((start, end)) = range {
            h.push((
                "range".into(),
                match end {
                    Some(e) => format!("bytes={start}-{e}"),
                    None => format!("bytes={start}-"),
                },
            ));
        }
        self.build(now, "GET", self.object_path(key), vec![], h, vec![], "")
    }

    pub fn head_object(&self, now: i64, key: &str) -> SignedRequest {
        self.build(
            now,
            "HEAD",
            self.object_path(key),
            vec![],
            vec![],
            vec![],
            "",
        )
    }

    pub fn delete_object(&self, now: i64, key: &str) -> SignedRequest {
        self.build(
            now,
            "DELETE",
            self.object_path(key),
            vec![],
            vec![],
            vec![],
            "",
        )
    }

    pub fn copy_object(&self, now: i64, from: &str, to: &str) -> SignedRequest {
        let source = format!("/{}/{}", self.bucket, sigv4::uri_encode(from, false));
        self.build(
            now,
            "PUT",
            self.object_path(to),
            vec![],
            vec![("x-amz-copy-source".into(), source)],
            vec![],
            "",
        )
    }

    pub fn list_v2(
        &self,
        now: i64,
        prefix: &str,
        delimiter: Option<&str>,
        max_keys: u32,
        token: Option<&str>,
        start_after: Option<&str>,
    ) -> SignedRequest {
        let mut query = vec![
            ("list-type".to_string(), "2".to_string()),
            ("prefix".to_string(), prefix.to_string()),
            ("max-keys".to_string(), max_keys.to_string()),
        ];
        if let Some(d) = delimiter {
            query.push(("delimiter".into(), d.into()));
        }
        if let Some(t) = token {
            query.push(("continuation-token".into(), t.into()));
        }
        if let Some(s) = start_after {
            query.push(("start-after".into(), s.into()));
        }
        self.build(now, "GET", self.bucket_path(), query, vec![], vec![], "")
    }

    /// `PUT /bucket` (reference servers in the differential suite; our nodes only under test hooks).
    pub fn create_bucket(&self, now: i64) -> SignedRequest {
        self.build(now, "PUT", self.bucket_path(), vec![], vec![], vec![], "")
    }

    pub fn delete_bucket(&self, now: i64) -> SignedRequest {
        self.build(
            now,
            "DELETE",
            self.bucket_path(),
            vec![],
            vec![],
            vec![],
            "",
        )
    }

    pub fn list_buckets(&self, now: i64) -> SignedRequest {
        let (_, _, base) = self.scheme_host_base();
        self.build(now, "GET", format!("{base}/"), vec![], vec![], vec![], "")
    }

    pub fn create_multipart(&self, now: i64, key: &str, content_type: &str) -> SignedRequest {
        let extra = if content_type.is_empty() {
            vec![]
        } else {
            vec![("content-type".to_string(), content_type.to_string())]
        };
        self.build(
            now,
            "POST",
            self.object_path(key),
            vec![("uploads".into(), String::new())],
            extra,
            vec![],
            "",
        )
    }

    pub fn upload_part(
        &self,
        now: i64,
        key: &str,
        upload_id: &str,
        part: u32,
        body: Vec<u8>,
    ) -> SignedRequest {
        let q = vec![
            ("partNumber".to_string(), part.to_string()),
            ("uploadId".to_string(), upload_id.to_string()),
        ];
        self.build(
            now,
            "PUT",
            self.object_path(key),
            q,
            vec![],
            body,
            "application/octet-stream",
        )
    }

    pub fn complete_multipart(
        &self,
        now: i64,
        key: &str,
        upload_id: &str,
        parts: &[(u32, String)],
        extra: Vec<(String, String)>,
    ) -> SignedRequest {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (n, etag) in parts {
            xml.push_str(&format!(
                "<Part><PartNumber>{n}</PartNumber><ETag>{}</ETag></Part>",
                xml_escape(etag)
            ));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let q = vec![("uploadId".to_string(), upload_id.to_string())];
        self.build(
            now,
            "POST",
            self.object_path(key),
            q,
            extra,
            xml.into_bytes(),
            "application/xml",
        )
    }

    pub fn abort_multipart(&self, now: i64, key: &str, upload_id: &str) -> SignedRequest {
        let q = vec![("uploadId".to_string(), upload_id.to_string())];
        self.build(now, "DELETE", self.object_path(key), q, vec![], vec![], "")
    }

    pub fn list_parts(&self, now: i64, key: &str, upload_id: &str) -> SignedRequest {
        let q = vec![("uploadId".to_string(), upload_id.to_string())];
        self.build(now, "GET", self.object_path(key), q, vec![], vec![], "")
    }

    pub fn delete_objects(&self, now: i64, keys: &[String]) -> SignedRequest {
        let mut xml = String::from("<Delete><Quiet>false</Quiet>");
        for k in keys {
            xml.push_str(&format!("<Object><Key>{}</Key></Object>", xml_escape(k)));
        }
        xml.push_str("</Delete>");
        let body = xml.into_bytes();
        let md5 = crate::b64(&md5_digest(&body));
        self.build(
            now,
            "POST",
            self.bucket_path(),
            vec![("delete".into(), String::new())],
            vec![("content-md5".into(), md5)],
            body,
            "application/xml",
        )
    }

    /// A presigned GET URL.
    pub fn presign_get(&self, now: i64, key: &str, expires: u32) -> String {
        let (scheme, host, _) = self.scheme_host_base();
        let date = amz_date(now);
        sigv4::presign(
            &SigningParams {
                access_key_id: &self.access_key_id,
                secret_access_key: self.secret_access_key.expose(),
                region: &self.region,
                service: "s3",
                amz_date: &date,
            },
            "GET",
            &format!("{scheme}://{host}"),
            &self.object_path(key),
            vec![],
            expires,
            self.session_token.as_ref().map(|t| t.expose().as_str()),
        )
    }
}

/// MD5 (S3's Content-MD5 and single-part ETags): the one implementation of the workspace, on the
/// `md-5` crate (pure Rust, wasm too), REVIEW-AZCTL-2026-10 D21.
pub fn md5_digest(data: &[u8]) -> [u8; 16] {
    use md5::Digest;
    md5::Md5::digest(data).into()
}

/// [`md5_digest`] as lowercase hex (an ETag without its quotes).
pub fn md5_hex(data: &[u8]) -> String {
    crate::hex(&md5_digest(data))
}

/// Incremental MD5 for a body that arrives in pieces (the node's streaming ETag).
pub struct Md5 {
    inner: md5::Md5,
}

impl Default for Md5 {
    fn default() -> Self {
        use md5::Digest;
        Md5 {
            inner: md5::Md5::new(),
        }
    }
}

impl Md5 {
    pub fn update(&mut self, data: &[u8]) {
        use md5::Digest;
        self.inner.update(data);
    }

    pub fn finish(self) -> [u8; 16] {
        use md5::Digest;
        self.inner.finalize().into()
    }
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The text of the first `<tag>...</tag>` in `xml` (no nesting awareness beyond the tag name).
pub fn xml_text<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

/// Every `<tag>...</tag>` body in order.
pub fn xml_all<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(&open) {
        let start = i + open.len();
        let Some(j) = rest[start..].find(&close) else {
            break;
        };
        out.push(&rest[start..start + j]);
        rest = &rest[start + j + close.len()..];
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedObject {
    pub key: String,
    pub size: u64,
    pub etag: String,
    pub last_modified: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListResult {
    pub contents: Vec<ListedObject>,
    pub common_prefixes: Vec<String>,
    pub is_truncated: bool,
    pub next_token: Option<String>,
    pub key_count: Option<u64>,
}

pub fn parse_list_v2(xml: &str) -> ListResult {
    let contents = xml_all(xml, "Contents")
        .into_iter()
        .map(|c| ListedObject {
            key: xml_text(c, "Key").map(xml_unescape).unwrap_or_default(),
            size: xml_text(c, "Size")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0),
            etag: xml_text(c, "ETag")
                .map(|e| xml_unescape(e).trim_matches('"').to_string())
                .unwrap_or_default(),
            last_modified: xml_text(c, "LastModified").unwrap_or("").to_string(),
        })
        .collect();
    let common_prefixes = xml_all(xml, "CommonPrefixes")
        .into_iter()
        .filter_map(|c| xml_text(c, "Prefix").map(xml_unescape))
        .collect();
    ListResult {
        contents,
        common_prefixes,
        is_truncated: xml_text(xml, "IsTruncated")
            .map(|t| t.trim() == "true")
            .unwrap_or(false),
        next_token: xml_text(xml, "NextContinuationToken").map(xml_unescape),
        key_count: xml_text(xml, "KeyCount").and_then(|s| s.trim().parse().ok()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct S3ErrorBody {
    pub code: String,
    pub message: String,
    pub request_id: String,
    pub resource: String,
}

pub fn parse_error(xml: &str) -> S3ErrorBody {
    S3ErrorBody {
        code: xml_text(xml, "Code").unwrap_or("").to_string(),
        message: xml_text(xml, "Message")
            .map(xml_unescape)
            .unwrap_or_default(),
        request_id: xml_text(xml, "RequestId").unwrap_or("").to_string(),
        resource: xml_text(xml, "Resource")
            .map(xml_unescape)
            .unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_known() {
        assert_eq!(
            crate::hex(&md5_digest(b"")),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            crate::hex(&md5_digest(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    /// CHAOSBLOCK28 e2e-archive: an empty object's PUT carries its content type, once, also when
    /// the caller names it among its headers too; a GET names none.
    #[test]
    fn an_empty_put_carries_its_content_type_once() {
        let creds = Credentials {
            access_key_id: "AZTX".into(),
            secret_access_key: "sk".into(),
            session_token: "tok".into(),
            expires_at: 0,
        };
        let c = S3Client::new("http://127.0.0.1:9000", "b", &creds);
        let types = |r: &SignedRequest| -> Vec<String> {
            r.headers
                .iter()
                .filter(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                .map(|(_, v)| v.clone())
                .collect()
        };
        let empty = c.put_object(1, "e", vec![], "text/plain", vec![]);
        assert_eq!(types(&empty), ["text/plain"]);
        let named = c.put_object(
            1,
            "e",
            vec![],
            "text/plain",
            vec![("content-type".into(), "text/plain".into())],
        );
        assert_eq!(types(&named), ["text/plain"]);
        assert!(types(&c.get_object(1, "e", None, vec![])).is_empty());
    }

    /// ARCH27 RF10: a signed request's derived `Debug` printed the session token (its header)
    /// and a presigned URL's signature and token. Neither shows now; the header names do.
    #[test]
    fn k11_a_signed_requests_debug_shows_no_token_and_no_signature() {
        let creds = Credentials {
            access_key_id: "AZTX".into(),
            secret_access_key: "sk-k11-never".into(),
            session_token: "tok-k11-never".into(),
            expires_at: 0,
        };
        let c = S3Client::new("http://127.0.0.1:9000", "d-x", &creds);
        let r = c.get_object(1_800_000_000, "k", None, vec![]);
        assert!(r.headers.iter().any(|(_, v)| v == "tok-k11-never"), "sent");
        let shown = format!("{r:?}");
        assert!(!shown.contains("tok-k11-never"), "{shown}");
        assert!(
            shown.contains("x-amz-security-token") && shown.contains("authorization"),
            "{shown}"
        );
        let p = SignedRequest {
            method: "GET".into(),
            url: c.presign_get(1_800_000_000, "k", 60),
            headers: vec![],
            body: vec![],
        };
        assert!(p.url.contains("tok-k11-never"), "{}", p.url);
        let shown = format!("{p:?}");
        assert!(!shown.contains("tok-k11-never"), "{shown}");
        assert!(shown.contains("/d-x/k"), "{shown}");
    }

    /// TESTREVIEW27 (s3req.rs:561): the DeleteObjects body the ban's deletion sends escapes each
    /// key's `&`, `<`, `>` and `"`, so every key reads back as it was (no other object named, no
    /// broken XML), and its Content-MD5 is the body's.
    #[test]
    fn delete_objects_escapes_each_key_and_names_the_body_s_md5() {
        let c = S3Client::with_static_keys("http://127.0.0.1:9000", "d-abc", "AK", "SK");
        let keys: Vec<String> = [
            "data/ab/plain",
            "a&b.txt",
            "<Key>evil</Key>",
            "q\"uote\".txt",
            "x</Key></Object><Object><Key>other",
            "&amp;already",
        ]
        .iter()
        .map(|k| k.to_string())
        .collect();
        let r = c.delete_objects(0, &keys);
        assert_eq!(r.method, "POST");
        assert!(
            r.url.ends_with("/d-abc?delete") || r.url.ends_with("/d-abc?delete="),
            "{}",
            r.url
        );
        let body = String::from_utf8(r.body.clone()).unwrap();
        let read: Vec<String> = body
            .split("<Key>")
            .skip(1)
            .map(|part| xml_unescape(part.split("</Key>").next().unwrap_or("")))
            .collect();
        assert_eq!(read, keys, "{body}");
        assert_eq!(body.matches("<Object>").count(), keys.len(), "{body}");
        let md5 = r
            .headers
            .iter()
            .find(|(n, _)| n == "content-md5")
            .map(|(_, v)| v.clone())
            .expect("content-md5");
        assert_eq!(md5, crate::b64(&md5_digest(&r.body)));
        let auth = &r
            .headers
            .iter()
            .find(|(n, _)| n == "authorization")
            .unwrap()
            .1;
        assert!(auth.contains("content-md5"), "the MD5 is signed: {auth}");
    }

    #[test]
    fn request_shape_matches_azdrive() {
        let c = S3Client::with_static_keys("http://127.0.0.1:9000", "d-abc", "AK", "SK");
        let r = c.get_object(0, "a b/c.txt", Some((0, Some(9))), vec![]);
        assert_eq!(r.url, "http://127.0.0.1:9000/d-abc/a%20b/c.txt");
        let names: Vec<&str> = r.headers.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "x-amz-content-sha256",
                "x-amz-date",
                "range",
                "authorization"
            ]
        );
        let auth = &r
            .headers
            .iter()
            .find(|(n, _)| n == "authorization")
            .unwrap()
            .1;
        assert!(auth.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"));
        let l = c.list_v2(0, "x/", Some("/"), 1000, Some("t"), None);
        assert_eq!(l.url, "http://127.0.0.1:9000/d-abc?continuation-token=t&delimiter=%2F&list-type=2&max-keys=1000&prefix=x%2F");
    }

    #[test]
    fn list_parsing() {
        let xml = r#"<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>n</NextContinuationToken><Contents><Key>a&amp;b</Key><Size>3</Size><ETag>"x"</ETag><LastModified>2026-01-01T00:00:00.000Z</LastModified></Contents><CommonPrefixes><Prefix>p/</Prefix></CommonPrefixes></ListBucketResult>"#;
        let r = parse_list_v2(xml);
        assert_eq!(r.contents[0].key, "a&b");
        assert_eq!(r.contents[0].etag, "x");
        assert_eq!(r.common_prefixes, vec!["p/"]);
        assert!(r.is_truncated);
        assert_eq!(r.next_token.as_deref(), Some("n"));
    }
}
