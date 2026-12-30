//! The answers of the database that the pages of a site are made from, kept in memory ([`crate::relay::everybody`] gives and takes them).
//!
//! An answer is kept from the second time that its statement is asked within some minutes, up to a cap of bytes; when it is reached, the answers go
//! that save the least time for their bytes. Its key is the whole text with the settings of the connection, so an answer is only ever given to
//! who asks the same.
//!
//! **An answer is good while no table of it was written after it was asked** ([`written`]), and no older than [`Watched`] lets it be. A write that did not come through the
//! relays of this network is found by asking the database ([`Watched`], `relay/watch.rs`): the times of its tables, or the kept answers in turn. What a
//! write makes old is asked again at once in the background, all of it at the same time and not one after the other as an app does. An answer that is the
//! same is good again.
//!
//! What stands behind the name of a table is asked of the database ([`Behind`]): a view is never kept, and a write to a table with a trigger or a
//! cascade counts for every table. Until that is known nothing is kept. It is read again after a statement that changes tables, and every ten minutes, for
//! somebody may add a trigger or a key in a console ([`Changed`]).

pub mod ahead;
pub mod judge;
pub mod rows;
pub mod written;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock,
    },
    time::{Duration, Instant},
};

use crate::{
    sqlgate::{
        resultcache::Tables,
        tokens::{placed, Token},
    },
};

/// How old an answer may be at most while the database answers and nobody looks for writes that went past every proxy.
const LONGEST: Duration = Duration::from_secs(300);
/// The same where every answer is asked again in turn, so that a change of somebody else is seen after this time at most.
const LONGEST_IN_TURN: Duration = Duration::from_secs(600);
/// The same where only the apps of the network write: each write is known, and this is for what nobody thought of.
const LONGEST_OURS: Duration = Duration::from_secs(86_400);
/// How long after an answer that changed by itself the word of another server may come, that it was an app that wrote.
const WORD_TIME: Duration = Duration::from_secs(5);
/// As [`WORD_TIME`], where a change disproves the word of the owner: in this time a server that does not answer any more is known as one.
const SILENCE_TIME: Duration = Duration::from_secs(20);
/// The most bytes of one answer, and of all of a site.
pub const MOST_ANSWER: usize = 1024 * 1024;
const MOST_SITE: u64 = 64 * 1024 * 1024;
/// What an answer takes besides its bytes and its text.
const EACH: usize = 300;
/// The time in which a statement has to be asked again to be kept, and the places of the list that remembers it.
const TWICE_WITHIN_S: u64 = 600;
const SEEN: usize = 16 * 1024;
/// How soon after the last time an answer is asked again in the background, and how often when nobody asked for it meanwhile. In a shop something is
/// written every second, and nearly every answer is the same after it: without an end the background would ask more than the pages do.
/// The second one is soon too, for a write is told before and after it, and the first asking may fall in between.
static PAUSES: [Duration; 4] = [Duration::from_secs(1), Duration::from_secs(1), Duration::from_secs(10), Duration::from_secs(60)];
/// How often one answer is compared with the database where only the apps of the network write by the word of the owner.
const PROOF_EVERY: Duration = Duration::from_secs(60);
/// How soon an answer that got none is asked for in its turn again.
const TURN_PAUSE: Duration = Duration::from_secs(60);
/// A wait for an answer that is asked again right now.
const MOST_WAIT: Duration = Duration::from_secs(2);
/// The most tables that are told to the other servers by their names.
const MOST_UNTOLD: usize = 1_000;
/// The most texts of settings that are remembered.
const MOST_SETS: usize = 256;

pub type Key = [u8; 16];

/// A digest of `parts`, each with its length.
#[must_use]
pub fn key_of<'a>(parts: impl Iterator<Item = &'a [u8]>) -> Key {
    let mut all = Vec::new();
    for part in parts {
        all.extend_from_slice(&(part.len() as u64).to_le_bytes());
        all.extend_from_slice(part);
    }
    let digest = azul_crypto::hash::blake3_256(&all);
    let mut key = [0; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

/// What has to be said to the database to get an answer again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub flags: u32,
    pub charset: u8,
    pub sets: Vec<String>,
    pub text: String,
    /// `SELECT FOUND_ROWS()` belongs to it. Not every app asks for that: WordPress has the comments counted and does not look.
    pub counts: bool,
}

/// The packets of an answer as the app gets them, and the ones of its count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub rows: Arc<[u8]>,
    pub count: Option<Arc<[u8]>>,
}

impl Said {
    fn bytes(&self) -> usize {
        self.rows.len() + self.count.as_ref().map_or(0, |count| count.len())
    }
}

/// What is kept for a question.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The answer, and nothing that it shows has changed.
    Kept(Said),
    /// Nothing.
    Missing,
    /// An answer that a write has made old since.
    Written,
    /// An answer that nobody vouches for any more, because of its age.
    TooOld,
}

/// What came of asking a kept answer again.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Again {
    Said(Said),
    /// The database answered with something that is not kept: an error of the statement, or more than is kept.
    NotToKeep,
    /// The database did not answer, or was not asked because it did not answer the question before.
    NoAnswer,
}

/// Why a kept answer is asked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Why {
    /// It is old, or will be soon.
    Old,
    /// It is compared with the database although nobody says that it changed.
    Proof,
}

/// A kept answer that has to be asked again.
#[derive(Clone, Debug)]
pub struct Old {
    pub key: Key,
    pub question: Arc<Question>,
    why: Why,
}

