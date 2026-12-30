//! A document that is open on this device, with the others who have it open.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    io::ErrorKind,
    sync::{
        mpsc::{channel, Receiver, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_doc_sync::{
    Actor, Added, Basis, Cursor, Device, Entry, Journal, LinkError, Links, Log, Message, Pace, Peers, Person, Replica, Reread, Rights, Role,
    Session, Spot, Standing, Store,
};
use azlin_space_kit::{
    documents::{Document, DocumentLine, DocumentLinkInfo, FrameKeys, Lists, Right, State, Writer},
    Answer, FarFolder,
};
use azul_room_core::find::{plan_dials, Dialed, Finder, Place, Verified};
use azul_storage::DriveError;

use crate::{
    files::Files,
    frame::{decode, Frame, Inner, Moment, View},
    limits::{self, Bucket},
    phone::Phone,
    worker::{Job, Jobs, News, Open, Prove, Table, Worker, HERE_SECS},
};

/// How often the folder is looked at when nobody says that there is something new (ms): with others, and alone.
const LOOK_WITH_MS: u64 = 15_000;
const LOOK_ALONE_MS: u64 = 5_000;
/// How often the words of the others are read (ms).
const OTHERS_EVERY_MS: u64 = 10_000;
/// Momentary messages without news: now and then, so that the others see that this one is there (ms).
const MOMENT_IDLE_MS: u64 = 4_000;
/// A device that said nothing for so long does not listen either, also when nobody said that its connection ended (ms). (A phone
/// that sleeps is woken by the questions of its guests, one in [`LOOK_WITH_MS`].)
const SILENT_MS: u64 = 20_000;
/// Of two connections to one device, the one that was heard so much later is the one that leads there (ms).
const LATER_MS: u64 = 5_000;
/// The first word of a connection is said again until the other end answers (ms).
const HELLO_EVERY_MS: u64 = 3_000;
/// A connection that ends because of who is there stays up for so long, so that they hear it (ms).
const OVER_MS: u64 = 1_500;
/// The longest question that is kept until it is known who asks.
const EARLY_BYTES: usize = 128;
/// The name goes with so many momentary messages, and with each after a pause.
const NAME_EVERY: u64 = 20;
/// How long the thread of the folder waits for the connection to the device the document lies on, before it says that it is not there.
const HOST_WAIT: Duration = Duration::from_secs(6);
/// So long a tick waits for the answers to what guests asked.
const ANSWER_WAIT: Duration = Duration::from_millis(4);
/// Somebody who did not type for so long is not typing.
const TYPING_MS: u64 = 3_000;
const FILE_STATE: &str = "state";
const FILE_STEPS: &str = "steps";
const FILE_WHO: &str = "who";

pub(crate) fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Where the document lies.
pub enum Setup {
    /// In a folder this device reads itself: a shared drive, or the disk of this device, which then serves its
    /// guests. The function opens it, on another thread, and is called again when that fails.
    Drive(Box<dyn FnMut() -> Result<Document, DriveError> + std::marker::Send>),
    /// On the device of somebody who sent an invitation: the secret of the link, the places of that device, and a
    /// number this program drew for the person and keeps.
    Invited { secret: String, places: Vec<Place>, guest: [u8; 16] },
}

/// A message for a connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Send {
    pub handle: u64,
    pub bytes: Arc<[u8]>,
    /// A lasting one, in order (a message of the endpoint); else the newest is enough (a frame).
    pub lasting: bool,
}

/// Somebody who has the document open.
#[derive(Clone, Debug, PartialEq)]
pub struct Other {
    pub person: Person,
    /// The session: one person may have it open on two devices.
    pub session: u64,
    /// The name; of a guest it is what they typed.
    pub name: String,
    pub guest: bool,
    pub right: Right,
    pub cursor: Cursor,
    pub pointer: Option<(i32, i32)>,
    pub view: Option<View>,
    pub typing: bool,
}

/// Who made a copy of the document ([`Together::basis`]), as far as this device may know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Maker {
    /// The person themself, on another device or before this one lost its own copy.
    Me,
    /// A member, by the name in the signed list.
    Member(String),
    /// Somebody who came by a link.
    Guest,
    /// It has no name here: members have none for guests, and somebody who was put out has none any more.
    Unknown,
}

/// What a tick did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The document or somebody's caret changed: draw again.
    pub changed: bool,
    pub standing: Standing,
    /// What the person may do. `None`: nothing yet, or nothing any more.
    pub right: Option<Right>,
    /// Nobody can be reached now: what is written waits on this device.
    pub alone: bool,
}

/// What was refused, for a log and for tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Messages that were none, or too large, or not sealed for us.
    pub bad: u64,
    /// Over the limits.
    pub dropped: u64,
    /// Steps of somebody who may not write.
    pub not_allowed: u64,
    /// Connections that ended because of who was there.
    pub put_out: u64,
    /// Lines of the log that say nothing.
    pub passed_over: u64,
}

struct Peer {
    /// The number of the endpoint.
    handle: u64,
    /// A number of this document, which is given once.
    ///
    /// Example: the window goes off the network and is back a moment later, with a new endpoint that counts from 1 again. The thread of the folder still
    /// looks at the proof of Ben's connection 1. Its answer is not for Carl, who has the connection 1 now.
    visit: u64,
    node: [u8; 32],
    since: u64,
    who: Option<(Writer, Person, Right)>,
    asked: bool,
    /// How often what it says of newer lines and lists makes this device look at once.
    looks: Bucket,
    /// Its questions that wait for an answer.
    questions: BTreeSet<u32>,
    /// Those that came while the thread of the folder looks who it is.
    early: Vec<(u32, Vec<u8>)>,
    /// Frames under a key that is not known here, since the last good one.
    unknown: u32,
    /// The first word of this device, until the other end shows that it was heard.
    hello: Option<Arc<[u8]>>,
    hello_at: u64,
    frames: Bucket,
    bytes: Bucket,
    bad: u32,
    /// The newest momentary message.
    last: Moment,
    heard: u64,
    typed: Option<u64>,
    name: Option<String>,
}

/// The roles by the state that lines name, and now.
#[derive(Default)]
struct Roles {
    number: u64,
    now: BTreeMap<Person, Role>,
    /// Of whom wrote a line, with the state it named.
    then: BTreeMap<(Person, u64), Role>,
    /// The highest level of documents in the list of releases. It is not in the bytes: the program says it anew with each start.
    released_level: u16,
}

fn role_of(right: Right) -> Role {
    match right {
        Right::Read => Role::View,
        Right::Comment => Role::Comment,
        Right::Edit => Role::Edit,
        Right::Manage => Role::Manage,
    }
}

impl Rights for Roles {
    fn latest(&self) -> u64 {
        self.number
    }

    fn role(&self, who: Person, at: u64) -> Option<Role> {
        // The role stands beside each line that was read: what the list says of the state the line names.
        match self.then.get(&(who, at)) {
            Some(role) => Some(*role),
            None if at == self.number => Some(self.now.get(&who).copied().unwrap_or(Role::None)),
            None if at < self.number => Some(Role::None),
            None => None,
        }
    }

    fn released_level(&self) -> u16 {
        self.released_level
    }
}

/// The first byte behind the person: no lists follow, or they do. (1 and 2 were the forms of older versions: such a copy is read anew.)
const NO_LISTS: u8 = 0;
const WITH_LISTS: u8 = 3;

impl Roles {
    /// `lists`: those the document was read with.
    fn encode(&self, me: Person, lists: Option<&Lists>) -> Vec<u8> {
        let mut out = Vec::from(me.0);
        out.push(if lists.is_some() { WITH_LISTS } else { NO_LISTS });
        out.extend(lists.map(Lists::encode).unwrap_or_default());
        out.extend_from_slice(&self.number.to_le_bytes());
        let all = self.now.iter().map(|(who, role)| (who, u64::MAX, role));
        for (who, at, role) in all.chain(self.then.iter().map(|((who, at), role)| (who, *at, role))) {
            out.extend_from_slice(&who.0);
            out.extend_from_slice(&at.to_le_bytes());
            out.push(match role {
                Role::None => 0,
                Role::View => 1,
                Role::Comment => 2,
                Role::Edit => 3,
                Role::Manage => 4,
            });
        }
        out
    }

