//! [`Transport`] over azul's HTTP client (`HttpRequestConfig::http_request_blocking`), for
//! the apps.
//!
//! [`AzulTransport::send`] runs the request on the calling thread and returns its answer:
//! nothing waits for the UI thread's pump, so a modal, a long layout, App Nap or a window that
//! closed at quit no longer loses an answer the server already sent (a drive token's rotation
//! among them). Call it from an azul `Thread` (or any worker thread), never from a UI callback:
//! azul refuses a blocking request on the thread that runs its event loop (a debug build
//! panics there), and this crate's mark of the UI thread ([`azul_storage::ui_thread`]) stops it first.
//!
//! The call's limits ([`azul_storage::CallLimits`]) become the request's: the overall timeout, the
//! times its body may take to send and its answer to arrive, and the most bytes the answer may
//! have (a bigger one is refused, never cut short).
//!
//! Every `AzulTransport` of a class sends through ONE `HttpClient` of that class: its connections
//! are pooled (a multipart upload's parts and a download's ranges reuse them), its DNS answers
//! are cached for [`DNS_CACHE_SECS`] and served stale while the name does not resolve, and the
//! fallback addresses a drive's failover hands it ([`Transport::fallback_addresses`]: a
//! node reached at its IP when its name does not resolve, TLS still verified for the name)
//! hold for every request. A name that does not resolve fails with [`DNS_FAILED`] in front.
//!
//! There are two classes and one for each storage operator the person added ([`TrustClass`], RF39 2c, ENT27-M16): [`AzulTransport::azlin`] carries
//! the service's own traffic - the token server and the blocks and nodes of its drives, with a
//! drive token or a signature for one - on a pool that trusts the pinned authorities
//! ([`azul_storage::trust::AZLIN_TLS_ROOTS_PEM`]) and follows no setting of a
//! file; [`AzulTransport::foreign`] carries everything else on a pool that follows the app's
//! roots. Each refuses the other's hosts ([`azul_storage::trust::admits`]).

use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

use azul::{
    error::{HttpError, ResultHttpResponseHttpError, ResultStringVecString},
    http::{HttpClient, HttpClientConfig, HttpMethod, HttpRequestConfig, TrustRoots},
    str::String as AzString,
    vec::{StringVec, U8Vec},
};

use azul_storage::{
    operator::OperatorTrust,
    transport::DNS_FAILED,
    trust::{self, TrustClass},
    HttpCall, HttpReply, Method, Transport,
};

/// Seconds the pool reuses a host's DNS answer; once the name stops resolving, the engine serves
/// the last answer for seven days (serve-stale) - a drive keeps working while DNS is down.
pub const DNS_CACHE_SECS: u32 = 300;

/// Sends through azul's `HttpRequestConfig`. Call only from a worker thread.
#[derive(Debug, Clone)]
pub struct AzulTransport {
    user_agent: String,
    /// Whose traffic it carries. There is no constructor that leaves it unsaid: a call site
    /// chooses [`AzulTransport::azlin`] or [`AzulTransport::foreign`].
    class: TrustClass,
    /// This is a TEST build ([`trust::test_build`]): a stack on this computer, under any name,
    /// may stand in for the service. Read once, when the transport is made.
    test_build: bool,
    /// The storage operator whose drives it carries, for the class [`TrustClass::Operator`].
    operator: Option<Arc<OperatorTrust>>,
}

impl AzulTransport {
    /// The Azlin service's transport: the token server and the blocks and nodes of its drives,
    /// on the pool that trusts the pinned authorities ([`trust::AZLIN_TLS_ROOTS_PEM`]; a test build: the app's roots). It sends to Azlin hosts only ([`trust::admits`]; a
    /// test build may reach a stack on this computer).
    #[must_use]
    pub fn azlin(user_agent: &str) -> Self {
        AzulTransport {
            user_agent: user_agent.to_string(),
            class: TrustClass::Azlin,
            test_build: trust::test_build(),
            operator: None,
        }
    }

    /// Everybody else's transport: a data source, an OAuth provider, a feed, an address the user
    /// typed - on the pool that follows the app's roots. It never sends to an Azlin host.
    #[must_use]
    pub fn foreign(user_agent: &str) -> Self {
        AzulTransport {
            user_agent: user_agent.to_string(),
            class: TrustClass::Foreign,
            test_build: trust::test_build(),
            operator: None,
        }
    }