/// What an answer that was asked again did to the kept one.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Same,
    Another,
    /// There is none any more: it went meanwhile, or the question is not one to keep now.
    Gone,
    /// The kept one stays as it was, and as old: nothing came, or something from before it.
    Left,
}

struct Entry {
    question: Arc<Question>,
    said: Said,
    tables: Vec<Arc<str>>,
    /// The only rows it is about, when its conditions say them.
    rows: Option<rows::Rows>,
    /// The moment before it was asked, on the clock of [`written::Written`].
    tick: u64,
    at: Instant,
    took: Duration,
    /// How often it was asked for; halved now and then, so that what was wanted once goes.
    asked: u32,
    /// How often it was asked again in the background since somebody wanted it.
    rounds: u32,
    /// It is asked again now, since this tick.
    asking: Option<u64>,
    last_round: Option<Instant>,
    /// It was another one though nobody wrote its tables: by a write of somebody else, or because it is one that changes by itself. From then on it
    /// goes by its age.
    is_odd: bool,
}

/// How writes that go past every proxy are noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Watched {
    /// Nobody has looked yet: everything goes by its age.
    NotYet,
    /// Every answer is asked again in turn while the site has visitors.
    InTurn,
    /// That too, and the database says when a table was written ([`crate::relay::watch`]): most writes are seen within half a minute.
    Told,
}

/// What the owner says about who writes to the database.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OwnersWord {
    #[default]
    Nothing,
    /// Only the apps of the network do. One answer a minute is compared with the database all the same.
    OnlyOurs,
    /// He said that, and an answer changed that none of them wrote. Somebody else is looked for again, as if he had said nothing.
    Disproved,
}

impl Watched {
    /// How old an answer may be.
    fn longest(self) -> Duration {
        match self {
            Watched::NotYet => LONGEST,
            Watched::InTurn | Watched::Told => LONGEST_IN_TURN,
        }
    }

    /// Whether every answer is asked again in turn.
    fn is_in_turn(self) -> bool {
        match self {
            Watched::InTurn | Watched::Told => true,
            Watched::NotYet => false,
        }
    }
}

impl Entry {
    fn size(&self) -> usize {
        self.said.bytes() + self.question.text.len() + EACH
    }

    /// The time that a byte of it saves.
    fn worth(&self) -> f64 {
        f64::from(self.asked) * self.took.as_secs_f64().max(0.000_05) / self.size() as f64
    }
}

/// What the database has, and what stands behind the names of its tables.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Behind {
    /// The name of the database.
    pub database: String,
    /// Every table and view, in small letters.
    pub tables: HashSet<String>,
    /// Views: what they read is not known here.
    pub views: HashSet<String>,
    /// A write to one of these writes others too.
    pub more: HashSet<String>,
    /// Tables with a column that the database computes: which rows a write leaves is not in its text.
    pub computed: HashSet<String>,
    /// The columns of the keys whose value a table has once only, and whether a row that names none gets one that others may have too.
    pub unique: HashMap<String, HashMap<String, bool>>,
    /// What the columns of a table take. One that is not here may make another value of any.
    pub rooms: HashMap<String, HashMap<String, rows::Room>>,
}

/// What another reading of [`Behind`] says about the answers that were kept by the one before.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Changed {
    /// Nothing that makes one of them wrong.
    Nothing,
    /// A write to one of these tables was taken for one that leaves some of its answers as they are, or the table is gone.
    Tables(Vec<String>),
    /// A write to one table was one to others too, and nobody knows to which.
    Everything,
}

impl Behind {
    /// What is another now than `before`. A new table is nothing: no answer over it was kept.
    fn since(&self, before: &Behind) -> Changed {
        if self.database != before.database || !self.more.is_subset(&before.more) {
            return Changed::Everything;
        }
        let is_other = |name: &&String| {
            let is_new_in = |now: &HashSet<String>, then: &HashSet<String>| now.contains(*name) && !then.contains(*name);
            !self.tables.contains(*name) || is_new_in(&self.views, &before.views) || is_new_in(&self.computed, &before.computed) || self.unique.get(*name) != before.unique.get(*name) || self.rooms.get(*name) != before.rooms.get(*name)
        };
        let mut tables: Vec<String> = before.tables.iter().filter(is_other).cloned().collect();
        if tables.is_empty() {
            return Changed::Nothing;
        }
        tables.sort();
        Changed::Tables(tables)
    }
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Entry>,
    bytes: usize,
    /// The settings that the database took once.
    sets: HashSet<Key>,
    /// For each place a part of a key and the time of it.
    seen: Vec<u64>,
    halved: Option<Instant>,
    /// Which tables were written since the other servers heard of it; `None` for all of them.
    untold: Option<BTreeSet<String>>,
    /// Answers that changed by themselves: the tick of the one before, and when it was seen.
    doubts: Vec<(Key, u64, Instant)>,
    word: OwnersWord,
    listens: Listens,
    /// When an answer was compared last because of [`OwnersWord::OnlyOurs`].
    proved: Option<Instant>,
    /// Something was written since [`Answers::wait`] ended the last time. Who asks the answers again is at work most of the time in which an app writes,
    /// and would not hear of it.
    has_news: bool,
}

