//! The HTTP clients of the node and of azctl: reqwest with rustls and the bundled webpki roots.
//! They carry the Hrana client for Turso and the SigV4-signed S3 requests. Every answer is read
//! with a size cap.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::hrana::{Client, HttpPost};

use super::dns::NodeResolver;

/// The [`HttpPost`] transport the Hrana client sends through.
#[derive(Clone)]
pub struct Reqwest {
    /// Built with the timeout and resolver given to [`Reqwest::with_resolver`].
    client: reqwest::Client,
}

impl Reqwest {
    pub fn new(timeout: Duration) -> Self {
        Reqwest::with_resolver(timeout, None)
    }

    /// Names resolved through `dns` (s3d: the node's resolver); none: the system's.
    pub fn with_resolver(timeout: Duration, dns: Option<&NodeResolver>) -> Self {
        Reqwest {
            client: build_client_with(timeout, dns),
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
        Reqwest { client }
    }

    /// The transport for Turso's Platform API (api.turso.tech), which mints node tokens: it is
    /// served under the same Amazon roots as the databases, so it trusts only those.
    pub fn turso_platform(timeout: Duration) -> Self {
        Reqwest::trusting(timeout, None, &turso_platform_policy())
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
            reqwest::Client::new()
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
            let mut req = self
                .client
                .post(url)
                .header("content-type", "application/json")
                .body(body);
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let resp = req.send().await.map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let bytes = read_capped(resp, HRANA_BODY_MAX).await?;
            Ok((status, bytes.to_vec()))
        })
    }
}

/// The largest Turso answer a node or azctl reads, so a broken server cannot make it run out of
/// memory. The control poll's batch is far below it.
pub const HRANA_BODY_MAX: usize = 64 * 1024 * 1024;
/// The largest S3 answer `send_signed` reads (a cold bundle is 32 MiB, a remote chunk 4 MiB).
pub const S3_BODY_MAX: usize = 128 * 1024 * 1024;

/// Reads an answer up to `cap` bytes; past it an error (the `Content-Length` checked first).
pub async fn read_capped(mut resp: reqwest::Response, cap: usize) -> Result<bytes::Bytes, String> {
    if let Some(n) = resp.content_length() {
        if n > cap as u64 {
            return Err(format!("an answer of {n} bytes, over {cap}"));
        }
    }
    let mut buf = bytes::BytesMut::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if buf.len().saturating_add(chunk.len()) > cap {
            return Err(format!("an answer over {cap} bytes"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf.freeze())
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
    Client::new(
        Reqwest::trusting(Duration::from_secs(20), dns, &policy),
        url,
        token,
    )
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

/// `url` with its scheme and authority replaced by `base`'s, the path kept:
/// `https://b1.example/azlin-releases/v1/x` on `https://mirror.example` is
/// `https://mirror.example/azlin-releases/v1/x` (a mirror serves the same paths).
pub fn rebase(url: &str, base: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let (scheme, authority) = base.split_once("://")?;
    if scheme.is_empty() || authority.trim_end_matches('/').is_empty() {
        return None;
    }
    let path_at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if path_at == 0 {
        return None;
    }
    let path = rest.get(path_at..).filter(|p| !p.is_empty()).unwrap_or("/");
    Some(format!("{}{path}", base.trim_end_matches('/')))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_url_moves_to_another_base_with_its_path() {
        assert_eq!(
            rebase(
                "https://b1.s3.example/azlin-releases/v1/SHA256SUMS",
                "https://mirror.example"
            )
            .as_deref(),
            Some("https://mirror.example/azlin-releases/v1/SHA256SUMS")
        );
        assert_eq!(
            rebase(
                "https://b1.s3.example:8443/azlin-releases/v1/x?y=1",
                "https://mirror.example/"
            )
            .as_deref(),
            Some("https://mirror.example/azlin-releases/v1/x?y=1"),
            "the port goes with the authority, the query stays"
        );
        assert_eq!(
            rebase("https://b1.s3.example", "https://mirror.example").as_deref(),
            Some("https://mirror.example/")
        );
        assert_eq!(rebase("not a url", "https://mirror.example"), None);
        assert_eq!(rebase("https://b1.s3.example/x", "mirror.example"), None);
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
}
