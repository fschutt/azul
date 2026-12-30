//! A document that is open on a device: reads the log, tells the peers, saves, adds lines, makes
//! snapshots. It has no thread and no clock of its own: an app calls [`Session::tick`] from a thread, a few
//! times a second while somebody types and every few seconds else.
//!
//! The order within a tick is what makes a crash harmless. Steps are in the journal before anybody hears of
//! them; the log is read to its end before a line is added; a snapshot is stored before the line that names
//! it. Whatever is missing after a crash is done again, and what is there twice counts once.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::{
    hash::{hash_role, Digest, HashRole},
    AlgId,
};

use crate::{
    gate::{youngest_floor, Entry, Rights, Stop},
    id::{Id, Person},
    model::{read, Node},
    op::{Line, Owner, LEVEL},
    presence::{Message, Roster, Spot},
    replica::{Origin, Own, Replica},
    state::{Role, State},
    wire::MAX_N,
};

/// How often a session writes, and how long it waits. Times are milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// How long own steps wait for more before a line is added. A line costs a signature of a few
    /// kilobytes, so one for each letter would be mostly signatures; the peers get the letters at once.
    pub line_every: u64,
    /// A snapshot is made after so many lines.
    pub snapshot_every: u64,
    /// How long removed text and older values are kept for devices that were away. A device that comes back
    /// later merges too, by what stands around its steps instead of by ids. The last [`HISTORY`](crate::HISTORY) lines stay longer, however old they are.
    pub keep: u64,
    /// How long a peer's steps show that do not come in the log.
    pub patience: u64,
    /// Lines read at once. Who is behind by more goes on from a snapshot.
    pub page: usize,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { line_every: 3_000, snapshot_every: 400, keep: 45 * 86_400_000, patience: 60_000, page: 256 }
    }
}

/// How often a session says that it is still here.
const HERE_EVERY: u64 = 4_000;
/// The own steps are sent again to those who miss some at most so often.
const ANSWER_EVERY: u64 = 1_000;
/// After so long without an answer the log counts as gone.
const LOG_GONE_AFTER: u64 = 10_000;
/// Own steps that somebody else's need wait no longer than this for more, or a third of what others wait.
const NEEDED_AFTER: u64 = 2_000;
/// Snapshots that stay in the store.
const SNAPSHOTS: usize = 3;
/// Peers' messages taken in one tick.
const MESSAGES: usize = 2_000;

/// Something outside did not work; the next tick tries again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkError(pub String);

/// What became of the lines a device added, as far as they were read back.
#[must_use]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Added {
    /// They count, or they are on their way.
    #[default]
    Counts,
    /// One is in the log and says nothing to anybody. Example: it names an entry of the list of members that did not arrive in the folder, and a colleague
    /// who waited for it has ended the wait.
    SaysNothing,
}

/// How often lines of this device turned out not to count. The first time their steps are written once more. The second time they stay on this device:
/// whatever keeps them from counting, a third line would only fill the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lost {
    Never,
    Once,
    Twice,
}

/// Why the log is read again from its first line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anew {
    /// The list of members has another history.
    Lists,
    /// Somebody else's line lies at the place of one that was read here.
    Lines,
}

impl Lost {
    fn once_more(self) -> Lost {
        match self {
            Lost::Never => Lost::Once,
            Lost::Once | Lost::Twice => Lost::Twice,
        }
    }
}

/// The document's log in its space.
pub trait Log {
    /// The lines from the number `from` on, at most `most`, in order, each signature checked. While it is not
    /// known whether a line that was added is there, this is an error: steps that are in the log and are not known
    /// to be would be done a second time.
    ///
    /// # Errors
    ///
    /// The log cannot be read now.
    fn read(&mut self, from: u64, most: usize) -> Result<Vec<Entry>, LinkError>;
    /// Adds a line behind the last one, signed by this device with the rights it knows of now.
    ///
    /// # Errors
    ///
    /// It was not added, or it is not known whether it was.
    fn add(&mut self, line: &[u8]) -> Result<(), LinkError>;
    /// What became of the lines this device added, since the last question.
    fn added(&mut self) -> Added;
    /// Whether so many lines are missing from `from` on that a snapshot is quicker, where the log knows that
    /// without reading them. (A session also goes on from one when a page is full.)
    fn is_far(&mut self, from: u64) -> bool {
        let _ = from;
        false
    }
    /// Lines far back, from the number `from` on, for [`Session::basis`]: at least one, and at most `most`. They are read beside the newest ones, slowly.
    ///
    /// # Errors
    ///
    /// They are not here yet, or cannot be read. The session asks again.
    fn read_old(&mut self, from: u64, most: usize) -> Result<Vec<Entry>, LinkError> {
        self.read(from, most)
    }
}

