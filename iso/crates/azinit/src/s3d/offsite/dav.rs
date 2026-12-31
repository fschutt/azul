//! The target of the off-site copy, spoken to directly: any server that speaks WebDAV.
//!
//! Whoever has a [`Dav`] has the login of the target. On a server that is the program beside the store
//! ([`super::program`]); azctl and the local test cluster have it themselves.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::units::{deadline_for, ByteSize, Secs, Throughput};
use bytes::{Bytes, BytesMut};
use futures::{Stream, StreamExt};
use serde::{Deserialize, Serialize};

use super::BodyStream;
use crate::s3d::NodeError;

/// Time limit of a small request (a sidecar, a listing, a delete), and the round trips around a
/// small transfer's bytes.
pub(super) const SMALL: Secs = Secs::new(30);
/// The slowest rate a transfer's outer time limit allows for, either way (a link this slow takes
/// a day for 5 GB): a transfer is given up long before, once no byte moved for
/// [`TRANSFER_IDLE`]. Downloads allowed for 5 MB/s (K8-3): on 100 Mbit/s shared by the restore's
/// [`super::RESTORE_PARALLEL`] downloads, every object over about 136 MB failed at every restore; the
/// Turso export went up in one 30 s limit whatever its size (K8-15).
pub(super) const SLOWEST_RATE: Throughput = Throughput::kib_per_sec(64);
/// The time around a long transfer's bytes: the target's answer after the last byte.
pub(super) const TRANSFER_SLACK: Secs = Secs::mins(10);
/// How long a transfer may move no byte before it is given up (R17, K8-3): a slow link copies
/// on, a dead one does not hold the copier or the restore.
pub(super) const TRANSFER_IDLE: Duration = Duration::from_secs(120);
/// How often an upload looks whether its bytes still move.
const TRANSFER_TICK: Duration = Duration::from_secs(5);

/// The client's time limits, the constants above divided by `div`: 1 in service. A test divides
/// them (F4 of TESTROUND28) to run a slow and a stalled transfer through the client's own calls on
/// a real clock at milliseconds: on a paused clock a loopback socket races tokio's auto-advance,
/// which fired the client's request timeout while the target's bytes were on their way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub(super) div: u32,
}

impl Limits {
    pub(super) const SERVICE: Limits = Limits { div: 1 };

    pub(super) fn of(self, limit: Secs) -> Duration {
        limit.to_duration() / self.div
    }

    pub(super) fn idle(self) -> Duration {
        TRANSFER_IDLE / self.div
    }

    fn tick(self) -> Duration {
        TRANSFER_TICK / self.div
    }
}

/// A span in seconds as an error says it: `120 s`, or `1.2 s` under divided [`Limits`].
pub(super) fn secs_text(d: Duration) -> String {
    format!("{} s", d.as_secs_f64())
}

/// The largest PROPFIND answer read: one directory level of the copy.
pub(super) const LISTING_MAX: ByteSize = ByteSize::mib(64);

/// A WebDAV error: the request failed or the server answered with an unexpected status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum DavError {
    #[error("{0}")]
    Http(String),
    #[error("{op} {path}: status {status}")]
    Status { op: Op, path: String, status: u16 },
    #[error("{0} is longer than {len} bytes", len = .1.get())]
    TooLarge(String, ByteSize),
    /// 507 Insufficient Storage: the target's quota is used up.
    #[error("{op} {path}: the target is full (507 Insufficient Storage): free space there or raise its quota")]
    Full { op: Op, path: String },
    /// The target is not a WebDAV server the copy can use.
    #[error("the off-site target {0}")]
    Unusable(String),
    /// A sealed file of the copy did not open because of the configuration (M28): node.toml's
    /// `[offsite]` has no key, or another than the file was sealed under.
    #[error("{0}")]
    Sealed(String),
    /// A sealed file of the copy is damaged: cut short, changed, or put in another file's place.
    #[error("{0}")]
    Damaged(String),
    /// As many files left the copy lately as may: this one leaves it later.
    #[error("{0}")]
    Later(String),
}

