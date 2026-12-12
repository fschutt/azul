//! azlin-cloud-api: the `azcloud` command line and the two transports it plugs into azlin-cloud-kit,
//! which holds everything else (the account, the state folder, the settings, the bucket, the
//! sync, the links):
//!
//! - [`https::HttpsTransport`]: azlin-storage's `Transport` over reqwest (the apps send through
//!   azul's HTTP client instead; the command line links no libazul).
//! - [`iroh_lane::IrohLane`] (feature `iroh`): the kit's `IrohDialer` - "S3 over iroh", the
//!   same signed requests on a QUIC stream to a node, through azlin-client's iroh transport;
//!   the kit probes it and falls back to HTTPS.
//!
//! Both run their futures on the command line's one tokio runtime and block the calling thread
//! until the answer is there: the kit's calls are blocking, made from the main thread and the
//! kit's own threads, never from inside the runtime.

use std::time::Duration;

use azcloud_kit::settings::OsDirs;
use azul_storage::{HttpCall, HttpReply, Transport};
use tokio::runtime::Handle;

/// How long one HTTPS request may take (a part of a big upload included).
pub const HTTPS_TIMEOUT: Duration = Duration::from_secs(120);

/// This user's OS folders (azul's `FilePath` returns the same ones: both use `dirs`), so the
/// data root here is the one the apps write.
#[must_use]
pub fn os_dirs() -> OsDirs {
    OsDirs {
        home: dirs::home_dir(),
        config: dirs::config_dir(),
        data: dirs::data_dir(),
    }
}

