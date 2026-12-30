//! How the requests to the storage leave the process: ureq with rustls and the pure-Rust
//! RustCrypto provider (exactly the HTTP client azul-layout builds for the apps, without
//! libazul), trusting the Mozilla roots without what the person has blocked. A signed request must not go anywhere else, so
//! redirects are not followed, and every status comes back as an answer.
//!
//! The client offers the hybrid key exchange groups only. A host that takes none of them is
//! refused with its name and the groups in the error, and is never reached with a classical group
//! by itself. A host that cannot do better is reached only when the caller names it
//! ([`UreqTransport::with_policy`], `azlin_tls::ClientTls::allowing`).

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use azlin_tls::{
    agents::Agents,
    trust::{Blocked, Trust},
    ClientTls,
};
use azul_storage::{HttpCall, HttpReply, Method, Transport};

/// A request (and its answer's body) may take this long at most.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// How long one DNS lookup may take.
pub const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(8);
/// How long the connection to a certificate authority may take to be made (the TCP connection; the whole request has the time its call
/// names, 30 seconds for the ACME client).
pub const ACME_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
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
    /// A transport that trusts the Mozilla roots without what the person has blocked for all programs of ours
    /// (`distrusted_roots` in the `trust` section of the shared config).
    #[must_use]
    pub fn new() -> UreqTransport {
        UreqTransport::believing(&Trust::public_of_this_person(), ClientTls::strict(), None, true)
    }

    /// A transport that trusts `roots` and nothing else (a test's throw-away root), with the hybrid groups
    /// for every host.
    #[must_use]
    pub fn with_root_certs(roots: ureq::tls::RootCerts) -> UreqTransport {
        UreqTransport::with_policy(roots, ClientTls::strict())
    }

    /// A transport that trusts `roots` and reaches the hosts `tls` names with a classical group
    /// too (`ClientTls::allowing`: the host, why, who set it).
    #[must_use]
    pub fn with_policy(roots: ureq::tls::RootCerts, tls: ClientTls) -> UreqTransport {
        UreqTransport::believing(&only(roots), tls, None, true)
    }

    /// The transport of a program that follows a link that a person gave it: the roots of [`UreqTransport::new`], the hybrid groups, and a host that
    /// resolves to an address of this computer or of a private network is refused when the connection is made, unless `private_ok`
    /// (the setting `link-private` of azproxy: the address that the name had when it was resolved is the one that is checked, so a
    /// name that answers differently the next time cannot pass).
    #[must_use]
    pub fn for_links(private_ok: bool) -> UreqTransport {
        UreqTransport::believing(&Trust::public_of_this_person(), ClientTls::strict(), None, private_ok)
    }

    /// [`UreqTransport::with_policy`] with the time the connection may take to be made (`None`: only the time of the whole request), and
    /// whether the addresses of this computer and of private networks may be connected to.
    fn believing(
        trust: &Trust,
        tls: ClientTls,
        connect: Option<Duration>,
        private_ok: bool,
    ) -> UreqTransport {
        // The connector keeps one TLS configuration and the group each host took, so a host
        // without the first hybrid group costs its retry once (every request sets timeouts, and
        // ureq builds a configuration for each such request).
        let make = move |tls| {
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .timeout_global(Some(TIMEOUT))
                .timeout_resolve(Some(DNS_LOOKUP_TIMEOUT))
                .timeout_connect(connect)
                .build();
            ureq::Agent::with_parts(
                config,
                azlin_tls::agents::connector(TLS_MEMORY_HOSTS),
                AddressGuard {
                    inner: ureq::unversioned::resolver::DefaultResolver::default(),
                    private_ok,
                },
            )
        };
        UreqTransport {
            agents: Agents::trusting(trust, tls, make),
        }
    }
}

/// The authorities `roots`, which a caller names itself, and no key blocked.
fn only(roots: ureq::tls::RootCerts) -> Trust {
    Trust {
        roots,
        blocked: Blocked::none(),
    }
}

impl UreqTransport {
    /// Why no server is believed now: the `trust` section of the shared config cannot be read.
    #[must_use]
    pub fn unreadable(&self) -> Option<String> {
        self.agents.unreadable()
    }

    /// The key exchange policy for a certificate authority that is asked over ACME: the hybrid groups for every host, and a classical
    /// group for the host of `directory_url` and for no other (`ClientTls::allowing`). Public authorities offer no hybrid group at the
    /// address of their directory (checked in the ledger row PQ-ACME), so this one host is the exception; every use of it is written on
    /// the log with its reason, as every allowance is.
    ///
    /// # Errors
    ///
    /// A sentence for an address with no host, or one the policy refuses.
    pub fn acme_policy(directory_url: &str, now: u64) -> Result<ClientTls, String> {
        let host = azlin_tls::agents::host_of(directory_url).ok_or_else(|| {
            format!("{directory_url} has no host that a classical key exchange can be allowed for")
        })?;
        ClientTls::strict()
            .allowing(
                host.as_str(),
                "the directory of the certificate authority takes no hybrid group (ACME, RFC 8555)",
                "azproxy acme",
                now,
            )
            .map_err(|error| {
                format!("{host} cannot be allowed a classical key exchange: {error:?}")
            })
    }

