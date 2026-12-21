//! Another server of the network as this one sees it: how it stands, what it said last, how many requests it runs, and the links to it.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    net::{IpAddr, Shutdown, SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::{Duration, Instant},
};

use azlin_sdt::BridgeKey;
use azul_crypto::rng::OsRng;

use super::{
    channel::{self, Channel, Kind},
    health::{Report, Standing},
};

/// The links to one server that wait for the next request at most; more are closed after their request.
pub const MOST_IDLE: usize = 64;
/// A link that waited this long is closed. The other side waits longer ([`super::answer::IDLE_SECONDS`]), so it is not the one that ends it.
pub const IDLE_SECONDS: u64 = 45;
/// A time in milliseconds; ten times as long in the tests, whose arithmetic is not optimized and which share the machine with a build.
pub(crate) const fn patient(milliseconds: u64) -> Duration {
    Duration::from_millis(if cfg!(test) { milliseconds * 10 } else { milliseconds })
}

/// The time a server has to take a connection, and to end the handshake.
pub const CONNECT_TIME: Duration = patient(1500);
pub const HANDSHAKE_TIME: Duration = patient(3000);
/// The links that are opened to one server at the same moment. More requests wait for one of them, or for a link that comes back: a visitor
/// chooses how many requests come at once, and must not choose how many handshakes a server has to do.
pub const MOST_OPENING: usize = 8;
/// The most bytes of an answer that is held in memory ([`Peer::ask`]).
pub const MOST_HELD: usize = 64 * 1024 * 1024;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why there is no link.
#[derive(Debug)]
pub enum NoLink {
    /// Nobody listens at its addresses, or no way leads there: that counts against the server.
    Unreachable(String),
    /// Anything else (its places are taken, the time was too short, this server has no socket left): it does not. The health question, which
    /// no visitor can bring about, decides.
    NotNow(String),
}

impl NoLink {
    #[must_use]
    pub fn words(&self) -> &str {
        match self {
            NoLink::Unreachable(words) | NoLink::NotNow(words) => words,
        }
    }
}

impl From<NoLink> for io::Error {
    fn from(why: NoLink) -> io::Error {
        let kind = if matches!(why, NoLink::Unreachable(_)) { io::ErrorKind::ConnectionRefused } else { io::ErrorKind::WouldBlock };
        io::Error::new(kind, why.words().to_string())
    }
}

/// Whether the error of a connection says that nobody is there.
fn nobody_there(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable | io::ErrorKind::TimedOut | io::ErrorKind::AddrNotAvailable)
}

const GONE: &str = "it is no server of the network any more";

/// A place among the links that are being opened; free again when this is dropped.
struct Opening<'a>(&'a Peer);

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        *lock(&self.0.opening) -= 1;
        self.0.bell.notify_one();
    }
}

/// Another server of a network.
#[derive(Debug)]
pub struct Peer {
    pub name: String,
    /// The fingerprint of its key.
    pub id: String,
    pub network: String,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    standing: Mutex<Standing>,
    report: RwLock<Option<Arc<Report>>>,
    /// The requests that run there for each app, as it said last, with the ones sent since.
    running: Mutex<BTreeMap<String, u32>>,
    all_running: AtomicU32,
    idle: Mutex<Vec<(u64, Channel, Instant)>>,
    /// The link of the health question.
    health: Mutex<Option<Lease>>,
    /// The links that are being opened, and the bell for the requests that wait for one of them or for one that comes back.
    opening: Mutex<usize>,
    bell: Condvar,
    /// The signed list names it no more: no link is opened to it again.
    gone: AtomicBool,
    /// Something on a link to it went wrong: it is asked how it stands at once, not at the next turn.
    soon: AtomicBool,
    /// The sockets of all links, to end them when the server is down or no member any more.
    open: Mutex<HashMap<u64, TcpStream>>,
    numbers: AtomicU64,
    /// Requests passed to it, the ones that failed on the way, links opened, and the microseconds of the last health answer.
    pub passed: AtomicU64,
    pub failed: AtomicU64,
    pub links: AtomicU64,
    pub answer_micros: AtomicU64,
    /// The digest of the files of each app, as it said last, and when its last report came.
    files: Mutex<BTreeMap<String, [u8; 16]>>,
    reported: Mutex<Option<Instant>>,
    /// Why the last try failed.
    problem: Mutex<String>,
}