/// What the document on the screen goes back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    /// The log: this device has read all of it, or as much as it needed to compare the copy that it began with.
    Log,
    /// The copy of somebody, which nobody has compared here yet. Example: Ben opens a long document for the first time, while all others are away. His device
    /// takes the newest copy, which Cleo made, and the text on the screen is what Cleo says it is. A window says so. Then the device reads the log piece by
    /// piece. If the log says something else, the text on the screen becomes that of the log ([`Session::take_reread`]), and the copy is called false.
    ///
    /// `read` of the `lines` that the document has here were read to compare it. (The copy ends at one of the last of them: it can be compared before all are read.)
    Copy { by: Person, read: u64, lines: u64 },
}

/// The sealed connections to the others who have the document open. Messages may be lost, doubled or late.
pub trait Peers {
    fn send(&mut self, message: &[u8]);
    /// The next message and who sent it, as the connection proves it.
    fn next(&mut self) -> Option<(Person, Vec<u8>)>;
}

/// The snapshots, sealed files of the same space.
pub trait Store {
    /// # Errors
    ///
    /// The space cannot be reached.
    fn list(&mut self) -> Result<Vec<String>, LinkError>;
    /// # Errors
    ///
    /// The space cannot be reached.
    fn get(&mut self, name: &str) -> Result<Option<Vec<u8>>, LinkError>;
    /// # Errors
    ///
    /// It is not stored.
    fn put(&mut self, name: &str, bytes: &[u8]) -> Result<(), LinkError>;
    /// # Errors
    ///
    /// It is still there.
    fn remove(&mut self, name: &str) -> Result<(), LinkError>;
}

/// The device's own copy: two files, each replaced whole or not at all.
pub trait Journal {
    /// The state and the steps.
    ///
    /// # Errors
    ///
    /// They cannot be read (a file that is not there is `None`).
    fn load(&mut self) -> Result<(Option<Vec<u8>>, Option<Vec<u8>>), LinkError>;
    /// # Errors
    ///
    /// The old one is still there.
    fn save_state(&mut self, bytes: &[u8]) -> Result<(), LinkError>;
    /// # Errors
    ///
    /// The old ones are still there.
    fn save_steps(&mut self, bytes: &[u8]) -> Result<(), LinkError>;
}

pub trait Device {
    /// Milliseconds since 1970.
    fn now(&self) -> u64;
    /// Random bits.
    fn random(&mut self) -> u64;
}

/// Everything outside.
pub struct Links<'a> {
    pub log: &'a mut dyn Log,
    pub rights: &'a dyn Rights,
    pub peers: &'a mut dyn Peers,
    pub store: &'a mut dyn Store,
    pub journal: &'a mut dyn Journal,
    pub device: &'a mut dyn Device,
}

/// Where the document stands, for its row in the sidebar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Everything is in the log.
    Saved,
    /// Own steps are on their way.
    Saving,
    /// The log cannot be reached; steps are kept on the device.
    Offline(String),
    /// The device cannot save its own copy: nothing is sent.
    NotSaved(String),
    /// The person may read only. Steps made before that was known stay on this device.
    ReadOnly,
    /// The document needs a newer version of the app.
    NeedsNewerApp(u16),
    /// The list of members is not there yet up to where the log is.
    WaitsForMembers,
    /// The others do not count what this person wrote, and it was written twice. It stays on this device and is written again when the document is opened the
    /// next time.
    NotTaken,
}

/// What a tick did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The document or somebody's cursor changed: draw again.
    pub changed: bool,
    pub standing: Standing,
}

