//! What the visitors of a site meet, as sums: requests, errors, speed, cache, the time in the app and in the database, memory.
//!
//! The listeners add to a few counters ([`SiteTraffic::count`], no lock but the read of the list of versions). Every five seconds the
//! loop of the proxy takes what was added since ([`SiteTraffic::sample`]) and puts it into the step of the clock it belongs to: 288
//! steps of five minutes, the last 24 hours. They are kept in `state/traffic.txt` of the site, so a restart loses at most half a
//! minute, and `azproxy status --json --site HOST` shows them ([`Report`]). No visit is written down: no address, no path, no time of a request. While a share of the visitors gets a new
//! version, their addresses are held in memory to tell the visitors apart ([`SiteTraffic::judge`]), for ten minutes each; the end of the
//! share drops them.

use std::{
    collections::{HashMap, VecDeque},
    net::IpAddr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        Arc, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::{Duration, Instant},
};

use azdrive_cli::tools::{exit::Failure, perm};
use serde_json::{json, Value};

use crate::{
    relay::backend::{BackendKind, BindValue, QueryResult, RelayError, SqlBackend, Transaction},
    store::Store,
};

pub const TRAFFIC_HEADER: &str = "azproxy-traffic 2";
/// The length of a step.
pub const STEP_SECONDS: u64 = 300;
/// The steps that are kept: 24 hours.
pub const MOST_STEPS: usize = 288;
/// How far back the status names the requests that a limit refused.
const HOUR_SECONDS: u64 = 3_600;
/// How far back the errors of two versions are compared.
pub const WINDOW_SECONDS: u64 = 600;
/// The most versions that are counted apart: the live one, the new one, and those of the preview links.
const MOST_VERSIONS: usize = 12;
/// The seconds between two writes of the file of a site with visitors, and of one with none.
const SAVE_SECONDS: u64 = 30;
const SAVE_IDLE_SECONDS: u64 = 600;
/// The most bytes of the file that are read: 288 full steps with large numbers are about 150 KiB.
const MAX_FILE_BYTES: u64 = 512 * 1024;
/// The most visitors of one version that are told apart while it is judged; the ones after them count for nothing, on both sides.
const MOST_VISITORS: usize = 65_536;
/// How long an app may take to start when its site does not say it, before the refusals of the app runner count against it.
const START_SECONDS: u64 = 120;
/// The upper ends of the bands of the speed, in microseconds. Each is half as long again as the one before; the last has no end.
const BANDS: [u64; 32] = [
    100, 150, 225, 338, 506, 759, 1_139, 1_709, 2_563, 3_844, 5_767, 8_650, 12_975, 19_462, 29_193, 43_789, 65_684, 98_526, 147_789, 221_684, 332_526, 498_789, 748_183, 1_122_274, 1_683_411, 2_525_117, 3_787_675, 5_681_513, 8_522_269,
    12_783_404, 19_175_106, 28_762_658,
];

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How an answer was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// A file of the version, or an answer that the proxy made by itself.
    File,
    /// The app; `asked` says whether the cache was asked first and had nothing.
    App { asked: bool },
    /// A page of the app that the proxy had kept.
    Cache,
}

/// Whose failure an answer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Nobody's: the answer is one the visitor asked for, or the visitor broke the request off.
    None,
    /// The version answered with a status of 500 or more.
    Version,
    /// The app runner answered for the version: the app is starting, has ended, or did not answer in time.
    Runner,
}

#[derive(Debug, Default)]
struct Counters {
    requests: AtomicU64,
    errors: AtomicU64,
    cache_hits: AtomicU64,
    cache_asks: AtomicU64,
    app_us: AtomicU64,
    app_count: AtomicU64,
    database_us: AtomicU64,
    database_count: AtomicU64,
    limited: AtomicU64,
    bands: [AtomicU64; 32],
}

/// The visitors of a version while a share is on.
#[derive(Debug)]
struct Judged {
    /// The share these visitors belong to: when the owner issued it.
    share: u64,
    /// The app of the version has answered once in this share.
    ready: bool,
    /// How long it may start, and until when.
    start: Duration,
    until: Instant,
    /// When each visitor was here last, and when a request of that visitor failed last.
    visitors: HashMap<IpAddr, (Instant, Option<Instant>)>,
}

