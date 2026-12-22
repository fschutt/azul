//! A bucket on a loopback port: the part of S3's HTTP that a small upload and its read-back use
//! (PUT, HEAD, ranged GET, DELETE, an upload in parts; path style). Tests only.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

/// What the stand-in holds and saw.
#[derive(Debug, Default)]
pub struct State {
    pub objects: BTreeMap<String, Vec<u8>>,
    /// The access key of the last signed request.
    pub last_key: String,
    /// Requests by method, in order.
    pub log: Vec<String>,
    /// Every PUT answers 503.
    pub down: bool,
    /// The key may only write objects under `.azlin/drop/`: everything else is refused. As on S3, that right
    /// alone writes over an object that is there; only the condition of the request (`If-None-Match`) keeps it.
    pub add_only: bool,
    /// The ETag of an answer is no MD5 (a bucket with SSE-KMS).
    pub other_etag: bool,
    /// The unfinished uploads: the parts by number.
    pub uploads: BTreeMap<String, BTreeMap<usize, Vec<u8>>>,
    made: usize,
}

const DENIED: &[u8] = b"<Error><Code>AccessDenied</Code></Error>";

fn etag(bytes: &[u8], other: bool) -> String {
    let md5 = azul_storage::s3::object_etag(bytes);
    let tag = if other { md5.chars().rev().collect() } else { md5 };
    format!("ETag: \"{tag}\"\r\n")
}

pub type Shared = Arc<Mutex<State>>;

/// One request as `read_request` reads it: the method, the target, the headers and the body.
type Request = (String, String, Vec<(String, String)>, Vec<u8>);

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut buf = [0u8; 16384];
    let (head_end, length) = loop {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (end + 4, length);
        }
    };
    while data.len() < head_end + length {
        let n = stream.read(&mut buf).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&buf[..n]);
    }
    let head = String::from_utf8_lossy(&data[..head_end - 4]).to_string();
    let mut lines = head.lines();
    let first = lines.next()?;
    let mut parts = first.split(' ');
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    Some((
        method,
        target,
        headers,
        data[head_end..head_end + length].to_vec(),
    ))
}