    /// A transport for the certificate authority at `directory_url`: the roots of [`UreqTransport::new`] and [`UreqTransport::acme_policy`].
    ///
    /// # Errors
    ///
    /// As [`UreqTransport::acme_policy`].
    pub fn for_acme(directory_url: &str, now: u64) -> Result<UreqTransport, String> {
        Ok(UreqTransport::believing(
            &Trust::public_of_this_person(),
            UreqTransport::acme_policy(directory_url, now)?,
            Some(ACME_CONNECT_TIMEOUT),
            true,
        ))
    }

    /// As [`UreqTransport::for_acme`] with the root of a test bed (Pebble has a root of its own) in place of the Mozilla roots. Only the
    /// tests and a program built with the feature `acme-test-roots` have it: a release build cannot trust another root.
    ///
    /// # Errors
    ///
    /// A sentence for text that holds no certificate, and the failures of [`UreqTransport::acme_policy`].
    #[cfg(any(test, feature = "acme-test-roots"))]
    pub fn for_acme_test_root(
        pem: &[u8],
        directory_url: &str,
        now: u64,
    ) -> Result<UreqTransport, String> {
        #[cfg(feature = "acme-test-roots")]
        azlin_build_marker::weakened!("acme-test-roots", "it-trusts-the-roots-of-a-test-bed");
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
        Ok(UreqTransport::believing(
            &only(ureq::tls::RootCerts::from(certificates)),
            UreqTransport::acme_policy(directory_url, now)?,
            Some(ACME_CONNECT_TIMEOUT),
            true,
        ))
    }
}

/// Whether `ip` is an address of this computer or of a network that is not the public internet: loopback, private (10/8, 172.16/12,
/// 192.168/16, fc00::/7), link-local (169.254/16, fe80::/10: the metadata service of a cloud machine is at 169.254.169.254), shared
/// address space (100.64/10), unspecified, multicast and reserved ranges. An IPv4 address inside an IPv6 address (`::ffff:a.b.c.d`,
/// NAT64 `64:ff9b::/96`, 6to4 `2002::/16`) is judged by the IPv4 address in it. The local-use NAT64 prefix `64:ff9b:1::/48` (RFC 8215) is local: it is
/// for networks of the operator and is not routed on the internet.
#[must_use]
pub fn is_local_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => local_v4(v4),
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(|| local_v6(v6), local_v4),
    }
}

fn local_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || a == 0
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b == 18 || b == 19))
        || a >= 240
}

fn local_v6(ip: Ipv6Addr) -> bool {
    let words = ip.segments();
    let inside = |high: u16, low: u16| {
        let [a, b] = high.to_be_bytes();
        let [c, d] = low.to_be_bytes();
        local_v4(Ipv4Addr::new(a, b, c, d))
    };
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (words[0] & 0xfe00) == 0xfc00
        || (words[0] & 0xffc0) == 0xfe80
        || (words[0] == 0x64 && words[1] == 0xff9b && words[2..6] == [0; 4] && inside(words[6], words[7]))
        || (words[0] == 0x64 && words[1] == 0xff9b && words[2] == 1)
        || (words[0] == 0x2002 && inside(words[1], words[2]))
}

/// The resolver of a transport that follows a link: what the system resolves, without the addresses of this computer and of private
/// networks (unless `private_ok`). It is the addresses that the connection is made to that are judged, so an answer of the name server
/// that changes between two lookups has no effect. A name that has only such addresses is refused with a sentence that names the
/// address and the setting.
#[derive(Debug)]
struct AddressGuard {
    inner: ureq::unversioned::resolver::DefaultResolver,
    private_ok: bool,
}

impl ureq::unversioned::resolver::Resolver for AddressGuard {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let found = self.inner.resolve(uri, config, timeout)?;
        if self.private_ok {
            return Ok(found);
        }
        let mut kept = self.empty();
        let mut refused = None;
        for address in found.iter() {
            if is_local_address(address.ip()) {
                refused.get_or_insert(address.ip());
            } else {
                kept.push(*address);
            }
        }
        match refused {
            Some(ip) if kept.is_empty() => Err(ureq::Error::Io(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("the name resolves to {ip}, an address of this computer or of a private network; the setting link-private=1 lets a link go there: azproxy set link-private=1 --proxy NAME"),
            ))),
            _ => Ok(kept),
        }
    }
}

impl Transport for UreqTransport {
    /// The call's limits are the request's: its overall time, the times its body may take to
    /// send and its answer to arrive, and the bytes the answer may have.
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let url = call.url.as_str();
        let budget = call.budget();
        let agents = &self.agents;
        let response = match call.method {
            Method::Get | Method::Head | Method::Delete => {
                let mut request = match call.method {
                    Method::Get => agents.for_url(url).get(url),
                    Method::Head => agents.for_url(url).head(url),
                    _ => agents.for_url(url).delete(url),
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
                    Method::Put => agents.for_url(url).put(url),
                    Method::Post => agents.for_url(url).post(url),
                    _ => agents.for_url(url).patch(url),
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
        .map_err(|e| agents.describe(url, &e))?;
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
