//! The jobs: made together with the change of the lists, and run as a loop. Each place is read, each thing of the person that it shows is taken away by
//! itself, and it is read again, until a reading that began after the last change shows nothing more ([`super::way`]). No clock and no network in here: the
//! caller passes the time and what a system said.
//!
//! What one round does, in this order:
//!
//! ```text
//! 1  The places follow the workspace: a new server is read too, and one that left the workspace is not asked any more.
//! 2  A place that is due is read. Four things at most run at the same time, and one at each server.
//! 3  What is there and theirs goes, by phase: the administration, sign-ins, keys for orders, SSH keys, sessions, memberships.
//! 4  A place is read again after something was taken away there.
//! 5  When nothing is open any more, every place that was read before the last change is read once more.
//! ```

use crate::{
    access::{
        audit::{Act, Event, MAX_WAITING},
        judge::{self, Judged},
        model::{
            wrote_back, Account, Aside, Book, Cause, EndsBy, Gone, Hand, Holding, Kept, LeftAccount, Names, Phase, Place, Ref, RefKind, Seen, Step, StepState, Stopped, StoppedState,
            Work, MAX_FINISHED, MAX_GONE, MAX_HOLDINGS, MAX_OPEN, MAX_STEPS, MAX_STOPPED, MAX_WAYS,
        },
        plan::{self, Choice, Looks, Places},
        seam::{Off, Take, Taken},
        way::{by_hand, Access, AtPlace, ClosedBy, Decided, End, Job, Known, Next, Standing, State, Way, WayIn, Whose, Word},
    },
    admin_model::{Id, Mailbox, PersonMail, Role, Who, Workspace},
    groups::{GroupCtx, Membership},
    words::{Outcome, Words},
};

/// The most orders and readings that run at the same time.
pub const MAX_RUNNING: usize = 4;
/// The waits between the tries, in seconds. The last one is kept.
const WAITS: [u64; 4] = [60, 300, 900, 3_600];
/// The wait before a place is read again when only a person can close what is open there, for example a server that takes passwords.
const DAY: u64 = 86_400;
/// A try that waits longer than any wait was planned by a clock that was ahead: it is due now.
const LONGEST_WAIT: u64 = DAY + 2 * 3_600;
/// The most reasons that are said when something is still there.
const MAX_WHYS: usize = 3;
/// How many days may lie between two comparisons of the memberships. After more than that the clock may be wrong, and a
/// person says whether it is right before access is taken away.
pub const DAYS_UNASKED: u32 = 31;

/// What a new day means.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayStep {
    /// [`Workspace::follow_days`] needs no question.
    Follow,
    /// The day is so much later than the last one (`before`) that the clock of this computer may be ahead, and `people` would lose access.
    Ask { before: u32, people: usize },
}

/// What only one worker at a time may work on. Two at one server undo each other: both read a list, take
/// something out and put the whole list back. The administration of a mail server restarts it.
fn bench(place: &Place) -> Place {
    match place {
        Place::MailAdmin { server } => Place::Mail { server: server.clone() },
        Place::Previews { host, network } => Place::Site { host: host.clone(), network: network.clone() },
        other => other.clone(),
    }
}

/// What a worker is to do for a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub job: Id,
    pub what: StartWhat,
}

/// What the worker calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartWhat {
    Take(Take),
    /// `turn` is [`Job::turn`] now. `day` is the day by which the lists of the workspace are judged.
    Look { place: Place, turn: u32, day: u32 },
    Hours { step: u32, place: Place, hours: u64 },
}

impl StartWhat {
    #[must_use]
    pub fn place(&self) -> &Place {
        match self {
            StartWhat::Take(take) => &take.place,
            StartWhat::Look { place, .. } | StartWhat::Hours { place, .. } => place,
        }
    }
}

/// What the worker brought back. It says what it was, so that an answer that comes late is known as one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
    Take { place: Place, result: Result<Taken, Off> },
    Look { place: Place, turn: u32, day: u32, result: Result<Seen, Off> },
    Hours { step: u32, result: Result<Vec<String>, Off> },
}

/// The wait after the try with this number (from 1).
fn wait_after(tries: u32) -> u64 {
    WAITS[usize::try_from(tries.saturating_sub(1)).unwrap_or(usize::MAX).min(WAITS.len() - 1)]
}

/// When a place or a thing is tried again after an answer that was none.
fn next_after(off: &Off, tries: u32, now: u64) -> Next {
    if off.again { Next::At(now.saturating_add(wait_after(tries))) } else { Next::Rests }
}

fn is_due(next: Next, now: u64) -> bool {
    match next {
        Next::At(at) => at <= now || at > now.saturating_add(LONGEST_WAIT),
        Next::Rests => false,
    }
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// What a new job begins with.
pub(crate) struct New {
    pub(crate) cause: Cause,
    pub(crate) who: Who,
    pub(crate) member: Option<String>,
    pub(crate) name: String,
    pub(crate) admin: bool,
    pub(crate) successor: Option<String>,
    pub(crate) by: String,
    pub(crate) about: Vec<WayIn>,
    pub(crate) decided: Vec<Decided>,
    pub(crate) places: Vec<Place>,
    pub(crate) works: Vec<Work>,
}

impl New {
    /// A job about nobody in particular, which only has steps.
    pub(crate) fn of(cause: Cause, who: Who, name: &str, by: &str) -> New {
        New { cause, who, member: None, name: name.to_string(), admin: false, successor: None, by: by.to_string(), about: Vec::new(), decided: Vec::new(), places: Vec::new(), works: Vec::new() }
    }

    /// The job, with nothing read yet.
    pub(crate) fn job(self, id: Id, now: u64) -> Job {
        let New { cause, who, member, name, admin, successor, by, about, decided, places, works } = self;
        let mut places: Vec<AtPlace> = places.into_iter().map(AtPlace::new).collect();
        places.sort_by_key(|at| (at.place.phase(), at.place.clone()));
        places.dedup_by(|one, other| one.place == other.place);
        let steps = works.into_iter().take(MAX_STEPS).zip(1u32..).map(|(work, id)| Step::new(id, work)).collect();
        Job { id, cause, person: who.id, address: who.address, member, name, successor, admin, by, made_at: now, about, decided, ways: Vec::new(), places, turn: 0, steps, end: End::NotYet, is_address_free: false }
    }
}

// ---- what is next ----

impl Job {
    fn ways_at<'a>(&'a self, place: &'a Place) -> impl Iterator<Item = &'a Way> + 'a {
        self.ways.iter().filter(move |way| way.way.place == *place)
    }

    /// The earliest phase in which something was not tried yet. What comes after it waits, so that nobody with the administrator's password undoes the rest.
    /// A server that is off was tried once, and holds up nobody.
    fn front(&self) -> Option<Phase> {
        let not_read = |at: &&AtPlace| at.stands == Standing::NotRead && at.tries == 0 && at.known == Known::First;
        let places = self.places.iter().filter(not_read).map(|at| if matches!(at.place, Place::Shell { .. }) { Phase::OrderKeys } else { at.place.phase() });
        let ways = self.ways.iter().filter(|way| matches!(way.state, State::There | State::Taking) && way.tries == 0).map(|way| way.way.item.kind.phase());
        let steps = self.steps.iter().filter(|step| step.tries == 0 && matches!(step.work, Work::Hours { .. }) && !step.is_done()).map(|step| step.work.phase());
        places.chain(ways).chain(steps).min()
    }

    /// Whether nothing more is being taken away from which the person could read a new administrator's password or a new preview link.
    fn is_quiet(&self, place: &Place) -> bool {
        let reads_it = |other: &Place| match (place, other) {
            (Place::MailAdmin { server }, Place::Shell { server: at } | Place::Mail { server: at }) => at == server,
            // whoever runs a server of the site can make a link
            (Place::Previews { .. }, Place::Shell { .. }) => true,
            _ => false,
        };
        let goes = |way: &Way| match way.state {
            State::There | State::Taking | State::Taken => way.closes == ClosedBy::Order && reads_it(&way.way.place),
            State::Held { .. } | State::Asked | State::Stays { .. } | State::Locked => false,
        };
        let is_unread = |at: &AtPlace| at.stands == Standing::NotRead && at.tries == 0 && reads_it(&at.place);
        !self.ways.iter().any(goes) && !self.places.iter().any(is_unread)
    }

    /// What is next at a place. At most one thing at a time.
    fn next_at(&self, at: &AtPlace, front: Option<Phase>, is_last: bool, today: u32, now: u64) -> Option<StartWhat> {
        let place = &at.place;
        if at.is_gone() || at.reads.is_some() || self.ways_at(place).any(|way| way.state == State::Taking) {
            return None;
        }
        let look = || StartWhat::Look { place: place.clone(), turn: self.turn, day: today };
        // the new one that is there while the person can still read it would be known again at once
        if at.known == Known::Again && !self.is_quiet(place) {
            return None;
        }
        // A reading that is due comes before the next try: the thing can be gone, for example because only the answer to the order was lost.
        if is_due(at.next, now) {
            return Some(look());
        }
        let is_ready = |way: &&Way| {
            way.closes == ClosedBy::Order
                && match &way.state {
                    State::There => way.tries > 0 || front.is_none_or(|front| way.way.item.kind.phase() <= front),
                    State::Held { next, .. } => is_due(*next, now),
                    State::Taking | State::Taken | State::Asked | State::Stays { .. } | State::Locked => false,
                }
        };
        // Everything of one kind goes in one order, and the order names each of them.
        let kind = self.ways_at(place).filter(is_ready).map(|way| way.way.item.kind).min_by_key(|kind| (kind.phase(), *kind));
        if let Some(kind) = kind {
            let ways: Vec<&Way> = self.ways_at(place).filter(is_ready).filter(|way| way.way.item.kind == kind).collect();
            let mut accounts: Vec<String> = ways.iter().flat_map(|way| way.ends.iter().cloned().chain(match way.way.item.kind {
                RefKind::Starts => way.way.item.account().map(str::to_string),
                _ => None,
            })).collect();
            accounts.sort();
            accounts.dedup();
            return Some(StartWhat::Take(Take { place: place.clone(), person: self.who(), items: ways.iter().map(|way| way.way.item.clone()).collect(), accounts }));
        }
        let is_old = matches!(at.stands, Standing::Whole { turn, .. } if turn < self.turn);
        (at.is_stale || (is_last && is_old)).then(look)
    }

    /// What may start now, one thing for each place.
    fn starts(&self, today: u32, now: u64) -> Vec<StartWhat> {
        let mut out: Vec<StartWhat> = Vec::new();
        if !self.is_ended() {
            let (front, is_last) = (self.front(), self.access() == Access::LastReading);
            out.extend(self.places.iter().filter_map(|at| self.next_at(at, front, is_last, today, now)));
        }
        for step in &self.steps {
            let is_ready = match &step.state {
                StepState::Waiting => true,
                StepState::Open { next_at, .. } => *next_at > 0 && is_due(Next::At(*next_at), now),
                StepState::Running | StepState::Done { .. } => false,
            };
            if let (Work::Hours { place, hours }, true) = (&step.work, is_ready) {
                out.push(StartWhat::Hours { step: step.id, place: place.clone(), hours: *hours });
            }
        }
        out
    }

    /// How many things it has in the saved file. One that ended keeps only what a person said stays.
    fn count(&self) -> usize {
        self.ways.len() + self.open_steps().count() + if self.is_ended() { 0 } else { self.places.len() }
    }

    /// A worker has it now.
    fn begin(&mut self, what: &StartWhat) {
        match what {
            StartWhat::Take(take) => {
                for way in self.ways.iter_mut().filter(|way| way.way.place == take.place && take.items.contains(&way.way.item)) {
                    way.state = State::Taking;
                }
            }
            StartWhat::Look { place, turn, .. } => {
                if let Some(at) = self.places.iter_mut().find(|at| at.place == *place) {
                    at.reads = Some(*turn);
                }
            }
            StartWhat::Hours { step, .. } => {
                if let Some(step) = self.steps.iter_mut().find(|one| one.id == *step) {
                    step.state = StepState::Running;
                }
            }
        }
    }
}

