//! Questions that are asked ahead, for a person who is signed in and whose database is far away.
//!
//! Such a person gets no kept answer ([`super`]): each question of a page goes to the database, one after the other, and with a way of 200 ms a page of
//! the admin area takes ten seconds. So the proxy remembers which questions a page asked, and when the same person opens it again, it asks all of them
//! at once as soon as the app is at its database ([`crate::relay::everybody`]). An answer is given to that one request, once, and soon after it was
//! asked: it is what the database would have said to the request itself. A question that the page asks twice is asked twice, the second time after the
//! first answer was given, so a page that waits for a change sees it. What the request writes takes the answers of those tables away, for itself too.
//! They are asked again after the write where a server gives every connection what another one has written ([`Visit::wrote`]).
//!
//! The list of questions holds personal values. It is in memory alone, for a person and a page, with a cap of size and age, and no log names a text.
//! Only what [`super::judge`] calls a plain read is on it, and never a statement whose rows are counted for the next one.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use super::{Key, Question};
use crate::sqlgate::resultcache::Tables;

/// The most persons of a site, pages of a person, and questions of a page.
const MOST_PERSONS: usize = 100;
const MOST_PAGES: usize = 30;
const MOST_ASKS: usize = 1_000;
/// The longest question, and the bytes of all lists of a site.
const MOST_TEXT: usize = 8 * 1024;
const MOST_BYTES: usize = 16 * 1024 * 1024;
const MOST_OF_ONE: usize = 4 * 1024 * 1024;
/// The bytes of all answers of a site that wait to be used.
const MOST_HELD: usize = 64 * 1024 * 1024;
/// How long a list is good for, and how long a path is not asked for ahead when its answers were not used.
const AGE: Duration = Duration::from_secs(4 * 3600);
const POOR_FOR: Duration = Duration::from_secs(600);
/// The most requests at a time that something is asked ahead for.
const MOST_RUNNING: usize = 64;
/// The longest wait of a request for an answer that is on its way: then the app asks itself, this question and all others.
const MOST_WAIT: Duration = Duration::from_secs(3);
/// How long an answer is good for after it was asked. A page with twenty plugins runs for ten seconds and more, and WordPress itself reads its settings
/// once for all of that time. A request that changes something gets shorter ones: a plugin takes a lock in one table and then asks another one what is
/// left to do.
const GOOD_FOR: Duration = Duration::from_secs(60);
const GOOD_FOR_A_CHANGE: Duration = Duration::from_secs(10);
/// How often one question is asked ahead for one request that writes.
const MOST_TIMES: u8 = 4;

/// One question of a page.
#[derive(Debug, PartialEq, Eq)]
pub struct Plain {
    pub key: Key,
    pub question: Question,
    pub tables: Vec<String>,
}

/// A question on the list of a page.
#[derive(Clone)]
struct Asked {
    plain: Arc<Plain>,
    /// The page asked it once more after it had written.
    again: bool,
    /// How often it asked it without a write in between.
    times: u8,
}

/// A question that the app asked in this request.
struct Seen {
    asked: Asked,
    /// A table of it was written since.
    is_old: bool,
    count: u8,
}

struct Page {
    at: Instant,
    /// The path without its query: another post in the same editor asks much of the same.
    path: Key,
    asks: Vec<Asked>,
    bytes: usize,
}

/// How the pages of one path use what is asked ahead.
struct Use {
    at: Instant,
    /// How often in a row most of it was not used.
    poor: u32,
    /// Nothing is asked ahead before this.
    rests: Option<Instant>,
}

struct Person {
    last: Instant,
    requests: u32,
    pages: HashMap<Key, Page>,
    paths: HashMap<Key, Use>,
}

impl Person {
    fn bytes(&self) -> usize {
        self.pages.values().map(|page| page.bytes).sum()
    }

    /// Makes room for the newest page.
    fn tidy(&mut self) {
        while self.pages.len() > MOST_PAGES || self.bytes() > MOST_OF_ONE {
            let Some(oldest) = self.pages.iter().min_by_key(|(_, page)| page.at).map(|(key, _)| *key) else { break };
            self.pages.remove(&oldest);
        }
        while self.paths.len() > MOST_PAGES {
            let Some(oldest) = self.paths.iter().min_by_key(|(_, one)| one.at).map(|(key, _)| *key) else { break };
            self.paths.remove(&oldest);
        }
    }
}

#[derive(Default)]
struct Inner {
    persons: HashMap<Key, Person>,
    running: HashMap<String, Arc<Visit>>,
}

/// The lists of a site, and the requests that run.
#[derive(Default)]
pub struct Ahead {
    inner: Mutex<Inner>,
    /// The bytes of the answers that wait.
    held: Arc<AtomicUsize>,
    asked: AtomicU64,
    used: AtomicU64,
}