pub struct Session {
    pub replica: Replica,
    pub roster: Roster,
    /// Where the person is, sent to the others.
    pub spot: Spot,
    pub pace: Pace,
    person: Person,
    count: u64,
    said: Option<(u64, Spot)>,
    saved_steps: Vec<u8>,
    marked: u64,
    waiting_since: Option<u64>,
    /// Since when the log can be read.
    log_since: Option<u64>,
    /// Since when it cannot.
    log_gone: Option<u64>,
    /// When somebody was last sent the own steps again.
    answered: u64,
    /// Somebody misses the own steps from this id on.
    asked: Option<u64>,
    /// Somebody else's steps need own ones that are not in the log.
    needed: bool,
    /// Whose steps go when the log is read next.
    leaving: BTreeSet<Person>,
    /// Snapshots that were looked at and are none that counts.
    vain: BTreeSet<(u64, Digest)>,
    /// The snapshots that lines named, as far as they were read: the last ones.
    named: Vec<(u64, Digest)>,
    /// The log is to be read again: the lines count by another list, or the snapshot this copy goes back to was rejected.
    start_over: bool,
    /// Then it begins with its first line. A snapshot was made by whoever read the lines with the list of before.
    from_first: bool,
    anew_for: Anew,
    /// How far the log is read again, and the snapshot that began with: it may take many ticks until all lines are here.
    anew: Option<(State, Option<Origin>)>,
    /// The document there at the last line this copy had read, and why it does not go on for now.
    anew_there: Option<Node>,
    anew_stop: Option<Stop>,
    /// The snapshots that lines name and that are not what the log says, as it is read now.
    anew_differs: Vec<Digest>,
    reread: Option<Reread>,
    /// The snapshot that this copy goes back to, and how far the log was read to compare it.
    comparing: Option<(Digest, State)>,
    /// The person's lines are refused with these rights: no line is added before there are new ones.
    barred: Option<u64>,
    rejects: Vec<Digest>,
    /// Lines that said nothing from the beginning ([`Added::SaysNothing`]), since a line of this device counted.
    said_nothing: Lost,
    /// Lines that counted, and do not by the list of members of now, since the document was opened.
    taken_away: Lost,
    /// Lines whose places somebody else's lines have now, since everything of this device was in the log.
    exchanged: Lost,
    /// The last line when the log was read from its beginning to its end because somebody's copy was another one than this ([`Session::is_compared`]).
    compared: Option<u64>,
    /// The first own step in the line that was added last.
    tried: Option<Id>,
    /// Own steps go into the log at the next tick, whatever their age (the document is closed).
    pub hurry: bool,
    /// The last line that all who are connected have read, if somebody says it: then nobody waits for the log to
    /// show what others type. `None`: the own last line.
    pub floor: Option<u64>,
}

fn snapshot_name(covers: u64, digest: &Digest) -> String {
    let hex: String = digest.bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{covers:012}-{}-{hex}", digest.alg.0)
}

fn read_name(name: &str) -> Option<(u64, Digest)> {
    let mut parts = name.split('-');
    let covers = parts.next()?.parse::<u64>().ok().filter(|covers| *covers <= MAX_N)?;
    let alg = AlgId(parts.next()?.parse().ok()?);
    let hex = parts.next()?;
    let bytes = (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok());
    let digest = Digest { alg, bytes: bytes.collect::<Option<Vec<u8>>>()? };
    (parts.next().is_none() && digest.well_formed()).then_some((covers, digest))
}

/// The document when its log was read once more from the beginning, because the lines count by another list now.
#[derive(Clone, Debug, PartialEq)]
pub struct Reread {
    /// As it was at the last line this copy had read.
    pub was: Node,
    /// What that went back to. A copy: then what is not there any more can be text that only the maker of the copy put there.
    pub basis: Basis,
    /// As it is at that line now, or at the end of the log when that line is not there any more.
    pub is: Node,
}

impl Session {
    /// Opens the document as the device has it. The first tick reads the rest.
    ///
    /// # Errors
    ///
    /// The journal cannot be read. (A journal of a newer version, or a damaged one, is no reason to begin
    /// without it: the person's last steps may be in it.)
    pub fn open(person: Person, links: &mut Links<'_>) -> Result<Session, LinkError> {
        let (state, steps) = links.journal.load()?;
        let seed = links.device.random();
        let replica = Replica::open(person, seed, state.as_deref(), steps.as_deref(), links.rights)
            .map_err(|bad| LinkError(format!("the device's copy of the document does not read: {bad:?}")))?;
        Ok(Session {
            replica,
            roster: Roster::default(),
            spot: Spot::Nowhere,
            pace: Pace::default(),
            person,
            count: 0,
            said: None,
            saved_steps: Vec::new(),
            marked: 0,
            waiting_since: None,
            log_since: None,
            log_gone: None,
            answered: 0,
            asked: None,
            needed: false,
            leaving: BTreeSet::new(),
            vain: BTreeSet::new(),
            named: Vec::new(),
            start_over: false,
            from_first: false,
            anew_for: Anew::Lists,
            anew: None,
            anew_there: None,
            anew_stop: None,
            anew_differs: Vec::new(),
            reread: None,
            comparing: None,
            barred: None,
            rejects: Vec::new(),
            said_nothing: Lost::Never,
            taken_away: Lost::Never,
            exchanged: Lost::Never,
            compared: None,
            tried: None,
            hurry: false,
            floor: None,
        })
    }

    /// Somebody may not write any more: what they sent and the log does not have goes from the screen with the next
    /// tick that reaches the log, and not when it has not come for long enough.
    pub fn put_out(&mut self, person: Person) {
        self.roster.forget(person);
        self.leaving.insert(person);
    }