#[derive(Debug)]
struct VersionCounters {
    version: u64,
    requests: AtomicU64,
    errors: AtomicU64,
    /// Set while a share is on: only then a request takes the lock of `judged`.
    is_judged: AtomicBool,
    judged: Mutex<Option<Judged>>,
}

/// One visitor: an IPv4 address, or an IPv6 network of 48 bits, which is what one customer of a provider can have.
pub(crate) fn visitor_of(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or_else(|| IpAddr::V6((u128::from(v6) >> 80 << 80).into()), IpAddr::V4),
        v4 @ IpAddr::V4(_) => v4,
    }
}

impl VersionCounters {
    fn new(version: u64) -> VersionCounters {
        VersionCounters { version, requests: AtomicU64::new(0), errors: AtomicU64::new(0), is_judged: AtomicBool::new(false), judged: Mutex::new(None) }
    }

    fn count(&self, status: u16, way: Way, fault: Fault, address: Option<IpAddr>) {
        let failed = status >= 500;
        if self.is_judged.load(Relaxed) {
            if let Some(judged) = held(&self.judged).as_mut() {
                match fault {
                    // Only an answer of the app itself shows that the app is up: a file or a redirect comes from the proxy.
                    Fault::None if !failed && matches!(way, Way::App { .. }) => judged.ready = true,
                    // The app is starting: this says nothing about the version yet.
                    Fault::Runner if !judged.ready && Instant::now() < judged.until => return,
                    _ => {}
                }
                // A failure that is nobody's is one that the visitor made: it counts for nothing.
                if let Some(visitor) = address.map(visitor_of).filter(|_| !failed || fault != Fault::None) {
                    let now = Instant::now();
                    if judged.visitors.len() < MOST_VISITORS || judged.visitors.contains_key(&visitor) {
                        let entry = judged.visitors.entry(visitor).or_insert((now, None));
                        entry.0 = now;
                        if failed {
                            entry.1 = Some(now);
                        }
                    }
                }
            }
        }
        self.requests.fetch_add(1, Relaxed);
        self.errors.fetch_add(u64::from(failed), Relaxed);
    }
}

/// The sums of one step, or of any time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sums {
    pub requests: u64,
    /// Answers with a status of 500 or more.
    pub errors: u64,
    pub cache_hits: u64,
    pub cache_asks: u64,
    pub app_us: u64,
    pub app_count: u64,
    pub database_us: u64,
    pub database_count: u64,
    /// Requests that a limit of the site refused.
    pub limited: u64,
    pub bands: [u64; 32],
}

impl Sums {
    fn of(counters: &Counters) -> Sums {
        let get = |one: &AtomicU64| one.load(Relaxed);
        let mut bands = [0; 32];
        for (slot, band) in bands.iter_mut().zip(&counters.bands) {
            *slot = get(band);
        }
        Sums {
            requests: get(&counters.requests),
            errors: get(&counters.errors),
            cache_hits: get(&counters.cache_hits),
            cache_asks: get(&counters.cache_asks),
            app_us: get(&counters.app_us),
            app_count: get(&counters.app_count),
            database_us: get(&counters.database_us),
            database_count: get(&counters.database_count),
            limited: get(&counters.limited),
            bands,
        }
    }

    fn each(&mut self, other: &Sums, change: fn(u64, u64) -> u64) {
        let pairs = [
            (&mut self.requests, other.requests),
            (&mut self.errors, other.errors),
            (&mut self.cache_hits, other.cache_hits),
            (&mut self.cache_asks, other.cache_asks),
            (&mut self.app_us, other.app_us),
            (&mut self.app_count, other.app_count),
            (&mut self.database_us, other.database_us),
            (&mut self.database_count, other.database_count),
            (&mut self.limited, other.limited),
        ];
        for (mine, theirs) in pairs {
            *mine = change(*mine, theirs);
        }
        for (mine, theirs) in self.bands.iter_mut().zip(&other.bands) {
            *mine = change(*mine, *theirs);
        }
    }

    pub fn add(&mut self, other: &Sums) {
        self.each(other, u64::saturating_add);
    }

