//! The HTTP clients of the node and of azctl: reqwest with rustls and the bundled webpki roots.
//! They carry the Hrana client for Turso and the SigV4-signed S3 requests. Every answer is read
//! with a size cap.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::hrana::{body_of, Call, Client, HttpPost, Stmt};

use super::dns::NodeResolver;
use crate::s3d::node_rows::Way;

/// How the statements get to the database.
#[derive(Clone)]
enum Through {
    /// This process connects to it. Built with the timeout and resolver given to
    /// [`Reqwest::with_resolver`].
    Straight(reqwest::Client),
    /// The store of a server asks the program that has the token.
    Rows(Way),
}

/// The [`HttpPost`] transport the Hrana client sends through.
#[derive(Clone)]
pub struct Reqwest {
    through: Through,
    /// The far end whose roots are pinned (the control plane): a certificate under none of them
    /// is a `tls_pin` event, and the error says so (ENTERPRISE27 n08).
    pinned: Option<super::trust::Pinned>,
}

impl Reqwest {
    pub fn new(timeout: Duration) -> Self {
        Reqwest::with_resolver(timeout, None)
    }

    /// Names resolved through `dns` (s3d: the node's resolver); none: the system's.
    pub fn with_resolver(timeout: Duration, dns: Option<&NodeResolver>) -> Self {
        Reqwest {
            through: Through::Straight(build_client_with(timeout, dns)),
            pinned: None,
        }
    }

    /// [`Reqwest::with_resolver`] trusting only what `policy` names.
    pub fn trusting(
        timeout: Duration,
        dns: Option<&NodeResolver>,
        policy: &super::trust::TrustPolicy,
    ) -> Self {
        let built = super::trust::apply(builder(timeout, dns), policy).build();
        let client = built.unwrap_or_else(|e| {
            // never reqwest's default client here: that trusts the whole public set
            log::error!(target: "azlin::http", "the HTTP client does not build: {e}; using one that trusts no root");
            finish(builder(timeout, dns).tls_built_in_root_certs(false))
        });
        Reqwest {
            through: Through::Straight(client),
            pinned: None,
        }
    }

    /// The transport of the store: `way` leads to the program that has the token of the database.
    #[must_use]
    pub fn rows(way: Way) -> Self {
        Reqwest {
            through: Through::Rows(way),
            // the program looks at the certificate, and its error says what is wrong with it
            pinned: Some(super::trust::Pinned::ControlPlane),
        }
    }

    /// The way of a transport that [`Reqwest::rows`] made.
    #[must_use]
    pub fn way(&self) -> Option<&Way> {
        match &self.through {
            Through::Straight(_) => None,
            Through::Rows(way) => Some(way),
        }
    }

    /// This transport's refusals of a certificate under none of the pinned roots are `end`'s.
    pub fn pinned_as(mut self, end: super::trust::Pinned) -> Self {
        self.pinned = Some(end);
        self
    }

    /// A send that failed: reqwest's text, and for a pinned far end whose certificate chains to
    /// none of its roots, why ([`super::trust::Pinned::why`]), raised as a `tls_pin` event.
    fn send_error(&self, e: &reqwest::Error) -> String {
        let mut chain = String::new();
        let mut src = std::error::Error::source(e);
        while let Some(s) = src {
            chain.push_str(&format!(": {s}"));
            src = std::error::Error::source(s);
        }
        match self.pinned {
            Some(end) if super::trust::refused_by_pin(e) => {
                super::trust::pin_refused(end);
                format!("{e}{chain}; {}", end.why())
            }
            _ => e.to_string(),
        }
    }

    /// The transport for Turso's Platform API (api.turso.tech), which mints node tokens: it is
    /// served under the same Amazon roots as the databases, so it trusts only those.
    pub fn turso_platform(timeout: Duration) -> Self {
        Reqwest::trusting(timeout, None, &turso_platform_policy())
            .pinned_as(super::trust::Pinned::ControlPlane)
    }
}