/// The reply parts of a transport answer.
fn reply_of(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> HttpReply {
    HttpReply {
        status,
        headers,
        body,
    }
}

pub mod https {
    //! HTTPS (and HTTP to this computer) through reqwest, blocking on the runtime.
    //!
    //! DNS down: the drive's failover hands the transport every node's addresses (and the block
    //! host's) before each request; a request whose connection fails - the name did not resolve
    //! within the connect time, or its address does not answer - is sent once more through a
    //! client that reaches each of those hosts at its addresses (reqwest's `resolve_to_addrs`),
    //! the request and TLS still naming the host.

    use std::{
        collections::BTreeMap,
        net::{IpAddr, SocketAddr},
        sync::{Arc, Mutex, PoisonError},
    };

    use azul_storage::transport::DNS_FAILED;

    use super::*;

    /// How long a connection may take to come up (the name's lookup included) before the
    /// request goes to the host's fallback addresses.
    pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    /// The most fallback addresses of one host.
    const MAX_ADDRESSES: usize = 16;

    /// The hosts reached at known addresses, and the client that does.
    #[derive(Default)]
    struct Pinned {
        /// Host (lowercase, no brackets) -> its addresses (port 0: the URL's).
        addresses: BTreeMap<String, Vec<SocketAddr>>,
        /// A client with every host above resolved to its addresses; `None` until the next
        /// request that needs it after they changed.
        client: Option<reqwest::Client>,
    }

    /// reqwest's client on the command line's runtime, as azlin-storage's blocking `Transport`.
    #[derive(Clone)]
    pub struct HttpsTransport {
        client: reqwest::Client,
        runtime: Handle,
        timeout: Duration,
        /// The roots every client of the run trusts (the shared config's set); `None`:
        /// reqwest's compiled-in Mozilla roots.
        roots: Option<Arc<Vec<reqwest::Certificate>>>,
        /// Shared by every clone (every bucket and token server call of the run).
        pinned: Arc<Mutex<Pinned>>,
        /// This is a TEST build (`azul_storage::trust::test_build`): a stack on this computer,
        /// under any name, may stand in for the service. A shipped `azcloud` sends to Azlin
        /// hosts only.
        test_build: bool,
    }

    /// The client of the run: `timeout` per request, [`CONNECT_TIMEOUT`] to connect, trusting
    /// exactly `roots` when there are (the compiled-in ones dropped).
    fn builder(
        timeout: Duration,
        roots: Option<&Arc<Vec<reqwest::Certificate>>>,
    ) -> reqwest::ClientBuilder {
        // No redirect is followed (RF39 2c): the Azlin service answers itself, and a signed
        // request and a drive token go where they were sent and nowhere else - a 3xx is the
        // answer, as the bridge's transport has it.
        let mut builder = reqwest::Client::builder()
            .timeout(timeout)
            .connect_timeout(CONNECT_TIMEOUT)
            .pool_max_idle_per_host(32)
            .redirect(reqwest::redirect::Policy::none());
        if let Some(roots) = roots {
            builder = builder.tls_built_in_root_certs(false);
            for root in roots.iter() {
                builder = builder.add_root_certificate(root.clone());
            }
        }
        builder
    }

    /// A host as its addresses are kept under.
    fn host_key(host: &str) -> String {
        host.trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_ascii_lowercase()
    }

    /// `192.0.2.7`, `2001:db8::1`, `[2001:db8::1]`, `192.0.2.7:8443` (port 0: the URL's).
    fn parse_address(address: &str) -> Option<SocketAddr> {
        let address = address.trim();
        if let Ok(socket) = address.parse::<SocketAddr>() {
            return Some(socket);
        }
        address
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .ok()
            .map(|ip| SocketAddr::new(ip, 0))
    }

    /// The host of a URL, lowercase, without brackets or port.
    fn host_of(url: &str) -> Option<String> {
        reqwest::Url::parse(url)
            .ok()?
            .host_str()
            .map(host_key)
            .filter(|h| !h.is_empty())
    }

    /// An error with its causes; one whose name did not resolve starts with [`DNS_FAILED`].
    fn error_text(e: &reqwest::Error) -> String {
        let mut text = e.to_string();
        let mut source = std::error::Error::source(e);
        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("dns error") || lower.contains("failed to lookup address") {
            format!("{DNS_FAILED}: {text}")
        } else {
            text
        }
    }

    impl HttpsTransport {
        /// A client whose requests take at most `timeout`, run on `runtime`.
        ///
        /// # Errors
        ///
        /// When the HTTP client cannot be built.
        pub fn new(runtime: Handle, timeout: Duration) -> anyhow::Result<HttpsTransport> {
            HttpsTransport::trusting(runtime, timeout, None)
        }

        /// [`HttpsTransport::new`] trusting exactly the roots in `pems` (PEM text, one
        /// certificate each: the shared config's set, `TrustPems::certificates_pem`); `None`:
        /// the compiled-in Mozilla roots.
        ///
        /// # Errors
        ///
        /// A root that does not parse, or when the HTTP client cannot be built.
        pub fn trusting(
            runtime: Handle,
            timeout: Duration,
            pems: Option<&[String]>,
        ) -> anyhow::Result<HttpsTransport> {
            azlin_client::install_crypto_provider();
            let roots = match pems {
                Some(pems) => Some(Arc::new(
                    pems.iter()
                        .enumerate()
                        .map(|(i, pem)| {
                            reqwest::Certificate::from_pem(pem.as_bytes())
                                .map_err(|e| anyhow::anyhow!("trusted root {i} does not parse: {e}"))
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?,
                )),
                None => None,
            };
            let client = builder(timeout, roots.as_ref()).build()?;
            Ok(HttpsTransport {
                client,
                runtime,
                timeout,
                roots,
                pinned: Arc::new(Mutex::new(Pinned::default())),
                test_build: azul_storage::trust::test_build(),
            })
        }

        /// This transport with the build's choice as an argument (the tests of the host rule set
        /// both).
        #[cfg(test)]
        pub(crate) fn with_test_build(mut self, test_build: bool) -> HttpsTransport {
            self.test_build = test_build;
            self
        }

        /// The client that reaches `url`'s host at its fallback addresses, when it has any.
        fn pinned_client(&self, url: &str) -> Option<reqwest::Client> {
            let host = host_of(url)?;
            let mut pinned = self.pinned.lock().unwrap_or_else(PoisonError::into_inner);
            if !pinned.addresses.contains_key(&host) {
                return None;
            }
            if pinned.client.is_none() {
                let mut builder = builder(self.timeout, self.roots.as_ref());
                for (host, addresses) in &pinned.addresses {
                    builder = builder.resolve_to_addrs(host, addresses);
                }
                pinned.client = builder.build().ok();
            }
            pinned.client.clone()
        }

        /// `call` through `client`.
        async fn send_with(
            client: &reqwest::Client,
            call: &HttpCall,
        ) -> Result<HttpReply, reqwest::Error> {
            let method = reqwest::Method::from_bytes(call.method.as_str().as_bytes())
                .unwrap_or(reqwest::Method::GET);
            let budget = call.budget();
            let mut request = client.request(method, &call.url).timeout(budget.overall);
            for (name, value) in &call.headers {
                request = request.header(name, value);
            }
            if !call.content_type.is_empty() {
                request = request.header("content-type", &call.content_type);
            }
            if !call.body.is_empty() {
                request = request.body(call.body.clone());
            }
            let response = request.send().await?;
            let status = response.status().as_u16();
            let headers = response
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                .collect();
            let body = response.bytes().await?.to_vec();
            Ok(reply_of(status, headers, body))
        }
    }

    impl Transport for HttpsTransport {
        fn trusts_public_roots(&self) -> bool {
            self.roots.is_none()
        }

        /// The command line talks to the Azlin service only: its token server and its drives'
        /// nodes (its TLS roots are its own, `self.roots`).
        fn trust_class(&self) -> azul_storage::trust::TrustClass {
            azul_storage::trust::TrustClass::Azlin
        }

        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            // The Azlin class sends to the service's own hosts only (RF39 2c): an endpoint or a
            // node list that a file of the state folder names does not decide where the drive's
            // signed requests and its token go. reqwest's parser reads a backslash as a slash,
            // so an address it would send elsewhere than a plain split says names no host. The
            // refusal comes before any connection.
            azul_storage::trust::admits(self.trust_class(), &call.url, self.test_build)?;
            reqwest::Method::from_bytes(call.method.as_str().as_bytes())
                .map_err(|e| e.to_string())?;
            let first = self.runtime.block_on(Self::send_with(&self.client, call));
            let reply = match first {
                Ok(reply) => Ok(reply),
                // No connection came up: the host at its known addresses, if it has any.
                Err(e) if e.is_connect() => match self.pinned_client(&call.url) {
                    Some(pinned) => self
                        .runtime
                        .block_on(Self::send_with(&pinned, call))
                        .map_err(|again| error_text(&again)),
                    None => Err(error_text(&e)),
                },
                Err(e) => Err(error_text(&e)),
            }?;
            // The answer may weigh what the call allows, no more.
            let max = call.budget().max_answer;
            if reply.body.len() as u64 > max {
                return Err(format!(
                    "the answer has {} bytes, more than the {max} this call takes",
                    reply.body.len()
                ));
            }
            Ok(reply)
        }

        /// Every clone reaches `host` at `addresses` when its connection does not come up (the
        /// request and TLS still name `host`); `false` when no address was usable.
        fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
            let parsed: Vec<SocketAddr> =
                addresses.iter().filter_map(|a| parse_address(a)).collect();
            let host = host_key(host);
            if parsed.is_empty() || host.is_empty() {
                return false;
            }
            let mut pinned = self.pinned.lock().unwrap_or_else(PoisonError::into_inner);
            let kept = pinned.addresses.entry(host).or_default();
            let mut changed = false;
            for address in parsed {
                if !kept.contains(&address) && kept.len() < MAX_ADDRESSES {
                    kept.push(address);
                    changed = true;
                }
            }
            if changed {
                pinned.client = None;
            }
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::mpsc,
        time::Duration,
    };

    use azul_storage::{transport::is_dns_failure, HttpCall, Method, Transport};

    use super::{https::HttpsTransport, HTTPS_TIMEOUT};

    /// An HTTP server on this computer answering `ok` to one request; the request's head lines.
    fn server() -> (u16, mpsc::Receiver<Vec<String>>) {
        server_replying(String::from(
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        ))
    }

    /// An HTTP server on this computer sending `reply` to one request; the request's head lines.
    fn server_replying(reply: String) -> (u16, mpsc::Receiver<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                head.push(line.trim_end().to_string());
            }
            let _ = stream.write_all(reply.as_bytes());
            let _ = tx.send(head);
        });
        (port, rx)
    }

    /// RF39 2c: the command line's transport is the Azlin class, and a SHIPPED `azcloud` sends
    /// nothing to a host the service does not run - not the endpoint and not a node that a file of
    /// the state folder names: the drive's signed requests and its token stay with the service.
    /// The refusal comes before any connection. reqwest's parser reads a backslash as a slash
    /// (the last address goes to evil.example): it names no host. (This crate's tests are a test
    /// build, which may reach a stack on this computer, as the servers below; the shipped rule is
    /// the same transport with that flag off.)
    #[test]
    fn a_shipped_command_line_sends_nothing_to_a_host_the_service_does_not_run() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let shipped = HttpsTransport::new(runtime.handle().clone(), HTTPS_TIMEOUT)
            .unwrap()
            .with_test_build(false);
        let call = |url: &str| HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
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

    /// RF39 2c: a signed request and a drive token go where they were sent. A redirect from an
    /// Azlin host is the answer (the 303 itself) and is not followed - the second server hears
    /// nothing (reqwest follows ten by default).
    #[test]
    fn a_redirect_is_the_answer_and_is_not_followed() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let transport = HttpsTransport::new(runtime.handle().clone(), HTTPS_TIMEOUT).unwrap();
        let (elsewhere, elsewhere_heard) = server();
        let (moved, _) = server_replying(format!(
            "HTTP/1.1 303 See Other\r\nLocation: http://127.0.0.1:{elsewhere}/moved\r\nContent-Length: 0\r\n\r\n"
        ));
        let call = HttpCall {
            method: Method::Get,
            url: format!("http://127.0.0.1:{moved}/x"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let reply = transport.send(&call).unwrap();
        assert_eq!(reply.status, 303, "the redirect is the answer");
        assert!(
            elsewhere_heard
                .recv_timeout(Duration::from_millis(500))
                .is_err(),
            "the redirect was followed to port {elsewhere}"
        );
    }

    /// DNS down: a node whose name does not resolve is reached at the addresses the failover
    /// hands the transport (reqwest's resolve_to_addrs), the request still naming the host.
    #[test]
    fn a_name_that_does_not_resolve_is_reached_at_its_fallback_address_under_its_name() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let transport = HttpsTransport::new(runtime.handle().clone(), HTTPS_TIMEOUT).unwrap();
        let (port, heads) = server();
        let call = HttpCall {
            method: Method::Get,
            url: format!("http://n2.azlin-dns-test.invalid:{port}/d-1/a.txt"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let why = transport.send(&call).unwrap_err();
        assert!(is_dns_failure(&why), "{why}");
        assert!(!transport.fallback_addresses("n2.azlin-dns-test.invalid", &[String::from("no")]));
        assert!(
            transport.fallback_addresses("n2.azlin-dns-test.invalid", &[String::from("127.0.0.1")])
        );
        let reply = transport.clone().send(&call).unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, b"ok");
        let head = heads.recv().unwrap();
        assert!(
            head.iter()
                .any(|l| l.eq_ignore_ascii_case(&format!("host: n2.azlin-dns-test.invalid:{port}"))),
            "{head:?}"
        );
    }
}