    /// The time in microseconds that `percent` of the answers did not take longer than: read from the bands, so it is right to within half of itself. 0 for no answer.
    #[must_use]
    pub fn speed_us(&self, percent: u64) -> u64 {
        let all: u64 = self.bands.iter().sum();
        if all == 0 {
            return 0;
        }
        let want = all.saturating_mul(percent).div_ceil(100).max(1);
        let mut passed = 0u64;
        for (at, held) in self.bands.iter().enumerate() {
            if passed + held >= want {
                let from = if at == 0 { 0 } else { BANDS[at - 1] };
                return from + (BANDS[at] - from).saturating_mul(want - passed) / held;
            }
            passed += held;
        }
        BANDS[31]
    }

    /// The mean time in the app for one request that went to it, in microseconds.
    #[must_use]
    pub fn app_mean_us(&self) -> u64 {
        self.app_us.checked_div(self.app_count).unwrap_or(0)
    }

    /// The time in the database for one request that went to the app, in microseconds (one page asks the database many times).
    #[must_use]
    pub fn database_mean_us(&self) -> u64 {
        self.database_us.checked_div(self.app_count.max(1)).unwrap_or(0)
    }
}

/// Five minutes of a site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The start, in seconds since 1970, a multiple of [`STEP_SECONDS`].
    pub start: u64,
    pub sums: Sums,
    /// The memory the site held at the end of the step.
    pub memory_bytes: u64,
    /// The most requests of one minute, and the start of that minute.
    pub peak: u64,
    pub peak_at: u64,
}

/// The requests and the errors of one version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub requests: u64,
    pub errors: u64,
}

/// The visitors of one version in the last ten minutes, and how many of them saw it fail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Crowd {
    pub visitors: u64,
    pub failed: u64,
}

#[derive(Debug, Default)]
struct Book {
    steps: VecDeque<Step>,
    last: Sums,
    minute: (u64, u64),
    /// For each version, its counters at each look of the last ten minutes.
    looks: VecDeque<(u64, Vec<(u64, Tally)>)>,
    /// When the file was tried last, whether that worked, and the requests it held.
    saved: u64,
    failure: Option<Failure>,
    saved_requests: u64,
}

/// Answers from memory that one thread counted for itself: at a hundred thousand a second, counters that all cores write would cost more
/// than the answers.
#[derive(Clone, Debug, Default)]
pub struct Many {
    /// The ones that were pages of the app; the others were files.
    pages: u64,
    requests: u64,
    bands: [u64; 32],
}

impl Many {
    /// Counts one good answer.
    pub fn count(&mut self, page: bool, took: Duration) {
        let took = micros(took);
        self.requests += 1;
        self.pages += u64::from(page);
        self.bands[BANDS.iter().position(|end| took <= *end).unwrap_or(31)] += 1;
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.requests == 0
    }
}

/// The counters of one site.
#[derive(Debug, Default)]
pub struct SiteTraffic {
    counters: Counters,
    versions: RwLock<Vec<Arc<VersionCounters>>>,
    book: Mutex<Book>,
}

fn micros(took: Duration) -> u64 {
    u64::try_from(took.as_micros()).unwrap_or(u64::MAX)
}

impl SiteTraffic {
    /// Counts one answer. `version` is 0 for an answer of no version (a redirect of a preview link, a site with nothing live).
    pub fn count(&self, version: u64, status: u16, took: Duration, way: Way, fault: Fault, address: Option<IpAddr>) {
        let took = micros(took);
        let failed = status >= 500;
        self.counters.requests.fetch_add(1, Relaxed);
        let band = BANDS.iter().position(|end| took <= *end).unwrap_or(31);
        self.counters.bands[band].fetch_add(1, Relaxed);
        if failed {
            self.counters.errors.fetch_add(1, Relaxed);
        }
        match way {
            Way::File => {}
            Way::Cache => {
                self.counters.cache_hits.fetch_add(1, Relaxed);
                self.counters.cache_asks.fetch_add(1, Relaxed);
            }
            Way::App { asked } => {
                self.counters.app_us.fetch_add(took, Relaxed);
                self.counters.app_count.fetch_add(1, Relaxed);
                self.counters.cache_asks.fetch_add(u64::from(asked), Relaxed);
            }
        }
        if version > 0 {
            self.version(version).count(status, way, fault, address);
        }
    }

