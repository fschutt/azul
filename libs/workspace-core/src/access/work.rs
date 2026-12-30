//! The jobs: made together with the change of the lists, run step by step, tried again until
//! nothing is left, and opened again when something comes back. No clock and no network in here: the
//! caller passes the time and what a system said.

use crate::{
    access::{
        audit::{Act, Event, MAX_WAITING},
        model::{
            wrote_back, Account, Aside, Book, Cause, EndsBy, Gone, Hand, Holding, Job, Kept, LeftAccount, Names, Phase, Place, Reading, Ref, RefKind, Seen, Step, StepState,
            Stopped, StoppedState, Unread, Work, MAX_FINISHED, MAX_GONE, MAX_HOLDINGS, MAX_OPEN, MAX_STEPS, MAX_STOPPED,
        },
        plan::{self, Choice, Looks},
        seam::{Off, Stuck, Take, Taken},
    },
    admin_model::{Id, Mailbox, PersonMail, Role, Who, Workspace},
    groups::{GroupCtx, Membership},
    words::{Outcome, Words},
};

/// The most steps that run at the same time.
pub const MAX_RUNNING: usize = 4;
/// The waits between the tries, in seconds. The last one is kept.
const WAITS: [u64; 4] = [60, 300, 900, 3_600];
/// A try that waits longer than any wait was planned by a clock that was ahead: it is due now.
const LONGEST_WAIT: u64 = 2 * 3_600;
/// The wait before the places are read again when every place answered and only a person can close what is open, for example a server that takes passwords.
const DAY: u64 = 86_400;
/// The most things that are remembered with a kept mailbox.
const MAX_WITH: usize = 500;
/// The most reasons, and the most names of things, that a step says when access is still open.
const MAX_WHYS: usize = 3;
const MAX_LEFT_NAMES: usize = 5;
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

/// What only one step at a time may work on. Two at one server undo each other: both read a list, take
/// something out and put the whole list back. The administration of a mail server restarts it.
fn bench(place: &Place) -> Place {
    match place {
        Place::MailAdmin { server } => Place::Mail { server: server.clone() },
        Place::Previews { host, network } => Place::Site { host: host.clone(), network: network.clone() },
        other => other.clone(),
    }
}

/// A step a worker is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub job: Id,
    pub step: u32,
    pub what: StartWhat,
}

/// What the worker calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartWhat {
    Take(Take),
    /// A look, to plan a place that gave no answer before.
    Look { place: Place },
    Hours { place: Place, hours: u64 },
    /// One look at each of the places: the end of the job ([`Reading`]). [`Start::step`] is 0, because it belongs to no step.
    Read { number: u32, places: Vec<Place> },
}

/// What the worker brought back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Came {
    Take(Result<Taken, Off>),
    Look(Result<Seen, Off>),
    Hours(Result<Vec<String>, Off>),
    /// The number is the one of [`StartWhat::Read`].
    Read { number: u32, seen: Vec<(Place, Result<Seen, Off>)> },
}