    fn decode(bytes: &[u8]) -> Option<(Person, Option<Lists>, Roles)> {
        let (me, rest) = bytes.split_first_chunk::<16>()?;
        let (lists, rest) = match rest.split_first()? {
            (&NO_LISTS, rest) => (None, rest),
            (&WITH_LISTS, rest) => Lists::decode(rest).map(|(lists, rest)| (Some(lists), rest))?,
            _ => return None,
        };
        let (number, mut rest) = rest.split_first_chunk::<8>()?;
        let mut roles = Roles { number: u64::from_le_bytes(*number), ..Roles::default() };
        while let Some((who, tail)) = rest.split_first_chunk::<16>() {
            let (at, tail) = tail.split_first_chunk::<8>()?;
            let (role, tail) = tail.split_first()?;
            let role = [Role::None, Role::View, Role::Comment, Role::Edit, Role::Manage].get(usize::from(*role)).copied()?;
            match u64::from_le_bytes(*at) {
                u64::MAX => roles.now.insert(Person(*who), role),
                at => roles.then.insert((Person(*who), at), role),
            };
            rest = tail;
        }
        Some((Person(*me), lists, roles))
    }
}

/// The lines of the log as far as they were read.
#[derive(Default)]
struct Window {
    lines: BTreeMap<u64, Entry>,
    /// Where the lines here begin.
    first: u64,
    /// The next line that is not here.
    next: u64,
    /// Everything there was at the last look is here.
    whole: bool,
    trouble: Option<String>,
    looking: bool,
    look_at: u64,
    /// The next look reads the signed lists, too.
    all: bool,
    lists_at: u64,
    adding: bool,
    /// The lines this device added that were not read back yet.
    added: BTreeSet<u64>,
    /// What the session has not asked for yet.
    became: Added,
    /// The last line the newest snapshot covers.
    newest: u64,
    old: Old,
}

/// Lines far back, which the session reads to compare the copy that it began with ([`Log::read_old`]).
#[derive(Default)]
struct Old {
    from: u64,
    page: OldPage,
    look_at: u64,
}

#[derive(Default)]
enum OldPage {
    #[default]
    Unasked,
    Wanted,
    Asked,
    Here(Vec<Entry>),
}

/// The snapshots, as far as they were fetched.
#[derive(Default)]
struct Shelf {
    names: Option<Vec<String>>,
    kept: BTreeMap<String, Option<Vec<u8>>>,
    fetching: BTreeSet<String>,
}

impl Window {
    fn entry(line: DocumentLine, then: &mut BTreeMap<(Person, u64), Role>) -> Entry {
        match line.said {
            Some(said) => {
                then.insert((Person(said.person), said.state.chain), role_of(said.right));
                Entry { number: line.number, by: Person(said.person), rights: said.state.chain, body: said.text }
            }
            // It has a number and says nothing: the merge counts it and goes on.
            None => Entry { number: line.number, by: Person::default(), rights: 0, body: Vec::new() },
        }
    }

    fn unreachable(&self) -> LinkError {
        LinkError(self.trouble.clone().unwrap_or_else(|| String::from("the document is on its way")))
    }

    fn take(&mut self, from: u64, lines: Vec<DocumentLine>, more: bool, then: &mut BTreeMap<(Person, u64), Role>) -> u64 {
        self.looking = false;
        self.trouble = None;
        if from != self.next {
            return 0;
        }
        let over = lines.iter().filter(|l| l.said.is_none()).count() as u64;
        for line in lines {
            if self.added.remove(&line.number) && line.said.is_none() {
                self.became = Added::SaysNothing;
            }
            self.next = line.number + 1;
            self.lines.insert(line.number, Self::entry(line, then));
        }
        self.whole = !more;
        if more {
            self.look_at = 0;
        }
        over
    }
}

struct LogSide<'a> {
    window: &'a mut Window,
    jobs: &'a Jobs,
}

impl Log for LogSide<'_> {
    fn read(&mut self, from: u64, most: usize) -> Result<Vec<Entry>, LinkError> {
        let w = &mut *self.window;
        if from < w.first || from > w.next {
            // Another place: behind a snapshot, or back to the first line.
            w.lines.clear();
            (w.first, w.next, w.whole, w.look_at) = (from, from, false, 0);
        }
        // While a line of this device is on its way nothing is read: it could be among what comes next.
        if w.trouble.is_some() || w.adding {
            return Err(w.unreachable());
        }
        let page: Vec<Entry> = w.lines.range(from..).take(most).map(|(_, e)| e.clone()).collect();
        if page.len() < most && !w.whole {
            return Err(w.unreachable());
        }
        // What the session has read it does not read again, but for a little.
        while w.lines.keys().next().is_some_and(|first| first + 1_024 < from) {
            w.lines.pop_first();
            w.first = w.lines.keys().next().copied().unwrap_or(w.next);
        }
        Ok(page)
    }

    fn add(&mut self, line: &[u8]) -> Result<(), LinkError> {
        if self.window.trouble.is_some() {
            return Err(self.window.unreachable());
        }
        if !self.window.adding {
            self.window.adding = true;
            self.jobs.give(Job::Add { known: self.window.next.saturating_sub(1), text: line.to_vec() });
        }
        // It is on its way. The steps count as saved when the line is read.
        Ok(())
    }

    fn added(&mut self) -> Added {
        std::mem::take(&mut self.window.became)
    }

    fn read_old(&mut self, from: u64, _most: usize) -> Result<Vec<Entry>, LinkError> {
        let old = &mut self.window.old;
        if old.from != from {
            (old.from, old.page) = (from, OldPage::Wanted);
        }
        match &old.page {
            OldPage::Here(lines) => Ok(lines.clone()),
            OldPage::Unasked | OldPage::Wanted | OldPage::Asked => Err(LinkError(String::from("these lines are on their way"))),
        }
    }

    fn is_far(&mut self, from: u64) -> bool {
        // (The lines behind a snapshot may be here already, when only those before it are missing.)
        let is_here = self.window.whole && self.window.first <= from;
        !is_here && self.window.newest >= from + limits::PAGE as u64 / 2
    }
}

struct StoreSide<'a> {
    shelf: &'a mut Shelf,
    jobs: &'a Jobs,
}

impl Store for StoreSide<'_> {
    fn list(&mut self) -> Result<Vec<String>, LinkError> {
        self.shelf.names.clone().ok_or_else(|| LinkError(String::from("the document is on its way")))
    }

    fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>, LinkError> {
        if let Some(there) = self.shelf.kept.get(name) {
            return Ok(there.clone());
        }
        if self.shelf.fetching.insert(name.to_string()) {
            self.jobs.give(Job::Snapshot(name.to_string()));
        }
        Err(LinkError(String::from("the document is on its way")))
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), LinkError> {
        // Before the line that names it: the jobs are done in order.
        self.jobs.give(Job::PutSnapshot(name.to_string(), bytes.to_vec()));
        if let Some(names) = &mut self.shelf.names {
            names.push(name.to_string());
        }
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), LinkError> {
        self.jobs.give(Job::RemoveSnapshot(name.to_string()));
        if let Some(names) = &mut self.shelf.names {
            names.retain(|n| n != name);
        }
        Ok(())
    }
}

/// What the session says to the others in this tick.
#[derive(Default)]
struct Mouth {
    inbox: VecDeque<(Person, Vec<u8>)>,
    /// Steps for everybody.
    steps: Vec<Vec<u8>>,
    /// Questions for one session.
    asks: Vec<(Actor, Vec<u8>)>,
    /// Where this person is; it goes with the next momentary message.
    here: Option<Vec<u8>>,
}

impl Peers for Mouth {
    fn send(&mut self, message: &[u8]) {
        match Message::decode(message) {
            Ok(Message::Here { .. }) => self.here = Some(message.to_vec()),
            Ok(Message::Ask { actor, .. }) => self.asks.push((actor, message.to_vec())),
            _ => self.steps.push(message.to_vec()),
        }
    }

