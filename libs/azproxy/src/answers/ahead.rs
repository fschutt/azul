//! Questions that are asked ahead, for a person who may be signed in and whose database is far away.
//!
//! Such a person gets no kept answer ([`super`]): each question of a page goes to the database, one after the other, and with a way of 200 ms a page of
//! the admin area of a WordPress takes ten seconds. So the proxy remembers which questions a page asked, and when the same person opens it again, it asks all of them
//! at once as soon as the app is at its database ([`crate::relay::everybody`]). An answer is given to that one request, once, and soon after it was
//! asked: it is what the database would have said to the request itself. A question that the page asks twice is asked twice, the second time after the
//! first answer was given, so a page that waits for a change sees it. What the request writes takes the answers of those tables away, for itself too.
//! They are asked again after the write where a server gives every connection what another one has written ([`Visit::wrote`]).
//!
//! A person is a name here: a digest of what his requests say of him ([`crate::peers::ahead`]). An app that gives him a new session with each answer
//! gives him a new name, which belongs to the same person ([`Running::answered`]). Who somebody is decides which questions are asked ahead and nothing
//! more: an answer is given only when the app asks that very question while it makes the page, so one who has the name of another sees nothing of him.
//! What a stranger can do is to come under many names. So a name has a place only once a page answered it, a person who came once or twice takes no
//! place from one who is known, and of too many the ones from the line that has the most places go first.
//!
//! The list of questions holds personal values. It is in memory alone, for a person and a page, with a cap of size and age, and no log names a text.
//! Only what [`super::judge`] calls a plain read is on it, and never a statement whose rows are counted for the next one.

use std::{
    cell::Cell,
    collections::{hash_map, BTreeSet, HashMap, HashSet, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use super::{Key, Question};
use crate::sqlgate::resultcache::Tables;

/// The most pages of a person, and questions of a page.
const MOST_PAGES: usize = 30;
const MOST_ASKS: usize = 1_000;
/// The longest question, and the bytes of all lists of a person.
const MOST_TEXT: usize = 8 * 1024;
const MOST_OF_ONE: usize = 4 * 1024 * 1024;
/// How many pages a person had from the app before he is known.
const KNOWN_FROM: u32 = 3;
/// The most names of a person. With a new one for each answer the older ones are of requests that were on their way at the same time.
const MOST_NAMES: usize = 32;
/// The bytes of all answers of a site that wait to be used.
const MOST_HELD: usize = 64 * 1024 * 1024;
/// How long a list is good for, and how long a path is not asked for ahead when its answers were not used.
const AGE: Duration = Duration::from_secs(4 * 3600);
const POOR_FOR: Duration = Duration::from_secs(600);
/// The most requests at a time that something is asked ahead for.
const MOST_RUNNING: usize = 64;
/// The most of them from one line.
const MOST_OF_A_LINE: usize = 16;
/// The most requests of visitors and of the proxy itself that have a name at a time.
const MOST_GUESTS: usize = 512;
/// All requests of an app get names once so many left no connection open, and none does while so many connections of requests that are over are open.
const CLOSES_FROM: u32 = 3;
const MOST_LEFT: usize = 3;
/// How long after its answer a script may close its connections and count as one that closes them.
const CLOSES_WITHIN: Duration = Duration::from_secs(5);
/// How long no request has a name once it is seen that the app keeps its connections.
const NAMELESS_FOR: Duration = Duration::from_secs(24 * 3600);
/// How long a request that runs keeps the others from a name while nobody knows what the app does.
const TRIED_FOR: Duration = Duration::from_secs(30);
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

struct Listed {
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

/// Who a request is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Who {
    /// A digest of what the request says of him.
    pub name: Key,
    /// The address he comes from.
    pub from: IpAddr,
}

/// What an answer does to the name of the person whom it is for.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Names {
    #[default]
    Same,
    /// His next request has this name.
    Also(Key),
    /// He signed out.
    Ended,
}

/// Whether the app made the page.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    /// With a status of less than 400.
    Made,
    /// It refused or failed, or no answer came.
    #[default]
    NotMade,
}

/// How long a person is there. Each kind has its own places, so the new ones take none from the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Standing {
    New,
    Known,
}

