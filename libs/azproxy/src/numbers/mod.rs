//! The numbers of a site, without a line about anybody: visitors, requests, bytes, errors, times, the pages and the places people come
//! from, for each hour and each day.
//!
//! - [`people`]: what a visitor is counted by, which requests are robots, and which names of pages may be kept.
//! - [`key`]: the secret of the day, which is on no disk and gone after the day.
//! - [`lane`]: the counters the workers add to, one set for each worker, so that no core waits for another.
//! - [`Meter`]: the counters of one site. Once a second they are put together ([`Meter::fold`]).
//! - [`keep`]: writes them once a minute and at the end ([`azlin_metrics::tally`] has the format and the folder).
//! - [`sync`]: hands them to the other servers of the network, and takes theirs.
//! - [`crate::numbers_command`]: `azproxy numbers`, which the computer of the owner has too.
//!
//! **What is on the disk:** sums, counts between fixed borders, a sketch of 4096 small numbers for the visitors of a day, and at most 50
//! names of pages and 50 of other sites a day, each asked for by at least [`FEWEST`] different visitors. No address, no browser name, no
//! cookie, no time of a request.
//!
//! **What is in memory besides:** the key of the day; for at most a minute the hashes of the last visitors, so that they are not made for
//! every request; until midnight, for each page, the hashes of its first five visitors, to tell whether they were different ones.

use std::{
    net::IpAddr,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Mutex, MutexGuard, OnceLock, PoisonError,
    },
    time::Duration,
};

use azlin_metrics::tally::{
    book::Book,
    cell::{day_of, hour_of, Cell, Key, ServerId, Span},
    count::{self, crowds, names, times, Id},
    hist::Hist,
    shelf::Shelf,
    top::Counter,
};

pub mod keep;
pub mod key;
pub mod lane;
pub mod look;
pub mod people;
pub mod sync;

pub use lane::lane_here;

use key::SiteKey;
use lane::{Counting, Drained};

use crate::{http, rollout::Visit, server::Shared};

/// How many different visitors of a day must have asked for a page before its name is kept.
pub const FEWEST: u8 = 3;
/// The bytes of the answers are written in whole MiB: in a quiet hour the exact sum is the size of the one page that somebody opened, and the
/// size names the page.
const BYTES_STEP: u64 = 1024 * 1024;
/// The hours and days that wait to be written at most, when the disk takes nothing: two days.
const MOST_WAITING: usize = 50;

pub(crate) fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where an answer was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// It was there already: a file of the version, or a finished page.
    Before,
    /// The app of the site made it on a server.
    Server,
    /// The browser of the visitor made it.
    Browser,
}

/// The end of a request.
#[derive(Clone, Copy, Debug)]
pub struct Done<'a> {
    pub address: Option<IpAddr>,
    pub agent: &'a str,
    /// The `Referer` header as it came.
    pub referrer: &'a str,
    /// The host of the site: a page of its own is no place visitors come from.
    pub host: &'a str,
    /// The path without its query.
    pub path: &'a str,
    /// Whether it was a GET.
    pub get: bool,
    pub status: u16,
    /// The `Content-Type` of the answer, when it has one.
    pub kind: Option<&'a str>,
    pub bytes: u64,
    /// The time until the answer was made, in microseconds.
    pub micros: u64,
    pub made: Made,
}

/// The hour and the day that are counted now.
#[derive(Debug, Default)]
struct Live {
    hour: u32,
    now: Cell,
    today: Cell,
    paths: Counter,
    referrers: Counter,
    /// The mark of the key that the registers were filled with.
    mark: Option<[u8; 8]>,
    /// Finished hours and days that are not written yet.
    waiting: Vec<(Span, u32, Cell)>,
}

