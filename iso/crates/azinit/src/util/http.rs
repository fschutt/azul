//! The native HTTP transport for the Hrana client (reqwest + rustls with the bundled webpki roots).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::hrana::{Client, HttpPost};

use super::dns::NodeResolver;

#[derive(Clone)]
pub struct Reqwest {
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
}

/// The HTTP client with the system's resolver (`getaddrinfo`): azctl and the tools.
pub fn build_client(timeout: Duration) -> reqwest::Client {
    build_client_with(timeout, None)
}

/// [`build_client`] with names resolved through `dns`: s3d passes the node's resolver (PLAN §4.8
/// "DNS": fallback resolvers and a serve-stale cache), so Turso, the token server and the release
/// mirror stay reachable when the primary resolvers fail.
pub fn build_client_with(timeout: Duration, dns: Option<&NodeResolver>) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(timeout)
        .connect_timeout(Duration::from_secs(10))
        .user_agent(format!("azctl/{}", azlin_proto::version()));
    if let Some(r) = dns {
        b = b.dns_resolver(Arc::new(r.clone()));
    }
    // `build` fails only when the TLS backend cannot be set up: rustls with the bundled webpki roots
    // and the process-wide aws-lc-rs provider (`install_crypto_provider`, first thing in main)
    b.build().expect("reqwest client")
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
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            Ok((status, bytes.to_vec()))
        })
    }
}

pub type ControlClient = Client<Reqwest>;

pub fn control_client(url: &str, token: Option<String>) -> ControlClient {
    control_client_with(url, token, None)
}

/// [`control_client`] resolving through `dns` (s3d: the node's resolver).
pub fn control_client_with(
    url: &str,
    token: Option<String>,
    dns: Option<&NodeResolver>,
) -> ControlClient {
    Client::new(
        Reqwest::with_resolver(Duration::from_secs(20), dns),
        url,
        token,
    )
}

/// Sends a SigV4-signed request (`azlin_proto::s3req`) and returns `(status, headers, body)`.
pub async fn send_signed(
    http: &reqwest::Client,
    r: azlin_proto::s3req::SignedRequest,
) -> Result<(u16, Vec<(String, String)>, Vec<u8>), String> {
    let method = reqwest::Method::from_bytes(r.method.as_bytes()).map_err(|e| e.to_string())?;
    let mut req = http.request(method, &r.url);
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    if !r.body.is_empty() {
        req = req.body(r.body);
    }
    let resp = req.send().await.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let body = resp.bytes().await.map_err(|e| e.to_string())?.to_vec();
    Ok((status, headers, body))
}
