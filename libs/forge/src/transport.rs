//! The one seam between the forge providers and the network: [`ApiTransport`].
//!
//! A provider builds an [`ApiRequest`] (a path RELATIVE to the host's API root, headers, an
//! optional JSON body) and reads an [`ApiReply`] (status, headers, body). It does not know
//! which door answered:
//!
//! - [`HttpTransport`]: the stored token over HTTPS, through azlin-storage's `Transport` (azul's
//!   HTTP client in the apps, a scripted stand-in in the tests).
//! - [`crate::cli::CliTransport`]: the user's own `gh api` / `glab api`. The CLI keeps the
//!   credential.
//! - Read-only: an `HttpTransport` without a token.
//!
//! A request is relative on purpose. The token is sent only to the host the transport was made
//! for: a `Link` header that points elsewhere is refused ([`ApiRoot::relative_of`]), never followed.

use std::{fmt, sync::Arc};

use azul_storage::scrub::scrub_url;
use azul_storage::{ByteRange, CallLimits, HttpCall, HttpReply, Method, Transport};

use crate::{
    error::ForgeError,
    limits::{MAX_HEADERS, MAX_HOST_LEN, MAX_URL_LEN},
    redirect::{host_of, next_address, same_server, system_lookup, Lookup, MAX_HOPS},
    secret::Secret,
};

/// The path a provider uses for the GraphQL endpoint. Each root maps it to its own URL.
pub const GRAPHQL_PATH: &str = "graphql";

/// The HTTP verbs a forge API needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl ApiMethod {
    /// The wire name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ApiMethod::Get => "GET",
            ApiMethod::Post => "POST",
            ApiMethod::Put => "PUT",
            ApiMethod::Patch => "PATCH",
            ApiMethod::Delete => "DELETE",
        }
    }

    const fn to_method(self) -> Method {
        match self {
            ApiMethod::Get => Method::Get,
            ApiMethod::Post => Method::Post,
            ApiMethod::Put => Method::Put,
            ApiMethod::Patch => Method::Patch,
            ApiMethod::Delete => Method::Delete,
        }
    }
}

/// How big the answer may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplySize {
    /// One document (a few KiB): azlin-storage's `json` limits (1 MiB).
    Document,
    /// A page of a list, a GraphQL answer, a diff: its `listing` limits (16 MiB).
    Listing,
    /// A text that is a file behind the API (the log of a job): the limits of a listing, and it may come
    /// from another server, as a file does.
    Download,
    /// The bytes `from..=to` of a file: the answer is that long and the time follows the length, so a
    /// slow line gets a block too.
    Part { from: u64, to: u64 },
}

/// A call, ready for either door.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiRequest {
    pub method: ApiMethod,
    /// Relative to the API root: `repos/acme/api/issues?state=open`, or [`GRAPHQL_PATH`].
    pub path: String,
    /// Extra headers (`Accept`, `If-None-Match`). Never `Authorization`: the door adds it.
    pub headers: Vec<(String, String)>,
    /// A JSON body.
    pub body: Option<Vec<u8>>,
    pub size: ReplySize,
}

impl fmt::Debug for ApiRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The query of a signed address is a key.
        let (path, query) = self.path.split_once('?').map_or((self.path.as_str(), ""), |(p, _)| (p, "?.."));
        f.debug_struct("ApiRequest")
            .field("method", &self.method)
            .field("path", &format_args!("{path}{query}"))
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .field("size", &self.size)
            .finish()
    }
}

impl ApiRequest {
    /// A GET of `path`.
    #[must_use]
    pub fn get(path: &str) -> Self {
        ApiRequest {
            method: ApiMethod::Get,
            path: path.to_string(),
            headers: Vec::new(),
            body: None,
            size: ReplySize::Document,
        }
    }

    /// A GraphQL call with the JSON document `body` (`{"query": .., "variables": ..}`).
    #[must_use]
    pub fn graphql(body: Vec<u8>) -> Self {
        ApiRequest {
            method: ApiMethod::Post,
            path: GRAPHQL_PATH.to_string(),
            headers: Vec::new(),
            body: Some(body),
            size: ReplySize::Listing,
        }
    }