/// Puts a question or a task on the list of a job. An open one of the same kind says the newest state. One that was answered is asked again only when there
/// is something new.
fn show(job: &mut Job, hand: Hand) {
    if let Some(step) = job.steps.iter_mut().find(|step| !step.is_done() && matches!(&step.work, Work::Hand(asked) if asked.is_about_the_same(&hand))) {
        step.work = Work::Hand(hand);
        return;
    }
    if !job.steps.iter().any(|step| matches!(&step.work, Work::Hand(asked) if *asked == hand)) && job.steps.len() < MAX_STEPS {
        let id = job.steps.iter().map(|step| step.id).max().unwrap_or(0) + 1;
        job.steps.push(Step::new(id, Work::Hand(hand)));
    }
}

/// Why things are still there after an order, as the server said it.
fn why_not(item: &Ref, taken: &Taken, tries: u32, now: u64) -> State {
    let retry = Next::At(now.saturating_add(wait_after(tries)));
    let back: Vec<Account> = match item.kind {
        // an account that appeared after the first look is named without its keys
        RefKind::SshKey => taken.back.iter().filter(|account| account.keys.is_empty() || account.keys.contains(&item.id)).cloned().collect(),
        _ => Vec::new(),
    };
    let is_in = |items: &[Ref]| items.iter().any(|one| one.same(item));
    let stuck: Vec<&Off> = taken.stuck.iter().filter(|stuck| is_in(&stuck.items) || (stuck.items.is_empty() && !is_in(&taken.gone))).map(|stuck| &stuck.off).collect();
    if back.is_empty() && stuck.is_empty() && !is_in(&taken.left) {
        return State::Taken;
    }
    let next = if back.is_empty() && !is_in(&taken.left) && stuck.iter().all(|off| !off.again) { Next::Rests } else { retry };
    // the one that a person can do something about stands first
    let mut whys: Vec<Words> = (!back.is_empty()).then(|| wrote_back(&back)).into_iter().collect();
    whys.extend(stuck.into_iter().map(|off| off.why.clone()).take(MAX_WHYS));
    if whys.is_empty() {
        whys.push(Words::new("azworkspace-access-open-left"));
    }
    let mut whys = whys.into_iter();
    let why = whys.next().unwrap_or_else(|| Words::new("azworkspace-access-open-left"));
    State::Held { why, also: whys.collect(), next, back }
}

/// It is taken away when it is its turn, or a person does it.
fn there(way: &Way) -> State {
    match way.closes {
        ClosedBy::Order => State::There,
        ClosedBy::APerson => State::Held { why: by_hand(&way.way.item), also: Vec::new(), next: Next::Rests, back: Vec::new() },
    }
}

/// It was taken away and is there again. The first time it goes at once. When something puts it back each time, that does not keep the workers busy.
fn is_back(way: &Way, now: u64) -> State {
    if way.back <= 1 {
        return there(way);
    }
    let next = Next::At(now.saturating_add(wait_after(way.back - 1)));
    State::Held { why: Words::new("azworkspace-access-was-back"), also: Vec::new(), next, back: Vec::new() }
}

/// How a way in stands after a reading that shows it.
fn after_reading(way: &mut Way, whose: Whose, now: u64) {
    way.state = match (whose, std::mem::replace(&mut way.state, State::Asked)) {
        (Whose::Locked, _) => State::Locked,
        (Whose::OfThisComputer, _) => State::Held { why: Words::new("azworkspace-access-hand-own-key"), also: Vec::new(), next: Next::Rests, back: Vec::new() },
        // it was gone a moment ago
        (Whose::Theirs | Whose::Nobodys, State::Taken) => {
            way.back = way.back.saturating_add(1);
            if way.way.item.comes_again() { State::Asked } else { is_back(way, now) }
        }
        // somebody said since the last reading whose it is, or the mailbox lost its lock
        (Whose::Theirs, State::Asked | State::Stays { .. } | State::Locked) => there(way),
        (Whose::Nobodys, State::Locked) => State::Asked,
        (Whose::Theirs | Whose::Nobodys, State::There) => there(way),
        (Whose::Theirs | Whose::Nobodys, state) => state,
        // these two are not put on the list
        (Whose::WithAnother | Whose::SomebodyElses, state) => state,
    };
}

impl Book {
    /// Writes an entry for the log.
    pub fn note(&mut self, at: u64, by: &str, person: &str, act: Act, place: Option<Place>, items: Vec<Ref>, why: Option<Words>) {
        self.log_seq += 1;
        self.log.push(Event { seq: self.log_seq, at, by: by.to_string(), person: person.to_string(), act, place, items, why });
        if self.log.len() > MAX_WAITING {
            // the file could not be written for very long
            self.log.remove(0);
        }
    }

    /// The entries up to `seq` are in the file.
    pub fn logged(&mut self, seq: u64) {
        self.log.retain(|e| e.seq > seq);
    }

    fn next_job_id(&mut self) -> Id {
        self.counter += 1;
        format!("acc-{}", self.counter)
    }

    /// How many things all jobs together have in the saved file, without the job `except`.
    fn count(&self, except: &str) -> usize {
        self.jobs.iter().filter(|job| job.id != except).map(Job::count).sum()
    }

    /// Adds a job. With nothing to do there is none. Finished jobs make room, open ones never do.
    fn add_job(&mut self, new: New, now: u64) -> Outcome<Option<Id>> {
        if new.works.is_empty() && new.places.is_empty() && new.cause != Cause::Removed {
            return Ok(None);
        }
        if self.count("").saturating_add(new.works.len()).saturating_add(new.places.len()) > MAX_OPEN {
            return Err(Words::new("azworkspace-access-limit-jobs").arg("max", MAX_OPEN));
        }
        let mut finished = self.jobs.iter().filter(|j| j.is_done()).count();
        self.jobs.retain(|j| {
            let drop = finished > MAX_FINISHED && j.is_done();
            finished -= usize::from(drop);
            !drop
        });
        let id = self.next_job_id();
        self.note(now, &new.by, &new.who.id, Act::Started, None, Vec::new(), Some(plan::cause_words(&new.cause)));
        self.jobs.push(new.job(id.clone(), now));
        Ok(Some(id))
    }

    /// After a start: what a worker had is waiting again.
    pub fn heal(&mut self) {
        for job in &mut self.jobs {
            for step in job.steps.iter_mut().filter(|step| step.state == StepState::Running) {
                step.state = StepState::Waiting;
            }
            for way in job.ways.iter_mut().filter(|way| way.state == State::Taking) {
                way.state = State::There;
            }
            for at in &mut job.places {
                at.reads = None;
            }
        }
    }