/// The counters of one site. A site nobody asks for has none in memory.
#[derive(Debug, Default)]
pub struct Meter {
    counting: OnceLock<Counting>,
    /// The key of the day, for the counters that are made later.
    key: Mutex<Option<std::sync::Arc<SiteKey>>>,
    sockets: AtomicU64,
    most_sockets: AtomicU64,
    live: Mutex<Live>,
    /// The folder of the numbers, once it is open: written by [`keep`], and asked and filled by [`sync`].
    shelf: Mutex<Option<Shelf>>,
}

/// A socket that is open; dropped, it is closed.
#[derive(Debug)]
pub struct Socket<'a>(&'a Meter);

impl Drop for Socket<'_> {
    fn drop(&mut self) {
        self.0.sockets.fetch_sub(1, Relaxed);
    }
}

impl Meter {
    fn counting(&self) -> &Counting {
        self.counting.get_or_init(|| {
            let counting = Counting::new(std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get));
            counting.set_key(held(&self.key).as_ref());
            counting
        })
    }

    /// The folder of the numbers of this site; `None` while it could not be opened.
    pub fn shelf(&self) -> MutexGuard<'_, Option<Shelf>> {
        held(&self.shelf)
    }

    /// Counts the end of a request. `lane` is the number of the worker ([`lane_here`] for a thread that has none).
    pub fn count(&self, lane: usize, done: &Done<'_>) {
        self.counting().count(lane, done);
    }

    /// Counts `more` of a number that is no request: sign-ins, statements ([`azlin_metrics::tally::count`]).
    pub fn add(&self, lane: usize, id: Id, more: u64) {
        self.counting().lane(lane).add(id, more);
    }

    /// Counts how long a statement or a server function took ([`times`]).
    pub fn time(&self, lane: usize, id: u8, micros: u64) {
        self.counting().lane(lane).time(id, micros);
    }

    /// Counts a socket that a visitor opened, and holds it open until the value is dropped.
    pub fn socket(&self, lane: usize) -> Socket<'_> {
        self.add(lane, count::SOCKETS, 1);
        let open = self.sockets.fetch_add(1, Relaxed) + 1;
        self.most_sockets.fetch_max(open, Relaxed);
        Socket(self)
    }

    /// Goes on from what this server wrote about the present hour and day before it started.
    pub fn resume(&self, book: &Book, server: ServerId, now: u64) {
        let hour = hour_of(now);
        let cell = |span: Span, start: u32| book.cells.get(&Key { start, span, server, subject: String::new() }).map(|entry| entry.cell.clone()).unwrap_or_default();
        let mut live = held(&self.live);
        live.hour = hour;
        live.now = cell(Span::Hour, hour);
        live.today = cell(Span::Day, day_of(hour));
        live.paths = live.today.tops.get(&names::PATHS).map(Counter::of).unwrap_or_default();
        live.referrers = live.today.tops.get(&names::REFERRERS).map(Counter::of).unwrap_or_default();
        // The next fold fills the registers from the day that was read.
        live.mark = None;
    }

    /// Whether the open hour is not here yet at `now`: the clock was wrong and was set back. What is counted there would never be kept.
    #[must_use]
    pub fn is_ahead(&self, now: u64) -> bool {
        held(&self.live).hour > hour_of(now).saturating_add(1)
    }

    /// Puts together what the workers counted since the last time. `passed` are the seconds since then in which the machine was awake, `key`
    /// is the key of today: a new one is used from here on. Called by one thread.
    pub fn fold(&self, now: u64, passed: u64, key: Option<&SiteKey>) {
        let mut live = held(&self.live);
        let hour = hour_of(now);
        if live.hour == 0 {
            live.hour = hour;
        }
        if let Some(counting) = self.counting.get() {
            live.take(counting.drain());
        }
        let sockets = self.most_sockets.swap(self.sockets.load(Relaxed), Relaxed);
        let Live { now: present, today, .. } = &mut *live;
        for cell in [present, today] {
            cell.count(count::UP_SECONDS, passed);
            cell.count(count::MOST_SOCKETS, sockets);
        }
        // A clock that was set back goes on in the hour that is open: an hour never opens twice.
        let next_day = day_of(hour) > day_of(live.hour);
        if live.mark != key.map(|key| key.mark) || next_day {
            self.change_key(&mut live, key);
        }
        if hour > live.hour {
            live.turn(hour, next_day);
        }
    }

    /// Puts the registers away under the key they were filled with, and starts new ones.
    fn change_key(&self, live: &mut Live, key: Option<&SiteKey>) {
        let mark = key.map(|key| key.mark);
        let shared = key.map(|key| std::sync::Arc::new(key.clone()));
        // First the key for counters that are made from now on, then the ones that are there.
        *held(&self.key) = shared.clone();
        if let Some(counting) = self.counting.get() {
            // Nobody has a key in between: no visitor of the old key gets into the registers of the new one.
            counting.set_key(None);
            if let Some(mark) = live.mark {
                live.today.keep_crowds(counting, mark);
            }
            counting.clear();
            // After a start with the same key: the visitors of the morning are not counted again.
            if let Some(mark) = mark {
                for (kind, registers) in counting.crowds() {
                    if let Some(sketch) = live.today.sketches.get(&(kind, mark)) {
                        registers.raise_all(sketch);
                    }
                }
            }
            counting.set_key(shared.as_ref());
        }
        live.mark = mark;
    }

    /// What is to be written: the hours and days that ended, and the ones that are open as they are now.
    #[must_use]
    pub fn book(&self, server: ServerId) -> Book {
        let mut live = held(&self.live);
        if live.hour == 0 {
            return Book::default();
        }
        if let (Some(counting), Some(mark)) = (self.counting.get(), live.mark) {
            live.today.keep_crowds(counting, mark);
        }
        live.keep_names();
        let mut book = Book::default();
        let open = [(Span::Hour, live.hour, &live.now), (Span::Day, day_of(live.hour), &live.today)];
        for (span, start, cell) in live.waiting.iter().map(|(span, start, cell)| (*span, *start, cell)).chain(open) {
            let mut cell = cell.clone();
            if let Some(bytes) = cell.counts.get_mut(&count::BYTES) {
                *bytes -= *bytes % BYTES_STEP;
            }
            book.join(&Key { start, span, server, subject: String::new() }, &cell, 0);
        }
        book
    }

    /// The hours and days that ended before `hour` are on the disk.
    pub fn written(&self, hour: u32) {
        held(&self.live).waiting.retain(|(span, start, _)| start.saturating_add(span.hours()) > hour);
    }

    /// Lets go what is remembered of the last visitors ([`lane`]).
    pub fn forget(&self) {
        if let Some(counting) = self.counting.get() {
            counting.forget();
        }
    }

    /// The requests of today, and whether an hour or a day waits to be written.
    #[must_use]
    pub fn state(&self) -> (u64, bool) {
        let live = held(&self.live);
        (live.today.get(count::REQUESTS), !live.waiting.is_empty())
    }
}

