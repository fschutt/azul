//! How the requests to the storage leave the process: ureq with rustls and the pure-Rust
//! RustCrypto provider (exactly the HTTP client azul-layout builds for the apps, without
//! libazul), trusting the Mozilla roots. A signed request must not go anywhere else, so
//! redirects are not followed, and every status comes back as an answer.

use std::{sync::Arc, time::Duration};

use azul_storage::{HttpCall, HttpReply, Method, Transport};

/// A request (and its answer's body) may take this long at most.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// How long one DNS lookup may take.
pub const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(8);
/// An answer's body is at most this big (S3's largest single PUT).
pub const MAX_BODY: u64 = 5 * 1024 * 1024 * 1024;
/// How many hosts a transport remembers the key exchange group of: the nodes and the token servers
/// of one drive are a handful.
pub const TLS_MEMORY_HOSTS: usize = 64;

/// azlin-storage's [`Transport`] over ureq.
#[derive(Debug, Clone)]
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> UreqTransport {
        UreqTransport::new()
    }
}

impl UreqTransport {
    /// A transport that trusts the Mozilla roots.
    #[must_use]
    pub fn new() -> UreqTransport {
        UreqTransport::with_root_certs(ureq::tls::RootCerts::WebPki)
    }

    /// A transport that trusts `roots` (a test's throw-away root, or the Mozilla roots).
    #[must_use]
    pub fn with_root_certs(roots: ureq::tls::RootCerts) -> UreqTransport {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(Arc::new(rustls_rustcrypto::provider_hybrid()))
            .root_certs(roots)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(TIMEOUT))
            .timeout_resolve(Some(DNS_LOOKUP_TIMEOUT))
            .build();
        // The connector keeps one TLS configuration and the group each host took, so a host
        // without the first hybrid group costs its retry once (every request sets timeouts, and
        // ureq builds a configuration for each such request).
        let agent = ureq::Agent::with_parts(
            config,
            rustls_rustcrypto::ureq_connector::connector(TLS_MEMORY_HOSTS),
            ureq::unversioned::resolver::DefaultResolver::default(),
        );
        UreqTransport { agent }
    }
}

impl Transport for UreqTransport {
    /// The call's limits are the request's: its overall time, the times its body may take to
    /// send and its answer to arrive, and the bytes the answer may have.
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let url = call.url.as_str();
        let budget = call.budget();
        let response = match call.method {
            Method::Get | Method::Head | Method::Delete => {
                let mut request = match call.method {
                    Method::Get => self.agent.get(url),
                    Method::Head => self.agent.head(url),
                    _ => self.agent.delete(url),
                }
                .config()
                .timeout_global(Some(budget.overall))
                .timeout_recv_body(budget.recv_body)
                .build();
                for (name, value) in &call.headers {
                    request = request.header(name.as_str(), value.as_str());
                }
                request.call()
            }
            Method::Put | Method::Post | Method::Patch => {
                let mut request = match call.method {
                    Method::Put => self.agent.put(url),
                    Method::Post => self.agent.post(url),
                    _ => self.agent.patch(url),
                }
                .config()
                .timeout_global(Some(budget.overall))
                .timeout_send_body(budget.send_body)
                .timeout_recv_body(budget.recv_body)
                .build();
                for (name, value) in &call.headers {
                    request = request.header(name.as_str(), value.as_str());
                }
                if !call.content_type.is_empty() {
                    request = request.header("Content-Type", call.content_type.as_str());
                }
                request.send(&call.body[..])
            }
            other => return Err(format!("azdrive does not send {} requests", other.as_str())),
        }
        .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|v| (name.as_str().to_string(), v.to_string()))
            })
            .collect();
        let body = if call.method == Method::Head {
            Vec::new()
        } else {
            response
                .into_body()
                .into_with_config()
                .limit(MAX_BODY.min(budget.max_answer))
                .read_to_vec()
                .map_err(|e| e.to_string())?
        };
        Ok(HttpReply {
            status,
            headers,
            body,
        })
    }
}