    /// `self` with one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    /// `self` with a bigger answer allowed.
    #[must_use]
    pub fn listing(mut self) -> Self {
        self.size = ReplySize::Listing;
        self
    }

    /// `self` as the download of a whole file ([`ReplySize::Download`]).
    #[must_use]
    pub fn download(mut self) -> Self {
        self.size = ReplySize::Download;
        self
    }

    /// Refuses what must never reach a wire or a command line: a path that is not relative or
    /// that climbs, a control character in a path or a header, an `Authorization` header (the
    /// door owns it), a path or header count past the caps.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] naming what is wrong.
    pub fn validate(&self) -> Result<(), ForgeError> {
        if self.path.len() > MAX_URL_LEN {
            return Err(ForgeError::Limit(String::from("a request path is too long")));
        }
        if self.path.contains("://") || self.path.starts_with("//") {
            return Err(ForgeError::Limit(String::from(
                "a request path must be relative to the API root",
            )));
        }
        if self.path.chars().any(|c| c.is_control() || c == ' ') {
            return Err(ForgeError::Limit(String::from(
                "a request path holds a space or a control character",
            )));
        }
        let path_only = self.path.split(['?', '#']).next().unwrap_or_default();
        if path_only.split('/').any(|segment| segment == "..") {
            return Err(ForgeError::Limit(String::from(
                "a request path must not climb with ..",
            )));
        }
        if self.headers.len() > MAX_HEADERS {
            return Err(ForgeError::Limit(String::from("too many request headers")));
        }
        for (name, value) in &self.headers {
            let name_ok = !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            if !name_ok || value.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
                return Err(ForgeError::Limit(String::from(
                    "a request header has a bad name or value",
                )));
            }
            if name.eq_ignore_ascii_case("authorization") {
                return Err(ForgeError::Limit(String::from(
                    "a request must not set Authorization: the door owns it",
                )));
            }
        }
        Ok(())
    }
}

/// A GET of the bytes `from..=to` of a file. The bytes come as they are: a packed answer has no usable
/// parts. There is no `If-Range`: a host answers it with the whole file when the file is another one,
/// and that may be gigabytes; the caller compares the tags of the parts instead.
#[must_use]
pub fn part_request(path: &str, from: u64, to: u64) -> ApiRequest {
    let mut request = ApiRequest::get(path);
    request.size = ReplySize::Part { from, to };
    request
        .with_header("Accept", "application/octet-stream")
        .with_header("Accept-Encoding", "identity")
        .with_header("Range", &format!("bytes={from}-{to}"))
}

/// An answer: any status (4xx and 5xx with their bodies; the layer above classifies them).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ApiReply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ApiReply {
    /// The first header of this name, compared without case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// 2xx.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// 304: the cached copy is still good.
    #[must_use]
    pub fn is_not_modified(&self) -> bool {
        self.status == 304
    }
}

/// Which door an answer came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TransportKind {
    /// The stored token over HTTPS.
    Http,
    /// The user's own `gh` / `glab`.
    Cli,
}

/// The seam. Blocking: from a worker thread, never from a UI callback.
pub trait ApiTransport: Send + Sync {
    /// Which door this is.
    fn kind(&self) -> TransportKind;

    /// Sends `request` and waits for the answer.
    ///
    /// # Errors
    ///
    /// A call that got no HTTP answer at all, or a closed door. A 4xx / 5xx is an `Ok` reply.
    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError>;
}

/// Whether `host` is a plausible host name, with an optional `:port`: letters, digits, `-` and
/// `.`, at most [`MAX_HOST_LEN`] bytes. A host goes into a URL and onto a command line, so
/// nothing else passes.
#[must_use]
pub fn valid_host(host: &str) -> bool {
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let name_ok = !name.is_empty()
        && name.len() <= MAX_HOST_LEN
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    let port_ok = port.is_none_or(|p| !p.is_empty() && p.len() <= 5 && p.chars().all(|c| c.is_ascii_digit()));
    name_ok && port_ok
}

/// Where a host's API lives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiRoot {
    /// The REST root, no trailing slash.
    pub rest: String,
    /// The GraphQL endpoint.
    pub graphql: String,
}

