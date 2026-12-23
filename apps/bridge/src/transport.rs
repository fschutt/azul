//! How the bridge's requests to the drive and the token server leave the process: ureq with
//! rustls and the pure-Rust RustCrypto provider - exactly the HTTP client azul-layout builds
//! for the apps, without libazul - trusting the roots of Azlin's own hosts (`azul_storage::roots`; a test build: those of
//! the shared config's `trust` section, [`UreqTransport::trusting`]). Redirects are not followed (a signed S3
//! request must not go anywhere else) and every status comes back as an answer.
//!
//! DNS down: the drive's failover hands every transport the addresses of the nodes (and of the
//! block host) before each request ([`Transport::fallback_addresses`]); a name whose lookup
//! fails (or gives up after [`DNS_LOOKUP_TIMEOUT`]) is reached there, the request and TLS still
//! naming the host - what azul-layout's client does for the apps (its `FallbackResolver`, which
//! the bridge cannot link without libazul). A name without addresses fails with
//! [`azul_storage::transport::DNS_FAILED`] in front.

use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use azlin_tls::{
    agents::Agents,
    trust::{Blocked, Trust},
    ClientTls,
};
use azul_storage::{transport::DNS_FAILED, HttpCall, HttpReply, Method, Transport};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::NextTimeout,
};

/// A request (and its answer's body) may take this long.
pub const TIMEOUT: Duration = Duration::from_secs(120);
/// An answer's body is at most this big (S3's largest single PUT).
pub const MAX_BODY: u64 = 5 * 1024 * 1024 * 1024;
/// How long one DNS lookup may take before the fallback addresses are tried.
pub const DNS_LOOKUP_TIMEOUT: Duration = Duration::from_secs(8);
/// The most fallback addresses of one host (what ureq's resolver answers at most).
const MAX_ADDRESSES: usize = 16;
/// How many hosts a transport remembers the key exchange group of: the nodes and the token servers
/// of one drive are a handful.
pub const TLS_MEMORY_HOSTS: usize = 64;

/// Host (lowercase, no brackets) -> its fallback addresses, each with the port it names.
type Fallback = Arc<Mutex<BTreeMap<String, Vec<(IpAddr, Option<u16>)>>>>;

/// A host as its fallback addresses are kept under.
fn host_key(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

/// `192.0.2.7`, `2001:db8::1`, `[2001:db8::1]`, `192.0.2.7:8443`, `[2001:db8::1]:8443`.
fn parse_address(address: &str) -> Option<(IpAddr, Option<u16>)> {
    let address = address.trim();
    if let Ok(socket) = address.parse::<SocketAddr>() {
        return Some((socket.ip(), Some(socket.port())));
    }
    address
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
        .ok()
        .map(|ip| (ip, None))
}

/// A lookup that failed with no fallback address: its words start with [`DNS_FAILED`].
#[derive(Debug)]
struct DnsFailure(String);

impl std::fmt::Display for DnsFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DnsFailure {}

/// The system's lookup first; when it fails, the host's fallback addresses.
#[derive(Debug)]
struct FallbackResolver {
    inner: DefaultResolver,
    fallback: Fallback,
}

impl Resolver for FallbackResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let error = match self.inner.resolve(uri, config, timeout) {
            Ok(found) => return Ok(found),
            Err(error @ ureq::Error::BadUri(_)) => return Err(error),
            Err(error) => error,
        };
        let host = uri.host().map(host_key).unwrap_or_default();
        let known = self
            .fallback
            .lock()
            .ok()
            .and_then(|known| known.get(&host).cloned())
            .filter(|addresses| !addresses.is_empty());
        let Some(known) = known else {
            return Err(ureq::Error::Other(Box::new(DnsFailure(format!(
                "{DNS_FAILED}: {host} ({error})"
            )))));
        };
        let default_port = if uri.scheme_str() == Some("https") {
            443
        } else {
            80
        };
        let port = uri.port_u16().unwrap_or(default_port);
        let mut out = self.inner.empty();
        for (ip, named) in known.into_iter().take(MAX_ADDRESSES) {
            out.push(SocketAddr::new(ip, named.unwrap_or(port)));
        }
        Ok(out)
    }
}

