//! The line: one WebSocket of a page to its own site, `wss://HOST/_azl/line`, for what a browser cannot do and PHP expects from a server: the
//! database, the calls of server functions, TCP, UDP and mail.
//!
//! **The browser belongs to the visitor, so whatever a page may ask, an attacker may ask.** Nothing is open that the site did not name:
//! statements go to the one gate of the relay, a TCP or UDP stream to an entry of `azproxy.json`, mail to a receiver of the file or to the
//! visitor himself. Other sites cannot open the line in a visitor's browser (`Origin`, `Sec-Fetch-Site`), and the socket ends with its token.
//!
//! The parts, from the bottom: [`ws`] (RFC 6455), [`mux`] (many streams in one socket, with credit for each), [`counts`] and [`jobs`] (the
//! limits), [`plan`] (what the site allows), [`reach`] (the way out), [`sql`] with [`callsql`] and [`settings`] (the MySQL side), [`mail`],
//! [`hand`] (the threads that hold the sockets) and [`client`] (the script for the page).
//!
//! The listener's thread does the upgrade and gives the socket away; from then on a quiet socket is an entry in a table of a thread that waits
//! for all of them, and has no thread and no stack of its own.

pub mod callsql;
pub mod client;
pub mod command;
pub mod counts;
pub mod hand;
pub mod jobs;
pub mod mail;
pub mod mux;
pub mod plan;
pub mod reach;
pub mod settings;
pub mod sql;
mod wire;
pub mod ws;

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    thread,
    time::{Duration, Instant},
};

use azul_crypto::hash::sha256_parts;
use zeroize::Zeroizing;

use crate::{
    http,
    relay::{
        route::{self, refusal, same_origin, Head},
        store::BrowserAccess,
        Relay, RelayHttpResponse, VisitorClaims,
    },
    rollout::{self, Chosen, Visit},
    server::{address_key, Mode, Shared, Wire},
    site::Site,
    sites::Sites,
};

use self::{
    counts::{network_of, Counts, Hold, Part, Rate, Shares, Who},
    hand::{Entry, Hand},
    jobs::Jobs,
    mux::Refusal,
    plan::Plan,
    reach::Reach,
};

/// The path of the socket on every site.
pub static PATH: &str = "/_azl/line";
/// The subprotocol, and how the token stands beside it in the list.
pub static PROTOCOL: &str = "azl.v1";
static TOKEN_PREFIX: &str = "azl.token.";

/// The limits of the line. The ones of a visitor are for a person who has signed in; without a sign-in a visitor is his address.
#[derive(Clone, Copy, Debug)]
pub struct Most {
    /// The sockets of the proxy. With several sites one of them has no more than its part, and a quarter in any case ([`Core::part`]).
    pub sockets: usize,
    /// The ones of an address over all sites (four times that for the /48 of an IPv6 address): of visitors without a sign-in, and of the ones who
    /// have signed in, which an office behind one address has many of. And the ones of a visitor who has signed in.
    pub sockets_of_address: usize,
    pub sockets_of_people: usize,
    pub sockets_of_visitor: usize,
    /// New sockets, new streams, and transactions that are begun (each is a new connection to the database).
    pub connects: Rates,
    pub opens: Rates,
    pub transactions: Rates,
    /// The TCP and UDP streams at the same moment (visitor, address, site), and how many are begun.
    pub reach: (usize, usize, usize),
    pub reaches: Rates,
    /// The bytes of TCP and UDP streams, both ways.
    pub reach_bytes: Rates,
    /// Calls and mails at the same moment (visitor, address, site), from their first byte on.
    pub work: (usize, usize, usize),
    /// The memory that is held for all sockets together. A site has a part of it as it has of the sockets, an address a sixteenth, a /48 a
    /// quarter. Whoever is over his part gets no statement, and his sockets that hold most of it end.
    pub held: usize,
    /// The threads that hold the sockets.
    pub hands: usize,
    pub jobs: jobs::Most,
    pub times: Times,
}

impl Most {
    /// The limits of a proxy that may have `files` open files, of which its listeners take `connections`: each socket is a file, and each TCP
    /// stream is another one.
    #[must_use]
    pub fn within(files: Option<u64>, connections: usize) -> Most {
        let usual = Most::default();
        let left = files.map_or(usize::MAX, |files| usize::try_from(files.saturating_sub(crate::limits::FILE_HEADROOM)).unwrap_or(usize::MAX)).saturating_sub(connections);
        let sockets = usual.sockets.min(left / 2).max(32);
        let (visitor, address, site) = usual.reach;
        Most { sockets, sockets_of_address: usual.sockets_of_address.min(sockets / 8), sockets_of_people: usual.sockets_of_people.min(sockets / 4), reach: (visitor, address, site.min(sockets)), ..usual }
    }
}