/// The wait after the try with this number (from 1).
fn wait_after(tries: u32) -> u64 {
    WAITS[usize::try_from(tries.saturating_sub(1)).unwrap_or(usize::MAX).min(WAITS.len() - 1)]
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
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

    /// Adds a job. With nothing to do there is none. Finished jobs make room, open ones never do.
    #[allow(clippy::too_many_arguments)]
    fn add_job(&mut self, cause: Cause, who: &Who, name: &str, admin: bool, successor: Option<String>, by: &str, works: Vec<Work>, now: u64) -> Outcome<Option<Id>> {
        if works.is_empty() {
            return Ok(None);
        }
        let open = self.jobs.iter().flat_map(|j| &j.steps).filter(|s| !s.is_done()).count();
        if open.saturating_add(works.len()) > MAX_OPEN {
            return Err(Words::new("azworkspace-access-limit-jobs").arg("max", MAX_OPEN));
        }
        let mut finished = self.jobs.iter().filter(|j| j.is_done()).count();
        self.jobs.retain(|j| {
            let drop = finished > MAX_FINISHED && j.is_done();
            finished -= usize::from(drop);
            !drop
        });
        let id = self.next_job_id();
        let steps = works.into_iter().take(MAX_STEPS).zip(1u32..).map(|(work, id)| Step { id, work, state: StepState::Waiting, tries: 0, more: false }).collect();
        self.note(now, by, &who.id, Act::Started, None, Vec::new(), Some(plan::cause_words(&cause)));
        self.jobs.push(Job {
            id: id.clone(),
            cause,
            person: who.id.clone(),
            address: who.address.clone(),
            name: name.to_string(),
            successor,
            admin,
            by: by.to_string(),
            made_at: now,
            steps,
            reading: Reading::Due,
            readings: 0,
            locked: Vec::new(),
        });
        Ok(Some(id))
    }

    /// After a start: what a worker had is waiting again.
    pub fn heal(&mut self) {
        for job in &mut self.jobs {
            for step in job.steps.iter_mut().filter(|step| step.state == StepState::Running) {
                step.state = StepState::Waiting;
            }
            if matches!(job.reading, Reading::Runs { .. }) {
                job.reading = Reading::Due;
            }
        }
    }

    /// How many steps and readings the workers have now.
    #[must_use]
    pub fn running(&self) -> usize {
        let readings = self.jobs.iter().filter(|j| matches!(j.reading, Reading::Runs { .. })).count();
        self.jobs.iter().flat_map(|j| &j.steps).filter(|s| s.state == StepState::Running).count() + readings
    }

    /// The steps to start now, marked as running. Within a job the order holds: a later phase
    /// starts when every step of the earlier ones was tried once. A server that is off does not hold
    /// up the others.
    pub fn next(&mut self, now: u64) -> Vec<Start> {
        self.run_out(now);
        let mut free = MAX_RUNNING.saturating_sub(self.running());
        let starting = self.stopped.iter().filter(|one| one.state == StoppedState::Starts).map(|one| Place::Shell { server: one.server.clone() });
        let running = self.jobs.iter().flat_map(|j| &j.steps).filter(|s| s.state == StepState::Running).filter_map(|s| s.work.place()).map(bench);
        let mut busy: Vec<Place> = starting.chain(running).collect();
        let mut out = Vec::new();
        for job in &mut self.jobs {
            let phase = job.steps.iter().filter(|s| !matches!(s.work, Work::Hand(_)) && !s.is_done() && s.tries == 0).map(|s| s.work.phase()).min();
            let who = job.who();
            for step in &mut job.steps {
                if free == 0 {
                    return out;
                }
                let due = match &step.state {
                    StepState::Waiting => phase.is_none_or(|p| step.work.phase() <= p),
                    StepState::Open { next_at, .. } => *next_at > 0 && (*next_at <= now || *next_at > now.saturating_add(LONGEST_WAIT)),
                    StepState::Running | StepState::Done { .. } => false,
                };
                let at = step.work.place().map(bench);
                if !due || at.as_ref().is_some_and(|p| busy.contains(p)) {
                    continue;
                }
                let what = match &step.work {
                    Work::Hand(_) => continue,
                    Work::Take { place, items, whole } => StartWhat::Take(Take { place: place.clone(), person: who.clone(), items: items.clone(), whole: *whole }),
                    Work::Look { place, .. } => StartWhat::Look { place: place.clone() },
                    Work::Hours { place, hours } => StartWhat::Hours { place: place.clone(), hours: *hours },
                };
                busy.extend(at);
                step.state = StepState::Running;
                out.push(Start { job: job.id.clone(), step: step.id, what });
                free -= 1;
            }
        }
        out
    }

    /// Whether something may start now, or ended by itself.
    #[must_use]
    pub fn is_due(&self, now: u64) -> bool {
        self.due_at().is_some_and(|at| at <= now)
            || self.jobs.iter().flat_map(|j| &j.steps).any(|s| matches!(s.state, StepState::Open { next_at, .. } if next_at > now.saturating_add(LONGEST_WAIT)))
            || self.jobs.iter().any(|j| j.read_at().is_some_and(|at| is_read_due(at, now)))
    }

    /// When something is due next (seconds since 1970). `None`: nothing waits for a time.
    #[must_use]
    pub fn due_at(&self) -> Option<u64> {
        let steps = self.jobs.iter().flat_map(|j| &j.steps).filter_map(|s| match (&s.state, &s.work) {
            (StepState::Done { .. } | StepState::Running, _) => None,
            (_, Work::Hand(Hand::FileLinks { until })) => Some(*until),
            (_, Work::Hand(_)) => None,
            (StepState::Waiting, _) => Some(0),
            (StepState::Open { next_at, .. }, _) => (*next_at > 0).then_some(*next_at),
        });
        steps.chain(self.jobs.iter().filter_map(Job::read_at)).min()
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

    /// "Check again" was pressed: every open step is tried now, and then the places are read.
    pub fn again(&mut self, job: &str) {
        let Some(job) = self.jobs.iter_mut().find(|j| j.id == job) else { return };
        for step in job.steps.iter_mut().filter(|step| matches!(step.state, StepState::Open { .. })) {
            step.state = StepState::Waiting;
        }
        if matches!(job.reading, Reading::Open { .. }) {
            job.reading = Reading::Due;
        }
    }

    fn remember_gone(&mut self, place: &Place, items: Vec<Ref>, who: &Who, name: &str, lost: bool) {
        for item in items {
            // a mailbox, the administration and the previews stay where they are, locked or new. The ids of a mail
            // server are used again for new things: only the mark of a kept mailbox tells an old copy.
            if !matches!(item.kind, RefKind::SshKey | RefKind::OrderKey | RefKind::SiteMember | RefKind::Machine | RefKind::DriveMember | RefKind::PageSender) {
                continue;
            }
            if self.gone.iter().any(|g| g.place == *place && g.item.same(&item)) {
                continue;
            }
            if self.gone.len() >= MAX_GONE {
                self.gone.remove(0);
            }
            self.gone.push(Gone { place: place.clone(), item, person: who.id.clone(), address: who.address.clone(), name: name.to_string(), lost });
        }
    }

    /// Takes in what a worker brought back. A step that is not running any more (the job went) is left alone. A step is done only when nothing is left and
    /// no machine missed it. The job is over when the places were read after it ([`Workspace::finish_access`]).
    pub fn finish(&mut self, job: &str, step: u32, mut came: Came, now: u64) {
        let Some(found) = self.jobs.iter().find(|j| j.id == job) else { return };
        let (by, person, name, lost) = (found.by.clone(), found.who(), found.name.clone(), matches!(found.cause, Cause::Device(_)));
        let Some(entry) = found.steps.iter().find(|s| s.id == step && s.state == StepState::Running) else { return };
        if let (Came::Take(Ok(taken)), Some(Place::Shell { server })) = (&mut came, entry.work.place().cloned()) {
            self.remember_stopped(&server, std::mem::take(&mut taken.kept), &person.id);
        }
        let Some(entry) = self.step_mut(job, step) else { return };
        entry.tries = entry.tries.saturating_add(1);
        // more was added while it ran: this answer does not speak of it
        let more = std::mem::take(&mut entry.more);
        let place = entry.work.place().cloned();
        let retry = now.saturating_add(wait_after(entry.tries));
        let missed_words = |missed: &[String]| Words::new("azworkspace-access-open-missed").arg("names", missed.join(", "));
        let mut gone = Vec::new();
        let mut marks = Vec::new();
        let mut left_behind = None;
        // what was read before says nothing about a place where something was taken away since
        let is_stale = matches!(came, Came::Take(_));
        // the reason, what else is to be said, when it is tried again, and the accounts that put a key back
        let open: Option<(Words, Vec<Words>, u64, Vec<Account>)> = match came {
            Came::Take(Ok(taken)) => {
                let again = !taken.missed.is_empty() || !taken.left.is_empty() || !taken.back.is_empty() || taken.open.is_some() || taken.stuck.iter().any(|stuck| stuck.off.again);
                let names: Vec<&str> = taken.not_gone().map(|r| if r.label.is_empty() { r.id.as_str() } else { r.label.as_str() }).collect();
                // what a next try can change is said before what waits for a person
                let (passes, waits): (Vec<&Stuck>, Vec<&Stuck>) = taken.stuck.iter().partition(|stuck| stuck.off.again);
                // the one that a person can do something about stands first
                let mut whys: Vec<Words> = (!taken.back.is_empty()).then(|| wrote_back(&taken.back)).into_iter().collect();
                whys.extend((!taken.missed.is_empty()).then(|| missed_words(&taken.missed)));
                whys.extend(passes.into_iter().chain(waits).map(|stuck| stuck.off.why.clone()).take(MAX_WHYS));
                if !names.is_empty() {
                    let some = names.iter().take(MAX_LEFT_NAMES).copied().collect::<Vec<&str>>().join(", ");
                    whys.push(Words::new("azworkspace-access-open-left").arg("count", names.len()).arg("names", some));
                }
                whys.extend(taken.open);
                gone = taken.gone;
                marks = taken.marks;
                left_behind = taken.left_behind;
                let mut whys = whys.into_iter();
                // a refusal waits for a person, who changes something and has it checked again
                whys.next().map(|why| (why, whys.collect(), if again { retry } else { 0 }, taken.back))
            }
            Came::Hours(Ok(missed)) => (!missed.is_empty()).then(|| (missed_words(&missed), Vec::new(), retry, Vec::new())),
            // both are taken in by `Workspace::finish_access`: an answer without a plan is asked for again
            Came::Look(Ok(_)) | Came::Read { .. } => Some((Words::new("azworkspace-access-state-waiting"), Vec::new(), retry, Vec::new())),
            Came::Take(Err(off)) | Came::Look(Err(off)) | Came::Hours(Err(off)) => Some((off.why, Vec::new(), if off.again { retry } else { 0 }, Vec::new())),
        };
        let first_time = entry.tries == 1;
        match open {
            None if more => entry.state = StepState::Waiting,
            None => {
                entry.state = StepState::Done { at: now, proven: true };
                let stopped = self.stopped_words(place.as_ref(), &person.id);
                self.note(now, &by, &person.id, Act::TakenAway, place.clone(), gone.clone(), stopped);
            }
            Some((why, also, next_at, back)) => {
                let new = !matches!(&entry.state, StepState::Open { why: old, .. } if *old == why);
                entry.state = StepState::Open { why: why.clone(), also, next_at, back };
                // a server that is off for a week is one entry, not two hundred
                if first_time || (new && next_at == 0) || !gone.is_empty() {
                    self.note(now, &by, &person.id, Act::StillOpen, place.clone(), gone.clone(), Some(why));
                }
            }
        }
        if let Some(entry) = self.jobs.iter_mut().find(|j| j.id == job) {
            if is_stale {
                entry.reading = Reading::Due;
            }
            if let (Some(place), Some(what)) = (&place, left_behind) {
                show(entry, Hand::LeftBehind { place: place.clone(), what });
            }
            for (address, mark) in &marks {
                entry.locked.retain(|(known, _)| !same(known, address));
                entry.locked.push((address.clone(), mark.clone()));
            }
        }
        if let Some(place) = place {
            for (address, mark) in marks {
                if let Some(kept) = self.kept.iter_mut().find(|k| same(&k.address, &address)) {
                    kept.mark = mark;
                    if person.is(&address) {
                        kept.with = gone.iter().filter(|g| matches!(g.kind, RefKind::AppPassword | RefKind::ApiKey | RefKind::MailApp)).take(MAX_WITH).cloned().collect();
                    }
                }
            }
            self.holdings.retain(|h| !(h.place == place && gone.iter().any(|g| g.same(&h.item))));
            self.remember_gone(&place, gone, &person, &name, lost);
        }
    }

    /// The answer of a person: a thing stays where it is, or a task at a system that nobody here can read was done.
    ///
    /// # Errors
    ///
    /// The step is about a way in. Whether that is closed says the system that has it, and never a person.
    pub fn confirm(&mut self, job: &str, step: u32, by: &str, now: u64) -> Outcome<()> {
        let person = self.job(job).map(|j| j.person.clone()).unwrap_or_default();
        let unknown = || Words::new("azworkspace-model-unknown").arg("what", job);
        let entry = self.step_mut(job, step).ok_or_else(unknown)?;
        let by_hand = || Words::new("azworkspace-access-not-by-hand");
        let Work::Hand(hand) = &entry.work else { return Err(by_hand()) };
        let (words, act) = match hand.ends() {
            EndsBy::Answer => (hand.words(), Act::Spared),
            EndsBy::Task => (hand.words(), Act::SaidDone),
            EndsBy::System | EndsBy::Day => return Err(by_hand()),
        };
        let place = entry.work.place().cloned();
        // "it is allowed": from now on it does not count as something that came back
        let allowed = if let Work::Hand(Hand::Back { place, items }) = &entry.work { Some((place.clone(), items.clone())) } else { None };
        if let Some((at, items)) = &allowed {
            self.gone.retain(|g| !(g.place == *at && items.iter().any(|i| i.same(&g.item))));
        }
        let Some(entry) = self.step_mut(job, step) else { return Ok(()) };
        if !entry.is_done() {
            entry.state = StepState::Done { at: now, proven: false };
            self.note(now, by, &person, act, place, Vec::new(), Some(words));
        }
        // it may have been the last thing that was open: the places say so
        if let Some(entry) = self.jobs.iter_mut().find(|j| j.id == job && matches!(j.reading, Reading::Open { .. })) {
            entry.reading = Reading::Due;
        }
        Ok(())
    }

    /// The mailbox got a new password that ended every sign-in: a lost device opens it no more.
    pub fn sign_ins_ended(&mut self, address: &str, by: &str, now: u64) {
        let mut over = Vec::new();
        for job in &mut self.jobs {
            for step in job.steps.iter_mut().filter(|step| !step.is_done() && matches!(&step.work, Work::Hand(Hand::DeviceMail { address: of }) if same(of, address))) {
                step.state = StepState::Done { at: now, proven: true };
                over.push((job.person.clone(), step.work.clone()));
            }
        }
        for (person, work) in over {
            let why = if let Work::Hand(hand) = &work { Some(hand.words()) } else { None };
            self.note(now, by, &person, Act::TakenAway, None, Vec::new(), why);
        }
    }

    /// Says whose a thing is (an empty person: nobody's any more). When that person has left, or is
    /// leaving, the thing is taken away with the rest of the job.
    ///
    /// # Errors
    ///
    /// There are too many ([`MAX_HOLDINGS`]).
    pub fn assign(&mut self, place: &Place, item: Ref, person: &str, device: &str, by: &str, now: u64) -> Outcome<()> {
        self.holdings.retain(|h| !(h.place == *place && h.item.same(&item)));
        // somebody says whose it is now: what was taken away before does not count against it
        self.gone.retain(|g| !(g.place == *place && g.item.same(&item)));
        if person.trim().is_empty() {
            return Ok(());
        }
        if self.holdings.len() >= MAX_HOLDINGS {
            return Err(Words::new("azworkspace-access-limit-holdings").arg("max", MAX_HOLDINGS));
        }
        let (device, _) = crate::limits::cap_text(device.trim(), 60, "azworkspace-limit-name");
        self.note(now, by, person, Act::Assigned, Some(place.clone()), vec![item.clone()], None);
        self.holdings.push(Holding { person: person.to_string(), place: place.clone(), item: item.clone(), device });
        if let Some(job) = self.jobs.iter_mut().rev().find(|j| j.cause == Cause::Removed && j.person == person) {
            // a mailbox is locked and not deleted: the successor gets it
            if let (RefKind::Mailbox, Place::Mail { server }, Some(to)) = (item.kind, place, job.successor.clone()) {
                if !self.kept.iter().any(|k| same(&k.address, &item.id)) {
                    self.kept.push(Kept { address: item.id.clone(), name: item.id.clone(), server: server.clone(), successor: to, since: now, mark: String::new(), is_handed_over: false, with: Vec::new() });
                }
            }
            add_items(job, place, vec![item]);
        }
        Ok(())
    }

    /// Compares a look with what was taken away before. A thing of somebody who left that is back (a server
    /// from an old copy) goes again by itself: it was decided once. It is asked about when the person is still
    /// here (`known`), or when it is a machine: those are known by a name that another one may have now.
    /// Things of a person who should have access here again are left alone and forgotten. Returns
    /// whether something came back.
    pub fn recheck(&mut self, ws_wants: &dyn Fn(&Who, &Place) -> bool, known: &dyn Fn(&Who) -> bool, place: &Place, seen: &Seen, now: u64) -> bool {
        let mut back: Vec<(Who, String, Vec<Ref>)> = Vec::new();
        let mut forget: Vec<Ref> = Vec::new();
        for gone in self.gone.iter().filter(|g| g.place == *place) {
            let Some(entry) = seen.entries.iter().find(|e| e.item.same(&gone.item)) else { continue };
            // assigned to somebody else since, or the person may be here again
            let owner = self.owner_of(place, entry).unwrap_or_else(|| gone.person.clone());
            if !gone.who().is(&owner) || (!gone.lost && ws_wants(&gone.who(), place)) {
                forget.push(gone.item.clone());
                continue;
            }
            match back.iter_mut().find(|(p, _, _)| p.id == gone.person) {
                Some((_, _, items)) => items.push(gone.item.clone()),
                None => back.push((gone.who(), gone.name.clone(), vec![gone.item.clone()])),
            }
        }
        for kept in &self.kept {
            let here = matches!(place, Place::Mail { server } if *server == kept.server);
            let Some(entry) = seen.entries.iter().find(|e| here && e.item.kind == RefKind::Mailbox && same(&e.item.id, &kept.address)) else { continue };
            // not locked yet: the step of the lock says so itself
            if !kept.mark.is_empty() && entry.item.label != kept.mark {
                // the whole server is the old copy: what went with the mailbox is back too, under its old ids
                back.push((Who { id: kept.address.clone(), address: Some(kept.address.clone()) }, kept.name.clone(), std::iter::once(entry.item.clone()).chain(kept.with.iter().cloned()).collect()));
            }
        }
        self.gone.retain(|g| !(g.place == *place && forget.iter().any(|f| f.same(&g.item))));
        let mut opened = false;
        for (person, name, items) in back {
            // a job that works on it now is enough
            let busy = self.jobs.iter().filter(|j| j.person == person.id).flat_map(|j| &j.steps).any(|s| !s.is_done() && matches!(&s.work, Work::Take { place: p, .. } | Work::Hand(Hand::Back { place: p, .. }) if p == place));
            if busy {
                continue;
            }
            self.note(now, "", &person.id, Act::CameBack, Some(place.clone()), items.clone(), None);
            let ask = known(&person) || *place == Place::Mesh;
            let works = vec![if ask { Work::Hand(Hand::Back { place: place.clone(), items }) } else { Work::Take { place: place.clone(), items, whole: true } }];
            opened |= matches!(self.add_job(Cause::CameBack, &person, &name, false, None, "", works, now), Ok(Some(_)));
        }
        opened
    }

    /// What a job took away because it came back is allowed again: it may be given back and stays.
    pub fn allow(&mut self, job: &str, by: &str, now: u64) {
        let Some(found) = self.jobs.iter().find(|j| j.id == job && j.cause == Cause::CameBack) else { return };
        let person = found.person.clone();
        let items: Vec<(Place, Vec<Ref>)> = found.steps.iter().filter_map(|s| if let Work::Take { place, items, .. } = &s.work { Some((place.clone(), items.clone())) } else { None }).collect();
        for (place, items) in items {
            self.gone.retain(|g| !(g.place == place && items.iter().any(|i| i.same(&g.item))));
            self.note(now, by, &person, Act::Spared, Some(place), items, None);
        }
    }

    /// Whether a mailbox is still being locked: by the job of its person, or of somebody who took care of it. A
    /// password given now would be gone at the next try.
    #[must_use]
    pub fn is_locking(&self, address: &str) -> bool {
        self.jobs.iter().any(|j| {
            j.steps.iter().filter(|s| !s.is_done()).any(|s| match &s.work {
                Work::Take { place: Place::Mail { .. }, items, .. } | Work::Look { place: Place::Mail { .. }, items } => j.who().is(address) || items.iter().any(|i| i.kind == RefKind::Mailbox && same(&i.id, address)),
                _ => false,
            })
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

    /// The stopped programs that a person may start again. A server where somebody's access is still open is not among them: the next try there stops
    /// the programs once more.
    #[must_use]
    pub fn may_start(&self) -> Vec<&Stopped> {
        let is_open = |server: &str| {
            self.jobs.iter().flat_map(|j| &j.steps).filter(|s| !s.is_done()).any(|s| match &s.work {
                Work::Take { place, .. } | Work::Look { place, .. } => matches!(place, Place::Shell { server: at } if at == server),
                Work::Hours { .. } | Work::Hand(_) => false,
            })
        };
        self.stopped.iter().filter(|one| !is_open(&one.server)).collect()
    }

    /// "Start again" was pressed. A step at this server waits until [`Self::started_again`]: what it stops would be taken for something that runs again.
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
        if let Some(at) = self.kept.iter().position(|k| same(&k.address, address)) {
            let kept = self.kept.remove(at);
            self.note(now, by, &kept.address, Act::Released, Some(Place::Mail { server: kept.server }), Vec::new(), None);
        }
    }
}

/// Adds things to the step of a place, and does the step again. A place that has none gets one.
fn add_items(job: &mut Job, place: &Place, new: Vec<Ref>) {
    for step in &mut job.steps {
        if let Work::Take { place: p, items, .. } | Work::Look { place: p, items } = &mut step.work {
            if p == place {
                let new: Vec<Ref> = new.into_iter().filter(|item| !items.iter().any(|known| known.same(item))).collect();
                items.extend(new);
                if step.state == StepState::Running {
                    step.more = true;
                } else {
                    step.state = StepState::Waiting;
                }
                return;
            }
        }
    }
    let id = job.steps.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    job.steps.push(Step { id, work: Work::Take { place: place.clone(), items: new, whole: true }, state: StepState::Waiting, tries: 0, more: false });
}

/// Puts a question or a task on the list of a job. An open one of the same kind says the newest state. One that was answered is asked again only when there
/// is something new.
fn show(job: &mut Job, hand: Hand) {
    let is_same = |step: &Step| matches!(&step.work, Work::Hand(asked) if asked.is_about_the_same(&hand));
    if let Some(step) = job.steps.iter_mut().find(|step| is_same(step) && !step.is_done()) {
        step.work = Work::Hand(hand);
        return;
    }
    let by_system = hand.ends() == EndsBy::System;
    match job.steps.iter_mut().find(|step| matches!(&step.work, Work::Hand(asked) if asked.covers(&hand))) {
        // a server that takes passwords again
        Some(step) if by_system => step.state = StepState::Waiting,
        Some(_) => {}
        None => {
            let id = job.steps.iter().map(|s| s.id).max().unwrap_or(0) + 1;
            job.steps.push(Step { id, work: Work::Hand(hand), state: StepState::Waiting, tries: 0, more: false });
        }
    }
}

/// Whether a reading that waits until `at` is due. One that waits for longer than any wait was planned by a clock that was ahead.
fn is_read_due(at: u64, now: u64) -> bool {
    at <= now || at > now.saturating_add(DAY + LONGEST_WAIT)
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
    #[must_use]
    pub fn address_held(&self, address: &str) -> Option<Words> {
        if let Some(kept) = self.access.kept(address) {
            let name = self.person(&kept.successor).map_or(kept.successor.as_str(), |person| person.name.as_str());
            return Some(Words::new("azworkspace-access-address-kept").arg("address", &kept.address).arg("name", name));
        }
        // until the places were read, a new person with the address would hide what is left of the one who had it
        let is_open = |j: &Job| {
            let is_unread = j.takes() && matches!(j.reading, Reading::Due | Reading::Runs { .. });
            is_unread || !j.unread().is_empty() || j.steps.iter().any(|s| s.takes() && !s.is_done())
        };
        let leaving = self.access.jobs.iter().any(|j| j.cause != Cause::Changed && j.who().is(address) && is_open(j));
        ((leaving || self.access.is_locking(address)) && self.person(address).is_none()).then(|| Words::new("azworkspace-access-address-leaving").arg("address", address))
    }

    /// Removes a person: out of the lists, their groups to a successor, and the job that takes
    /// away the access, all in one change. Nothing changes when it is refused. Returns the job.
    ///
    /// # Errors
    ///
    /// As [`Workspace::check_removal`] and [`Workspace::offboard_person`]; a successor is needed and
    /// none is named (`azworkspace-access-successor-needed`), or the one named cannot be
    /// (`azworkspace-access-successor-wrong`).
    pub fn remove_with_access(&mut self, c: &GroupCtx<'_>, removal: &Removal, looks: &Looks, places: &[Place], now: u64) -> Outcome<Option<Id>> {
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
        let made = plan::plan_removal(self, &self.access, looks, places, &person.id, &removal.choice, now)?;
        let admin = person.role.allows(crate::admin_model::Action::ManageServers);
        let mut next = self.clone();
        let handed = next.offboard_person(c, &person.id)?;
        if let Some(to) = &successor {
            for (group, _) in handed.handed_over.iter().filter(|(_, to)| to.is_none()) {
                next.groups.memberships.retain(|m| !(m.group == *group && m.person == *to));
                next.groups.memberships.push(Membership { group: group.clone(), person: to.clone(), role: plan::SUCCESSOR_ROLE, added_by: self.person(c.actor).map(|actor| actor.id.clone()).unwrap_or_default(), added_on: c.today, expires_on: None });
            }
        }
        let mailbox = person.mail.as_ref().filter(|mail| mail.mailbox != Mailbox::No);
        if let (Some(to), Some(address), Some(server)) = (&successor, mailbox.and_then(PersonMail::address), mailbox.and_then(|mail| plan::mail_server(self, mail.domain.name()?))) {
            next.access.kept.retain(|k| !same(&k.address, &address));
            next.access.kept.push(Kept { address, name: person.name.clone(), server, successor: to.clone(), since: now, mark: String::new(), is_handed_over: false, with: Vec::new() });
        }
        // the mailboxes they took care of go on to the successor, with a new lock
        for server in self.servers.iter().map(|s| s.id.clone()) {
            for shared in plan::cared_for(&self.access, &who, &server) {
                let Some(to) = &successor else { continue };
                let before = next.access.kept.iter().position(|k| same(&k.address, &shared.id)).map(|at| next.access.kept.remove(at));
                let name = before.map_or_else(|| shared.id.clone(), |k| k.name);
                next.access.kept.push(Kept { address: shared.id.clone(), name, server: server.clone(), successor: to.clone(), since: now, mark: String::new(), is_handed_over: false, with: Vec::new() });
            }
        }
        for (place, entry) in made.foreign.iter().filter(|(_, e)| removal.choice.spare.iter().any(|s| s.same(&e.item))) {
            next.access.note(now, c.actor, &who.id, Act::Spared, Some(place.clone()), vec![entry.item.clone()], None);
        }
        if let Some(account) = &person.account {
            next.access.leave_account(LeftAccount { account: account.clone(), person: person.id.clone(), name: person.name.clone() });
        }
        let id = next.access.add_job(Cause::Removed, &who, &person.name, admin, successor, c.actor, made.steps, now)?;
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

    /// [`Workspace::lose_device`] with the deploy keys that the person made: the ones that were not spared get a new key in their place.
    ///
    /// # Errors
    ///
    /// As [`Workspace::lose_device`].
    pub fn lose_device_at(&mut self, c: &GroupCtx<'_>, person: &str, device: &str, sites: plan::Sites<'_>, now: u64) -> Outcome<Option<Id>> {
        self.can(c, crate::groups::GroupAction::SetMemberRole, None)?;
        let person = self.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?.clone();
        let made = plan::plan_lost(self, &person.id, device, sites);
        if made.steps.is_empty() && made.foreign.is_empty() {
            return Err(Words::new("azworkspace-access-device-empty").arg("device", device));
        }
        for (place, entry) in made.foreign.iter().filter(|(_, e)| sites.choice.spare.iter().any(|s| s.same(&e.item))) {
            self.access.note(now, c.actor, &person.id, Act::Spared, Some(place.clone()), vec![entry.item.clone()], None);
        }
        self.access.add_job(Cause::Device(device.to_string()), &person.who(), &person.name, false, None, c.actor, made.steps, now)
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
        made += usize::from(self.access.add_job(Cause::Changed, &Who::default(), "", false, None, by, hours, now)?.is_some());
        Ok(made)
    }

    fn add_plans(&mut self, before: &Workspace, plans: Vec<(String, plan::Plan)>, by: &str, now: u64) -> Outcome<usize> {
        let mut made = 0;
        for (person, plan) in plans {
            let (who, name) = before.person(&person).map_or_else(|| (Who { id: person.clone(), address: None }, String::new()), |p| (p.who(), p.name.clone()));
            made += usize::from(self.access.add_job(Cause::Changed, &who, &name, false, None, by, plan.steps, now)?.is_some());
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

    /// Takes in what a worker brought back. A place that gave no answer when the job was planned is planned
    /// now that it did: what is theirs there goes, and what a person has to do there comes on the list.
    pub fn finish_access(&mut self, job: &str, step: u32, came: Came, now: u64) {
        let seen = match came {
            Came::Look(Ok(seen)) => seen,
            Came::Read { number, seen } => return self.finish_reading(job, number, &seen, now),
            Came::Take(_) | Came::Look(Err(_)) | Came::Hours(_) => return self.access.finish(job, step, came, now),
        };
        let Some(found) = self.access.job(job) else { return };
        let Some(entry) = found.steps.iter().find(|s| s.id == step && s.state == StepState::Running) else { return };
        let Work::Look { place, items } = entry.work.clone() else { return };
        let (by, person, removed) = (found.by.clone(), found.who(), found.cause == Cause::Removed);
        let leaver = plan::Leaver { who: &person, admin: removed && found.admin };
        let (mut works, foreign) = plan::at_place(self, &self.access, &place, &seen, leaver, &items);
        if !removed {
            // only what is theirs: the rest of the place is not about this change
            works.retain(|w| matches!(w, Work::Take { .. } | Work::Hand(Hand::DriveKey { .. })));
        }
        if !foreign.is_empty() {
            works.push(Work::Hand(Hand::Foreign { place: place.clone(), items: foreign.into_iter().map(|e| e.item).collect() }));
        }
        let Some(found) = self.access.jobs.iter_mut().find(|j| j.id == job) else { return };
        let mut next = found.steps.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let take = works.iter().position(|w| matches!(w, Work::Take { .. })).map(|at| works.remove(at));
        for work in works {
            found.steps.push(Step { id: next, work, state: StepState::Waiting, tries: 0, more: false });
            next += 1;
        }
        let nothing = take.is_none();
        if let Some(entry) = found.steps.iter_mut().find(|s| s.id == step) {
            entry.tries = entry.tries.saturating_add(1);
            entry.more = false;
            match take {
                Some(work) => {
                    entry.work = work;
                    entry.state = StepState::Waiting;
                }
                // it was asked, and nothing of theirs is there
                None => entry.state = StepState::Done { at: now, proven: true },
            }
        }
        if nothing {
            self.access.note(now, &by, &person.id, Act::TakenAway, Some(place), Vec::new(), None);
        }
    }

    /// Takes in the one reading of all places that ends a job. The person is out when each place answered with its whole list and nothing of theirs is in
    /// one. What is there again is taken away once more, and then the places are read again. A place that did not answer is open.
    fn finish_reading(&mut self, job: &str, number: u32, read: &[(Place, Result<Seen, Off>)], now: u64) {
        let Some(found) = self.access.job(job).cloned() else { return };
        // the answer to an earlier one: something was taken away since it began
        let Reading::Runs { number: runs, day } = found.reading else { return };
        if runs != number {
            return;
        }
        let (by, who) = (found.by.clone(), found.who());
        let mut unread: Vec<Unread> = Vec::new();
        let mut back: Vec<(Place, Vec<Ref>)> = Vec::new();
        let mut asks: Vec<Hand> = Vec::new();
        let mut answered: Vec<&Place> = Vec::new();
        for (place, seen) in read {
            let seen = match seen {
                Ok(seen) => seen,
                Err(off) => {
                    unread.push(Unread { place: place.clone(), why: off.why.clone() });
                    continue;
                }
            };
            answered.push(place);
            unread.extend(seen.unread().into_iter().map(|why| Unread { place: place.clone(), why }));
            let left = plan::still_there(self, &found, place, seen, day);
            if found.cause == Cause::Removed {
                let (works, _) = plan::at_place(self, &self.access, place, seen, plan::Leaver { who: &who, admin: found.admin }, &left);
                asks.extend(works.into_iter().filter_map(|work| if let Work::Hand(hand) = work { Some(hand) } else { None }).filter(|hand| hand.shown_at().is_some()));
            }
            if !left.is_empty() {
                back.push((place.clone(), left));
            }
        }
        let Some(entry) = self.access.jobs.iter_mut().find(|j| j.id == job) else { return };
        // what the places do not show any more is over: a server that takes only keys now, an entry that was given to a person
        for step in entry.steps.iter_mut().filter(|step| !step.is_done()) {
            let Work::Hand(hand) = &step.work else { continue };
            let is_over = hand.shown_at().is_some_and(|place| answered.contains(&&place)) && !asks.iter().any(|ask| ask.is_about_the_same(hand));
            if is_over && found.cause == Cause::Removed {
                step.state = StepState::Done { at: now, proven: true };
            }
        }
        asks.into_iter().for_each(|hand| show(entry, hand));
        let is_shown = |step: &Step| matches!(&step.work, Work::Hand(hand) if hand.ends() == EndsBy::System && hand.shown_at().is_some());
        let waits_for_a_server = entry.steps.iter().any(|step| !step.is_done() && is_shown(step));
        let is_clean = back.is_empty() && unread.is_empty() && !waits_for_a_server;
        let next_at = now.saturating_add(if unread.is_empty() { DAY } else { wait_after(number) });
        entry.reading = if is_clean { Reading::Clean { at: now } } else { Reading::Open { unread, at: now, next_at } };
        // the first time at once; a thing that is back each time does not keep the workers busy
        let next_at = if number <= 1 { now } else { now.saturating_add(wait_after(number - 1)) };
        for (place, items) in &back {
            if *place == Place::Mesh {
                // machines are known by a name, and somebody else's may have this one by now
                show(entry, Hand::Back { place: place.clone(), items: items.clone() });
                continue;
            }
            add_items(entry, place, items.clone());
            let taken = entry.steps.iter_mut().find(|step| step.takes() && step.work.place() == Some(place) && step.state == StepState::Waiting);
            if let Some(step) = taken {
                step.state = StepState::Open { why: Words::new("azworkspace-access-was-back"), also: Vec::new(), next_at, back: Vec::new() };
            }
        }
        for (place, items) in back {
            self.access.note(now, &by, &who.id, Act::CameBack, Some(place), items, None);
        }
        if is_clean {
            self.access.note(now, &by, &who.id, Act::Out, None, Vec::new(), None);
        }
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
        Ok(self.access.add_job(Cause::Changed, &Who::default(), "", false, None, "", hours, now)?.is_some())
    }

    /// Takes a person away from a place of a group they are not in, after the question.
    ///
    /// # Errors
    ///
    /// There are too many open steps.
    pub fn take_stranger(&mut self, person: &str, place: &Place, looks: &Looks, by: &str, today: u32, now: u64) -> Outcome<Option<Id>> {
        let works = plan::strangers(self, &self.access, looks, today).into_iter().find(|(p, works)| p == person && works.first().and_then(Work::place) == Some(place)).map(|(_, w)| w).unwrap_or_default();
        let (who, name) = self.person(person).map(|p| (p.who(), p.name.clone())).unwrap_or_default();
        self.access.add_job(Cause::Changed, &who, &name, false, None, by, works, now)
    }

    /// The steps to start now ([`Book::next`]), and the readings of the jobs whose steps have taken everything away. A step of a change whose person may be
    /// there again by now (they were put back into the group while the server was off) is over. `places` are all of the workspace ([`plan::places`]).
    pub fn next_access(&mut self, places: &[Place], today: u32, now: u64) -> Vec<Start> {
        let mut over: Vec<(Id, u32, String, Place)> = Vec::new();
        for job in self.access.jobs.iter().filter(|j| j.cause == Cause::Changed && !j.person.is_empty()) {
            for step in job.steps.iter().filter(|s| matches!(s.state, StepState::Waiting | StepState::Open { .. })) {
                if let Work::Take { place, .. } | Work::Look { place, .. } = &step.work {
                    if plan::wanted(self, &self.access, &job.person, place, today) {
                        over.push((job.id.clone(), step.id, job.person.clone(), place.clone()));
                    }
                }
            }
        }
        for (job, step, person, place) in over {
            if let Some(entry) = self.access.step_mut(&job, step) {
                entry.state = StepState::Done { at: now, proven: false };
            }
            self.access.note(now, "", &person, Act::Spared, Some(place), Vec::new(), Some(Words::new("azworkspace-access-regained")));
        }
        self.leave_gone_servers(now);
        let mut out = self.access.next(now);
        let free = MAX_RUNNING.saturating_sub(self.access.running());
        let ready: Vec<Id> = self.access.jobs.iter().filter(|j| j.read_at().is_some_and(|at| is_read_due(at, now))).map(|j| j.id.clone()).take(free).collect();
        for id in ready {
            let Some(at) = self.access.job(&id).map(|job| plan::reading_places(self, job, places, today)) else { continue };
            let Some(job) = self.access.jobs.iter_mut().find(|j| j.id == id) else { continue };
            if at.is_empty() {
                // no place of this job has a list
                job.reading = Reading::Clean { at: now };
                continue;
            }
            job.readings = job.readings.saturating_add(1);
            job.reading = Reading::Runs { number: job.readings, day: today };
            out.push(Start { job: id, step: 0, what: StartWhat::Read { number: job.readings, places: at } });
        }
        out
    }

    /// Ends the steps at servers that are not in the workspace any more. Nobody can ask such a server: the step and the log say that access there was not
    /// taken away.
    fn leave_gone_servers(&mut self, now: u64) {
        let place_of = |work: &Work| match work {
            Work::Hand(hand) => hand.shown_at(),
            Work::Take { .. } | Work::Look { .. } | Work::Hours { .. } => work.place().cloned(),
        };
        let mut over: Vec<(Id, u32, String, String, Place)> = Vec::new();
        for job in &self.access.jobs {
            for step in job.steps.iter().filter(|step| !matches!(step.state, StepState::Running | StepState::Done { .. })) {
                if let Some(place) = place_of(&step.work).filter(|place| plan::is_server_gone(self, place)) {
                    over.push((job.id.clone(), step.id, job.by.clone(), job.person.clone(), place));
                }
            }
        }
        for (job, step, by, person, place) in over {
            if let Some(entry) = self.access.step_mut(&job, step) {
                entry.state = StepState::Done { at: now, proven: false };
            }
            self.access.note(now, &by, &person, Act::StillOpen, Some(place), Vec::new(), Some(Words::new("azworkspace-access-server-gone")));
        }
    }

    /// Takes away what was asked about: what a place that answered later showed as maybe made by the person for
    /// others, or what was there again. For a key that a program puts back, this also ends all programs of that account.
    pub fn take_foreign(&mut self, job: &str, step: u32) {
        let Some(entry) = self.access.step_mut(job, step).filter(|s| !matches!(s.state, StepState::Running | StepState::Done { .. })) else { return };
        match (&mut entry.work, &entry.state) {
            (Work::Hand(Hand::Foreign { place, items } | Hand::Back { place, items }), _) => {
                entry.work = Work::Take { place: place.clone(), items: items.clone(), whole: false };
                entry.state = StepState::Waiting;
            }
            (Work::Take { items, .. }, StepState::Open { back, .. }) if !back.is_empty() => {
                let new: Vec<Ref> = back.iter().filter_map(Account::everything).filter(|account| !items.iter().any(|item| item.same(account))).collect();
                items.extend(new);
                entry.state = StepState::Waiting;
            }
            _ => {}
        }
    }

    /// After a load: steps that a worker had wait again.
    pub fn heal_access(&mut self) {
        self.access.heal();
    }
}

/// The phase a job is in, for the screen: the first with something open.
#[must_use]
pub fn phase_of(job: &Job) -> Option<Phase> {
    job.steps.iter().filter(|s| !s.is_done()).map(|s| s.work.phase()).min()
}

#[cfg(test)]
#[path = "work_test.rs"]
mod work_test;