/// A link in use. It goes back to the ones that wait with [`Lease::done`]; dropped, it is closed.
#[derive(Debug)]
pub struct Lease {
    peer: Arc<Peer>,
    number: u64,
    channel: Option<Channel>,
    /// Whether it waited in the pool: the other side may have gone since.
    pub reused: bool,
}

impl Lease {
    /// # Errors
    ///
    /// A closed link.
    pub fn channel(&mut self) -> io::Result<&mut Channel> {
        self.channel.as_mut().ok_or_else(|| io::ErrorKind::NotConnected.into())
    }

    /// The question was answered to its end: the link can carry the next one.
    pub fn done(mut self) {
        if let Some(channel) = self.channel.take() {
            let mut idle = lock(&self.peer.idle);
            if idle.len() < MOST_IDLE && lock(&self.peer.open).contains_key(&self.number) {
                idle.push((self.number, channel, Instant::now()));
                drop(idle);
                self.peer.ring();
            } else {
                drop(idle);
                lock(&self.peer.open).remove(&self.number);
            }
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.channel.is_some() {
            lock(&self.peer.open).remove(&self.number);
        }
    }
}

impl Peer {
    #[must_use]
    pub fn new(name: &str, id: &str, network: &str, addresses: &[IpAddr], port: Option<u16>) -> Peer {
        Peer {
            name: name.to_string(),
            id: id.to_string(),
            network: network.to_string(),
            addresses: addresses.to_vec(),
            port: port.unwrap_or(80),
            standing: Mutex::default(),
            report: RwLock::new(None),
            running: Mutex::default(),
            all_running: AtomicU32::new(0),
            idle: Mutex::default(),
            health: Mutex::default(),
            opening: Mutex::new(0),
            bell: Condvar::new(),
            gone: AtomicBool::new(false),
            soon: AtomicBool::new(false),
            open: Mutex::default(),
            numbers: AtomicU64::new(0),
            passed: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            links: AtomicU64::new(0),
            answer_micros: AtomicU64::new(0),
            files: Mutex::default(),
            reported: Mutex::default(),
            problem: Mutex::default(),
        }
    }

    #[must_use]
    pub fn is_up(&self) -> bool {
        lock(&self.standing).is_up()
    }

    #[must_use]
    pub fn is_doubtful(&self) -> bool {
        lock(&self.standing).is_doubtful()
    }

    #[must_use]
    pub fn is_known(&self) -> bool {
        lock(&self.standing).is_known()
    }

    #[must_use]
    pub fn report(&self) -> Option<Arc<Report>> {
        self.report.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    #[must_use]
    pub fn problem(&self) -> String {
        lock(&self.problem).clone()
    }

    /// Takes a report: what runs there now is what it says.
    pub fn take(&self, report: Report) {
        *lock(&self.running) = report.sites.iter().map(|site| (site.host.clone(), site.running)).collect();
        self.all_running.store(report.running, Ordering::Relaxed);
        *lock(&self.files) = report.sites.iter().filter_map(|site| Some((site.host.clone(), site.files?))).collect();
        *lock(&self.reported) = Some(Instant::now());
        *self.report.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(report));
    }

    /// The digest of the files of `app` there.
    #[must_use]
    pub fn files(&self, app: &str) -> Option<[u8; 16]> {
        lock(&self.files).get(app).copied()
    }

    pub fn set_files(&self, app: &str, digest: [u8; 16]) {
        lock(&self.files).insert(app.to_string(), digest);
    }

    /// Whether its last report is older than `at`.
    #[must_use]
    pub fn reported_before(&self, at: Instant) -> bool {
        lock(&self.reported).is_none_or(|reported| reported < at)
    }

    /// Notes an answer or a failure of the link; returns the new state when it changed. A server that went down loses its links, so a
    /// request that waits on one ends now and can be asked elsewhere.
    pub fn note(&self, result: Result<(), String>, now: u64) -> Option<bool> {
        let changed = lock(&self.standing).note(result.is_ok(), now);
        *lock(&self.problem) = result.err().unwrap_or_default();
        if changed == Some(false) {
            self.cut();
        }
        changed
    }

    /// It is no server of the network any more: its links end, and none is opened again, also by a request or a copy that is on its way.
    pub fn dismiss(&self) {
        self.gone.store(true, Ordering::SeqCst);
        self.cut();
        // The kept link holds this server itself: it is let go, or neither would ever end.
        self.forget_health();
    }