/// How long something may take.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    /// A socket without a stream.
    pub idle: Duration,
    /// After so much silence the other side is asked, and after so much more it is gone.
    pub ping: Duration,
    pub pong: Duration,
    /// A frame from its first byte to its last, and a client that takes nothing.
    pub frame: Duration,
    pub stall: Duration,
    /// How often the token is looked at when nothing is asked.
    pub token: Duration,
    /// The sign-in of an SQL stream.
    pub login: Duration,
    /// A TCP or UDP stream: to connect, without a byte (an SQL stream, too: `wait_timeout` says it), and as a whole.
    pub connect: Duration,
    pub quiet: Duration,
    pub life: Duration,
    /// The input of a call or a mail, or one SQL command, from its begin; and a call or mail as a whole.
    pub input: Duration,
    pub work: Duration,
    /// What open streams have after a deploy.
    pub grace: Duration,
}

/// So much in so many seconds for a visitor, for an address (several people sit behind one, and a visitor without a sign-in is his address),
/// and for the whole site.
#[derive(Clone, Copy, Debug)]
pub struct Rates {
    pub visitor: u64,
    pub address: u64,
    pub site: u64,
    pub per_s: u64,
}

const fn rates(visitor: u64, address: u64, site: u64, per_s: u64) -> Rates {
    Rates { visitor, address, site, per_s }
}

const MB: u64 = 1024 * 1024;

impl Default for Most {
    fn default() -> Most {
        let seconds = Duration::from_secs;
        Most {
            sockets: 10_000,
            sockets_of_address: 128,
            sockets_of_people: 1_024,
            sockets_of_visitor: 8,
            connects: rates(60, 200, 12_000, 60),
            opens: rates(1_200, 4_000, 240_000, 60),
            transactions: rates(30, 120, 1_200, 60),
            reach: (8, 16, 512),
            // The site must not become the source of a flood at the one that it names.
            reaches: rates(30, 60, 1_200, 60),
            reach_bytes: rates(256 * MB, 512 * MB, 16_384 * MB, 3_600),
            work: (8, 16, 256),
            held: 256 * 1024 * 1024,
            hands: thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get).div_ceil(4).clamp(1, 4),
            jobs: jobs::Most::default(),
            times: Times { idle: seconds(300), ping: seconds(30), pong: seconds(20), frame: seconds(20), stall: seconds(30), token: seconds(10), login: seconds(10), connect: seconds(10), quiet: seconds(300), life: seconds(3_600), input: seconds(30), work: seconds(60), grace: seconds(5) },
        }
    }
}

/// Runs a server function: the version of the page, the name, the input, the visitor, until when.
pub type Functions = Arc<dyn Fn(Option<[u8; 32]>, &str, &[u8], &VisitorClaims, Instant) -> Result<Vec<u8>, Refusal> + Send + Sync>;

/// Hands mails to the mail server of the site.
#[derive(Clone)]
pub struct Mailer {
    /// The address that the mails come from.
    pub from: String,
    /// Hands the text of a mail over for one receiver. The error is for the log of the proxy.
    pub send: Arc<dyn Fn(&str, &str) -> Result<(), String> + Send + Sync>,
}

/// Who holds a token; `Err` for one that is not good (any more).
type ClaimsOf = Arc<dyn Fn(&Shared, Option<&str>, Option<IpAddr>, u64) -> Result<VisitorClaims, ()> + Send + Sync>;
type OfShared<T> = Arc<dyn Fn(&Shared) -> Option<T> + Send + Sync>;

/// What the line needs of the other parts of the proxy, and what reaches out of the program. A test hands in its own.
#[derive(Clone)]
pub struct Outside {
    pub reach: Reach,
    pub claims: ClaimsOf,
    /// What the version of a visitor allows; `None` when no version is live.
    pub plan: Arc<dyn Fn(Option<&Site>) -> Plan + Send + Sync>,
    pub functions: OfShared<Functions>,
    pub mailer: OfShared<Mailer>,
}

