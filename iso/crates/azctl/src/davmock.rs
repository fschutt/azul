//! The off-site target's stand-in for the local stack: a small WebDAV server as RFC 4918 has it
//! (class 1: OPTIONS with its DAV header, PUT, GET with a byte range, HEAD, DELETE, MKCOL, MOVE,
//! PROPFIND at depth 0 and 1), keeping the files under its root. The stage-0 node copies its data
//! here as it copies it to a provider in production. It answers as strictly as the RFC lets a
//! server: a PUT or MKCOL whose parent collection is missing is 409, a PROPFIND at Depth: infinity
//! (or without a Depth, which the RFC reads as infinity) is refused with 403
//! propfind-finite-depth, as many servers do, and a full quota is 507.
//!
//! A second port takes the faults the storage tests inject:
//! - `POST /_fault {"latency_ms": 3000}`: every request waits that long first;
//! - `POST /_fault {"status": 503}`: every request is answered with that status (507: full);
//! - `POST /_fault {"full_after_bytes": N}`: PUTs past N more bytes are answered 507;
//! - `POST /_fault {"drop_puts": N}`: every Nth PUT is answered as stored and is not (a lying or
//!   failing provider); the stats list them as `dropped`;
//! - `POST /_fault {"slow_get": {"suffix": "-0a1b.obj", "ms": 6000}}`: a GET of a path ending so
//!   waits that long, counted as `slow_gets` once it started (a test acts while it is in flight);
//! - `POST /_fault {}`: healthy again;
//! - `POST /_damage {"path": "/a/b", "mode": "delete" | "flip"}` or `{"suffix": ".obj", "nth": K,
//!   "mode": ...}`: a stored file lost or rotted at the provider after the copier wrote it;
//!   `"mode": "find"` names the file and changes nothing (to damage a file beside it);
//! - `GET /_stats`: requests by method, files, bytes stored, the faults.
//!
//! It runs on a thread of the stack's mock host (`azctl mock-host`, `crate::mocks`).

