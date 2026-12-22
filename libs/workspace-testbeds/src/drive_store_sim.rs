//! The storage of a drive on the loopback: the S3 calls the apps and `azdrive` make, with keys that have
//! rights. Written from the S3 API reference and from the contract of the storage service's key route.
//!
//! What it takes seriously, because the tests are about it: every request is signed (SigV4), the hash of the
//! body is the signed one, a revoked key is refused at the next request, and a key does what its rights say and
//! nothing else. Where S3 is unkind, it is too: the right to write an object is the right to write over it,
//! unless the rights ask for the condition of the request ([`Allow::only_new`]); an object that is not there is
//! "refused" to a key that may read and not list; and the ETag of a bucket with SSE-KMS is no MD5
//! ([`DriveStore::set_other_etags`]). It keeps everything in memory.
//!
//! What it does not know: virtual-host addresses, presigned links, versions, quotas, chunked signatures.
//! Whether the real service answers the same is not proven here.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use azul_storage::{
    s3::{multipart_etag, object_etag},
    sigv4::{self, SigningParams},
};

/// The most bytes of a request.
const MAX_REQUEST: usize = 128 * 1024 * 1024;
/// The most objects one listing names.
const PAGE: usize = 1000;

/// What a key may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rights {
    /// Everything in the bucket.
    Full,
    /// Read and list everything.
    Read,
    /// Write objects under the prefix, only new ones: the policy the app hands out for Amazon S3.
    Add(String),
    /// Any mix, as a person may write it by hand.
    Mix(Vec<Allow>),
}

/// Rights under one prefix.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allow {
    pub prefix: String,
    pub write: bool,
    /// A write has to carry `If-None-Match`, so nothing is written over.
    pub only_new: bool,
    pub read: bool,
    pub list: bool,
    pub delete: bool,
}

impl Rights {
    fn list(&self) -> Vec<Allow> {
        let all = |write: bool| Allow { write, delete: write, read: true, list: true, ..Allow::default() };
        match self {
            Rights::Full => vec![all(true)],
            Rights::Read => vec![all(false)],
            Rights::Add(prefix) => vec![Allow { prefix: prefix.clone(), write: true, only_new: true, ..Allow::default() }],
            Rights::Mix(list) => list.clone(),
        }
    }
}

#[derive(Clone, Debug)]
struct Key {
    secret: String,
    rights: Rights,
}

#[derive(Debug, Default)]
struct Upload {
    key: String,
    parts: BTreeMap<usize, Vec<u8>>,
}

/// What the storage holds and saw.
#[derive(Debug, Default)]
struct State {
    keys: BTreeMap<String, Key>,
    objects: BTreeMap<String, Vec<u8>>,
    uploads: BTreeMap<String, Upload>,
    made: u64,
    /// `<access key> <method> <object> <status>` of every request.
    log: Vec<String>,
    down: bool,
    other_etags: bool,
    /// How long an answer takes.
    wait: Duration,
}

impl State {
    /// The ETag of an object with these bytes.
    fn tag(&self, bytes: &[u8]) -> String {
        self.named(object_etag(bytes))
    }

    fn named(&self, etag: String) -> String {
        if self.other_etags {
            etag.chars().rev().collect()
        } else {
            etag
        }
    }
}