/// Rows that wait to be used; they count until they are dropped.
struct Rows {
    rows: Arc<[u8]>,
    held: Arc<AtomicUsize>,
}

impl Drop for Rows {
    fn drop(&mut self) {
        self.held.fetch_sub(self.rows.len(), Ordering::Relaxed);
    }
}

/// An answer, and the number of the asking it belongs to.
struct Slot {
    ticket: u32,
    plain: Arc<Plain>,
    /// Its place in the list.
    at: usize,
    since: Instant,
    /// None while it is on its way.
    rows: Option<Rows>,
}

#[derive(Default)]
struct State {
    /// The questions of the last time, and how often each was asked now.
    list: Vec<(Asked, u8)>,
    /// What waits to be asked, as places in the list.
    queue: VecDeque<usize>,
    slots: HashMap<Key, Slot>,
    /// What the request itself writes: nothing is asked of these tables.
    wrote: BTreeSet<String>,
    wrote_all: bool,
    /// What the app asked, in its order: the list for the next time.
    seen: Vec<Seen>,
    known: HashMap<Key, usize>,
    /// Something waits since the last [`Visit::has_more`].
    has_more: bool,
    has_begun: bool,
    over: bool,
    /// How many were given to be asked, how many of them were not, and how many the app took.
    asked: u32,
    left: u32,
    used: u32,
}

impl State {
    fn is_written(&self, plain: &Plain) -> bool {
        self.wrote_all || plain.tables.iter().any(|table| self.wrote.contains(table))
    }

    fn note(&mut self, plain: Arc<Plain>) {
        let key = plain.key;
        if let Some(seen) = self.known.get(&key).and_then(|at| self.seen.get_mut(*at)) {
            let is_old = std::mem::take(&mut seen.is_old);
            seen.count = if is_old { 1 } else { seen.count.saturating_add(1) };
            seen.asked.again |= is_old;
            seen.asked.times = seen.asked.times.max(seen.count);
        } else if self.seen.len() < MOST_ASKS && plain.question.text.len() <= MOST_TEXT {
            self.known.insert(key, self.seen.len());
            self.seen.push(Seen { asked: Asked { plain, again: false, times: 1 }, is_old: false, count: 1 });
        }
        // The page asked it several times the last time: it is asked again, after this one.
        let count = self.known.get(&key).and_then(|at| self.seen.get(*at)).map_or(u8::MAX, |seen| seen.count);
        let due = self.list.iter().position(|(one, asks)| one.plain.key == key && count < one.times && *asks < MOST_TIMES && !self.is_written(&one.plain));
        if let Some(at) = due.filter(|at| !self.over && !self.slots.contains_key(&key) && !self.queue.contains(at)) {
            self.queue.push_back(at);
            self.has_more = true;
        }
    }
}

/// One request of a person.
pub struct Visit {
    who: Key,
    page: Key,
    path: Key,
    good_for: Duration,
    held: Arc<AtomicUsize>,
    state: Mutex<State>,
    turned: Condvar,
}

impl Visit {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether this is the first connection of the request: now its questions are asked. Not before, for it may have waited for its turn or for a long
    /// upload, and what was asked at its start is old by then.
    #[must_use]
    pub fn begins(&self) -> bool {
        !std::mem::replace(&mut self.lock().has_begun, true)
    }