/// What the client asks a WebDAV server to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Op {
    Options,
    Propfind,
    Mkcol,
    Put,
    Get,
    Head,
    Move,
    Delete,
}

impl Op {
    /// The method of the request.
    const fn word(self) -> &'static str {
        match self {
            Op::Options => "OPTIONS",
            Op::Propfind => "PROPFIND",
            Op::Mkcol => "MKCOL",
            Op::Put => "PUT",
            Op::Get => "GET",
            Op::Head => "HEAD",
            Op::Move => "MOVE",
            Op::Delete => "DELETE",
        }
    }
}

impl std::fmt::Display for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.word())
    }
}

/// What a move does when a file has the new name already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    /// It takes the place of that file.
    Replace,
    /// It changes nothing.
    Keep,
}

/// What became of a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    Done,
    /// A file has the name, and [`Over::Keep`] was asked for. A server that does not know this part of
    /// the standard replaces the file and answers [`Moved::Done`].
    NameTaken,
}

/// What became of a part that was to take its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placed {
    Now,
    /// The version was in the copy already, with the same length, and the part is gone. The name of a version stands for its bytes.
    ThereAlready,
}

/// What [`Dav::probe`] found: the target's WebDAV compliance classes (OPTIONS' DAV header)
/// and the methods it allows (its Allow header; empty when it sends none).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub classes: Vec<String>,
    pub allow: Vec<String>,
}

/// The methods the copy uses: a target whose Allow header lacks one is refused.
const NEEDED_METHODS: [&str; 6] = ["PUT", "GET", "DELETE", "MKCOL", "PROPFIND", "MOVE"];
/// A PROPFIND that asks for the resource type alone: RFC 4918 reads an empty body as allprop,
/// whose answer grows with every property the server keeps.
const PROPFIND_BODY: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
     <D:propfind xmlns:D=\"DAV:\"><D:prop><D:resourcetype/></D:prop></D:propfind>";
const XML: &str = "application/xml; charset=utf-8";

/// The error for a status the client did not expect; 507 is the target's quota.
fn status_err(op: Op, path: &str, status: u16) -> DavError {
    if status == 507 {
        DavError::Full {
            op,
            path: path.to_string(),
        }
    } else {
        DavError::Status {
            op,
            path: path.to_string(),
            status,
        }
    }
}

/// `url` without a user or a password in it, for a status, a log or an error.
pub fn shown_url(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut u) => {
            // a URL that cannot hold a user cannot show one either
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.to_string()
        }
        Err(_) => "(not a URL)".to_string(),
    }
}

/// Whether `url` names this machine: plain http is fine there, the bytes never leave it.
fn loopback(url: &reqwest::Url) -> bool {
    url.host_str()
        .map(|h| h.trim_start_matches('[').trim_end_matches(']'))
        .is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost")
                || h.parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
}

/// A WebDAV client for any server that speaks RFC 4918 class 1: PUT, GET (with a byte range),
/// DELETE, MKCOL, MOVE, PROPFIND at Depth 0 and 1 (never at infinity, which many servers
/// refuse), OPTIONS for the probe. Basic authentication, over https or to this machine.
pub struct Dav {
    /// The target's base URL, ending in `/`.
    base: String,
    /// Basic-auth user and password.
    auth: Option<(String, Option<azlin_proto::Secret<String>>)>,
    /// The HTTP client (the node's resolver).
    http: reqwest::Client,
    /// Collections known to exist, so each is made once.
    dirs: Mutex<HashSet<String>>,
    /// The time limits: [`Limits::SERVICE`] but in a test.
    limits: Limits,
}