    /// How many things the workers have now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.jobs.iter().map(Job::runs).sum()
    }

    /// What may start now, for all jobs together, the oldest job first.
    fn starts(&self, today: u32, now: u64) -> Vec<Start> {
        let mut free = MAX_RUNNING.saturating_sub(self.running());
        let starting = self.stopped.iter().filter(|one| one.state == StoppedState::Starts).map(|one| Place::Shell { server: one.server.clone() });
        let steps = self.jobs.iter().flat_map(|job| &job.steps).filter(|step| step.state == StepState::Running).filter_map(|step| step.work.place());
        let ways = self.jobs.iter().flat_map(|job| &job.ways).filter(|way| way.state == State::Taking).map(|way| &way.way.place);
        let looks = self.jobs.iter().flat_map(|job| &job.places).filter(|at| at.reads.is_some()).map(|at| &at.place);
        let mut busy: Vec<Place> = starting.chain(steps.chain(ways).chain(looks).map(bench)).collect();
        let mut out = Vec::new();
        for job in &self.jobs {
            for what in job.starts(today, now) {
                if free == 0 {
                    return out;
                }
                let at = bench(what.place());
                if busy.contains(&at) {
                    continue;
                }
                busy.push(at);
                out.push(Start { job: job.id.clone(), what });
                free -= 1;
            }
        }
        out
    }

    /// Whether something may start now, or ended by itself.
    #[must_use]
    pub fn is_due(&self, now: u64) -> bool {
        let ran_out = |step: &Step| !step.is_done() && matches!(step.work, Work::Hand(Hand::FileLinks { until }) if until <= now);
        // a removal from an earlier version has no places yet
        let is_new = |job: &Job| job.reads() && !job.is_ended() && job.places.is_empty();
        self.jobs.iter().any(|job| is_new(job) || job.steps.iter().any(ran_out)) || !self.starts(self.day, now).is_empty()
    }

    /// Links that ended by themselves are done.
    fn run_out(&mut self, now: u64) {
        let mut ended: Vec<(String, String)> = Vec::new();
        for job in &mut self.jobs {
            for step in job.steps.iter_mut().filter(|s| !matches!(s.state, StepState::Done { .. })) {
                if matches!(step.work, Work::Hand(Hand::FileLinks { until }) if until <= now) {
                    step.state = StepState::Done { at: now, proven: false };
                    ended.push((job.by.clone(), job.person.clone()));
                }
            }
        }
        for (by, person) in ended {
            self.note(now, &by, &person, Act::RanOut, None, Vec::new(), Some(Words::new("azworkspace-access-hand-links")));
        }
    }

    /// "Check again" was pressed: everything that waits is tried now, and each place is read.
    pub fn again(&mut self, job: &str) {
        let Some(job) = self.job_mut(job) else { return };
        for way in job.ways.iter_mut().filter(|way| way.closes == ClosedBy::Order && matches!(way.state, State::Held { .. })) {
            way.state = State::There;
        }
        for at in job.places.iter_mut().filter(|at| !at.is_gone()) {
            at.next = Next::At(0);
        }
        for step in job.steps.iter_mut().filter(|step| matches!(step.state, StepState::Open { .. })) {
            step.state = StepState::Waiting;
        }
    }

    fn remember_gone(&mut self, place: &Place, ways: Vec<Way>, who: &Who, name: &str, lost: bool) {
        for Way { way: WayIn { item, .. }, back, .. } in ways {
            if let Some(known) = self.gone.iter_mut().find(|g| g.place == *place && g.item.same(&item)) {
                known.back = known.back.max(back);
                continue;
            }
            // one without the time when it was made can be another one that has its number now
            if !item.kind.is_remembered() || item.id.ends_with("/-") {
                continue;
            }
            if self.gone.len() >= MAX_GONE {
                self.gone.remove(0);
            }
            self.gone.push(Gone { place: place.clone(), item, person: who.id.clone(), address: who.address.clone(), name: name.to_string(), lost, back });
        }
    }

    // ---- what came back from a worker ----

    /// What came of an order. A thing that the system calls gone is not closed by that: the next reading shows whether it is.
    fn finish_take(&mut self, id: &str, place: &Place, mut came: Result<Taken, Off>, now: u64) {
        let Some(job) = self.job(id) else { return };
        // the job went on without this answer, for example because the server left the workspace
        if !job.ways_at(place).any(|way| way.state == State::Taking) {
            return;
        }
        let (by, person) = (job.by.clone(), job.person.clone());
        if let Ok(taken) = &mut came {
            match place {
                Place::Shell { server } => self.remember_stopped(server, std::mem::take(&mut taken.kept), &person),
                Place::Mail { server } => taken.marks.iter().for_each(|(address, mark)| self.set_mark(server, address, mark)),
                _ => {}
            }
        }
        let Some(job) = self.job_mut(id) else { return };
        // a reading that began before says nothing about the end any more
        job.turn = job.turn.saturating_add(1);
        let mut open: Vec<(Words, Vec<Ref>)> = Vec::new();
        for way in job.ways.iter_mut().filter(|way| way.way.place == *place && way.state == State::Taking) {
            way.tries = way.tries.saturating_add(1);
            way.state = match &came {
                Ok(taken) => why_not(&way.way.item, taken, way.tries, now),
                Err(off) => State::Held { why: off.why.clone(), also: Vec::new(), next: next_after(off, way.tries, now), back: Vec::new() },
            };
            // a server that is off for a week is one entry, not two hundred
            if let State::Held { why, next, .. } = &way.state {
                if way.tries == 1 || *next == Next::Rests {
                    match open.iter_mut().find(|(said, _)| said == why) {
                        Some((_, items)) => items.push(way.way.item.clone()),
                        None => open.push((why.clone(), vec![way.way.item.clone()])),
                    }
                }
            }
        }
        match &mut came {
            Ok(taken) => {
                if let Some(at) = job.places.iter_mut().find(|at| at.place == *place) {
                    at.is_stale = true;
                }
                // "Ends all programs of deploy" counts for one time
                job.decided.retain(|decided| !(decided.way.place == *place && decided.way.item.kind == RefKind::ServerAccount));
                if let Some(what) = taken.left_behind.take() {
                    show(job, Hand::LeftBehind { place: place.clone(), what });
                }
            }
            // the order can have arrived, and only its answer not: the place is read before the next try
            Err(off) => {
                if let Some(at) = job.places.iter_mut().find(|at| at.place == *place) {
                    let tries = at.tries.saturating_add(1);
                    at.next = Next::At(now.saturating_add(if off.again { wait_after(tries) } else { DAY }));
                }
            }
        }
        for (why, items) in open {
            self.note(now, &by, &person, Act::StillOpen, Some(place.clone()), items, Some(why));
        }
    }

    fn finish_hours(&mut self, id: &str, step: u32, came: Result<Vec<String>, Off>, now: u64) {
        let Some(job) = self.job_mut(id) else { return };
        let (by, person) = (job.by.clone(), job.person.clone());
        let Some(entry) = job.steps.iter_mut().find(|one| one.id == step && one.state == StepState::Running) else { return };
        entry.tries = entry.tries.saturating_add(1);
        let retry = now.saturating_add(wait_after(entry.tries));
        let place = entry.work.place().cloned();
        let open = match came {
            Ok(missed) => (!missed.is_empty()).then(|| (Words::new("azworkspace-access-open-missed").arg("names", missed.join(", ")), retry)),
            Err(off) => Some((off.why, if off.again { retry } else { 0 })),
        };
        let first_time = entry.tries == 1;
        match open {
            None => {
                entry.state = StepState::Done { at: now, proven: true };
                self.note(now, &by, &person, Act::TakenAway, place, Vec::new(), None);
            }
            Some((why, next_at)) => {
                entry.state = StepState::Open { why: why.clone(), next_at };
                if first_time || next_at == 0 {
                    self.note(now, &by, &person, Act::StillOpen, place, Vec::new(), Some(why));
                }
            }
        }
    }

    /// The place gave no answer.
    fn not_read(&mut self, id: &str, place: &Place, off: &Off, now: u64) {
        let Some(job) = self.job_mut(id) else { return };
        let (by, person) = (job.by.clone(), job.person.clone());
        let Some(at) = job.places.iter_mut().find(|at| at.place == *place) else { return };
        at.tries = at.tries.saturating_add(1);
        at.is_stale = false;
        // a refusal may end without anybody telling this program
        at.next = Next::At(now.saturating_add(if off.again { wait_after(at.tries) } else { DAY }));
        let stands = Standing::Part { why: vec![off.why.clone()] };
        if at.stands != stands {
            at.stands = stands;
            self.note(now, &by, &person, Act::StillOpen, Some(place.clone()), Vec::new(), Some(off.why.clone()));
        }
    }

    /// Takes in what a reading of a place showed. `turn` is [`Job::turn`] when it began.
    fn take_in(&mut self, id: &str, place: &Place, turn: u32, judged: Judged, now: u64) {
        let of_others = self.count(id);
        let Some(person) = self.job(id).map(|job| job.person.clone()) else { return };
        // what was taken away from the person here before, and how often it was there again
        let earlier: Vec<(Ref, u32)> = self.gone.iter().filter(|gone| gone.place == *place && gone.person == person).map(|gone| (gone.item.clone(), gone.back)).collect();
        let Some(job) = self.job_mut(id) else { return };
        let (by, who, name, lost) = (job.by.clone(), job.who(), job.name.clone(), matches!(job.cause, Cause::Device(_)));
        let Judged { ways: mut found, mut part, tasks } = judged;
        let is_listed = |whose: Whose| match whose {
            Whose::Theirs | Whose::Nobodys | Whose::Locked | Whose::OfThisComputer => true,
            Whose::WithAnother | Whose::SomebodyElses => false,
        };
        // the ones that are on the list already come first, so that the limit cuts none of them off
        found.sort_by_key(|one| job.way(place, &one.item).is_none());
        let elsewhere = job.ways.iter().filter(|way| way.way.place != *place).count();
        let beside = of_others + elsewhere + job.places.len() + job.open_steps().count();
        let room = MAX_WAYS.saturating_sub(elsewhere).min(MAX_OPEN.saturating_sub(beside));
        if found.iter().filter(|one| is_listed(one.whose)).count() > room {
            part.push(Words::new("azworkspace-access-read-many").arg("max", room));
            let mut free = room;
            found.retain(|one| {
                let stays = !is_listed(one.whose) || free > 0;
                free -= usize::from(stays && is_listed(one.whose));
                stays
            });
        }
        let is_whole = part.is_empty();
        let mut is_changed = false;
        let (mut gone, mut locked, mut came_back): (Vec<Way>, Vec<Ref>, Vec<Ref>) = (Vec::new(), Vec::new(), Vec::new());

        let (mut before, others): (Vec<Way>, Vec<Way>) = std::mem::take(&mut job.ways).into_iter().partition(|way| way.way.place == *place);
        job.ways = others;
        for one in found {
            let old = before.iter().position(|way| way.way.item.same(&one.item)).map(|at| before.remove(at));
            if !is_listed(one.whose) {
                // it goes together with another one of the list
                continue;
            }
            let way = match old {
                Some(mut way) => {
                    let was = way.state.clone();
                    (way.way.item, way.ends) = (one.item, one.ends);
                    if way.closes != one.closes {
                        way.closes = one.closes;
                        if way.goes() {
                            way.state = State::There;
                        }
                    }
                    after_reading(&mut way, one.whose, now);
                    match (&was, &way.state) {
                        (State::Locked, State::Locked) => {}
                        (_, State::Locked) => locked.push(way.way.item.clone()),
                        (State::Taken | State::Locked, _) => came_back.push(way.way.item.clone()),
                        _ => {}
                    }
                    way
                }
                None => {
                    let mut way = Way { way: WayIn::new(place, one.item), state: State::Asked, tries: 0, back: 0, ends: one.ends, closes: one.closes };
                    let answer = job.decided.iter().position(|decided| decided.way.same(&way.way)).filter(|_| one.whose == Whose::Nobodys).map(|at| job.decided.remove(at));
                    let times = earlier.iter().find(|(item, _)| item.same(&way.way.item)).map(|(_, times)| *times);
                    match (answer, times) {
                        (Some(Decided { word: Word::Stays, by, at, .. }), _) => way.state = State::Stays { by, at },
                        (Some(Decided { word: Word::Goes, .. }), _) => after_reading(&mut way, Whose::Theirs, now),
                        (None, Some(times)) => {
                            way.back = times.saturating_add(1);
                            // a job that begins because of it has said so already
                            if job.cause != Cause::CameBack {
                                came_back.push(way.way.item.clone());
                            }
                            if one.whose == Whose::Theirs {
                                way.state = is_back(&way, now);
                            }
                        }
                        (None, None) => after_reading(&mut way, one.whose, now),
                    }
                    way
                }
            };
            job.ways.push(way);
        }
        // what the place does not show any more
        for mut way in before {
            if is_whole {
                if way.state != State::Taken {
                    // somebody else took it away, or it ended by itself
                    is_changed = true;
                }
                if way.goes() {
                    gone.push(way);
                }
                continue;
            }
            // one server of a site has the new list, and another one gave no answer
            if way.state == State::Taken && way.way.item.kind.is_on_many() {
                let why = part.first().cloned().unwrap_or_else(Seen::cut);
                way.state = State::Held { why, also: Vec::new(), next: Next::At(now.saturating_add(wait_after(way.tries))), back: Vec::new() };
            }
            job.ways.push(way);
        }

        let closed = |kinds: &[RefKind]| gone.iter().map(|way| &way.way.item).chain(&locked).any(|item| kinds.contains(&item.kind));
        if closed(&[RefKind::SshKey, RefKind::OrderKey, RefKind::Session]) {
            // until a moment ago the person could still change what was asked about
            for way in job.ways.iter_mut().filter(|way| way.way.place == *place && matches!(way.way.item.kind, RefKind::Starts | RefKind::KeySource)) {
                if matches!(way.state, State::Stays { .. }) {
                    way.state = State::Asked;
                    is_changed = true;
                }
            }
        }
        if closed(&[RefKind::SshKey, RefKind::OrderKey, RefKind::Session, RefKind::Starts, RefKind::Mailbox]) {
            read_again_without_owner(job, place);
        }
        if let Some(at) = job.places.iter_mut().find(|at| at.place == *place) {
            let waits_for_a_person = |way: &Way| way.way.place == *place && matches!(way.state, State::Asked | State::Held { next: Next::Rests, .. });
            if is_whole {
                is_changed |= !matches!(at.stands, Standing::Whole { .. });
                (at.stands, at.tries, at.is_stale) = (Standing::Whole { turn, at: now }, 0, false);
                at.next = if job.ways.iter().any(waits_for_a_person) { Next::At(now.saturating_add(DAY)) } else { Next::Rests };
            } else {
                (at.tries, at.is_stale) = (at.tries.saturating_add(1), false);
                at.next = Next::At(now.saturating_add(wait_after(at.tries)));
            }
        }
        let is_new_part = !is_whole && job.at(place).is_some_and(|at| at.stands != Standing::Part { why: part.clone() });
        if let (false, Some(at)) = (is_whole, job.places.iter_mut().find(|at| at.place == *place)) {
            at.stands = Standing::Part { why: part.clone() };
        }
        tasks.into_iter().for_each(|hand| show(job, hand));
        if is_changed {
            job.turn = job.turn.saturating_add(1);
        }

        if is_new_part {
            self.note(now, &by, &who.id, Act::StillOpen, Some(place.clone()), Vec::new(), part.into_iter().next());
        }
        if !came_back.is_empty() {
            self.note(now, &by, &who.id, Act::CameBack, Some(place.clone()), came_back, None);
        }
        for item in &locked {
            self.sign_ins_ended(&item.id, &by, now);
        }
        let taken: Vec<Ref> = gone.iter().map(|way| &way.way.item).chain(&locked).cloned().collect();
        if !taken.is_empty() {
            self.holdings.retain(|held| !(held.place == *place && taken.iter().any(|item| item.same(&held.item))));
            let stopped = if taken.iter().any(|item| matches!(item.kind, RefKind::SshKey | RefKind::Starts)) { self.stopped_words(Some(place), &who.id) } else { None };
            self.note(now, &by, &who.id, Act::TakenAway, Some(place.clone()), taken, stopped);
        }
        self.remember_gone(place, gone, &who, &name, lost);
    }

    /// Ends the job when the last reading says so. The words of the page, of the log and of the mail address are the same from then on.
    fn end_if_out(&mut self, id: &str, now: u64) {
        let Some(job) = self.job_mut(id) else { return };
        if job.is_ended() {
            return;
        }
        let (by, person) = (job.by.clone(), job.person.clone());
        let (end, act, why) = match job.access() {
            Access::Open | Access::LastReading | Access::NoPlace => return,
            Access::Out => (End::Out { at: now }, Act::Out, None),
            Access::OutExcept(places) => {
                let why = Words::new("azworkspace-access-out-except").arg("name", &job.name);
                (End::OutExcept { at: now, places }, Act::OutExcept, Some(why))
            }
        };
        job.end = end;
        job.decided.clear();
        // The log has the rest. A place that left the workspace is kept, because it is read when it is there again
        job.places.retain(AtPlace::is_gone);
        job.ways.retain(|way| matches!(way.state, State::Stays { .. }));
        self.note(now, &by, &person, act, None, Vec::new(), why);
    }

    // ---- what a person says ----

    /// The answer of a person about things that may be the person's: they stay, or they go. It counts for exactly these things.
    ///
    /// What an account of a server runs goes together: when one of its programs goes, all of them end.
    ///
    /// # Errors
    ///
    /// One of them is known to be theirs. Whether that is closed says the system that has it, and never a person. Nothing changes then.
    pub fn answer(&mut self, job: &str, ways: &[WayIn], word: Word, by: &str, now: u64) -> Outcome<()> {
        let unknown = || Words::new("azworkspace-model-unknown").arg("what", job);
        let entry = self.job_mut(job).ok_or_else(unknown)?;
        let person = entry.person.clone();
        let is_asked = |way: &Way| matches!(way.state, State::Asked | State::Stays { .. });
        // one that went in the meantime needs no answer
        if entry.ways.iter().any(|way| !is_asked(way) && ways.iter().any(|one| one.same(&way.way))) {
            return Err(Words::new("azworkspace-access-not-by-hand"));
        }
        let successor = entry.successor.clone();
        let accounts: Vec<(Place, String)> = ways.iter().filter(|one| one.item.kind == RefKind::Starts).filter_map(|one| Some((one.place.clone(), one.item.account()?.to_string()))).collect();
        let is_with = |way: &Way| way.way.item.kind == RefKind::Starts && accounts.iter().any(|(place, account)| way.way.place == *place && way.way.item.account() == Some(account.as_str()));
        let mut said: Vec<(Place, Vec<Ref>)> = Vec::new();
        for way in entry.ways.iter_mut().filter(|way| is_asked(way) && (ways.iter().any(|one| one.same(&way.way)) || is_with(way))) {
            match said.iter_mut().find(|(place, _)| *place == way.way.place) {
                Some((_, items)) => items.push(way.way.item.clone()),
                None => said.push((way.way.place.clone(), vec![way.way.item.clone()])),
            }
            way.state = match (word, way.closes) {
                (Word::Stays, _) => State::Stays { by: by.to_string(), at: now },
                (Word::Goes, ClosedBy::Order) => State::There,
                (Word::Goes, ClosedBy::APerson) => State::Held { why: by_hand(&way.way.item), also: Vec::new(), next: Next::Rests, back: Vec::new() },
            };
        }
        if said.is_empty() {
            return Ok(());
        }
        entry.turn = entry.turn.saturating_add(1);
        let came_back = entry.cause == Cause::CameBack;
        // a mailbox stays on the list of the mail server after it was locked. From now on it counts as one of theirs, and the successor gets it
        let is_mailbox = |way: &&WayIn| word == Word::Goes && way.item.kind == RefKind::Mailbox;
        let mailboxes: Vec<WayIn> = said.iter().flat_map(|(place, items)| items.iter().map(move |item| WayIn::new(place, item.clone()))).filter(|way| is_mailbox(&way)).collect();
        entry.about.extend(mailboxes.iter().cloned());
        for WayIn { place, item } in mailboxes {
            if let (Place::Mail { server }, Some(to)) = (&place, &successor) {
                keep(self, server, &item.id, &item.id, to, now);
            }
        }
        for (place, items) in said {
            if word == Word::Stays {
                // it is allowed: from now on it does not count as something that came back
                if came_back {
                    self.gone.retain(|gone| !(gone.place == place && items.iter().any(|item| item.same(&gone.item))));
                }
                self.note(now, by, &person, Act::Spared, Some(place), items, None);
            }
        }
        self.end_if_out(job, now);
        Ok(())
    }

    /// A key is back in its file each time, because a program of the account writes it again. The next order ends all programs of these accounts too, once.
    ///
    /// # Errors
    ///
    /// The place has no such key.
    pub fn end_programs(&mut self, job: &str, place: &Place, by: &str, now: u64) -> Outcome<()> {
        let entry = self.job_mut(job).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", job))?;
        let mut accounts: Vec<Ref> = Vec::new();
        for way in entry.ways.iter_mut().filter(|way| way.way.place == *place) {
            let State::Held { back, .. } = &way.state else { continue };
            let new: Vec<Ref> = back.iter().filter_map(Account::everything).collect();
            if !new.is_empty() {
                way.ends.extend(new.iter().map(|account| account.id.clone()).filter(|account| !way.ends.contains(account)).collect::<Vec<_>>());
                accounts.extend(new);
                way.state = State::There;
            }
        }
        if accounts.is_empty() {
            return Err(Words::new("azworkspace-access-not-by-hand"));
        }
        // a reading before the order says again which accounts end
        for account in accounts {
            let way = WayIn::new(place, account);
            if !entry.decided.iter().any(|decided| decided.way.same(&way)) {
                entry.decided.push(Decided { way, word: Word::Goes, by: by.to_string(), at: now });
            }
        }
        Ok(())
    }

    /// The answer of a person to a question that is about no way in, or that a task at a system that nobody here can read was done.
    ///
    /// # Errors
    ///
    /// The step is about a way in. Whether that is closed says the system that has it, and never a person.
    pub fn confirm(&mut self, job: &str, step: u32, by: &str, now: u64) -> Outcome<()> {
        let unknown = || Words::new("azworkspace-model-unknown").arg("what", job);
        let entry = self.job_mut(job).ok_or_else(unknown)?;
        let person = entry.person.clone();
        let entry = entry.steps.iter_mut().find(|one| one.id == step).ok_or_else(unknown)?;
        let by_hand = || Words::new("azworkspace-access-not-by-hand");
        let Work::Hand(hand) = &entry.work else { return Err(by_hand()) };
        let act = match hand.ends() {
            EndsBy::Answer => Act::Spared,
            EndsBy::Task => Act::SaidDone,
            EndsBy::System | EndsBy::Day => return Err(by_hand()),
        };
        if !entry.is_done() {
            let (words, place) = (hand.words(), entry.work.place().cloned());
            entry.state = StepState::Done { at: now, proven: false };
            self.note(now, by, &person, act, place, Vec::new(), Some(words));
        }
        Ok(())
    }

    /// The mailbox got a new password that ended every sign-in, or it was locked: a lost device opens it no more.
    pub fn sign_ins_ended(&mut self, address: &str, by: &str, now: u64) {
        self.end_device_mail(&|of| same(of, address), by, Act::TakenAway, None, now);
    }

    /// Ends the open steps about the mailbox of a lost device.
    fn end_device_mail(&mut self, is_it: &dyn Fn(&str) -> bool, by: &str, act: Act, why: Option<&Words>, now: u64) {
        let mut over: Vec<(Id, String, Words)> = Vec::new();
        for job in &mut self.jobs {
            for step in &mut job.steps {
                let Work::Hand(hand @ Hand::DeviceMail { address }) = &step.work else { continue };
                if step.is_done() || !is_it(address) {
                    continue;
                }
                over.push((job.id.clone(), job.person.clone(), hand.words()));
                step.state = StepState::Done { at: now, proven: act == Act::TakenAway };
            }
        }
        for (job, person, words) in over {
            self.note(now, by, &person, act, None, Vec::new(), Some(why.cloned().unwrap_or(words)));
            self.end_if_out(&job, now);
        }
    }

    /// Says whose a thing is (an empty person: nobody's any more). When that person has left, or is
    /// leaving, the thing is taken away with the rest of the job.
    ///
    /// # Errors
    ///
    /// There are too many ([`MAX_HOLDINGS`]).
    pub fn assign(&mut self, place: &Place, item: Ref, person: &str, device: &str, by: &str, now: u64) -> Outcome<()> {
        if !person.trim().is_empty() && self.holdings.iter().filter(|h| !(h.place == *place && h.item.same(&item))).count() >= MAX_HOLDINGS {
            return Err(Words::new("azworkspace-access-limit-holdings").arg("max", MAX_HOLDINGS));
        }
        self.holdings.retain(|h| !(h.place == *place && h.item.same(&item)));
        // somebody says whose it is now: what was taken away before does not count against it
        self.gone.retain(|g| !(g.place == *place && g.item.same(&item)));
        if !person.trim().is_empty() {
            let (device, _) = crate::limits::cap_text(device.trim(), 60, "azworkspace-limit-name");
            self.note(now, by, person, Act::Assigned, Some(place.clone()), vec![item.clone()], None);
            self.holdings.push(Holding { person: person.to_string(), place: place.clone(), item: item.clone(), device });
        }
        // whose it is counts for every removal that asks about it
        for job in self.jobs.iter_mut().filter(|job| !job.is_ended()) {
            if job.person != person {
                job.about.retain(|way| !way.is(place, &item));
            }
            for at in job.places.iter_mut().filter(|at| at.place == *place && !at.is_gone()) {
                at.next = Next::At(0);
            }
        }
        let Some(job) = self.jobs.iter_mut().rev().find(|j| j.cause == Cause::Removed && j.person == person) else { return Ok(()) };
        // a mailbox is locked and not deleted: the successor gets it
        if let (RefKind::Mailbox, Place::Mail { server }) = (item.kind, place) {
            if let (Some(to), false) = (job.successor.clone(), self.kept.iter().any(|k| same(&k.address, &item.id))) {
                self.kept.push(Kept { address: item.id.clone(), name: item.id.clone(), server: server.clone(), successor: to, since: now, is_handed_over: false });
            }
        }
        // the holding goes when the thing does, and it is theirs all the same
        let way = WayIn::new(place, item);
        if !job.about.iter().any(|one| one.same(&way)) {
            job.about.push(way);
        }
        job.end = End::NotYet;
        job.turn = job.turn.saturating_add(1);
        match job.places.iter_mut().find(|at| at.place == *place) {
            Some(at) if at.is_gone() => {}
            Some(at) => at.next = Next::At(0),
            None => job.places.push(AtPlace::new(place.clone())),
        }
        Ok(())
    }

    /// Compares a look with what was taken away before. A thing of somebody who left that is back (a server
    /// from an old copy) goes again by itself: it was decided once. It is asked about when the person is still
    /// here, or when it is a machine: those are known by a name that another one may have now ([`judge`]).
    /// Things of a person who should have access here again are left alone and forgotten. Returns
    /// whether something came back.
    pub fn recheck(&mut self, ws_wants: &dyn Fn(&Who, &Place) -> bool, place: &Place, seen: &Seen, now: u64) -> bool {
        let mut back: Vec<(Who, String, Vec<Ref>)> = Vec::new();
        let mut forget: Vec<Ref> = Vec::new();
        for gone in self.gone.iter().filter(|g| g.place == *place) {
            let Some(entry) = seen.entries.iter().find(|e| e.item.same(&gone.item)) else { continue };
            // assigned to somebody else since, or the person may be here again
            let owner = match entry.item.kind {
                // The place names the mailbox that it opens, and not who made it. Its id has the time when it was made, so it is the same one.
                RefKind::AppPassword | RefKind::ApiKey | RefKind::Passkey | RefKind::MailApp | RefKind::MailGrant => self.owner_of(place, &Entry::of(entry.item.clone())),
                _ => self.owner_of(place, entry),
            };
            if !gone.who().is(owner.as_deref().unwrap_or(&gone.person)) || (!gone.lost && ws_wants(&gone.who(), place)) {
                forget.push(gone.item.clone());
                continue;
            }
            match back.iter_mut().find(|(p, _, _)| p.id == gone.person) {
                Some((_, _, items)) => items.push(gone.item.clone()),
                None => back.push((gone.who(), gone.name.clone(), vec![gone.item.clone()])),
            }
        }
        if let Place::Mail { server } = place {
            for kept in self.kept.iter().filter(|kept| kept.server == *server) {
                let Some(entry) = seen.entries.iter().find(|e| e.item.kind == RefKind::Mailbox && same(&e.item.id, &kept.address)) else { continue };
                // without a mark it is not locked yet, and the job that locks it says so
                if self.mark(server, &kept.address).is_some_and(|mark| entry.item.label != mark) {
                    back.push((Who { id: kept.address.clone(), address: Some(kept.address.clone()) }, kept.name.clone(), vec![entry.item.clone()]));
                }
            }
        }
        self.gone.retain(|g| !(g.place == *place && forget.iter().any(|f| f.same(&g.item))));
        let mut opened = false;
        for (person, name, items) in back {
            // a job that reads this place now is enough
            let is_known = |job: &Job, item: &Ref| job.about.iter().any(|way| way.is(place, item)) || job.way(place, item).is_some() || job.who().is(&person.id);
            if self.jobs.iter().filter(|job| !job.is_ended() && job.at(place).is_some()).any(|job| items.iter().all(|item| is_known(job, item))) {
                continue;
            }
            self.note(now, "", &person.id, Act::CameBack, Some(place.clone()), items.clone(), None);
            let mut new = New::of(Cause::CameBack, person, &name, "");
            new.places.push(place.clone());
            new.about.extend(items.into_iter().map(|item| WayIn::new(place, item)));
            opened |= matches!(self.add_job(new, now), Ok(Some(_)));
        }
        opened
    }

    /// What a job took away because it came back is allowed again: it may be given back and stays.
    pub fn allow(&mut self, job: &str, by: &str, now: u64) {
        let Some(found) = self.jobs.iter().find(|j| j.id == job && j.cause == Cause::CameBack) else { return };
        let (person, about) = (found.person.clone(), found.about.clone());
        for at in about.iter().map(|way| way.place.clone()).collect::<std::collections::BTreeSet<Place>>() {
            let items: Vec<Ref> = about.iter().filter(|way| way.place == at).map(|way| way.item.clone()).collect();
            self.gone.retain(|g| !(g.place == at && items.iter().any(|i| i.same(&g.item))));
            self.note(now, by, &person, Act::Spared, Some(at), items, None);
        }
    }

    /// Whether a mailbox is still being locked: by the job of its person, or of somebody who took care of it. A
    /// password given now would be gone at the next try.
    #[must_use]
    pub fn is_locking(&self, address: &str) -> bool {
        self.jobs.iter().filter(|job| !job.is_ended()).any(|job| {
            let is_it = |item: &Ref| item.kind == RefKind::Mailbox && same(&item.id, address);
            let locks = job.ways.iter().any(|way| way.goes() && is_it(&way.way.item));
            let is_theirs = job.cause != Cause::Changed && (job.who().is(address) || job.about.iter().any(|way| is_it(&way.item)));
            let is_unread = |at: &AtPlace| match (&at.place, &at.stands) {
                (Place::Mail { .. }, Standing::NotRead | Standing::Part { .. }) => true,
                (_, Standing::NotRead | Standing::Part { .. } | Standing::Whole { .. } | Standing::Gone { .. }) => false,
            };
            // when the mail server was read, the mailbox is locked or it is on the list
            locks || (is_theirs && job.places.iter().any(is_unread))
        })
    }

    /// The successor got a new password for a kept mailbox. Its mark stays.
    pub fn handed_over(&mut self, address: &str, by: &str, now: u64) {
        let Some(kept) = self.kept.iter_mut().find(|kept| same(&kept.address, address)) else { return };
        kept.is_handed_over = true;
        let (server, address) = (kept.server.clone(), kept.address.clone());
        self.note(now, by, &address, Act::HandedOver, Some(Place::Mail { server }), Vec::new(), None);
    }

    /// The answer of a server names everything it has stopped for the account so far, so it takes the place of an earlier one.
    fn remember_stopped(&mut self, server: &str, asides: Vec<Aside>, person: &str) {
        for Aside { account, programs } in asides {
            self.stopped.retain(|one| one.server != server || one.account != account);
            self.stopped.push(Stopped { server: server.to_string(), account, programs, person: person.to_string(), state: StoppedState::Rests });
        }
        let over = self.stopped.len().saturating_sub(MAX_STOPPED);
        self.stopped.drain(..over);
    }

    /// What was stopped at `place` with the access of the person. `None` when nothing was.
    #[must_use]
    pub fn stopped_words(&self, place: Option<&Place>, person: &str) -> Option<Words> {
        let Some(Place::Shell { server }) = place else { return None };
        let of_them = self.stopped.iter().filter(|one| one.server == *server && one.person == person);
        let names: Vec<&str> = of_them
            .flat_map(|one| match &one.programs {
                Names::Of(names) => names.iter().map(String::as_str).collect::<Vec<_>>(),
                Names::NotKnown => vec![one.account.as_str()],
            })
            .collect();
        (!names.is_empty()).then(|| Words::new("azworkspace-access-stopped").arg("names", names.join(", ")))
    }

    /// The stopped programs that a person may start again. A server where somebody's access is still being taken away is not among them: the next order
    /// there can stop the programs once more. A question does not hold them up.
    #[must_use]
    pub fn may_start(&self) -> Vec<&Stopped> {
        let is_open = |server: &str| {
            let is_it = |place: &Place| matches!(place, Place::Shell { server: at } if at == server);
            self.jobs.iter().filter(|job| !job.is_ended()).any(|job| {
                let goes = |way: &Way| is_it(&way.way.place) && way.goes() && way.closes == ClosedBy::Order;
                job.ways.iter().any(goes) || job.places.iter().any(|at| is_it(&at.place) && at.stands == Standing::NotRead)
            })
        };
        self.stopped.iter().filter(|one| !is_open(&one.server)).collect()
    }

    /// "Start again" was pressed. What a job does at this server waits until [`Self::started_again`]: what it stops would be taken for something that runs
    /// again.
    ///
    /// # Errors
    ///
    /// Access is still open at this server, it is being asked already, or nothing is stopped there for the account.
    pub fn start_again(&mut self, server: &str, account: &str) -> Outcome<()> {
        if !self.may_start().iter().any(|one| one.server == server && one.account == account && one.state == StoppedState::Rests) {
            return Err(Words::new("azworkspace-access-start-not-now").arg("name", account));
        }
        for one in self.stopped.iter_mut().filter(|one| one.server == server && one.account == account) {
            one.state = StoppedState::Starts;
        }
        Ok(())
    }

    /// Takes in what came of [`Self::start_again`]: the names of the programs that did not start, or why the server did nothing. They can be started
    /// again later.
    pub fn started_again(&mut self, server: &str, account: &str, came: Result<Vec<String>, Off>, by: &str, now: u64) {
        let Some(at) = self.stopped.iter().position(|one| one.server == server && one.account == account) else { return };
        let one = &mut self.stopped[at];
        one.state = StoppedState::Rests;
        let Ok(left) = came else { return };
        let (person, why) = (one.person.clone(), (!left.is_empty()).then(|| Words::new("azworkspace-access-start-left").arg("names", left.join(", "))));
        if left.is_empty() {
            self.stopped.remove(at);
        } else {
            one.programs = Names::Of(left);
        }
        self.note(now, by, &person, Act::StartedAgain, Some(Place::Shell { server: server.to_string() }), vec![Ref::new(RefKind::ServerAccount, account, "")], why);
    }

    /// Lets a kept mailbox go: its address may be given to a person again, with the mail in it.
    pub fn release(&mut self, address: &str, by: &str, now: u64) {
        for job in self.jobs.iter_mut().filter(|job| job.is_ended() && job.who().is(address)) {
            job.is_address_free = true;
        }
        if let Some(at) = self.kept.iter().position(|k| same(&k.address, address)) {
            let kept = self.kept.remove(at);
            self.forget_mark(&kept.server, &kept.address);
            self.note(now, by, &kept.address, Act::Released, Some(Place::Mail { server: kept.server }), Vec::new(), None);
        }
    }

    /// Answers of somebody who leaves do not count any more from now on: what they said stays is asked again in every open job.
    fn ask_again_after(&mut self, who: &Who) {
        for job in self.jobs.iter_mut().filter(|job| !job.is_ended()) {
            job.decided.retain(|decided| !who.is(&decided.by));
            for way in &mut job.ways {
                if matches!(&way.state, State::Stays { by, .. } if who.is(by)) {
                    way.state = State::Asked;
                    job.turn = job.turn.saturating_add(1);
                }
            }
        }
    }
}