/// A transport error in words; a lookup that failed starts with [`DNS_FAILED`]. A host that took
/// none of the hybrid groups is told with its name and the groups ([`Agents::describe`]).
fn error_text(agents: &Agents, url: &str, e: &ureq::Error) -> String {
    match e {
        ureq::Error::Other(inner) if inner.downcast_ref::<DnsFailure>().is_some() => {
            inner.to_string()
        }
        other => agents.describe(url, other),
    }
}

/// azlin-storage's [`Transport`] over ureq.
#[derive(Debug, Clone)]
pub struct UreqTransport {
    /// The hybrid groups only, for every host: the bridge talks to the Azlin service, which has
    /// them, and no host of it gets a classical group (there is no allowance to name).
    agents: Agents,
    /// Where a host is reached when its name does not resolve (the failover's addresses).
    fallback: Fallback,
    /// It trusts the Mozilla roots as they are ([`UreqTransport::new`]), not a set of its own.
    public_roots: bool,
    /// This is a TEST build (`azul_storage::trust::test_build`): a stack on this computer, under
    /// any name, may stand in for the service. A shipped bridge sends to Azlin hosts only.
    test_build: bool,
}

impl Default for UreqTransport {
    fn default() -> UreqTransport {
        UreqTransport::new()
    }
}

/// The root store of `pems` (PEM text, one or more certificates each): exactly these roots.
///
/// # Errors
///
/// An entry that does not parse, named by its place.
pub fn root_certs(pems: &[String]) -> Result<ureq::tls::RootCerts, String> {
    let certs = azmail_core::tls::certificates(pems)?
        .iter()
        .map(|cert| ureq::tls::Certificate::from_der(cert.as_ref()).to_owned())
        .collect();
    Ok(ureq::tls::RootCerts::Specific(Arc::new(certs)))
}

impl UreqTransport {
    /// A transport trusting the Mozilla roots.
    #[must_use]
    pub fn new() -> UreqTransport {
        UreqTransport {
            public_roots: true,
            ..UreqTransport::with_root_certs(Trust::public().roots)
        }
    }

    /// A transport trusting exactly the roots in `pems` (PEM text: the shared config's set,
    /// `TrustPems::certificates_pem`).
    ///
    /// # Errors
    ///
    /// A root that does not parse.
    pub fn trusting(pems: &[String]) -> Result<UreqTransport, String> {
        Ok(UreqTransport::with_root_certs(root_certs(pems)?))
    }

    /// A transport trusting `roots` ([`root_certs`]).
    #[must_use]
    pub fn with_root_certs(roots: ureq::tls::RootCerts) -> UreqTransport {
        let fallback = Fallback::default();
        // The hybrid groups only, for every host. One agent for the transport: the connector
        // keeps one TLS configuration and the group each host took, so a host without the first
        // hybrid group costs its retry once (every request sets timeouts, and ureq builds a
        // configuration for each such request).
        // `roots` is the shared config's set; what the person has blocked may also be an intermediate, which it does not have.
        let trust = Trust {
            roots,
            blocked: Blocked::of_this_person(),
        };
        let of_the_agent = fallback.clone();
        let agents = Agents::trusting(&trust, ClientTls::strict(), move |tls| {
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
                FallbackResolver {
                    inner: DefaultResolver::default(),
                    fallback: of_the_agent.clone(),
                },
            )
        });
        UreqTransport {
            agents,
            fallback,
            public_roots: false,
            test_build: azul_storage::trust::test_build(),
        }
    }
}

impl Transport for UreqTransport {
    fn trusts_public_roots(&self) -> bool {
        self.public_roots
    }

    /// The bridge talks to the Azlin service only: its token server and its drives' nodes. A
    /// shipped bridge's [`Transport::send`] refuses any other host.
    fn trust_class(&self) -> azul_storage::trust::TrustClass {
        azul_storage::trust::TrustClass::Azlin
    }