fn reply(
    stream: &mut TcpStream,
    status: u16,
    headers: &str,
    body: &[u8],
    head_only: bool,
    length: usize,
) {
    let text = match status {
        200 => "OK",
        204 => "No Content",
        206 => "Partial Content",
        403 => "Forbidden",
        404 => "Not Found",
        412 => "Precondition Failed",
        503 => "Service Unavailable",
        _ => "Error",
    };
    let head = format!("HTTP/1.1 {status} {text}\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
}

fn handle(state: &Shared, mut stream: TcpStream, bucket: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Some((method, target, headers, body)) = read_request(&mut stream) else {
        return;
    };
    let path = target.split('?').next().unwrap_or("");
    // the bucket itself (a listing) is asked for without the last slash
    let Some(key) = (if path == format!("/{bucket}") { Some("") } else { path.strip_prefix(&format!("/{bucket}/")) }) else {
        return reply(
            &mut stream,
            404,
            "",
            b"<Error><Code>NoSuchBucket</Code></Error>",
            false,
            40,
        );
    };
    let auth = headers
        .iter()
        .find(|(k, _)| k == "authorization")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let access_key = auth
        .split("Credential=")
        .nth(1)
        .and_then(|c| c.split('/').next())
        .unwrap_or("")
        .to_string();
    let mut s = state.lock().unwrap();
    s.last_key = access_key;
    s.log.push(format!("{method} {key}"));
    let query = target.split_once('?').map_or("", |(_, q)| q);
    let part = |name: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(name)?.strip_prefix('='))
            .map(str::to_string)
    };
    let fresh = headers.iter().any(|(k, v)| k == "if-none-match" && v == "*");
    if s.add_only && !key.starts_with(".azlin/drop/") {
        return reply(&mut stream, 403, "", DENIED, method == "HEAD", DENIED.len());
    }
    let other = s.other_etag;
    if s.objects.contains_key(key) && fresh && matches!(method.as_str(), "PUT" | "POST") {
        return reply(&mut stream, 412, "", b"", false, 0);
    }
    if method == "POST" && query.starts_with("uploads") {
        s.made += 1;
        let id = format!("up-{}", s.made);
        s.uploads.insert(id.clone(), BTreeMap::new());
        let body = format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>");
        return reply(&mut stream, 200, "", body.as_bytes(), false, body.len());
    }
    if let Some(id) = part("uploadId") {
        match (method.as_str(), part("partNumber").and_then(|n| n.parse().ok())) {
            ("PUT", Some(number)) => {
                let head = etag(&body, other);
                s.uploads.entry(id).or_default().insert(number, body);
                return reply(&mut stream, 200, &head, b"", false, 0);
            }
            ("POST", None) => {
                let parts = s.uploads.remove(&id).unwrap_or_default();
                let named: Vec<(usize, String)> = parts.iter().map(|(n, b)| (*n, azul_storage::s3::object_etag(b))).collect();
                let whole = azul_storage::s3::multipart_etag(&named).unwrap_or_default();
                s.objects.insert(key.to_string(), parts.into_values().flatten().collect());
                let body = format!("<CompleteMultipartUploadResult><ETag>\"{whole}\"</ETag></CompleteMultipartUploadResult>");
                return reply(&mut stream, 200, "", body.as_bytes(), false, body.len());
            }
            _ => {
                s.uploads.remove(&id);
                return reply(&mut stream, 204, "", b"", false, 0);
            }
        }
    }
    if s.add_only && method != "PUT" {
        return reply(&mut stream, 403, "", DENIED, method == "HEAD", DENIED.len());
    }
    match method.as_str() {
        "PUT" => {
            if s.down {
                return reply(&mut stream, 503, "", b"", false, 0);
            }
            let head = etag(&body, other);
            s.objects.insert(key.to_string(), body);
            reply(
                &mut stream,
                200,
                &head,
                b"",
                false,
                0,
            );
        }
        "HEAD" => match s.objects.get(key) {
            Some(bytes) => reply(
                &mut stream,
                200,
                &etag(bytes, other),
                b"",
                true,
                bytes.len(),
            ),
            None => reply(&mut stream, 404, "", b"", true, 0),
        },
        "GET" => match s.objects.get(key) {
            Some(bytes) => {
                let range = headers
                    .iter()
                    .find(|(k, _)| k == "range")
                    .map(|(_, v)| v.clone());
                match range
                    .as_deref()
                    .and_then(|r| r.strip_prefix("bytes="))
                    .and_then(|r| r.split_once('-'))
                {
                    Some((from, to)) => {
                        let from: usize = from.parse().unwrap_or(0);
                        let to: usize = to.parse().unwrap_or(bytes.len() - 1).min(bytes.len() - 1);
                        let part = &bytes[from..=to];
                        let head = format!("Content-Range: bytes {from}-{to}/{}\r\n", bytes.len());
                        reply(&mut stream, 206, &head, part, false, part.len());
                    }
                    None => reply(&mut stream, 200, "", bytes, false, bytes.len()),
                }
            }
            None => reply(
                &mut stream,
                404,
                "",
                b"<Error><Code>NoSuchKey</Code></Error>",
                false,
                37,
            ),
        },
        "DELETE" => {
            s.objects.remove(key);
            reply(&mut stream, 204, "", b"", false, 0);
        }
        _ => reply(&mut stream, 404, "", b"", false, 0),
    }
}

/// Serves the bucket `bucket` for the rest of the test process. Returns the endpoint.
///
/// # Panics
///
/// When no loopback port can be bound.
#[must_use]
pub fn serve(bucket: &str) -> (String, Shared, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Shared::default();
    let shared = state.clone();
    let bucket = bucket.to_string();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            handle(&shared, stream, &bucket);
        }
    });
    (format!("http://{addr}"), state, addr)
}