/// A key or a session of the person is gone. With it a new administrator's password of the mail server or a new preview link could be read, so the ones that
/// are there now count as known to the person.
fn read_again_without_owner(job: &mut Job, closed: &Place) {
    if !job.admin {
        return;
    }
    let could_read = |place: &Place| match (place, closed) {
        (Place::MailAdmin { server }, Place::Shell { server: at } | Place::Mail { server: at }) => at == server,
        (Place::Previews { .. }, Place::Shell { .. }) => true,
        _ => false,
    };
    for at in job.places.iter_mut().filter(|at| !at.is_gone() && could_read(&at.place)) {
        // one that was not read at all yet counts all of them anyway
        if at.known != Known::First {
            (at.known, at.stands, at.next) = (Known::Again, Standing::NotRead, Next::At(0));
        }
    }
}

/// What the sheet of a removal says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removal {
    /// The id of the person.
    pub person: String,
    /// Who gets the mailbox and the groups.
    pub successor: Option<String>,
    pub choice: Choice,
}

/// Who gets the mailboxes of somebody who leaves, and where they are.
fn keep(book: &mut Book, server: &str, address: &str, name: &str, successor: &str, now: u64) {
    book.kept.retain(|kept| !same(&kept.address, address));
    // a lock from before, by somebody who had the mailbox earlier, says nothing about the password of the one who leaves now
    book.forget_mark(server, address);
    book.kept.push(Kept { address: address.to_string(), name: name.to_string(), server: server.to_string(), successor: successor.to_string(), since: now, is_handed_over: false });
}

