//! One person's copy of a document.
//!
//! Two states. The *settled* one is what the log says, up to the last line that was read: it is the same
//! for everybody who read as far. The one on the *screen* has on top of it the steps that came from peers
//! before they were in the log, and the person's own steps that are not in it yet. A step that turns out
//! to count differently (or not at all) is taken off by making the screen's state from the settled one
//! again.

use azul_crypto::hash::Digest;

use crate::{
    carry::{carry, keep, TEXT, WAS},
    edit::{Edit, Pending, Refused},
    gate::{Entry, Rights, Stop},
    id::{Actor, Id, Person},
    model::{read, Node},
    op::{get_digest, put_digest, Change, Kind, Line, Op, Owner, Part, Place, Value, What, LINE_MAX},
    state::{Role, State, Why, KEPT, LIVE, REACH_MAX},
    wire::{Bad, Reader, Writer},
};

/// The most changes of peers that wait for one that is missing, and their bytes.
const WAITING_MAX: usize = 500;
const WAITING_BYTES: usize = 1_000_000;
/// The most bytes of peers' steps that are shown before the log has them. The rest comes with the log.
const LIVE_BYTES: usize = 2_000_000;
/// Steps of the last so many milliseconds are sent again with the next ones, if all of it is that small.
const AGAIN: u64 = 1_500;
const AGAIN_BYTES: usize = 600;
/// The device saves the settled state again when it has read so many lines, or so many bytes of them.
const TAIL_LINES: usize = 200;
const TAIL_BYTES: usize = 60_000;

/// A field two people wrote at the same time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub owner: Owner,
    pub field: String,
    /// What it shows. Writing any of the values again decides it.
    pub shown: Value,
    /// The other values and who wrote them.
    pub others: Vec<(Person, Value)>,
}

/// Text whose place was gone when it arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Delete this item to drop it ([`Replica::drop_kept`]).
    pub id: Id,
    pub by: Person,
    pub text: String,
    /// The name of the text or the field it was written in.
    pub was: String,
}

/// The snapshot that a copy goes back to, when this device has not compared it with the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Origin {
    pub digest: Digest,
    /// Who signed the line that names it.
    pub by: Person,
}

/// The form of [`Replica::saved_steps`].
const STEPS_FORMAT: u64 = 3;

/// A change a peer sent.
#[derive(Clone, Debug)]
struct Live {
    change: Change,
    /// When it came, by this device's clock.
    at: u64,
    bytes: usize,
}

#[derive(Clone, Debug)]
pub struct Replica {
    me: Actor,
    /// Where the next session's number comes from.
    seed: u64,
    settled: State,
    screen: State,
    pending: Pending,
    /// The lines that were read since the device saved the settled state.
    tail: Vec<Entry>,
    /// The saved state and the tail do not make the settled state: it came from a snapshot.
    jumped: bool,
    /// Of the own steps, those from this id on were not sent to the peers.
    told: u64,
    /// When steps were sent a moment ago, and from which id on.
    told_at: Vec<(u64, u64)>,
    live: Vec<Live>,
    waiting: Vec<(Live, Role)>,
    /// Changes of this person in lines that are here and were not folded yet, with the numbers of the lines.
    ahead: Vec<(u64, Change)>,
    /// The time of this tick.
    now: u64,
    /// The snapshot the settled state goes back to, if it was not read from the first line on.
    origin: Option<Origin>,
    known: Known,
    /// Own changes from the journal that do not fit yet: the log has to be read first.
    held: Vec<Change>,
    done: Vec<Vec<(u64, u64)>>,
    undone: Vec<Vec<(u64, u64)>>,
    /// The next edit is a step of its own.
    new_step: bool,
    stopped: Option<Stop>,
    role: Role,
    /// How often it went on from a snapshot, and did own steps again.
    #[cfg(test)]
    pub(crate) counts: [u64; 2],
}

/// How this copy knows what the settled state has under the own session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// It made these steps itself, or read their lines.
    Itself,
    /// A snapshot says so, which somebody else made. Example: Ben makes a snapshot in which Anna wrote "I quit". Anna's device never writes such words into
    /// a line of its own.
    FromSnapshot,
}

/// What became of the own steps when the log was read once more.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Own {
    /// Those that were in the log are in it.
    Stand,
    /// Some lines of this device do not count any more. Their steps are done again and wait for a new line.
    DoneAgain,
}

/// What a copy of the document holds that the document has not ([`Replica::unsent`]).
#[must_use]
#[derive(Clone, Debug, PartialEq)]
pub enum Unsent {
    Nothing,
    /// The document without it and with it.
    Some { others: Node, mine: Node },
    /// Steps that fit nowhere in this copy: lines of the log that they were made on are missing in it.
    Unfit,
}

/// What reading a line did, for the session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Heard {
    /// The screen shows something else now.
    pub changed: bool,
    /// A snapshot is not what the log says.
    pub differs: Option<Digest>,
    /// The person's own steps were refused: they may not write (any more).
    pub not_allowed: bool,
    /// The line names a snapshot.
    pub mark: bool,
    /// The line rejects this snapshot.
    pub rejected: Option<Digest>,
}