    fn next(&mut self) -> Option<(Person, Vec<u8>)> {
        self.inbox.pop_front()
    }
}

/// A copy of the document that this device left behind: under another link, or a damaged one.
#[must_use]
#[derive(Debug)]
pub enum LeftCopy {
    /// There is none, or everything in it was in the log.
    Nothing,
    /// It has steps that this device never saw in the log: [`Replica::unsent`] says what the document has not.
    Steps(Box<Replica>),
    /// There is a copy, and it cannot be read.
    Unreadable(String),
}

/// What the copy in `files` is.
pub fn left_copy(files: &mut dyn Files) -> LeftCopy {
    let read = |files: &mut dyn Files| -> Result<Option<Replica>, String> {
        let Some(who) = files.load(FILE_WHO).map_err(|e| e.to_string())? else {
            let (state, steps) = JournalSide(files).load().map_err(|e| e.0)?;
            return if state.is_none() && steps.is_none() { Ok(None) } else { Err(String::from("it does not say whose it is")) };
        };
        let (person, _, roles) = Roles::decode(&who).ok_or("it does not say whose it is")?;
        let (state, steps) = JournalSide(files).load().map_err(|e| e.0)?;
        Replica::open(person, 0, state.as_deref(), steps.as_deref(), &roles).map(Some).map_err(|e| format!("{e:?}"))
    };
    match read(files) {
        Ok(Some(copy)) if !copy.is_saved() => LeftCopy::Steps(Box::new(copy)),
        Ok(_) => LeftCopy::Nothing,
        Err(why) => LeftCopy::Unreadable(why),
    }
}

struct JournalSide<'a>(&'a mut dyn Files);

impl Journal for JournalSide<'_> {
    fn load(&mut self) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), LinkError> {
        let mut load = |name| self.0.load(name).map_err(|e| LinkError(e.to_string()));
        Ok((load(FILE_STATE)?, load(FILE_STEPS)?))
    }

    fn save_state(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        self.0.save(FILE_STATE, bytes).map_err(|e| LinkError(e.to_string()))
    }

    fn save_steps(&mut self, bytes: &[u8]) -> Result<(), LinkError> {
        self.0.save(FILE_STEPS, bytes).map_err(|e| LinkError(e.to_string()))
    }
}

/// The outside of a session that is only opened: everything but its files comes later.
struct Nothing;

impl Log for Nothing {
    fn read(&mut self, _from: u64, _most: usize) -> Result<Vec<Entry>, LinkError> {
        Err(LinkError(String::new()))
    }

    fn add(&mut self, _line: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }

    fn added(&mut self) -> Added {
        Added::Counts
    }
}

impl Store for Nothing {
    fn list(&mut self) -> Result<Vec<String>, LinkError> {
        Err(LinkError(String::new()))
    }

    fn get(&mut self, _name: &str) -> Result<Option<Vec<u8>>, LinkError> {
        Err(LinkError(String::new()))
    }

    fn put(&mut self, _name: &str, _bytes: &[u8]) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }

    fn remove(&mut self, _name: &str) -> Result<(), LinkError> {
        Err(LinkError(String::new()))
    }
}

impl Peers for Nothing {
    fn send(&mut self, _message: &[u8]) {}

    fn next(&mut self) -> Option<(Person, Vec<u8>)> {
        None
    }
}

struct Clock;

impl Device for Clock {
    fn now(&self) -> u64 {
        wall_ms()
    }

    fn random(&mut self) -> u64 {
        use std::hash::{BuildHasher as _, Hasher as _};
        // The keys of a new hasher are random; the clock makes two calls different.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        hasher.finish()
    }
}

/// The words of the devices beside the document's log, or the places of an invitation.
struct Beside {
    jobs: Jobs,
    me: [u8; 32],
    said_at: Option<u64>,
    /// The places of an invitation come first and stay.
    first: Vec<Place>,
    listed: Vec<Verified>,
}

impl Finder for Beside {
    fn announce(&mut self, place: &Place, now: u64) {
        if self.said_at.is_none_or(|at| now.saturating_sub(at) >= HERE_SECS * 1000 / 2) {
            self.said_at = Some(now);
            self.jobs.give(Job::Here { me: self.me, word: place.word() });
        }
    }

    fn others(&mut self, _now: u64) -> Vec<Verified> {
        let first = self.first.iter().map(|p| Verified { node_id: p.node.clone(), ticket: p.word(), device: String::new() });
        let mut all: Vec<Verified> = first.collect();
        all.extend(self.listed.iter().filter(|l| !self.first.iter().any(|p| p.node == l.node_id)).cloned());
        all
    }
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A document that is open, with the others.
pub struct Together {
    jobs: Jobs,
    prove: Option<Prove>,
    news: Receiver<News>,
    files: Box<dyn Files>,
    phone: Option<Phone>,
    /// The device the document lies on, for a guest.
    host: Option<BTreeSet<[u8; 32]>>,
    doc: [u8; 16],
    session: Option<Session>,
    me: Option<Writer>,
    person: Option<Person>,
    name: String,
    roles: Roles,
    table: Table,
    keys: FrameKeys,
    window: Window,
    shelf: Shelf,
    mouth: Mouth,
    beside: Beside,
    place: Option<Place>,
    peers: Vec<Peer>,
    /// How many connections there were.
    visits: u64,
    dialed: BTreeMap<String, Dialed>,
    listed_at: BTreeMap<String, u64>,
    barred: BTreeMap<[u8; 32], u64>,
    others_at: u64,
    key_look_at: u64,
    rounds: u64,
    count: u64,
    names: u64,
    said_at: u64,
    said: Option<Moment>,
    typed_at: Option<u64>,
    /// Where the pointer is, for the others.
    pub pointer: Option<(i32, i32)>,
    /// What part of the document this person sees.
    pub view: Option<View>,
    out: Vec<Send>,
    dials: Vec<String>,
    hangups: Vec<u64>,
    /// Connections that end at that time.
    over_at: Vec<(u64, u64)>,
    counts: Counts,
    who_saved: Vec<u8>,
    /// The lists that the lines in this device's copy were judged by.
    lists: Option<Lists>,
    is_put_aside: bool,
}

impl std::fmt::Debug for Together {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let known = self.peers.iter().filter(|p| p.who.is_some()).count();
        let w = &self.window;
        write!(
            f,
            "Together(connections {known} of {}, key {:032x}, next line {}, whole {}, looking {}, adding {}, trouble {:?})",
            self.peers.len(),
            self.keys.newest().map(u128::from_be_bytes).unwrap_or_default(),
            w.next,
            w.whole,
            w.looking,
            w.adding,
            w.trouble,
        )
    }
}