/// The storage. Clones share it.
#[derive(Clone, Debug)]
pub struct DriveStore {
    bucket: String,
    state: Arc<Mutex<State>>,
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Reply {
    fn empty(status: u16) -> Reply {
        Reply { status, headers: String::new(), body: Vec::new() }
    }

    fn error(status: u16, code: &str) -> Reply {
        Reply { status, headers: "Content-Type: application/xml\r\n".to_string(), body: format!("<Error><Code>{code}</Code><Message>{code}</Message></Error>").into_bytes() }
    }

    fn xml(text: String) -> Reply {
        Reply { status: 200, headers: "Content-Type: application/xml\r\n".to_string(), body: text.into_bytes() }
    }
}

impl DriveStore {
    #[must_use]
    pub fn new(bucket: &str) -> DriveStore {
        DriveStore { bucket: bucket.to_string(), state: Arc::default() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes a key.
    pub fn add_key(&self, id: &str, secret: &str, rights: Rights) {
        self.lock().keys.insert(id.to_string(), Key { secret: secret.to_string(), rights });
    }

    /// Ends a key: the next request with it is refused.
    pub fn revoke_key(&self, id: &str) {
        self.lock().keys.remove(id);
    }

    /// Whether nothing answers.
    pub fn set_down(&self, down: bool) {
        self.lock().down = down;
    }

    /// How long the storage takes for each answer.
    pub fn set_slow(&self, wait: Duration) {
        self.lock().wait = wait;
    }

    /// The ETag of an answer says nothing about the bytes, as in a bucket with SSE-KMS.
    pub fn set_other_etags(&self, other: bool) {
        self.lock().other_etags = other;
    }

    /// The names of the objects under `prefix`.
    #[must_use]
    pub fn names(&self, prefix: &str) -> Vec<String> {
        self.lock().objects.keys().filter(|k| k.starts_with(prefix)).cloned().collect()
    }

    /// The bytes of an object.
    #[must_use]
    pub fn object(&self, name: &str) -> Option<Vec<u8>> {
        self.lock().objects.get(name).cloned()
    }

    /// Uploads in parts that were neither finished nor aborted.
    #[must_use]
    pub fn unfinished(&self) -> usize {
        self.lock().uploads.len()
    }

    /// What was asked: `<access key> <method> <object> <status>`.
    #[must_use]
    pub fn log(&self) -> Vec<String> {
        self.lock().log.clone()
    }

    /// Listens on `address` for the rest of the process. The endpoint.
    ///
    /// # Errors
    ///
    /// The address cannot be listened on.
    pub fn serve(&self, address: &str) -> std::io::Result<(String, SocketAddr)> {
        let listener = TcpListener::bind(address)?;
        let at = listener.local_addr()?;
        let store = self.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let store = store.clone();
                thread::spawn(move || store.answer(stream));
            }
        });
        Ok((format!("http://{at}"), at))
    }

    fn answer(&self, mut stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let Some(request) = read_request(&mut stream) else { return };
        let (down, wait) = {
            let state = self.lock();
            (state.down, state.wait)
        };
        if down {
            return;
        }
        thread::sleep(wait);
        let (key, reply) = self.handle(&request);
        self.lock().log.push(format!("{key} {} {} {}", request.method, request.path, reply.status));
        let head = format!("HTTP/1.1 {} -\r\nContent-Length: {}\r\nConnection: close\r\n{}\r\n", reply.status, reply.body.len(), reply.headers);
        let _ = stream.write_all(head.as_bytes());
        if request.method != "HEAD" {
            let _ = stream.write_all(&reply.body);
        }
    }