/// The base URL of node.toml's `[offsite]`, ending in `/`; an error when no URL is set, when it carries
/// a user or a password (they have fields of their own), or when credentials would travel over plain
/// http to another machine.
pub(super) fn base_of(cfg: &OffsiteToml) -> Result<String, String> {
    let url = cfg
        .url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .ok_or("no [offsite] url")?;
    let shown = shown_url(url);
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("[offsite] url {shown}: {e}"))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(format!("[offsite] url {shown}: not an http(s) URL"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!(
            "[offsite] url {shown}: the user and the password go in their own fields, not in the URL"
        ));
    }
    if parsed.scheme() == "http" && cfg.user.is_some() && !loopback(&parsed) {
        return Err(format!(
            "[offsite] url {shown}: credentials go only over https (plain http only to this machine)"
        ));
    }
    Ok(if url.ends_with('/') {
        url.to_string()
    } else {
        format!("{url}/")
    })
}

impl Dav {
    /// The client for node.toml's `[offsite]`.
    ///
    /// # Errors
    /// As [`base_of`].
    pub fn new(cfg: &OffsiteToml, http: reqwest::Client) -> Result<Dav, String> {
        Ok(Dav {
            base: base_of(cfg)?,
            auth: cfg.user.clone().map(|u| (u, cfg.password.clone())),
            http,
            dirs: Mutex::new(HashSet::new()),
            limits: Limits::SERVICE,
        })
    }

    /// The same client with every time limit divided by `div` (F4: a test on a real clock).
    #[cfg(test)]
    pub(super) fn with_limits_div(mut self, div: u32) -> Dav {
        self.limits = Limits { div };
        self
    }

    /// The same target and login with `dir` (ending in `/`, or empty) as the base: one group's
    /// directory, whose layout is the root's. Makes nothing on the server: [`Dav::probe`] makes the
    /// directory.
    pub fn at(&self, dir: &str) -> Dav {
        Dav {
            base: format!("{}{dir}", self.base),
            auth: self.auth.clone(),
            http: self.http.clone(),
            dirs: Mutex::new(HashSet::new()),
            limits: self.limits,
        }
    }

    fn method(op: Op) -> Result<reqwest::Method, DavError> {
        reqwest::Method::from_bytes(op.word().as_bytes()).map_err(|e| DavError::Http(e.to_string()))
    }

    fn with_auth(&self, r: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.auth {
            Some((u, p)) => r.basic_auth(u, p.as_ref().map(|p| p.expose())),
            None => r,
        }
    }

    fn req(&self, op: Op, path: &str) -> Result<reqwest::RequestBuilder, DavError> {
        let r = self
            .http
            .request(Self::method(op)?, format!("{}{path}", self.base));
        Ok(self.with_auth(r))
    }

    async fn send(
        &self,
        r: reqwest::RequestBuilder,
        limit: Secs,
    ) -> Result<reqwest::Response, DavError> {
        r.timeout(self.limits.of(limit))
            .send()
            .await
            .map_err(|e| DavError::Http(e.to_string()))
    }

    /// What the target is: its WebDAV compliance classes and the methods it allows, and its base
    /// collection, made when it is not there yet. The copy needs class 1 (RFC 4918) and PUT, GET,
    /// DELETE, MKCOL, PROPFIND and MOVE; a target without them is refused before anything is
    /// written to it. A server that sends no Allow header is taken at its class.
    pub async fn probe(&self) -> Result<Capabilities, DavError> {
        let mut r = self.send(self.req(Op::Options, "")?, SMALL).await?;
        if r.status().as_u16() == 404 {
            // some servers answer OPTIONS only for what exists
            self.ensure_base().await?;
            r = self.send(self.req(Op::Options, "")?, SMALL).await?;
        }
        let status = r.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(status_err(Op::Options, "", status));
        }
        let values = |name: &str| -> Vec<String> {
            r.headers()
                .get_all(name)
                .iter()
                .filter_map(|v| v.to_str().ok())
                .flat_map(|v| v.split(','))
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let caps = Capabilities {
            classes: values("dav"),
            allow: values("allow")
                .into_iter()
                .map(|m| m.to_ascii_uppercase())
                .collect(),
        };
        if !caps.classes.iter().any(|c| c == "1") {
            let said = if caps.classes.is_empty() {
                "no DAV header".to_string()
            } else {
                format!("DAV: {}", caps.classes.join(", "))
            };
            return Err(DavError::Unusable(format!(
                "{} answers OPTIONS with {said}, without class 1: not a WebDAV server",
                shown_url(&self.base)
            )));
        }
        let missing: Vec<&str> = NEEDED_METHODS
            .iter()
            .copied()
            .filter(|m| !caps.allow.is_empty() && !caps.allow.iter().any(|a| a == *m))
            .collect();
        if !missing.is_empty() {
            return Err(DavError::Unusable(format!(
                "{} does not allow {}, which the copy uses",
                shown_url(&self.base),
                missing.join(", ")
            )));
        }
        self.ensure_base().await?;
        Ok(caps)
    }