impl Standing {
    /// The most persons of a site, and the most bytes of their lists.
    fn most(self) -> (usize, usize) {
        match self {
            Standing::New => (20, 4 * 1024 * 1024),
            Standing::Known => (80, 12 * 1024 * 1024),
        }
    }
}

/// The part of an address that one line has. Whoever has several addresses has them side by side: a /24, and with IPv6 up to a /48.
fn line_of(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V4(address) => IpAddr::V4(Ipv4Addr::from(u32::from(address) & (u32::MAX << 8))),
        IpAddr::V6(address) => IpAddr::V6(Ipv6Addr::from(u128::from(address) & (u128::MAX << 80))),
    }
}

struct Person {
    names: VecDeque<Key>,
    from: IpAddr,
    last: Instant,
    /// How many pages the app made for him.
    made: u32,
    pages: HashMap<Key, Listed>,
    paths: HashMap<Key, Use>,
}

impl Person {
    fn bytes(&self) -> usize {
        self.pages.values().map(|page| page.bytes).sum()
    }

    fn standing(&self) -> Standing {
        if self.made < KNOWN_FROM { Standing::New } else { Standing::Known }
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

/// The number of a person, which is never given again.
type Place = u64;

#[derive(Default)]
struct Inner {
    /// Whose a name is.
    names: HashMap<Key, Place>,
    persons: HashMap<Place, Person>,
    next: Place,
    running: HashMap<String, Named>,
    habit: Habit,
    /// The connections that are open and whose requests are over.
    left: usize,
}

/// What the app does with its connections when a request is over. One that it keeps for the next request has the name of the first: the next would open
/// another one, and none of them would ever be used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Habit {
    /// So many requests left none open. One request at a time has a name.
    Tried { good: u32 },
    /// It closes them.
    Closes,
    /// It keeps them, so no request has a name before this.
    Keeps { until: Instant },
}

impl Default for Habit {
    fn default() -> Habit {
        Habit::Tried { good: 0 }
    }
}

impl Inner {
    fn person(&self, name: &Key) -> Option<Place> {
        self.names.get(name).copied()
    }

    /// Gives a person one more name, or says that he came with it again. A name that somebody else has stays his.
    fn bind(&mut self, place: Place, name: Key) {
        let Some(person) = self.persons.get_mut(&place) else { return };
        match self.names.entry(name) {
            hash_map::Entry::Vacant(free) => {
                free.insert(place);
            }
            hash_map::Entry::Occupied(whose) if *whose.get() != place => return,
            hash_map::Entry::Occupied(_) => person.names.retain(|one| *one != name),
        }
        person.names.push_back(name);
        if person.names.len() > MOST_NAMES {
            if let Some(oldest) = person.names.pop_front() {
                self.names.remove(&oldest);
            }
        }
    }

    fn forget(&mut self, place: Place) {
        if let Some(person) = self.persons.remove(&place) {
            for name in &person.names {
                self.names.remove(name);
            }
        }
    }

    /// A request left no connection open.
    fn closed_all(&mut self) {
        self.habit = match self.habit {
            Habit::Tried { good } if good + 1 < CLOSES_FROM => Habit::Tried { good: good + 1 },
            Habit::Tried { .. } | Habit::Closes => Habit::Closes,
            keeps @ Habit::Keeps { .. } => keeps,
        };
    }

    /// Nobody used a connection again whose request was over. At an app that is known to close them it was a script that was silent for long, and the app
    /// is tried once more; else the app keeps them.
    fn left_one(&mut self) {
        self.habit = match self.habit {
            Habit::Closes => Habit::default(),
            Habit::Tried { .. } | Habit::Keeps { .. } => Habit::Keeps { until: Instant::now() + NAMELESS_FOR },
        };
    }

    /// Makes room: who did not come for long goes, and then of the new and of the known ones as many as there are too many.
    fn tidy(&mut self) {
        let gone: Vec<Place> = self.persons.iter().filter(|(_, person)| person.last.elapsed() > AGE).map(|(place, _)| *place).collect();
        gone.into_iter().for_each(|place| self.forget(place));
        for standing in [Standing::New, Standing::Known] {
            while let Some(place) = self.one_too_many(standing) {
                self.forget(place);
            }
        }
    }