    /// The call's limits are the request's: its overall time, the times its body may take to
    /// send and its answer to arrive, and the bytes the answer may have (the bridge's own
    /// [`MAX_BODY`] at most).
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let url = call.url.as_str();
        // The Azlin class sends to the service's own hosts only (RF39 2c): an endpoint or a node
        // list that a file of the state folder names does not decide where the drive's signed
        // requests and its token go. The refusal comes before any connection.
        azul_storage::trust::admits(self.trust_class(), url, self.test_build)?;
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
            other => {
                return Err(format!(
                    "the bridge's HTTP client does not send {} requests",
                    other.as_str()
                ))
            }
        }
        .map_err(|e| azul_storage::trust::words_of_failure(self.trust_class(), error_text(&self.agents, url, &e)))?;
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

    /// This transport reaches `host` at `addresses` whenever its name does not resolve (the
    /// request and TLS still name `host`); `false` when no address was usable.
    fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
        let parsed: Vec<(IpAddr, Option<u16>)> =
            addresses.iter().filter_map(|a| parse_address(a)).collect();
        let host = host_key(host);
        if parsed.is_empty() || host.is_empty() {
            return false;
        }
        let Ok(mut known) = self.fallback.lock() else {
            return false;
        };
        let kept = known.entry(host).or_default();
        for address in parsed {
            if !kept.contains(&address) && kept.len() < MAX_ADDRESSES {
                kept.push(address);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;
    use crate::net::bind_loopback;

    /// A one-request HTTP server: answers `reply` and hands back the request it read.
    fn server(reply: &'static [u8]) -> (String, std::sync::mpsc::Receiver<Vec<u8>>) {
        let listener = bind_loopback(0).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = Vec::new();
            let mut buf = [0u8; 4096];
            // The head, then as much body as Content-Length says.
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..n]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            stream.write_all(reply).unwrap();
            let _ = tx.send(request);
        });
        (url, rx)
    }

    #[test]
    fn a_signed_put_goes_out_with_its_headers_and_body_and_any_status_comes_back() {
        let (url, requests) = server(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\nX-Amz-Request-Id: r1\r\n\r\ndenied");
        let call = HttpCall {
            method: Method::Put,
            url: format!("{url}/bucket/mail/Inbox/a.eml"),
            headers: vec![
                (String::from("x-amz-date"), String::from("20261001T083000Z")),
                (String::from("authorization"), String::from("AWS4-HMAC-SHA256 test")),
            ],
            body: b"message".to_vec(),
            content_type: String::from("message/rfc822"),
            limits: azul_storage::CallLimits::upload(),
        };
        let reply = UreqTransport::new().send(&call).unwrap();
        assert_eq!(reply.status, 403);
        assert_eq!(reply.body, b"denied");
        assert_eq!(reply.header("x-amz-request-id"), Some("r1"));
        let request = String::from_utf8(requests.recv().unwrap()).unwrap();
        let lower = request.to_ascii_lowercase();
        assert!(request.starts_with("PUT /bucket/mail/Inbox/a.eml HTTP/1.1\r\n"), "{request}");
        assert!(lower.contains("x-amz-date: 20261001t083000z"), "{request}");
        assert!(lower.contains("content-type: message/rfc822"), "{request}");
        assert!(request.ends_with("\r\n\r\nmessage"), "{request}");
    }

    #[test]
    fn a_redirect_is_not_followed_and_no_answer_is_an_error() {
        let (url, _requests) = server(b"HTTP/1.1 301 Moved Permanently\r\nLocation: http://192.0.2.1/x\r\nContent-Length: 0\r\n\r\n");
        let call = HttpCall {
            method: Method::Get,
            url: format!("{url}/x"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let reply = UreqTransport::new().send(&call).unwrap();
        assert_eq!(reply.status, 301);
        let nobody = HttpCall {
            url: String::from("http://127.0.0.1:1/x"),
            ..call
        };
        assert!(UreqTransport::new().send(&nobody).is_err());
    }

    /// RF39 2c: the bridge's transport is the Azlin class, and a SHIPPED bridge sends nothing to a
    /// host the service does not run - not the endpoint and not a node that a file of the state
    /// folder names: the drive's signed requests and its token stay with the service. The refusal
    /// comes before any connection. (This crate's tests are a test build, which may reach a stack
    /// on this computer, as the loopback servers above; the shipped rule is the same transport
    /// with that flag off.)
    #[test]
    fn a_shipped_bridge_sends_nothing_to_a_host_the_service_does_not_run() {
        let call = |url: &str| HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let shipped = UreqTransport {
            test_build: false,
            ..UreqTransport::new()
        };
        for url in [
            "https://evil.example/d-1/key",
            "https://azlin.io.evil.example/",
            "http://127.0.0.1:9000/d-1/key",
        ] {
            let why = shipped.send(&call(url)).unwrap_err();
            assert!(why.contains("not an Azlin host"), "{url}: {why}");
        }
        let why = shipped
            .send(&call("https://evil.example\\@b1.s3.azlin.io/d-1/key"))
            .unwrap_err();
        assert!(why.contains("names no host"), "{why}");
    }

    /// DNS down: a name that does not resolve is reached at the addresses the failover handed
    /// over (the request still names the host), and without them it fails as a DNS failure.
    #[test]
    fn a_name_that_does_not_resolve_is_reached_at_its_fallback_address_under_its_name() {
        let (url, requests) = server(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        let port = url.rsplit(':').next().unwrap().to_string();
        let call = HttpCall {
            method: Method::Get,
            url: format!("http://n2.azlin-dns-test.invalid:{port}/bucket/a.txt"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let transport = UreqTransport::new();
        let why = transport.send(&call).unwrap_err();
        assert!(
            azul_storage::transport::is_dns_failure(&why)
                && why.starts_with(azul_storage::transport::DNS_FAILED),
            "{why}"
        );
        assert!(!transport.fallback_addresses("n2.azlin-dns-test.invalid", &[String::from("no")]));
        assert!(transport.fallback_addresses("N2.azlin-dns-test.invalid", &[String::from("127.0.0.1")]));
        let reply = transport.send(&call).unwrap();
        assert_eq!(reply.status, 200);
        let request = String::from_utf8(requests.recv().unwrap()).unwrap();
        assert!(
            request
                .to_ascii_lowercase()
                .contains(&format!("host: n2.azlin-dns-test.invalid:{port}")),
            "the request still names the host: {request}"
        );
        assert!(
            UreqTransport::new().send(&call).is_err(),
            "another transport of its own knows no address"
        );
    }

    /// The bridge's requests trust the roots it is given: a server under a root outside them,
    /// or under one the set left out (distrusted), is refused at the handshake; one under a
    /// trusted root answers.
    #[test]
    fn a_server_outside_the_trusted_roots_is_refused_and_one_inside_answers() {
        use azul_core::tls_testing::{serve_tls, TestCa};
        let a = TestCa::new("azul test root A");
        let b = TestCa::new("azul test root B");
        let (port, seen) = serve_tls(b.server_for_loopback());
        let call = HttpCall {
            method: Method::Get,
            url: format!("https://127.0.0.1:{port}/bucket"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let only_a = UreqTransport::trusting(std::slice::from_ref(&a.cert_pem)).expect("a");
        assert!(only_a.send(&call).is_err(), "b's server is outside the set");
        assert!(seen.recv().expect("seen").is_err(), "refused in the handshake");
        // The shared config's set "a and b, b distrusted", as the CLI hands it over.
        let pems = azul_appkit::azlin_config::TrustPems {
            pinned: Some(vec![a.cert_pem.clone(), b.cert_pem.clone()]),
            distrusted: vec![b.cert_pem.clone()],
        }
        .certificates_pem()
        .expect("the set");
        assert!(UreqTransport::trusting(&pems).expect("set").send(&call).is_err());
        assert!(seen.recv().expect("seen").is_err(), "b is distrusted");
        let only_b = UreqTransport::trusting(std::slice::from_ref(&b.cert_pem)).expect("b");
        assert_eq!(only_b.send(&call).expect("trusted").status, 200);
    }

    /// The roots come from the shared config's set; the client itself has to ask for the blocked keys.
    #[test]
    fn it_follows_what_the_person_has_blocked() {
        use azul_core::tls_testing::{serve_tls, TestCa};
        azlin_trust::testing::follows_the_shared_config(module_path!(), "it_follows_what_the_person_has_blocked", || {
            let ca = TestCa::new("azlin test bridge");
            let (port, _seen) = serve_tls(ca.server_for_loopback());
            let call = HttpCall {
                method: Method::Get,
                url: format!("https://127.0.0.1:{port}/bucket"),
                headers: Vec::new(),
                body: Vec::new(),
                content_type: String::new(),
                limits: azul_storage::CallLimits::json(),
            };
            UreqTransport::trusting(&[ca.cert_pem.clone()]).expect("the root").send(&call).is_ok()
        });
    }

    /// The bridge talks to the Azlin service only, and the service has the post-quantum groups: a
    /// host without them is refused, with the host and the groups named, and never reached
    /// with a classical group.
    #[test]
    fn a_host_without_hybrid_groups_is_refused_with_the_host_and_the_groups() {
        use azul_core::tls_testing::{serve_tls_classical_only, TestCa};
        let ca = TestCa::new("azul test root bridge classical");
        let (port, seen) = serve_tls_classical_only(ca.server_for_loopback());
        let call = HttpCall {
            method: Method::Get,
            url: format!("https://127.0.0.1:{port}/bucket"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let transport = UreqTransport::trusting(std::slice::from_ref(&ca.cert_pem)).expect("the root");
        let Err(refused) = transport.send(&call) else {
            panic!("a host with no hybrid group is refused");
        };
        assert!(refused.contains("127.0.0.1"), "the host: {refused}");
        assert!(refused.contains("SecP384r1MLKEM1024") && refused.contains("X25519MLKEM768"), "the groups: {refused}");
        assert!(seen.recv().expect("seen").is_err(), "no request was read");
    }

    /// Every request of the bridge sets its own timeouts, which makes ureq build a TLS
    /// configuration for it. A host that knows `X25519MLKEM768` only is sent a `HelloRetryRequest`
    /// by the first request; the next ones start with the group the host took.
    #[test]
    fn a_second_request_starts_with_the_group_the_first_one_ended_with() {
        use azul_core::tls_testing::{serve_tls_group_only, TestCa};
        const X25519_MLKEM768: u16 = 0x11EC;
        let ca = TestCa::new("azul test root memory");
        let (port, _seen, group, retried) =
            serve_tls_group_only(ca.server_for_loopback(), X25519_MLKEM768);
        let call = HttpCall {
            method: Method::Get,
            url: format!("https://127.0.0.1:{port}/bucket"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let transport = UreqTransport::trusting(std::slice::from_ref(&ca.cert_pem)).expect("the root");
        for round in 0..3 {
            assert_eq!(transport.send(&call).expect("the host answers").status, 200);
            assert_eq!(group.recv().expect("group"), X25519_MLKEM768, "round {round}");
            assert_eq!(retried.recv().expect("retry"), round == 0, "round {round}");
        }
        // A copy of the transport shares the agent, so the memory.
        assert_eq!(transport.clone().send(&call).expect("answers").status, 200);
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
        assert!(!retried.recv().expect("retry"), "the copy remembers too");
        // Another transport has an agent of its own: it knows nothing of the host.
        let other = UreqTransport::trusting(std::slice::from_ref(&ca.cert_pem)).expect("the root");
        assert_eq!(other.send(&call).expect("answers").status, 200);
        assert_eq!(group.recv().expect("group"), X25519_MLKEM768);
        assert!(retried.recv().expect("retry"), "a new transport starts without the memory");
    }

    /// SEC-9: a server under another authority than the ones of Azlin's hosts fails the handshake, also when the person's
    /// own configuration trusts that authority.
    #[test]
    fn a_certificate_of_another_authority_opens_no_connection_whatever_the_settings_say() {
        use azul_core::tls_testing::{serve_tls, TestCa};
        let ours = TestCa::new("the authority of our hosts");
        let other = TestCa::new("another public authority");
        let named = vec![ours.cert_pem.clone(), other.cert_pem.clone()];
        let roots = crate::cli::service_roots(Some(&[&ours.cert_pem]), named.clone());
        let shipped = UreqTransport::trusting(&roots).expect("ours");
        let call = |port: u16| HttpCall {
            method: Method::Get,
            url: format!("https://127.0.0.1:{port}/bucket"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let (forged, seen) = serve_tls(other.server_for_loopback());
        let why = shipped.send(&call(forged)).unwrap_err();
        assert!(azul_storage::trust::is_not_azlins_certificate(&why), "it says why: {why}");
        assert!(seen.recv().expect("seen").is_err(), "refused in the handshake");
        let (real, _seen) = serve_tls(ours.server_for_loopback());
        assert_eq!(shipped.send(&call(real)).expect("ours").status, 200);
        assert!(!shipped.trusts_public_roots());
        // A test build has no roots of its own: the ones of the run.
        assert_eq!(crate::cli::service_roots(None, named.clone()), named);
        // The ones that ship parse here too.
        let ships: Vec<String> = azul_storage::roots::AZLIN_ROOT_PEMS.iter().map(|pem| (*pem).to_string()).collect();
        assert!(root_certs(&ships).is_ok());
    }
}
