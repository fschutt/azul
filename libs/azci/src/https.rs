//! The HTTPS client of AzCI, in the program: ureq with the TLS policy of `azlin-tls` (the hybrid key exchange groups only, no
//! classical fallback) and the roots of the web without what the person has blocked for all programs of ours
//! (`~/.azlin/config.json`, `trust`). No `curl` is asked. An answer with an error status is an answer; `Err` is no
//! answer. Redirects are followed only as often as the caller allows (never, for the tool store).

use std::{
    collections::HashMap,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::ThreadId,
    time::{Duration, Instant},
};

use azlin_tls::{
    agents::{connector, Agents},
    trust::Trust,
    ClientTls,
};
use ureq::unversioned::{
    resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
    transport::{ConnectionDetails, Connector, NextTimeout, Transport},
};

/// The hosts whose key exchange group the connector remembers, so that a host that takes the second group costs its retry once.
const TLS_MEMORY_HOSTS: usize = 16;

/// One request.
pub struct Call<'a> {
    /// `GET`, `HEAD`, `DELETE`, `POST`, `PUT` or `PATCH`.
    pub method: &'a str,
    pub url: &'a str,
    /// Names and values. A value can hold a token: it is on no command line and in no message.
    pub headers: &'a [(&'a str, String)],
    pub body: Option<&'a [u8]>,
    /// The whole request, connect to last byte.
    pub seconds: u64,
    /// A longer answer is refused.
    pub most: u64,
    /// How many redirects are followed.
    pub redirects: u32,
}

/// What came back.
#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    /// Seconds, from `Retry-After`.
    pub retry_after: Option<u64>,
    /// The headers of the answer, names in lower case, in the order they came.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// An answer whose body is still to be read: for one that is too large for the memory, such as the pack of a git repository.
pub struct Opened {
    pub status: u16,
    /// The headers of the answer, names in lower case, in the order they came.
    pub headers: Vec<(String, String)>,
    /// Ends with an error after [`Call::most`] bytes, and when the time of the call is over.
    pub body: Box<dyn std::io::Read + Send>,
}

/// Whether a server is there and can be spoken to.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reached {
    /// It answered, whatever it said.
    Answered,
    /// It has no key exchange that this machine offers.
    NoHybrid,
    /// It did not answer, for this reason.
    NoAnswer(String),
}

impl Reply {
    /// The value of a header (the name in lower case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

/// The parts of the time of one request that the connector and the resolver see, for each thread that runs a request (a request runs on
/// the thread that calls it, so a thread holds one at a time). Owned by the client; no state outside of it.
#[derive(Debug, Default)]
struct Phases {
    by_thread: Mutex<HashMap<ThreadId, Phase>>,
}

#[derive(Debug, Default, Clone)]
struct Phase {
    dns: Duration,
    /// TCP and TLS together: the time the connector took to make the connection.
    connect: Duration,
    /// A connection was made for this request (without it the request used a kept one).
    connected: bool,
    /// The addresses the lookup named, in the order the connector tries them.
    addrs: Vec<SocketAddr>,
}

impl Phases {
    fn slot<T>(&self, f: impl FnOnce(&mut HashMap<ThreadId, Phase>) -> T) -> T {
        f(&mut self.by_thread.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn clear(&self) {
        self.slot(|m| m.remove(&std::thread::current().id()));
    }

    fn resolved(&self, took: Duration, addrs: &[SocketAddr]) {
        self.slot(|m| {
            let phase = m.entry(std::thread::current().id()).or_default();
            phase.dns += took;
            phase.addrs.extend_from_slice(addrs);
        });
    }

    fn connected(&self, took: Duration) {
        self.slot(|m| {
            let phase = m.entry(std::thread::current().id()).or_default();
            phase.connect += took;
            phase.connected = true;
        });
    }

    fn take(&self) -> Phase {
        self.slot(|m| m.remove(&std::thread::current().id())).unwrap_or_default()
    }
}

/// The resolver of ureq, with the time of each lookup noted.
#[derive(Debug)]
struct TimedResolver {
    inner: DefaultResolver,
    phases: Arc<Phases>,
}

impl Resolver for TimedResolver {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let started = Instant::now();
        let answer = self.inner.resolve(uri, config, timeout);
        let named: Vec<SocketAddr> = answer.as_ref().map(|found| found.iter().copied().collect()).unwrap_or_default();
        self.phases.resolved(started.elapsed(), &named);
        answer
    }
}

/// The connector chain of ureq (a proxy, TCP, TLS), with the time of each new connection noted.
#[derive(Debug)]
struct TimedConnector<C> {
    inner: C,
    phases: Arc<Phases>,
}

impl<C: Connector<(), Out = Box<dyn Transport>>> Connector<()> for TimedConnector<C> {
    type Out = Box<dyn Transport>;