    /// Who of these goes first, when they are too many: one from the line that holds the most of the places, or of the bytes when these are too many, and
    /// of several the one who came last the longest ago. So the names that somebody makes up at a few lines take the places of each other.
    fn one_too_many(&self, standing: Standing) -> Option<Place> {
        let (most, most_bytes) = standing.most();
        let (mut count, mut bytes) = (0, 0);
        let mut lines: HashMap<IpAddr, (usize, usize)> = HashMap::new();
        for person in self.persons.values().filter(|person| person.standing() == standing) {
            let (own, line) = (person.bytes(), lines.entry(person.from).or_default());
            (count, bytes, line.0, line.1) = (count + 1, bytes + own, line.0 + 1, line.1 + own);
        }
        if count <= most && bytes <= most_bytes {
            return None;
        }
        let share = |line: &IpAddr| lines.get(line).map_or(0, |line| if count > most { line.0 } else { line.1 });
        self.persons.iter().filter(|(_, person)| person.standing() == standing).min_by_key(|(_, person)| (std::cmp::Reverse(share(&person.from)), person.last)).map(|(place, _)| *place)
    }
}

/// For whom the app makes a page with a connection.
#[derive(Clone)]
pub enum Reader {
    /// The proxy asks for a page that everybody gets: the answers are kept.
    Everybody,
    /// He gets the kept answers, and none of his is kept.
    Visitor,
    /// He gets the ones that were asked ahead for this request.
    Person(Arc<Visit>),
}

/// Who has no list of his own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guest {
    Everybody,
    Visitor,
}

/// A request that runs, as the relay finds it by its name. The name is drawn by lot for this request alone: an app that writes it down has a name later
/// that nobody knows, and is asked for like any other.
#[derive(Clone)]
struct Named {
    reader: Reader,
    begun: Instant,
    life: Arc<Mutex<Life>>,
}

/// The connections of a request.
#[derive(Default)]
struct Life {
    /// How many it had, how many of them are open, and how many the app closed.
    all: usize,
    open: usize,
    closed: usize,
    /// When the visitor had his answer, or left.
    ended: Option<Instant>,
}

impl Life {
    /// Whether the app closed every one that it had.
    fn has_closed_all(&self) -> bool {
        self.all > 0 && self.closed == self.all
    }
}

impl Named {
    fn new(reader: Reader) -> Named {
        Named { reader, begun: Instant::now(), life: Arc::default() }
    }

    /// Never held while the lock of [`Ahead`] is asked for.
    fn life(&self) -> MutexGuard<'_, Life> {
        self.life.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// How a connection of the app ended, or who closed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    ByTheApp,
    /// Nobody used it for so long that the relay closed it.
    Silent,
    /// The database failed, or something on the way: that says nothing of what the app does.
    Lost,
}

/// A connection of a request that has a name, until it is dropped.
pub struct Connected<'a> {
    ahead: &'a Ahead,
    named: Named,
    ending: Cell<Ending>,
}

impl Connected<'_> {
    #[must_use]
    pub fn reader(&self) -> &Reader {
        &self.named.reader
    }

    /// Whether the request is over. What the connection asks then is of a script that goes on without its visitor, or of a later request.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.named.life().ended.is_some()
    }

    /// Says how it ends; without a word it is lost.
    pub fn ends(&self, ending: Ending) {
        self.ending.set(ending);
    }
}

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        let mut inner = self.ahead.lock();
        let mut life = self.named.life();
        life.open = life.open.saturating_sub(1);
        let ending = self.ending.get();
        life.closed += usize::from(ending == Ending::ByTheApp);
        // While the request runs it counts at its end.
        let Some(ended) = life.ended else { return };
        inner.left = inner.left.saturating_sub(1);
        match ending {
            Ending::Silent => inner.left_one(),
            Ending::ByTheApp if life.has_closed_all() && ended.elapsed() < CLOSES_WITHIN => inner.closed_all(),
            // A script went on, or a process of the app ended with the ones that it kept: that says nothing.
            Ending::ByTheApp | Ending::Lost => {}
        }
    }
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
    /// What the app answered to the request itself.
    answer: (Page, Names),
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
    who: Who,
    /// His place when the request began. When it is gone at its end, he signed out meanwhile or had to go, and gets none for this request.
    place: Option<Place>,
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

    /// Whether the answer to `key` is asked ahead at this moment, so that [`Visit::take`] waits for it.
    #[must_use]
    pub fn is_on_its_way(&self, key: &Key) -> bool {
        self.lock().slots.get(key).is_some_and(|slot| slot.rows.is_none())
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
        state.wrote.retain(|name| !names.contains(name));
        let State { list, queue, slots, known, .. } = &mut *state;
        let waits: HashSet<usize> = queue.iter().copied().collect();
        let is_due = |at: usize, (one, times): &(Asked, u8)| {
            let key = &one.plain.key;
            waits.contains(&at) || (one.plain.tables.iter().any(|table| names.contains(table)) && !slots.contains_key(key) && (one.again || !known.contains_key(key)) && *times < MOST_TIMES)
        };
        *queue = list.iter().enumerate().filter(|(at, one)| is_due(*at, one)).map(|(at, _)| at).collect();
    }
}