impl Inner {
    /// The word of the owner as it counts now. While a server of the network is silent, nobody here hears what its app writes, so its writes are looked
    /// for like the ones of somebody else.
    fn word_now(&self) -> OwnersWord {
        match (self.word, self.listens) {
            (OwnersWord::OnlyOurs, Listens::NotSince(_)) => OwnersWord::Nothing,
            (word, Listens::ToAll | Listens::NotSince(_)) => word,
        }
    }
}

/// [`Hears`], and since when one of them is silent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Listens {
    #[default]
    ToAll,
    NotSince(Instant),
}

impl Listens {
    const fn hears(self) -> Hears {
        match self {
            Listens::ToAll => Hears::All,
            Listens::NotSince(_) => Hears::NotAll,
        }
    }
}

/// How long a server may be silent before the answers of that time are old. What it wrote in a shorter silence is told or counted when it answers
/// again ([`crate::peers::told`], [`crate::peers::tables`]), and on a link that loses an answer now and then nothing would ever be kept.
const SHORT_SILENCE: Duration = Duration::from_secs(10);

/// Whether this server hears what the others write to a site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum Hears {
    #[default]
    All,
    /// One of them does not answer: what it wrote meanwhile nobody here knows.
    NotAll,
}

/// What the answers of a site did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub entries: usize,
    pub bytes: usize,
    pub given: u64,
    pub asked: u64,
    pub again: u64,
    pub same: u64,
    pub word: OwnersWord,
    pub hears: Hears,
}

impl Counts {
    /// The counts for a person; `None` while nothing is kept.
    #[must_use]
    pub fn words(&self, (ahead, used): (u64, u64)) -> Option<String> {
        let of_100 = |part: u64, all: u64| part * 100 / all.max(1);
        let kept = (self.entries > 0).then(|| format!("{} answers kept for the pages ({} KB), {} of 100 questions answered from them; {} asked again, {} of 100 were the same", self.entries, self.bytes / 1024, of_100(self.given, self.asked), self.again, of_100(self.same, self.again)));
        let ahead = (ahead > 0).then(|| format!("{ahead} questions asked ahead for signed-in people, {} of 100 used", of_100(used, ahead)));
        let not_now = match (self.word, self.hears) {
            (OwnersWord::Disproved, _) => Some("only_our_writes is on, but somebody else wrote to the database: the answers are compared with it in turn again".to_string()),
            (OwnersWord::OnlyOurs, Hears::NotAll) => Some("only_our_writes is on, but a server of the network does not answer: the answers are compared with the database in turn until it does".to_string()),
            (OwnersWord::OnlyOurs, Hears::All) | (OwnersWord::Nothing, _) => None,
        };
        let words: Vec<String> = not_now.into_iter().chain(kept).chain(ahead).collect();
        (!words.is_empty()).then(|| words.join("; "))
    }
}

pub struct Answers {
    pub written: written::Written,
    /// What is asked ahead for the persons who are signed in, who get nothing of the rest.
    pub ahead: ahead::Ahead,
    inner: Mutex<Inner>,
    /// Something was written, or an answer came again.
    turned: Condvar,
    behind: RwLock<Option<Behind>>,
    /// The tables themselves were changed: what stands behind the names is asked again.
    look: AtomicBool,
    most: usize,
    /// The database does not answer.
    down: AtomicBool,
    /// A [`Watched`].
    watched: RwLock<Watched>,
    /// When something was written last that a page may show, as far as anybody here knows, in milliseconds since `started`; and the same without the ends of
    /// transactions.
    last_write_ms: AtomicU64,
    last_statement_ms: AtomicU64,
    visited: AtomicBool,
    /// How many questions of pages got no answer.
    missed: AtomicU64,
    given: AtomicU64,
    asked: AtomicU64,
    again: AtomicU64,
    same: AtomicU64,
    started: Instant,
}

/// Whether the statement ends a transaction by the switch that makes each statement one of its own.
#[must_use]
pub fn ends_silently(sql: &str) -> bool {
    let start: String = sql.trim_start().chars().take(200).collect::<String>().to_ascii_uppercase();
    start.starts_with("SET") && start.contains("AUTOCOMMIT")
}

/// Every word of a text that may be the name of a table, in small letters, and whether it stands behind a dot. A text in double quotes is a name for a
/// session that says so.
fn names_in(text: &str) -> Vec<(String, bool)> {
    let tokens = placed(text, judge::USUAL);
    let mut out = Vec::new();
    for (at, (token, range)) in tokens.iter().enumerate() {
        let name = match token {
            Token::Word { text, .. } => text.to_lowercase(),
            Token::Value => match text.get(range.clone()).and_then(|part| part.strip_prefix('"')?.strip_suffix('"')) {
                Some(name) if name.len() <= 256 => name.to_lowercase(),
                _ => continue,
            },
            _ => continue,
        };
        out.push((name, at > 0 && tokens[at - 1].0 == Token::Dot));
    }
    out
}