impl Live {
    fn take(&mut self, drained: Drained) {
        for cell in [&mut self.now, &mut self.today] {
            for (id, more) in &drained.counts {
                cell.count(*id, *more);
            }
            for (id, bands) in &drained.times {
                cell.hists.entry(*id).or_insert_with(Hist::default).add(bands);
            }
        }
        for (name, seen) in &drained.paths {
            self.paths.note(name, seen.count, &seen.faces);
        }
        for (name, seen) in &drained.referrers {
            self.referrers.note(name, seen.count, &seen.faces);
        }
    }

    fn keep_names(&mut self) {
        for (id, counter) in [(names::PATHS, &mut self.paths), (names::REFERRERS, &mut self.referrers)] {
            if counter.seen() > 0 {
                self.today.tops.insert(id, counter.list(FEWEST));
            }
        }
    }

    /// The hour is over, and with `next_day` the day.
    fn turn(&mut self, hour: u32, next_day: bool) {
        let ended = std::mem::take(&mut self.now);
        self.waiting.push((Span::Hour, self.hour, ended));
        if next_day {
            self.keep_names();
            let ended = std::mem::take(&mut self.today);
            self.waiting.push((Span::Day, day_of(self.hour), ended));
            (self.paths, self.referrers) = (Counter::default(), Counter::default());
        }
        let over = self.waiting.len().saturating_sub(MOST_WAITING);
        self.waiting.drain(..over);
        self.hour = hour;
    }
}