#[cfg(feature = "iroh")]
pub mod iroh_lane {
    //! S3 over iroh: the kit's `IrohDialer`, through azlin-client's iroh transport (one HTTP/1.1
    //! request and its answer per QUIC stream, to a node reached by its Ed25519 id).

    use anyhow::anyhow;
    use azcloud_kit::transport::{IrohDialer, IrohTarget};
    use azlin_proto::s3req::SignedRequest;

    use super::*;

    /// Dials nodes on the command line's runtime.
    pub struct IrohLane {
        runtime: Handle,
        /// The roots the endpoint's relays and address lookup trust; `None`: iroh's
        /// compiled-in Mozilla roots.
        roots: Option<Vec<rustls_pki_types::CertificateDer<'static>>>,
    }

    impl IrohLane {
        #[must_use]
        pub fn new(runtime: Handle) -> IrohLane {
            IrohLane { runtime, roots: None }
        }

        /// The lane whose endpoints trust exactly the roots in `pems` (PEM text: the shared
        /// config's set) for their relays and address lookup. Iroh's own connections are
        /// authenticated by the nodes' keys and need no authority.
        ///
        /// # Errors
        ///
        /// A root that does not parse.
        pub fn trusting(mut self, pems: &[String]) -> anyhow::Result<IrohLane> {
            use rustls_pki_types::{pem::PemObject, CertificateDer};
            let mut certs = Vec::new();
            for (i, pem) in pems.iter().enumerate() {
                certs.push(
                    CertificateDer::from_pem_slice(pem.as_bytes())
                        .map_err(|e| anyhow!("trusted root {i} does not parse: {e:?}"))?,
                );
            }
            self.roots = Some(certs);
            Ok(self)
        }
    }

