//! Another server of the network as this one sees it: what it said last, how many requests it runs, and the links to it ([`azlin_mesh::peer`]).

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU32, AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::Duration,
};

use azlin_mesh::{
    fault::{Fault, Odd},
    list::Server,
    peer::{self as links, Failed, Lease, Question},
    standing::{Change, Standing},
    Me,
};

use super::health::Report;
use crate::proxylist::Member;

/// A time in milliseconds; ten times as long in the tests, whose arithmetic is not optimized and which share the machine with a build.
pub(crate) const fn patient(milliseconds: u64) -> Duration {
    Duration::from_millis(if cfg!(test) { milliseconds * 10 } else { milliseconds })
}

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
    /// The links to it, and whether it is up.
    links: Arc<links::Peer>,
    report: RwLock<Option<Arc<Report>>>,
    /// The requests that run there for each app, as it said last, with the ones sent since.
    running: Mutex<BTreeMap<String, u32>>,
    all_running: AtomicU32,
    /// Requests passed to it, the ones that failed on the way, and the microseconds of the last health answer.
    pub passed: AtomicU64,
    pub failed: AtomicU64,
    pub answer_micros: AtomicU64,
    /// Why the last one failed whose link did not come about or broke, for `azproxy status`. That nobody listens there says the standing.
    last_failure: Mutex<Option<Arc<Failed>>>,
}

impl Peer {
    #[must_use]
    pub fn new(network: &str, member: &Member) -> Peer {
        let port = member.port.unwrap_or(80);
        let addresses = member.addresses.iter().map(|address| SocketAddr::new(*address, port)).collect();
        Peer {
            name: member.name.clone(),
            id: member.id.clone(),
            network: network.to_string(),
            links: Arc::new(links::Peer::new(network, &Server { name: member.name.clone(), id: member.link, addresses, note: String::new() })),
            report: RwLock::new(None),
            running: Mutex::default(),
            all_running: AtomicU32::new(0),
            passed: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            answer_micros: AtomicU64::new(0),
            last_failure: Mutex::default(),
        }
    }

    /// Whether the list says the same of both: then the one that is there stays, with its links.
    #[must_use]
    pub fn is_as(&self, other: &Peer) -> bool {
        self.id == other.id && self.name == other.name && self.network == other.network && self.links.id == other.links.id && self.links.addresses == other.links.addresses
    }

    pub fn standing(&self) -> Standing {
        self.links.standing()
    }

    #[must_use]
    pub fn is_up(&self) -> bool {
        self.standing().is_up()
    }

    /// Whether it counts as up and gave no answer to the last question about its health.
    #[must_use]
    pub fn is_doubtful(&self) -> bool {
        matches!(self.standing(), Standing::Doubtful { .. })
    }

    /// Whether it is to be asked again soon ([`links::Peer::is_turning`]).
    #[must_use]
    pub fn is_turning(&self, now: u64) -> bool {
        self.links.is_turning(now)
    }

    #[must_use]
    pub fn is_known(&self) -> bool {
        self.standing().is_known()
    }

    #[must_use]
    pub fn report(&self) -> Option<Arc<Report>> {
        self.report.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Takes a report: what runs there now is what it says.
    pub fn take(&self, report: Report) {
        *lock(&self.running) = report.sites.iter().map(|site| (site.host.clone(), site.running)).collect();
        self.all_running.store(report.running, Ordering::Relaxed);
        *self.report.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(report));
    }

    /// Notes what came of the question about its health, or that nobody listens there. A server that went down loses its links, so a request that waits on
    /// one ends now and can be asked elsewhere.
    pub fn note(&self, result: Result<(), Failed>, now: u64) -> Change {
        self.links.note(result, now)
    }

    /// Counts a request that failed on the way there.
    pub fn count_failure(&self, why: Failed) {
        self.failed.fetch_add(1, Ordering::Relaxed);
        *lock(&self.last_failure) = Some(Arc::new(why));
    }

    #[must_use]
    pub fn last_failure(&self) -> Option<Arc<Failed>> {
        lock(&self.last_failure).clone()
    }

    /// It is no server of the network any more: its links end, and none is opened again, also by a request or a copy that is on its way.
    pub fn dismiss(&self) {
        self.links.dismiss();
    }

    #[must_use]
    pub fn is_gone(&self) -> bool {
        self.links.is_gone()
    }

    /// Has it asked how it stands at once. What happens to one request never counts against a server by itself: a visitor would take servers
    /// out of the network with requests that fail.
    pub fn look_soon(&self) {
        self.links.look_soon();
    }

    /// Whether it is to be asked now; asking takes the wish away.
    #[must_use]
    pub fn takes_look(&self) -> bool {
        self.links.takes_look()
    }

    /// Ends all links.
    pub fn cut(&self) {
        self.links.cut();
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
            let _ = self.all_running.try_update(Ordering::Relaxed, Ordering::Relaxed, |all| Some(all.saturating_sub(1)));
        }
    }

    /// Closes the links that waited too long.
    pub fn drop_old_links(&self) {
        self.links.drop_old_links();
    }

    /// The links that are open, those of them that wait, and all that were opened since the start.
    #[must_use]
    pub fn link_counts(&self) -> (usize, usize, u64) {
        self.links.link_counts()
    }

    /// A link that waits (unless `fresh`), or a new one.
    ///
    /// # Errors
    ///
    /// Why there is none; the server has not got anything then.
    pub fn lease(&self, me: &Me, fresh: bool) -> Result<Lease, Failed> {
        self.links.lease(me, fresh)
    }

    /// Asks how the server stands, on a link that is kept for this question alone, so that no number of requests can make it late.
    ///
    /// # Errors
    ///
    /// As [`Peer::ask`].
    pub fn ask_health(&self, me: &Me, most: usize, wait: Duration) -> Result<Vec<u8>, Failed> {
        self.links.ask_health(me, &question("health", most, wait)).map(|reply| reply.body)
    }

    /// Asks a short question and reads the whole answer: its first record and its body. Only for questions that do no harm when they are asked twice.
    ///
    /// # Errors
    ///
    /// Why there is no answer, or none that can be read.
    pub fn ask(&self, me: &Me, words: &str, most: usize, wait: Duration) -> Result<(String, Vec<u8>), Failed> {
        let reply = self.links.ask(me, &question(words, most, wait))?;
        let first = String::from_utf8(reply.first).map_err(|_| Failed::NoAnswer(Fault::Odd(Odd::Words)))?;
        Ok((first, reply.body))
    }
}

fn question(words: &str, most: usize, wait: Duration) -> Question<'_> {
    Question { words: words.as_bytes(), most, wait, may_repeat: true }
}