    /// The members' list is another one than the lines were read with: the log is read again from its beginning.
    pub fn read_anew(&mut self) {
        (self.start_over, self.anew, self.anew_there, self.anew_stop) = (true, None, None, None);
        (self.from_first, self.anew_for) = (true, Anew::Lists);
        self.vain.clear();
        self.barred = None;
    }

    /// Another line lies at a place that was read here: the log is read again from its beginning, as with [`Session::read_anew`].
    ///
    /// Example: Anna and Ben type in a folder that a program copies between their computers, both without a network. Both have written the line 5, and when
    /// the folders come together the file of Ben stays. Anna's device takes over what Ben wrote, and writes Anna's words into a new line. It does so each
    /// time that this happens, because each time all of Anna's words were in the log before.
    pub fn read_exchanged(&mut self) {
        self.read_anew();
        self.anew_for = Anew::Lines;
    }

    /// Whether the log is still to be read again.
    #[must_use]
    pub fn is_to_read_anew(&self) -> bool {
        self.start_over
    }

    /// What the document was before the log was read once more, when it is another one now: whoever shows it says so, once.
    pub fn take_reread(&mut self) -> Option<Reread> {
        self.reread.take()
    }

    /// What the document on the screen goes back to.
    #[must_use]
    pub fn basis(&self) -> Basis {
        self.replica.origin().map_or(Basis::Log, |origin| {
            let begun = self.comparing.as_ref().filter(|(of, _)| *of == origin.digest);
            Basis::Copy { by: origin.by, read: begun.map_or(0, |(_, state)| state.line), lines: self.replica.line() }
        })
    }

    /// Compares the snapshot that this copy goes back to with the log, some lines at a time. Whoever wrote a line signed it, but what a snapshot says of all
    /// lines before it is only the word of the one who made it.
    fn compare_origin(&mut self, links: &mut Links<'_>) {
        let Some(digest) = self.replica.origin().map(|origin| origin.digest.clone()) else {
            self.comparing = None;
            return;
        };
        let begun = self.comparing.take().filter(|(of, _)| *of == digest);
        let mut state = begun.map_or_else(State::new, |(_, state)| state);
        // drop: what is not here yet is asked for again with the next tick
        let page = links.log.read_old(state.line + 1, self.pace.page).unwrap_or_default();
        for entry in &page {
            if matches!(Line::decode(&entry.body), Ok(Line::Mark { covers, digest: named, .. }) if covers == state.line && named == digest) {
                if state.digest() == digest {
                    self.compared = Some(self.compared.map_or(state.line, |compared| compared.max(state.line)));
                    self.replica.is_as_the_log_says();
                } else {
                    self.read_exchanged();
                }
                return;
            }
            match state.fold(entry, links.rights) {
                Ok(_) => {}
                // A line that cannot be judged yet, because the list of members is on its way: it goes on from there.
                Err(Stop::Members(_) | Stop::Order) => break,
                // Whoever knows this level makes snapshots that this program cannot open. So this one is not what the log says.
                Err(Stop::Newer(_)) => {
                    self.read_exchanged();
                    return;
                }
            }
        }
        self.comparing = Some((digest, state));
    }

    /// Saves what the device's own copy does not have yet.
    ///
    /// # Errors
    ///
    /// The journal takes it not.
    pub fn keep(&mut self, journal: &mut dyn Journal) -> Result<(), LinkError> {
        if self.replica.wants_state_saved() {
            journal.save_state(&self.replica.saved_state())?;
            self.replica.state_saved();
        }
        let steps = self.replica.saved_steps();
        if steps != self.saved_steps {
            journal.save_steps(&steps)?;
            self.saved_steps = steps;
        }
        Ok(())
    }