impl Together {
    /// Opens a document. With a copy on this device it can be read and written at once, also without a network.
    ///
    /// # Errors
    ///
    /// The invitation is none, or the device's own copy cannot be read and cannot be put aside.
    pub fn open(setup: Setup, name: &str, mut files: Box<dyn Files>) -> Result<Together, String> {
        // The person's own copy: what they wrote last may be in it and nowhere else.
        let who = match files.load(FILE_WHO) {
            Ok(who) => who.as_deref().and_then(Roles::decode),
            Err(e) if e.kind() == ErrorKind::InvalidData => None,
            Err(e) => return Err(e.to_string()),
        };
        let (person, known, roles) = who.map_or((None, None, Roles::default()), |(person, lists, roles)| (Some(person), lists, roles));
        let (jobs, inbox) = channel();
        let jobs = Jobs(jobs);
        let (news, from_worker) = channel();
        let mut doc = [0u8; 16];
        let mut phone = None;
        let mut host = None;
        let mut first = Vec::new();
        let (open, prove): (Open, Option<Prove>) = match setup {
            Setup::Drive(open) => (open, None),
            Setup::Invited { secret, places, guest } => {
                doc = Document::id_of_link(&secret).map_err(|e| e.to_string())?;
                let line = Phone::default();
                phone = Some(line.clone());
                host = Some(places.iter().filter_map(|p| key_of(&p.node)).collect());
                first = places;
                let proof_secret = secret.clone();
                let prove: Prove = Box::new(move |from, to| Document::prove_link(&proof_secret, guest, from, to));
                let open: Open = Box::new(move || {
                    let line = line.clone();
                    line.wait(HOST_WAIT);
                    let far = FarFolder::of_link(&secret, Arc::new(move |q: &_, from| line.ask(q, from)))?;
                    Document::open_link(Arc::new(far), &secret, guest)
                });
                (open, Some(prove))
            }
        };
        let worker =
            Worker { jobs: inbox, news, open, guests: BTreeMap::new(), checks: Bucket::new((10.0, 1.0), wall_ms()), over: false, known: known.clone() };
        std::thread::Builder::new()
            .name(String::from("together"))
            .spawn(move || worker.run())
            .map_err(|e| format!("no thread: {e}"))?;
        jobs.give(Job::Snapshots);
        let mut out = Together {
            beside: Beside { jobs: jobs.clone(), me: [0; 32], said_at: None, first, listed: Vec::new() },
            jobs,
            prove,
            news: from_worker,
            phone,
            host,
            doc,
            session: None,
            me: None,
            person,
            lists: known,
            is_put_aside: false,
            name: name.trim().chars().filter(|c| !c.is_control()).take(limits::NAME_MAX).collect(),
            roles,
            table: Table::default(),
            keys: FrameKeys::default(),
            window: Window { first: 1, next: 1, all: true, ..Window::default() },
            shelf: Shelf::default(),
            mouth: Mouth::default(),
            place: None,
            peers: Vec::new(),
            visits: 0,
            dialed: BTreeMap::new(),
            listed_at: BTreeMap::new(),
            barred: BTreeMap::new(),
            others_at: 0,
            key_look_at: 0,
            rounds: 0,
            count: 0,
            names: 0,
            said_at: 0,
            said: None,
            typed_at: None,
            pointer: None,
            view: None,
            out: Vec::new(),
            dials: Vec::new(),
            hangups: Vec::new(),
            over_at: Vec::new(),
            counts: Counts::default(),
            files,
            who_saved: Vec::new(),
        };
        if let Some(person) = out.person {
            out.begin(person)?;
        }
        Ok(out)
    }

    /// The signed list of releases names this as the highest level of documents. When a manager raised the document to a level that this program does not
    /// know, it asks for an update from now on ([`Standing::NeedsNewerApp`]). As long as nobody says a level here, such a raise is passed over, and the
    /// person writes on. It only goes up.
    pub fn set_released_level(&mut self, level: u16) {
        self.roles.released_level = self.roles.released_level.max(level);
    }

    /// The level of [`Self::set_released_level`]; 0: nobody said one.
    #[must_use]
    pub fn released_level(&self) -> u16 {
        self.roles.released_level
    }

    /// Whether this device's own copy was damaged when the document was opened: what was only in it lies beside.
    #[must_use]
    pub fn is_put_aside(&self) -> bool {
        self.is_put_aside
    }

    /// What this person wrote is on the disk after this, also when the computer loses its power.
    ///
    /// # Errors
    ///
    /// It is not.
    pub fn keep(&mut self) -> Result<(), String> {
        if let Some(session) = &mut self.session {
            session.keep(&mut JournalSide(self.files.as_mut())).map_err(|e| e.0)?;
        }
        self.files.sync().map_err(|e| e.to_string())
    }

    fn begin(&mut self, person: Person) -> Result<(), String> {
        let Err(why) = self.begin_from_copy(person) else { return Ok(()) };
        // The document is in its folder, only the last steps of this person may be in the copy: it is kept, and nobody is shut out of the
        // document by it.
        self.files.put_aside().map_err(|e| format!("{why}; {e}"))?;
        (self.is_put_aside, self.who_saved, self.lists) = (true, Vec::new(), None);
        self.begin_from_copy(person)
    }

    fn begin_from_copy(&mut self, person: Person) -> Result<(), String> {
        let mut links = Links {
            log: &mut Nothing,
            rights: &self.roles,
            peers: &mut Nothing,
            store: &mut Nothing,
            journal: &mut JournalSide(self.files.as_mut()),
            device: &mut Clock,
        };
        let mut session = Session::open(person, &mut links).map_err(|e| e.0)?;
        // The log is read on from where this device was.
        self.window.next = session.replica.line() + 1;
        if self.lists.is_none() && session.replica.line() > 0 {
            // Nobody knows by which lists the lines in this copy were judged.
            session.read_anew();
            self.window.next = 1;
        }
        self.window.first = self.window.next;
        (self.session, self.person) = (Some(session), Some(person));
        Ok(())
    }

    // ==== the document ====

    /// The document, to read it and to change it. `None` until it was opened for the first time.
    pub fn replica(&mut self) -> Option<&mut Replica> {
        self.session.as_mut().map(|s| &mut s.replica)
    }

    /// The document, to read it.
    #[must_use]
    pub fn document(&self) -> Option<&Replica> {
        self.session.as_ref().map(|s| &s.replica)
    }

    /// Where this person is, for the others. Say `typing` after each key.
    pub fn set_spot(&mut self, spot: Spot, typing: bool) {
        if let Some(session) = &mut self.session {
            session.spot = spot;
        }
        if typing {
            self.typed_at = Some(wall_ms());
        }
    }

    /// Where this person said to be.
    #[must_use]
    pub fn spot(&self) -> Option<&Spot> {
        self.session.as_ref().map(|s| &s.spot)
    }

    /// Everybody else who has it open and is connected.
    #[must_use]
    pub fn others(&self) -> Vec<Other> {
        let Some(session) = &self.session else { return Vec::new() };
        let now = wall_ms();
        let mut out = Vec::new();
        for (actor, cursor) in session.roster.cursors(&session.replica) {
            // (A person may be there twice: the connection heard last is the one that counts.)
            let theirs = self.peers.iter().filter(|p| p.who.is_some_and(|w| w.1 == actor.person));
            let Some(peer) = theirs.max_by_key(|p| (p.last.count > 0, p.heard)) else { continue };
            let Some((by, person, right)) = peer.who else { continue };
            let listed = self.table.names.get(&person.0).cloned();
            out.push(Other {
                person,
                session: actor.session,
                name: listed.or_else(|| peer.name.clone()).unwrap_or_default(),
                guest: matches!(by, Writer::Link { .. }),
                right,
                cursor,
                pointer: peer.last.pointer,
                view: peer.last.view.map(|(from, to)| View { from, to }),
                typing: peer.typed.is_some_and(|at| now.saturating_sub(at) < TYPING_MS),
            });
        }
        out
    }

    /// What the document was before its log was read once more by other lists, when it is another one now. Said once.
    pub fn take_reread(&mut self) -> Option<Reread> {
        self.session.as_mut().and_then(Session::take_reread)
    }

    /// Whether the text on the screen is what the log of the document says, or only a copy that somebody made and that was not compared yet. A window says so.
    #[must_use]
    pub fn basis(&self) -> Basis {
        self.session.as_ref().map_or(Basis::Log, Session::basis)
    }

    /// Who `person` is, for the words about the copy that they made.
    #[must_use]
    pub fn maker(&self, person: Person) -> Maker {
        if self.person == Some(person) {
            return Maker::Me;
        }
        if let Some(name) = self.table.names.get(&person.0).filter(|name| !name.trim().is_empty()) {
            return Maker::Member(name.clone());
        }
        let is_guest = self.table.writers.iter().any(|(by, (who, _))| matches!(by, Writer::Link { .. }) && *who == person.0);
        if is_guest { Maker::Guest } else { Maker::Unknown }
    }

    /// The links to the document that stand, whoever made them, also those whose end has come ([`DocumentLinkInfo::until`]).
    #[must_use]
    pub fn links(&self) -> &[DocumentLinkInfo] {
        &self.table.links
    }

