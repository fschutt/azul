//! The answer to a request for a host that no site of this server serves, or for the bare address of the server: a short page that
//! says what this server is and how a name comes to be served here, with a self-check of public facts only (what the name resolves
//! to, how the request came in, the next step). It never names a site that the server holds.
//!
//! The self-check asks DNS for the name of the request. That costs the server a lookup for a request that costs a client nothing,
//! so it is capped: only a name that is a host name, never an address; at most [`CHECKS_PER_MINUTE`] for one client address (an IPv6
//! client by its /64); at most [`MOST_IN_FLIGHT`] lookups at once, each stopped after [`LOOKUP_SECONDS`]; and an answer is kept for
//! [`CACHE_SECONDS`]. Past a cap the page is the same, without the check.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

use crate::http;

/// Checks that one client address may start in a minute.
pub const CHECKS_PER_MINUTE: u32 = 10;
/// Lookups that run at once.
pub const MOST_IN_FLIGHT: usize = 4;
/// The seconds a lookup may take.
pub const LOOKUP_SECONDS: u64 = 2;
/// The seconds an answer of DNS is kept.
pub const CACHE_SECONDS: u64 = 60;
/// Names kept in the cache, and client addresses counted; past it the oldest half goes.
pub const MOST_KEPT: usize = 1024;
/// The longest name that is shown.
pub const NAME_MOST: usize = 253;
/// The address of the page about azproxy.
pub const ABOUT: &str = "https://proxy.azlin.io";

/// How a name is looked up: the addresses it has, or an error.
pub type Lookup = Arc<dyn Fn(&str) -> Result<Vec<IpAddr>, String> + Send + Sync>;

/// The lookup of this computer.
#[must_use]
pub fn system_lookup() -> Lookup {
    Arc::new(|host: &str| {
        use std::net::ToSocketAddrs;
        let mut found: Vec<IpAddr> = (host, 443).to_socket_addrs().map_err(|error| error.to_string())?.map(|address| address.ip()).collect();
        found.sort();
        found.dedup();
        Ok(found)
    })
}

/// The state of the self-check of one listener set: the cache, the counts per client, the lookups that run.
pub struct HostCheck {
    lookup: Lookup,
    cache: Mutex<HashMap<String, (u64, Result<Vec<IpAddr>, String>)>>,
    asked: Mutex<HashMap<IpAddr, (u64, u32)>>,
    in_flight: Arc<AtomicUsize>,
}

impl std::fmt::Debug for HostCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HostCheck")
    }
}

impl Default for HostCheck {
    /// The lookup of this computer; in the tests of this crate a lookup that finds nothing, so a test never waits for DNS.
    fn default() -> HostCheck {
        if cfg!(test) {
            HostCheck::new(Arc::new(|_: &str| Ok(Vec::new())))
        } else {
            HostCheck::new(system_lookup())
        }
    }
}

/// What DNS said about the name, for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dns {
    /// The addresses of the name (none: the name has no address).
    Found(Vec<IpAddr>),
    /// DNS did not answer (in time).
    NoAnswer(String),
    /// Not asked: a cap was reached.
    Skipped,
}

impl HostCheck {
    #[must_use]
    pub fn new(lookup: Lookup) -> HostCheck {
        HostCheck { lookup, cache: Mutex::new(HashMap::new()), asked: Mutex::new(HashMap::new()), in_flight: Arc::new(AtomicUsize::new(0)) }
    }