    /// Lets the link of the health question go. A question that runs lets it go itself when it sees that the server is gone.
    pub fn forget_health(&self) {
        if let Ok(mut kept) = self.health.try_lock() {
            let link = kept.take();
            drop(kept);
            drop(link);
        }
    }

    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Has it asked how it stands at once. What happens to one request never counts against a server by itself: a visitor would take servers
    /// out of the network with requests that fail.
    pub fn look_soon(&self) {
        self.soon.store(true, Ordering::SeqCst);
    }

    /// Whether it is to be asked now; asking takes the wish away.
    #[must_use]
    pub fn takes_look(&self) -> bool {
        self.soon.swap(false, Ordering::SeqCst)
    }

    /// Ends all links.
    pub fn cut(&self) {
        lock(&self.idle).clear();
        for (_, socket) in lock(&self.open).drain() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    /// The requests of `app` and of all apps that run there, as far as this server knows.
    #[must_use]
    pub fn load(&self, app: &str) -> (u32, u32) {
        (lock(&self.running).get(app).copied().unwrap_or(0), self.all_running.load(Ordering::Relaxed))
    }

    /// A request is on its way there.
    pub fn sent(&self, app: &str) {
        *lock(&self.running).entry(app.to_string()).or_insert(0) += 1;
        self.all_running.fetch_add(1, Ordering::Relaxed);
    }

    /// The end of a request: the server said how much runs there now (`RUNNING ALL`), or the link broke and one is taken off.
    pub fn ended(&self, app: &str, said: Option<&str>) {
        let numbers = said.and_then(|text| text.split_once(' ')).and_then(|(running, all)| Some((running.parse::<u32>().ok()?, all.parse::<u32>().ok()?)));
        let mut running = lock(&self.running);
        let entry = running.entry(app.to_string()).or_insert(0);
        if let Some((now, all)) = numbers {
            *entry = now;
            self.all_running.store(all, Ordering::Relaxed);
        } else {
            *entry = entry.saturating_sub(1);
            let _ = self.all_running.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |all| Some(all.saturating_sub(1)));
        }
    }

    /// The links that are open, and those of them that wait.
    #[must_use]
    pub fn link_counts(&self) -> (usize, usize) {
        let idle = lock(&self.idle).len();
        (lock(&self.open).len(), idle)
    }

    /// Wakes one request that waits for a link. The lock is taken so that none is woken between its look and its wait.
    fn ring(&self) {
        drop(lock(&self.opening));
        self.bell.notify_one();
    }

    /// A link that waits (unless `fresh`), or a new one; when [`MOST_OPENING`] are being opened, the first that is to be had.
    ///
    /// # Errors
    ///
    /// Why there is none ([`NoLink`]).
    pub fn lease(self: &Arc<Peer>, own: &BridgeKey, fresh: bool) -> Result<Lease, NoLink> {
        let deadline = Instant::now() + CONNECT_TIME + HANDSHAKE_TIME;
        loop {
            if self.is_gone() {
                return Err(NoLink::NotNow(GONE.to_string()));
            }
            // The one that waited the shortest is taken, so that the others run out of their time when there is little to do.
            while let Some((number, mut channel, since)) = if fresh { None } else { let next = lock(&self.idle).pop(); next } {
                if since.elapsed() < Duration::from_secs(IDLE_SECONDS) && !channel.is_stale() {
                    return Ok(Lease { peer: Arc::clone(self), number, channel: Some(channel), reused: true });
                }
                lock(&self.open).remove(&number);
            }
            let mut opening = lock(&self.opening);
            if *opening < MOST_OPENING {
                *opening += 1;
                break;
            }
            // A link that came back since the look above rang before this lock was taken: it is looked for again without a wait.
            if !fresh && !lock(&self.idle).is_empty() {
                continue;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                return Err(NoLink::NotNow("too many requests wait for a link to it".to_string()));
            };
            drop(self.bell.wait_timeout(opening, left).unwrap_or_else(PoisonError::into_inner));
        }
        let _place = Opening(self);
        let mut last = NoLink::Unreachable("the signed list names no address of this server".to_string());
        for address in &self.addresses {
            match self.connect(*address, own) {
                Ok(lease) => return Ok(lease),
                Err(why) => last = why,
            }
        }
        Err(last)
    }