    /// The transport of the drives of the storage operator `operator`, on a pool of its own that
    /// trusts the public authorities. It sends to the hosts of the operator's card and to no other, in
    /// every build ([`OperatorTrust::admits`]), and follows no redirect.
    #[must_use]
    pub fn operator(user_agent: &str, operator: &OperatorTrust) -> Self {
        AzulTransport {
            user_agent: user_agent.to_string(),
            class: TrustClass::Operator,
            test_build: trust::test_build(),
            operator: Some(Arc::new(operator.clone())),
        }
    }

    /// The transport of a drive whose operator is `operator` - `None`: Azlin -: the one choice for
    /// a call site that holds what [`azul_storage::config::DriveEntry::operator`] led to.
    #[must_use]
    pub fn of(user_agent: &str, operator: Option<&OperatorTrust>) -> Self {
        match operator {
            Some(operator) => AzulTransport::operator(user_agent, operator),
            None => AzulTransport::azlin(user_agent),
        }
    }

    /// This transport with the build's choice as an argument (the tests of the host rule set
    /// both).
    #[cfg(test)]
    fn with_test_build(mut self, test_build: bool) -> Self {
        self.test_build = test_build;
        self
    }
}

/// The connection pool every request of the process goes through.
struct Pool(HttpClient);

// SAFETY: the handle points to the library's `Arc<HttpClientInner>`: a ureq agent and a
// mutex-guarded map of fallback addresses, both Send + Sync. Every call through the handle
// takes `&self`, and a clone is the library's clone of the `Arc`.
unsafe impl Send for Pool {}
unsafe impl Sync for Pool {}

/// The services of the foreign pool whose hosts take no hybrid key exchange group: Microsoft's
/// sign-in and its Graph (OneDrive), pCloud, and GitHub (a forge of AzCode, a feed). A client that
/// offered only the hybrid groups was refused by each on 14 December 2026. The pool names them, no
/// other host: any other server is reached with the hybrid groups only. `*.githubusercontent.com`
/// is where GitHub's downloads redirect to; it takes a hybrid group, and is named because the
/// allowance of a request holds for every redirect of it. The Azlin class names none: its hosts are
/// our own.
static FOREIGN_CLASSICAL_HOSTS: [&str; 6] = [
    "login.microsoftonline.com",
    "graph.microsoft.com",
    "api.pcloud.com",
    "github.com",
    "*.github.com",
    "*.githubusercontent.com",
];

/// Why the foreign pool names [`FOREIGN_CLASSICAL_HOSTS`]. It is written to the log on every
/// connection that uses one.
const FOREIGN_CLASSICAL_REASON: &str = "no hybrid key exchange group at these services: Microsoft sign-in and \
    Graph (login.microsoftonline.com, graph.microsoft.com), pCloud (api.pcloud.com), GitHub (github.com, \
    *.github.com; *.githubusercontent.com is where its downloads redirect to)";

/// The pool of `class`: the Azlin class has its own, whose TLS trusts the pinned authorities; every
/// other transport shares the foreign one, which follows the app's roots.
fn pool(class: TrustClass) -> &'static Pool {
    static FOREIGN: OnceLock<Pool> = OnceLock::new();
    static AZLIN: OnceLock<Pool> = OnceLock::new();
    static OPERATORS: OnceLock<Pool> = OnceLock::new();
    match class {
        TrustClass::Azlin => AZLIN.get_or_init(|| {
            let config = HttpClientConfig::create().with_dns_cache_secs(DNS_CACHE_SECS);
            Pool(HttpClient::create(
                match pinned_roots(trust::azlin_roots(trust::test_build()).unwrap_or_default()) {
                    Some(roots) => config.with_trust_roots(roots),
                    None => config,
                },
            ))
        }),
        // No host with a classical key exchange: an operator's servers are storage servers of the same software as
        // Azlin's. Its authorities are the public ones ([`operator_roots`]).
        TrustClass::Operator => OPERATORS.get_or_init(|| {
            let config = HttpClientConfig::create().with_dns_cache_secs(DNS_CACHE_SECS);
            Pool(HttpClient::create(match operator_roots(trust::test_build()) {
                Some(roots) => config.with_trust_roots(roots),
                None => config,
            }))
        }),
        TrustClass::Foreign => FOREIGN.get_or_init(|| {
            Pool(HttpClient::create(
                HttpClientConfig::create()
                    .with_dns_cache_secs(DNS_CACHE_SECS)
                    .with_tls_classical_hosts(
                        StringVec::from_vec(
                            FOREIGN_CLASSICAL_HOSTS.iter().map(|host| AzString::from(*host)).collect(),
                        ),
                        FOREIGN_CLASSICAL_REASON,
                    ),
            ))
        }),
    }
}