/// The roots the Turso Platform API is trusted under: the control plane's compiled-in Amazon
/// roots (a self-hosted libSQL has no Platform API, so no override applies).
pub fn turso_platform_policy() -> super::trust::TrustPolicy {
    super::trust::control_plane_or_none(&[])
}

/// The HTTP client with the system's resolver (`getaddrinfo`): azctl and the tools.
pub fn build_client(timeout: Duration) -> reqwest::Client {
    build_client_with(timeout, None)
}

/// [`build_client`] with names resolved through `dns`. s3d passes the node's resolver, which has
/// fallback resolvers and a cache that can serve stale answers, so Turso, the token server and the
/// release mirror stay reachable when the primary resolvers fail.
pub fn build_client_with(timeout: Duration, dns: Option<&NodeResolver>) -> reqwest::Client {
    finish(builder(timeout, dns))
}

/// [`build_client_with`] with `pins`: each pinned host is dialled at its address whatever DNS says,
/// while TLS still checks the host name. A pinned port of 0 means the URL's port. Used for a node's
/// calls to itself, and to fetch a release file from the block's nodes by IP.
pub fn build_client_pinned(
    timeout: Duration,
    dns: Option<&NodeResolver>,
    pins: &[(String, SocketAddr)],
) -> reqwest::Client {
    let mut b = builder(timeout, dns);
    for (host, addr) in pins {
        b = b.resolve(host, *addr);
    }
    finish(b)
}

fn builder(timeout: Duration, dns: Option<&NodeResolver>) -> reqwest::ClientBuilder {
    // reqwest's rustls backend panics in `build` when no process-wide provider is installed, so
    // the builder installs it itself (a no-op once main has) and no caller can forget it.
    super::install_crypto_provider();
    let mut b = reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("azctl/{}", azlin_proto::version()));
    if let Some(r) = dns {
        b = b.dns_resolver(Arc::new(r.clone()));
    }
    b
}

fn finish(b: reqwest::ClientBuilder) -> reqwest::Client {
    // `build` fails only when the TLS backend cannot be set up (rustls, the bundled webpki roots,
    // and the aws-lc-rs provider that `builder` installs). Then
    // the error is logged and reqwest's default client stands in, so the caller never panics. s3d
    // uses the `try_` builders instead and fails its start.
    match b.build() {
        Ok(c) => c,
        Err(e) => {
            log::error!(target: "azlin::http", "the HTTP client does not build: {e}; using reqwest's default");
            // the one place: the builder with timeouts failed, and the caller never panics
            #[allow(clippy::disallowed_methods)]
            let default = reqwest::Client::new();
            default
        }
    }
}

/// [`build_client_with`] that returns the builder's error (s3d's start).
pub fn try_build_client_with(
    timeout: Duration,
    dns: Option<&NodeResolver>,
) -> Result<reqwest::Client, String> {
    builder(timeout, dns).build().map_err(|e| e.to_string())
}

/// [`try_build_client_with`] trusting the roots `policy` names (the control plane: Amazon's).
pub fn try_build_client_trusting(
    timeout: Duration,
    dns: Option<&NodeResolver>,
    policy: &super::trust::TrustPolicy,
) -> Result<reqwest::Client, String> {
    super::trust::apply(builder(timeout, dns), policy)
        .build()
        .map_err(|e| e.to_string())
}

/// [`build_client_pinned`] that returns the builder's error.
pub fn try_build_client_pinned(
    timeout: Duration,
    dns: Option<&NodeResolver>,
    pins: &[(String, SocketAddr)],
) -> Result<reqwest::Client, String> {
    let mut b = builder(timeout, dns);
    for (host, addr) in pins {
        b = b.resolve(host, *addr);
    }
    b.build().map_err(|e| e.to_string())
}