    /// Adds what a thread counted for itself. No share is on while answers are counted so: visitors need not be told apart.
    pub fn add(&self, version: u64, many: &Many) {
        self.counters.requests.fetch_add(many.requests, Relaxed);
        self.counters.cache_hits.fetch_add(many.pages, Relaxed);
        self.counters.cache_asks.fetch_add(many.pages, Relaxed);
        for (band, count) in self.counters.bands.iter().zip(many.bands).filter(|(_, count)| *count > 0) {
            band.fetch_add(count, Relaxed);
        }
        if version > 0 {
            self.version(version).requests.fetch_add(many.requests, Relaxed);
        }
    }

    /// Counts the time of one statement in the database.
    pub fn database(&self, took: Duration) {
        self.counters.database_us.fetch_add(micros(took), Relaxed);
        self.counters.database_count.fetch_add(1, Relaxed);
    }

    /// Counts one request that a limit of the site refused. Its answer is counted like every other one.
    pub fn limited(&self) {
        self.counters.limited.fetch_add(1, Relaxed);
    }

    fn version(&self, version: u64) -> Arc<VersionCounters> {
        if let Some(found) = self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().find(|one| one.version == version) {
            return Arc::clone(found);
        }
        let mut versions = self.versions.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = versions.iter().find(|one| one.version == version) {
            return Arc::clone(found);
        }
        if versions.len() >= MOST_VERSIONS {
            versions.remove(0);
        }
        let fresh = Arc::new(VersionCounters::new(version));
        versions.push(Arc::clone(&fresh));
        fresh
    }

    /// Takes what was counted since the last look into the step of `now`.
    pub fn sample(&self, now: u64, memory_bytes: u64) {
        let total = Sums::of(&self.counters);
        let versions: Vec<(u64, Tally)> = self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().map(|one| (one.version, Tally { requests: one.requests.load(Relaxed), errors: one.errors.load(Relaxed) })).collect();
        let mut book = held(&self.book);
        let mut fresh = total.clone();
        fresh.each(&book.last, u64::saturating_sub);
        book.last = total;
        let start = now - now % STEP_SECONDS;
        // Steps of a time that has not come are of a clock that was wrong: they would take everything until then.
        book.steps.retain(|step| step.start <= start + STEP_SECONDS);
        // A clock that was set back adds to the last step: the steps stay in order.
        if book.steps.back().is_none_or(|step| step.start < start) {
            book.steps.push_back(Step { start, ..Step::default() });
        }
        while book.steps.len() > MOST_STEPS || book.steps.front().is_some_and(|step| step.start + STEP_SECONDS * MOST_STEPS as u64 <= start) {
            book.steps.pop_front();
        }
        let minute = now - now % 60;
        book.minute = if book.minute.0 == minute { (minute, book.minute.1 + fresh.requests) } else { (minute, fresh.requests) };
        let busiest = book.minute;
        if let Some(step) = book.steps.back_mut() {
            step.sums.add(&fresh);
            step.memory_bytes = memory_bytes;
            if busiest.1 > step.peak {
                (step.peak_at, step.peak) = busiest;
            }
        }
        book.looks.push_back((now, versions));
        while book.looks.len() > 1 && book.looks.get(1).is_some_and(|(at, _)| at + WINDOW_SECONDS <= now) {
            book.looks.pop_front();
        }
    }

    /// The requests and errors of a version in the last ten minutes, and not before `since`.
    #[must_use]
    pub fn window(&self, version: u64, since: u64, now: u64) -> Tally {
        let since = since.max(now.saturating_sub(WINDOW_SECONDS));
        let book = held(&self.book);
        let of = |looks: &[(u64, Tally)]| looks.iter().find(|(number, _)| *number == version).map(|(_, tally)| *tally).unwrap_or_default();
        // With no look that old, the first one there is: what was before it is not known, and must not count.
        let before = book.looks.iter().take_while(|(at, _)| *at <= since).last().or_else(|| book.looks.front()).map(|(_, looks)| of(looks)).unwrap_or_default();
        let last = book.looks.back().map(|(_, looks)| of(looks)).unwrap_or_default();
        Tally { requests: last.requests.saturating_sub(before.requests), errors: last.errors.saturating_sub(before.errors) }
    }