impl Replica {
    /// An empty document, or one whose log is read from the start. `seed` is random, new for each start of
    /// the program.
    #[must_use]
    pub fn new(me: Person, seed: u64) -> Replica {
        Replica {
            me: Actor { person: me, session: seed },
            seed,
            settled: State::new(),
            screen: State::new(),
            pending: Pending::default(),
            tail: Vec::new(),
            jumped: false,
            told: 0,
            told_at: Vec::new(),
            live: Vec::new(),
            waiting: Vec::new(),
            ahead: Vec::new(),
            now: 0,
            origin: None,
            known: Known::Itself,
            held: Vec::new(),
            done: Vec::new(),
            undone: Vec::new(),
            new_step: true,
            stopped: None,
            role: Role::Edit,
            #[cfg(test)]
            counts: [0; 2],
        }
    }

    /// The copy a device saved: [`saved_state`](Replica::saved_state) and
    /// [`saved_steps`](Replica::saved_steps). Without the second one a new session begins.
    ///
    /// # Errors
    ///
    /// The bytes are not of this version.
    pub fn open(
        me: Person,
        seed: u64,
        state: Option<&[u8]>,
        steps: Option<&[u8]>,
        rights: &dyn Rights,
    ) -> Result<Replica, Bad> {
        let mut out = Replica::new(me, seed);
        if let Some(bytes) = state {
            out.settled = State::decode(bytes)?;
            out.screen = out.settled.clone();
        }
        let Some(bytes) = steps else { return Ok(out) };
        let mut r = Reader::new(bytes);
        if r.num()? != STEPS_FORMAT {
            return Err(Bad::Form);
        }
        let actor = r.actor()?;
        let mut tail = Vec::new();
        for _ in 0..r.count()? {
            let number = r.small()?;
            tail.push(Entry { number, by: r.actor()?.person, rights: r.num()?, body: r.bytes()?.to_vec() });
        }
        out.origin = match r.num()? {
            0 => None,
            1 => Some(Origin { digest: get_digest(&mut r)?, by: r.actor()?.person }),
            _ => return Err(Bad::Form),
        };
        out.known = match r.num()? {
            0 => Known::Itself,
            1 => Known::FromSnapshot,
            _ => return Err(Bad::Form),
        };
        let mut changes = || (0..r.count()?).map(|_| Change::decode(r.bytes()?)).collect::<Result<Vec<_>, Bad>>();
        let (live, own) = (changes()?, changes()?);
        r.end()?;
        if actor.person != me {
            return Err(Bad::Form);
        }
        out.me = actor;
        // Folded before the own steps are there: they are no foreign ones for that.
        for entry in tail.into_iter().filter(|e| e.number > out.settled.line).collect::<Vec<_>>() {
            if out.settled.fold(&entry, rights).is_err() {
                break;
            }
            out.tail.push(entry);
        }
        out.screen = out.settled.clone();
        for change in live {
            out.hear(change, Role::Edit);
        }
        out.put_back(own);
        Ok(out)
    }

    /// Own steps from the journal onto the screen.
    fn put_back(&mut self, changes: Vec<Change>) {
        let next = self.settled.next.get(&self.me).copied().unwrap_or(0);
        for change in changes {
            if change.end() <= next && self.is_in(&self.settled, &change) {
                continue;
            }
            if self.held.is_empty() && self.screen.check(&change, self.me.person, Role::Manage).is_ok() {
                self.screen.apply(&change, LIVE);
                self.pending.changes.push(change);
                // A peer's steps may build on this one, and the next own ones on them.
                self.look_at_waiting();
            } else {
                self.held.push(change);
            }
        }
    }

    /// Whether `state` has the change, and not another one with the same ids (a copied device wrote it).
    fn is_in(&self, state: &State, change: &Change) -> bool {
        if state.next.get(&change.actor).copied().unwrap_or(0) < change.end() {
            return false;
        }
        let start = Id { actor: change.actor, n: change.start };
        if let Some((_, rec)) = state.rec_of(start) {
            return rec.stamp == change.stamp && rec.base == change.base;
        }
        // Too old for a record: what is left of its characters has to be its own.
        let mut n = change.start;
        change.ops.iter().all(|op| {
            let id = Id { actor: change.actor, n };
            n += op.ids();
            match op {
                Op::Insert { place, what: What::Text(text), .. } => {
                    let seq = state.places.get(place);
                    text.chars().zip(0..).all(|(c, k)| seq.and_then(|s| s.char_at(id.plus(k))).is_none_or(|x| x == c))
                }
                _ => true,
            }
        })
    }

    // ==== what is shown ====

    /// The document.
    #[must_use]
    pub fn read(&self) -> Node {
        read(&self.screen, Owner::Root)
    }

