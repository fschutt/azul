//! A document that is open on a device: reads the log, tells the peers, saves, adds lines, makes
//! snapshots. It has no thread and no clock of its own: an app calls [`Session::tick`] from a thread, a few
//! times a second while somebody types and every few seconds else.
//!
//! The order within a tick is what makes a crash harmless. Steps are in the journal before anybody hears of
//! them; the log is read to its end before a line is added; a snapshot is stored before the line that names
//! it. Whatever is missing after a crash is done again, and what is there twice counts once.

use azul_crypto::{
    hash::{hash_role, Digest, HashRole},
    AlgId,
};

use crate::{
    gate::{Entry, Rights, Stop},
    id::Person,
    op::Line,
    presence::{Message, Roster, Spot},
    replica::Replica,
    state::{Role, State},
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
    /// later merges too, by what stands around its steps instead of by ids.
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
/// Snapshots that stay in the store.
const SNAPSHOTS: usize = 3;
/// Peers' messages taken in one tick.
const MESSAGES: usize = 2_000;

/// Something outside did not work; the next tick tries again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkError(pub String);

/// The document's log in its space.
pub trait Log {
    /// The lines from the number `from` on, at most `most`, in order, each signature checked.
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
    live_since: Option<(u64, u64)>,
    /// The person's lines are refused with these rights: no line is added before there are new ones.
    barred: Option<u64>,
    rejects: Vec<Digest>,
    /// Own steps go into the log at the next tick, whatever their age (the document is closed).
    pub hurry: bool,
}

fn snapshot_name(covers: u64, digest: &Digest) -> String {
    let hex: String = digest.bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{covers:012}-{}-{hex}", digest.alg.0)
}

fn read_name(name: &str) -> Option<(u64, Digest)> {
    let mut parts = name.split('-');
    let covers = parts.next()?.parse().ok()?;
    let alg = AlgId(parts.next()?.parse().ok()?);
    let hex = parts.next()?;
    let bytes = (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok());
    let digest = Digest { alg, bytes: bytes.collect::<Option<Vec<u8>>>()? };
    (parts.next().is_none() && digest.well_formed()).then_some((covers, digest))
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
            live_since: None,
            barred: None,
            rejects: Vec::new(),
            hurry: false,
        })
    }

    /// Reads, saves and sends what there is.
    pub fn tick(&mut self, links: &mut Links<'_>) -> Report {
        let now = links.device.now();
        self.replica.reseed(links.device.random());
        let mut changed = self.roster.tidy(now);
        let (latest, role) = {
            let latest = links.rights.latest();
            (latest, links.rights.role(self.person, latest).unwrap_or(Role::None))
        };
        self.replica.set_role(role);

        let read = self.read_log(links, &mut changed);
        if read.is_ok() && self.replica.stopped().is_none() {
            changed |= self.replica.caught_up();
        }
        changed |= self.hear(links, now);
        // Steps of peers that do not come in the log go, once the log was reachable for long enough.
        match self.replica.oldest_live().filter(|_| read.is_ok()) {
            None => self.live_since = None,
            Some(oldest) => match self.live_since {
                Some((stamp, since)) if stamp == oldest => {
                    if now.saturating_sub(since) > self.pace.patience {
                        changed |= self.replica.forget_live();
                        self.live_since = None;
                    }
                }
                _ => self.live_since = Some((oldest, now)),
            },
        }
        let standing = match self.save(links) {
            Err(why) => Standing::NotSaved(why.0),
            Ok(()) => {
                self.tell(links, now, role);
                match read {
                    Err(why) => Standing::Offline(why.0),
                    Ok(()) => self.add(links, now, latest, role),
                }
            }
        };
        Report { changed, standing }
    }

    fn read_log(&mut self, links: &mut Links<'_>, changed: &mut bool) -> Result<(), LinkError> {
        if matches!(self.replica.stopped(), Some(Stop::Newer(_))) {
            return Ok(());
        }
        let most = self.pace.page;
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
            for entry in page {
                let heard = match self.replica.fold(&entry, links.rights) {
                    Ok(heard) => heard,
                    Err(Stop::Order) => return Err(LinkError("the log left a line out".to_string())),
                    Err(_) => return Ok(()),
                };
                *changed |= heard.changed;
                if heard.mark {
                    self.marked = entry.number;
                }
                if heard.not_allowed {
                    self.barred = Some(entry.rights);
                }
                self.rejects.extend(heard.differs);
                if let Some(digest) = heard.rejected {
                    self.rejects.retain(|d| *d != digest);
                }
            }
            if !full {
                return Ok(());
            }
            page = links.log.read(self.replica.line() + 1, most)?;
        }
    }

    /// Goes on from the newest snapshot a member who may write has named in the log, unless somebody who
    /// knew better has rejected it.
    fn from_snapshot(&mut self, links: &mut Links<'_>) -> Result<bool, LinkError> {
        let mut names: Vec<(u64, Digest)> = links.store.list()?.iter().filter_map(|n| read_name(n)).collect();
        names.retain(|(covers, _)| *covers > self.replica.line() + self.pace.page as u64 / 2);
        names.sort_unstable();
        while let Some((covers, digest)) = names.pop() {
            let Some(bytes) = links.store.get(&snapshot_name(covers, &digest))? else { continue };
            if hash_role(HashRole::Content, &bytes) != digest {
                continue;
            }
            let Ok(state) = State::decode(&bytes) else { continue };
            if state.line != covers {
                continue;
            }
            let (mut named, mut rejected, mut from) = (false, false, covers + 1);
            loop {
                let page = links.log.read(from, self.pace.page)?;
                for entry in &page {
                    let may = links.rights.role(entry.by, entry.rights).is_some_and(|r| r >= Role::Edit);
                    match Line::decode(&entry.body) {
                        Ok(Line::Mark { covers: c, digest: d, .. }) if may && c == covers && d == digest => named = true,
                        Ok(Line::Reject { digest: d }) if may && d == digest => rejected = true,
                        _ => {}
                    }
                }
                from += page.len() as u64;
                if page.len() < self.pace.page {
                    break;
                }
            }
            if named && !rejected {
                return Ok(self.replica.adopt(state));
            }
        }
        Ok(false)
    }

    fn hear(&mut self, links: &mut Links<'_>, now: u64) -> bool {
        let mut changed = false;
        for _ in 0..MESSAGES {
            let Some((from, bytes)) = links.peers.next() else { break };
            let role = links.rights.role(from, links.rights.latest()).unwrap_or(Role::None);
            match Message::decode(&bytes) {
                Ok(Message::Change(change)) if change.actor.person == from && role >= Role::Comment => {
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
                    // Only what is in the journal: the others would build on it.
                    if self.saved_steps == self.replica.saved_steps() {
                        for change in self.replica.steps_from(from) {
                            links.peers.send(&Message::Change(change).encode());
                        }
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn save(&mut self, links: &mut Links<'_>) -> Result<(), LinkError> {
        if self.replica.wants_state_saved() {
            links.journal.save_state(&self.replica.saved_state())?;
            self.replica.state_saved();
        }
        let steps = self.replica.saved_steps();
        if steps != self.saved_steps {
            links.journal.save_steps(&steps)?;
            self.saved_steps = steps;
        }
        Ok(())
    }

    fn tell(&mut self, links: &mut Links<'_>, now: u64, role: Role) {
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
        match self.replica.stopped() {
            Some(Stop::Newer(level)) => return Standing::NeedsNewerApp(level),
            Some(Stop::Members(_)) => return Standing::WaitsForMembers,
            _ => {}
        }
        if role < Role::Comment || self.barred.is_some_and(|b| b >= latest) {
            return Standing::ReadOnly;
        }
        self.barred = None;
        if self.replica.is_saved() {
            self.waiting_since = None;
            self.hurry = false;
            return match self.snapshot(links, now, role) {
                Ok(()) => Standing::Saved,
                Err(why) => Standing::Offline(why.0),
            };
        }
        let since = *self.waiting_since.get_or_insert(now);
        if self.hurry || now.saturating_sub(since) >= self.pace.line_every || self.replica.waiting_bytes() > 16_000 {
            if let Some(line) = self.replica.line_to_add() {
                self.waiting_since = Some(now);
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
        if settled.line < self.marked + self.pace.snapshot_every {
            return Ok(());
        }
        let bytes = settled.encode();
        let digest = hash_role(HashRole::Content, &bytes);
        let (covers, floor) = (settled.line, settled.line_before(now, self.pace.keep));
        links.store.put(&snapshot_name(covers, &digest), &bytes)?;
        links.log.add(&Line::Mark { covers, digest, floor }.encode())?;
        self.marked = covers;
        let mut names: Vec<String> = links.store.list()?.into_iter().filter(|n| read_name(n).is_some()).collect();
        names.sort_unstable();
        let extra = names.len().saturating_sub(SNAPSHOTS);
        for name in names.iter().take(extra) {
            links.store.remove(name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod session_test;
#[cfg(test)]
#[path = "review2_test.rs"]
mod review2_test;