    /// Starts to judge the versions of a share that was issued at `issued`. The same share again changes nothing; another one starts from
    /// no visitor, and an app may start again. `start_seconds` is how long the app of the site may take to start.
    pub fn judge(&self, versions: [u64; 2], issued: u64, start_seconds: Option<u64>) {
        for counters in versions.map(|version| self.version(version)) {
            let mut judged = held(&counters.judged);
            if judged.as_ref().is_none_or(|judged| judged.share != issued) {
                let start = Duration::from_secs(start_seconds.unwrap_or(START_SECONDS).saturating_add(30));
                *judged = Some(Judged { share: issued, ready: false, start, until: Instant::now() + start, visitors: HashMap::new() });
            }
            counters.is_judged.store(true, Relaxed);
        }
    }

    /// The app of `version` starts, or starts anew: until it has answered, the refusals of the runner say nothing about it.
    pub fn starts(&self, version: u64) {
        let versions = self.versions.read().unwrap_or_else(PoisonError::into_inner);
        let Some(counters) = versions.iter().find(|one| one.version == version) else { return };
        let mut judged = held(&counters.judged);
        if let Some(judged) = judged.as_mut() {
            (judged.ready, judged.until) = (false, Instant::now() + judged.start);
        }
    }

    /// Ends the judging: no share is on.
    pub fn judge_nobody(&self) {
        for counters in self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().filter(|one| one.is_judged.load(Relaxed)) {
            counters.is_judged.store(false, Relaxed);
            *held(&counters.judged) = None;
        }
    }

    /// The visitors of two versions that are judged, in the last ten minutes. An address that is in both is not one visitor: a visitor
    /// stays on one version. It is an office, or a cache in front of the proxy, and it counts for neither.
    #[must_use]
    pub fn crowds(&self, new: u64, old: u64) -> (Crowd, Crowd) {
        let window = Duration::from_secs(WINDOW_SECONDS);
        let of = |version: u64| -> HashMap<IpAddr, bool> {
            let counters = self.version(version);
            let mut judged = held(&counters.judged);
            let Some(judged) = judged.as_mut() else { return HashMap::new() };
            judged.visitors.retain(|_, (seen, _)| seen.elapsed() < window);
            judged.visitors.iter().map(|(visitor, (_, failed))| (*visitor, failed.is_some_and(|at| at.elapsed() < window))).collect()
        };
        let (new, old) = (of(new), of(old));
        let count = |mine: &HashMap<IpAddr, bool>, theirs: &HashMap<IpAddr, bool>| {
            let own = || mine.iter().filter(|(visitor, _)| !theirs.contains_key(visitor));
            Crowd { visitors: own().count() as u64, failed: own().filter(|(_, failed)| **failed).count() as u64 }
        };
        (count(&new, &old), count(&old, &new))
    }

    /// Reads the steps of `state/traffic.txt` back after a start. A file that is not there or is damaged gives an empty day.
    pub fn restore(&self, store: &Store) {
        if let Some(report) = Report::load(store) {
            held(&self.book).steps = report.steps.into();
        }
    }

    /// Writes the steps, at most every half minute, and every ten minutes when nobody came.
    ///
    /// # Errors
    ///
    /// An IO failure (74), and the same one again until the next try works.
    pub fn save(&self, store: &Store, now: u64) -> Result<(), Failure> {
        let versions: Vec<u64> = self.versions.read().unwrap_or_else(PoisonError::into_inner).iter().map(|one| one.version).collect();
        let versions = versions.into_iter().map(|version| (version, self.window(version, 0, now))).collect();
        let mut book = held(&self.book);
        let wait = if book.last.requests == book.saved_requests && book.failure.is_none() { SAVE_IDLE_SECONDS } else { SAVE_SECONDS };
        if now.saturating_sub(book.saved) < wait && now >= book.saved {
            return book.failure.clone().map_or(Ok(()), Err);
        }
        book.saved = now;
        book.saved_requests = book.last.requests;
        let report = Report { checked: now, versions, steps: book.steps.iter().cloned().collect() };
        drop(book);
        let written = perm::write_file(&store.traffic_file(), report.to_text().as_bytes(), 0o600, true);
        held(&self.book).failure = written.as_ref().err().cloned();
        written
    }
}