    /// The request ended, or its database is silent: what is still asked for it is of no use.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.lock().over
    }

    /// Whether a question waits to be asked again since the last call.
    #[must_use]
    pub fn has_more(&self) -> bool {
        std::mem::take(&mut self.lock().has_more)
    }

    /// How many questions wait to be asked.
    #[must_use]
    pub fn waiting(&self) -> usize {
        self.lock().queue.len()
    }

    /// The next question to ask ahead, and the number of the asking; the caller ends it with [`Visit::came`]. `None` when there is none, or the request
    /// is over.
    #[must_use]
    pub fn next(&self) -> Option<(u32, Arc<Plain>)> {
        let mut state = self.lock();
        if state.over {
            return None;
        }
        let next = state.queue.iter().position(|at| state.list.get(*at).is_some_and(|(one, _)| !state.is_written(&one.plain)))?;
        let at = state.queue.remove(next)?;
        let (one, times) = state.list.get_mut(at)?;
        *times += 1;
        let plain = Arc::clone(&one.plain);
        state.asked += 1;
        let ticket = state.asked;
        state.slots.insert(plain.key, Slot { ticket, plain: Arc::clone(&plain), at, since: Instant::now(), rows: None });
        Some((ticket, plain))
    }

    /// The answer to a question that [`Visit::next`] gave, `None` when there is none.
    pub fn came(&self, ticket: u32, key: &Key, rows: Option<Arc<[u8]>>) {
        let rows = rows.and_then(|rows| {
            let all = self.held.fetch_add(rows.len(), Ordering::Relaxed) + rows.len();
            let rows = Rows { rows, held: Arc::clone(&self.held) };
            (all <= MOST_HELD).then_some(rows)
        });
        let mut state = self.lock();
        // One that was written meanwhile is not there any more, or is asked again under another number.
        if state.slots.get(key).is_some_and(|slot| slot.ticket == ticket) {
            match (rows, state.slots.get_mut(key)) {
                (Some(rows), Some(slot)) => slot.rows = Some(rows),
                _ => drop(state.slots.remove(key)),
            }
        }
        drop(state);
        self.turned.notify_all();
    }

    /// There was no connection to ask a question that [`Visit::next`] gave: it waits for another one, or until the app asks it itself.
    pub fn leave(&self, ticket: u32, key: &Key) {
        let mut state = self.lock();
        if let Some(at) = state.slots.get(key).filter(|slot| slot.ticket == ticket).map(|slot| slot.at) {
            state.slots.remove(key);
            state.queue.push_front(at);
            state.left += 1;
        }
        drop(state);
        self.turned.notify_all();
    }

    /// The answer for the app, when it was asked ahead: once, and as long as it is good. One that is on its way is waited for.
    #[must_use]
    pub fn take(&self, key: &Key) -> Option<Arc<[u8]>> {
        let mut state = self.lock();
        let until = Instant::now() + MOST_WAIT;
        while state.slots.get(key).is_some_and(|slot| slot.rows.is_none()) {
            let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) else {
                // The database is silent: nothing more is waited for, and nothing more is asked ahead.
                state.over = true;
                state.queue.clear();
                state.slots.retain(|_, slot| slot.rows.is_some());
                return None;
            };
            state = self.turned.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        // The app asks what is not here itself.
        let State { queue, list, .. } = &mut *state;
        queue.retain(|at| list.get(*at).is_some_and(|(one, _)| one.plain.key != *key));
        let slot = state.slots.remove(key).filter(|slot| slot.since.elapsed() < self.good_for)?;
        state.used += 1;
        state.note(slot.plain);
        slot.rows.map(|rows| Arc::clone(&rows.rows))
    }

    /// The app asked this of the database itself.
    pub fn saw(&self, plain: Plain) {
        self.lock().note(Arc::new(plain));
    }

    /// The request is about to write these tables: their answers are gone, and nothing is asked of them until [`Visit::wrote`].
    pub fn writes(&self, tables: &Tables) {
        let mut state = self.lock();
        match tables {
            Tables::Known(names) => state.wrote.extend(names.iter().cloned()),
            Tables::Unknown => state.wrote_all = true,
        }
        let State { slots, wrote, wrote_all, seen, .. } = &mut *state;
        let is_written = |plain: &Plain| *wrote_all || plain.tables.iter().any(|table| wrote.contains(table));
        slots.retain(|_, slot| !is_written(&slot.plain));
        seen.iter_mut().filter(|seen| is_written(&seen.asked.plain)).for_each(|seen| seen.is_old = true);
        drop(state);
        self.turned.notify_all();
    }

    /// The request has written these tables, and any connection sees it: what the app is going to ask of them waits to be asked again. It asks the rest
    /// itself: what it asked before the write and not after it, and every question when nobody knows what was written.
    pub fn wrote(&self, tables: &Tables) {
        self.writes(tables);
        let mut state = self.lock();
        let Tables::Known(names) = tables else { return };
        if state.wrote_all || state.over {
            return;
        }
        names.iter().for_each(|name| drop(state.wrote.remove(name)));
        let State { list, queue, slots, known, .. } = &mut *state;
        let waits: HashSet<usize> = queue.iter().copied().collect();
        let is_due = |at: usize, (one, times): &(Asked, u8)| {
            let key = &one.plain.key;
            waits.contains(&at) || (one.plain.tables.iter().any(|table| names.contains(table)) && !slots.contains_key(key) && (one.again || !known.contains_key(key)) && *times < MOST_TIMES)
        };
        *queue = list.iter().enumerate().filter(|(at, one)| is_due(*at, one)).map(|(at, _)| at).collect();
    }
}

/// A request that something is asked ahead for, until it is dropped.
pub struct Running {
    answers: Arc<super::Answers>,
    id: String,
}

impl Running {
    /// The name of the request at the door of the relay.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.answers.ahead.finish(&self.id);
    }
}

impl Ahead {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The request with the name `id`, while it runs.
    #[must_use]
    pub fn find(&self, id: &str) -> Option<Arc<Visit>> {
        self.lock().running.get(id).cloned()
    }