impl HttpPost for Reqwest {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            let client =
                match &self.through {
                    Through::Straight(client) => client,
                    Through::Rows(_) => return Err(
                        "the store asks the control database by the names of its statements only"
                            .to_string(),
                    ),
                };
            let mut req = client
                .post(url)
                .header("content-type", "application/json")
                .body(body);
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await.map_err(|e| self.send_error(&e))?;
            let status = resp.status().as_u16();
            let bytes = read_capped(resp, HRANA_BODY_MAX).await?;
            Ok((status, bytes.to_vec()))
        })
    }

    fn statements<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        call: Call,
        stmts: &'a [Stmt],
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            match &self.through {
                Through::Straight(_) => self.post_json(url, bearer, body_of(call, stmts)?).await,
                Through::Rows(way) => {
                    let said = way.statements(call, stmts).await;
                    // the program that saw the certificate has nobody it could tell: the store reports it
                    if let (Err(why), Some(end)) = (&said, self.pinned) {
                        if why.ends_with(end.why()) {
                            super::trust::pin_refused(end);
                        }
                    }
                    said
                }
            }
        })
    }
}

/// The largest Turso answer a node or azctl reads, so a broken server cannot make it run out of
/// memory. The control poll's batch is far below it.
pub const HRANA_BODY_MAX: usize = 64 * 1024 * 1024;
/// The largest S3 answer `send_signed` reads (a cold bundle is 32 MiB, a remote chunk 4 MiB).
pub const S3_BODY_MAX: usize = 128 * 1024 * 1024;

/// Reads an answer up to `cap` bytes; past it an error (the `Content-Length` checked first, then
/// the running total of what streams in, by the one reader of the node's bodies,
/// [`super::budget::collect_metered`]).
pub async fn read_capped(resp: reqwest::Response, cap: usize) -> Result<bytes::Bytes, String> {
    use super::budget::{capped, collect_metered, BodyError};
    if let Some(n) = resp.content_length() {
        if n > cap as u64 {
            return Err(format!("an answer of {n} bytes, over {cap}"));
        }
    }
    let body = http::Response::from(resp).into_body();
    match collect_metered(body, capped(azlin_proto::units::ByteSize::of_len(cap))).await {
        Ok(all) => Ok(all),
        Err(BodyError::Over(azlin_proto::budget::Over::TooBig)) => {
            Err(format!("an answer over {cap} bytes"))
        }
        Err(BodyError::Over(other)) => {
            Err(format!("the answer went over its budget: {}", other.name()))
        }
        Err(BodyError::Broken(why)) => Err(why),
    }
}

/// The largest answer of an API azctl or a node asks (a provider, GitHub, a node's admin
/// documents) read through [`text_capped`], [`json_capped`] or [`bytes_capped`] (ARCH27 RF9: a
/// `Response::{bytes,text,json}` read whatever came; `clippy.toml` refuses them).
pub const ANSWER_MAX: usize = 64 * 1024 * 1024;

/// Why a capped read of an answer failed: the connection, a body past its cap, or a body that
/// does not decode.
#[derive(Debug)]
pub struct ReadError(pub String);

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ReadError {}

/// [`read_capped`] with a [`ReadError`], for callers that `?` it into their own errors.
pub async fn bytes_capped(resp: reqwest::Response, cap: usize) -> Result<bytes::Bytes, ReadError> {
    read_capped(resp, cap).await.map_err(ReadError)
}

/// The answer as text (invalid UTF-8 replaced, as `Response::text` does), at most `cap` bytes.
pub async fn text_capped(resp: reqwest::Response, cap: usize) -> Result<String, ReadError> {
    let b = bytes_capped(resp, cap).await?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// The answer as JSON, at most `cap` bytes.
pub async fn json_capped<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    cap: usize,
) -> Result<T, ReadError> {
    let b = bytes_capped(resp, cap).await?;
    serde_json::from_slice(&b).map_err(|e| ReadError(format!("the answer does not decode: {e}")))
}

/// The Hrana client for the control database in Turso.
pub type ControlClient = Client<Reqwest>;