    /// What DNS says about `host` for the client `client`, within the caps.
    pub fn dns(&self, host: &str, client: Option<IpAddr>, now: u64) -> Dns {
        if let Some((at, answer)) = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(host) {
            if now.saturating_sub(*at) < CACHE_SECONDS {
                return match answer {
                    Ok(found) => Dns::Found(found.clone()),
                    Err(why) => Dns::NoAnswer(why.clone()),
                };
            }
        }
        if !self.may_ask(client, now) {
            return Dns::Skipped;
        }
        if self.in_flight.fetch_add(1, Ordering::SeqCst) >= MOST_IN_FLIGHT {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            return Dns::Skipped;
        }
        let (send, receive) = mpsc::channel();
        let (lookup, name, in_flight) = (Arc::clone(&self.lookup), host.to_string(), Arc::clone(&self.in_flight));
        let started = thread::Builder::new().name("azproxy-host-check".to_string()).spawn(move || {
            // After a fault nobody sends, which the one who waits below reads as no answer.
            let asked = azlin_contain::Wall::new().hold(|| drop(send.send(lookup(&name))));
            #[cfg(feature = "server")]
            if let Err(fault) = &asked {
                crate::fault::say(&"one question for a name", fault);
            }
            #[cfg(not(feature = "server"))]
            drop(asked);
            in_flight.fetch_sub(1, Ordering::SeqCst);
        });
        if started.is_err() {
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            return Dns::Skipped;
        }
        let answer = receive.recv_timeout(Duration::from_secs(LOOKUP_SECONDS)).unwrap_or_else(|_| Err(format!("no answer in {LOOKUP_SECONDS} seconds")));
        let mut cache = self.cache.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        trim(&mut cache, |(at, _)| *at);
        cache.insert(host.to_string(), (now, answer.clone()));
        match answer {
            Ok(found) => Dns::Found(found),
            Err(why) => Dns::NoAnswer(why),
        }
    }

    /// Counts a check for the client; false past [`CHECKS_PER_MINUTE`] in its minute.
    fn may_ask(&self, client: Option<IpAddr>, now: u64) -> bool {
        let key = client.map_or(IpAddr::from([0, 0, 0, 0]), crate::address::address_key);
        let minute = now / 60;
        let mut asked = self.asked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        trim(&mut asked, |(at, _)| *at);
        let entry = asked.entry(key).or_insert((minute, 0));
        if entry.0 != minute {
            *entry = (minute, 0);
        }
        if entry.1 >= CHECKS_PER_MINUTE {
            return false;
        }
        entry.1 += 1;
        true
    }
}

/// Keeps a map under [`MOST_KEPT`]: when it is full, the older half goes.
fn trim<K: Clone + Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>, at: impl Fn(&V) -> u64) {
    if map.len() < MOST_KEPT {
        return;
    }
    let mut times: Vec<u64> = map.values().map(&at).collect();
    times.sort_unstable();
    let middle = times[times.len() / 2];
    map.retain(|_, value| at(value) > middle);
}

/// How the request came in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reached {
    /// Plain HTTP, on this port.
    Plain(u16),
    /// HTTPS: the name of the handshake (SNI) was the name of the request, or not.
    Tls { sni_matched: bool },
}

/// The request, as far as the page needs it.
#[derive(Clone, Debug)]
pub struct Asked<'a> {
    /// The `Host` of the request (lower case, no port), if it had one.
    pub host: Option<&'a str>,
    pub reached: Reached,
    /// The address of this server that the client connected to.
    pub local: Option<IpAddr>,
    pub client: Option<IpAddr>,
    pub now: u64,
}