    /// After a 409 the collections this client made may be gone, the base too (an operator
    /// tidied the target): it makes them again. The caller sees the 409 and probes again.
    fn forget_collections(&self) {
        self.dirs.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// Makes the base collection when it is not there: from the base up while a strict server
    /// answers 409 (its parent is missing too), then down again, each made inside one that exists.
    async fn ensure_base(&self) -> Result<(), DavError> {
        let r = self
            .req(Op::Propfind, "")?
            .header("depth", "0")
            .header(http::header::CONTENT_TYPE, XML)
            .body(PROPFIND_BODY);
        match self.send(r, SMALL).await?.status().as_u16() {
            200 | 207 => return Ok(()),
            // whatever this client made under a base that is gone is gone with it
            404 => self.dirs.lock().unwrap_or_else(|p| p.into_inner()).clear(),
            405 | 501 => {
                return Err(DavError::Unusable(format!(
                    "{} does not answer PROPFIND: not a WebDAV server",
                    shown_url(&self.base)
                )))
            }
            s => return Err(status_err(Op::Propfind, "", s)),
        }
        let url = reqwest::Url::parse(&self.base).map_err(|e| DavError::Http(e.to_string()))?;
        // the base's collections from the top down: /a/, /a/b/, /a/b/copy/
        let mut chain: Vec<String> = Vec::new();
        for seg in url.path().split('/').filter(|s| !s.is_empty()) {
            let next = format!("{}{seg}/", chain.last().map_or("/", String::as_str));
            chain.push(next);
        }
        // `made`: how many of them exist from the top, once the climb found one it could make
        let mut made = chain.len();
        while let Some(dir) = made.checked_sub(1).and_then(|i| chain.get(i)) {
            if self.mkcol_at(&url, dir).await? != 409 {
                break;
            }
            made -= 1;
        }
        if made == 0 {
            let top = chain.first().map_or("/", String::as_str);
            return Err(status_err(Op::Mkcol, top, 409));
        }
        for dir in chain.iter().skip(made) {
            if self.mkcol_at(&url, dir).await? == 409 {
                return Err(status_err(Op::Mkcol, dir, 409));
            }
        }
        Ok(())
    }

    /// MKCOL of the collection at the absolute `path` on `url`'s server: its status when it is
    /// 201 (made), 405 (there already) or 409 (its parent is missing); an error otherwise.
    async fn mkcol_at(&self, url: &reqwest::Url, path: &str) -> Result<u16, DavError> {
        let mut at = url.clone();
        at.set_path(path);
        let r = self.with_auth(self.http.request(Self::method(Op::Mkcol)?, at.as_str()));
        match self.send(r, SMALL).await?.status().as_u16() {
            s @ (200 | 201 | 204 | 405 | 409) => Ok(s),
            s => Err(status_err(Op::Mkcol, path, s)),
        }
    }

    /// Makes the collections `path` lies in, outermost first; each is made once.
    async fn ensure_dirs(&self, path: &str) -> Result<(), DavError> {
        let mut at = 0usize;
        while let Some(i) = path.get(at..).and_then(|rest| rest.find('/')) {
            let dir = path.get(..at + i + 1).unwrap_or_default().to_string();
            at += i + 1;
            if self
                .dirs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains(&dir)
            {
                continue;
            }
            self.mkcol(&dir).await?;
            self.dirs
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(dir);
        }
        Ok(())
    }

    /// Makes one collection; one that exists already is fine.
    pub async fn mkcol(&self, dir: &str) -> Result<(), DavError> {
        let r = self.send(self.req(Op::Mkcol, dir)?, SMALL).await?;
        match r.status().as_u16() {
            200 | 201 | 204 | 405 => Ok(()),
            s => {
                if s == 409 {
                    self.forget_collections();
                }
                Err(status_err(Op::Mkcol, dir, s))
            }
        }
    }

    /// Stores bytes held in memory at `path`, in a time limit counted from their length (K8-15:
    /// the control-database export went up in one 30 s limit whatever its size).
    pub async fn put_bytes(&self, path: &str, bytes: Bytes) -> Result<(), DavError> {
        self.ensure_dirs(path).await?;
        let len = ByteSize::of_len(bytes.len());
        let r = self
            .req(Op::Put, path)?
            .header(http::header::CONTENT_LENGTH, len.get())
            .body(bytes);
        let r = self.send(r, deadline_for(len, SLOWEST_RATE, SMALL)).await?;
        self.put_status(path, r.status().as_u16())
    }

    /// Streams `size` bytes to `path`. The length is sent ahead, as WebDAV servers want it.
    pub async fn put_stream(
        &self,
        path: &str,
        body: BodyStream,
        size: ByteSize,
    ) -> Result<(), DavError> {
        self.ensure_dirs(path).await?;
        // the bytes the connection took so far: an upload that moves none for TRANSFER_IDLE is
        // given up, a slow one goes on (R17); the outer limit only bounds a crawling link
        let moved = Arc::new(AtomicU64::new(0));
        let counter = moved.clone();
        let counted: BodyStream = Box::pin(body.map(move |item| {
            if let Ok(b) = &item {
                counter.fetch_add(b.len() as u64, Ordering::Relaxed);
            }
            item
        }));
        let r = self
            .req(Op::Put, path)?
            .header(http::header::CONTENT_LENGTH, size.get())
            .body(reqwest::Body::wrap_stream(counted));
        let send = self.send(r, deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK));
        tokio::pin!(send);
        let (tick, idle) = (self.limits.tick(), self.limits.idle());
        let (mut seen, mut quiet) = (0u64, Duration::ZERO);
        let r = loop {
            tokio::select! {
                r = &mut send => break r?,
                _ = tokio::time::sleep(tick) => {
                    let now_moved = moved.load(Ordering::Relaxed);
                    // once every byte is out, the target's answer may take its time
                    if now_moved != seen || now_moved >= size.get() {
                        seen = now_moved;
                        quiet = Duration::ZERO;
                    } else {
                        quiet += tick;
                        if quiet >= idle {
                            return Err(DavError::Http(format!(
                                "PUT {path}: no byte moved for {} ({seen} of {} sent)",
                                secs_text(quiet),
                                size.get()
                            )));
                        }
                    }
                }
            }
        };
        self.put_status(path, r.status().as_u16())
    }