/// The control plane's client trusts Amazon's roots only ([`super::trust::TrustPolicy::control_plane`]):
/// one mis-issued certificate from any other public CA cannot stand in for Turso.
pub fn control_client(url: &str, token: Option<String>) -> ControlClient {
    control_client_with(url, token, None)
}

/// [`control_client`] resolving through `dns` (s3d: the node's resolver).
pub fn control_client_with(
    url: &str,
    token: Option<String>,
    dns: Option<&NodeResolver>,
) -> ControlClient {
    control_client_trusting(url, token, dns, &[])
}

/// [`control_client_with`] whose trusted roots node.toml's `[tls] control_roots` replaces (a
/// self-hosted libSQL under the operator's own CA); empty: Amazon's.
pub fn control_client_trusting(
    url: &str,
    token: Option<String>,
    dns: Option<&NodeResolver>,
    control_roots: &[String],
) -> ControlClient {
    let policy = super::trust::control_plane_or_none(control_roots);
    control_client_under(url, token, dns, &policy)
}

/// The client of a database whose certificate `policy` judges: a signed list of databases names the roots of each address.
pub fn control_client_under(
    url: &str,
    token: Option<String>,
    dns: Option<&NodeResolver>,
    policy: &super::trust::TrustPolicy,
) -> ControlClient {
    let transport = Reqwest::trusting(Duration::from_secs(20), dns, policy)
        .pinned_as(super::trust::Pinned::ControlPlane);
    Client::new(transport, url, token)
}

/// The store's client of the control database: it has no token and no address, `way` leads to the program that has both.
#[must_use]
pub fn rows_client(way: Way) -> ControlClient {
    Client::new(Reqwest::rows(way), "", None)
}

/// Sends a SigV4-signed request (`azlin_proto::s3req`) and returns `(status, headers, body)`; the
/// node's sender: an answer is read up to [`S3_BODY_MAX`].
pub async fn send_signed(
    http: &reqwest::Client,
    r: azlin_proto::s3req::SignedRequest,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    send_signed_capped(http, r, S3_BODY_MAX)
        .await
        .map_err(|e| e.to_string())
}

/// The largest answer azctl's suites read in one request (a test object of 150 MiB and more).
pub const SUITE_BODY_MAX: usize = 4 * 1024 * 1024 * 1024;

/// [`send_signed`] that keeps the cause: the `reqwest::Error` tells an unreachable node from a
/// refusal. azctl's test suites send through it, up to [`SUITE_BODY_MAX`].
pub async fn send_signed_any(
    http: &reqwest::Client,
    r: azlin_proto::s3req::SignedRequest,
) -> anyhow::Result<(u16, Vec<(String, String)>, Vec<u8>)> {
    send_signed_capped(http, r, SUITE_BODY_MAX).await
}