/// A name that the page treats as a name: a host name with a dot that is not an address.
#[must_use]
pub fn is_name(host: &str) -> bool {
    host.len() <= NAME_MOST && host.parse::<IpAddr>().is_err() && host.contains('.') && host.split('.').all(|label| !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !label.starts_with('-') && !label.ends_with('-'))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars().take(NAME_MOST) {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The lines of the page, as text (the plain answer) and as the source of the HTML: title, then paragraphs; a paragraph that
/// starts with `$ ` is a command.
fn lines(asked: &Asked<'_>, dns: &Dns) -> (String, Vec<String>) {
    let name = asked.host.filter(|host| is_name(host));
    let Some(host) = name else {
        let at = asked.local.map_or_else(String::new, |ip| format!(" ({ip})"));
        let mut body = vec![
            "This server runs azproxy, the web server of Azlin pages. No site on it answers to this address.".to_string(),
            format!("If a name is yours: point its DNS at this server{at}, then run"),
            "$ azproxy deploy --site NAME".to_string(),
        ];
        body.push(format!("Reached by: {}", reached_words(asked.reached)));
        body.push(format!("About azproxy: {ABOUT}"));
        return ("No site for this address on this server".to_string(), body);
    };
    let mut body = vec![
        format!("This server runs azproxy, the web server of Azlin pages. No site on it answers to {host}."),
        format!("If {host} is yours: point its DNS at this server, then run"),
        format!("$ azproxy deploy --site {host}"),
    ];
    let here = asked.local;
    let points_here = matches!(dns, Dns::Found(found) if here.is_some_and(|ip| found.contains(&ip)));
    match dns {
        Dns::Skipped => {}
        Dns::Found(found) => {
            let shown = if found.is_empty() { "no address".to_string() } else { found.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ") };
            let verdict = match (points_here, here) {
                (true, _) => "ok: it includes this server".to_string(),
                (false, Some(ip)) => format!("not ok: set the record {} {host} {ip}", if ip.is_ipv4() { "A" } else { "AAAA" }),
                (false, None) => "not ok: it does not include this server".to_string(),
            };
            body.push(format!("Check, DNS: {host} resolves to {shown}; {verdict}"));
        }
        Dns::NoAnswer(why) => body.push(format!("Check, DNS: {host} could not be resolved ({why})")),
    }
    if *dns != Dns::Skipped {
        body.push(format!("Check, reached by: {}", reached_words(asked.reached)));
        body.push(if points_here { format!("Check, next step: azproxy deploy --site {host}") } else { format!("Check, next step: set the record, then azproxy deploy --site {host}") });
    }
    body.push(format!("About azproxy: {ABOUT}"));
    (format!("No site for {host} on this server"), body)
}

fn reached_words(reached: Reached) -> String {
    match reached {
        Reached::Plain(port) => format!("plain HTTP, port {port}"),
        Reached::Tls { sni_matched: true } => "HTTPS; the name of the handshake (SNI) is the name of the request".to_string(),
        Reached::Tls { sni_matched: false } => "HTTPS; the name of the handshake (SNI) is not the name of the request".to_string(),
    }
}

/// The answer over plain HTTP: the page, 200 for the bare address of the server (it answers what was asked) and 421 for a name
/// that no site here has.
pub fn page(check: &HostCheck, asked: &Asked<'_>) -> http::Response {
    let host = asked.host.filter(|host| is_name(host));
    let dns = host.map_or(Dns::Skipped, |host| check.dns(host, asked.client, asked.now));
    let (title, body) = lines(asked, &dns);
    let mut html = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{t}</title>\n<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:3rem auto;padding:0 1rem;color:#222}}code{{background:#f2f2f2;padding:.2rem .4rem;border-radius:4px}}li{{margin:.3rem 0}}</style></head><body>\n<h1>{t}</h1>\n",
        t = escape(&title)
    );
    let mut checks = String::new();
    for line in &body {
        if let Some(command) = line.strip_prefix("$ ") {
            html.push_str(&format!("<p><code>{}</code></p>\n", escape(command)));
        } else if let Some(check) = line.strip_prefix("Check, ") {
            checks.push_str(&format!("<li>{}</li>\n", escape(check)));
        } else if let Some(about) = line.strip_prefix("About azproxy: ") {
            if !checks.is_empty() {
                html.push_str(&format!("<h2>Self-check</h2>\n<ul>\n{checks}</ul>\n"));
                checks.clear();
            }
            html.push_str(&format!("<p>About azproxy: <a href=\"{0}\">{0}</a></p>\n", escape(about)));
        } else {
            html.push_str(&format!("<p>{}</p>\n", escape(line)));
        }
    }
    html.push_str("</body></html>\n");
    let status = if host.is_some() { 421 } else { 200 };
    http::html(status, html.into_bytes(), asked.now)
}

/// The answer over HTTPS: 421 in plain text, with the same words and no lookup (the handshake has said which name it wanted).
#[must_use]
pub fn tls_text(asked: &Asked<'_>) -> http::Response {
    let (title, body) = lines(asked, &Dns::Skipped);
    let text = std::iter::once(title).chain(body.iter().map(|line| line.strip_prefix("$ ").map_or_else(|| line.clone(), |command| format!("  {command}")))).collect::<Vec<_>>().join("\n");
    http::plain(421, &text, asked.now)
}

#[cfg(test)]
#[path = "unknown_test.rs"]
mod tests;