    /// The key that signed the request, when the signature and the hash of the body are right.
    fn signer(&self, request: &Request) -> Result<(String, Rights), Reply> {
        let header = |name: &str| request.headers.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str());
        let field = |name: &str| header("authorization").split([' ', ',']).find_map(|p| p.trim().strip_prefix(name)?.strip_prefix('=')).unwrap_or("").to_string();
        let credential = field("Credential");
        let scope: Vec<&str> = credential.split('/').collect();
        let [id, _day, region, service, "aws4_request"] = scope[..] else { return Err(Reply::error(403, "AccessDenied")) };
        let Some(key) = self.lock().keys.get(id).cloned() else { return Err(Reply::error(403, "InvalidAccessKeyId")) };
        let signed: Vec<(String, String)> = field("SignedHeaders").split(';').map(|name| (name.to_string(), header(name).to_string())).collect();
        let hash = header("x-amz-content-sha256");
        if hash != sigv4::sha256_hex(&request.body) {
            return Err(Reply::error(400, "XAmzContentSHA256Mismatch"));
        }
        if !signed.iter().any(|(k, _)| k == "host") || !signed.iter().any(|(k, _)| k == "x-amz-content-sha256") {
            return Err(Reply::error(403, "SignatureDoesNotMatch"));
        }
        let params = SigningParams { access_key_id: id, secret_access_key: &key.secret, region, service, amz_date: header("x-amz-date") };
        let ours = sigv4::sign(&params, &request.method, &request.path, &request.query, &signed, hash);
        if ours.signature != field("Signature") {
            return Err(Reply::error(403, "SignatureDoesNotMatch"));
        }
        Ok((id.to_string(), key.rights))
    }

    fn handle(&self, request: &Request) -> (String, Reply) {
        let (id, rights) = match self.signer(request) {
            Ok(found) => found,
            Err(reply) => return ("-".to_string(), reply),
        };
        (id, self.act(&rights, request))
    }

    fn act(&self, rights: &Rights, request: &Request) -> Reply {
        let denied = || Reply::error(403, "AccessDenied");
        let has = |name: &str| request.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let base = format!("/{}", self.bucket);
        let Some(rest) = request.path.strip_prefix(&base) else { return Reply::error(404, "NoSuchBucket") };
        let object = sigv4::uri_decode(rest.trim_start_matches('/')).unwrap_or_default();
        let rights = rights.list();
        let may = |what: fn(&Allow) -> bool, name: &str| rights.iter().any(|r| what(r) && name.starts_with(&r.prefix));
        let header = |name: &str| request.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        let (fresh, wanted) = (header("if-none-match").is_some(), header("if-match"));
        let parts = has("uploadId").is_some() || has("uploads").is_some();
        // beginning an upload and sending its parts make no object, so the condition is not asked of them
        let makes = !(parts && (request.method == "PUT" || has("uploads").is_some()));
        let may_write = rights.iter().any(|r| r.write && object.starts_with(&r.prefix) && (fresh || !makes || !r.only_new));
        let may_abort = may(|r| r.write, &object);
        let may_read = may(|r| r.read, &object);
        let full = may(|r| r.delete, "") && may(|r| r.write && !r.only_new, "");
        let mut state = self.lock();
        if object.is_empty() {
            return match request.method.as_str() {
                "GET" if may(|r| r.list, &has("prefix").unwrap_or_default()) => list(&state, &self.bucket, &has("prefix").unwrap_or_default(), &has("delimiter").unwrap_or_default(), &has("continuation-token").or(has("start-after")).unwrap_or_default()),
                "POST" if full && has("delete").is_some() => {
                    let text = String::from_utf8_lossy(&request.body).into_owned();
                    let mut done = String::from("<DeleteResult>");
                    for part in text.split("<Key>").skip(1) {
                        let name = part.split("</Key>").next().unwrap_or("").replace("&amp;", "&");
                        state.objects.remove(&name);
                        done.push_str(&format!("<Deleted><Key>{}</Key></Deleted>", escape(&name)));
                    }
                    done.push_str("</DeleteResult>");
                    Reply::xml(done)
                }
                _ => denied(),
            };
        }
        let there = state.objects.get(&object).map(|b| state.tag(b));
        // an object is written over unless the request itself forbids it
        let conflict = (fresh && there.is_some()) || wanted.is_some_and(|w| there.as_deref() != Some(w.trim_matches('"')));
        let upload = has("uploadId");
        match (request.method.as_str(), upload) {
            ("POST", None) if has("uploads").is_some() => {
                if !may_write {
                    return denied();
                }
                state.made += 1;
                let id = format!("upload-{}", state.made);
                state.uploads.insert(id.clone(), Upload { key: object.clone(), parts: BTreeMap::new() });
                Reply::xml(format!("<InitiateMultipartUploadResult><Bucket>{}</Bucket><Key>{}</Key><UploadId>{id}</UploadId></InitiateMultipartUploadResult>", self.bucket, escape(&object)))
            }
            (method, Some(id)) => {
                let may_step = if method == "DELETE" { may_abort } else { may_write };
                if !may_step || state.uploads.get(&id).is_none_or(|u| u.key != object) {
                    return if may_step { Reply::error(404, "NoSuchUpload") } else { denied() };
                }
                match method {
                    "PUT" => {
                        let Some(number) = has("partNumber").and_then(|n| n.parse().ok()) else { return Reply::error(400, "InvalidArgument") };
                        let tag = state.tag(&request.body);
                        if let Some(upload) = state.uploads.get_mut(&id) {
                            upload.parts.insert(number, request.body.clone());
                        }
                        Reply { status: 200, headers: format!("ETag: \"{tag}\"\r\n"), body: Vec::new() }
                    }
                    "POST" if conflict => Reply::error(412, "PreconditionFailed"),
                    "POST" => {
                        let upload = state.uploads.remove(&id).unwrap_or_default();
                        let named: Vec<(usize, String)> = upload.parts.iter().map(|(n, b)| (*n, object_etag(b))).collect();
                        let tag = state.named(multipart_etag(&named).unwrap_or_default());
                        state.objects.insert(object, upload.parts.into_values().flatten().collect());
                        Reply::xml(format!("<CompleteMultipartUploadResult><ETag>\"{tag}\"</ETag></CompleteMultipartUploadResult>"))
                    }
                    "DELETE" => {
                        state.uploads.remove(&id);
                        Reply::empty(204)
                    }
                    _ => denied(),
                }
            }
            ("PUT", None) if !may_write || header("x-amz-copy-source").is_some() => denied(),
            ("PUT", None) if conflict => Reply::error(412, "PreconditionFailed"),
            ("PUT", None) => {
                let tag = state.tag(&request.body);
                state.objects.insert(object, request.body.clone());
                Reply { status: 200, headers: format!("ETag: \"{tag}\"\r\n"), body: Vec::new() }
            }
            ("GET" | "HEAD", None) if !may_read => denied(),
            ("GET" | "HEAD", None) => {
                let Some(bytes) = state.objects.get(&object) else {
                    // S3 does not tell a key that may not list whether there is such an object
                    return if may(|r| r.list, &object) { Reply::error(404, "NoSuchKey") } else { denied() };
                };
                let tag = format!("ETag: \"{}\"\r\n", state.tag(bytes));
                match header("range").and_then(|r| range_of(&r, bytes.len())) {
                    Some((from, to)) => Reply { status: 206, headers: format!("{tag}Content-Range: bytes {from}-{to}/{}\r\n", bytes.len()), body: bytes[from..=to].to_vec() },
                    None => Reply { status: 200, headers: tag, body: bytes.clone() },
                }
            }
            ("DELETE", None) if may(|r| r.delete, &object) => {
                state.objects.remove(&object);
                Reply::empty(204)
            }
            _ => denied(),
        }
    }
}

