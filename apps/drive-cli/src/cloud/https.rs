//! The transport of the cloud verbs: azlin-storage's `Transport` over ureq (HTTPS, and HTTP to this
//! computer in a test build), under azlin-tls, which is the TLS of every other verb of this program.
//! It is not [`crate::transport::UreqTransport`], which is the transport of the sealed-drop verbs
//! (`put`, `get`, `ls`, `rm`, `backup`): that one trusts the Mozilla roots, sends to any host and has
//! no address fallback. This one has what the transport of the former `azcloud` had:
//!
//! - the roots the shared config names ([`HttpsTransport::trusting`]) and no others;
//! - only the Azlin service's own hosts (`azul_storage::trust::admits`, class Azlin) unless this is a
//!   test build, and the refusal comes before any connection;
//! - or, for the drives of a storage operator the person added ([`HttpsTransport::for_operator`]), the
//!   hosts of that operator's card and no others, in every build;
//! - no redirect is followed: a 3xx is the answer, so a signed request and a drive token go where
//!   they were sent and nowhere else;
//! - DNS down: the drive's failover hands the transport every node's addresses (and the block host's)
//!   before each request; a request whose connection fails - the name did not resolve within the connect
//!   time, or its address does not answer - is sent once more through agents that reach each of those
//!   hosts at its addresses, the request and the TLS certificate check still naming the host.
//!
//! What the transport of the former `azcloud` (reqwest, aws-lc-rs) did and this one does not: it
//! offers the hybrid key exchange groups only, so a host that takes none of them is refused with its
//! name and the groups (there is no classical fallback), and the answer of a call is read up to the
//! bytes the call allows and refused beyond them without telling how large it was.

use std::{
    collections::BTreeMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::anyhow;
use azlin_tls::{
    agents::{connector, host_of, Agents},
    trust::{Blocked, Trust},
    ClientTls,
};
use azul_storage::{
    operator::OperatorTrust, transport::DNS_FAILED, trust::TrustClass, HttpCall, HttpReply, Method,
    TransferBudget, Transport,
};
use ureq::{
    config::Config,
    http,
    tls::{Certificate, RootCerts},
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::NextTimeout,
    },
    AsSendBody,
};

/// How long one HTTPS request may take (a part of a big upload included).
pub const HTTPS_TIMEOUT: Duration = Duration::from_secs(120);

/// How long a name's lookup, and then a connection, may take before the request goes to the host's
/// fallback addresses.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The most fallback addresses of one host (what ureq's resolver keeps).
const MAX_ADDRESSES: usize = 16;

/// How many hosts the connector remembers the key exchange group of: the nodes and the token server
/// of one drive are a handful.
const TLS_MEMORY_HOSTS: usize = 64;

/// The most idle connections the agents keep, and the most for one host.
const MAX_IDLE: usize = 128;
const MAX_IDLE_PER_HOST: usize = 32;

/// The hosts reached at known addresses, and the agents that do.
#[derive(Default)]
struct Pinned {
    /// Host (lowercase, no brackets) -> its addresses (port 0: the URL's).
    addresses: BTreeMap<String, Vec<SocketAddr>>,
    /// Agents with every host above resolved to its addresses; `None` until the next request that
    /// needs them after they changed.
    agents: Option<Agents>,
}

/// ureq's agents, as azlin-storage's blocking `Transport`.
#[derive(Clone)]
pub struct HttpsTransport {
    agents: Agents,
    timeout: Duration,
    /// The roots its agents trust: Azlin's own hosts those of `azul_storage::roots` (a shipped build), everybody else's
    /// the shared config's set; `None`: the compiled-in Mozilla roots.
    roots: Option<RootCerts>,
    /// The keys that sign nothing any more, on every connection of this transport, Azlin's own hosts included.
    blocked: Blocked,
    /// The shared config's set, for the transport of everybody else's hosts ([`HttpsTransport::for_others`]).
    named: Option<RootCerts>,
    /// The roots of the transports of storage operators ([`roots_of_operators`]).
    of_operators: Option<RootCerts>,
    /// Shared by every clone (every bucket and token server call of the run).
    pinned: Arc<Mutex<Pinned>>,
    /// This is a TEST build (`azul_storage::trust::test_build`): a stack on this computer, under any
    /// name, may stand in for the service. A shipped `azdrive cloud` sends to Azlin hosts only.
    test_build: bool,
    /// The storage operator whose drives it carries; `None`: Azlin's.
    operator: Option<Arc<OperatorTrust>>,
    /// It carries nothing of a drive: a call to somebody else's service ([`HttpsTransport::for_others`]).
    foreign: bool,
}

