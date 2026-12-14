//! How the requests to the storage leave the process: ureq with rustls and the pure-Rust
//! RustCrypto provider (exactly the HTTP client azul-layout builds for the apps, without
//! libazul), trusting the Mozilla roots. A signed request must not go anywhere else, so
//! redirects are not followed, and every status comes back as an answer.
//!
//! The client offers the hybrid key exchange groups only. A host that takes none of them is
//! refused with its name and the groups in the error, and is never reached with a classical group
//! by itself. A host that cannot do better is reached only when the caller names it
//! ([`UreqTransport::with_policy`], `azlin_tls::ClientTls::allowing`).

use std::time::Duration;

use azlin_tls::{agents::Agents, ClientTls};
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
    agents: Agents,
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

    /// A transport that trusts `roots` (a test's throw-away root, or the Mozilla roots), with the
    /// hybrid groups for every host.
    #[must_use]
    pub fn with_root_certs(roots: ureq::tls::RootCerts) -> UreqTransport {
        UreqTransport::with_policy(roots, ClientTls::strict())
    }

    /// A transport that trusts `roots` and reaches the hosts `tls` names with a classical group
    /// too (`ClientTls::allowing`: the host, why, who set it).
    #[must_use]
    pub fn with_policy(roots: ureq::tls::RootCerts, tls: ClientTls) -> UreqTransport {
        // The connector keeps one TLS configuration and the group each host took, so a host
        // without the first hybrid group costs its retry once (every request sets timeouts, and
        // ureq builds a configuration for each such request).
        let agents = Agents::new(tls, |provider| {
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(provider)
                .root_certs(roots.clone())
                .build();
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(TIMEOUT))
                .timeout_resolve(Some(DNS_LOOKUP_TIMEOUT))
                .build();
            ureq::Agent::with_parts(
                config,
                azlin_tls::agents::connector(TLS_MEMORY_HOSTS),
                ureq::unversioned::resolver::DefaultResolver::default(),
            )
        });
        UreqTransport { agents }
    }
}

impl UreqTransport {
    /// A transport for a certificate authority that is asked over ACME (`azproxy cert --acme`): the Mozilla roots, or, with
    /// `pem_roots`, only the certificates in that PEM text (the root of a test bed such as Pebble, which has a root of its own). With
    /// `classical_url` (the directory of the authority) the host of that address may also be reached with a classical key exchange
    /// group: the person said so for that name, and the reason is written on the log at each use (`ClientTls::allowing`). Without it the
    /// hybrid groups only are offered.
    ///
    /// # Errors
    ///
    /// A sentence for PEM text that holds no certificate or cannot be read, and for an address with no host or one the policy refuses.
    pub fn for_acme(pem_roots: Option<&[u8]>, classical_url: Option<&str>, now: u64) -> Result<UreqTransport, String> {
        let roots = match pem_roots {
            None => ureq::tls::RootCerts::WebPki,
            Some(pem) => {
                let mut certificates = Vec::new();
                for item in ureq::tls::parse_pem(pem) {
                    let item = item.map_err(|error| format!("the trust file is not PEM text: {error}"))?;
                    if let ureq::tls::PemItem::Certificate(certificate) = item {
                        certificates.push(certificate);
                    }
                }
                if certificates.is_empty() {
                    return Err("the trust file holds no certificate (a block that begins with -----BEGIN CERTIFICATE-----)".to_string());
                }
                ureq::tls::RootCerts::from(certificates)
            }
        };
        let mut tls = ClientTls::strict();
        if let Some(url) = classical_url {
            let host = azlin_tls::agents::host_of(url).ok_or_else(|| format!("{url} has no host that a classical key exchange can be allowed for"))?;
            let host = host.as_str();
            tls = tls
                .allowing(host, "the person gave --acme-classical for this certificate authority", "azproxy cert", now)
                .map_err(|error| format!("{host} cannot be allowed a classical key exchange: {error:?}"))?;
        }
        Ok(UreqTransport::with_policy(roots, tls))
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
                    Method::Get => self.agents.for_url(url).get(url),
                    Method::Head => self.agents.for_url(url).head(url),
                    _ => self.agents.for_url(url).delete(url),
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
                    Method::Put => self.agents.for_url(url).put(url),
                    Method::Post => self.agents.for_url(url).post(url),
                    _ => self.agents.for_url(url).patch(url),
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
        .map_err(|e| self.agents.describe(url, &e))?;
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