impl Default for Outside {
    fn default() -> Outside {
        Outside {
            reach: Reach::default(),
            // The same question as for `POST /_azl/sql`: a site that is closed at one of its hosts is closed here at all of them.
            claims: Arc::new(|shared, token, address, now| route::visitor_of(shared, token, address, now).map_err(|_| ())),
            plan: Arc::new(|site| site.map(plan::of).unwrap_or_default()),
            // All checks of a call are in the one module that the requests over HTTP go through too.
            functions: Arc::new(|shared| {
                let functions = shared.functions().filter(|functions| functions.any())?;
                Some(Arc::new(move |root: Option<[u8; 32]>, name: &str, input: &[u8], visitor: &VisitorClaims, until: Instant| {
                    functions.call(root, name, input, visitor, until).map_err(|error| Refusal { code: error.code(), message: error.message(), retry_after_s: error.retry_after_s() })
                }) as Functions)
            }),
            // Lane A: the mail settings of the site.
            mailer: Arc::new(|_| None),
        }
    }
}

/// What happened on the line of a site since the start. The numbers only grow; [`Numbers::sockets`] is of this moment.
#[derive(Debug, Default)]
pub struct Numbers {
    pub sockets: AtomicUsize,
    pub opened: AtomicU64,
    pub refused: AtomicU64,
    pub sql: AtomicU64,
    pub calls: AtomicU64,
    pub tcp: AtomicU64,
    pub udp: AtomicU64,
    pub mails: AtomicU64,
    /// The bytes of the frames, from the pages and to them.
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
}

/// The line of one site.
#[derive(Debug)]
pub struct OfSite {
    pub name: Arc<str>,
    pub counts: Arc<Counts>,
    pub numbers: Numbers,
    off: AtomicBool,
    /// What the version that was asked for last allows, so that its sockets share it.
    plan: Mutex<Option<(Option<[u8; 32]>, Arc<Plan>)>>,
}

/// What all threads of the line share.
pub struct Core {
    pub most: Most,
    pub outside: Outside,
    pub jobs: Arc<Jobs>,
    /// The sockets that are open, and the bytes that wait for their pages.
    pub sockets: AtomicUsize,
    pub held: AtomicUsize,
    /// What each site and each address has of it, and the places of the addresses over all sites.
    pub shares: Shares,
    pub near: Arc<Counts>,
    /// The sites whose line is on.
    pub sites: AtomicUsize,
    /// How often a socket had its turn: it stands still when nothing happens.
    pub turns: AtomicU64,
    start: Instant,
}

impl Core {
    /// Milliseconds since the start, for the counts.
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// What one site may have of `all`: everything when no other site has a line, half beside one other, and a quarter beside three or more.
    #[must_use]
    pub fn part(&self, all: usize) -> usize {
        all / self.sites.load(Ordering::SeqCst).clamp(1, 4)
    }

    /// The most bytes of a part.
    #[must_use]
    pub fn share(&self, part: &Part) -> usize {
        match part {
            Part::Site(_) => self.part(self.most.held),
            Part::From(Who::Network(_)) => self.most.held / 4,
            Part::From(_) => self.most.held / 16,
        }
    }
}

/// The WebSockets of a proxy.
pub struct Line {
    core: Arc<Core>,
    hands: Mutex<Vec<Hand>>,
    sites: Mutex<HashMap<String, Arc<OfSite>>>,
}

impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Line").field("sockets", &self.sockets()).finish()
    }
}

impl Default for Line {
    fn default() -> Line {
        Line::new(Most::default(), Outside::default())
    }
}

/// Who a socket belongs to, for the limits.
#[derive(Clone, Debug)]
pub struct Whose {
    /// The person, when one has signed in.
    pub visitor: Option<Who>,
    pub address: Option<Who>,
    /// The /48 of an IPv6 address: it gets four times what one address gets.
    pub network: Option<Who>,
}

/// The addresses that a /48 counts as.
const NETWORK: usize = 4;

impl Whose {
    #[must_use]
    pub fn of(visitor: &VisitorClaims, address: Option<IpAddr>) -> Whose {
        Whose { visitor: visitor.signed_in.then(|| Who::Visitor(session_of(visitor))), address: address.map(|ip| Who::Address(address_key(ip))), network: address.and_then(network_of) }
    }

    /// The limits of a rate for the visitor, the address and the site.
    #[must_use]
    pub fn rates(&self, most: Rates) -> Vec<(Who, Rate)> {
        let mut out: Vec<(Who, Rate)> = self.visitor.iter().map(|who| (who.clone(), Rate::new(most.visitor, most.per_s))).collect();
        out.extend(self.address.iter().map(|who| (who.clone(), Rate::new(most.address, most.per_s))));
        out.extend(self.network.iter().map(|who| (who.clone(), Rate::new(most.address * NETWORK as u64, most.per_s))));
        out.push((Who::Site, Rate::new(most.site, most.per_s)));
        out
    }