impl ApiRoot {
    /// github.com.
    #[must_use]
    pub fn github_com() -> Self {
        ApiRoot {
            rest: String::from("https://api.github.com"),
            graphql: String::from("https://api.github.com/graphql"),
        }
    }

    /// A GitHub Enterprise host: `SUBDOMAIN.ghe.com` has `api.SUBDOMAIN.ghe.com`; a server
    /// (`ghe.corp.example`) has `/api/v3` and `/api/graphql`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no plausible name.
    pub fn github_enterprise(host: &str) -> Result<Self, ForgeError> {
        check_host(host)?;
        if host.ends_with(".ghe.com") {
            Ok(ApiRoot {
                rest: format!("https://api.{host}"),
                graphql: format!("https://api.{host}/graphql"),
            })
        } else {
            Ok(ApiRoot {
                rest: format!("https://{host}/api/v3"),
                graphql: format!("https://{host}/api/graphql"),
            })
        }
    }

    /// A GitLab host (`gitlab.com` or self-hosted).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no plausible name.
    pub fn gitlab(host: &str) -> Result<Self, ForgeError> {
        check_host(host)?;
        Ok(ApiRoot {
            rest: format!("https://{host}/api/v4"),
            graphql: format!("https://{host}/api/graphql"),
        })
    }

    /// A Forgejo or Gitea host (`codeberg.org` or self-hosted). It has no GraphQL: that address
    /// answers 404.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no plausible name.
    pub fn forgejo(host: &str) -> Result<Self, ForgeError> {
        check_host(host)?;
        Ok(ApiRoot {
            rest: format!("https://{host}/api/v1"),
            graphql: format!("https://{host}/api/v1/graphql"),
        })
    }

    /// The website of `host` itself, for the files a forge keeps beside its API.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no plausible name.
    pub fn web(host: &str) -> Result<Self, ForgeError> {
        check_host(host)?;
        Ok(ApiRoot {
            rest: format!("https://{host}"),
            graphql: String::new(),
        })
    }

    /// The URL of a relative `path`.
    #[must_use]
    pub fn url_for(&self, path: &str) -> String {
        if path == GRAPHQL_PATH && !self.graphql.is_empty() {
            self.graphql.clone()
        } else {
            format!("{}/{}", self.rest, path.trim_start_matches('/'))
        }
    }

    /// The relative path of an absolute `url` of THIS root (a `Link` header's next page); `None`
    /// for any other host or path: the token never goes there.
    #[must_use]
    pub fn relative_of(&self, url: &str) -> Option<String> {
        if !self.graphql.is_empty() && url == self.graphql {
            return Some(GRAPHQL_PATH.to_string());
        }
        let prefix = format!("{}/", self.rest);
        url.strip_prefix(prefix.as_str()).map(str::to_string)
    }
}

fn check_host(host: &str) -> Result<(), ForgeError> {
    if valid_host(host) {
        Ok(())
    } else {
        Err(ForgeError::Limit(String::from(
            "the host is no plausible name (letters, digits, - and . only)",
        )))
    }
}

/// Where an answer sends its request, when it does. A 304 is no redirect.
///
/// # Errors
///
/// For a 3xx that is none of the known redirects or names no address: read as an answer, it would make a
/// change that was not made look done.
fn sent_on(reply: &HttpReply) -> Result<Option<&str>, ForgeError> {
    match reply.status {
        304 => Ok(None),
        301 | 302 | 303 | 307 | 308 if reply.header("location").is_some() => Ok(reply.header("location")),
        300..=399 => Err(ForgeError::Limit(format!(
            "the host answered {} and named no address to go to",
            reply.status
        ))),
        _ => Ok(None),
    }
}

/// No answer at all. A transport may name the address, and the query of one can be a key.
fn transport_error(call: &HttpCall, why: &str) -> ForgeError {
    ForgeError::Transport(why.replace(&call.url, &scrub_url(&call.url)))
}

/// The stored token over HTTPS. Without a token it is the read-only door.
pub struct HttpTransport {
    transport: Arc<dyn Transport>,
    root: ApiRoot,
    token: Option<Secret>,
    user_agent: String,
    lookup: Lookup,
}