/// Names a host's addresses to the agent that must not ask DNS for them; every other host is asked of
/// the system's resolver, as ureq does.
#[derive(Debug)]
struct Pinning {
    addresses: Arc<BTreeMap<String, Vec<SocketAddr>>>,
    inner: DefaultResolver,
}

impl Resolver for Pinning {
    fn resolve(
        &self,
        uri: &http::Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let known = uri
            .host()
            .map(host_key)
            .and_then(|host| self.addresses.get(&host));
        let port = uri.port_u16().or(match uri.scheme_str() {
            Some("https") => Some(443),
            Some("http") => Some(80),
            _ => None,
        });
        let (Some(addresses), Some(port)) = (known, port) else {
            return self.inner.resolve(uri, config, timeout);
        };
        let mut found = self.empty();
        for address in addresses.iter().take(MAX_ADDRESSES) {
            let port = if address.port() == 0 { port } else { address.port() };
            found.push(SocketAddr::new(address.ip(), port));
        }
        if found.is_empty() {
            Err(ureq::Error::HostNotFound)
        } else {
            Ok(found)
        }
    }
}

/// Whether the proxy of the environment (`ALL_PROXY`, `HTTPS_PROXY`) carries the requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proxy {
    /// It does. It sees names and ciphertext.
    OfTheSystem,
    /// Never: the test cluster is this computer and speaks without encryption, a proxy would read its drive tokens.
    Never,
}