    impl IrohDialer for IrohLane {
        fn dial(
            &self,
            target: &IrohTarget,
            relay: Option<&str>,
        ) -> Result<Box<dyn Transport>, String> {
            let node = iroh_addr(target, relay).map_err(|e| format!("{e:#}"))?;
            let endpoint = self
                .runtime
                .block_on(iroh_endpoint(relay, self.roots.clone()))
                .map_err(|e| format!("{e:#}"))?;
            Ok(Box::new(IrohTransport {
                endpoint,
                node,
                runtime: self.runtime.clone(),
            }))
        }
    }

    /// One endpoint and the node it dials; dropped = the endpoint closed (a goodbye to the
    /// node instead of a timeout on its side).
    struct IrohTransport {
        endpoint: iroh::Endpoint,
        node: iroh::EndpointAddr,
        runtime: Handle,
    }

    impl Transport for IrohTransport {
        /// It dials a node of an Azlin drive.
        fn trust_class(&self) -> azul_storage::trust::TrustClass {
            azul_storage::trust::TrustClass::Azlin
        }

        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            let mut headers = call.headers.clone();
            if !call.content_type.is_empty() {
                headers.push((String::from("content-type"), call.content_type.clone()));
            }
            let request = SignedRequest {
                method: call.method.as_str().to_string(),
                url: call.url.clone(),
                headers,
                body: call.body.clone(),
            };
            let (status, headers, body) = self
                .runtime
                .block_on(azlin_client::iroh_transport::send(
                    &self.endpoint,
                    self.node.clone(),
                    request,
                ))
                .map_err(|e| format!("{e:#}"))?;
            Ok(reply_of(status, headers, body))
        }
    }

    impl Drop for IrohTransport {
        fn drop(&mut self) {
            let endpoint = self.endpoint.clone();
            let _ = self.runtime.block_on(async move { endpoint.close().await });
        }
    }

    /// The client endpoint with the configured relay: `default` = n0's relays and
    /// discovery (`presets::N0`), an address = that relay only, `off` (or none) =
    /// no relay, direct addresses only.
    async fn iroh_endpoint(
        relay: Option<&str>,
        roots: Option<Vec<rustls_pki_types::CertificateDer<'static>>>,
    ) -> anyhow::Result<iroh::Endpoint> {
        use iroh::endpoint::presets;
        let builder = match relay {
            Some("default") => iroh::Endpoint::builder(presets::N0),
            Some("off") | None => {
                iroh::Endpoint::builder(presets::Minimal).relay_mode(iroh::RelayMode::Disabled)
            }
            Some(url) => {
                let url: iroh::RelayUrl = url
                    .parse()
                    .map_err(|e| anyhow!("the relay {url} is no relay address: {e}"))?;
                iroh::Endpoint::builder(presets::Minimal).relay_mode(iroh::RelayMode::custom([url]))
            }
        };
        let builder = match roots {
            Some(roots) => builder.ca_tls_config(iroh::tls::CaTlsConfig::custom_roots(roots)),
            None => builder,
        };
        builder
            .bind()
            .await
            .map_err(|e| anyhow!("the iroh endpoint cannot start: {e}"))
    }

    /// The node's address: its id, every UDP socket the node list names (`iroh_addrs`), and
    /// the relay when one is configured. A node's own relay is its home relay too, and with no
    /// address lookup (anything but `default`) the dial has nothing else to go by: a node behind
    /// NAT, or a VM whose sockets are inside the guest, is only reachable there.
    fn iroh_addr(target: &IrohTarget, relay: Option<&str>) -> anyhow::Result<iroh::EndpointAddr> {
        let id: iroh::EndpointId = target
            .id
            .trim()
            .parse()
            .map_err(|e| anyhow!("{} is no iroh endpoint id: {e}", target.id))?;
        let mut addr = iroh::EndpointAddr::new(id);
        for socket in target
            .addrs
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            let socket: std::net::SocketAddr = socket
                .parse()
                .map_err(|e| anyhow!("{socket} is no ip:port: {e}"))?;
            addr = addr.with_ip_addr(socket);
        }
        if let Some(url) = relay.filter(|r| !matches!(*r, "off" | "default")) {
            let url: iroh::RelayUrl = url
                .parse()
                .map_err(|e| anyhow!("the relay {url} is no relay address: {e}"))?;
            addr = addr.with_relay_url(url);
        }
        Ok(addr)
    }

    /// HTTPS trusts the roots the shared config names: a server under a root outside them, or
    /// under one the set left out (distrusted), is refused at the handshake; one under a
    /// trusted root answers.
    #[test]
    fn a_server_outside_the_trusted_roots_is_refused_and_one_inside_answers() {
        use azul_core::tls_testing::{serve_tls, TestCa};
        use azul_storage::Method;

        use crate::https::HttpsTransport;
        let a = TestCa::new("azul test root A");
        let b = TestCa::new("azul test root B");
        let (port, seen) = serve_tls(b.server_for_loopback());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let call = HttpCall {
            method: Method::Get,
            url: format!("https://127.0.0.1:{port}/bucket"),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: azul_storage::CallLimits::json(),
        };
        let trusting = |pems: Vec<String>| {
            HttpsTransport::trusting(runtime.handle().clone(), HTTPS_TIMEOUT, Some(&pems)).unwrap()
        };
        assert!(trusting(vec![a.cert_pem.clone()]).send(&call).is_err());
        assert!(seen.recv().unwrap().is_err(), "b's server is outside the set");
        let set = azul_appkit::azlin_config::TrustPems {
            pinned: Some(vec![a.cert_pem.clone(), b.cert_pem.clone()]),
            distrusted: vec![b.cert_pem.clone()],
        }
        .certificates_pem()
        .unwrap();
        let narrowed = trusting(set);
        assert!(!narrowed.trusts_public_roots());
        assert!(narrowed.send(&call).is_err());
        assert!(seen.recv().unwrap().is_err(), "b is distrusted");
        assert_eq!(trusting(vec![b.cert_pem.clone()]).send(&call).unwrap().status, 200);
    }
}