/// The one implementation of [`send_signed`] and [`send_signed_any`]: the answer read up to `cap`.
pub async fn send_signed_capped(
    http: &reqwest::Client,
    r: azlin_proto::s3req::SignedRequest,
    cap: usize,
) -> anyhow::Result<(u16, Vec<(String, String)>, Vec<u8>)> {
    let method = reqwest::Method::from_bytes(r.method.as_bytes())?;
    let mut req = http.request(method, &r.url);
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    if !r.body.is_empty() {
        req = req.body(r.body);
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = read_capped(resp, cap)
        .await
        .map_err(anyhow::Error::msg)?
        .to_vec();
    Ok((status, headers, body))
}

/// The host of a URL (`https://n1.s3.example:443/x` -> `n1.s3.example`; IPv6 without brackets).
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The port a client of `url` connects to: the one it names, else 80 for `http` and 443 for every other
/// scheme (`https`, `libsql`). None when a port stands there that is no number.
pub fn port_of(url: &str) -> Option<u16> {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    // the colons inside of `[2001:db8::1]` are no ports
    let after_the_address = host.rsplit_once(']').map_or(host, |(_, rest)| rest);
    match after_the_address.split_once(':') {
        Some((_, port)) => port.parse().ok(),
        None if scheme.eq_ignore_ascii_case("http") => Some(80),
        None => Some(443),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_of_a_url_is_the_named_one_or_that_of_its_scheme() {
        for (url, port) in [
            ("libsql://db.example.com", Some(443)),
            ("https://db.example.com/a:7/b", Some(443)),
            ("http://127.0.0.1", Some(80)),
            ("libsql://127.0.0.1:8080?tls=0", Some(8080)),
            ("http://user:pw@[2001:db8::1]:8443/x", Some(8443)),
            ("https://[2001:db8::1]/x", Some(443)),
            ("db.example.com:9000", Some(9000)),
            ("https://db.example.com:nine", None),
            ("https://db.example.com:70000", None),
        ] {
            assert_eq!(port_of(url), port, "{url}");
        }
    }

    #[test]
    fn the_host_of_a_url_is_lower_case_without_port_user_or_brackets() {
        assert_eq!(
            host_of("https://N1.s3.Example:443/x").as_deref(),
            Some("n1.s3.example")
        );
        assert_eq!(
            host_of("http://u:p@[2001:db8::1]:9000/").as_deref(),
            Some("2001:db8::1")
        );
        assert_eq!(host_of("https:///x"), None);
    }

    /// A chunked answer: `chunks` of 8 bytes each and no length to look at before the body is read.
    fn chunked(chunks: usize) -> reqwest::Response {
        let parts: Vec<Result<bytes::Bytes, std::io::Error>> = (0..chunks)
            .map(|_| Ok(bytes::Bytes::from_static(b"01234567")))
            .collect();
        let body = reqwest::Body::wrap_stream(futures::stream::iter(parts));
        reqwest::Response::from(http::Response::new(body))
    }

    /// REVIEW28 B7-TS4: the over-cap assertions above were all met by the `Content-Length`
    /// precheck (a `Response::from(http::Response::new(body))` of a string carries its exact
    /// length), so the guard that matters - the streamed branch, for a chunked or lying body - ran
    /// in no test. A chunked answer has no length to precheck: it is cut at the cap by the
    /// running total (the words of that branch, not the precheck's), whole when it fits, and the
    /// precheck's words stay the precheck's.
    #[tokio::test]
    async fn b7_ts4_a_chunked_answer_is_cut_at_the_cap_by_the_streamed_branch() {
        assert_eq!(
            chunked(3).content_length(),
            None,
            "setup: nothing to precheck"
        );
        let cut = read_capped(chunked(3), 20).await.unwrap_err();
        assert_eq!(
            cut, "an answer over 20 bytes",
            "the streamed branch's words"
        );
        // the cap is on the running total, not on one chunk: 3 x 8 = 24 fits 24, not 23
        assert_eq!(read_capped(chunked(3), 24).await.unwrap().len(), 24);
        assert!(read_capped(chunked(3), 23).await.is_err());
        // and the precheck is still the precheck's, with its own words
        let sized = reqwest::Response::from(http::Response::new("0123456789abcdef"));
        let said = read_capped(sized, 10).await.unwrap_err();
        assert_eq!(said, "an answer of 16 bytes, over 10");
    }

    /// ARCH27 RF9: `Response::{bytes,text,json}` read any length. The capped readers refuse an
    /// answer past their cap and give one within it whole; clippy.toml refuses the uncapped ones,
    /// the unbounded channel and the client without timeouts.
    #[tokio::test]
    async fn rf9_answers_are_read_under_a_cap_and_clippy_refuses_the_uncapped_reads() {
        let answer = |body: &'static str| reqwest::Response::from(http::Response::new(body));
        let long = text_capped(answer("0123456789abcdef"), 10).await;
        assert!(long.unwrap_err().0.contains("over 10"));
        assert_eq!(text_capped(answer("0123"), 10).await.unwrap(), "0123");
        let v: serde_json::Value = json_capped(answer(r#"{"a":1}"#), 100).await.unwrap();
        assert_eq!(v["a"], 1);
        assert!(json_capped::<serde_json::Value>(answer("{"), 100)
            .await
            .is_err());
        let toml = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clippy.toml"),
        )
        .unwrap();
        for path in [
            "reqwest::Client::new",
            "reqwest::Response::bytes",
            "reqwest::Response::text",
            "reqwest::Response::json",
            "tokio::sync::mpsc::unbounded_channel",
        ] {
            assert!(
                toml.contains(&format!("path = \"{path}\"")),
                "{path} is allowed"
            );
        }
    }
}

/// A control database for the tests of a node's loops: it answers every statement as a database
/// does that is whole (no rows), that lacks what the statement names (`no such table`, `no such
/// column`) or that is down (HTTP 503), and its mode can change between two calls - the schema
/// applied between two reads, a replica that has not caught up.
#[cfg(test)]
pub(crate) mod control_double {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use azlin_proto::hrana::{Client, HttpPost};

    /// How the database answers.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Mode {
        /// Every statement reads: no rows.
        Whole,
        /// Every statement names a table the database lacks.
        LacksTable(&'static str),
        /// Every statement names a column the database lacks.
        LacksColumn(&'static str),
        /// The database's front answers 503.
        Down,
    }

    /// The database, shared by its clients.
    #[derive(Clone)]
    pub struct Control {
        mode: Arc<Mutex<Mode>>,
        asked: Arc<AtomicUsize>,
    }

    impl Control {
        pub fn new(mode: Mode) -> Control {
            Control {
                mode: Arc::new(Mutex::new(mode)),
                asked: Arc::new(AtomicUsize::new(0)),
            }
        }

        /// From the next request on, the database answers as `mode` says.
        pub fn set(&self, mode: Mode) {
            *self.mode.lock().unwrap_or_else(|p| p.into_inner()) = mode;
        }

        /// How many requests it was sent.
        pub fn asked(&self) -> usize {
            self.asked.load(Ordering::SeqCst)
        }

        /// A client of it with the bearer `token`.
        pub fn client(&self, token: Option<String>) -> Client<Control> {
            Client::new(self.clone(), "http://127.0.0.1:8080", token)
        }

        /// The client that the store of the server `node_id` has: it asks a program that has the token.
        pub fn store_client(&self, node_id: u64, token: Option<String>) -> super::ControlClient {
            use crate::s3d::node_rows::{program::Program, statement::Tests, Way};
            let program = Program::new(self.client(token), node_id, Tests::No);
            super::rows_client(Way::here(Arc::new(program)))
        }
    }

    impl HttpPost for Control {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            _body: Vec<u8>,
        ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            let mode = *self.mode.lock().unwrap_or_else(|p| p.into_inner());
            let close = r#"{"type":"ok","response":{"type":"close"}}"#;
            let answer = match mode {
                Mode::Whole => (
                    200,
                    format!(
                        r#"{{"results":[{{"type":"ok","response":{{"type":"execute","result":{{"cols":[],"rows":[]}}}}}},{close}]}}"#
                    ),
                ),
                Mode::LacksTable(t) => (200, error_answer(&format!("no such table: {t}"), close)),
                Mode::LacksColumn(c) => (200, error_answer(&format!("no such column: {c}"), close)),
                Mode::Down => (503, "unavailable".to_string()),
            };
            Box::pin(async move { Ok((answer.0, answer.1.into_bytes())) })
        }
    }

    /// A pipeline whose one statement failed with SQLite's `message`.
    fn error_answer(message: &str, close: &str) -> String {
        format!(
            r#"{{"results":[{{"type":"error","error":{{"message":"SQLite error: {message}","code":"SQLITE_ERROR"}}}},{close}]}}"#
        )
    }
}