    fn connect(self: &Arc<Peer>, address: IpAddr, own: &BridgeKey) -> Result<Lease, NoLink> {
        let stream = TcpStream::connect_timeout(&SocketAddr::new(address, self.port), CONNECT_TIME).map_err(|error| if nobody_there(&error) { NoLink::Unreachable(error.to_string()) } else { NoLink::NotNow(error.to_string()) })?;
        let not_now = |error: io::Error| NoLink::NotNow(error.to_string());
        stream.set_nodelay(true).map_err(not_now)?;
        let number = self.numbers.fetch_add(1, Ordering::Relaxed);
        let request = format!("GET {}{} HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: {}\r\n\r\n", channel::PATH_PREFIX, self.network, self.network, channel::PROTOCOL);
        lock(&self.open).insert(number, stream.try_clone().map_err(not_now)?);
        let opened = channel::call(stream, request.as_bytes(), &self.network, own, &self.id, &mut OsRng, Instant::now() + HANDSHAKE_TIME);
        match opened {
            Ok(channel) => {
                self.links.fetch_add(1, Ordering::Relaxed);
                // Taken off the list while the link was opened: `cut` may have run before this socket was there.
                if self.is_gone() {
                    lock(&self.open).remove(&number);
                    return Err(NoLink::NotNow(GONE.to_string()));
                }
                Ok(Lease { peer: Arc::clone(self), number, channel: Some(channel), reused: false })
            }
            Err(error) => {
                lock(&self.open).remove(&number);
                Err(not_now(error))
            }
        }
    }

    /// Asks how the server stands, on a link that is kept for this question alone, so that no number of requests can make it late.
    ///
    /// # Errors
    ///
    /// As [`Peer::ask`].
    pub fn ask_health(self: &Arc<Peer>, own: &BridgeKey, most: usize, wait: Duration) -> io::Result<Vec<u8>> {
        let mut kept = lock(&self.health);
        if self.is_gone() {
            *kept = None;
            return Err(NoLink::NotNow(GONE.to_string()).into());
        }
        if let Some(mut lease) = kept.take() {
            if let Ok((_, body)) = exchange(&mut lease, "health", most, wait) {
                *kept = Some(lease);
                return Ok(body);
            }
        }
        // There was no link, or the server on the other side is a new one.
        let mut last = NoLink::Unreachable("the signed list names no address of this server".to_string());
        for address in &self.addresses {
            match self.connect(*address, own) {
                Ok(mut lease) => {
                    let (_, body) = exchange(&mut lease, "health", most, wait)?;
                    *kept = Some(lease);
                    return Ok(body);
                }
                Err(why) => last = why,
            }
        }
        Err(last.into())
    }

    /// Asks a short question and reads the whole answer: its first record and its body.
    ///
    /// # Errors
    ///
    /// The error of the link, or `InvalidData` for an answer that is none or over `most` bytes.
    pub fn ask(self: &Arc<Peer>, own: &BridgeKey, question: &str, most: usize, wait: Duration) -> io::Result<(String, Vec<u8>)> {
        let mut lease = self.lease(own, false)?;
        match exchange(&mut lease, question, most, wait) {
            Ok(answer) => {
                lease.done();
                Ok(answer)
            }
            // A link that waited may have ended with the server on the other side; the server that is there now gets the question again.
            Err(error) if lease.reused && error.kind() != io::ErrorKind::TimedOut => {
                drop(lease);
                let mut lease = self.lease(own, true)?;
                let answer = exchange(&mut lease, question, most, wait)?;
                lease.done();
                Ok(answer)
            }
            Err(error) => Err(error),
        }
    }
}

fn exchange(lease: &mut Lease, question: &str, most: usize, wait: Duration) -> io::Result<(String, Vec<u8>)> {
    let deadline = Instant::now() + wait;
    let bad = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_string());
    let channel = lease.channel()?;
    channel.set_write_time(wait)?;
    channel.send(Kind::Ask, question.as_bytes())?;
    let (kind, first) = channel.receive(deadline)?;
    if kind != Kind::Reply {
        return Err(bad("the answer does not start as one"));
    }
    let first = String::from_utf8(first).map_err(|_| bad("the answer is not text"))?;
    let mut body = Vec::new();
    loop {
        match channel.receive(deadline)? {
            (Kind::Data, piece) if body.len() + piece.len() <= most => body.extend_from_slice(&piece),
            (Kind::Data, _) => return Err(bad("the answer is too long")),
            (Kind::End, _) => return Ok((first, body)),
            _ => return Err(bad("the answer holds something else")),
        }
    }
}