/// Counts the answer of a file or a finished page of a site.
pub(crate) fn of_file(shared: &Shared, request: &http::Request, visit: &Visit<'_>, response: &http::Response, took: Duration) {
    let done = Done {
        address: visit.address,
        agent: visit.extras.user_agent.as_deref().unwrap_or(""),
        referrer: visit.extras.referrer.as_deref().unwrap_or(""),
        host: request.host.as_deref().unwrap_or(""),
        path: &request.path,
        get: request.method == http::Method::Get,
        status: response.status,
        kind: response.header("Content-Type"),
        bytes: if response.send_body { response.body.len() as u64 } else { 0 },
        micros: micros(took),
        made: Made::Before,
    };
    shared.numbers.count(lane_here(), &done);
}

/// Counts an answer from memory ([`crate::kept`]): a page of the app or a file. `lane` is the number of the worker.
pub(crate) fn of_memory(lane: usize, given: &crate::kept::serve::Given<'_>, address: Option<IpAddr>, took: Duration) {
    let ask = &given.ask;
    // The path as every other way has it: one page has one name.
    let decoded = ask.path.contains('%').then(|| http::decode_path(ask.path).ok()).flatten();
    let done = Done {
        address,
        agent: ask.user_agent,
        referrer: ask.referrer,
        host: ask.host,
        path: decoded.as_deref().unwrap_or(ask.path),
        get: !ask.head_only,
        status: given.status,
        kind: Some(&given.copy.parts.content_type),
        bytes: given.body.map_or(0, |body| body.len() as u64),
        micros: micros(took),
        made: Made::Before,
    };
    given.shared.numbers.count(lane, &done);
}

/// Counts an answer of the app of a site: one that it made now, or one of `made` before.
pub(crate) fn of_app(claim: &crate::app::Claim, address: Option<IpAddr>, status: u16, kind: Option<&str>, bytes: u64, took: Duration, made: Made) {
    let done = Done {
        address,
        agent: claim.extras.user_agent.as_deref().unwrap_or(""),
        referrer: claim.extras.referrer.as_deref().unwrap_or(""),
        host: claim.probe.host.as_deref().unwrap_or(""),
        path: &claim.probe.path,
        get: claim.request.method == "GET",
        status,
        kind,
        bytes,
        micros: micros(took),
        made,
    };
    claim.shared.numbers.count(lane_here(), &done);
}

fn micros(took: Duration) -> u64 {
    u64::try_from(took.as_micros()).unwrap_or(u64::MAX)
}

trait KeepCrowds {
    fn keep_crowds(&mut self, counting: &Counting, mark: [u8; 8]);
}

impl KeepCrowds for Cell {
    /// Writes the registers into the cell of the day.
    fn keep_crowds(&mut self, counting: &Counting, mark: [u8; 8]) {
        let mut fresh = Cell::default();
        for (kind, registers) in counting.crowds() {
            let sketch = registers.sketch();
            if !sketch.is_empty() {
                fresh.sketches.insert((kind, mark), sketch);
            }
        }
        self.join(&fresh);
    }
}

/// The kinds of visitors that are counted apart.
const CROWDS: [u8; 2] = [crowds::PEOPLE, crowds::ROBOTS];
/// The kinds of times.
const TIMES: [u8; 3] = [times::ANSWER, times::FUNCTION, times::SQL];

#[cfg(test)]
#[path = "numbers_test.rs"]
mod tests;
