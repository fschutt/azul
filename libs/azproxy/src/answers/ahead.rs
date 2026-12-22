//! Questions that are asked ahead, for a person who is signed in and whose database is far away.
//!
//! Such a person gets no kept answer ([`super`]): each question of a page goes to the database, one after the other, and with a way of 200 ms a page of
//! the admin area takes ten seconds. So the proxy remembers which questions a page asked, and when the same person opens it again, it asks all of them
//! at once ([`crate::relay::everybody`]). An answer is given to that one request, which began before it was asked, and is thrown away with it: it is
//! what the database would have said to the request itself. What the request writes takes the answers of those tables away, for itself too. They are
//! asked again after the write where a server gives every connection what another one has written ([`Visit::wrote`]).
//!
//! The list of questions holds personal values. It is in memory alone, for a person and a page, with a cap of size and age, and no log names a text.
//! Only what [`super::judge`] calls a plain read is on it, and never a statement whose rows are counted for the next one.

use std::{
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
    },
    time::{Duration, Instant},
};

use super::{Key, Question};
use crate::sqlgate::resultcache::Tables;

/// The most persons of a site, pages of a person, and questions of a page.
const MOST_PERSONS: usize = 100;
const MOST_PAGES: usize = 30;
const MOST_ASKS: usize = 200;
/// The longest question, and the bytes of all lists of a site.
const MOST_TEXT: usize = 8 * 1024;
const MOST_BYTES: usize = 8 * 1024 * 1024;
/// How long a list is good for, and how long a page is not asked for ahead when its answers were not used.
const AGE: Duration = Duration::from_secs(4 * 3600);
const POOR_FOR: Duration = Duration::from_secs(600);
/// The most requests at a time that something is asked ahead for.
const MOST_RUNNING: usize = 64;
/// The longest wait for an answer that is on its way: then the app asks itself.
const MOST_WAIT: Duration = Duration::from_secs(3);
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
}

struct Page {
    at: Instant,
    /// The path without its query: another post in the same editor asks much of the same.
    path: Key,
    asks: Vec<Asked>,
    bytes: usize,
    /// How often in a row most of what was asked ahead was not used.
    poor: u32,
}

struct Person {
    last: Instant,
    pages: HashMap<Key, Page>,
}

#[derive(Default)]
struct Inner {
    persons: HashMap<Key, Person>,
    running: HashMap<String, Arc<Visit>>,
    bytes: usize,
}

type Asker = Box<dyn Fn(&Arc<Visit>) + Send + Sync>;

/// The lists of a site, and the requests that run.
#[derive(Default)]
pub struct Ahead {
    inner: Mutex<Inner>,
    asker: OnceLock<Asker>,
    asked: AtomicU64,
    used: AtomicU64,
}

/// An answer, and the number of the asking it belongs to.
struct Slot {
    ticket: u32,
    plain: Arc<Plain>,
    /// Its place in the list.
    at: usize,
    /// None while it is on its way.
    rows: Option<Arc<[u8]>>,
    is_used: bool,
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
    /// What the app asked, in its order: the list for the next time. True when a table of it was written since.
    seen: Vec<(Asked, bool)>,
    known: HashMap<Key, usize>,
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
        if let Some((asked, is_old)) = self.known.get(&plain.key).and_then(|at| self.seen.get_mut(*at)) {
            asked.again |= std::mem::take(is_old);
        } else if self.seen.len() < MOST_ASKS && plain.question.text.len() <= MOST_TEXT {
            self.known.insert(plain.key, self.seen.len());
            self.seen.push((Asked { plain, again: false }, false));
        }
    }
}

/// One request of a person.
pub struct Visit {
    who: Key,
    page: Key,
    path: Key,
    state: Mutex<State>,
    turned: Condvar,
}