    /// How many questions were asked ahead, and how many of them the apps asked.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.asked.load(Ordering::Relaxed), self.used.load(Ordering::Relaxed))
    }

    /// The questions for a page: the ones of the last time; of a page that is new, the ones of the last page at the same path; else the ones that more
    /// than one page of this person asks.
    fn list(person: &Person, page: &Key, path: &Key) -> Vec<Asked> {
        let good = |page: &&Page| page.at.elapsed() < AGE;
        if person.paths.get(path).and_then(|one| one.rests).is_some_and(|until| Instant::now() < until) {
            return Vec::new();
        }
        if let Some(own) = person.pages.get(page).filter(good) {
            return own.asks.clone();
        }
        if let Some(like) = person.pages.values().filter(good).filter(|page| page.path == *path).max_by_key(|page| page.at) {
            return like.asks.clone();
        }
        let mut count: HashMap<Key, usize> = HashMap::new();
        person.pages.values().filter(good).flat_map(|page| &page.asks).for_each(|one| *count.entry(one.plain.key).or_default() += 1);
        let newest = person.pages.values().filter(good).max_by_key(|page| page.at);
        newest.map(|page| page.asks.iter().filter(|one| count.get(&one.plain.key).is_some_and(|count| *count > 1)).cloned().collect()).unwrap_or_default()
    }

    /// A request of the person `who` for `page` begins, whose path alone is `path`: what it asked the last time is asked ahead when the app comes to its
    /// database ([`Visit::begins`]). `changes`: it is no `GET`. `None` when too many run.
    #[must_use]
    pub fn begin(answers: &Arc<super::Answers>, id: String, who: Key, page: Key, path: Key, changes: bool) -> Option<Running> {
        let ahead = &answers.ahead;
        let mut inner = ahead.lock();
        if inner.running.len() >= MOST_RUNNING {
            return None;
        }
        let list: Vec<(Asked, u8)> = inner.persons.get(&who).map(|person| Ahead::list(person, &page, &path)).unwrap_or_default().into_iter().map(|one| (one, 0)).collect();
        let state = State { queue: (0..list.len()).collect(), list, ..State::default() };
        let visit = Arc::new(Visit { who, page, path, good_for: if changes { GOOD_FOR_A_CHANGE } else { GOOD_FOR }, held: Arc::clone(&ahead.held), state: Mutex::new(state), turned: Condvar::new() });
        inner.running.insert(id.clone(), visit);
        drop(inner);
        Some(Running { answers: Arc::clone(answers), id })
    }

    fn finish(&self, id: &str) {
        let mut inner = self.lock();
        let Some(visit) = inner.running.remove(id) else { return };
        let mut state = visit.lock();
        state.over = true;
        state.queue.clear();
        state.slots.clear();
        let (seen, asked, used) = (std::mem::take(&mut state.seen), state.asked - state.left, state.used);
        let seen: Vec<Asked> = seen.into_iter().map(|seen| seen.asked).collect();
        drop(state);
        visit.turned.notify_all();
        self.asked.fetch_add(u64::from(asked), Ordering::Relaxed);
        self.used.fetch_add(u64::from(used), Ordering::Relaxed);
        let now = Instant::now();
        let person = inner.persons.entry(visit.who).or_insert_with(|| Person { last: now, requests: 0, pages: HashMap::new(), paths: HashMap::new() });
        (person.last, person.requests) = (now, person.requests.saturating_add(1));
        if asked > 0 {
            let one = person.paths.entry(visit.path).or_insert(Use { at: now, poor: 0, rests: None });
            one.at = now;
            one.poor = if used * 2 < asked { one.poor + 1 } else { 0 };
            // After the rest one more try is enough to see that it is as before.
            one.rests = (one.poor >= 2).then(|| now + POOR_FOR);
        }
        // Without a question it never got to its database: the list of before may be good the next time.
        if !seen.is_empty() {
            let bytes = seen.iter().map(|one| one.plain.question.text.len() + 200).sum();
            person.pages.insert(visit.page, Page { at: now, path: visit.path, asks: seen, bytes });
        }
        person.tidy();
        // Who came once or twice goes first: a cookie that somebody makes up takes no room from the ones who work here.
        while inner.persons.len() > MOST_PERSONS || inner.persons.values().map(Person::bytes).sum::<usize>() > MOST_BYTES || inner.persons.values().any(|person| person.last.elapsed() > AGE) {
            let next = |person: &Person| (person.last.elapsed() <= AGE, person.requests.min(3), person.last);
            let Some(oldest) = inner.persons.iter().min_by_key(|(_, person)| next(person)).map(|(key, _)| *key) else { break };
            inner.persons.remove(&oldest);
        }
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
