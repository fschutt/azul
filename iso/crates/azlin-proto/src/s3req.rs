//! A minimal S3 client's request builder, sending exactly what `azul-storage` sends (§10.2): path-style,
//! `x-amz-content-sha256` = the real body hash, `x-amz-date`, `host`, plus `range` / `x-amz-copy-source` /
//! `x-amz-security-token` when present; `Content-Type` sent but not signed. The HTTP transport is the
//! caller's (reqwest in `ctl` and the tests). Also the few XML shapes the tests and `ctl` need.

use crate::creds::Credentials;
use crate::sigv4::{self, SigningParams, EMPTY_SHA256};
use crate::time::amz_date;

#[derive(Debug, Clone)]
pub struct SignedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct S3Client {
    /// `http://127.0.0.1:9000`, with an optional base path, no trailing slash.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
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
            headers.push(("x-amz-security-token".to_string(), token.clone()));
        }
        let mut signed_headers = headers.clone();
        signed_headers.push(("host".to_string(), host.clone()));
        let signed = sigv4::sign(
            &SigningParams {
                access_key_id: &self.access_key_id,
                secret_access_key: &self.secret_access_key,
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
        if !body.is_empty() && !content_type.is_empty() {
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
                secret_access_key: &self.secret_access_key,
                region: &self.region,
                service: "s3",
                amz_date: &date,
            },
            "GET",
            &format!("{scheme}://{host}"),
            &self.object_path(key),
            vec![],
            expires,
            self.session_token.as_deref(),
        )
    }
}

/// MD5 without a dependency in this crate's public API: the `md-5` crate lives in the node; here a small
/// pure implementation keeps `DeleteObjects` self-contained.
pub fn md5_digest(data: &[u8]) -> [u8; 16] {
    md5::compute(data)
}

mod md5 {
    pub fn compute(input: &[u8]) -> [u8; 16] {
        let s: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20,
            5, 9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
            6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
        ];
        let k: Vec<u32> = (0..64)
            .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
            .collect();
        let (mut a0, mut b0, mut c0, mut d0) = (
            0x6745_2301u32,
            0xefcd_ab89u32,
            0x98ba_dcfeu32,
            0x1032_5476u32,
        );
        let mut msg = input.to_vec();
        let bit_len = (input.len() as u64).wrapping_mul(8);
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_le_bytes());
        for chunk in msg.chunks(64) {
            let m: Vec<u32> = chunk
                .chunks(4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
                .collect();
            let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
            for i in 0..64 {
                let (f, g) = match i {
                    0..=15 => ((b & c) | (!b & d), i),
                    16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                    32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                    _ => (c ^ (b | !d), (7 * i) % 16),
                };
                let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
                a = d;
                d = c;
                c = b;
                b = b.wrapping_add(f.rotate_left(s[i]));
            }
            a0 = a0.wrapping_add(a);
            b0 = b0.wrapping_add(b);
            c0 = c0.wrapping_add(c);
            d0 = d0.wrapping_add(d);
        }
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&a0.to_le_bytes());
        out[4..8].copy_from_slice(&b0.to_le_bytes());
        out[8..12].copy_from_slice(&c0.to_le_bytes());
        out[12..16].copy_from_slice(&d0.to_le_bytes());
        out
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