    /// Reads, saves and sends what there is.
    pub fn tick(&mut self, links: &mut Links<'_>) -> Report {
        let now = links.device.now();
        self.replica.reseed(links.device.random());
        self.replica.set_now(now);
        let mut changed = self.roster.tidy(now);
        let (latest, role) = {
            let latest = links.rights.latest();
            (latest, links.rights.role(self.person, latest).unwrap_or(Role::None))
        };
        self.replica.set_role(role);

        // A manager raised the document to a level that nobody had released. Now there is a program for it, or this is one: the log is read again, and the line
        // counts this time.
        let known = LEVEL.max(links.rights.released_level());
        if !self.start_over && self.replica.settled().unjudged.is_some_and(|level| level <= known) {
            self.read_anew();
        }
        // (Not the end of the log first when it is to be read again: a log that comes in pieces is asked for one place at a time.)
        let mut read = if self.start_over { Ok(()) } else { self.read_log(links, &mut changed) };
        if self.start_over && read.is_ok() {
            let stop = self.anew_stop;
            read = self.read_again(links);
            // Until all lines are read again the document stays as it is. Example: a line needs a newer program. The reading waits before it until the person
            // updates, perhaps for days, and a window that compared the whole document at each tick would be busy all that time.
            changed |= !self.start_over || self.anew_stop != stop;
        }
        if read.is_ok() && links.log.added() == Added::SaysNothing && self.tried.is_some() && self.tried == self.replica.first_waiting() {
            self.said_nothing = self.said_nothing.once_more();
        }
        if read.is_ok() && self.replica.stopped().is_none() {
            changed |= self.replica.caught_up();
        }
        changed |= self.hear(links, now);
        self.replica.set_floor(self.floor);
        // Steps of peers that do not come in the log go, once the log was reachable for long enough.
        // (While an own line is on its way the log cannot be read for a moment. That is no log that is gone.)
        if read.is_ok() {
            (self.log_since, self.log_gone) = (Some(self.log_since.unwrap_or(now)), None);
        } else if now.saturating_sub(*self.log_gone.get_or_insert(now)) > LOG_GONE_AFTER {
            self.log_since = None;
        }
        // (Only when it could be read now. While an own line is on its way what it has would be done again.)
        if read.is_ok() {
            for person in std::mem::take(&mut self.leaving) {
                changed |= self.replica.forget_live_of(Some(person));
            }
            if let (Some(came), Some(log)) = (self.replica.oldest_live(), self.log_since) {
                if now.saturating_sub(came.max(log)) > self.pace.patience {
                    changed |= self.replica.forget_live();
                }
            }
        }
        let standing = match self.keep(&mut *links.journal) {
            Err(why) => Standing::NotSaved(why.0),
            Ok(()) => {
                self.tell(links, now, role);
                match read {
                    Err(why) => Standing::Offline(why.0),
                    Ok(()) => self.add(links, now, latest, role),
                }
            }
        };
        // Only while nothing else is to be done. (Whoever may only read, or whose lines the others do not count, has the same copy on the screen, and
        // nobody else compares it for them.)
        let is_idle = match standing {
            Standing::Saved | Standing::ReadOnly | Standing::NotTaken => true,
            Standing::Saving | Standing::Offline(_) | Standing::NotSaved(_) | Standing::NeedsNewerApp(_) | Standing::WaitsForMembers => false,
        };
        if is_idle && !self.start_over {
            self.compare_origin(links);
        }
        Report { changed, standing }
    }

    fn read_log(&mut self, links: &mut Links<'_>, changed: &mut bool) -> Result<(), LinkError> {
        if matches!(self.replica.stopped(), Some(Stop::Newer(_))) {
            return Ok(());
        }
        let most = self.pace.page;
        if links.log.is_far(self.replica.line() + 1) {
            *changed |= self.from_snapshot(links)?;
        }
        let mut page = links.log.read(self.replica.line() + 1, most)?;
        if page.len() == most {
            // Far behind: a snapshot is quicker than all those lines.
            if self.from_snapshot(links)? {
                *changed = true;
                page = links.log.read(self.replica.line() + 1, most)?;
            }
        }
        loop {
            let full = page.len() == most;
            self.replica.set_ahead(&page);
            for entry in page {
                let heard = match self.replica.fold(&entry, links.rights) {
                    Ok(heard) => heard,
                    Err(Stop::Order) => return Err(LinkError("the log left a line out".to_string())),
                    Err(_) => return Ok(()),
                };
                *changed |= heard.changed;
                if heard.mark {
                    self.marked = entry.number;
                    if let Ok(Line::Mark { covers, digest, .. }) = Line::decode(&entry.body) {
                        self.named.push((covers, digest));
                        let old = self.named.len().saturating_sub(SNAPSHOTS);
                        self.named.drain(..old);
                    }
                }
                if heard.not_allowed {
                    self.barred = Some(entry.rights);
                }
                if let Some(digest) = heard.differs {
                    if self.is_compared(entry.number) {
                        self.rejects.push(digest);
                    } else {
                        self.read_exchanged();
                    }
                }
                if let Some(digest) = heard.rejected {
                    let is_same_here = !self.rejects.contains(&digest) && self.named.iter().any(|(_, named)| *named == digest);
                    self.rejects.retain(|d| *d != digest);
                    self.start_over |= self.replica.origin().is_some_and(|origin| origin.digest == digest);
                    if is_same_here && !self.is_compared(entry.number) {
                        self.read_exchanged();
                    }
                }
            }
            if !full {
                return Ok(());
            }
            page = links.log.read(self.replica.line() + 1, most)?;
        }
    }