/// The day of a site, as the proxy last wrote it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub checked: u64,
    /// For each version that answers now: its requests and errors in the last ten minutes.
    pub versions: Vec<(u64, Tally)>,
    /// The oldest first.
    pub steps: Vec<Step>,
}

impl Report {
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{TRAFFIC_HEADER}\nchecked {}\n", self.checked);
        for (version, tally) in &self.versions {
            text.push_str(&format!("version {version} {} {}\n", tally.requests, tally.errors));
        }
        for step in &self.steps {
            let s = &step.sums;
            text.push_str(&format!(
                "step {} {} {} {} {} {} {} {} {} {} {} {} {}",
                step.start, s.requests, s.errors, s.cache_hits, s.cache_asks, s.app_us, s.app_count, s.database_us, s.database_count, s.limited, step.memory_bytes, step.peak, step.peak_at
            ));
            for (at, held) in s.bands.iter().enumerate().filter(|(_, held)| **held > 0) {
                text.push_str(&format!(" {at}:{held}"));
            }
            text.push('\n');
        }
        text
    }

    /// # Errors
    ///
    /// A config failure (78) for a file that is not one of these.
    pub fn parse(text: &str) -> Result<Report, Failure> {
        let bad = || Failure::config("file-line", "the traffic file has a line that is not what this file holds");
        let mut lines = text.lines().peekable();
        if lines.next() != Some(TRAFFIC_HEADER) {
            return Err(bad());
        }
        let checked = lines.next().and_then(|line| line.strip_prefix("checked ")).and_then(|value| value.parse().ok()).ok_or_else(bad)?;
        let mut report = Report { checked, ..Report::default() };
        while let Some(value) = lines.peek().and_then(|line| line.strip_prefix("version ")) {
            lines.next();
            let numbers: Vec<u64> = value.split(' ').map(|part| part.parse().map_err(|_| bad())).collect::<Result<_, _>>()?;
            let [version, requests, errors] = numbers[..] else { return Err(bad()) };
            if report.versions.len() >= MOST_VERSIONS {
                return Err(bad());
            }
            report.versions.push((version, Tally { requests, errors }));
        }
        for line in lines {
            let value = line.strip_prefix("step ").ok_or_else(bad)?;
            let mut parts = value.split(' ');
            let mut numbers = [0u64; 13];
            for slot in &mut numbers {
                *slot = parts.next().and_then(|part| part.parse().ok()).ok_or_else(bad)?;
            }
            let [start, requests, errors, cache_hits, cache_asks, app_us, app_count, database_us, database_count, limited, memory_bytes, peak, peak_at] = numbers;
            let mut bands = [0u64; 32];
            for part in parts {
                let (at, count) = part.split_once(':').ok_or_else(bad)?;
                *at.parse::<usize>().ok().and_then(|at| bands.get_mut(at)).ok_or_else(bad)? = count.parse().map_err(|_| bad())?;
            }
            if report.steps.len() >= MOST_STEPS || report.steps.last().is_some_and(|last| last.start >= start) {
                return Err(bad());
            }
            report.steps.push(Step { start, sums: Sums { requests, errors, cache_hits, cache_asks, app_us, app_count, database_us, database_count, limited, bands }, memory_bytes, peak, peak_at });
        }
        Ok(report)
    }

    /// The day of a site; `None` when there is no file, or a damaged one.
    #[must_use]
    pub fn load(store: &Store) -> Option<Report> {
        let bytes = perm::read_capped(&store.traffic_file(), MAX_FILE_BYTES).ok()?;
        Report::parse(std::str::from_utf8(&bytes).ok()?).ok()
    }

    /// The sums of all steps.
    #[must_use]
    pub fn total(&self) -> Sums {
        let mut total = Sums::default();
        for step in &self.steps {
            total.add(&step.sums);
        }
        total
    }

    /// The requests that a limit of the site refused in the last hour before `now`, to the step.
    #[must_use]
    pub fn limited_in_an_hour(&self, now: u64) -> u64 {
        self.steps.iter().filter(|step| step.start + HOUR_SECONDS > now && step.start <= now).map(|step| step.sums.limited).sum()
    }

    /// The spells with far more visitors than usual: steps whose busiest minute is over five times the one in the middle of the day
    /// (and over 60 requests), joined when they follow each other. Start and end in seconds since 1970.
    #[must_use]
    pub fn surges(&self) -> Vec<(u64, u64)> {
        let mut peaks: Vec<u64> = self.steps.iter().map(|step| step.peak).collect();
        peaks.sort_unstable();
        let usual = peaks.get(peaks.len() / 2).copied().unwrap_or(0);
        let mut out: Vec<(u64, u64)> = Vec::new();
        for step in self.steps.iter().filter(|step| peaks.len() >= 12 && step.peak > 60 && step.peak > usual.saturating_mul(5)) {
            let end = step.start + STEP_SECONDS;
            match out.last_mut() {
                Some(last) if last.1 == step.start => last.1 = end,
                _ => out.push((step.start, end)),
            }
        }
        out
    }

    /// The same as JSON: the sums of the day, and with `series` one row for each step.
    #[must_use]
    pub fn to_json(&self, series: bool) -> Value {
        let total = self.total();
        let peak = self.steps.iter().max_by_key(|step| step.peak);
        let mut value = json!({
            "checked": self.checked,
            "step_seconds": STEP_SECONDS,
            "requests": total.requests,
            "errors": total.errors,
            "limited": total.limited,
            "limited_in_an_hour": self.limited_in_an_hour(self.checked),
            "p50_us": total.speed_us(50),
            "p95_us": total.speed_us(95),
            "peak": peak.map_or(0, |step| step.peak),
            "peak_at": peak.map_or(0, |step| step.peak_at),
            "cache_hits": total.cache_hits,
            "cache_asks": total.cache_asks,
            "app_us": total.app_mean_us(),
            "database_us": total.database_mean_us(),
            "database_statements": total.database_count,
            "memory_bytes": self.steps.last().map_or(0, |step| step.memory_bytes),
            "surges": self.surges().iter().map(|(from, to)| json!([from, to])).collect::<Vec<_>>(),
            "versions": self.versions.iter().map(|(version, tally)| json!({ "version": version, "requests": tally.requests, "errors": tally.errors })).collect::<Vec<_>>(),
        });
        if series {
            value["steps"] = self
                .steps
                .iter()
                .map(|step| {
                    let s = &step.sums;
                    json!([step.start, s.requests, s.errors, s.speed_us(50), s.speed_us(95), s.cache_hits, s.cache_asks, s.app_mean_us(), s.database_mean_us(), step.memory_bytes, step.peak, s.app_count])
                })
                .collect();
        }
        value
    }
}