/// What the pool of the storage operators trusts: of the authorities the app trusts those that are public, because the
/// app's come from the shared config, a file, which must not put a server of its own between a drive token and its
/// operator ([`trust::public_among`]). `None`: the app's roots as they are, when they are the public ones or in a test
/// build. Roots that do not read: none at all, so nothing is reached.
fn operator_roots(test_build: bool) -> Option<TrustRoots> {
    let app = TrustRoots::app_default();
    if test_build || app.is_public_roots() {
        return None;
    }
    let pems = |roots: TrustRoots| -> Vec<String> {
        match roots.get_certificates_pem() {
            ResultStringVecString::Ok(pems) => pems.as_slice().iter().map(|pem| pem.as_str().to_string()).collect(),
            ResultStringVecString::Err(_) => Vec::new(),
        }
    };
    let kept = trust::public_among(&pems(app), &pems(TrustRoots::public_roots()));
    Some(TrustRoots::pinned(StringVec::from_vec(
        kept.iter().map(|pem| AzString::from(pem.as_str())).collect(),
    )))
}

/// The variables that name a proxy to azul's HTTP client.
const PROXY_VARIABLES: [&str; 6] =
    ["ALL_PROXY", "all_proxy", "HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"];

/// The proxy that would carry a request to the test cluster, by the name of its variable: the test cluster is this
/// computer and speaks without encryption, so a proxy would read its drive tokens.
fn proxy_in_the_way(set: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    PROXY_VARIABLES.into_iter().find(|name| set(name))
}

/// Only `pems` (PEM text) as the roots of a pool; `None` for none named: the pool follows the
/// app's roots then, as a pool that pins nothing does.
fn pinned_roots(pems: &[&str]) -> Option<TrustRoots> {
    if pems.is_empty() {
        return None;
    }
    Some(TrustRoots::pinned(StringVec::from_vec(
        pems.iter().map(|pem| AzString::from(*pem)).collect(),
    )))
}

/// Why a request got no answer, as a sentence. azul's client names the URL it tried ("Connection
/// failed: {url}", "{url}: the name did not resolve"), and pCloud and WebHDFS put the password and
/// the delegation token in the query of every URL, a user may have typed `user:password@` into an
/// address: the text is scrubbed here, where it is made, before it can reach a form's red line, a
/// toast, a log or stdout (AZ-CN3).
fn http_error_text(e: &HttpError) -> String {
    let text = match e {
        HttpError::Timeout => String::from("timed out"),
        // By type, not by its words: the failover reaches the host at its addresses.
        HttpError::DnsFailed(s) => format!("{DNS_FAILED}: {}", s.as_str()),
        HttpError::InvalidUrl(s)
        | HttpError::ConnectionFailed(s)
        | HttpError::TlsError(s)
        | HttpError::IoError(s)
        | HttpError::Other(s) => s.as_str().to_string(),
        other => format!("{other:?}"),
    };
    azul_storage::scrub::scrub_url(&text)
}

/// The answer of a blocking request.
fn answer_of(result: ResultHttpResponseHttpError) -> Result<HttpReply, String> {
    match result {
        ResultHttpResponseHttpError::Ok(response) => Ok(HttpReply {
            status: response.status_code,
            headers: response
                .headers
                .as_slice()
                .iter()
                .map(|h| (h.name.as_str().to_string(), h.value.as_str().to_string()))
                .collect(),
            body: response.body.as_slice().to_vec(),
        }),
        ResultHttpResponseHttpError::Err(e) => Err(http_error_text(&e)),
    }
}

/// Whole seconds, at least one (azul's timeouts count seconds; 0 would mean none).
fn secs(time: Duration) -> u64 {
    time.as_secs()
        .saturating_add(u64::from(time.subsec_nanos() > 0))
        .max(1)
}