/// The agents of the run: `timeout` per request, [`CONNECT_TIMEOUT`] to resolve and to connect, trusting
/// exactly `roots` when there are, no redirect followed (RF39 2c: the Azlin service answers itself, and
/// a signed request and a drive token go where they were sent and nowhere else - a 3xx is the answer),
/// every status an answer, the hosts of `addresses` at those addresses.
fn agents_for(
    timeout: Duration,
    roots: Option<&RootCerts>,
    blocked: &Blocked,
    addresses: Arc<BTreeMap<String, Vec<SocketAddr>>>,
    way: Proxy,
) -> Agents {
    let trust = Trust {
        roots: roots.cloned().unwrap_or(Trust::public().roots),
        blocked: blocked.clone(),
    };
    Agents::trusting(&trust, ClientTls::strict(), move |tls| {
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(timeout))
            .timeout_resolve(Some(CONNECT_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .max_idle_connections(MAX_IDLE)
            .max_idle_connections_per_host(MAX_IDLE_PER_HOST);
        let config = match way {
            Proxy::OfTheSystem => config,
            Proxy::Never => config.proxy(None),
        }
        .build();
        ureq::Agent::with_parts(
            config,
            connector(TLS_MEMORY_HOSTS),
            Pinning {
                addresses: Arc::clone(&addresses),
                inner: DefaultResolver::default(),
            },
        )
    })
}

/// How the requests to `operator` leave; `None`: Azlin's and everybody else's.
fn proxy_for(operator: Option<&OperatorTrust>) -> Proxy {
    match operator {
        Some(operator) if operator.is_test() => Proxy::Never,
        _ => Proxy::OfTheSystem,
    }
}

/// The roots `pems` (PEM text, one certificate each).
fn root_certs(pems: &[String]) -> anyhow::Result<RootCerts> {
    let certificates = pems.iter().enumerate().map(|(i, pem)| {
        Certificate::from_pem(pem.as_bytes()).map_err(|e| anyhow!("trusted root {i} does not parse: {e}"))
    });
    Ok(RootCerts::from(certificates.collect::<anyhow::Result<Vec<_>>>()?))
}

/// The authorities of the storage operators' servers, of those the shared config `named`: the public ones, so that a
/// config file cannot put a server of its own between a drive token and its operator
/// ([`azul_storage::trust::public_among`]). A test build takes what is named: its operators have test certificates.
fn roots_of_operators(named: &[String], test_build: bool) -> anyhow::Result<Vec<String>> {
    if test_build {
        return Ok(named.to_vec());
    }
    let public = azul_appkit_config::azlin_config::TrustPems { pinned: None, distrusted: Vec::new() };
    let public = public.certificates_pem().map_err(|why| anyhow!("the public roots: {why}"))?;
    Ok(azul_storage::trust::public_among(named, &public))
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

/// A request that got no answer: what to say, and whether no connection came up (the name did not
/// resolve, or its address did not answer), which is when the fallback addresses are tried.
struct Failed {
    text: String,
    connect: bool,
}

impl Failed {
    fn plain(text: impl Into<String>) -> Failed {
        Failed {
            text: text.into(),
            connect: false,
        }
    }
}

/// Whether `error` says the host name did not resolve.
fn is_dns(error: &ureq::Error, text: &str) -> bool {
    if matches!(
        error,
        ureq::Error::HostNotFound | ureq::Error::Timeout(ureq::Timeout::Resolve)
    ) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("dns error") || lower.contains("failed to lookup address")
}

/// Whether `error` is a connection that did not come up.
fn is_connect(error: &ureq::Error) -> bool {
    use std::io::ErrorKind as Kind;
    match error {
        ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => true,
        ureq::Error::Timeout(which) => {
            matches!(which, ureq::Timeout::Resolve | ureq::Timeout::Connect)
        }
        ureq::Error::Io(io) => matches!(
            io.kind(),
            Kind::ConnectionRefused
                | Kind::ConnectionReset
                | Kind::ConnectionAborted
                | Kind::NotConnected
                | Kind::AddrNotAvailable
                | Kind::TimedOut
                | Kind::HostUnreachable
                | Kind::NetworkUnreachable
                | Kind::NetworkDown
        ),
        _ => false,
    }
}

/// An error as said: the host and the groups when the host took no hybrid group, else the error;
/// one whose name did not resolve starts with [`DNS_FAILED`].
fn failed(agents: &Agents, url: &str, error: &ureq::Error) -> Failed {
    let text = agents.describe(url, error);
    if is_dns(error, &text) {
        return Failed {
            text: format!("{DNS_FAILED}: {text}"),
            connect: true,
        };
    }
    Failed {
        text,
        connect: is_connect(error),
    }
}

/// `request` through `agent`, within the call's budget: its overall time and the times its body may
/// take to send and its answer to arrive.
fn run<B: AsSendBody>(
    agent: &ureq::Agent,
    request: http::Request<B>,
    budget: &TransferBudget,
) -> Result<http::Response<ureq::Body>, ureq::Error> {
    let request = agent
        .configure_request(request)
        .timeout_global(Some(budget.overall))
        .timeout_send_body(budget.send_body)
        .timeout_recv_body(budget.recv_body)
        .build();
    agent.run(request)
}

/// `call` through the agent of `agents` that its host belongs to.
fn send_with(agents: &Agents, method: &http::Method, call: &HttpCall) -> Result<HttpReply, Failed> {
    let budget = call.budget();
    let mut builder = http::Request::builder()
        .method(method.clone())
        .uri(call.url.as_str());
    for (name, value) in &call.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    if !call.content_type.is_empty() {
        builder = builder.header("content-type", call.content_type.as_str());
    }
    let agent = agents.for_url(&call.url);
    // A PUT, POST or PATCH always carries a body (a length of 0 at least); any other call only when
    // it has bytes to send.
    let with_body = matches!(call.method, Method::Put | Method::Post | Method::Patch)
        || !call.body.is_empty();
    let outcome = if with_body {
        let request = builder
            .body(&call.body[..])
            .map_err(|e| Failed::plain(e.to_string()))?;
        run(&agent, request, &budget)
    } else {
        let request = builder
            .body(())
            .map_err(|e| Failed::plain(e.to_string()))?;
        run(&agent, request, &budget)
    };
    let response = outcome.map_err(|e| failed(agents, &call.url, &e))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    // The answer may weigh what the call allows, no more.
    let max = budget.max_answer;
    let body = if call.method == Method::Head {
        Vec::new()
    } else {
        response
            .into_body()
            .into_with_config()
            .limit(max)
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => Failed::plain(format!(
                    "the answer has more bytes than the {max} this call takes"
                )),
                other => failed(agents, &call.url, &other),
            })?
    };
    Ok(HttpReply {
        status,
        headers,
        body,
    })
}