    /// The limits of something that is held.
    #[must_use]
    pub fn places(&self, (visitor, address, site): (usize, usize, usize)) -> Vec<(Who, usize)> {
        let mut out: Vec<(Who, usize)> = self.visitor.iter().map(|who| (who.clone(), visitor)).collect();
        out.extend(self.near(address));
        out.push((Who::Site, site));
        out
    }

    /// The limits of something that an address holds over all sites.
    fn near(&self, address: usize) -> Vec<(Who, usize)> {
        self.address.iter().map(|who| (who.clone(), address)).chain(self.network.iter().map(|who| (who.clone(), address * NETWORK))).collect()
    }

    /// Whose parts of the memory a socket on `site` uses.
    #[must_use]
    pub fn parts(&self, site: &Arc<str>) -> Vec<Part> {
        std::iter::once(Part::Site(Arc::clone(site))).chain(self.address.iter().chain(&self.network).map(|who| Part::From(who.clone()))).collect()
    }
}

/// What stays the same over the tokens of one sign-in: the token of the relay is `SESSION.TIME`.
#[must_use]
pub fn session_of(visitor: &VisitorClaims) -> [u8; 16] {
    let end = visitor.token.iter().rposition(|byte| *byte == b'.').unwrap_or(visitor.token.len());
    let digest = sha256_parts(&[b"azl-line-visitor", &visitor.token[..end]]);
    let mut out = [0; 16];
    out.copy_from_slice(&digest[..16]);
    out
}

/// The relay for the visitors of a site, when it takes their statements.
#[must_use]
pub fn relay_of(shared: &Shared) -> Option<Arc<Relay>> {
    let relay = shared.relay()?;
    relay.visitors().filter(|relay| relay.config().browser != BrowserAccess::Off).cloned()
}

/// A request for the socket of a site that is served here.
pub struct Claim {
    inner: route::Claim,
    extras: http::Extras,
}

/// The claim of the line on a request. Only the plain spelling counts: every other one is a path that is not there.
#[must_use]
pub fn claims(head: &[u8], mode: &Mode, sites: &Sites, server_name: Option<&str>, now: u64) -> Option<Claim> {
    if !head.starts_with(b"GET /_azl/line ") {
        return None;
    }
    Some(Claim { inner: route::claims(head, mode, sites, server_name, now)?, extras: http::extras(head) })
}

/// How a request for the socket ends.
enum Ended {
    Http(RelayHttpResponse),
    /// The upgrade is answered, and the socket closes at once: a script cannot read the status of an answer, but it reads this code.
    Close { accept: String, code: u16, reason: &'static str },
}

/// Answers a request for the socket, and gives the connection to the threads of the line when it is one.
pub(crate) fn take(claim: Claim, mut wire: Wire, rest: Vec<u8>, sites: &Sites, address: Option<IpAddr>, secure: bool, now: u64) {
    let (accept, ended) = match sites.line().enter(&claim, address, secure, now) {
        Ok((accept, admitted)) => (accept, Ok(admitted)),
        Err(Ended::Http(answer)) => {
            // As on every other answer: no promise of HTTPS on a certificate that is its own issuer.
            let promise = secure && claim.inner.shared.get().is_some_and(|live| crate::certs::vouched(live.dir()));
            let _ = route::write_answer(&mut wire, &answer, false, promise, false);
            wire.finish();
            return;
        }
        Err(Ended::Close { accept, code, reason }) => (accept, Err((code, reason))),
    };
    let mut head = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\nSec-WebSocket-Protocol: {PROTOCOL}\r\n\r\n").into_bytes();
    if let Err((code, reason)) = ended {
        ws::write_close(&mut head, code, reason);
    }
    if std::io::Write::write_all(&mut wire, &head).and_then(|()| std::io::Write::flush(&mut wire)).is_err() {
        return;
    }
    let Ok(admitted) = ended else {
        // The answer of the browser is waited for, so that the end does not overtake the code.
        let (until, mut sink) = (Instant::now() + Duration::from_secs(1), [0u8; 256]);
        while matches!(wire.read_by(&mut sink, until), Ok(1..)) {}
        wire.finish();
        return;
    };
    if wire.socket().is_some_and(|socket| socket.set_nonblocking(true).is_ok()) {
        sites.line().give(Entry { wire, rest, shared: Arc::clone(&claim.inner.shared), admitted });
    }
}

/// What the entrance of the line found out about a socket.
pub struct Admitted {
    pub site: Arc<OfSite>,
    pub root: Option<[u8; 32]>,
    pub plan: Arc<Plan>,
    pub token: Option<Zeroizing<String>>,
    pub visitor: VisitorClaims,
    pub address: Option<IpAddr>,
    pub whose: Whose,
    pub hold: [Hold; 2],
}

impl Line {
    #[must_use]
    pub fn new(most: Most, outside: Outside) -> Line {
        Line { core: Arc::new(Core { most, outside, jobs: Jobs::new(most.jobs), sockets: AtomicUsize::new(0), held: AtomicUsize::new(0), shares: Shares::default(), near: Arc::default(), sites: AtomicUsize::new(0), turns: AtomicU64::new(0), start: Instant::now() }), hands: Mutex::default(), sites: Mutex::default() }
    }