    /// A PUT's status: 409 means a collection it went into is gone, made again next time.
    fn put_status(&self, path: &str, status: u16) -> Result<(), DavError> {
        match status {
            200 | 201 | 204 => Ok(()),
            s => {
                if s == 409 {
                    self.forget_collections();
                }
                Err(status_err(Op::Put, path, s))
            }
        }
    }

    /// The file at `path`, or bytes `a..=b` of it; None when it is not there. More than `max`
    /// bytes is an error.
    pub async fn get(
        &self,
        path: &str,
        range: Option<(u64, u64)>,
        max: ByteSize,
    ) -> Result<Option<Bytes>, DavError> {
        let mut r = self.req(Op::Get, path)?;
        if let Some((a, b)) = range {
            r = r.header(http::header::RANGE, format!("bytes={a}-{b}"));
        }
        let resp = self.send(r, deadline_for(max, SLOWEST_RATE, SMALL)).await?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(None);
        }
        if status != 200 && status != 206 {
            return Err(status_err(Op::Get, path, status));
        }
        // a server that ignores the range answers 200 with the whole file: only the range is kept
        // as it streams past, so memory stays bounded by the range
        let whole = status == 200 && range.is_some();
        let (skip, keep) = match (whole, range) {
            (true, Some((a, b))) => (a, b.saturating_sub(a).saturating_add(1)),
            _ => (0, max.get().saturating_add(1)),
        };
        let mut body = BytesMut::new();
        let mut seen = 0u64;
        let mut stream = resp.bytes_stream();
        while let Some(piece) = next_piece(&mut stream, path, self.limits.idle()).await? {
            let start = seen;
            seen = seen.saturating_add(piece.len() as u64);
            let len = piece.len();
            let from = usize::try_from(skip.saturating_sub(start)).map_or(len, |v| v.min(len));
            let to = usize::try_from(skip.saturating_add(keep).saturating_sub(start))
                .map_or(len, |v| v.min(len));
            if let Some(part) = piece.get(from..to) {
                body.extend_from_slice(part);
            }
            if ByteSize::of_len(body.len()) > max {
                return Err(DavError::TooLarge(path.to_string(), max));
            }
            if whole && seen >= skip.saturating_add(keep) {
                break;
            }
        }
        Ok(Some(body.freeze()))
    }

    /// How long the file at `path` is. None: it is not there, or the target does not say it.
    pub async fn length(&self, path: &str) -> Result<Option<u64>, DavError> {
        let resp = self.send(self.req(Op::Head, path)?, SMALL).await?;
        match resp.status().as_u16() {
            // the last two: it does not know this request
            404 | 405 | 501 => Ok(None),
            200 => {
                let length = resp.headers().get(http::header::CONTENT_LENGTH);
                Ok(length
                    .and_then(|length| length.to_str().ok())
                    .and_then(|length| length.parse().ok()))
            }
            status => Err(status_err(Op::Head, path, status)),
        }
    }

    /// The file at `path` (`size` bytes) as a stream, for a restore; None when it is not there.
    /// Its time limit counts from its size at [`SLOWEST_RATE`], and it ends with an error once no
    /// byte came for [`TRANSFER_IDLE`] (K8-3).
    pub async fn get_stream(
        &self,
        path: &str,
        size: ByteSize,
    ) -> Result<Option<BodyStream>, DavError> {
        let limit = deadline_for(size, SLOWEST_RATE, TRANSFER_SLACK);
        let resp = self.send(self.req(Op::Get, path)?, limit).await?;
        match resp.status().as_u16() {
            404 => Ok(None),
            200 => Ok(Some(idle_bounded(
                Box::pin(
                    resp.bytes_stream()
                        .map(|r| r.map_err(|e| NodeError::Body(e.to_string()))),
                ),
                self.limits.idle(),
                format!("GET {path}"),
            ))),
            status => Err(status_err(Op::Get, path, status)),
        }
    }

    /// Moves the file at `from` to `to` (WebDAV MOVE): an upload made under a temporary name takes its
    /// place only once it is whole. `over` says what becomes of a file that has this place.
    pub async fn rename(&self, from: &str, to: &str, over: Over) -> Result<Moved, DavError> {
        let r = self
            .req(Op::Move, from)?
            .header("destination", format!("{}{to}", self.base))
            .header(
                "overwrite",
                match over {
                    Over::Replace => "T",
                    Over::Keep => "F",
                },
            );
        let r = self.send(r, SMALL).await?;
        match r.status().as_u16() {
            200 | 201 | 204 => Ok(Moved::Done),
            412 if over == Over::Keep => Ok(Moved::NameTaken),
            s => {
                if s == 409 {
                    self.forget_collections();
                }
                Err(status_err(Op::Move, from, s))
            }
        }
    }

    /// Deletes the file at `path`; one that is not there is fine.
    pub async fn delete(&self, path: &str) -> Result<(), DavError> {
        let r = self.send(self.req(Op::Delete, path)?, SMALL).await?;
        match r.status().as_u16() {
            200 | 202 | 204 | 404 => Ok(()),
            s => Err(status_err(Op::Delete, path, s)),
        }
    }

    /// The names in the collection `dir` (ending in `/`), without the collection itself; a
    /// collection that is not there is empty. One level (Depth: 1), the resource type only.
    pub async fn list(&self, dir: &str) -> Result<Vec<String>, DavError> {
        let r = self
            .req(Op::Propfind, dir)?
            .header("depth", "1")
            .header(http::header::CONTENT_TYPE, XML)
            .body(PROPFIND_BODY);
        let resp = self.send(r, SMALL).await?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(Vec::new());
        }
        if status != 207 && status != 200 {
            return Err(status_err(Op::Propfind, dir, status));
        }
        // read under the cap as it streams in: a target that sends gigabytes never fills memory
        let mut resp = resp;
        let mut body = BytesMut::new();
        while let Some(piece) = resp
            .chunk()
            .await
            .map_err(|e| DavError::Http(e.to_string()))?
        {
            if ByteSize::of_len(body.len().saturating_add(piece.len())) > LISTING_MAX {
                return Err(DavError::TooLarge(dir.to_string(), LISTING_MAX));
            }
            body.extend_from_slice(&piece);
        }
        let text = String::from_utf8_lossy(&body);
        let all = hrefs(&text);
        // K5: a listing names at least the collection itself; a 2xx answer without a single href
        // is no listing (a portal's page, a proxy's empty answer), never "an empty directory" (a
        // restore took a bucket's objects for none and reported done)
        if all.is_empty() {
            return Err(DavError::Http(format!(
                "PROPFIND {dir}: the answer ({status}, {} bytes) names nothing, not even the directory",
                body.len()
            )));
        }
        let own = dir.trim_end_matches('/');
        let own = own.rsplit('/').next().unwrap_or(own).to_string();
        let mut names: Vec<String> = all
            .into_iter()
            .filter_map(|h| {
                let h = h.trim_end_matches('/');
                h.rsplit('/').next().map(String::from)
            })
            .filter(|n| !n.is_empty() && *n != own)
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}