    /// What this copy, which somebody left on the device, holds that `now` has not: the same document, read to its end.
    ///
    /// A step whose answer never came may be in the log all the same, and what colleagues had typed a moment before stands on this
    /// screen, too: neither is this person's to add.
    pub fn unsent(&self, now: &Replica) -> Unsent {
        let is_there = |change: &Change| now.is_in(&now.settled, change);
        if self.pending.changes.iter().chain(&self.held).all(is_there) {
            return Unsent::Nothing;
        }
        if !self.held.is_empty() {
            return Unsent::Unfit;
        }
        let mut others = self.settled.clone();
        let own = self.pending.changes.iter().filter(|change| is_there(change));
        let mut left: Vec<&Change> = self.live.iter().map(|live| &live.change).chain(own).collect();
        // They can build on each other in turn. (What builds on a step that is not there is not there either.)
        loop {
            let before = left.len();
            left.retain(|change| {
                let next = others.next.get(&change.actor).copied().unwrap_or(0);
                let Some(change) = change.rest(next) else { return false };
                let fits = others.check(&change, change.actor.person, Role::Manage).is_ok();
                if fits {
                    others.apply(&change, LIVE);
                }
                !fits
            });
            if left.is_empty() || left.len() == before {
                break;
            }
        }
        Unsent::Some { others: read(&others, Owner::Root), mine: self.read() }
    }

    /// Who this copy writes as.
    #[must_use]
    pub fn me(&self) -> Actor {
        self.me
    }

    /// The last line of the log that was read.
    #[must_use]
    pub fn line(&self) -> u64 {
        self.settled.line
    }

    /// Whether everything the person did is in the log.
    #[must_use]
    pub fn is_saved(&self) -> bool {
        self.pending.changes.is_empty() && self.held.is_empty()
    }

    /// The first own step that is not in the log.
    pub(crate) fn first_waiting(&self) -> Option<Id> {
        self.pending.changes.first().map(|change| Id { actor: change.actor, n: change.start })
    }

    /// Why the log is not read on, if it is not.
    #[must_use]
    pub fn stopped(&self) -> Option<Stop> {
        self.stopped
    }

