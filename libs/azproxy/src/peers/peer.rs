//! Another server of the network as this one sees it: how it stands, what it said last, how many requests it runs, and the links to it.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    net::{IpAddr, Shutdown, SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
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
/// The most bytes of an answer that is held in memory ([`Peer::ask`]).
pub const MOST_HELD: usize = 64 * 1024 * 1024;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

    /// A link that waits (unless `fresh`), or a new one.
    ///
    /// # Errors
    ///
    /// The error of the connection or of the handshake.
    pub fn lease(self: &Arc<Peer>, own: &BridgeKey, fresh: bool) -> io::Result<Lease> {
        let dismissed = || io::Error::new(io::ErrorKind::PermissionDenied, "it is no server of the network any more");
        if self.is_gone() {
            return Err(dismissed());
        }
        while !fresh {
            // The one that waited the shortest is taken, so that the others run out of their time when there is little to do.
            let Some((number, mut channel, since)) = lock(&self.idle).pop() else { break };
            if since.elapsed() < Duration::from_secs(IDLE_SECONDS) && !channel.is_stale() {
                return Ok(Lease { peer: Arc::clone(self), number, channel: Some(channel), reused: true });
            }
            lock(&self.open).remove(&number);
        }
        let mut last: io::Error = io::Error::new(io::ErrorKind::AddrNotAvailable, "the signed list names no address of this server");
        for address in &self.addresses {
            match self.connect(*address, own) {
                Ok(lease) => return Ok(lease),
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    fn connect(self: &Arc<Peer>, address: IpAddr, own: &BridgeKey) -> io::Result<Lease> {
        let stream = TcpStream::connect_timeout(&SocketAddr::new(address, self.port), CONNECT_TIME)?;
        stream.set_nodelay(true)?;
        let number = self.numbers.fetch_add(1, Ordering::Relaxed);
        let request = format!("GET {}{} HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: {}\r\n\r\n", channel::PATH_PREFIX, self.network, self.network, channel::PROTOCOL);
        lock(&self.open).insert(number, stream.try_clone()?);
        let opened = channel::call(stream, request.as_bytes(), &self.network, own, &self.id, &mut OsRng, Instant::now() + HANDSHAKE_TIME);
        match opened {
            Ok(channel) => {
                self.links.fetch_add(1, Ordering::Relaxed);
                // Taken off the list while the link was opened: `cut` may have run before this socket was there.
                if self.is_gone() {
                    lock(&self.open).remove(&number);
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "it is no server of the network any more"));
                }
                Ok(Lease { peer: Arc::clone(self), number, channel: Some(channel), reused: false })
            }
            Err(error) => {
                lock(&self.open).remove(&number);
                Err(error)
            }
        }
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