/// The next piece of a download, or an error once none came for `idle` ([`TRANSFER_IDLE`], K8-3):
/// a slow target sends on at any pace, a stalled one does not hold the read until its outer limit.
async fn next_piece<S>(
    stream: &mut S,
    path: &str,
    idle: Duration,
) -> Result<Option<Bytes>, DavError>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    match tokio::time::timeout(idle, stream.next()).await {
        Ok(Some(Ok(piece))) => Ok(Some(piece)),
        Ok(Some(Err(e))) => Err(DavError::Http(e.to_string())),
        Ok(None) => Ok(None),
        Err(_) => Err(DavError::Http(format!(
            "GET {path}: no byte came for {}",
            secs_text(idle)
        ))),
    }
}

/// `body`, ended with an error once no piece came for `idle` (K8-3): a download of any size goes
/// on at any pace while bytes come, and one that stalls gives up.
pub(super) fn idle_bounded(body: BodyStream, idle: Duration, what: String) -> BodyStream {
    Box::pin(futures::stream::unfold(Some(body), move |state| {
        let what = what.clone();
        async move {
            let mut body = state?;
            match tokio::time::timeout(idle, body.next()).await {
                Ok(Some(item)) => Some((item, Some(body))),
                Ok(None) => None,
                Err(_) => Some((
                    Err(NodeError::Body(format!(
                        "{what}: no byte came for {}",
                        secs_text(idle)
                    ))),
                    None,
                )),
            }
        }
    }))
}

/// The texts of the `href` elements of a PROPFIND answer, whatever the namespace prefix.
fn hrefs(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find("href>") {
        let after = rest.get(i + 5..).unwrap_or_default();
        // an opening tag ends with `href>` too; a closing one is `</..href>`
        let opening = rest
            .get(..i)
            .and_then(|b| b.rfind('<'))
            .and_then(|lt| rest.get(lt + 1..lt + 2))
            != Some("/");
        if opening {
            if let Some(end) = after.find("</") {
                out.push(after.get(..end).unwrap_or_default().trim().to_string());
            }
        }
        rest = after;
    }
    out
}