/// azul's verb for `method`: every verb the drives send, WebDAV's included (azul's `HttpMethod`
/// has OPTIONS, PROPFIND, PROPPATCH, MKCOL, COPY and MOVE since its client sends any verb, and
/// bodies for the ones that take one). The match has no wildcard: a verb added to [`Method`] does
/// not compile until it is mapped (AZ-CN5: this said "azul's HTTP client cannot send PROPFIND
/// requests yet", so Nextcloud, ownCloud and Synology could not be connected at all).
fn method_of(method: Method) -> HttpMethod {
    match method {
        Method::Get => HttpMethod::Get,
        Method::Head => HttpMethod::Head,
        Method::Put => HttpMethod::Put,
        Method::Post => HttpMethod::Post,
        Method::Delete => HttpMethod::Delete,
        Method::Patch => HttpMethod::Patch,
        Method::Options => HttpMethod::Options,
        Method::Propfind => HttpMethod::Propfind,
        Method::Proppatch => HttpMethod::Proppatch,
        Method::Mkcol => HttpMethod::Mkcol,
        Method::Copy => HttpMethod::Copy,
        Method::Move => HttpMethod::Move,
    }
}

impl AzulTransport {
    /// One request. `follow`: a redirect of a foreign host is followed.
    fn request(&self, call: &HttpCall, follow: bool) -> Result<HttpReply, String> {
        azul_storage::ui_thread::assert_may_wait("AzulTransport::send");
        if azul_storage::ui_thread::is_ui_thread() {
            return Err(String::from(
                "a request was sent from the UI thread, which never waits for an answer",
            ));
        }
        // The class decides which hosts it may send to: an Azlin transport carries drive tokens and
        // signed requests to the service's own hosts only, a foreign one never to an Azlin host
        // (RF39 2c; a drive's endpoint and its nodes come from files and answers).
        match &self.operator {
            Some(operator) => {
                operator.admits(call.url.as_str())?;
                let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
                if let Some(name) = proxy_in_the_way(&set).filter(|_| operator.is_test()) {
                    return Err(format!("the test cluster is reached without a proxy, and {name} names one"));
                }
            }
            None => trust::admits(self.class, call.url.as_str(), self.test_build)?,
        }
        let method = method_of(call.method);
        let budget = call.budget();
        let mut config = HttpRequestConfig::create()
            .with_timeout(secs(budget.overall))
            .with_send_timeout(budget.send_body.map_or(0, secs))
            .with_recv_timeout(budget.recv_body.map_or(0, secs))
            // 0 is "no cap" to azul: an object read whole has none.
            .with_max_size(if budget.max_answer == u64::MAX { 0 } else { budget.max_answer })
            .with_user_agent(self.user_agent.as_str())
            .with_client(pool(self.class).0.clone());
        for (name, value) in &call.headers {
            config = config.with_header(name.as_str(), value.as_str());
        }
        // The Azlin service answers itself: a redirect from one of its hosts (a node, a proxy, a
        // stranger in the path) is an answer to read, never a place to follow - a signed request
        // and a drive token go where they were sent and nowhere else, as the bridge's transport
        // has it. The same holds for a storage operator. Everybody else's servers move files and
        // folders, and their redirects are followed.
        config.follow_redirects = follow && self.class == TrustClass::Foreign;
        answer_of(config.http_request_blocking(
            method,
            call.url.as_str(),
            U8Vec::from(call.body.clone()),
            call.content_type.as_str(),
        ))
        .map_err(|why| trust::words_of_failure(self.class, why))
    }
}

impl Transport for AzulTransport {
    /// The pool trusts the app's set (`AppConfig::trust_roots`); the Azlin pool the pinned
    /// authorities.
    fn trusts_public_roots(&self) -> bool {
        match (self.class, trust::azlin_roots(self.test_build)) {
            (TrustClass::Azlin, Some(_)) => false,
            _ => TrustRoots::app_default().is_public_roots(),
        }
    }

    /// Whose traffic it carries.
    fn trust_class(&self) -> TrustClass {
        self.class
    }