impl Workspace {
    /// Whether the person may be removed by the actor, before anything is planned.
    ///
    /// # Errors
    ///
    /// The person is unknown, the last owner or admin, or the actor.
    pub fn check_removal(&self, c: &GroupCtx<'_>, person: &str) -> Outcome<()> {
        let person = self.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
        // the account that made the workspace and has no entry among the people is an owner
        if self.maker.is_none() && !self.people.iter().any(|p| p.role >= Role::Admin && p.id != person.id) {
            return Err(Words::new("azworkspace-access-last-admin"));
        }
        if person.is(c.actor) {
            return Err(Words::new("azworkspace-access-not-yourself"));
        }
        if person.role == Role::Owner && self.acting_role(c.actor) != Some(Role::Owner) {
            return Err(Words::new("azworkspace-groups-not-allowed"));
        }
        Ok(())
    }

    /// Whether an address is not free for a new person: its mailbox is kept for somebody, or the
    /// access of the person who had it is still being taken away.
    ///
    /// When the mail server left the workspace before anybody could look, the address stays held until a person gives it free ([`Book::release`]). The old
    /// mailbox may still be there, and nobody can lock it.
    #[must_use]
    pub fn address_held(&self, address: &str) -> Option<Words> {
        if let Some(kept) = self.access.kept(address) {
            let name = self.person(&kept.successor).map_or(kept.successor.as_str(), |person| person.name.as_str());
            return Some(Words::new("azworkspace-access-address-kept").arg("address", &kept.address).arg("name", name));
        }
        if self.person(address).is_some() {
            return None;
        }
        // until the places were read, a new person with the address would hide what is left of the one who had it
        let of_them = |job: &&Job| job.cause != Cause::Changed && job.who().is(address);
        if self.access.is_locking(address) || self.access.jobs.iter().filter(of_them).any(|job| job.reads() && !job.is_ended()) {
            return Some(Words::new("azworkspace-access-address-leaving").arg("address", address));
        }
        let was_not_read = |job: &Job| !job.is_address_free && matches!(&job.end, End::OutExcept { places, .. } if places.iter().any(|place| matches!(place, Place::Mail { .. })));
        // the last removal of somebody with this address is the one that counts
        let last = self.access.jobs.iter().rev().find(|job| job.cause == Cause::Removed && job.who().is(address));
        last.is_some_and(was_not_read).then(|| Words::new("azworkspace-access-address-not-checked").arg("address", address))
    }