    /// Whether own steps from the journal wait for the log to be read; nothing can be edited until then.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.held.is_empty()
    }

    fn is_outdated(&self) -> bool {
        matches!(self.stopped, Some(Stop::Newer(_)))
    }

    pub(crate) fn state(&self) -> &State {
        &self.screen
    }

    pub(crate) fn settled(&self) -> &State {
        &self.settled
    }

    /// Every field with more than one value.
    #[must_use]
    pub fn conflicts(&self) -> Vec<Conflict> {
        let s = &self.screen;
        let mut out = Vec::new();
        for ((owner, name), writes) in &s.regs {
            if writes.len() < 2 || name.starts_with('@') || !s.ancestors(*owner).into_iter().all(|i| s.shows(i)) {
                continue;
            }
            let field = s.field(*owner, name);
            if !field.beside.is_empty() {
                let words = |v: Value| match &v {
                    Value::Formula(parts) => Value::text(&crate::formula::show(s, parts)),
                    _ => v,
                };
                out.push(Conflict {
                    owner: *owner,
                    field: name.to_string(),
                    shown: words(field.shown),
                    others: field.beside.into_iter().map(|(id, v)| (id.actor.person, words(v))).collect(),
                });
            }
        }
        out
    }

    /// The texts that found no place.
    #[must_use]
    pub fn kept(&self) -> Vec<Kept> {
        let place = Place::new(Owner::Root, Kind::List, KEPT);
        let ids = self.screen.segments(&place).into_iter().flat_map(|s| (0..s.len).map(move |k| s.item.plus(k)));
        ids.map(|id| {
            let field = |name| self.screen.field(Owner::Item(id), name).shown.as_text().unwrap_or_default().to_string();
            Kept { id, by: id.actor.person, text: field(TEXT), was: field(WAS) }
        })
        .collect()
    }

    // ==== the person's steps ====

    /// Changes the document. `now` is milliseconds since 1970. With `goes_on` the change is one step with
    /// the one before when it is undone (typing on in a word).
    ///
    /// # Errors
    ///
    /// The person may not write, or what `f` returns; the document is as it was then.
    pub fn edit<T>(
        &mut self,
        now: u64,
        goes_on: bool,
        f: impl FnOnce(&mut Edit<'_>) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        if self.is_outdated() || !self.held.is_empty() {
            return Err(Refused::Stopped);
        }
        if self.role < Role::Comment {
            return Err(Refused::NotAllowed);
        }
        let from = self.next();
        let out = f(&mut Edit { state: &mut self.screen, pending: &mut self.pending, me: self.me, now, role: self.role, attributes: None });
        if out.is_err() {
            self.take_off(from);
            return out;
        }
        let to = self.next();
        if from < to {
            self.undone.clear();
            match self.done.last_mut() {
                Some(step) if goes_on && !self.new_step => match step.last_mut() {
                    Some(run) if run.1 == from => run.1 = to,
                    _ => step.push((from, to)),
                },
                _ => self.done.push(vec![(from, to)]),
            }
            self.new_step = false;
        }
        out
    }

    fn next(&self) -> u64 {
        self.screen.next.get(&self.me).copied().unwrap_or(0)
    }

    /// The own steps from the id `from` on never were: nobody was told of them.
    fn take_off(&mut self, from: u64) {
        if self.next() <= from {
            return;
        }
        let before = self.settled.clone();
        self.pending.changes = std::mem::take(&mut self.pending.changes).into_iter().filter_map(|c| c.until(from)).collect();
        // The next step begins a change of its own: whether this one would have taken it was asked of what is gone.
        self.pending.open = false;
        self.rebase(&before, |_| true);
    }

    /// Takes the person's last step back. What others did since stays. `false`: there is none.
    pub fn undo(&mut self, now: u64) -> bool {
        let Some(step) = self.done.pop() else { return false };
        if !self.may_toggle(&step) {
            // They may again one day.
            self.done.push(step);
            return false;
        }
        let made = self.toggle(now, &step, true);
        if made {
            self.undone.push(step);
        }
        made
    }

    /// Does the step again that was taken back last.
    pub fn redo(&mut self, now: u64) -> bool {
        let Some(step) = self.undone.pop() else { return false };
        if !self.may_toggle(&step) {
            self.undone.push(step);
            return false;
        }
        let made = self.toggle(now, &step, false);
        if made {
            self.done.push(step);
        }
        made
    }

    /// How many steps [`undo`](Replica::undo) and [`redo`](Replica::redo) have: for the buttons.
    #[must_use]
    pub fn history(&self) -> (usize, usize) {
        (self.done.len(), self.undone.len())
    }

    /// Who may only comment takes back only comments.
    fn may_toggle(&self, step: &[(u64, u64)]) -> bool {
        self.role >= Role::Edit
            || (self.role >= Role::Comment && step.iter().all(|r| self.screen.only_comments(self.me, r.0, r.1)))
    }

    fn toggle(&mut self, now: u64, step: &[(u64, u64)], undone: bool) -> bool {
        // A step so old that nobody can take it back any more has no record.
        let me = self.me;
        let known = step.iter().all(|r| self.screen.rec_of(Id { actor: me, n: r.0 }).is_some());
        if !known || self.is_outdated() || !self.held.is_empty() || self.role < Role::Comment {
            return false;
        }
        self.new_step = true;
        let mut edit = Edit { state: &mut self.screen, pending: &mut self.pending, me, now, role: self.role, attributes: None };
        for (from, to) in step.iter().rev() {
            edit.push(Op::Toggle { from: *from, to: *to, undone });
        }
        true
    }

    /// Drops a kept text.
    ///
    /// # Errors
    ///
    /// The person may not write.
    pub fn drop_kept(&mut self, now: u64, id: Id) -> Result<(), Refused> {
        self.edit(now, false, |e| e.drop_kept(id))
    }

    #[cfg(test)]
    pub(crate) fn role(&self) -> Role {
        self.role
    }

    pub(crate) fn set_role(&mut self, role: Role) {
        self.role = role;
    }

    /// New random bits for the number of a next session, in case one is needed.
    pub(crate) fn reseed(&mut self, seed: u64) {
        self.seed = seed;
    }

    // ==== peers ====

    /// The own steps the peers were not told of yet, and those of the last moment again: whoever types sends a
    /// word with each letter of it, so that a message that was lost is made good by the next one.
    pub(crate) fn tell(&mut self) -> Vec<Change> {
        let (from, next) = (self.told, self.next());
        if from >= next {
            return Vec::new();
        }
        self.told = next;
        self.told_at.retain(|(at, _)| self.now.saturating_sub(*at) < AGAIN);
        self.told_at.push((self.now, from));
        let before = self.told_at.iter().map(|(_, id)| *id).min().unwrap_or(from);
        let again = self.steps_from(before);
        if again.iter().map(|c| c.encode().len()).sum::<usize>() <= AGAIN_BYTES { again } else { self.steps_from(from) }
    }

    /// The own steps from `from` on that are in no log yet.
    pub(crate) fn steps_from(&self, from: u64) -> Vec<Change> {
        self.pending.changes.iter().filter_map(|c| c.rest(from)).collect()
    }

    /// Where the next step of the session `actor` begins, as far as it was heard here.
    pub(crate) fn heard_to(&self, actor: Actor) -> u64 {
        self.screen.next.get(&actor).copied().unwrap_or(0)
    }

    /// Whether a peer's change needs own steps that are not in the log.
    pub(crate) fn needs_mine(&self, change: &Change) -> bool {
        let logged = self.settled.next.get(&self.me).copied().unwrap_or(0);
        change.extra.iter().any(|(actor, to)| *actor == self.me && *to > logged)
    }

    /// Takes a change a peer sent. It may be there already, or come too early.
    pub(crate) fn hear(&mut self, change: Change, role: Role) -> bool {
        if change.actor == self.me || self.is_outdated() {
            return false;
        }
        let bytes = change.encode().len();
        let live = Live { change, at: self.now, bytes };
        match self.put_live(live, role) {
            // What waited may have waited for this one.
            Ok(changed) => changed && (self.look_at_waiting() || changed),
            Err(live) => {
                let waiting: usize = self.waiting.iter().map(|w| w.0.bytes).sum();
                if self.waiting.len() < WAITING_MAX && waiting + bytes <= WAITING_BYTES {
                    self.waiting.push((*live, role));
                }
                false
            }
        }
    }

    /// Shows a peer's change if it fits; returns it if it has to wait. What cannot be shown is left out.
    fn put_live(&mut self, live: Live, role: Role) -> Result<bool, Box<Live>> {
        let next = self.heard_to(live.change.actor);
        if live.change.start > next {
            return Err(Box::new(live));
        }
        let Some(change) = live.change.rest(next) else { return Ok(false) };
        match self.screen.check(&change, change.actor.person, role) {
            Ok(()) => {
                if self.live.iter().map(|l| l.bytes).sum::<usize>() + live.bytes > LIVE_BYTES {
                    return Ok(false);
                }
                self.screen.apply(&change, LIVE);
                self.live.push(Live { change, ..live });
                Ok(true)
            }
            Err(Why::Gap | Why::Missing | Why::Early) => Err(Box::new(live)),
            Err(_) => Ok(false),
        }
    }

    fn look_at_waiting(&mut self) -> bool {
        let mut changed = false;
        loop {
            let before = self.waiting.len();
            for (live, role) in std::mem::take(&mut self.waiting) {
                match self.put_live(live, role) {
                    Ok(shown) => changed |= shown,
                    Err(live) => self.waiting.push((*live, role)),
                }
            }
            if self.waiting.is_empty() || self.waiting.len() >= before {
                return changed;
            }
        }
    }

    /// Takes off the screen what peers sent and the log does not have, and does the own steps that need it
    /// again without it. Called when the log does not get it for too long.
    pub(crate) fn forget_live(&mut self) -> bool {
        self.forget_live_of(None)
    }

    /// The same for the steps of one person; `None`: of everybody.
    pub(crate) fn forget_live_of(&mut self, person: Option<Person>) -> bool {
        let goes = |c: &Change| person.is_none_or(|p| c.actor.person == p);
        self.waiting.retain(|w| !goes(&w.0.change));
        if !self.live.iter().any(|l| goes(&l.change)) {
            return false;
        }
        let before = self.settled.clone();
        self.rebase(&before, |c| !goes(c));
        true
    }

    /// How many ids of the own steps are in the log, and how many there are.
    #[must_use]
    pub fn logged(&self) -> (u64, u64) {
        (self.settled.next.get(&self.me).copied().unwrap_or(0), self.next())
    }

    /// When the first of the peers' changes came that are not in the log, or that wait. (By this device's
    /// clock: what a peer says of the time is not asked.)
    pub(crate) fn oldest_live(&self) -> Option<u64> {
        self.live.iter().chain(self.waiting.iter().map(|w| &w.0)).map(|l| l.at).min()
    }

    pub(crate) fn set_floor(&mut self, floor: Option<u64>) {
        self.pending.floor = floor;
    }

    pub(crate) fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    // ==== the log ====

    /// The next line to add to the log: the own steps in order, up to the first that needs a peer's steps
    /// that are not in the log.
    pub(crate) fn line_to_add(&mut self) -> Option<Vec<u8>> {
        if self.is_outdated() || !self.held.is_empty() {
            return None;
        }
        let mut changes: Vec<Change> = Vec::new();
        let (mut size, mut reach) = (64, 0u64);
        for change in &self.pending.changes {
            let known = |(actor, to): &(Actor, u64)| self.settled.next.get(actor).copied().unwrap_or(0) >= *to;
            size += change.encode().len();
            reach = reach.saturating_add(change.reach());
            let full = size > LINE_MAX || reach > REACH_MAX;
            if !change.extra.iter().all(known) || (full && !changes.is_empty()) {
                break;
            }
            changes.push(change.clone());
        }
        if changes.is_empty() {
            return None;
        }
        // What is in a line is finished.
        if changes.len() == self.pending.changes.len() {
            self.pending.open = false;
        }
        Some(Line::Changes(changes).encode())
    }

    /// The lines that are folded next: what of this person is in them.
    pub(crate) fn set_ahead(&mut self, page: &[Entry]) {
        let own = page.iter().filter(|e| e.by == self.me.person);
        let changes = own.filter_map(|e| match Line::decode(&e.body) {
            Ok(Line::Changes(changes)) => Some((e.number, changes)),
            _ => None,
        });
        self.ahead = changes.flat_map(|(line, changes)| changes.into_iter().map(move |c| (line, c))).collect();
    }

    /// Reads the next line of the log.
    pub(crate) fn fold(&mut self, entry: &Entry, rights: &dyn Rights) -> Result<Heard, Stop> {
        let line = Line::decode(&entry.body);
        if let Ok(Line::Changes(changes)) = &line {
            if entry.by == self.me.person && self.held.is_empty() && changes.iter().any(|c| self.is_foreign(c)) {
                // A copy of this device writes under the same session. The own steps get a new one, but for
                // those both had when the copy was made: they are in the line.
                for theirs in changes.iter().filter(|c| c.actor == self.me) {
                    if let Some(own) = self.pending.changes.iter().find(|p| p.start == theirs.start) {
                        self.screen.land_until(own, own.same_until(theirs), entry.number);
                    }
                }
                let base = self.settled.clone();
                self.carry_over(&base);
            }
        }
        let is_mark = matches!(line, Ok(Line::Mark { .. }));
        let may_carry = !self.pending.changes.is_empty() && (is_mark || !self.live.is_empty());
        let before = may_carry.then(|| self.settled.clone());
        let folded = match self.settled.fold(entry, rights) {
            Ok(f) => f,
            Err(stop) => {
                self.stopped = Some(stop);
                return Err(stop);
            }
        };
        self.stopped = None;
        self.tail.push(entry.clone());
        let mark = is_mark && folded.why.is_none();
        let rejected = match line {
            Ok(Line::Reject { digest }) if folded.why.is_none() => Some(digest),
            _ => None,
        };
        let mut out = Heard { changed: folded.cut, differs: folded.differs, not_allowed: false, mark, rejected };
        let mut again = folded.cut;
        for change in folded.taken {
            if self.own_landed(&change) {
                self.screen.land(&change, entry.number);
                continue;
            }
            if again {
                continue;
            }
            out.changed = true;
            let told = self.live.iter().map(|l| &l.change);
            let told: Vec<&Change> = told.filter(|l| l.actor == change.actor && l.start < change.end()).collect();
            if told.is_empty() {
                if self.heard_to(change.actor) == change.start {
                    self.screen.apply(&change, entry.number);
                } else {
                    again = true;
                }
            } else if same_steps(&told, &change) {
                self.screen.land(&change, entry.number);
                self.live.retain(|l| l.change.actor != change.actor || l.change.start >= change.end());
                out.changed = false;
            } else {
                again = true;
            }
        }
        let mut own_refused = false;
        for (actor, start, why) in folded.refused {
            if actor == self.me && self.pending.changes.iter().any(|c| c.start == start) {
                match why {
                    // The line is added again, with the rights of now.
                    Why::StaleRights | Why::Twice => {}
                    Why::NotAllowed => out.not_allowed = true,
                    _ => own_refused = true,
                }
            } else if self.live.iter().any(|l| l.change.actor == actor && l.change.start >= start) {
                again = true;
            }
        }
        if again {
            out.changed = true;
            let before = before.unwrap_or_else(|| self.settled.clone());
            self.rebase(&before, |_| true);
        } else {
            (self.screen.line, self.screen.high, self.screen.level) =
                (self.settled.line, self.settled.high, self.settled.level);
        }
        // (After one that is not allowed the next ones are refused, too: there is nothing to do again.)
        if own_refused && !out.not_allowed {
            out.changed = true;
            let base = self.settled.clone();
            self.carry_over(&base);
        }
        out.changed |= self.look_at_waiting();
        Ok(out)
    }

    /// Whether the change is of this session and this copy did not make it.
    fn is_foreign(&self, change: &Change) -> bool {
        let next = self.settled.next.get(&self.me).copied().unwrap_or(0);
        change.actor == self.me && change.end() > next && !self.pending.changes.contains(change)
    }

    /// Moves an own change from the ones to add to the ones that are in the log.
    fn own_landed(&mut self, change: &Change) -> bool {
        let Some(at) = self.pending.changes.iter().position(|c| c == change) else { return false };
        if at + 1 == self.pending.changes.len() {
            self.pending.open = false;
        }
        self.pending.changes.remove(at);
        true
    }

    /// Makes the screen from the settled state again. `before` is the settled state the screen was made of.
    /// `stays` says which live changes are kept.
    fn rebase(&mut self, before: &State, stays: impl Fn(&Change) -> bool) {
        let mut screen = self.settled.clone();
        let mut left = std::mem::take(&mut self.live);
        left.retain(|l| stays(&l.change));
        let pending = self.pending.changes.clone();
        let mut own = pending.iter();
        let mut next_own = own.next();
        // The own steps and the peers' can build on each other in turn.
        loop {
            let before = left.len();
            left = self.put_on(&mut screen, left);
            let mut moved = left.len() < before;
            while let Some(change) = next_own {
                if screen.check(change, self.me.person, Role::Manage).is_err() {
                    break;
                }
                screen.apply(change, LIVE);
                (moved, next_own) = (true, own.next());
            }
            if !moved || (left.is_empty() && next_own.is_none()) {
                break;
            }
        }
        if next_own.is_none() {
            self.screen = screen;
        } else {
            self.carry_over(before);
        }
    }

    /// Puts those of `changes` on `screen` that fit and lists them as live; returns the others.
    fn put_on(&mut self, screen: &mut State, changes: Vec<Live>) -> Vec<Live> {
        let mut left = Vec::new();
        for live in changes {
            let next = screen.next.get(&live.change.actor).copied().unwrap_or(0);
            let Some(change) = live.change.rest(next) else { continue };
            if screen.check(&change, change.actor.person, Role::Manage).is_ok() {
                screen.apply(&change, LIVE);
                self.live.push(Live { change, ..live });
            } else {
                left.push(live);
            }
        }
        left
    }

    /// Does the own steps that are not in the log again, under a new session. `base` is the settled state
    /// the screen was made of.
    fn carry_over(&mut self, base: &State) {
        self.do_again(base, Own::Stand);
    }

    /// The same. With [`Own::DoneAgain`] also those that were in the log and are not in it any more ([`State::unland`]).
    fn do_again(&mut self, base: &State, own: Own) {
        // What peers built on the old session's steps goes with them: they do it again on the new ones.
        let mut screen = self.settled.clone();
        let live = std::mem::take(&mut self.live);
        // An own change that a later line brings is not done again, or it would be there twice: from now on it is
        // like a peer's.
        let is_ahead = |c: &Change| self.ahead.iter().any(|(line, a)| *line > self.settled.line && a == c);
        let sure: Vec<Change> = self.pending.changes.iter().filter(|c| is_ahead(c)).cloned().collect();
        let as_live = sure.iter().map(|c| Live { change: c.clone(), at: self.now, bytes: c.encode().len() }).collect();
        let _left = self.put_on(&mut screen, as_live);
        let _gone = self.put_on(&mut screen, live);
        let mut mine = std::mem::replace(&mut self.screen, screen);
        for change in &sure {
            if self.screen.next.get(&change.actor).copied().unwrap_or(0) >= change.end() {
                mine.land(change, base.line);
            }
        }
        let now = self.pending.changes.iter().map(|c| c.stamp).max().unwrap_or(mine.clock);
        let had = !std::mem::take(&mut self.pending).changes.is_empty() || own == Own::DoneAgain;
        let old = self.me;
        self.renew();
        if had {
            #[cfg(test)]
            {
                self.counts[1] += 1;
            }
            let me = self.me;
            let role = Role::Manage;
            let mut edit = Edit { state: &mut self.screen, pending: &mut self.pending, me, now, role, attributes: None };
            let refused = carry(&mut edit, base, &mine, old);
            debug_assert!(refused.is_ok(), "the own steps were not done again: {refused:?}, {:?}", self.pending.changes);
        }
    }

    /// Begins a new session.
    fn renew(&mut self) {
        while self.seed == self.me.session || self.screen.next.contains_key(&Actor { session: self.seed, ..self.me }) {
            self.seed = self.seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(0x6a09_e667_f3bc_c909);
        }
        self.me.session = self.seed;
        self.known = Known::Itself;
        (self.told, self.done, self.undone, self.new_step) = (0, Vec::new(), Vec::new(), true);
        self.told_at.clear();
    }

    /// The snapshot this copy goes back to.
    pub(crate) fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref()
    }

    /// The snapshot this copy goes back to is what the log says: this device has read the log up to there.
    pub(crate) fn is_as_the_log_says(&mut self) {
        (self.origin, self.known) = (None, Known::Itself);
    }

    /// Goes on from a snapshot that is further than what was read.
    pub(crate) fn adopt(&mut self, state: State, origin: Origin) -> bool {
        let is_further = state.line > self.settled.line;
        if is_further {
            let (Own::Stand | Own::DoneAgain) = self.start_from(state, Some(origin));
        }
        is_further
    }

    /// Goes on from another settled state: a snapshot, or the log read from the start because the snapshot
    /// this copy went back to was not what the log says. The own steps go along.
    ///
    /// Example: the list of members has another history now, and the line in which this device wrote "hello" does not count by it. The word goes from the
    /// document everywhere, also here. But this device knows that it wrote the word itself, so it does that step again, and "hello" waits for a new line.
    pub(crate) fn start_from(&mut self, state: State, origin: Option<Origin>) -> Own {
        self.origin = origin;
        let before = std::mem::replace(&mut self.settled, state);
        let there = self.settled.next.get(&self.me).copied().unwrap_or(0);
        self.stopped = None;
        self.tail.clear();
        self.jumped = true;
        #[cfg(test)]
        {
            self.counts[0] += 1;
        }
        for change in self.pending.changes.clone() {
            if self.is_in(&self.settled, &change) && self.own_landed(&change) {
                self.screen.land(&change, before.line);
            }
        }
        // What a snapshot of somebody else has under this session, or lacks, is not written again: the log says it in the end.
        let is_missing = before.next.get(&self.me).is_some_and(|next| *next > there);
        let own = if is_missing && self.origin.is_none() && self.known == Known::Itself && self.screen.unland(self.me, there) > 0 {
            Own::DoneAgain
        } else {
            Own::Stand
        };
        if is_missing {
            // Under a new session: the numbers of these steps are in lines, and are never given to other ones.
            let base = self.settled.clone();
            self.do_again(&base, own);
        } else {
            self.rebase(&before, |_| true);
        }
        let is_told = self.origin.is_some() && self.settled.next.contains_key(&self.me);
        self.known = if is_told { Known::FromSnapshot } else { Known::Itself };
        self.look_at_waiting();
        own
    }

    /// The log was read to its end: own steps from the journal that still do not fit find their place now.
    pub(crate) fn caught_up(&mut self) -> bool {
        if self.held.is_empty() || self.is_outdated() {
            return false;
        }
        let held = std::mem::take(&mut self.held);
        self.put_back(held);
        let left = std::mem::take(&mut self.held);
        if left.is_empty() {
            return true;
        }
        // The state they were made on is lost. Their text is not.
        let base = self.settled.clone();
        self.carry_over(&base);
        let mut texts = Vec::new();
        for op in left.into_iter().flat_map(|c| c.ops) {
            match op {
                Op::Insert { place, what: What::Text(text), .. } => texts.push((place.name, text)),
                Op::Set { field, value, .. } | Op::Keep { field, value, .. } => match value {
                    Value::Text(text) => texts.push((field, text.to_string())),
                    // Its rows and columns are not known here; its words are.
                    Value::Formula(parts) => texts.push((
                        field,
                        parts.iter().map(|p| if let Part::Text(t) = p { &**t } else { "?" }).collect(),
                    )),
                    Value::Num(bits) => texts.push((field, f64::from_bits(bits).to_string())),
                    Value::Int(n) => texts.push((field, n.to_string())),
                    Value::Bytes(bytes) => texts.push((field, format!("({} bytes)", bytes.len()))),
                    _ => {}
                },
                _ => {}
            }
        }
        let (me, now) = (self.me, self.screen.clock);
        let role = Role::Manage;
        let _refused = keep(&mut Edit { state: &mut self.screen, pending: &mut self.pending, me, now, role, attributes: None }, texts);
        true
    }

    /// The document of a person nobody else works with: their steps count without a log.
    pub(crate) fn settle_alone(mut self) -> Result<Vec<u8>, Bad> {
        for change in std::mem::take(&mut self.pending.changes) {
            self.settled.check(&change, change.actor.person, Role::Manage).map_err(|_| Bad::Form)?;
            let line = self.settled.line + 1;
            self.settled.apply(&change, line);
            self.settled.line = line;
        }
        Ok(self.settled.encode())
    }

    // ==== the device ====

    /// The settled state was saved: the lines in it are no longer needed beside it.
    pub(crate) fn state_saved(&mut self) {
        self.tail.clear();
        self.jumped = false;
    }

    /// Whether the settled state has to be saved: too much stands beside the saved one.
    pub(crate) fn wants_state_saved(&self) -> bool {
        self.jumped || self.tail.len() >= TAIL_LINES || self.tail.iter().map(|e| e.body.len()).sum::<usize>() > TAIL_BYTES
    }

    /// About how many bytes the own steps have that are not in the log.
    pub(crate) fn waiting_bytes(&self) -> usize {
        self.pending.changes.iter().map(|c| c.encode().len()).sum()
    }

    /// The settled state, for the device's own copy. Save it before [`saved_steps`](Replica::saved_steps),
    /// and each of the two so that it is there whole or not at all.
    #[must_use]
    pub fn saved_state(&self) -> Vec<u8> {
        self.settled.encode()
    }

    /// What the saved state does not have: the lines read since, the peers' steps, the own steps. With it a
    /// device that starts without a network has everything back. Saved before a step is sent anywhere: a
    /// number that was sent is never given to another step.
    #[must_use]
    pub fn saved_steps(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.num(STEPS_FORMAT);
        w.actor(self.me);
        w.size(self.tail.len());
        for e in &self.tail {
            w.num(e.number);
            w.actor(Actor { person: e.by, session: 0 });
            w.num(e.rights);
            w.bytes(&e.body);
        }
        w.num(u64::from(self.origin.is_some()));
        if let Some(Origin { digest, by }) = &self.origin {
            put_digest(&mut w, digest);
            w.actor(Actor { person: *by, session: 0 });
        }
        w.num(match self.known {
            Known::Itself => 0,
            Known::FromSnapshot => 1,
        });
        // The peers' steps are for the own ones that build on them.
        let live = if self.pending.changes.is_empty() { &[] } else { self.live.as_slice() };
        w.size(live.len());
        live.iter().for_each(|l| w.bytes(&l.change.encode()));
        w.size(self.pending.changes.len() + self.held.len());
        self.pending.changes.iter().chain(&self.held).for_each(|c| w.bytes(&c.encode()));
        w.done()
    }
}

/// Whether the slices a peer sent are the change that is in the log.
fn same_steps(told: &[&Change], change: &Change) -> bool {
    let Some(first) = told.first() else { return false };
    let mut all = Change { ops: Vec::new(), ..(*first).clone() };
    for slice in told {
        if !slice.same_head(change) || slice.start != all.end() {
            return false;
        }
        slice.ops.iter().for_each(|op| all.push(op.clone()));
    }
    all == *change
}

#[cfg(test)]
#[path = "replica_test.rs"]
mod replica_test;