    /// Whether this copy was compared with the log itself not long before `line`. Somebody else's snapshot is another document than this copy, or somebody
    /// says so of one that is the same. Either the others are wrong or this copy is, and only the log can say it: a file in it can have been damaged or
    /// exchanged after this device had read it.
    ///
    /// Example: Ben's computer has read the line 7, and then the disk damages this line. Cleo opens the document for the first time and does not see the
    /// line. Without this Ben's and Cleo's computers would call each other's snapshots false for ever. Now Ben's computer reads the log again, comes to the
    /// same as Cleo's, and whoever wrote the line writes it once more.
    ///
    /// It is not done for each snapshot: with false ones somebody could let everybody read the whole log all the time.
    fn is_compared(&self, line: u64) -> bool {
        self.compared.is_some_and(|compared| line <= compared.saturating_add(self.pace.snapshot_every))
    }

    fn from_snapshot(&mut self, links: &mut Links<'_>) -> Result<bool, LinkError> {
        // Who passed a raise over signs no snapshot, and those of a newer program do not open here: one that does would be a false one.
        if self.replica.settled().unjudged.is_some() {
            return Ok(false);
        }
        let after = self.replica.line() + self.pace.page as u64 / 2;
        // (One that was looked at in vain is not looked at again: the lines are read then.)
        let is_new = |n: &(u64, Digest)| n.0 > after && !self.vain.contains(n);
        if !links.store.list()?.iter().filter_map(|n| read_name(n)).any(|n| is_new(&n)) {
            return Ok(false);
        }
        Ok(match self.snapshot_after(links, after)? {
            Some((state, origin)) => self.replica.adopt(state, origin),
            None => false,
        })
    }

    /// The snapshot this copy goes back to is not what the log says, or the lines count by another list: the lines are read again, from another
    /// snapshot or from the first one. The own steps are done again on what comes out.
    ///
    /// Example: a line of Ben counts no more by the list of now. The snapshots that were made before have his text. This device reads all lines, finds
    /// that these snapshots say something else, and writes so into the log. Whoever opens the document after that does not take them.
    fn read_again(&mut self, links: &mut Links<'_>) -> Result<(), LinkError> {
        let (mut state, origin) = match self.anew.take() {
            Some(begun) => begun,
            None => {
                self.anew_there = None;
                self.anew_differs.clear();
                match if self.from_first { None } else { self.snapshot_after(links, 0)? } {
                    Some((state, origin)) => (state, Some(origin)),
                    None => (State::new(), None),
                }
            }
        };
        self.anew_stop = None;
        let line = self.replica.line();
        if state.line == line {
            self.anew_there = Some(read(&state, Owner::Root));
        }
        loop {
            let page = match links.log.read(state.line + 1, self.pace.page) {
                Ok(page) => page,
                Err(why) => {
                    self.anew = Some((state, origin));
                    return Err(why);
                }
            };
            for entry in &page {
                match state.fold(entry, links.rights) {
                    Ok(folded) => {
                        self.anew_differs.extend(folded.differs);
                        if let (Ok(Line::Reject { digest }), None) = (Line::decode(&entry.body), folded.why) {
                            // Somebody has said so.
                            self.anew_differs.retain(|differs| *differs != digest);
                        }
                        if state.line == line {
                            self.anew_there = Some(read(&state, Owner::Root));
                        }
                    }
                    Err(Stop::Order) => return Err(LinkError("the log left a line out".to_string())),
                    // It goes on from here when the list of members or the program is a newer one.
                    Err(stop @ (Stop::Newer(_) | Stop::Members(_))) => {
                        self.anew_stop = Some(stop);
                        if matches!(stop, Stop::Newer(_)) {
                            self.replica.stop(stop);
                        }
                        self.anew = Some((state, origin));
                        return Ok(());
                    }
                }
            }
            if page.len() < self.pace.page {
                break;
            }
        }
        // What this copy said of other snapshots it said as a wrong one. (Of those that are gone from the store nothing is said: nobody opens them.)
        let there: BTreeSet<Digest> = links.store.list()?.iter().filter_map(|name| read_name(name)).map(|(_, digest)| digest).collect();
        self.rejects = std::mem::take(&mut self.anew_differs);
        self.rejects.retain(|digest| there.contains(digest));
        if self.from_first {
            self.compared = Some(state.line);
        }
        (self.start_over, self.from_first) = (false, false);
        let was = read(self.replica.settled(), Owner::Root);
        let is = self.anew_there.take().unwrap_or_else(|| read(&state, Owner::Root));
        if !was.same(&is) {
            // (When nobody asked for the last one yet, that is the one that somebody saw.)
            let (was, basis) = self.reread.take().map_or_else(|| (was, self.basis()), |before| (before.was, before.basis));
            self.reread = Some(Reread { was, basis, is });
        }
        match self.replica.start_from(state, origin) {
            Own::Stand => {}
            Own::DoneAgain => match self.anew_for {
                Anew::Lists => self.taken_away = self.taken_away.once_more(),
                Anew::Lines => self.exchanged = self.exchanged.once_more(),
            },
        }
        Ok(())
    }