    /// Whether the document is here as it is in its folder: nothing is on the way.
    #[must_use]
    pub fn is_read(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.replica.line() + 1 == self.window.next) && self.window.whole
    }

    /// Whether the document is not open to this person any more: the link was stopped, or they were put out.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.table.state.is_some() && self.me.is_some_and(|me| !self.table.writers.contains_key(&me))
    }

    /// Whom this device is connected to, by what their connections prove.
    #[must_use]
    pub fn connected_to(&self) -> Vec<(u64, Person)> {
        self.peers.iter().filter_map(|p| Some((p.handle, p.who?.1))).collect()
    }

    /// Whether somebody sent this device a link to the document, which lies on theirs.
    #[must_use]
    pub fn is_guest(&self) -> bool {
        self.host.is_some()
    }

    #[must_use]
    pub fn me(&self) -> Option<Person> {
        self.person
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Does something with the rights, on the thread of the folder: `Document::make_link`, `Document::stop_link`. The
    /// others hear of it at once.
    pub fn change_rights(&self, change: impl FnOnce(&mut Document) -> Result<(), DriveError> + std::marker::Send + 'static) {
        self.jobs.give(Job::Change(Box::new(change)));
    }

    // ==== the endpoint ====

    /// The endpoint of this device can be reached at `place`.
    pub fn ready(&mut self, place: Place) {
        if let Some(me) = key_of(&place.node) {
            self.beside.me = me;
            if self.place.as_ref() != Some(&place) {
                // Another relay: the others hear of it now.
                self.beside.said_at = None;
            }
            self.place = Some(place);
        }
    }

    /// A connection came up, dialed or accepted: `node` is the key it proves.
    pub fn connected(&mut self, handle: u64, node: [u8; 32], now: u64) {
        let barred = self.barred.get(&node).is_some_and(|until| now < *until);
        let is_host = self.host.as_ref().is_some_and(|h| h.contains(&node));
        let from_it = self.peers.iter().filter(|p| p.node == node).count();
        let mut full = self.peers.len() >= limits::PEERS_MAX || from_it >= limits::EACH_MAX;
        if !full && self.peers.iter().filter(|p| p.who.is_none()).count() >= limits::STRANGERS_MAX {
            // Whoever has been silent for longest makes room: silence keeps nobody out.
            let silent = self.peers.iter().filter(|p| p.who.is_none() && !p.asked && !self.is_host(&p.node));
            match silent.min_by_key(|p| p.since).map(|p| p.handle) {
                Some(handle) => self.put_out(handle),
                None => full = true,
            }
        }
        if (full && !is_host) || barred || self.place.is_none() {
            self.counts.put_out += u64::from(barred);
            self.hangups.push(handle);
            return;
        }
        self.visits += 1;
        let visit = self.visits;
        self.peers.push(Peer {
            handle,
            visit,
            node,
            since: now,
            who: None,
            asked: false,
            looks: Bucket::new(limits::LOOKS, now),
            questions: BTreeSet::new(),
            early: Vec::new(),
            unknown: 0,
            hello: None,
            hello_at: 0,
            frames: Bucket::new(limits::FRAMES, now),
            bytes: Bucket::new(limits::STEP_BYTES, now),
            bad: 0,
            last: Moment::default(),
            heard: now,
            typed: None,
            name: None,
        });
        match &self.prove {
            // Somebody with an invitation says it at once: the thread of the folder waits for the host, who waits
            // for this word.
            Some(prove) => {
                if let Ok(bytes) = prove(&self.beside.me, &node) {
                    self.take_proof(visit, &bytes);
                }
            }
            None => {
                self.jobs.give(Job::Prove { visit, me: self.beside.me, to: node });
            }
        }
    }

    /// A connection went.
    pub fn disconnected(&mut self, handle: u64) {
        self.peers.retain(|p| p.handle != handle);
        self.phone_up();
    }

    /// Every connection went, also those to whom nobody said yet who they are.
    pub fn all_disconnected(&mut self) {
        self.peers.clear();
        // Another endpoint may give these numbers to somebody else.
        self.over_at.clear();
        self.hangups.clear();
        self.out.clear();
        self.phone_up();
    }

    fn take_proof(&mut self, visit: u64, bytes: &[u8]) {
        if let Some(peer) = self.peers.iter_mut().find(|p| p.visit == visit) {
            // It goes out with the next look at the connections.
            peer.hello = Some(Frame::Hello(bytes).encode(&self.doc).into());
            self.phone_up();
        }
    }

    fn phone_up(&mut self) {
        if let (Some(phone), Some(host)) = (&self.phone, &self.host) {
            phone.set_up(self.peers.iter().any(|p| host.contains(&p.node)));
        }
    }

    /// A message or a frame came over a connection.
    pub fn message(&mut self, handle: u64, bytes: &[u8], now: u64) {
        let Some(at) = self.peers.iter().position(|p| p.handle == handle) else { return };
        let is_host = |node: &[u8; 32]| self.host.as_ref().is_some_and(|h| h.contains(node));
        let Some(peer) = self.peers.get_mut(at) else { return };
        // The host answers what this device asked for: that is as much as it asked for.
        let from_host = is_host(&peer.node);
        if !from_host && !(peer.frames.take(1.0, now) && peer.bytes.take(bytes.len() as f64, now)) {
            self.counts.dropped += 1;
            return;
        }
        let frame = if bytes.len() <= limits::FRAME_MAX { decode(bytes) } else { None };
        let Some((doc, frame)) = frame.filter(|(doc, _)| self.doc == [0; 16] || *doc == self.doc) else {
            self.bad(at, now);
            return;
        };
        peer.heard = now;
        if matches!(frame, Frame::Sealed(_) | Frame::Answer(..)) {
            // Only who knows this device sends it that.
            peer.hello = None;
        }
        match (frame, peer.who) {
            // Said again, because the answer was not there yet.
            (Frame::Hello(_), who) if peer.asked || who.is_some() => {}
            (Frame::Hello(proof), None) if proof.len() <= limits::HELLO_MAX => {
                peer.asked = true;
                let _ = doc;
                let job = Job::Check { visit: peer.visit, me: self.beside.me, from: peer.node, bytes: proof.to_vec() };
                self.jobs.give(job);
            }
            (Frame::Sealed(sealed), Some((_, person, right))) => match self.keys.open(&peer.node, sealed) {
                Ok(plain) => match self.inner_of(at, &plain) {
                    Some(Inner::Moment(moment)) => self.heard_moment(at, moment, person, now),
                    Some(Inner::Step(step)) => {
                        let changes = !matches!(Message::decode(&step), Ok(Message::Ask { .. }));
                        if changes && right < Right::Comment {
                            self.counts.not_allowed += 1;
                            self.bad(at, now);
                        } else if self.mouth.inbox.len() < limits::INBOX_MAX {
                            self.mouth.inbox.push_back((person, step));
                        } else {
                            self.counts.dropped += 1;
                        }
                    }
                    None => self.bad(at, now),
                },
                // A key this device does not have yet: the others have looked before it did.
                Err(DriveError::Denied { .. }) => {
                    self.counts.dropped += 1;
                    if now.saturating_sub(self.key_look_at) >= limits::KEY_LOOK_MS {
                        self.key_look_at = now;
                        self.window.all = true;
                        self.window.look_at = self.window.look_at.min(now + 300);
                    }
                    let unknown = self.peers.get_mut(at).map_or(0, |peer| {
                        peer.unknown += 1;
                        peer.unknown
                    });
                    if unknown > limits::UNKNOWN_KEY_MAX {
                        self.bad(at, now);
                    }
                }
                Err(_) => self.bad(at, now),
            },
            // Before the other end has said who it is there is nothing to hear from it. (Its first word may be late.)
            (Frame::Sealed(_), None) => self.counts.dropped += 1,
            (Frame::Question(id, question), Some((by, ..))) if self.host.is_none() => {
                if peer.questions.contains(&id) {
                    // It was sent again, and is in the line already.
                    return;
                }
                if peer.questions.len() >= limits::QUESTIONS_MAX {
                    // It asks again when no answer comes.
                    self.counts.dropped += 1;
                    return;
                }
                peer.questions.insert(id);
                let job = Job::Question { visit: peer.visit, by, device: peer.node, id, bytes: question.to_vec(), now };
                self.jobs.give(job);
            }
            // The question came with the first word, which is still looked at. (A line that is to be added is asked again.)
            (Frame::Question(id, question), None) => {
                let few = peer.asked && question.len() <= EARLY_BYTES && peer.early.len() < limits::QUESTIONS_MAX;
                if few && self.host.is_none() {
                    peer.early.push((id, question.to_vec()));
                } else {
                    self.counts.dropped += 1;
                }
            }
            // Only the device the document lies on says that for all.
            (Frame::Over, _) if from_host => {
                self.jobs.give(Job::Over);
            }
            (Frame::Over, _) => {}
            (Frame::Answer(id, answer), _) if from_host => match (&self.phone, Answer::decode(answer)) {
                (Some(phone), Some(answer)) => phone.answered(id, answer),
                _ => self.bad(at, now),
            },
            _ => self.bad(at, now),
        }
    }

    fn inner_of(&mut self, at: usize, plain: &[u8]) -> Option<Inner> {
        if let Some(peer) = self.peers.get_mut(at) {
            peer.unknown = 0;
        }
        Inner::decode(plain)
    }

    fn bad(&mut self, at: usize, now: u64) {
        self.counts.bad += 1;
        if let Some(peer) = self.peers.get_mut(at) {
            peer.bad += 1;
            if peer.bad >= limits::BAD_MAX {
                let handle = peer.handle;
                self.barred.insert(peer.node, now + limits::BAD_MS);
                self.put_out(handle);
            }
        }
    }

    fn put_out(&mut self, handle: u64) {
        self.counts.put_out += 1;
        self.hangups.push(handle);
        self.disconnected(handle);
    }

    /// Somebody is put out because of who they are: they hear it, and the connection ends a moment later.
    fn say_over(&mut self, handle: u64, now: u64) {
        self.counts.put_out += 1;
        self.out.push(Send { handle, bytes: Frame::Over.encode(&self.doc).into(), lasting: true });
        self.over_at.push((now + OVER_MS, handle));
        self.disconnected(handle);
    }

    fn heard_moment(&mut self, at: usize, moment: Moment, person: Person, now: u64) {
        let Some(peer) = self.peers.get_mut(at) else { return };
        if moment.count <= peer.last.count {
            return;
        }
        peer.heard = now;
        if moment.typing {
            peer.typed = Some(now);
        }
        if let Some(name) = &moment.name {
            let name: String = name.chars().filter(|c| !c.is_control()).take(limits::NAME_MAX).collect();
            peer.name = Some(name);
        }
        // Whoever knows more says so, and this device looks. (What they say is only a reason to look.)
        let state = self.table.state.unwrap_or(State { people: 0, chain: 0 });
        let theirs = moment.state();
        let knows_lists = theirs.people > state.people || theirs.chain > state.chain;
        if knows_lists || moment.lines >= self.window.next {
            // (What somebody makes up is never there: after a while that is looked for now and then.)
            let at_once = peer.looks.take(1.0, now);
            self.window.all |= knows_lists && at_once;
            self.window.look_at = self.window.look_at.min(now + if at_once { 300 } else { limits::KEY_LOOK_MS });
        }
        if !moment.here.is_empty() && self.mouth.inbox.len() < limits::INBOX_MAX {
            self.mouth.inbox.push_back((person, moment.here.clone()));
        }
        peer.last = moment;
    }

    /// The messages to send now.
    pub fn take_out(&mut self) -> Vec<Send> {
        std::mem::take(&mut self.out)
    }

    /// The places to dial now.
    pub fn take_dials(&mut self) -> Vec<Place> {
        std::mem::take(&mut self.dials).iter().filter_map(|word| Place::read(word)).collect()
    }

    /// The connections to end now.
    pub fn take_hangups(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.hangups)
    }

    // ==== the clock ====

    /// Reads what came, saves, sends, looks at the folder. Call it a few times a second, and at once after a
    /// message or a key.
    pub fn tick(&mut self, now: u64) -> Report {
        let mut changed = self.hear_worker(now);
        self.keep_peers(now);
        let standing = match self.tick_session(&mut changed) {
            // The log is asked for now and then only: that nobody would answer is known sooner.
            Standing::Saved | Standing::Saving if self.host_is_silent(now) => {
                Standing::Offline(String::from("the device the document lies on says nothing"))
            }
            standing @ (Standing::Saved
            | Standing::Saving
            | Standing::Offline(_)
            | Standing::NotSaved(_)
            | Standing::ReadOnly
            | Standing::NeedsNewerApp(_)
            | Standing::WaitsForMembers
            | Standing::NotTaken) => standing,
        };
        self.look(now);
        self.speak(now);
        if let Some(phone) = &self.phone {
            let host = first_heard(self.peers.iter().filter(|p| self.host.as_ref().is_some_and(|h| h.contains(&p.node))));
            if let Some(host) = host.map(|p| p.handle) {
                for (id, question) in phone.take_out() {
                    let bytes = Frame::Question(id, &question).encode(&self.doc);
                    self.out.push(Send { handle: host, bytes: bytes.into(), lasting: true });
                }
            }
        }
        let right = self.me.and_then(|me| self.table.writers.get(&me)).map(|w| w.1);
        let alone = !self.peers.iter().any(|p| p.who.is_some());
        Report { changed, standing, right, alone }
    }

    /// The document lies on another device, and that one is not heard.
    fn host_is_silent(&self, now: u64) -> bool {
        let is_heard = |p: &Peer| p.who.is_some() && now.saturating_sub(p.heard) <= SILENT_MS;
        self.host.as_ref().is_some_and(|host| !self.peers.iter().any(|p| host.contains(&p.node) && is_heard(p)))
    }

    fn tick_session(&mut self, changed: &mut bool) -> Standing {
        if self.session.as_ref().is_some_and(|s| !s.is_to_read_anew()) {
            self.lists = self.table.lists.clone().or_else(|| self.lists.take());
        }
        let who = self.person.map(|me| self.roles.encode(me, self.lists.as_ref()));
        if let Some(who) = who.filter(|who| *who != self.who_saved) {
            if let Err(e) = self.files.save(FILE_WHO, &who) {
                return Standing::NotSaved(e.to_string());
            }
            self.who_saved = who;
        }
        let connected = self.peers.iter().filter(|p| p.who.is_some()).count() as u64;
        let is_guest = matches!(self.me, Some(Writer::Link { .. }));
        let Some(session) = &mut self.session else {
            return Standing::Offline(self.window.unreachable().0);
        };
        session.pace = Pace {
            // A line costs a signature of a few kilobytes that everybody reads: the more write, the fewer lines each.
            line_every: 3_000.max(750 * connected),
            // Guests make none: the device a document lies on takes lines from them and nothing else.
            snapshot_every: if is_guest { u64::MAX / 2 } else { limits::SNAPSHOT_EVERY },
            page: limits::PAGE,
            ..Pace::default()
        };
        let line = session.replica.line();
        let read = self.peers.iter().filter(|p| p.who.is_some() && p.last.count > 0).map(|p| p.last.lines);
        session.floor = read.filter(|read| read.saturating_add(limits::BEHIND) >= line).min();
        let mut links = Links {
            log: &mut LogSide { window: &mut self.window, jobs: &self.jobs },
            rights: &self.roles,
            peers: &mut self.mouth,
            store: &mut StoreSide { shelf: &mut self.shelf, jobs: &self.jobs },
            journal: &mut JournalSide(self.files.as_mut()),
            device: &mut Clock,
        };
        let report = session.tick(&mut links);
        *changed |= report.changed;
        match report.standing {
            // It can be reached, and something is on the way.
            Standing::Offline(_) if self.window.trouble.is_none() && self.me.is_some() => Standing::Saving,
            standing => standing,
        }
    }

    /// The next step to the end: everything goes into the log now. Tick until `Standing::Saved`, then
    /// [`Together::close`].
    pub fn hurry(&mut self) {
        if let Some(session) = &mut self.session {
            session.hurry = true;
        }
    }

    /// The document is closed. What is not in the log yet is on this device and goes there the next time.
    pub fn close(self) {
        drop(self);
    }

    fn hear_worker(&mut self, now: u64) -> bool {
        let mut changed = false;
        // What a guest asked just now is answered with this tick, if the disk is quick.
        let asked = self.peers.iter().any(|p| !p.questions.is_empty() || (p.asked && p.who.is_none()));
        let until = Instant::now() + if asked { ANSWER_WAIT } else { Duration::ZERO };
        loop {
            let news = match self.news.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(news) => news,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    // It ends with the document and not before: something broke. What is written stays on this device.
                    self.window.trouble = Some(String::from("the part of the program that reads and writes the document has stopped"));
                    break;
                }
            };
            match news {
                News::Opened { me, person } => {
                    self.me = Some(me);
                    if self.person != Some(Person(person)) || self.session.is_none() {
                        if let Err(why) = self.begin(Person(person)) {
                            self.window.trouble = Some(why);
                        }
                    }
                    (self.window.all, self.window.look_at) = (true, 0);
                    changed = true;
                }
                News::Table(table) => {
                    self.take_table(table);
                    changed = true;
                }
                News::Keys(keys) => {
                    self.doc = keys.document();
                    self.keys = keys;
                }
                News::Lines { from, lines, more, waits } => {
                    self.counts.passed_over += self.window.take(from, lines, more || waits, &mut self.roles.then);
                    if waits {
                        // The next line waits for a member.
                        self.window.look_at = now + 2_000;
                    }
                }
                News::Old { from, lines } => {
                    if self.window.old.from == from {
                        self.window.old = if lines.is_empty() {
                            Old { from, page: OldPage::Wanted, look_at: now + limits::OLD_AGAIN_MS }
                        } else {
                            let lines = lines.into_iter().map(|line| Window::entry(line, &mut self.roles.then)).collect();
                            Old { from, page: OldPage::Here(lines), look_at: now }
                        };
                    }
                }
                News::Added(added) => {
                    // It is there, or it is not known: only a look from now on tells. (The jobs are done in order.)
                    (self.window.adding, self.window.whole, self.window.look_at) = (false, false, 0);
                    self.window.looking = false;
                    match added {
                        Ok(number) => {
                            self.window.added.insert(number);
                        }
                        // drop: the line can be there all the same, and then its steps are found in it. The window hears why from `News::Trouble`.
                        Err(_) => {}
                    }
                }
                News::Snapshots(names) => {
                    let covers = |name: &String| name.split('-').next().and_then(|n| n.parse::<u64>().ok());
                    self.window.newest = names.iter().filter_map(covers).max().unwrap_or(0);
                    self.shelf.names = Some(names);
                }
                News::Snapshot(name, bytes) => {
                    self.shelf.fetching.remove(&name);
                    // One at a time: they are large.
                    self.shelf.kept.retain(|_, bytes| bytes.is_none());
                    self.shelf.kept.insert(name, bytes);
                }
                News::Others(others) => {
                    let me = self.place.as_ref().map(|p| p.node.clone()).unwrap_or_default();
                    let verified = others.into_iter().filter_map(|here| {
                        let place = Place::read(&here.word).filter(|p| p.node != me)?;
                        Some(Verified { node_id: place.node, ticket: here.word, device: String::new() })
                    });
                    self.beside.listed = verified.collect();
                }
                News::Proof { visit, bytes } => self.take_proof(visit, &bytes),
                News::Checked { visit, who } => match who {
                    Some((by, person, right)) => {
                        if let Some(peer) = self.peers.iter_mut().find(|p| p.visit == visit) {
                            peer.who = Some((by, Person(person), right));
                            peer.heard = now;
                            for (id, bytes) in std::mem::take(&mut peer.early) {
                                peer.questions.insert(id);
                                self.jobs.give(Job::Question { visit, by, device: peer.node, id, bytes, now });
                            }
                            self.dialed.remove(&hex(&peer.node));
                            // The newcomer hears at once who is here.
                            self.said = None;
                            self.names = 0;
                        }
                        self.make_room(by);
                    }
                    None => {
                        if let Some(peer) = self.peers.iter().find(|p| p.visit == visit) {
                            let handle = peer.handle;
                            self.barred.insert(peer.node, now + limits::BAD_MS / 4);
                            self.say_over(handle, now);
                        }
                    }
                },
                News::Answer { visit, id, answer } => {
                    if let Some(peer) = self.peers.iter_mut().find(|p| p.visit == visit) {
                        let handle = peer.handle;
                        peer.questions.remove(&id);
                        let bytes = Frame::Answer(id, &answer.encode()).encode(&self.doc);
                        self.out.push(Send { handle, bytes: bytes.into(), lasting: true });
                    }
                }
                News::Trouble(why) => {
                    if why.is_some() {
                        // It is looked at again in a moment.
                        (self.window.looking, self.window.adding, self.window.whole) = (false, false, false);
                        self.window.look_at = now + 2_000;
                        self.shelf.fetching.clear();
                    }
                    if why.is_none() && self.window.trouble.is_some() {
                        // The device was away: there may be a newer snapshot.
                        self.jobs.give(Job::Snapshots);
                    }
                    self.window.trouble = why;
                }
            }
        }
        changed
    }

    /// A member finds a place also where guests have taken nearly all.
    fn make_room(&mut self, by: Writer) {
        let is_guest = |w: &Writer| matches!(w, Writer::Link { .. });
        let guests = self.peers.iter().filter(|p| p.who.is_some_and(|w| is_guest(&w.0))).count();
        if guests > limits::PEERS_MAX * 3 / 4 && is_guest(&by) {
            // The last one goes who came by the link with the most: so one link leaves room for the others. They come
            // back when there is some.
            let link = |p: &Peer| match p.who {
                Some((Writer::Link { link, .. }, ..)) => Some(link),
                _ => None,
            };
            let mut each: BTreeMap<[u8; 16], usize> = BTreeMap::new();
            self.peers.iter().filter_map(link).for_each(|l| *each.entry(l).or_default() += 1);
            let most = each.into_iter().max_by_key(|(_, count)| *count).map(|(l, _)| l);
            let last = self.peers.iter().rev().find(|p| most.is_some() && link(p) == most).map(|p| p.handle);
            if let Some(handle) = last {
                self.put_out(handle);
            }
        }
    }

    fn is_host(&self, node: &[u8; 32]) -> bool {
        self.host.as_ref().is_some_and(|h| h.contains(node))
    }

    /// The signed lists say something else: whoever may nothing any more is put out, here and now.
    fn take_table(&mut self, table: Table) {
        if table.history != self.table.history {
            // The numbers of the lists that the lines name mean something else now: every line is judged and read again.
            self.roles.then.clear();
            self.window.lines.clear();
            (self.window.first, self.window.next, self.window.whole, self.window.look_at) = (1, 1, false, 0);
            self.window.old = Old::default();
            match &mut self.session {
                Some(session) if table.exchanges != self.table.exchanges => session.read_exchanged(),
                Some(session) => session.read_anew(),
                None => {}
            }
        }
        self.roles.number = table.state.map_or(0, |s| s.chain);
        let before = std::mem::take(&mut self.roles.now);
        self.roles.now = table.writers.values().map(|(person, right)| (Person(*person), role_of(*right))).collect();
        let mut gone = Vec::new();
        for peer in &mut self.peers {
            if let Some((by, person, _)) = peer.who {
                match table.writers.get(&by) {
                    Some((_, right)) => peer.who = Some((by, person, *right)),
                    None => gone.push(peer.handle),
                }
            }
        }
        // Whoever may not write any more: what the log does not have of them goes.
        let writes = |now: &BTreeMap<Person, Role>, who: &Person| now.get(who).is_some_and(|r| *r >= Role::Comment);
        for who in before.keys().filter(|who| writes(&before, who) && !writes(&self.roles.now, who)) {
            if let Some(session) = self.session.as_mut().filter(|_| Some(*who) != self.person) {
                session.put_out(*who);
            }
        }
        self.table = table;
        for handle in gone {
            self.say_over(handle, wall_ms());
        }
    }

    /// Dials those who are there, and lets those go who do not say who they are.
    fn keep_peers(&mut self, now: u64) {
        let late: Vec<u64> = self
            .peers
            .iter()
            .filter(|p| p.who.is_none() && now.saturating_sub(p.since) > limits::STRANGER_MS)
            // A guest whose document is not open yet cannot check who the host is; the connection says it.
            .filter(|p| self.session.is_some() || !self.host.as_ref().is_some_and(|h| h.contains(&p.node)))
            .map(|p| p.handle)
            .collect();
        for handle in late {
            self.put_out(handle);
        }
        for peer in &mut self.peers {
            if let Some(hello) = peer.hello.as_ref().filter(|_| now.saturating_sub(peer.hello_at) >= HELLO_EVERY_MS) {
                self.out.push(Send { handle: peer.handle, bytes: Arc::clone(hello), lasting: true });
                peer.hello_at = now;
            }
        }
        self.barred.retain(|_, until| now < *until);
        let (ended, left) = std::mem::take(&mut self.over_at).into_iter().partition(|(at, _)| now >= *at);
        self.over_at = left;
        self.hangups.extend(Vec::into_iter(ended).map(|(_, handle): (u64, u64)| handle));
        let Some(place) = self.place.clone() else { return };
        if self.me.is_some() && self.table.state.is_some() {
            self.beside.announce(&place, now);
            let alone = !self.peers.iter().any(|p| p.who.is_some());
            if self.window.trouble.is_none() && now.saturating_sub(self.others_at) >= if alone { OTHERS_EVERY_MS / 4 } else { OTHERS_EVERY_MS } {
                self.others_at = now;
                self.jobs.give(Job::Others);
                self.rounds += 1;
                if self.rounds % 60 == 0 {
                    // Which snapshots there are, so that old ones of others are let go, too.
                    self.jobs.give(Job::Snapshots);
                }
            }
        }
        let connected: BTreeSet<String> = self.peers.iter().map(|p| hex(&p.node)).collect();
        let others = self.beside.others(now);
        self.listed_at.retain(|node, _| !connected.contains(node) && others.iter().any(|o| o.node_id == *node));
        for other in others.iter().filter(|o| !connected.contains(&o.node_id)) {
            self.listed_at.entry(other.node_id.clone()).or_insert(now);
        }
        // A guest dials the device the document lies on at once; for the rest the lower id dials.
        let mut plan = plan_dials(&place.node, &others, &connected, &self.dialed, &self.listed_at, now);
        for first in &self.beside.first {
            let due = self.dialed.get(&first.node).is_none_or(|d| now.saturating_sub(d.at) >= 5_000);
            if due && !connected.contains(&first.node) && !plan.iter().any(|p| p.node_id == first.node) {
                plan.push(Verified { node_id: first.node.clone(), ticket: first.word(), device: String::new() });
            }
        }
        let free = limits::PEERS_MAX.saturating_sub(self.peers.len());
        for to in plan.into_iter().take(free) {
            let tries = self.dialed.get(&to.node_id).filter(|d| d.ticket == to.ticket).map_or(0, |d| d.tries + 1);
            self.dialed.insert(to.node_id, Dialed { ticket: to.ticket.clone(), at: now, tries: tries.min(3) });
            self.dials.push(to.ticket);
        }
    }

    fn look(&mut self, now: u64) {
        let alone = !self.peers.iter().any(|p| p.who.is_some());
        let w = &mut self.window;
        if self.me.is_some() && !w.looking && now >= w.look_at {
            // The lists when somebody says that they are other ones, and now and then.
            let all = w.all || now.saturating_sub(w.lists_at) >= if alone { LOOK_ALONE_MS } else { LOOK_WITH_MS };
            (w.looking, w.all) = (true, false);
            if all {
                w.lists_at = now;
            }
            self.jobs.give(Job::Look { from: w.next, all });
            w.look_at = now + if alone { LOOK_ALONE_MS } else { LOOK_WITH_MS };
        }
        if matches!(w.old.page, OldPage::Wanted) && now >= w.old.look_at {
            w.old.page = OldPage::Asked;
            self.jobs.give(Job::Old { from: w.old.from });
        }
    }

    fn seal(&mut self, inner: &Inner) -> Option<Arc<[u8]>> {
        let sealed = self.keys.seal(&self.beside.me, &inner.encode()).ok()?;
        Some(Frame::Sealed(&sealed).encode(&self.doc).into())
    }

    /// One connection for each device, the oldest: two devices may have dialed each other at the same moment. But a program that ended
    /// without a word and began again has left one behind that leads nowhere, for as long as nobody says that it ended.
    fn handles(&self) -> Vec<(u64, Person)> {
        let known = self.peers.iter().filter(|p| p.who.is_some());
        let nodes: BTreeSet<[u8; 32]> = known.clone().map(|p| p.node).collect();
        let leads = nodes.iter().filter_map(|node| first_heard(known.clone().filter(|p| p.node == *node)));
        leads.filter_map(|p| Some((p.handle, p.who?.1))).collect()
    }

    fn speak(&mut self, now: u64) {
        let handles = self.handles();
        for step in std::mem::take(&mut self.mouth.steps) {
            let Some(bytes) = self.seal(&Inner::Step(step)) else { continue };
            self.out.extend(handles.iter().map(|(handle, _)| Send { handle: *handle, bytes: Arc::clone(&bytes), lasting: true }));
        }
        for (actor, ask) in std::mem::take(&mut self.mouth.asks) {
            let Some(bytes) = self.seal(&Inner::Step(ask)) else { continue };
            for (handle, _) in handles.iter().filter(|(_, person)| *person == actor.person) {
                self.out.push(Send { handle: *handle, bytes: Arc::clone(&bytes), lasting: true });
            }
        }
        if handles.is_empty() || now.saturating_sub(self.said_at) < limits::MOMENT_EVERY_MS {
            return;
        }
        let state = self.table.state.unwrap_or(State { people: 0, chain: 0 });
        let mut moment = Moment {
            count: 0,
            lines: self.window.next.saturating_sub(1),
            people: state.people,
            chain: state.chain,
            typing: self.typed_at.is_some_and(|at| now.saturating_sub(at) < TYPING_MS / 2),
            pointer: self.pointer,
            view: self.view.map(|v| (v.from, v.to)),
            name: None,
            here: Vec::new(),
        };
        let new = self.mouth.here.is_some() || self.said.as_ref() != Some(&moment);
        if !new && now.saturating_sub(self.said_at) < MOMENT_IDLE_MS {
            return;
        }
        self.said = Some(moment.clone());
        // Up also when the program starts again: the clock is part of it.
        self.count = now.max(self.count + 1);
        moment.count = self.count;
        moment.here = self.mouth.here.take().unwrap_or_default();
        let is_quiet = now.saturating_sub(self.said_at) >= MOMENT_IDLE_MS / 2;
        self.said_at = now;
        self.names += 1;
        if is_quiet || self.names % NAME_EVERY == 1 || self.names < 5 {
            moment.name = Some(self.name.clone());
        }
        if let Some(bytes) = self.seal(&Inner::Moment(moment)) {
            self.out.extend(handles.iter().map(|(handle, _)| Send { handle: *handle, bytes: Arc::clone(&bytes), lasting: false }));
        }
    }
}

impl Drop for Together {
    fn drop(&mut self) {
        if let Some(phone) = &self.phone {
            phone.close();
        }
        if self.place.is_some() {
            self.jobs.give(Job::Gone(self.beside.me));
        }
        self.jobs.give(Job::Stop);
    }
}

/// The first of `peers` that was not heard much earlier than another one of them.
fn first_heard<'a>(mut peers: impl Iterator<Item = &'a Peer> + Clone) -> Option<&'a Peer> {
    let last = peers.clone().map(|p| p.heard).max()?;
    peers.find(|p| last.saturating_sub(p.heard) <= LATER_MS)
}

fn key_of(node: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if node.len() != 64 {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(node.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
#[path = "together_test.rs"]
mod together_test;