/// The bytes of memory that the server has; 1 GB where it does not say.
#[must_use]
pub fn server_memory() -> u64 {
    let text = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kilobytes = text.lines().find_map(|line| line.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")?.trim().parse::<u64>().ok());
    kilobytes.map_or(1 << 30, |kilobytes| kilobytes * 1024)
}

/// The cap of a site: 64 MB, and of all sites a tenth of the memory of the server.
#[must_use]
pub fn cap(server_bytes: u64, sites: usize) -> usize {
    usize::try_from((server_bytes / 10 / sites.max(1) as u64).min(MOST_SITE)).unwrap_or(0)
}

impl Answers {
    #[must_use]
    pub fn new(most: usize) -> Answers {
        Answers {
            written: written::Written::default(), ahead: ahead::Ahead::default(), inner: Mutex::new(Inner { seen: vec![0; SEEN], untold: Some(BTreeSet::new()), ..Inner::default() }), turned: Condvar::new(), behind: RwLock::new(None), look: AtomicBool::new(true), most, down: AtomicBool::new(false), watched: RwLock::new(Watched::NotYet), last_write_ms: AtomicU64::new(0), last_statement_ms: AtomicU64::new(0), visited: AtomicBool::new(true), missed: AtomicU64::new(0),
            given: AtomicU64::new(0), asked: AtomicU64::new(0), again: AtomicU64::new(0), same: AtomicU64::new(0), started: Instant::now(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX).saturating_add(1)
    }

    /// Whether something was written after `tick` that the answer may show.
    fn is_written(&self, entry: &Entry, tick: u64) -> bool {
        self.written.is_newer(&entry.tables, tick, entry.rows.as_ref())
    }

    fn longest(&self, entry: &Entry, word: OwnersWord) -> Duration {
        if entry.is_odd { LONGEST } else { self.oldest(word) }
    }

    /// How old an answer may be that does not change by itself.
    fn oldest(&self, word: OwnersWord) -> Duration {
        match word {
            OwnersWord::OnlyOurs => LONGEST_OURS,
            OwnersWord::Nothing | OwnersWord::Disproved => self.watched().longest(),
        }
    }

    fn watched(&self) -> Watched {
        *self.watched.read().unwrap_or_else(PoisonError::into_inner)
    }

    #[must_use]
    pub fn is_only_ours(&self) -> bool {
        self.lock().word_now() == OwnersWord::OnlyOurs
    }

    /// Whether this server hears what the others write. After a longer silence ([`SHORT_SILENCE`]) it is not known whether all of it was told, so
    /// where the word of the owner counts again, every answer from before is old.
    pub fn set_hears(&self, hears: Hears) {
        self.set_hears_at(hears, Instant::now());
    }

    fn set_hears_at(&self, hears: Hears, now: Instant) {
        let (before, word) = {
            let inner = self.lock();
            (inner.listens, inner.word)
        };
        let listens = match (hears, before) {
            (Hears::All, Listens::ToAll) => return,
            (Hears::All, Listens::NotSince(since)) => {
                // While the database is away the answers are all that the visitors have, and its return makes them old.
                if word == OwnersWord::OnlyOurs && now.saturating_duration_since(since) >= SHORT_SILENCE && !self.is_down() {
                    self.heard(&Tables::Unknown);
                }
                Listens::ToAll
            }
            (Hears::NotAll, Listens::ToAll) => Listens::NotSince(now),
            (Hears::NotAll, Listens::NotSince(_)) => return,
        };
        self.lock().listens = listens;
    }

    pub fn set_word(&self, word: OwnersWord) {
        self.lock().word = word;
    }

    pub fn set_watched(&self, watched: Watched) {
        *self.watched.write().unwrap_or_else(PoisonError::into_inner) = watched;
    }

    /// How long ago something was written that a page may show, by an app or a visitor of any server of the network; what was written before this start of the proxy counts as
    /// written at its start.
    #[must_use]
    pub fn quiet_for(&self) -> Duration {
        self.started.elapsed().saturating_sub(Duration::from_millis(self.last_write_ms.load(Ordering::SeqCst)))
    }

    fn note_write(&self) {
        self.last_write_ms.fetch_max(self.ms(), Ordering::SeqCst);
    }

    /// Whether somebody looked at a page of the site in the last minutes: only then the database is asked for the sake of time. Who comes after a quiet
    /// time finds the page as it was, and has all of it asked again.
    pub fn set_visited(&self, visited: bool) {
        self.visited.store(visited, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_visited(&self) -> bool {
        self.visited.load(Ordering::Relaxed)
    }

    /// The new answer to a question of [`Answers::old`]. One that changed though nobody wrote its tables is remembered for
    /// [`Answers::is_foreign`].
    pub fn came_again(&self, key: &Key, tick: u64, again: Again) {
        let before = self.lock().entries.get(key).filter(|entry| !entry.is_odd && !entry.tables.is_empty()).map(|entry| entry.tick);
        match (self.came(key, tick, again), before) {
            (Turn::Another, Some(before)) => {
                let mut inner = self.lock();
                if inner.doubts.len() < MOST_UNTOLD {
                    inner.doubts.push((*key, before, Instant::now()));
                }
            }
            (Turn::Another, None) | (Turn::Same | Turn::Gone | Turn::Left, _) => {}
        }
    }

    /// Whether an answer changed by itself and no server has said since that an app wrote: somebody writes past every proxy.
    #[must_use]
    pub fn is_foreign(&self) -> bool {
        let word = self.lock().word;
        self.is_foreign_after(match word {
            OwnersWord::OnlyOurs => SILENCE_TIME,
            OwnersWord::Nothing | OwnersWord::Disproved => WORD_TIME,
        })
    }

    fn is_foreign_after(&self, wait: Duration) -> bool {
        let mut inner = self.lock();
        let ripe: Vec<(Key, u64, Instant)> = inner.doubts.extract_if(.., |(_, _, at)| at.elapsed() >= wait).collect();
        let mut found = false;
        for (key, before, _) in ripe {
            if let Some(entry) = inner.entries.get_mut(&key) {
                if !self.written.is_newer(&entry.tables, before, entry.rows.as_ref()) {
                    (entry.is_odd, found) = (true, true);
                }
            }
        }
        // What a silent server wrote does not disprove the owner.
        if found && inner.word_now() == OwnersWord::OnlyOurs {
            inner.word = OwnersWord::Disproved;
        }
        found
    }

    /// What is kept for `key`. An answer that is asked again at this moment is waited for.
    pub fn get(&self, key: &Key) -> Found {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let mut inner = self.lock();
        let mut until: Option<Instant> = None;
        loop {
            let (now, word) = (Instant::now(), inner.word_now());
            let Some(entry) = inner.entries.get_mut(key) else { return Found::Missing };
            if until.is_none() {
                (entry.asked, entry.rounds) = (entry.asked.saturating_add(1), 0);
            }
            let bad = if self.is_written(entry, entry.tick) {
                Found::Written
            } else if now.duration_since(entry.at) >= self.longest(entry, word) {
                Found::TooOld
            } else {
                let said = entry.said.clone();
                drop(inner);
                self.given.fetch_add(1, Ordering::Relaxed);
                return Found::Kept(said);
            };
            // The one that is on its way was asked after the last write: it is the answer that this one would get too.
            if entry.asking.is_none_or(|tick| self.is_written(entry, tick)) {
                return bad;
            }
            let end = *until.get_or_insert(now + (entry.took * 2 + Duration::from_millis(100)).min(MOST_WAIT));
            let Some(left) = end.checked_duration_since(now).filter(|left| !left.is_zero()) else { return bad };
            inner = self.turned.wait_timeout(inner, left).unwrap_or_else(PoisonError::into_inner).0;
        }
    }

    /// Whether the answer to `key` is asked again at this moment, so that [`Answers::get`] waits for it.
    #[must_use]
    pub fn is_on_its_way(&self, key: &Key) -> bool {
        let inner = self.lock();
        let word = inner.word_now();
        inner.entries.get(key).is_some_and(|entry| {
            let is_good = !self.is_written(entry, entry.tick) && entry.at.elapsed() < self.longest(entry, word);
            !is_good && entry.asking.is_some_and(|tick| !self.is_written(entry, tick))
        })
    }

    /// What is kept for `key`, whatever its age: for the time in which the database does not answer. None that a write made old, here or on
    /// another server: it may show what was deleted. What visitors look at is asked again right after a write, so it is there.
    pub fn get_any(&self, key: &Key) -> Found {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let inner = self.lock();
        let Some(entry) = inner.entries.get(key) else { return Found::Missing };
        if self.is_written(entry, entry.tick) {
            return Found::Written;
        }
        self.given.fetch_add(1, Ordering::Relaxed);
        Found::Kept(entry.said.clone())
    }

    /// Whether the database does not answer.
    #[must_use]
    pub fn is_down(&self) -> bool {
        self.down.load(Ordering::SeqCst)
    }

    /// Notes whether the database answers. When it is back nobody knows what was written meanwhile, or whether it is an older copy: everything is asked
    /// again.
    pub fn set_down(&self, down: bool) {
        if self.down.swap(down, Ordering::SeqCst) && !down {
            self.heard(&Tables::Unknown);
        }
    }

    /// A page asked something and got no answer: what the app makes of that is no page to keep or to show.
    pub fn miss(&self) {
        self.missed.fetch_add(1, Ordering::SeqCst);
    }

    #[must_use]
    pub fn missed(&self) -> u64 {
        self.missed.load(Ordering::SeqCst)
    }

    /// The tables that a question reads, of which `read` were found in their places. A question reads no table whose name does not stand in it, so every
    /// name in it that is one of a table counts, wherever it stands and in whatever quotes: that is one too many now and then, and none too few. What a
    /// view or a function reads is not in the text; those are not kept ([`Answers::may_keep`], [`judge`]). `None` when a name is no table of this
    /// database: it was made a moment ago, or belongs to another one.
    pub(crate) fn tables_read(&self, text: &str, read: &[String]) -> Option<Vec<String>> {
        let behind = self.behind.read().unwrap_or_else(PoisonError::into_inner);
        let Some(behind) = behind.as_ref() else { return Some(read.to_vec()) };
        if !read.iter().all(|name| behind.tables.contains(name)) {
            self.look.store(true, Ordering::SeqCst);
            return None;
        }
        let words = names_in(text);
        // `other.posts`: a table of the same name in another database.
        let is_elsewhere = words.windows(2).any(|pair| {
            let [(before, _), (name, is_part)] = pair else { return false };
            *is_part && read.contains(name) && *before != behind.database.to_lowercase() && !behind.tables.contains(before)
        });
        (!is_elsewhere).then(|| {
            let mut all: BTreeSet<String> = words.into_iter().map(|(name, _)| name).filter(|name| behind.tables.contains(name)).collect();
            all.extend(read.iter().cloned());
            all.into_iter().collect()
        })
    }

    /// The tables that a statement writes, of which `written` were found in their places: every other one whose name stands in it counts too.
    pub(crate) fn tables_written(&self, text: &str, written: Tables) -> Tables {
        let Tables::Known(written) = written else { return written };
        let behind = self.behind.read().unwrap_or_else(PoisonError::into_inner);
        let mut all: BTreeSet<String> = written.into_iter().collect();
        if let Some(behind) = behind.as_ref() {
            all.extend(names_in(text).into_iter().map(|(name, _)| name).filter(|name| behind.tables.contains(name)));
        }
        Tables::Known(all.into_iter().collect())
    }

    /// The one table and the rows of it that a write touches, when it says so and nothing stands behind the table.
    fn rows_written(&self, text: &str, tables: &Tables) -> Option<(String, rows::Rows)> {
        let Tables::Known(names) = tables else { return None };
        let [name] = names.as_slice() else { return None };
        let behind = self.behind.read().unwrap_or_else(PoisonError::into_inner);
        let behind = behind.as_ref().filter(|behind| behind.tables.contains(name) && !behind.views.contains(name) && !behind.more.contains(name) && !behind.computed.contains(name))?;
        Some((name.clone(), rows::written(text, behind.unique.get(name))?.that_fit(behind.rooms.get(name)?)?))
    }

    /// Whether an answer over these tables may be kept.
    #[must_use]
    pub fn may_keep(&self, tables: &[String]) -> bool {
        let behind = self.behind.read().unwrap_or_else(PoisonError::into_inner);
        behind.as_ref().is_some_and(|behind| !tables.iter().any(|table| behind.views.contains(table)))
    }

    /// Takes an answer that was asked at `tick` and came after `took`.
    pub fn put(&self, key: Key, question: Question, said: Said, tables: &[String], tick: u64, took: Duration) {
        if said.bytes() > MOST_ANSWER || !self.may_keep(tables) {
            return;
        }
        let mut inner = self.lock();
        let now = Instant::now();
        let before = inner.entries.get(&key).map(|entry| (entry.tick, entry.asked, entry.asking, entry.last_round, entry.is_odd));
        match before {
            Some((have, ..)) if have > tick => return,
            None if !self.is_second_time(&mut inner, &key) => return,
            _ => {}
        }
        let (_, asked, asking, last_round, is_odd) = before.unwrap_or((0, 2, None, None, false));
        let rows = if tables.len() == 1 { rows::read(&question.text) } else { None };
        let entry = Entry { question: Arc::new(question), said, rows, tables: tables.iter().map(|name| Arc::from(name.as_str())).collect(), tick, at: now, took, asked, rounds: 0, asking, last_round, is_odd };
        inner.bytes += entry.size();
        if let Some(old) = inner.entries.insert(key, entry) {
            inner.bytes = inner.bytes.saturating_sub(old.size());
        }
        self.make_room(&mut inner, now);
    }

    /// The count that belongs to the answer that was asked at `tick`, when that one is kept.
    pub fn put_count(&self, key: &Key, tick: u64, count: Arc<[u8]>) {
        let mut inner = self.lock();
        let Some(entry) = inner.entries.get_mut(key).filter(|entry| entry.tick == tick && entry.said.count.is_none() && count.len() <= MOST_ANSWER) else { return };
        let size = count.len();
        entry.said.count = Some(count);
        inner.bytes += size;
    }

    /// Notes that `key` was asked; true when it was asked before, a short time ago.
    fn is_second_time(&self, inner: &mut Inner, key: &Key) -> bool {
        let second = self.started.elapsed().as_secs() + TWICE_WITHIN_S + 1;
        let number = u64::from_le_bytes([key[0], key[1], key[2], key[3], key[4], key[5], key[6], key[7]]);
        let mark = number & 0xFFFF_FFFF_0000_0000;
        let place = usize::try_from(number % SEEN as u64).unwrap_or(0);
        let Some(seen) = inner.seen.get_mut(place) else { return false };
        let is_known = *seen & 0xFFFF_FFFF_0000_0000 == mark && second.saturating_sub(*seen & 0xFFFF_FFFF) <= TWICE_WITHIN_S;
        *seen = mark | (second & 0xFFFF_FFFF);
        is_known
    }

    /// Lets the answers go that are worth the least, until a tenth of the cap is free.
    fn make_room(&self, inner: &mut Inner, now: Instant) {
        if inner.halved.is_none_or(|at| now.duration_since(at) > LONGEST) {
            inner.halved = Some(now);
            inner.entries.values_mut().for_each(|entry| entry.asked = entry.asked.div_ceil(2));
        }
        if inner.bytes <= self.most {
            return;
        }
        let mut all: Vec<(f64, Key, usize)> = inner.entries.iter().map(|(key, entry)| (entry.worth(), *key, entry.size())).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, key, size) in all {
            if inner.bytes <= self.most / 10 * 9 {
                break;
            }
            inner.entries.remove(&key);
            inner.bytes = inner.bytes.saturating_sub(size);
        }
    }

    /// Whether the database took this setting once; the first time it is asked.
    #[must_use]
    pub fn knows_set(&self, key: &Key) -> bool {
        self.lock().sets.contains(key)
    }

    pub fn takes_set(&self, key: Key) {
        let mut inner = self.lock();
        if inner.sets.len() < MOST_SETS {
            inner.sets.insert(key);
        }
    }

    /// The app or a visitor of this server runs this statement, or ran it. It is told before and after.
    pub fn ran(&self, sql: &str) {
        use crate::sqlgate::effect::{effect, shows, Effect};
        match effect(sql) {
            Effect::Writes(tables) => {
                if shows(sql) {
                    self.note_write();
                    self.last_statement_ms.fetch_max(self.ms(), Ordering::SeqCst);
                }
                let tables = self.tables_written(sql, tables);
                match self.rows_written(sql, &tables) {
                    Some((table, rows)) if !self.is_down() => {
                        self.written.write_rows(&table, &rows, self.ms());
                        self.wakes();
                        self.note_untold(Some(&[table]));
                    }
                    _ => self.counts_as_written(&tables),
                }
                // Not a write of rows: the tables, views or triggers themselves.
                if tables == Tables::Unknown {
                    self.look.store(true, Ordering::SeqCst);
                }
            }
            // `SET autocommit = 1` ends a transaction as `COMMIT` does.
            effect if effect == Effect::Commits || (effect == Effect::Nothing && ends_silently(sql)) => {
                let names = self.written.commits(self.ms());
                // Every page may end with one: it shows something only when a write came before it.
                let last = self.last_statement_ms.load(Ordering::SeqCst);
                if last > 0 && self.ms().saturating_sub(last) <= written::TRANSACTION_MS {
                    self.note_write();
                }
                self.note_untold(names.map(|names| names.iter().map(|name| name.to_string()).collect::<Vec<_>>()).as_deref());
                self.wakes();
            }
            _ => {}
        }
    }

    /// These tables are written, or were, on this server. While the database is away such a write comes to nothing, so it takes no answer from
    /// the visitors ([`Answers::get_any`]); the other servers hear of it all the same, for it may be back already. Then everything here is
    /// asked again ([`Answers::set_down`]).
    pub fn wrote(&self, tables: &Tables) {
        self.note_write();
        self.counts_as_written(tables);
    }

    fn counts_as_written(&self, tables: &Tables) {
        let names = if self.is_down() { self.counted(tables) } else { self.mark(tables, self.ms()) };
        self.note_untold(names.as_deref());
    }

    /// Another server says that these tables were written, and everybody sees it already.
    pub fn heard(&self, tables: &Tables) {
        self.note_write();
        self.mark(tables, 0);
        // It may be a change of the tables themselves.
        if *tables == Tables::Unknown {
            self.look.store(true, Ordering::SeqCst);
        }
    }

    /// The tables that count when `tables` are written, `None` for all.
    pub(crate) fn counted(&self, tables: &Tables) -> Option<Vec<String>> {
        match tables {
            Tables::Known(names) => {
                let behind = self.behind.read().unwrap_or_else(PoisonError::into_inner);
                names.iter().all(|name| behind.as_ref().is_none_or(|behind| !behind.more.contains(name))).then(|| names.clone())
            }
            Tables::Unknown => None,
        }
    }

    /// Returns the tables that count, `None` for all.
    fn mark(&self, tables: &Tables, now_ms: u64) -> Option<Vec<String>> {
        let known = self.counted(tables);
        match &known {
            Some(names) => self.written.write(names.iter().map(String::as_str), now_ms),
            None => self.written.all_changed(now_ms),
        };
        self.wakes();
        known
    }

    /// Something was written: [`Answers::wait`] ends, or the next one returns at once.
    fn wakes(&self) {
        self.lock().has_news = true;
        self.turned.notify_all();
    }

    fn note_untold(&self, tables: Option<&[String]>) {
        let mut inner = self.lock();
        match (tables, &mut inner.untold) {
            (Some(names), Some(untold)) if untold.len() + names.len() <= MOST_UNTOLD => untold.extend(names.iter().cloned()),
            _ => inner.untold = None,
        }
    }

    /// The tables that were written since the last call, for the other servers; `None` when there is nothing to say.
    #[must_use]
    pub fn take_untold(&self) -> Option<Tables> {
        let mut inner = self.lock();
        match std::mem::replace(&mut inner.untold, Some(BTreeSet::new())) {
            Some(names) if names.is_empty() => None,
            Some(names) => Some(Tables::Known(names.into_iter().collect())),
            None => Some(Tables::Unknown),
        }
    }

    /// Whether what stands behind the tables has to be asked, once.
    #[must_use]
    pub fn take_look(&self) -> bool {
        self.look.swap(false, Ordering::SeqCst)
    }

    /// What stands behind the tables; `None` when the database did not say. Then nothing is kept, and it is asked again. The caller tells everybody who
    /// keeps something what has changed since the last time.
    pub fn set_behind(&self, behind: Option<Behind>) -> Changed {
        if behind.is_none() {
            self.look.store(true, Ordering::SeqCst);
        }
        let changed = {
            let mut own = self.behind.write().unwrap_or_else(PoisonError::into_inner);
            let changed = behind.as_ref().zip(own.as_ref()).map_or(Changed::Nothing, |(now, before)| now.since(before));
            *own = behind;
            changed
        };
        let mut inner = self.lock();
        let gone: Vec<Key> = inner.entries.iter().filter(|(_, entry)| !self.may_keep(&entry.tables.iter().map(|name| name.to_string()).collect::<Vec<_>>())).map(|(key, _)| *key).collect();
        for entry in gone.iter().filter_map(|key| inner.entries.remove(key)).collect::<Vec<_>>() {
            inner.bytes = inner.bytes.saturating_sub(entry.size());
        }
        drop(inner);
        changed
    }

    /// Waits until something may have to be asked again, at most `time`; not at all when something was written since the last time.
    pub fn wait(&self, time: Duration) {
        let mut inner = self.lock();
        if !inner.has_news {
            inner = self.turned.wait_timeout(inner, time).unwrap_or_else(PoisonError::into_inner).0;
        }
        inner.has_news = false;
    }

    /// The questions that have to be asked again now, the ones that save the most first, at most `most`. [`Answers::begins`] takes one of them, when there
    /// is a connection for it: until then no page waits for it.
    #[must_use]
    pub fn old(&self, most: usize) -> Vec<Old> {
        let inner = self.lock();
        let now = Instant::now();
        let is_visited = self.is_visited();
        let word = inner.word_now();
        let in_turn = match word {
            OwnersWord::OnlyOurs => false,
            OwnersWord::Nothing | OwnersWord::Disproved => self.watched().is_in_turn(),
        };
        let mut old: Vec<(f64, Old)> = inner
            .entries
            .iter()
            .filter(|(_, entry)| {
                let is_late = is_visited && now.duration_since(entry.at) > self.longest(entry, word) * 4 / 5;
                let is_rested = entry.last_round.is_none_or(|at| now.duration_since(at) >= TURN_PAUSE);
                if in_turn && is_late && is_rested && !entry.is_odd && entry.asking.is_none() && !self.is_written(entry, entry.tick) {
                    return true;
                }
                let is_old = self.is_written(entry, entry.tick) || (is_late && entry.rounds == 0);
                is_old && entry.asking.is_none() && PAUSES.get(entry.rounds as usize).is_some_and(|pause| entry.last_round.is_none_or(|at| now.duration_since(at) >= *pause))
            })
            .map(|(key, entry)| (entry.worth(), Old { key: *key, question: Arc::clone(&entry.question), why: Why::Old }))
            .collect();
        old.sort_by(|a, b| b.0.total_cmp(&a.0));
        old.truncate(most);
        if word == OwnersWord::OnlyOurs && is_visited && inner.proved.is_none_or(|at| now.duration_since(at) >= PROOF_EVERY) {
            let may_be_proof = |entry: &Entry| !entry.is_odd && !entry.tables.is_empty() && entry.asking.is_none() && now.duration_since(entry.at) >= PROOF_EVERY && !self.is_written(entry, entry.tick);
            let next = inner.entries.iter().filter(|(_, entry)| may_be_proof(entry)).min_by_key(|(_, entry)| entry.at);
            if let Some((key, entry)) = next.filter(|(key, _)| !old.iter().any(|(_, have)| have.key == **key)) {
                old.push((0.0, Old { key: *key, question: Arc::clone(&entry.question), why: Why::Proof }));
            }
        }
        old.into_iter().map(|(_, one)| one).collect()
    }

    /// Notes that `old` is asked again now: a page that wants this answer waits for it. The moment is the one for [`Answers::came_again`], which ends it.
    /// `None` when it need not be asked any more: a page asked it meanwhile, or it went.
    #[must_use]
    pub fn begins(&self, old: &Old) -> Option<u64> {
        let mut inner = self.lock();
        let (now, tick, word) = (Instant::now(), self.written.now(), inner.word_now());
        let entry = inner.entries.get_mut(&old.key).filter(|entry| entry.asking.is_none())?;
        let is_written = self.is_written(entry, entry.tick);
        let is_due = match old.why {
            Why::Old => is_written || now.duration_since(entry.at) > self.longest(entry, word) * 4 / 5,
            Why::Proof => !is_written,
        };
        if !is_due {
            return None;
        }
        (entry.asking, entry.last_round, entry.rounds) = (Some(tick), Some(now), entry.rounds + 1);
        if old.why == Why::Proof {
            inner.proved = Some(now);
        }
        Some(tick)
    }

    /// Takes what came of asking `key` again. `tick` is the moment before it was asked.
    pub fn came(&self, key: &Key, tick: u64, again: Again) -> Turn {
        let mut inner = self.lock();
        let turn = self.take(&mut inner, key, tick, again);
        drop(inner);
        self.turned.notify_all();
        turn
    }

    fn take(&self, inner: &mut Inner, key: &Key, tick: u64, again: Again) -> Turn {
        let Some(entry) = inner.entries.get_mut(key) else { return Turn::Gone };
        entry.asking = None;
        let said = match again {
            Again::NoAnswer => return Turn::Left,
            // What the visitor asked meanwhile is newer.
            Again::Said(_) | Again::NotToKeep if tick < entry.tick => return Turn::Left,
            Again::Said(said) if said.bytes() <= MOST_ANSWER => said,
            Again::Said(_) | Again::NotToKeep => {
                let size = entry.size();
                inner.entries.remove(key);
                inner.bytes = inner.bytes.saturating_sub(size);
                return Turn::Gone;
            }
        };
        self.again.fetch_add(1, Ordering::Relaxed);
        // The count is asked for every time, and the page may never have wanted it.
        let is_new = said.rows != entry.said.rows || said.count.as_ref().zip(entry.said.count.as_ref()).is_some_and(|(now, before)| now != before);
        let before = entry.size();
        entry.said = said;
        (entry.tick, entry.at) = (tick, Instant::now());
        inner.bytes = (inner.bytes + entry.size()).saturating_sub(before);
        if is_new {
            Turn::Another
        } else {
            self.same.fetch_add(1, Ordering::Relaxed);
            Turn::Same
        }
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        let inner = self.lock();
        let of = |count: &AtomicU64| count.load(Ordering::Relaxed);
        Counts { entries: inner.entries.len(), bytes: inner.bytes, given: of(&self.given), asked: of(&self.asked), again: of(&self.again), same: of(&self.same), word: inner.word, hears: inner.listens.hears() }
    }
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod tests;