impl Visit {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
        let next = state.queue.iter().position(|at| state.list.get(*at).is_some_and(|(one, _)| !state.is_written(&one.plain)))?;
        let at = state.queue.remove(next)?;
        let (one, times) = state.list.get_mut(at)?;
        *times += 1;
        let plain = Arc::clone(&one.plain);
        state.asked += 1;
        let ticket = state.asked;
        state.slots.insert(plain.key, Slot { ticket, plain: Arc::clone(&plain), at, rows: None, is_used: false });
        Some((ticket, plain))
    }

    /// The answer to a question that [`Visit::next`] gave, `None` when there is none.
    pub fn came(&self, ticket: u32, key: &Key, rows: Option<Arc<[u8]>>) {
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

    /// The answer for the app, when it was asked ahead. One that is on its way is waited for.
    #[must_use]
    pub fn take(&self, key: &Key) -> Option<Arc<[u8]>> {
        let mut state = self.lock();
        let until = Instant::now() + MOST_WAIT;
        loop {
            match state.slots.get_mut(key) {
                Some(Slot { plain, rows: Some(rows), is_used, .. }) => {
                    let (plain, rows) = (Arc::clone(plain), Arc::clone(rows));
                    let is_first = !std::mem::replace(is_used, true);
                    state.used += u32::from(is_first);
                    state.note(plain);
                    return Some(rows);
                }
                Some(_) => {
                    let left = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
                    state = self.turned.wait_timeout(state, left).unwrap_or_else(PoisonError::into_inner).0;
                }
                None => {
                    // The app asks it itself.
                    let State { queue, list, .. } = &mut *state;
                    queue.retain(|at| list.get(*at).is_some_and(|(one, _)| one.plain.key != *key));
                    return None;
                }
            }
        }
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
        seen.iter_mut().filter(|(one, _)| is_written(&one.plain)).for_each(|(_, is_old)| *is_old = true);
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

    /// Who asks the questions of a request, on connections of his own.
    pub fn set_asker(&self, asker: Asker) {
        let _ = self.asker.set(asker);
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
        if let Some(own) = person.pages.get(page).filter(good) {
            return if own.poor >= 2 && own.at.elapsed() < POOR_FOR { Vec::new() } else { own.asks.clone() };
        }
        if let Some(like) = person.pages.values().filter(good).filter(|page| page.path == *path).max_by_key(|page| page.at) {
            return like.asks.clone();
        }
        let mut count: HashMap<Key, usize> = HashMap::new();
        person.pages.values().filter(good).flat_map(|page| &page.asks).for_each(|one| *count.entry(one.plain.key).or_default() += 1);
        let newest = person.pages.values().filter(good).max_by_key(|page| page.at);
        newest.map(|page| page.asks.iter().filter(|one| count.get(&one.plain.key).is_some_and(|count| *count > 1)).cloned().collect()).unwrap_or_default()
    }

    /// A request of the person `who` for `page` begins, whose path alone is `path`: what it asked the last time is asked now. `None` when too many run.
    #[must_use]
    pub fn begin(answers: &Arc<super::Answers>, id: String, who: Key, page: Key, path: Key) -> Option<Running> {
        let ahead = &answers.ahead;
        let mut inner = ahead.lock();
        if inner.running.len() >= MOST_RUNNING {
            return None;
        }
        let list: Vec<(Asked, u8)> = inner.persons.get(&who).map(|person| Ahead::list(person, &page, &path)).unwrap_or_default().into_iter().map(|one| (one, 0)).collect();
        let has_work = !list.is_empty();
        let visit = Arc::new(Visit { who, page, path, state: Mutex::new(State { queue: (0..list.len()).collect(), list, ..State::default() }), turned: Condvar::new() });
        inner.running.insert(id.clone(), Arc::clone(&visit));
        drop(inner);
        if let Some(asker) = ahead.asker.get().filter(|_| has_work) {
            asker(&visit);
        }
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
        let seen: Vec<Asked> = seen.into_iter().map(|(one, _)| one).collect();
        drop(state);
        visit.turned.notify_all();
        self.asked.fetch_add(u64::from(asked), Ordering::Relaxed);
        self.used.fetch_add(u64::from(used), Ordering::Relaxed);
        let now = Instant::now();
        let is_poor = asked >= 8 && used * 2 < asked;
        let person = inner.persons.entry(visit.who).or_insert_with(|| Person { last: now, pages: HashMap::new() });
        person.last = now;
        let before = person.pages.get(&visit.page).map_or(0, |page| page.poor);
        let poor = if is_poor { before.saturating_add(1) } else { 0 };
        let mut grown = 0;
        let mut freed = 0;
        if seen.is_empty() {
            // It never got to its database: the list of before may be good the next time.
            if let Some(page) = person.pages.get_mut(&visit.page) {
                page.poor = poor;
            }
        } else {
            let bytes = seen.iter().map(|one| one.plain.question.text.len() + 200).sum();
            grown = bytes;
            freed = person.pages.insert(visit.page, Page { at: now, path: visit.path, asks: seen, bytes, poor }).map_or(0, |old| old.bytes);
        }
        if person.pages.len() > MOST_PAGES {
            if let Some(oldest) = person.pages.iter().min_by_key(|(_, page)| page.at).map(|(key, _)| *key) {
                freed += person.pages.remove(&oldest).map_or(0, |page| page.bytes);
            }
        }
        inner.bytes = (inner.bytes + grown).saturating_sub(freed);
        while inner.persons.len() > MOST_PERSONS || (inner.bytes > MOST_BYTES && inner.persons.len() > 1) || inner.persons.values().any(|person| person.last.elapsed() > AGE) {
            let Some(oldest) = inner.persons.iter().min_by_key(|(_, person)| person.last).map(|(key, _)| *key) else { break };
            let gone = inner.persons.remove(&oldest).map_or(0, |person| person.pages.values().map(|page| page.bytes).sum());
            inner.bytes = inner.bytes.saturating_sub(gone);
        }
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