/// The suffix of a PUT's body while it is written, renamed into place whole.
const STAGING: &str = ".davmock-staging";
use std::collections::BTreeMap;
use std::path::{Component as PathPart, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{json, Value};

/// The largest request body it takes: a pack of the off-site copy stays far below it.
const MAX_BODY: usize = 1 << 30;

/// One answer: its status, its headers and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    fn new(status: u16, body: &[u8], kind: &str) -> Reply {
        Reply {
            status,
            headers: vec![("content-type".to_string(), kind.to_string())],
            body: body.to_vec(),
        }
    }

    fn text(status: u16, body: &str) -> Reply {
        Reply::new(status, body.as_bytes(), "text/plain")
    }

    fn json(status: u16, v: &Value) -> Reply {
        Reply::new(status, v.to_string().as_bytes(), "application/json")
    }

    fn with(mut self, name: &str, value: impl Into<String>) -> Reply {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

/// The faults the tests set and what the server counted.
#[derive(Debug, Default)]
struct Faults {
    latency_ms: u64,
    status: Option<u16>,
    /// The bytes PUTs may still store before they are answered 507.
    full_after: Option<u64>,
    /// Every this many PUTs one is acknowledged and not stored.
    drop_puts: Option<u64>,
    puts: u64,
    /// The paths of the PUTs acknowledged and not stored.
    dropped: Vec<String>,
    /// GETs of a path with this suffix wait this many ms (after `latency_ms`).
    slow_get: Option<(String, u64)>,
    /// The slow GETs that started.
    slow_gets: u64,
    /// Requests by method.
    counts: BTreeMap<String, u64>,
}

/// The WebDAV stand-in: its root, its user and its faults.
pub struct Dav {
    root: PathBuf,
    /// `user:password` every WebDAV request must bring (Basic); none: anyone.
    auth: Option<String>,
    /// `user:password` of a second login, which can read and not write; none: there is only the first.
    reader: Option<String>,
    faults: Mutex<Faults>,
}

/// The methods that change something in the copy.
const WRITES: [&str; 4] = ["PUT", "DELETE", "MKCOL", "MOVE"];

/// `text` with its `%XX` escapes decoded (a broken one stays as it is).
fn percent_decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path of a request target: an absolute URL's path, a path as it is; its query and
/// fragment dropped, its escapes decoded.
fn url_path(target: &str) -> String {
    let rest = target
        .split_once("://")
        .map(|(_, r)| r.find('/').map_or("/", |at| &r[at..]))
        .unwrap_or(target);
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    percent_decode(path)
}

/// The time as HTTP writes it (`Sun, 06 Nov 1994 08:49:37 GMT`).
fn http_date(secs: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs.div_euclid(86_400);
    let s = secs.rem_euclid(86_400);
    let (y, m, d) = azlin_proto::time::civil_from_days(days);
    let weekday = DAYS
        .get(usize::try_from(days.rem_euclid(7)).unwrap_or(0))
        .copied()
        .unwrap_or("Thu");
    let month = MONTHS
        .get(usize::try_from(m.saturating_sub(1)).unwrap_or(0))
        .copied()
        .unwrap_or("Jan");
    format!(
        "{weekday}, {d:02} {month} {y} {:02}:{:02}:{:02} GMT",
        s / 3600,
        (s % 3600) / 60,
        s % 60
    )
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Every file under `dir`, sorted by its path.
#[expect(
    clippy::disallowed_methods,
    reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
)]
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// `(start, end inclusive)` of a `bytes=a-b`, `bytes=a-` or `bytes=-n` range of a file of `size`;
/// `Ok(None)` without one; `Err` for one that cannot be served.
fn parse_range(header: Option<&str>, size: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(h) = header else {
        return Ok(None);
    };
    let spec = h
        .strip_prefix("bytes=")
        .filter(|s| !s.contains(','))
        .ok_or(())?;
    let (first, last) = spec.split_once('-').ok_or(())?;
    if first.is_empty() {
        let n: u64 = last.parse().map_err(|_| ())?;
        if n == 0 || size == 0 {
            return Err(());
        }
        return Ok(Some((size.saturating_sub(n), size - 1)));
    }
    let start: u64 = first.parse().map_err(|_| ())?;
    let end: u64 = if last.is_empty() {
        size.saturating_sub(1)
    } else {
        last.parse().map_err(|_| ())?
    };
    if start >= size || end < start {
        return Err(());
    }
    Ok(Some((start, end.min(size - 1))))
}

impl Dav {
    /// The stand-in keeping its files under `root` (made when it is not there); `auth`:
    /// `user:password` every WebDAV request must bring.
    ///
    /// # Errors
    /// The root cannot be made.
    pub fn new(root: &Path, auth: Option<&str>) -> std::io::Result<Dav> {
        std::fs::create_dir_all(root)?;
        Ok(Dav {
            root: root.to_path_buf(),
            auth: auth.map(String::from),
            reader: None,
            faults: Mutex::new(Faults::default()),
        })
    }

    /// The same stand-in with a second login (`user:password`) that can read and not write: the one that stands in a recovery kit.
    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn with_reader(mut self, login: &str) -> Dav {
        self.reader = Some(login.to_string());
        self
    }

    fn faults(&self) -> std::sync::MutexGuard<'_, Faults> {
        self.faults.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The file a request target names inside the root; none for one that leaves it.
    fn local(&self, target: &str) -> Option<PathBuf> {
        let path = url_path(target);
        let mut parts: Vec<String> = Vec::new();
        for p in Path::new(path.trim_start_matches('/')).components() {
            match p {
                PathPart::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
                PathPart::ParentDir => {
                    parts.pop()?;
                }
                PathPart::CurDir | PathPart::RootDir | PathPart::Prefix(_) => {}
            }
        }
        Some(parts.iter().fold(self.root.clone(), |p, n| p.join(n)))
    }

    /// `path` as the clients name it (`/a/b`), from the root.
    fn href(&self, path: &Path) -> String {
        let rel = path.strip_prefix(&self.root).unwrap_or(path);
        let parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        format!("/{}", parts.join("/"))
    }