    fn operator(&self) -> Option<&OperatorTrust> {
        self.operator.as_deref()
    }

    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.request(call, true)
    }

    fn send_once(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.request(call, false)
    }

    /// The process's pool connects to `host` at `addresses` when its name does not resolve
    /// (the request and TLS still name `host`).
    fn fallback_addresses(&self, host: &str, addresses: &[String]) -> bool {
        // All operators share one pool: an address from the node list of one stands in for a host of its own card only.
        if self.operator.as_ref().is_some_and(|operator| !operator.takes_addresses_for(host)) {
            return false;
        }
        let mut took = false;
        for address in addresses {
            took |= pool(self.class)
                .0
                .add_fallback_address(host, address.as_str());
        }
        took
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use azul::{error::HttpError, str::String as AzString};

    use azul::http::HttpMethod;

    use super::{
        http_error_text, method_of, pinned_roots, proxy_in_the_way, AzulTransport, FOREIGN_CLASSICAL_HOSTS,
        FOREIGN_CLASSICAL_REASON,
    };
    use azul_storage::{
        transport::{is_dns_failure, DNS_FAILED},
        trust::{self, TrustClass},
        CallLimits, HttpCall, Method, Transport,
    };

    /// A GET of `url`: nothing is sent when the transport refuses it first.
    fn get(url: &str) -> HttpCall {
        HttpCall {
            method: Method::Get,
            url: url.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits::json(),
        }
    }

    fn text(words: &str) -> AzString {
        AzString::from(words)
    }

    /// AZ-CN3: azul's client says "Connection failed: {url}" and "{url}: the name did not
    /// resolve", and pCloud's URL holds the password: the text this transport makes names the host
    /// and the path and nothing of the query.
    #[test]
    fn az_cn3_a_failed_request_names_no_password_of_its_url() {
        let url = "https://api.pcloud.com/listfolder?path=/&username=ann&password=hunter2";
        for error in [
            HttpError::ConnectionFailed(text(&format!("Connection failed: {url}"))),
            HttpError::IoError(text(&format!("{url}: connection reset"))),
            HttpError::TlsError(text(&format!("{url}: bad certificate"))),
            HttpError::InvalidUrl(text(url)),
            HttpError::Other(text(&format!("{url}: unexpected"))),
        ] {
            let said = http_error_text(&error);
            assert!(!said.contains("hunter2"), "{said}");
            assert!(
                said.contains("https://api.pcloud.com/listfolder?<hidden>"),
                "{said}"
            );
        }
    }

    /// The failover reads a lookup that failed by its sentence: scrubbing keeps it.
    #[test]
    fn az_cn3_a_name_that_did_not_resolve_is_still_said_so() {
        let said = http_error_text(&HttpError::DnsFailed(text(
            "https://api.pcloud.com/listfolder?password=hunter2: the name did not resolve",
        )));
        assert!(said.starts_with(DNS_FAILED), "{said}");
        assert!(is_dns_failure(&said), "{said}");
        assert!(!said.contains("hunter2"), "{said}");
        assert_eq!(http_error_text(&HttpError::Timeout), "timed out");
    }

    /// AZ-CN5 / X-AR5b-21: every verb a drive sends reaches azul's client as the same verb. WebDAV's
    /// six were refused with "cannot send PROPFIND requests yet"; the first request of every WebDAV
    /// source is a PROPFIND.
    #[test]
    fn az_cn5_every_verb_of_a_drive_is_the_verb_of_azuls_client() {
        macro_rules! maps {
            ($($ours:ident),+ $(,)?) => {{
                let mut mapped = 0;
                $(
                    assert!(
                        matches!(method_of(Method::$ours), HttpMethod::$ours),
                        "{} is not sent as itself",
                        Method::$ours.as_str()
                    );
                    mapped += 1;
                )+
                mapped
            }};
        }
        let mapped = maps!(
            Get, Head, Put, Post, Delete, Patch, Options, Propfind, Proppatch, Mkcol, Copy, Move
        );
        assert_eq!(
            mapped,
            Method::ALL.len(),
            "a verb of Method is missing from this list"
        );
    }
    /// ENT27-M16 / RF39 2c: the class a transport reports is the one it was made with - there is no
    /// constructor that leaves it unsaid.
    #[test]
    fn a_transport_reports_the_class_it_was_made_with() {
        assert_eq!(AzulTransport::azlin("ua").trust_class(), TrustClass::Azlin);
        assert_eq!(
            AzulTransport::foreign("ua").trust_class(),
            TrustClass::Foreign
        );
    }

    /// A foreign transport sends nothing to an Azlin host, whatever the build: Azlin's traffic
    /// belongs on the pool that trusts the pinned authorities. The refusal comes before any
    /// connection, so no network is needed.
    #[test]
    fn a_foreign_transport_sends_nothing_to_an_azlin_host() {
        let foreign = AzulTransport::foreign("ua");
        for url in [
            "https://token.azlin.io/v1/drives",
            "https://b1.s3.azlin.io/d-1/key",
            "https://ann@token.azlin.io/",
        ] {
            let why = foreign.send(&get(url)).unwrap_err();
            assert!(why.contains("Azlin host"), "{url}: {why}");
        }
    }

    /// The transport of a storage operator sends to the hosts of its card and to no other, in a test
    /// build as in a shipped one: neither to Azlin nor to an address a file names. The refusal comes
    /// before any connection.
    #[test]
    fn an_operators_transport_sends_to_the_hosts_of_its_card_only() {
        use azul_storage::operator::OperatorTrust;

        let hosts = [String::from(".s3.nordlicht.example")];
        let id = "0".repeat(64);
        let card = OperatorTrust::new(&id, "Nordlicht", "https://token.nordlicht.example", &hosts, false, Vec::new());
        let card = card.unwrap();
        for test_build in [true, false] {
            let transport = AzulTransport::operator("ua", &card).with_test_build(test_build);
            assert_eq!(transport.trust_class(), TrustClass::Operator);
            assert_eq!(Transport::operator(&transport).map(OperatorTrust::id), Some(id.as_str()));
            for url in ["https://token.azlin.io/v1/drives", "https://evil.example/", "http://127.0.0.1:1/d-1/key",
                "http://token.nordlicht.example/v1/drives"]
            {
                assert!(transport.send(&get(url)).is_err_and(|why| !why.contains("Connection")), "{url}");
            }
        }
        // The addresses of its node list: for its own hosts, never for this computer or another operator's.
        let own = AzulTransport::operator("ua", &card);
        for host in ["localhost", "127.0.0.1", "token.azlin.io", "b1.s3.other.example"] {
            assert!(!own.fallback_addresses(host, &[String::from("192.0.2.7")]), "{host}");
        }
        let test = OperatorTrust::new(&id, "Test", "http://localhost:8081", &[], true, Vec::new()).unwrap();
        assert!(!AzulTransport::operator("ua", &test).fallback_addresses("localhost", &[String::from("192.0.2.7")]));
        assert_eq!(proxy_in_the_way(&|_| false), None);
        assert_eq!(proxy_in_the_way(&|name| name == "https_proxy"), Some("https_proxy"));
        assert_eq!(AzulTransport::of("ua", None).trust_class(), TrustClass::Azlin);
        assert_eq!(AzulTransport::of("ua", Some(&card)).trust_class(), TrustClass::Operator);
    }

    /// The foreign pool names the hosts of a few services for a classical key exchange group, with a
    /// reason, and never an Azlin host or every host (`*`): the hosts of the Azlin service are our
    /// own and take a hybrid group.
    #[test]
    fn the_foreign_pool_names_a_few_services_and_never_an_azlin_host_or_every_host() {
        assert!(!FOREIGN_CLASSICAL_REASON.trim().is_empty());
        assert!(FOREIGN_CLASSICAL_HOSTS.len() <= 64);
        for host in FOREIGN_CLASSICAL_HOSTS {
            let name = host.strip_prefix("*.").unwrap_or(host);
            assert_ne!(host, "*");
            assert!(name.contains('.'), "{host} names a service, not every host");
            assert!(!trust::is_azlin_host(name), "{host} is an Azlin host");
            let in_reason = FOREIGN_CLASSICAL_REASON.contains(name) || host.starts_with("*.");
            assert!(in_reason, "{host} is not in the reason");
        }
    }

    /// The authorities the operator names are the roots of the Azlin pool and nothing else; none
    /// named (the state until the operator says which issue the token server's and the nodes'
    /// certificates): the pool follows the app's roots, exactly as a pool that pins nothing does.
    #[test]
    fn a_pool_pins_the_authorities_that_are_named_and_follows_the_app_when_none_is() {
        assert!(
            pinned_roots(&[]).is_none(),
            "nothing named: the app's roots"
        );
        let pem = azul_storage::trust::AZLIN_RELAY_ROOTS[0].1;
        let roots = pinned_roots(&[pem]).expect("a named authority pins the pool");
        assert!(roots.is_pinned());
        assert!(
            !roots.is_public_roots(),
            "a pinned pool is not the public one"
        );
        assert!(pinned_roots(&[pem, pem]).is_some());
    }

    /// An Azlin transport sends nothing to a host the service does not run - not the endpoint a
    /// file names, not a node a stranger listed: the drive's signed requests and its tokens stay
    /// with the service. The refusal comes before any connection. (This crate's tests may be a
    /// test build, which reaches a stack on this computer; the shipped rule is the same
    /// transport with that flag off.)
    #[test]
    fn an_azlin_transport_sends_nothing_to_a_host_the_service_does_not_run() {
        let azlin = AzulTransport::azlin("ua").with_test_build(false);
        for url in [
            "https://evil.example/d-1/key",
            "https://azlin.io.evil.example/",
            "http://127.0.0.1:9000/d-1/key",
        ] {
            let why = azlin.send(&get(url)).unwrap_err();
            assert!(why.contains("not an Azlin host"), "{url}: {why}");
        }
        // An address that parsers read differently names no host (trust::host_of_url).
        let why = azlin
            .send(&get("https://evil.example\\@b1.s3.azlin.io/d-1/key"))
            .unwrap_err();
        assert!(why.contains("names no host"), "{why}");
    }

    /// A TEST build reaches a stack on this computer through an Azlin transport, whatever its
    /// name: the refusal above is not the answer (nothing listens at port 1, so the answer is a
    /// connection that failed).
    #[test]
    fn a_test_build_reaches_a_stack_on_this_computer_through_the_azlin_transport() {
        let why = AzulTransport::azlin("ua")
            .with_test_build(true)
            .send(&get("http://127.0.0.1:1/d-1/key"))
            .unwrap_err();
        assert!(!why.contains("not an Azlin host"), "{why}");
    }

    /// A one-connection HTTP server on this computer: it answers `reply` to the first request and
    /// hands back that request's first line.
    fn serve_once(reply: String) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
            }
            let _ = stream.write_all(reply.as_bytes());
            let _ = tx.send(first);
        });
        (url, rx)
    }

    /// The reply of a server that moved the page to `to`.
    fn moved_to(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}/moved\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
    }

    /// RF39 2c: a signed request and a drive token go where they were sent. A redirect from an
    /// Azlin host is the answer (the 302 itself) and is not followed - the second server hears
    /// nothing - while everybody else's redirect is followed, as a WebDAV or a feed server that
    /// moved a page expects.
    #[test]
    fn a_redirect_is_the_answer_of_an_azlin_request_and_a_foreign_request_follows_it() {
        let ok =
            String::from("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
        let (elsewhere, elsewhere_heard) = serve_once(ok);
        let (moved, _) = serve_once(moved_to(&elsewhere));
        let reply = AzulTransport::azlin("ua")
            .with_test_build(true)
            .send(&get(&format!("{moved}/x")))
            .unwrap();
        assert_eq!(reply.status, 302, "the redirect is the answer");
        assert!(
            elsewhere_heard
                .recv_timeout(Duration::from_millis(500))
                .is_err(),
            "the redirect of an Azlin host was followed to {elsewhere}"
        );

        // `send_once` gives a foreign host's redirect to the caller, who decides where to go.
        let (moved, _) = serve_once(moved_to(&elsewhere));
        let reply = AzulTransport::foreign("ua")
            .with_test_build(true)
            .send_once(&get(&format!("{moved}/x")))
            .unwrap();
        assert_eq!(reply.status, 302, "send_once stops at the redirect");
        assert_eq!(reply.header("location"), Some(format!("{elsewhere}/moved").as_str()));
        assert!(
            elsewhere_heard
                .recv_timeout(Duration::from_millis(500))
                .is_err(),
            "send_once followed the redirect to {elsewhere}"
        );

        let (moved, _) = serve_once(moved_to(&elsewhere));
        let reply = AzulTransport::foreign("ua")
            .with_test_build(true)
            .send(&get(&format!("{moved}/x")))
            .unwrap();
        assert_eq!(reply.status, 200, "a foreign request follows the redirect");
        assert_eq!(reply.body, b"ok");
        let heard = elsewhere_heard
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(heard.starts_with("GET /moved "), "{heard}");
    }
}