    fn connect(&self, details: &ConnectionDetails, chained: Option<()>) -> Result<Option<Box<dyn Transport>>, ureq::Error> {
        let started = Instant::now();
        let made = self.inner.connect(details, chained);
        self.phases.connected(started.elapsed());
        made
    }
}

/// The most the log of requests holds before the older half is set aside.
const MOST_LOG_BYTES: u64 = 4 << 20;

/// The agent of one sender, made once and kept: its pool keeps the connections that answered, so a second request to the same host
/// reuses one, and its TLS configuration is built once. With a log, each request leaves one line: when, the status (0 for a request that
/// got no answer), `new` or `reused` for its connection, and the milliseconds of the lookup of the name, of the connection (TCP and TLS), of
/// the wait until the answer began and of the whole request, then the method and the path, then the addresses the lookup named for a
/// new connection in the order they are tried (`-` for a kept connection) and the text of the error of a request that got no answer
/// (`-` for an answered one).
pub struct Client {
    agents: Agents,
    phases: Arc<Phases>,
    log: Option<PathBuf>,
}

impl Client {
    pub fn new(redirects: u32) -> Client {
        Client::with_policy(redirects, ClientTls::strict())
    }

    /// A client that also takes a classical key exchange from these hosts, each with the reason, and from no other. Every use is written to the
    /// log with the reason. No redirect is followed: it could lead to another host.
    pub fn allowing(hosts: &[(String, &str)]) -> Result<Client, String> {
        let mut policy = ClientTls::strict();
        for (host, reason) in hosts {
            policy = policy.allowing(host, reason, "azci", azlin_tls::unix_now()).map_err(|why| format!("{host} cannot be allowed a classical key exchange: {why:?}"))?;
        }
        Ok(Client::with_policy(0, policy))
    }

    fn with_policy(redirects: u32, policy: ClientTls) -> Client {
        let phases = Arc::new(Phases::default());
        let seen = phases.clone();
        let agents = Agents::trusting(&Trust::public_of_this_person(), policy, move |tls| {
            let config = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(redirects).build();
            let connector = TimedConnector { inner: connector(TLS_MEMORY_HOSTS), phases: seen.clone() };
            let resolver = TimedResolver { inner: DefaultResolver::default(), phases: seen.clone() };
            ureq::Agent::with_parts(config, connector, resolver)
        });
        Client { agents, phases, log: None }
    }

    /// The same client, leaving a line for each request in the file `path`.
    pub fn logged(mut self, path: PathBuf) -> Client {
        self.log = Some(path);
        self
    }

    /// Sends the request. The text of an error may name the address: a caller that must not show it hides it.
    pub fn send(&self, call: &Call) -> Result<Reply, String> {
        self.phases.clear();
        let started = Instant::now();
        let mut first_byte = None;
        let result = self.run(call, started, &mut first_byte);
        self.note(call, result.as_ref().map(|r| r.status).unwrap_or(0), first_byte, started.elapsed(), result.as_ref().err().map(String::as_str));
        result
    }

    /// Asks the server of `url` whether it is there, within `seconds`.
    pub fn reach(&self, url: &str, seconds: u64) -> Reached {
        match self.agents.for_url(url).get(url).config().timeout_global(Some(Duration::from_secs(seconds))).build().call() {
            Ok(_) => Reached::Answered,
            Err(why) if self.agents.refusal(url, &why).is_some() => Reached::NoHybrid,
            Err(why) => Reached::NoAnswer(self.agents.describe(url, &why)),
        }
    }

    fn run(&self, call: &Call, started: Instant, first_byte: &mut Option<Duration>) -> Result<Reply, String> {
        let response = self.ask(call)?;
        *first_byte = Some(started.elapsed());
        let status = response.status().as_u16();
        let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
        let headers = headers_of(&response);
        let body = if call.method == "HEAD" {
            Vec::new()
        } else {
            response
                .into_body()
                .into_with_config()
                .limit(call.most)
                .read_to_vec()
                .map_err(|why| format!("the answer is not read: {why} (at most {} bytes are taken)", call.most))?
        };
        Ok(Reply { status, retry_after, headers, body })
    }