fn range_of(text: &str, len: usize) -> Option<(usize, usize)> {
    let (from, to) = text.strip_prefix("bytes=")?.split_once('-')?;
    let from: usize = from.parse().ok()?;
    let to = to.parse().unwrap_or(usize::MAX).min(len.checked_sub(1)?);
    (from <= to).then_some((from, to))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn list(state: &State, bucket: &str, prefix: &str, delimiter: &str, after: &str) -> Reply {
    let mut objects = String::new();
    let mut folders: Vec<String> = Vec::new();
    let mut last = String::new();
    let mut count = 0;
    let mut more = false;
    for (name, bytes) in state.objects.range(after.to_string()..).filter(|(n, _)| n.starts_with(prefix) && n.as_str() > after) {
        if count >= PAGE {
            more = true;
            break;
        }
        if let Some(at) = (!delimiter.is_empty()).then(|| name[prefix.len()..].find(delimiter)).flatten() {
            let folder = name[..prefix.len() + at + delimiter.len()].to_string();
            if folders.last() != Some(&folder) {
                folders.push(folder);
                count += 1;
            }
        } else {
            objects.push_str(&format!("<Contents><Key>{}</Key><Size>{}</Size><LastModified>2026-12-21T00:00:00.000Z</LastModified><ETag>\"{}\"</ETag></Contents>", escape(name), bytes.len(), state.tag(bytes)));
            count += 1;
        }
        last.clone_from(name);
    }
    let folders: String = folders.iter().map(|f| format!("<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>", escape(f))).collect();
    let next = if more { format!("<NextContinuationToken>{}</NextContinuationToken>", escape(&last)) } else { String::new() };
    Reply::xml(format!("<ListBucketResult><Name>{bucket}</Name><Prefix>{}</Prefix><KeyCount>{count}</KeyCount><MaxKeys>{PAGE}</MaxKeys><IsTruncated>{more}</IsTruncated>{next}{objects}{folders}</ListBucketResult>", escape(prefix)))
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut data = Vec::new();
    let mut buffer = [0u8; 65536];
    let head_end = loop {
        let n = stream.read(&mut buffer).ok().filter(|n| *n > 0)?;
        data.extend_from_slice(&buffer[..n]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        if data.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
    let length: usize = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if length > MAX_REQUEST {
        return None;
    }
    let mut body = data.split_off(head_end + 4);
    while body.len() < length {
        let n = stream.read(&mut buffer).ok().filter(|n| *n > 0)?;
        body.extend_from_slice(&buffer[..n]);
    }
    body.truncate(length);
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .filter_map(|(k, v)| Some((sigv4::uri_decode(k)?, sigv4::uri_decode(v)?)))
        .collect();
    Some(Request { method, path: path.to_string(), query, headers, body })
}