/// A request that has a name, until it is dropped.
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

    /// The head of the answer is there. A new name counts before the visitor has it, for his next request may come before this one ends.
    pub fn answered(&self, page: Page, names: Names) {
        let mut inner = self.answers.ahead.lock();
        let visit = match inner.running.get(&self.id).map(|named| named.reader.clone()) {
            Some(Reader::Person(visit)) => visit,
            Some(Reader::Everybody | Reader::Visitor) | None => return,
        };
        visit.lock().answer = (page, names);
        let Some(place) = visit.place.or_else(|| inner.person(&visit.who.name)) else { return };
        match names {
            Names::Same => {}
            Names::Also(name) => inner.bind(place, name),
            Names::Ended => inner.forget(place),
        }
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

    /// A connection of the request with the name `id` begins. `None` when no request that runs has this name.
    #[must_use]
    pub fn connect(&self, id: &str) -> Option<Connected<'_>> {
        let inner = self.lock();
        let named = inner.running.get(id)?.clone();
        let mut life = named.life();
        (life.all, life.open) = (life.all + 1, life.open + 1);
        drop(life);
        drop(inner);
        Some(Connected { ahead: self, named, ending: Cell::new(Ending::Lost) })
    }

    /// The request of a person with the name `id`, while it runs.
    #[cfg(test)]
    pub(crate) fn visit(&self, id: &str) -> Option<Arc<Visit>> {
        let named = self.lock().running.get(id).cloned();
        match named?.reader {
            Reader::Person(visit) => Some(visit),
            Reader::Everybody | Reader::Visitor => None,
        }
    }

    /// Whether the next request of this app may have a name. Each connection that an app keeps after its request holds a place at the database, so while it
    /// is not known to close them only one request at a time has a name.
    #[must_use]
    pub fn may_name(&self) -> bool {
        let mut inner = self.lock();
        match inner.habit {
            Habit::Tried { .. } => inner.left == 0 && inner.running.values().all(|named| named.begun.elapsed() >= TRIED_FOR),
            Habit::Closes => inner.left < MOST_LEFT,
            Habit::Keeps { until } => {
                if Instant::now() >= until {
                    inner.habit = Habit::default();
                }
                false
            }
        }
    }

    /// How many questions were asked ahead, and how many of them the apps asked.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.asked.load(Ordering::Relaxed), self.used.load(Ordering::Relaxed))
    }

    /// The questions for a page: the ones of the last time; of a page that is new, the ones of the last page at the same path; else the ones that more
    /// than one page of this person asks.
    fn list(person: &Person, page: &Key, path: &Key) -> Vec<Asked> {
        let good = |page: &&Listed| page.at.elapsed() < AGE;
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
    pub fn begin(answers: &Arc<super::Answers>, id: String, who: Who, page: Key, path: Key, changes: bool) -> Option<Running> {
        let ahead = &answers.ahead;
        let mut inner = ahead.lock();
        let line = line_of(who.from);
        let (mut all, mut own) = (0, 0);
        for named in inner.running.values() {
            match &named.reader {
                Reader::Person(visit) => (all, own) = (all + 1, own + usize::from(line_of(visit.who.from) == line)),
                Reader::Everybody | Reader::Visitor => {}
            }
        }
        if all >= MOST_RUNNING || own >= MOST_OF_A_LINE {
            return None;
        }
        let place = inner.person(&who.name);
        if let Some(place) = place {
            inner.bind(place, who.name);
        }
        let person = place.and_then(|place| inner.persons.get(&place));
        let list: Vec<(Asked, u8)> = person.map(|person| Ahead::list(person, &page, &path)).unwrap_or_default().into_iter().map(|one| (one, 0)).collect();
        let state = State { queue: (0..list.len()).collect(), list, ..State::default() };
        let visit = Arc::new(Visit { who, place, page, path, good_for: if changes { GOOD_FOR_A_CHANGE } else { GOOD_FOR }, held: Arc::clone(&ahead.held), state: Mutex::new(state), turned: Condvar::new() });
        inner.running.insert(id.clone(), Named::new(Reader::Person(visit)));
        drop(inner);
        Some(Running { answers: Arc::clone(answers), id })
    }

    /// A request that is no person's begins. `None` when too many run.
    #[must_use]
    pub fn begin_guest(answers: &Arc<super::Answers>, id: String, guest: Guest) -> Option<Running> {
        let mut inner = answers.ahead.lock();
        if inner.running.len() >= MOST_GUESTS {
            return None;
        }
        let reader = match guest {
            Guest::Everybody => Reader::Everybody,
            Guest::Visitor => Reader::Visitor,
        };
        inner.running.insert(id.clone(), Named::new(reader));
        drop(inner);
        Some(Running { answers: Arc::clone(answers), id })
    }

    /// The place of the person at the end of his request. He gets one for a page that the app made and asked the database for.
    fn place(inner: &mut Inner, visit: &Visit, (page, names): (Page, Names), has_asked: bool) -> Option<Place> {
        // Another request of his may have ended first.
        let known = visit.place.or_else(|| inner.person(&visit.who.name));
        let also = match names {
            Names::Ended => {
                if let Some(place) = known {
                    inner.forget(place);
                }
                return None;
            }
            Names::Same => None,
            Names::Also(name) => Some(name),
        };
        let place = match (known, page) {
            (Some(place), Page::Made | Page::NotMade) => place,
            (None, Page::Made) if has_asked => {
                let place = inner.next;
                inner.next += 1;
                inner.persons.insert(place, Person { names: VecDeque::new(), from: line_of(visit.who.from), last: Instant::now(), made: 0, pages: HashMap::new(), paths: HashMap::new() });
                inner.bind(place, visit.who.name);
                place
            }
            (None, Page::Made | Page::NotMade) => return None,
        };
        if let Some(name) = also {
            inner.bind(place, name);
        }
        Some(place)
    }

    fn finish(&self, id: &str) {
        let mut inner = self.lock();
        let Some(named) = inner.running.remove(id) else { return };
        let mut life = named.life();
        life.ended = Some(Instant::now());
        let (has_closed_all, open) = (life.has_closed_all(), life.open);
        drop(life);
        inner.left += open;
        if has_closed_all {
            inner.closed_all();
        }
        let visit = match named.reader {
            Reader::Person(visit) => visit,
            Reader::Everybody | Reader::Visitor => return,
        };
        let mut state = visit.lock();
        state.over = true;
        state.queue.clear();
        state.slots.clear();
        let (seen, asked, used, answer) = (std::mem::take(&mut state.seen), state.asked - state.left, state.used, state.answer);
        let seen: Vec<Asked> = seen.into_iter().map(|seen| seen.asked).collect();
        drop(state);
        visit.turned.notify_all();
        self.asked.fetch_add(u64::from(asked), Ordering::Relaxed);
        self.used.fetch_add(u64::from(used), Ordering::Relaxed);
        let now = Instant::now();
        let place = Ahead::place(&mut inner, &visit, answer, !seen.is_empty());
        let Some(person) = place.and_then(|place| inner.persons.get_mut(&place)) else { return };
        person.last = now;
        match answer.0 {
            Page::Made => person.made = person.made.saturating_add(1),
            Page::NotMade => {}
        }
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
            person.pages.insert(visit.page, Listed { at: now, path: visit.path, asks: seen, bytes });
        }
        person.tidy();
        inner.tidy();
    }
}

#[cfg(test)]
#[path = "ahead_test.rs"]
mod tests;