    /// The sockets that are open now.
    #[must_use]
    pub fn sockets(&self) -> usize {
        self.core.sockets.load(Ordering::SeqCst)
    }

    /// The bytes that wait for all pages now.
    #[must_use]
    pub fn held(&self) -> usize {
        self.core.held.load(Ordering::Relaxed)
    }

    /// How often a socket had its turn since the start.
    #[must_use]
    pub fn turns(&self) -> u64 {
        self.core.turns.load(Ordering::Relaxed)
    }

    /// The line of a site whose owner has switched it on once. A name that is no site is never kept: a stranger can write any.
    #[must_use]
    pub fn of_site(&self, host: &str) -> Option<Arc<OfSite>> {
        self.sites.lock().unwrap_or_else(PoisonError::into_inner).get(host).cloned()
    }

    fn make_site(&self, host: &str) -> Arc<OfSite> {
        let mut sites = self.sites.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = sites.get(host) {
            return Arc::clone(found);
        }
        let made = Arc::new(OfSite { name: host.into(), counts: Arc::default(), numbers: Numbers::default(), off: AtomicBool::new(true), plan: Mutex::default() });
        sites.insert(host.to_string(), Arc::clone(&made));
        made
    }

    /// Switches the line of a site off or on. The sockets that are open end within a second, and a page does not come back before it is loaded
    /// again.
    pub fn switch(&self, host: &str, on: bool) {
        let site = if on { Some(self.make_site(host)) } else { self.of_site(host) };
        if let Some(was) = site.map(|site| !site.off.swap(!on, Ordering::SeqCst)).filter(|was| *was != on) {
            if was { self.core.sites.fetch_sub(1, Ordering::SeqCst) } else { self.core.sites.fetch_add(1, Ordering::SeqCst) };
        }
    }

    #[must_use]
    pub fn is_on(&self, host: &str) -> bool {
        self.of_site(host).is_some_and(|site| !site.off.load(Ordering::SeqCst))
    }

    /// The site is not served any more.
    pub fn forget(&self, host: &str) {
        self.switch(host, false);
        self.sites.lock().unwrap_or_else(PoisonError::into_inner).remove(host);
    }