    /// The auth and the injected faults: none when the request goes on, else its answer.
    fn gate(&self, method: &str, headers: &[(String, String)]) -> Option<Reply> {
        let (latency, status) = {
            let mut f = self.faults();
            *f.counts.entry(method.to_string()).or_insert(0) += 1;
            (f.latency_ms, f.status)
        };
        if latency > 0 {
            std::thread::sleep(Duration::from_millis(latency));
        }
        let brought = header(headers, "authorization");
        let is = |login: &str| {
            let want = format!("Basic {}", azlin_proto::b64(login.as_bytes()));
            brought == Some(want.as_str())
        };
        if self.reader.as_deref().is_some_and(is) {
            if WRITES.contains(&method) {
                return Some(Reply::text(403, "this login can only read\n"));
            }
        } else if let Some(a) = &self.auth {
            if !is(a) {
                return Some(
                    Reply::text(401, "unauthorized\n")
                        .with("www-authenticate", "Basic realm=\"mockdav\""),
                );
            }
        }
        status
            .filter(|s| *s != 0)
            .map(|s| Reply::text(s, "injected fault\n"))
    }

    /// The answer to one WebDAV request; `headers` by their names in lowercase.
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    pub fn handle(
        &self,
        method: &str,
        target: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Reply {
        if let Some(r) = self.gate(method, headers) {
            return r;
        }
        if method == "GET" {
            self.slow_get(target);
        }
        match method {
            "OPTIONS" => Reply::text(200, "").with("dav", "1, 2").with(
                "allow",
                "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, PROPFIND, MOVE",
            ),
            "PUT" => self.put(target, body),
            "GET" => self.get(target, headers),
            "HEAD" => match self.local(target).filter(|p| p.is_file()) {
                Some(p) => {
                    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    Reply::text(200, "").with("content-length", size.to_string())
                }
                None => Reply::text(404, ""),
            },
            "DELETE" => self.delete(target),
            "MKCOL" => self.mkcol(target, body),
            "MOVE" => self.move_to(target, header(headers, "destination").unwrap_or_default()),
            "PROPFIND" => self.propfind(target, header(headers, "depth")),
            _ => Reply::text(501, "not implemented\n"),
        }
    }

    /// Holds a GET of a path the `slow_get` fault names, counted before it waits.
    fn slow_get(&self, target: &str) {
        let wait = {
            let mut f = self.faults();
            match &f.slow_get {
                Some((suffix, ms)) if url_path(target).ends_with(suffix.as_str()) => {
                    let ms = *ms;
                    f.slow_gets += 1;
                    Some(ms)
                }
                _ => None,
            }
        };
        if let Some(ms) = wait {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn put(&self, target: &str, body: &[u8]) -> Reply {
        let Some(path) = self.local(target).filter(|p| *p != self.root) else {
            return Reply::text(403, "outside the root\n");
        };
        let len = u64::try_from(body.len()).unwrap_or(u64::MAX);
        {
            let mut f = self.faults();
            if let Some(left) = f.full_after {
                if len > left {
                    return Reply::text(507, "insufficient storage\n");
                }
                f.full_after = Some(left - len);
            }
        }
        if !path.parent().is_some_and(Path::is_dir) {
            // the collection is made first (MKCOL), as WebDAV says
            return Reply::text(409, "no such collection\n");
        }
        let existed = path.exists();
        let done = if existed { 204 } else { 201 };
        let dropped = {
            let mut f = self.faults();
            match f.drop_puts {
                Some(every) if every > 0 => {
                    f.puts += 1;
                    let drop = f.puts.is_multiple_of(every);
                    if drop {
                        f.dropped.push(url_path(target));
                    }
                    drop
                }
                _ => false,
            }
        };
        if dropped {
            return Reply::text(done, "");
        }
        // its own staging name: a client's `<name>.part` upload is a file like any other
        let part = PathBuf::from(format!("{}{STAGING}", path.display()));
        let written = std::fs::write(&part, body).and_then(|()| std::fs::rename(&part, &path));
        match written {
            Ok(()) => Reply::text(done, ""),
            Err(e) => Reply::text(500, &format!("{e}\n")),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn get(&self, target: &str, headers: &[(String, String)]) -> Reply {
        let Some(path) = self.local(target).filter(|p| p.is_file()) else {
            return Reply::text(404, "not found\n");
        };
        let Ok(data) = std::fs::read(&path) else {
            return Reply::text(404, "not found\n");
        };
        let size = u64::try_from(data.len()).unwrap_or(u64::MAX);
        match parse_range(header(headers, "range"), size) {
            Err(()) => Reply::text(416, "range not satisfiable\n")
                .with("content-range", format!("bytes */{size}")),
            Ok(None) => Reply::new(200, &data, "application/octet-stream"),
            Ok(Some((start, end))) => {
                let (s, e) = (
                    usize::try_from(start).unwrap_or(usize::MAX),
                    usize::try_from(end).unwrap_or(usize::MAX),
                );
                let part = data.get(s..=e).unwrap_or_default();
                Reply::new(206, part, "application/octet-stream")
                    .with("content-range", format!("bytes {start}-{end}/{size}"))
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn delete(&self, target: &str) -> Reply {
        let Some(path) = self.local(target).filter(|p| *p != self.root && p.exists()) else {
            return Reply::text(404, "not found\n");
        };
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        match gone {
            Ok(()) => Reply::text(204, ""),
            Err(e) => Reply::text(500, &format!("{e}\n")),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn mkcol(&self, target: &str, body: &[u8]) -> Reply {
        if !body.is_empty() {
            // RFC 4918 9.3: a MKCOL body this server does not understand
            return Reply::text(415, "no MKCOL body\n");
        }
        let Some(path) = self.local(target).filter(|p| !p.exists()) else {
            return Reply::text(405, "exists\n");
        };
        if !path.parent().is_some_and(Path::is_dir) {
            return Reply::text(409, "no parent collection\n");
        }
        match std::fs::create_dir(&path) {
            Ok(()) => Reply::text(201, ""),
            Err(e) => Reply::text(500, &format!("{e}\n")),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn move_to(&self, target: &str, destination: &str) -> Reply {
        let (Some(src), Some(dst)) = (self.local(target), self.local(destination)) else {
            return Reply::text(404, "not found\n");
        };
        if !src.exists() || destination.is_empty() {
            return Reply::text(404, "not found\n");
        }
        if !dst.parent().is_some_and(Path::is_dir) {
            return Reply::text(409, "no parent collection\n");
        }
        let existed = dst.exists();
        match std::fs::rename(&src, &dst) {
            Ok(()) => Reply::text(if existed { 204 } else { 201 }, ""),
            Err(e) => Reply::text(500, &format!("{e}\n")),
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn propfind(&self, target: &str, depth: Option<&str>) -> Reply {
        let Some(path) = self.local(target).filter(|p| p.exists()) else {
            return Reply::text(404, "not found\n");
        };
        // RFC 4918 9.1: no Depth is Depth: infinity, which this server refuses as many do
        let depth = depth.unwrap_or("infinity").trim().to_ascii_lowercase();
        if depth != "0" && depth != "1" {
            let doc = r#"<?xml version="1.0" encoding="utf-8"?><d:error xmlns:d="DAV:"><d:propfind-finite-depth/></d:error>"#;
            return Reply::new(403, doc.as_bytes(), "application/xml; charset=utf-8");
        }
        let mut entries = vec![path.clone()];
        if path.is_dir() && depth == "1" {
            let mut children: Vec<PathBuf> = std::fs::read_dir(&path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| !p.to_string_lossy().ends_with(STAGING))
                .collect();
            children.sort();
            entries.extend(children);
        }
        let mut doc =
            String::from(r#"<?xml version="1.0" encoding="utf-8"?><d:multistatus xmlns:d="DAV:">"#);
        for e in entries {
            let is_dir = e.is_dir();
            let mut href = self.href(&e);
            if is_dir && !href.ends_with('/') {
                href.push('/');
            }
            let meta = std::fs::metadata(&e).ok();
            let size = if is_dir {
                0
            } else {
                meta.as_ref().map_or(0, std::fs::Metadata::len)
            };
            let mtime = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
            let kind = if is_dir {
                "<d:resourcetype><d:collection/></d:resourcetype>"
            } else {
                "<d:resourcetype/>"
            };
            doc.push_str(&format!(
                "<d:response><d:href>{}</d:href><d:propstat><d:prop>{kind}<d:getcontentlength>{size}</d:getcontentlength><d:getlastmodified>{}</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>",
                xml_escape(&href),
                http_date(mtime)
            ));
        }
        doc.push_str("</d:multistatus>");
        Reply::new(207, doc.as_bytes(), "application/xml; charset=utf-8")
    }

    /// The counters, the stored files and the faults.
    fn stats(&self) -> Value {
        let files = files_under(&self.root);
        let bytes: u64 = files
            .iter()
            .filter_map(|f| std::fs::metadata(f).ok())
            .map(|m| m.len())
            .sum();
        let f = self.faults();
        json!({
            "requests": f.counts,
            "files": files.len(),
            "bytes": bytes,
            "faults": {
                "latency_ms": f.latency_ms,
                "status": f.status,
                "full_after_bytes": f.full_after,
                "drop_puts": f.drop_puts,
                "slow_get": f.slow_get.as_ref().map(|(s, ms)| json!({"suffix": s, "ms": ms})),
            },
            "dropped": f.dropped,
            "slow_gets": f.slow_gets,
        })
    }

    fn fault(&self, v: &Value) {
        let mut f = self.faults();
        f.latency_ms = v.get("latency_ms").and_then(Value::as_u64).unwrap_or(0);
        f.status = v
            .get("status")
            .and_then(Value::as_u64)
            .and_then(|s| u16::try_from(s).ok());
        f.full_after = v.get("full_after_bytes").and_then(Value::as_u64);
        f.drop_puts = v
            .get("drop_puts")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0);
        f.slow_get = v.get("slow_get").and_then(|s| {
            let suffix = s.get("suffix").and_then(Value::as_str)?;
            let ms = s.get("ms").and_then(Value::as_u64)?;
            Some((suffix.to_string(), ms))
        });
        f.slow_gets = 0;
        f.puts = 0;
    }

    /// Deletes or flips a byte of stored files, or only finds them: the paths of those it touched.
    #[expect(
        clippy::disallowed_methods,
        reason = "ARCH30-3 C a stand-in for the off-site WebDAV target of the local stack, under its own root: a stat that fails answers as a missing file (404/409) and touches nothing else"
    )]
    fn damage(&self, v: &Value) -> Vec<String> {
        let targets: Vec<PathBuf> = match v.get("path").and_then(Value::as_str) {
            Some(p) => self.local(p).into_iter().collect(),
            None => {
                let suffix = v.get("suffix").and_then(Value::as_str).unwrap_or_default();
                let nth = v
                    .get("nth")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .unwrap_or(0);
                files_under(&self.root)
                    .into_iter()
                    .filter(|f| {
                        let name = f.to_string_lossy();
                        name.ends_with(suffix) && !name.ends_with(STAGING)
                    })
                    .skip(nth)
                    .take(1)
                    .collect()
            }
        };
        let mode = v.get("mode").and_then(Value::as_str).unwrap_or("flip");
        let _held = self.faults();
        let mut done = Vec::new();
        for path in targets.into_iter().filter(|p| p.is_file()) {
            let changed = if mode == "find" {
                // named, not changed: a test damages a file beside it (its sidecar)
                Ok(())
            } else if mode != "delete" {
                std::fs::read(&path).and_then(|mut data| {
                    let mid = data.len() / 2;
                    if let Some(b) = data.get_mut(mid) {
                        *b ^= 0x01;
                    }
                    std::fs::write(&path, data)
                })
            } else {
                std::fs::remove_file(&path)
            };
            if changed.is_ok() {
                done.push(self.href(&path));
            }
        }
        done
    }

    /// The answer to one request of the admin port.
    pub fn admin(&self, method: &str, path: &str, body: &[u8]) -> Reply {
        match (method, path) {
            ("POST", "/_fault" | "/_damage") => {
                let text = if body.is_empty() { &b"{}"[..] } else { body };
                let Ok(v) = serde_json::from_slice::<Value>(text) else {
                    return Reply::json(400, &json!({ "error": "not JSON" }));
                };
                if path == "/_damage" {
                    return Reply::json(200, &json!({ "damaged": self.damage(&v) }));
                }
                self.fault(&v);
                Reply::json(200, &self.stats())
            }
            ("GET", "/_stats") => Reply::json(200, &self.stats()),
            _ => Reply::json(404, &json!({})),
        }
    }
}

/// The value of the header `name` (lowercase).
fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// Which of the two ports a connection came in on.
#[derive(Clone, Copy)]
enum Port {
    Dav,
    Admin,
}

/// Serves `dav` on `listen` and its admin on `admin` until the process ends.
///
/// # Errors
/// A port that cannot be bound.
pub async fn serve(dav: Arc<Dav>, listen: &str, admin: &str) -> anyhow::Result<()> {
    crate::this_computer_only("the WebDAV stand-in", listen)?;
    crate::this_computer_only("the WebDAV stand-in's admin", admin)?;
    let dav_listener = tokio::net::TcpListener::bind(listen)
        .await
        .map_err(|e| anyhow::anyhow!("the WebDAV stand-in: {listen}: {e}"))?;
    let admin_listener = tokio::net::TcpListener::bind(admin)
        .await
        .map_err(|e| anyhow::anyhow!("the WebDAV stand-in's admin: {admin}: {e}"))?;
    log::info!("the off-site WebDAV stand-in on http://{listen}, its faults on http://{admin}");
    let admin_dav = dav.clone();
    tokio::spawn(async move {
        if let Err(e) = accept(admin_listener, admin_dav, Port::Admin).await {
            log::error!("the WebDAV stand-in's admin: {e}");
        }
    });
    accept(dav_listener, dav, Port::Dav).await
}

/// Serves `dav` (without its admin port) on a listener bound already: a test's stand-in on a
/// free port.
///
/// # Errors
/// The listener fails.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn serve_listener(
    dav: Arc<Dav>,
    listener: tokio::net::TcpListener,
) -> anyhow::Result<()> {
    accept(listener, dav, Port::Dav).await
}

async fn accept(
    listener: tokio::net::TcpListener,
    dav: Arc<Dav>,
    port: Port,
) -> anyhow::Result<()> {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::body::Incoming;
    use hyper::{Request, Response};

    loop {
        let (stream, _) = listener.accept().await?;
        let dav = dav.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let dav = dav.clone();
                async move {
                    let method = req.method().to_string();
                    let target = req
                        .uri()
                        .path_and_query()
                        .map(|p| p.as_str().to_string())
                        .unwrap_or_default();
                    let headers: Vec<(String, String)> = req
                        .headers()
                        .iter()
                        .filter_map(|(k, v)| {
                            v.to_str()
                                .ok()
                                .map(|v| (k.as_str().to_string(), v.to_string()))
                        })
                        .collect();
                    let body = http_body_util::Limited::new(req.into_body(), MAX_BODY)
                        .collect()
                        .await
                        .map(|b| b.to_bytes().to_vec());
                    let reply = match body {
                        Ok(b) => tokio::task::spawn_blocking(move || match port {
                            Port::Dav => dav.handle(&method, &target, &headers, &b),
                            Port::Admin => dav.admin(&method, &target, &b),
                        })
                        .await
                        .unwrap_or_else(|e| Reply::text(500, &format!("{e}\n"))),
                        Err(_) => Reply::text(413, "too large\n"),
                    };
                    let mut b = Response::builder().status(reply.status);
                    for (k, v) in &reply.headers {
                        b = b.header(k, v);
                    }
                    let answer = b
                        .body(Full::new(Bytes::from(reply.body)))
                        .unwrap_or_else(|_| {
                            let mut r =
                                Response::new(Full::new(Bytes::from_static(b"internal error")));
                            *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
                            r
                        });
                    Ok::<_, std::convert::Infallible>(answer)
                }
            });
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await
            {
                log::debug!("the WebDAV stand-in: {e}");
            }
        });
    }
}

#[cfg(test)]
#[path = "davmock_tests.rs"]
mod tests;