    /// The newest snapshot after the line `after` that can be believed. The line right behind what it covers
    /// names it: then everybody who read the log has compared it with their own state. Who signed that line
    /// may write, then and now, and nobody who may write has rejected it.
    ///
    /// The lines are looked at first, and a file is opened only when they name it. Example: somebody who may write into the folder of the space, and not
    /// into this document, puts a file there that is called like a snapshot. No line names it, so its bytes are never read.
    fn snapshot_after(&mut self, links: &mut Links<'_>, after: u64) -> Result<Option<(State, Origin)>, LinkError> {
        let mut names: Vec<(u64, Digest)> = links.store.list()?.iter().filter_map(|n| read_name(n)).collect();
        names.retain(|n| n.0 > after && !self.vain.contains(n));
        names.sort_unstable();
        // What the lines from `heard_from` to the end say of snapshots. Older names go further back in the log, and no line is read two times: with a
        // thousand files that no line names, too, it is the log once.
        let mut heard_from = u64::MAX;
        let mut named: BTreeMap<(u64, Digest), Person> = BTreeMap::new();
        let mut rejected: BTreeSet<Digest> = BTreeSet::new();
        while let Some((covers, digest)) = names.pop() {
            let mut from = covers + 1;
            while from < heard_from {
                let most = usize::try_from(heard_from - from).unwrap_or(usize::MAX).min(self.pace.page);
                let page = links.log.read(from, most)?;
                for entry in &page {
                    let edits = |at| links.rights.role(entry.by, at).is_some_and(|r| r >= Role::Edit);
                    if !(edits(entry.rights) && edits(links.rights.latest())) {
                        continue;
                    }
                    match Line::decode(&entry.body) {
                        Ok(Line::Mark { covers, digest, .. }) if entry.number == covers + 1 => {
                            named.insert((covers, digest), entry.by);
                        }
                        Ok(Line::Reject { digest }) => {
                            rejected.insert(digest);
                        }
                        _ => {}
                    }
                }
                from += page.len() as u64;
                if page.len() < most {
                    break;
                }
            }
            heard_from = heard_from.min(covers + 1);
            let name = (covers, digest);
            if let Some(by) = named.get(&name).filter(|_| !rejected.contains(&name.1)) {
                let bytes = links.store.get(&snapshot_name(covers, &name.1))?;
                let bytes = bytes.filter(|bytes| hash_role(HashRole::Content, bytes) == name.1);
                let state = bytes.and_then(|bytes| State::decode(&bytes).ok()).filter(|state| state.line == covers && state.unjudged.is_none());
                if let Some(state) = state {
                    return Ok(Some((state, Origin { digest: name.1, by: *by })));
                }
            }
            self.vain.insert(name);
        }
        Ok(None)
    }

    fn hear(&mut self, links: &mut Links<'_>, now: u64) -> bool {
        let mut changed = false;
        for _ in 0..MESSAGES {
            let Some((from, bytes)) = links.peers.next() else { break };
            let role = links.rights.role(from, links.rights.latest()).unwrap_or(Role::None);
            match Message::decode(&bytes) {
                Ok(Message::Change(change)) if change.actor.person == from && role >= Role::Comment => {
                    self.needed |= self.replica.needs_mine(&change);
                    changed |= self.replica.hear(change, role);
                }
                Ok(Message::Here { actor, count, next, spot }) if actor.person == from && role >= Role::View => {
                    if actor != self.replica.me() {
                        self.roster.heard(actor, count, spot, now);
                        changed = true;
                        let have = self.replica.heard_to(actor);
                        if have < next && role >= Role::Comment {
                            links.peers.send(&Message::Ask { actor, from: have }.encode());
                        }
                    }
                }
                Ok(Message::Ask { actor, from }) if actor == self.replica.me() && role >= Role::View => {
                    self.asked = Some(self.asked.map_or(from, |a| a.min(from)));
                }
                _ => {}
            }
        }
        changed
    }

    /// Whether lines with the own steps were in the log two times and did not count: the steps stay on this device ([`Standing::NotTaken`]).
    fn is_not_taken(&self) -> bool {
        [self.said_nothing, self.taken_away, self.exchanged].contains(&Lost::Twice)
    }