impl HttpsTransport {
    /// Agents whose requests take at most `timeout`, trusting the Mozilla roots.
    ///
    /// # Errors
    ///
    /// Never today: the agents are built, not connected.
    pub fn new(timeout: Duration) -> anyhow::Result<HttpsTransport> {
        HttpsTransport::trusting(timeout, None, Blocked::none())
    }

    /// [`HttpsTransport::new`] trusting exactly the roots in `pems` (PEM text, one certificate each:
    /// the shared config's set, `TrustPems::certificates_pem`); `None`: the compiled-in Mozilla roots.
    ///
    /// # Errors
    ///
    /// A root that does not parse.
    pub fn trusting(timeout: Duration, pems: Option<&[String]>, blocked: Blocked) -> anyhow::Result<HttpsTransport> {
        HttpsTransport::pinned_to(timeout, pems, blocked, azul_storage::trust::azlin_roots(azul_storage::trust::test_build()))
    }

    /// [`HttpsTransport::trusting`] with the roots of Azlin's hosts as an argument (the tests set both).
    pub(super) fn pinned_to(
        timeout: Duration,
        pems: Option<&[String]>,
        blocked: Blocked,
        azlin: Option<&[&str]>,
    ) -> anyhow::Result<HttpsTransport> {
        let test_build = azul_storage::trust::test_build();
        let azlin: Option<Vec<String>> = azlin.map(|pems| pems.iter().map(|pem| (*pem).to_string()).collect());
        let azlin = azlin.map(|pems| root_certs(&pems)).transpose()?;
        let named = pems.map(root_certs).transpose()?;
        let roots = azlin.or_else(|| named.clone());
        let of_operators = pems
            .map(|pems| root_certs(&roots_of_operators(pems, test_build)?))
            .transpose()?;
        let agents = agents_for(timeout, roots.as_ref(), &blocked, Arc::new(BTreeMap::new()), Proxy::OfTheSystem);
        Ok(HttpsTransport {
            agents,
            timeout,
            roots,
            blocked,
            named,
            of_operators,
            pinned: Arc::new(Mutex::new(Pinned::default())),
            test_build,
            operator: None,
            foreign: false,
        })
    }

    /// The transport of the drives of `operator`: the same times, the hosts of the operator's card and no others, the
    /// public authorities ([`roots_of_operators`]), and no proxy for a test cluster. What this one knows of fallback
    /// addresses stays with it.
    #[must_use]
    pub fn for_operator(&self, operator: &OperatorTrust) -> HttpsTransport {
        let way = proxy_for(Some(operator));
        HttpsTransport {
            agents: agents_for(self.timeout, self.of_operators.as_ref(), &self.blocked, Arc::new(BTreeMap::new()), way),
            timeout: self.timeout,
            roots: self.of_operators.clone(),
            blocked: self.blocked.clone(),
            named: self.named.clone(),
            of_operators: self.of_operators.clone(),
            pinned: Arc::new(Mutex::new(Pinned::default())),
            test_build: self.test_build,
            operator: Some(Arc::new(operator.clone())),
            foreign: false,
        }
    }