    /// Removes a person: out of the lists, their groups to a successor, and the job that takes
    /// away the access, all in one change. Nothing changes when it is refused. Returns the job.
    ///
    /// # Errors
    ///
    /// As [`Workspace::check_removal`] and [`Workspace::offboard_person`]; a successor is needed and
    /// none is named (`azworkspace-access-successor-needed`), or the one named cannot be
    /// (`azworkspace-access-successor-wrong`).
    pub fn remove_with_access(&mut self, c: &GroupCtx<'_>, removal: &Removal, places: &Places, now: u64) -> Outcome<Option<Id>> {
        self.check_removal(c, &removal.person)?;
        let person = self.person(&removal.person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", &removal.person))?.clone();
        let who = person.who();
        let successor = match &removal.successor {
            Some(named) => {
                let fine = plan::successors(self, &person.id).into_iter().find(|p| p.is(named)).map(|p| p.id.clone());
                Some(fine.ok_or_else(|| Words::new("azworkspace-access-successor-wrong"))?)
            }
            None if plan::needs_successor(self, &person.id, c.today) => return Err(Words::new("azworkspace-access-successor-needed")),
            None => None,
        };
        let mut new = plan::removal_of(self, &person, &removal.choice, places, c.actor, now);
        new.successor.clone_from(&successor);
        let mut next = self.clone();
        let handed = next.offboard_person(c, &person.id)?;
        if let Some(to) = &successor {
            for (group, _) in handed.handed_over.iter().filter(|(_, to)| to.is_none()) {
                next.groups.memberships.retain(|m| !(m.group == *group && m.person == *to));
                next.groups.memberships.push(Membership { group: group.clone(), person: to.clone(), role: plan::SUCCESSOR_ROLE, added_by: self.person(c.actor).map(|actor| actor.id.clone()).unwrap_or_default(), added_on: c.today, expires_on: None });
            }
        }
        let mailbox = person.mail.as_ref().filter(|mail| mail.mailbox != Mailbox::No);
        if let (Some(address), Some(server)) = (mailbox.and_then(PersonMail::address), mailbox.and_then(|mail| plan::mail_server(self, mail.domain.name()?))) {
            // it is locked now, whatever a lock from before wrote into it
            next.access.forget_mark(&server, &address);
            if let Some(to) = &successor {
                keep(&mut next.access, &server, &address, &person.name, to, now);
            }
        }
        // the mailboxes they took care of go on to the successor, with a new lock
        for server in self.servers.iter().map(|s| s.id.clone()) {
            for shared in plan::cared_for(&self.access, &who, &server) {
                next.access.forget_mark(&server, &shared.id);
                let Some(to) = &successor else { continue };
                let name = next.access.kept(&shared.id).map_or_else(|| shared.id.clone(), |kept| kept.name.clone());
                keep(&mut next.access, &server, &shared.id, &name, to, now);
            }
        }
        for Decided { way, .. } in new.decided.iter().filter(|decided| decided.word == Word::Stays) {
            next.access.note(now, c.actor, &who.id, Act::Spared, Some(way.place.clone()), vec![way.item.clone()], None);
        }
        if let Some(account) = &person.account {
            next.access.leave_account(LeftAccount { account: account.clone(), person: person.id.clone(), name: person.name.clone() });
        }
        next.access.ask_again_after(&who);
        let id = next.access.add_job(new, now)?;
        *self = next;
        Ok(id)
    }

    /// One device of a person is lost: what is on it is taken away, the rest stays.
    ///
    /// # Errors
    ///
    /// Nothing is known to be on the device (`azworkspace-access-device-empty`).
    pub fn lose_device(&mut self, c: &GroupCtx<'_>, person: &str, device: &str, now: u64) -> Outcome<Option<Id>> {
        self.lose_device_at(c, person, device, plan::Sites { looks: &Looks::default(), places: &[], choice: &plan::Choice::default() }, now)
    }

    /// [`Workspace::lose_device`] with the deploy keys that the person made and their computers in the shared workspace. The deploy keys that do not stay get
    /// a new key in their place.
    ///
    /// # Errors
    ///
    /// As [`Workspace::lose_device`].
    pub fn lose_device_at(&mut self, c: &GroupCtx<'_>, person: &str, device: &str, sites: plan::Sites<'_>, now: u64) -> Outcome<Option<Id>> {
        self.can(c, crate::groups::GroupAction::SetMemberRole, None)?;
        let person = self.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?.clone();
        let new = plan::lost_of(self, &person, device, sites, c.actor, now);
        if new.places.is_empty() && new.works.is_empty() {
            return Err(Words::new("azworkspace-access-device-empty").arg("device", device));
        }
        for Decided { way, .. } in new.decided.iter().filter(|decided| decided.word == Word::Stays) {
            self.access.note(now, c.actor, &person.id, Act::Spared, Some(way.place.clone()), vec![way.item.clone()], None);
        }
        self.access.add_job(new, now)
    }

    /// The jobs of a change of a group, a role or a rule: called with the workspace as it was
    /// before, right after the change was made. Returns how many jobs it made.
    ///
    /// # Errors
    ///
    /// There are too many open jobs: the caller goes back to `before`.
    pub fn follow_change(&mut self, before: &Workspace, by: &str, looks: &Looks, places: &[Place], today: u32, now: u64) -> Outcome<usize> {
        let plans = plan::plan_change((before, today), (self, today), looks, places);
        let mut made = self.add_plans(before, plans, by, now)?;
        let mut hours: Vec<Work> = plan::plan_hours(self, &self.access, looks, today).into_iter().map(|(place, hours)| Work::Hours { place, hours }).collect();
        // one that is on its way already is not started twice
        hours.retain(|w| !self.access.jobs.iter().flat_map(|j| &j.steps).any(|s| !s.is_done() && s.work == *w));
        let new = New { works: hours, ..New::of(Cause::Changed, Who::default(), "", by) };
        made += usize::from(self.access.add_job(new, now)?.is_some());
        Ok(made)
    }

    fn add_plans(&mut self, before: &Workspace, plans: Vec<(String, plan::Plan)>, by: &str, now: u64) -> Outcome<usize> {
        let mut made = 0;
        for (person, plan) in plans {
            let (who, name) = before.person(&person).map_or_else(|| (Who { id: person.clone(), address: None }, String::new()), |p| (p.who(), p.name.clone()));
            if plan.admin {
                // what they decided for others does not count any more
                self.access.ask_again_after(&who);
            }
            let new = New { places: plan.places, works: plan.tasks.into_iter().map(Work::Hand).collect(), admin: plan.admin, ..New::of(Cause::Changed, who, &name, by) };
            made += usize::from(self.access.add_job(new, now)?.is_some());
        }
        Ok(made)
    }

    /// What the day `today` means for the memberships that end on a day.
    pub fn day_step(&self, looks: &Looks, places: &[Place], today: u32) -> DayStep {
        let day = self.access.day;
        if day == 0 || today <= day.saturating_add(DAYS_UNASKED) {
            return DayStep::Follow;
        }
        match plan::plan_change((self, day), (self, today), looks, places).len() {
            0 => DayStep::Follow,
            people => DayStep::Ask { before: day, people },
        }
    }

    /// Memberships that ended since the last day this was asked: their access goes, as it was decided
    /// when the day was set. Returns whether anything changed (the day itself is saved too).
    ///
    /// # Errors
    ///
    /// There are too many open jobs: it is asked again.
    pub fn follow_days(&mut self, looks: &Looks, places: &[Place], today: u32, now: u64) -> Outcome<bool> {
        let day = self.access.day;
        if day == today {
            return Ok(false);
        }
        if day > today {
            // the clock was ahead once: from now on the days count again
            self.access.day = today;
            return Ok(true);
        }
        if day > 0 {
            let before = self.clone();
            let plans = plan::plan_change((&before, day), (&before, today), looks, places);
            self.add_plans(&before, plans, "", now)?;
        }
        self.access.day = today;
        Ok(true)
    }

    /// Takes in what a worker brought back.
    pub fn finish_access(&mut self, job: &str, came: Came, now: u64) {
        match came {
            Came::Take { place, result } => self.access.finish_take(job, &place, result, now),
            Came::Hours { step, result } => self.access.finish_hours(job, step, result, now),
            Came::Look { place, turn, day, result } => self.finish_look(job, &place, turn, day, result, now),
        }
        self.access.end_if_out(job, now);
    }

    /// Takes in a reading of a place: what is theirs goes, what may be theirs is asked about, and what is not there any more is over.
    fn finish_look(&mut self, id: &str, place: &Place, turn: u32, day: u32, came: Result<Seen, Off>, now: u64) {
        let Some(at) = self.access.job_mut(id).and_then(|job| job.places.iter_mut().find(|at| at.place == *place)) else { return };
        // the answer to an earlier question, or the place left the workspace in the meantime
        if at.reads != Some(turn) {
            return;
        }
        at.reads = None;
        let seen = match came {
            Ok(seen) => seen,
            Err(off) => return self.access.not_read(id, place, &off, now),
        };
        // a server that gave no answer can still have one that nobody saw
        if matches!(place, Place::MailAdmin { .. } | Place::Previews { .. }) && seen.part.is_empty() {
            at.known = judge::known_now(at, &seen);
        }
        let Some(job) = self.access.job(id) else { return };
        let judged = judge::ways_in(self, job, place, &seen, day);
        self.access.take_in(id, place, turn, judged, now);
    }

    /// A sign-in that a look found to last longer than the rules allow is made shorter: that was decided when
    /// the rule was set. Nobody loses access by it. Returns whether there is something to do.
    ///
    /// # Errors
    ///
    /// There are too many open steps.
    pub fn enforce(&mut self, looks: &Looks, today: u32, now: u64) -> Outcome<bool> {
        let hours: Vec<Work> = plan::plan_hours(self, &self.access, looks, today)
            .into_iter()
            .map(|(place, hours)| Work::Hours { place, hours })
            .filter(|w| !self.access.jobs.iter().flat_map(|j| &j.steps).any(|s| !s.is_done() && s.work == *w))
            .collect();
        let new = New { works: hours, ..New::of(Cause::Changed, Who::default(), "", "") };
        Ok(self.access.add_job(new, now)?.is_some())
    }

    /// Takes a person away from a place of a group they are not in, after the question.
    ///
    /// # Errors
    ///
    /// There are too many open steps.
    pub fn take_stranger(&mut self, person: &str, place: &Place, looks: &Looks, by: &str, today: u32, now: u64) -> Outcome<Option<Id>> {
        if !plan::strangers(self, &self.access, looks, today).iter().any(|(who, at)| who == person && at == place) {
            return Ok(None);
        }
        let (who, name) = self.person(person).map(|p| (p.who(), p.name.clone())).unwrap_or_default();
        let new = New { places: vec![place.clone()], ..New::of(Cause::Changed, who, &name, by) };
        self.access.add_job(new, now)
    }

    /// What is to be done now, marked as begun. `places` are all of the workspace ([`plan::places`]).
    pub fn next_access(&mut self, places: &Places, today: u32, now: u64) -> Vec<Start> {
        self.access.run_out(now);
        self.follow_places(places, today, now);
        let starts = self.access.starts(today, now);
        for start in &starts {
            if let Some(job) = self.access.job_mut(&start.job) {
                job.begin(&start.what);
            }
        }
        starts
    }

    /// The places of the open jobs follow the workspace. A removal reads every place that there is now. A place that left the workspace is a state of its own:
    /// nobody can ask it, and the job ends without saying that no access is left there. One that is there again is read.
    fn follow_places(&mut self, all: &Places, today: u32, now: u64) {
        let ids: Vec<Id> = self.access.jobs.iter().filter(|job| job.reads() && !matches!(job.end, End::Out { .. })).map(|job| job.id.clone()).collect();
        for id in ids {
            let Some(job) = self.access.job(&id) else { continue };
            let (who, by, is_removal) = (job.who(), job.by.clone(), job.cause == Cause::Removed);
            let should: Vec<Place> = if is_removal { plan::removal_places(self, &who, job.admin, job.member.as_deref(), all) } else { Vec::new() };
            let new: Vec<Place> = should.iter().filter(|place| !job.is_ended() && job.at(place).is_none()).cloned().collect();
            let is_in = |at: &AtPlace| if is_removal { should.contains(&at.place) } else { !plan::is_gone(self, &at.place, all) };
            let back: Vec<Place> = job.places.iter().filter(|at| at.is_gone() && is_in(at)).map(|at| at.place.clone()).collect();
            let left: Vec<Place> = job.places.iter().filter(|at| !at.is_gone() && plan::is_gone(self, &at.place, all)).map(|at| at.place.clone()).collect();
            // whoever was put back into the group while the server was off stays there
            let stays = |at: &&AtPlace| {
                let is_wanted = job.cause == Cause::Changed && plan::wanted_who(self, &self.access, &who, &at.place, today);
                is_wanted && !(job.admin && !plan::is_admin(self, &who.id))
            };
            let regained: Vec<Place> = job.places.iter().filter(|at| !at.is_gone()).filter(stays).map(|at| at.place.clone()).collect();

            let Some(job) = self.access.job_mut(&id) else { continue };
            for place in &back {
                if let Some(at) = job.places.iter_mut().find(|at| at.place == *place) {
                    *at = AtPlace::new(place.clone());
                }
                (job.end, job.turn) = (End::NotYet, job.turn.saturating_add(1));
            }
            job.places.extend(new.into_iter().map(AtPlace::new));
            job.places.sort_by_key(|at| (at.place.phase(), at.place.clone()));
            let mut open: Vec<(Place, Vec<Ref>)> = Vec::new();
            for place in &left {
                let items = job.ways.iter().filter(|way| way.way.place == *place && way.is_open()).map(|way| way.way.item.clone()).collect();
                job.ways.retain(|way| way.way.place != *place);
                if let Some(at) = job.places.iter_mut().find(|at| at.place == *place) {
                    *at = AtPlace { stands: Standing::Gone { at: now }, next: Next::Rests, ..AtPlace::new(place.clone()) };
                }
                open.push((place.clone(), items));
            }
            job.places.retain(|at| !regained.contains(&at.place));
            job.ways.retain(|way| !regained.contains(&way.way.place));
            if is_removal && job.places.is_empty() {
                // the workspace has no place that lets anybody in
                job.end = End::Out { at: now };
                self.access.note(now, &by, &who.id, Act::Out, None, Vec::new(), None);
            }
            for (place, items) in open {
                self.access.note(now, &by, &who.id, Act::StillOpen, Some(place), items, Some(Words::new("azworkspace-access-server-gone")));
            }
            for place in regained {
                self.access.note(now, "", &who.id, Act::Spared, Some(place), Vec::new(), Some(Words::new("azworkspace-access-regained")));
            }
            self.access.end_if_out(&id, now);
        }
        // nobody can lock a mailbox whose server left the workspace
        let lost: Vec<String> = self.access.jobs.iter().flat_map(|job| job.open_steps()).filter_map(|step| if let Work::Hand(Hand::DeviceMail { address }) = &step.work { Some(address.clone()) } else { None }).collect();
        for address in lost {
            let has_server = address.split_once('@').is_some_and(|(_, domain)| plan::mail_server(self, domain).is_some());
            if !has_server {
                let why = Words::new("azworkspace-access-server-gone");
                self.access.end_device_mail(&|of| same(of, &address), "", Act::StillOpen, Some(&why), now);
            }
        }
    }

    /// After a load: what a worker had waits again.
    pub fn heal_access(&mut self) {
        self.access.heal();
    }
}

#[cfg(test)]
#[path = "work_test.rs"]
mod work_test;