    fn tell(&mut self, links: &mut Links<'_>, now: u64, role: Role) {
        // The others show a step that they are told of, because its line comes a moment later. These steps have no such line. Example: the line with Ben's
        // word does not count any more. The word stays on Ben's screen, and the others see the document as the log has it.
        let role = if self.is_not_taken() { role.min(Role::View) } else { role };
        // One answer for all who asked, now and then. (Here and not where the question comes in: an answer
        // has only steps that are in the journal, because the others build on them.)
        if now.saturating_sub(self.answered) >= ANSWER_EVERY {
            if let Some(from) = self.asked.take().filter(|_| role >= Role::Comment) {
                self.answered = now;
                for change in self.replica.steps_from(from) {
                    links.peers.send(&Message::Change(change).encode());
                }
            }
        }
        if role >= Role::Comment {
            for change in self.replica.tell() {
                links.peers.send(&Message::Change(change).encode());
            }
        }
        let due = match &self.said {
            None => true,
            Some((at, spot)) => *spot != self.spot || now.saturating_sub(*at) >= HERE_EVERY,
        };
        if due {
            // Up with every message, and the clock is part of it: a session that is opened again goes on.
            self.count = now.max(self.count + 1);
            let actor = self.replica.me();
            let next = if role >= Role::Comment { self.replica.heard_to(actor) } else { 0 };
            let count = self.count;
            links.peers.send(&Message::Here { actor, count, next, spot: self.spot.clone() }.encode());
            self.said = Some((now, self.spot.clone()));
        }
    }

    fn add(&mut self, links: &mut Links<'_>, now: u64, latest: u64, role: Role) -> Standing {
        // (A log that is read once more says itself where it stopped.)
        match self.anew_stop.filter(|_| self.start_over).or(self.replica.stopped()) {
            Some(Stop::Newer(level)) => return Standing::NeedsNewerApp(level),
            Some(Stop::Members(_)) => return Standing::WaitsForMembers,
            Some(Stop::Order) | None => {}
        }
        if role < Role::Comment || self.barred.is_some_and(|b| b >= latest) {
            return Standing::ReadOnly;
        }
        self.barred = None;
        if self.replica.is_saved() {
            self.waiting_since = None;
            (self.hurry, self.needed) = (false, false);
            (self.said_nothing, self.exchanged) = (Lost::Never, Lost::Never);
            if self.taken_away == Lost::Twice {
                self.taken_away = Lost::Once;
            }
            return match self.snapshot(links, now, role) {
                Ok(()) => Standing::Saved,
                Err(why) => Standing::Offline(why.0),
            };
        }
        if self.is_not_taken() {
            return Standing::NotTaken;
        }
        let since = *self.waiting_since.get_or_insert(now);
        // Whoever goes on behind these steps cannot add theirs before these are in the log.
        let every = self.pace.line_every;
        let wait = if self.needed { every.min(NEEDED_AFTER.max(every / 3)) } else { every };
        if self.hurry || now.saturating_sub(since) >= wait || self.replica.waiting_bytes() > 16_000 {
            self.needed = false;
            if let Some(line) = self.replica.line_to_add() {
                (self.waiting_since, self.tried) = (Some(now), self.replica.first_waiting());
                if let Err(why) = links.log.add(&line) {
                    return Standing::Offline(why.0);
                }
            }
        }
        Standing::Saving
    }

    fn snapshot(&mut self, links: &mut Links<'_>, now: u64, role: Role) -> Result<(), LinkError> {
        if role < Role::Edit {
            return Ok(());
        }
        while let Some(digest) = self.rejects.pop() {
            links.log.add(&Line::Reject { digest }.encode())?;
        }
        let settled = self.replica.settled();
        if settled.unjudged.is_some() || settled.line < self.marked + self.pace.snapshot_every {
            return Ok(());
        }
        let bytes = settled.encode();
        let digest = hash_role(HashRole::Content, &bytes);
        let covers = settled.line;
        let floor = settled.line_before(now, self.pace.keep).min(youngest_floor(covers, links.rights));
        links.store.put(&snapshot_name(covers, &digest), &bytes)?;
        links.log.add(&Line::Mark { covers, digest, floor }.encode())?;
        self.marked = covers;
        // What goes is older than the last ones that lines named: a file somebody put beside them takes nobody's place.
        let oldest = self.named.first().filter(|_| self.named.len() >= SNAPSHOTS).map(|n| n.0);
        for name in links.store.list()? {
            if read_name(&name).is_some_and(|n| oldest.is_some_and(|oldest| n.0 < oldest)) {
                links.store.remove(&name)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "review_test.rs"]
mod review_test;
#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