impl HttpTransport {
    /// A door to `root` through `transport`; `token` `None`: anonymous.
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>, root: ApiRoot, token: Option<Secret>) -> Self {
        HttpTransport {
            transport,
            root,
            token,
            user_agent: format!("azlin-forge/{}", env!("CARGO_PKG_VERSION")),
            lookup: system_lookup(),
        }
    }

    /// Resolves the names of redirects with `lookup` instead of the system: for tests.
    #[must_use]
    pub fn with_lookup(mut self, lookup: Lookup) -> Self {
        self.lookup = lookup;
        self
    }

    /// Sends a call of the API. It stays on its server: see [`crate::redirect`].
    fn send_here(&self, mut call: HttpCall) -> Result<HttpReply, ForgeError> {
        for _ in 0..=MAX_HOPS {
            let reply = self.transport.send_once(&call).map_err(|why| transport_error(&call, &why))?;
            let Some(location) = sent_on(&reply)? else {
                return Ok(reply);
            };
            // 307 and 308 say "the same call again"; the others would turn a write into a read.
            if call.method != Method::Get && !matches!(reply.status, 307 | 308) {
                return Err(ForgeError::Limit(String::from("the host redirects a change; nothing was changed")));
            }
            call.url = same_server(&call.url, location).map_err(|to| {
                ForgeError::Limit(format!("the host redirects its API to another address: {to}"))
            })?;
        }
        Err(ForgeError::Limit(format!(
            "the host redirects its API more than {MAX_HOPS} times, last to {}",
            call.url.split('?').next().unwrap_or_default()
        )))
    }

    /// Sends a download, and sends it on as [`crate::redirect`] allows.
    fn send_on(&self, mut call: HttpCall) -> Result<HttpReply, ForgeError> {
        let own = host_of(&self.root.rest).unwrap_or_default();
        for _ in 0..=MAX_HOPS {
            let reply = self.transport.send_once(&call).map_err(|why| transport_error(&call, &why))?;
            let Some(location) = sent_on(&reply)? else {
                return Ok(reply);
            };
            call.url = next_address(&call.url, location, own, &self.lookup)
                .map_err(|why| ForgeError::Limit(String::from(why)))?;
            // The token opens what was asked for and nothing a redirect names, on the account's own host
            // neither: a maintainer can point a release link at another project the person may see.
            call.headers.retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
        }
        Err(ForgeError::Limit(String::from("the host sent the download on too often")))
    }

    /// The API root this door sends to.
    #[must_use]
    pub fn root(&self) -> &ApiRoot {
        &self.root
    }
}

impl fmt::Debug for HttpTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpTransport")
            .field("root", &self.root)
            .field("signed_in", &self.token.is_some())
            .finish()
    }
}

impl ApiTransport for HttpTransport {
    fn kind(&self) -> TransportKind {
        TransportKind::Http
    }

    fn send(&self, request: &ApiRequest) -> Result<ApiReply, ForgeError> {
        request.validate()?;
        let mut headers = vec![(String::from("User-Agent"), self.user_agent.clone())];
        if let Some(token) = &self.token {
            headers.push((
                String::from("Authorization"),
                token.with(|token| format!("Bearer {token}")),
            ));
        }
        headers.extend(request.headers.iter().cloned());
        let body = request.body.clone().unwrap_or_default();
        let call = HttpCall {
            method: request.method.to_method(),
            url: self.root.url_for(&request.path),
            headers,
            content_type: if body.is_empty() {
                String::new()
            } else {
                String::from("application/json")
            },
            body,
            limits: match request.size {
                ReplySize::Document => CallLimits::json(),
                ReplySize::Listing | ReplySize::Download => CallLimits::listing(),
                ReplySize::Part { from, to } => CallLimits::range(ByteRange::new(from, Some(to))),
            },
        };
        let reply = match request.size {
            ReplySize::Part { .. } | ReplySize::Download => self.send_on(call)?,
            ReplySize::Document | ReplySize::Listing => self.send_here(call)?,
        };
        let mut headers = reply.headers;
        headers.truncate(MAX_HEADERS);
        Ok(ApiReply {
            status: reply.status,
            headers,
            body: reply.body,
        })
    }
}

#[cfg(test)]
#[path = "transport_test.rs"]
mod transport_test;