    /// Sends the request and gives the answer before its body is read. The time of the call counts to the last byte of the body.
    pub fn open(&self, call: &Call) -> Result<Opened, String> {
        self.phases.clear();
        let started = Instant::now();
        let result = self.ask(call);
        let took = started.elapsed();
        self.note(call, result.as_ref().map_or(0, |r| r.status().as_u16()), result.is_ok().then_some(took), took, result.as_ref().err().map(String::as_str));
        let response = result?;
        let (status, headers) = (response.status().as_u16(), headers_of(&response));
        Ok(Opened { status, headers, body: Box::new(response.into_body().into_with_config().limit(call.most).reader()) })
    }

    fn ask(&self, call: &Call) -> Result<ureq::http::Response<ureq::Body>, String> {
        let agent = self.agents.for_url(call.url);
        let timeout = Some(Duration::from_secs(call.seconds));
        match call.method {
            "GET" | "HEAD" | "DELETE" => {
                let builder = match call.method {
                    "GET" => agent.get(call.url),
                    "HEAD" => agent.head(call.url),
                    _ => agent.delete(call.url),
                };
                let mut request = builder.config().timeout_global(timeout).build();
                for (name, value) in call.headers {
                    request = request.header(*name, value.as_str());
                }
                request.call()
            }
            "POST" | "PUT" | "PATCH" => {
                let builder = match call.method {
                    "POST" => agent.post(call.url),
                    "PUT" => agent.put(call.url),
                    _ => agent.patch(call.url),
                };
                let mut request = builder.config().timeout_global(timeout).build();
                for (name, value) in call.headers {
                    request = request.header(*name, value.as_str());
                }
                request.send(call.body.unwrap_or(&[]))
            }
            other => return Err(format!("a {other} request is not sent")),
        }
        .map_err(|why| self.agents.describe(call.url, &why))
    }

    fn note(&self, call: &Call, status: u16, first_byte: Option<Duration>, total: Duration, error: Option<&str>) {
        let phase = self.phases.take();
        let Some(path) = &self.log else { return };
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let rest = call.url.split_once("://").map_or(call.url, |(_, rest)| rest);
        let on = rest.find('/').map_or("/", |at| &rest[at..]);
        let at = crate::clock::now_ms();
        let addrs = if !phase.connected || phase.addrs.is_empty() { "-".to_string() } else { phase.addrs.iter().map(SocketAddr::to_string).collect::<Vec<_>>().join(",") };
        let why = error.map_or_else(|| "-".to_string(), |text| text.replace(['\t', '\n', '\r'], " "));
        let line = format!(
            "{at}\t{status}\t{}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{}\t{on}\t{addrs}\t{why}\n",
            if phase.connected { "new" } else { "reused" },
            ms(phase.dns),
            ms(phase.connect),
            first_byte.map_or(0.0, ms),
            ms(total),
            call.method
        );
        crate::fsio::append_rotating(path, &line, MOST_LOG_BYTES);
    }
}

/// The headers of an answer, names in lower case. One whose value is no text is left out.
fn headers_of(response: &ureq::http::Response<ureq::Body>) -> Vec<(String, String)> {
    response.headers().iter().filter_map(|(name, value)| value.to_str().ok().map(|v| (name.as_str().to_ascii_lowercase(), v.to_string()))).collect()
}

/// What the log of requests adds up to: for `azci cache stats`.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Tally {
    pub requests: u64,
    /// The requests that made a connection of their own.
    pub opened: u64,
    /// The requests that got no answer.
    pub failed: u64,
    pub dns_ms: f64,
    pub connect_ms: f64,
    pub first_byte_ms: f64,
    pub slowest_first_byte_ms: f64,
}

/// Adds up the lines of a log of requests; a line that is cut or not a line of the log is left out.
pub fn tally(text: &str) -> Tally {
    let mut sum = Tally::default();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 9 {
            continue;
        }
        let number = |at: usize| f[at].parse::<f64>().ok();
        let (Some(status), Some(dns), Some(connect), Some(first)) = (number(1), number(3), number(4), number(5)) else { continue };
        sum.requests += 1;
        if f[2] == "new" {
            sum.opened += 1;
        }
        if status == 0.0 {
            sum.failed += 1;
        }
        sum.dns_ms += dns;
        sum.connect_ms += connect;
        sum.first_byte_ms += first;
        sum.slowest_first_byte_ms = sum.slowest_first_byte_ms.max(first);
    }
    sum
}

/// Sends the request on an agent made for it. A caller that sends many requests keeps a [`Client`] instead.
pub fn send(call: &Call) -> Result<Reply, String> {
    Client::new(call.redirects).send(call)
}

#[cfg(test)]
#[path = "https_test.rs"]
mod tests;