/// A backend whose time counts as time in the database of a site.
pub struct Timed {
    inner: Arc<dyn SqlBackend>,
    traffic: Arc<SiteTraffic>,
}

impl Timed {
    #[must_use]
    pub fn new(inner: Arc<dyn SqlBackend>, traffic: Arc<SiteTraffic>) -> Timed {
        Timed { inner, traffic }
    }

    fn timed<T>(&self, call: impl FnOnce() -> T) -> T {
        let started = Instant::now();
        let result = call();
        self.traffic.database(started.elapsed());
        result
    }
}

impl SqlBackend for Timed {
    fn kind(&self) -> BackendKind {
        self.inner.kind()
    }

    fn check(&self) -> Result<(), RelayError> {
        self.inner.check()
    }

    fn reusable(&self) -> bool {
        self.inner.reusable()
    }

    fn prepare(&self, sql: &str) -> Result<(), RelayError> {
        self.inner.prepare(sql)
    }

    fn execute(&self, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        self.timed(|| self.inner.execute(sql, args, row_cap))
    }

    fn execute_in(&self, kind: crate::sqlgate::allowlist::Kind, sql: &str, args: &[BindValue], row_cap: usize) -> Result<QueryResult, RelayError> {
        self.timed(|| self.inner.execute_in(kind, sql, args, row_cap))
    }

    // The statements inside of a transaction go around this counter.
    fn begin(&self) -> Result<Box<dyn Transaction>, RelayError> {
        self.inner.begin()
    }
}

#[cfg(test)]
#[path = "traffic_test.rs"]
mod tests;