    /// The transport of a call to somebody else's service, which carries that service's own token
    /// (the Cloudflare API of `mail-drop`): any host over HTTPS, and never an Azlin one.
    #[must_use]
    pub fn for_others(&self) -> HttpsTransport {
        HttpsTransport {
            agents: agents_for(self.timeout, self.named.as_ref(), &self.blocked, Arc::new(BTreeMap::new()), Proxy::OfTheSystem),
            timeout: self.timeout,
            roots: self.named.clone(),
            blocked: self.blocked.clone(),
            named: self.named.clone(),
            of_operators: self.of_operators.clone(),
            pinned: Arc::new(Mutex::new(Pinned::default())),
            test_build: self.test_build,
            operator: None,
            foreign: true,
        }
    }

    /// This transport with the build's choice as an argument (the tests of the host rule set both).
    #[cfg(test)]
    pub(super) fn with_test_build(mut self, test_build: bool) -> HttpsTransport {
        self.test_build = test_build;
        self
    }

    /// The agents that reach `url`'s host at its fallback addresses, when it has any.
    fn pinned_agents(&self, url: &str) -> Option<Agents> {
        let host = host_of(url)?;
        let mut pinned = self.pinned.lock().unwrap_or_else(PoisonError::into_inner);
        if !pinned.addresses.contains_key(&host) {
            return None;
        }
        if pinned.agents.is_none() {
            let known = Arc::new(pinned.addresses.clone());
            let way = proxy_for(self.operator.as_deref());
            pinned.agents = Some(agents_for(self.timeout, self.roots.as_ref(), &self.blocked, known, way));
        }
        pinned.agents.clone()
    }
}

impl Transport for HttpsTransport {
    fn trusts_public_roots(&self) -> bool {
        self.roots.is_none()
    }

    /// The Azlin service - its token server and its drives' nodes - or the one storage operator it
    /// was made for (its TLS roots are its own, `self.roots`).
    fn trust_class(&self) -> TrustClass {
        if self.operator.is_some() {
            TrustClass::Operator
        } else if self.foreign {
            TrustClass::Foreign
        } else {
            TrustClass::Azlin
        }
    }

    fn operator(&self) -> Option<&OperatorTrust> {
        self.operator.as_deref()
    }

    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        // The Azlin class sends to the service's own hosts only (RF39 2c): an endpoint or a node
        // list that a file of the state folder names does not decide where the drive's signed
        // requests and its token go. A backslash is read as a slash by some parsers, so an address
        // that would be sent elsewhere than a plain split says names no host. The refusal comes
        // before any connection.
        match &self.operator {
            Some(operator) => operator.admits(&call.url)?,
            None => azul_storage::trust::admits(self.trust_class(), &call.url, self.test_build)?,
        }
        if self.foreign && !self.test_build && !call.url.trim().starts_with("https://") {
            return Err(String::from("a call to another service goes over https:// only"));
        }
        let method = http::Method::from_bytes(call.method.as_str().as_bytes())
            .map_err(|e| e.to_string())?;
        let answer = match send_with(&self.agents, &method, call) {
            Ok(reply) => Ok(reply),
            // No connection came up: the host at its known addresses, if it has any.
            Err(first) if first.connect => match self.pinned_agents(&call.url) {
                Some(pinned) => send_with(&pinned, &method, call).map_err(|again| again.text),
                None => Err(first.text),
            },
            Err(first) => Err(first.text),
        };
        answer.map_err(|why| azul_storage::trust::words_of_failure(self.trust_class(), why))
    }

    /// Every clone reaches `host` at `addresses` when its connection does not come up (the request and
    /// TLS still name `host`); `false` when no address was usable.
    fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
        let parsed: Vec<SocketAddr> = addresses.iter().filter_map(|a| parse_address(a)).collect();
        let host = host_key(host);
        if parsed.is_empty() || host.is_empty() {
            return false;
        }
        // Another name's address, or one for the test cluster: a node list is a file.
        if self.operator.as_ref().is_some_and(|operator| !operator.takes_addresses_for(&host)) {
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
            pinned.agents = None;
        }
        true
    }
}

#[cfg(test)]
#[path = "https_test.rs"]
mod https_test;