    /// Decides about a request for the socket.
    fn enter(&self, claim: &Claim, address: Option<IpAddr>, secure: bool, now: u64) -> Result<(String, Admitted), Ended> {
        let http = |status, code, message| Err(Ended::Http(refusal(status, code, message)));
        let (request, shared, core) = (&claim.inner.request, &claim.inner.shared, &self.core);
        // Most sites end here: nobody has switched their line on.
        let Some(site) = self.of_site(&claim.inner.host).filter(|site| !site.off.load(Ordering::SeqCst)) else { return http(404, "AZ_NOT_FOUND", "not found") };
        // A request whose preview cookie no open grant matches never reaches the live version (it is not loaded yet, or the preview is over): it
        // gets the proxy's "not available" page, so no write and no read falls through to the live site.
        if rollout::holds_dead_preview(shared, claim.extras.cookie.as_deref(), now) {
            return http(409, "AZ_PREVIEW_OVER", "this preview is not ready yet, or it is over");
        }
        // The version of this visitor, as the pages choose it.
        let probe = http::parse(format!("GET {PATH} HTTP/1.1\r\nHost: {}", claim.inner.host).as_bytes()).ok();
        let version = probe.and_then(|probe| match rollout::choose(shared, &probe, &Visit { address, extras: &claim.extras, secure }, now) {
            Chosen::Serve { site, .. } => site,
            Chosen::Answer(_) => None,
        });
        let root = version.as_ref().map(|site| site.root);
        let plan = {
            let mut held = site.plan.lock().unwrap_or_else(PoisonError::into_inner);
            match &*held {
                Some((of, plan)) if *of == root => Arc::clone(plan),
                _ => {
                    let plan = Arc::new((core.outside.plan)(version.as_deref()));
                    *held = Some((root, Arc::clone(&plan)));
                    plan
                }
            }
        };
        let anything = relay_of(shared).is_some() || *plan != Plan::default() || (core.outside.functions)(shared).is_some();
        if !anything {
            return http(404, "AZ_NOT_FOUND", "not found");
        }
        let head = Head { method: "GET", path: PATH, host: &claim.inner.host, headers: &request.headers, secure, address };
        if !same_origin(&head) {
            site.numbers.refused.fetch_add(1, Ordering::Relaxed);
            return http(403, "AZ_DENIED_ORIGIN", "the request does not come from a page of this site");
        }
        let upgrade = match ws::read_upgrade(&request.headers) {
            Ok(upgrade) if upgrade.protocols.iter().any(|name| name == PROTOCOL) => upgrade,
            Ok(_) => return http(400, "AZ_BAD_REQUEST", "the subprotocol is azl.v1"),
            Err(why) => return http(400, "AZ_BAD_REQUEST", why),
        };
        let close = |code, reason| {
            site.numbers.refused.fetch_add(1, Ordering::Relaxed);
            Err(Ended::Close { accept: upgrade.accept.clone(), code, reason })
        };
        // The count of the address first: a flood with bad tokens costs no more than one without.
        let stranger = Whose::of(&VisitorClaims::anonymous(), address);
        if site.counts.spend("connect", 1, &stranger.rates(core.most.connects), core.now_ms()).is_err() {
            return close(4429, "AZ_LIMIT");
        }
        let mut tokens = upgrade.protocols.iter().filter_map(|name| name.strip_prefix(TOKEN_PREFIX));
        let token = tokens.next().map(|token| Zeroizing::new(token.to_string()));
        if tokens.next().is_some() {
            return http(400, "AZ_BAD_REQUEST", "there is one token");
        }
        let Ok(mut visitor) = (core.outside.claims)(shared, token.as_deref().map(String::as_str), address, now) else { return close(4401, "AZ_TOKEN") };
        visitor.address = address;
        let whose = Whose::of(&visitor, address);
        let full = || http(503, "AZ_BUSY", "too many connections: try again");
        // An address over all sites, a visitor on this one, then the site and the proxy, which are nobody's fault in particular.
        let (what, most) = if visitor.signed_in { ("people", core.most.sockets_of_people) } else { ("socket", core.most.sockets_of_address) };
        let Some(near) = core.near.hold(what, &whose.near(most)) else { return close(4429, "AZ_LIMIT") };
        let of_visitor: Vec<(Who, usize)> = whose.visitor.iter().map(|who| (who.clone(), core.most.sockets_of_visitor)).collect();
        if of_visitor.iter().any(|(who, most)| site.counts.held("socket", who) >= *most) {
            return close(4429, "AZ_LIMIT");
        }
        let Some(own) = site.counts.hold("socket", &[of_visitor, vec![(Who::Site, core.part(core.most.sockets))]].concat()) else { return full() };
        if core.sockets.load(Ordering::SeqCst) >= core.most.sockets {
            return full();
        }
        let hold = [near, own];
        let admitted = Admitted { root, site: Arc::clone(&site), plan, token, visitor, address, whose, hold };
        Ok((upgrade.accept, admitted))
    }

    /// Gives a socket to the thread that holds the fewest.
    fn give(&self, entry: Entry) {
        let mut hands = self.hands.lock().unwrap_or_else(PoisonError::into_inner);
        if hands.len() < self.core.most.hands && hands.iter().all(|hand| hand.sockets() > 0) {
            // Without a thread more the ones that are there take it.
            let another = Hand::start(&self.core, hands.len()).ok();
            hands.extend(another);
        }
        if let Some(hand) = hands.iter().min_by_key(|hand| hand.sockets()) {
            hand.take(entry);
        }
    }
}

#[cfg(test)]
#[path = "bed_test.rs"]
mod bed;
#[cfg(test)]
#[path = "abuse_test.rs"]
mod abuse;
#[cfg(test)]
#[path = "line_test.rs"]
mod tests;
