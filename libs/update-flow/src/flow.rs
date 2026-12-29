//! The order of an update, and what happens when it was broken off.
//!
//! known -> tested before -> asked whether it may begin -> closed to the outside -> copy kept -> put in -> tested inside -> opened -> tested from outside -> done.
//!
//! Example: a mail server is closed, copied, and gets its new version. The tests inside fail, so the copy is put back and the server opened again. All
//! mail is still there, because the server was closed since the copy. If the tests fail after the opening, a letter may have arrived that is missing in
//! the copy: the update then asks [`Hands::back_alone`], and a person decides when the answer is `AskFirst`. A part that stays open during the update,
//! like azci ([`Closed::NotNeeded`]), skips the closing and the opening.

use std::{
    sync::mpsc,
    thread::JoinHandle,
    time::Duration,
};

use crate::{
    check::{compare, short, Comparison, Findings, Sides, Worse},
    journal::{Gate, Journal, Place, Stage, Standing},
    lock::Turn,
    said::Said,
};

/// The most time of one stage, whatever its kind says: a copy of much mail takes hours.
pub const MOST_TIME: Duration = Duration::from_secs(12 * 3600);
/// The exit code of a run that was ended because a stage took too long. Its service starts it again, and it takes the other way.
pub const LATE_EXIT: i32 = 75;

/// The four rounds of tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// The old version runs and is open.
    Before,
    /// The new version is in place. It is closed, unless its kind stays open.
    After,
    /// The new version was opened.
    Opened,
    /// The old version is back and open.
    Back,
}

/// Whether somebody outside can reach the part. The answer comes from a connection to the part, for example to port 25 of a mail server.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Closed {
    /// The part refused the connection, or a firewall did.
    Shut(Said),
    /// This kind stays open during an update, with the reason why that is safe.
    NotNeeded(Said),
    /// The part accepted a connection from outside.
    Open(Said),
    /// The question failed: why.
    NotKnown(Said),
}

/// Whether the part answers after it was opened.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Opened {
    Answers,
    /// It was closed the whole time, with proof: the copy is still complete.
    NeverAnswered(Said),
    /// It may have been open for a moment.
    NotKnown(Said),
}

/// Whether the copy may be put back without asking a person, where something may have come in since it was made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum BackAlone {
    /// The copy holds all data of now, for example because the database has the same last entry.
    Yes,
    /// Going back loses the data that these words name, or may lose it.
    AskFirst(Said),
}

/// What a kind of part (azci, a site, a mail server) does in each step. Every step may be called twice: after a power cut the update goes on with the step
/// that was under way. Each step works on this machine alone and returns within its limit. A kind that skips a step still writes the method, with the reason
/// as its answer.
pub trait Hands {
    /// The update begins, or is taken up again: its name and all that is written down about it.
    fn begins(&mut self, journal: &Journal);
    /// How long `stage` may take, at most [`MOST_TIME`].
    fn limit(&self, stage: Stage) -> Duration;
    /// Tests the version that is in place. `before` is what the first round found, empty in the first round itself. Tests from outside are noted as such, and are
    /// left out in [`When::After`] when the part is closed. [`When::Opened`] and [`When::Back`] make all tests of the first round.
    fn test(&mut self, when: When, before: &Findings) -> Findings;
    /// Asked once, after the first tests and before anything is changed. Example: a mail server without a mailbox for tests answers `Err`, because the tests
    /// after the update could then say little about it. `before` is what the first tests found.
    ///
    /// # Errors
    ///
    /// Why the update has to wait. It ends with [`Why::NotReady`], and the old version runs on as it was.
    fn may_begin(&mut self, before: &Findings) -> Result<(), Said>;
    /// Closes the part to the outside, so that the copy made next stays complete. It stays closed over a restart of the machine.
    fn close(&mut self) -> Closed;
    /// Asks whether the part is closed now, with the version that is in place.
    fn closed(&mut self) -> Closed;
    /// Keeps a copy of all that [`Hands::put_in`] changes. The answer names its place.
    ///
    /// # Errors
    ///
    /// The copy failed: why. The update ends and the old version stays.
    fn keep(&mut self) -> Result<String, Said>;
    /// Puts the new version in and starts it, closed when [`Hands::close`] closed it.
    ///
    /// # Errors
    ///
    /// Why. The new version may be in place in part: [`Hands::put_back`] comes next.
    fn put_in(&mut self) -> Result<(), Said>;
    /// Stops the new version and puts the copy back; [`Hands::start_old`] starts it afterwards. The old version may be in place already.
    ///
    /// # Errors
    ///
    /// The old version could not be put back: why.
    fn put_back(&mut self) -> Result<(), Said>;
    /// Starts the old version. It may run already.
    ///
    /// # Errors
    ///
    /// It failed to start: why.
    fn start_old(&mut self) -> Result<(), Said>;
    /// Opens the version that is in place, and asks from outside until it answers or the time is up. Called for parts that were closed.
    fn open(&mut self) -> Opened;
    /// Asked when the new version is not good and something may have come in since the copy.
    fn back_alone(&mut self) -> BackAlone;
    /// The one line that a person types on the machine to take this update up again.
    fn to_type(&self) -> String;
    /// Tells a person that the update keeps trying the same step, for example that the old version fails to start. Called once in an update.
    fn trouble(&mut self, trouble: &Trouble);
    /// The run is over: removes the files that only it needed, like the downloaded version. The copy stays when the new version runs. An end that needs a person ([`End::is_over`] is false) is
    /// handed on here, to whatever tells one.
    fn tidy(&mut self, end: &End);
}

/// The start of a stage at which a person is told.
pub const TOLD_AT: u32 = 3;

/// A stage that was begun again and again and has no other way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub stage: Stage,
    pub starts: u32,
    /// As in [`Hands::to_type`].
    pub to_type: String,
}

/// Why an update went back or stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// The kind of part refused the update before anything was changed ([`Hands::may_begin`]).
    NotReady(Said),
    /// The part could still be reached from outside after it was closed, or the question about it failed.
    NotClosed(Said),
    /// The copy failed.
    NoCopy(Said),
    /// Putting the new version in failed.
    NotPutIn(Said),
    /// These tests are worse than before.
    Worse(Vec<Worse>),
    /// The new version passed the tests inside and gave no answer from outside after it was opened.
    NotOpened(Said),
    /// The update was broken off in this stage.
    BrokenOff(Stage),
    /// This stage took longer than it may, and there was another way.
    Late(Stage),
    /// This stage was begun as often as [`Stage::most_starts`] allows and broke off every time.
    TooOften(Stage),
    /// Writing the record failed, for example on a full disk.
    Disk(String),
    /// An earlier run had decided it, with these words.
    Decided(String),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::NotClosed(why) => write!(f, "it could not be closed to the outside: {why}"),
            Why::NotReady(why) | Why::NoCopy(why) => write!(f, "{why}"),
            Why::NotPutIn(why) => write!(f, "the new version could not be put in: {why}"),
            Why::Worse(worse) => {
                for (at, one) in worse.iter().take(5).enumerate() {
                    write!(f, "{}{one}", if at == 0 { "" } else { "; " })?;
                }
                if worse.len() > 5 {
                    write!(f, "; and {} more", worse.len() - 5)?;
                }
                Ok(())
            }
            Why::NotOpened(why) => write!(f, "the new version did not answer after it was opened: {why}"),
            Why::BrokenOff(stage) => write!(f, "the update was broken off ({})", stage.word()),
            Why::Late(stage) => write!(f, "a step took too long ({})", stage.word()),
            Why::TooOften(stage) => write!(f, "a step was begun {} times and did not end ({})", stage.most_starts(), stage.word()),
            Why::Disk(why) => write!(f, "the record could not be written: {why}"),
            Why::Decided(why) => write!(f, "{why}"),
        }
    }
}

/// Whether the part is open to the outside at the end of a run that needs a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Door {
    Open,
    /// The part is closed to the outside until a person decides.
    Closed,
    NotKnown,
}

/// What going back would lose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loses {
    /// What the kind of part says.
    Said(Said),
    /// All that came in since the new version was opened.
    SinceOpened,
    /// The same, where it is unknown whether something came in.
    PerhapsSinceOpened,
}

impl std::fmt::Display for Loses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Loses::Said(what) => write!(f, "{what}"),
            Loses::SinceOpened => write!(f, "what came in since the new version was opened"),
            Loses::PerhapsSinceOpened => write!(f, "what may have come in since the new version was opened"),
        }
    }
}

/// How an update ended.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum End {
    /// The new version runs and passed every test that the old one passed.
    Done { copy: String, tests: Comparison },
    /// The update stopped before the old version was replaced, and the old version runs.
    StayedOld { why: Why },
    /// The old version runs again, as well as before.
    WentBack { why: Why, tests: Comparison },
    /// The new version is in place and something is wrong with it, and going back would lose `loses`. A person chooses.
    Undecided { why: Why, copy: String, loses: Loses, door: Door, to_type: String },
    /// The old version could not be put back, or it is worse than it was. A person has to look. `copy` is empty when the
    /// update stopped before the copy was made.
    Broken { why: Why, back: String, copy: Option<String>, door: Door, to_type: String },
}

impl End {
    /// The word in the JSON of the command lines.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            End::Done { .. } => "done",
            End::StayedOld { .. } => "stayed-old",
            End::WentBack { .. } => "went-back",
            End::Undecided { .. } => "undecided",
            End::Broken { .. } => "broken",
        }
    }

    /// Whether the update is over. The record of one that waits for a person stays on the disk.
    #[must_use]
    pub const fn is_over(&self) -> bool {
        match self {
            End::Done { .. } | End::StayedOld { .. } | End::WentBack { .. } => true,
            End::Undecided { .. } | End::Broken { .. } => false,
        }
    }
}

/// Whether the record of the update is as it should be.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Record {
    Kept,
    /// The update ended, and writing that down failed: why. The next [`resume`] looks at the update once more.
    NotWritten(String),
}

/// The end with its record and the time of each step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Report {
    pub part: String,
    pub from: String,
    pub to: String,
    pub end: End,
    pub record: Record,
    /// Each stage with the milliseconds that it took.
    pub took: Vec<(Stage, u64)>,
}

/// What is updated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub part: String,
    pub from: String,
    pub to: String,
}

/// Why an update was refused at its start.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotBegun {
    /// One was broken off: it is taken up first ([`resume`]).
    Unfinished(Box<Journal>),
    /// The record of an earlier update cannot be read, so it is unknown which version is in place.
    Unreadable(String),
}

impl std::fmt::Display for NotBegun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotBegun::Unfinished(journal) => write!(f, "the update of {} from {} to {} was broken off ({})", journal.part, journal.from, journal.to, journal.stage.word()),
            NotBegun::Unreadable(why) => write!(f, "it is not known how the last update ended: {why}"),
        }
    }
}

/// What happens to a stage that takes longer than its limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overtime {
    /// Every step of this kind ends by itself in time.
    EndsItself,
    /// The record gets a line about it and this process ends with [`LATE_EXIT`]. Only for a run that its service starts again, and whose children end with it.
    EndsProcess,
}

/// What an update has at hand besides its [`Hands`].
pub struct Bench<'a> {
    pub place: &'a Place,
    /// Milliseconds since 1970.
    pub clock: &'a dyn Fn() -> u64,
    /// Hears of every stage as it begins.
    pub on: &'a mut dyn FnMut(Stage),
    pub overtime: Overtime,
}

/// Ends the process when the stage takes longer than its limit. Dropping it switches it off.
struct Alarm {
    /// Closing it wakes the thread.
    off: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Alarm {
    fn set(place: &Place, journal: &Journal, time: Duration) -> Alarm {
        let (off, wait) = mpsc::channel::<()>();
        let (place, mut journal) = (place.clone(), journal.clone());
        let thread = std::thread::spawn(move || match wait.recv_timeout(time) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                journal.late = true;
                let _ = place.write(&journal); // drop: without the line the stage is begun once more, and those are counted
                std::process::exit(LATE_EXIT);
            }
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
        });
        Alarm { off: Some(off), thread: Some(thread) }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        self.off = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join(); // drop: it only waits
        }
    }
}

/// An update while it is worked on.
struct Work<'a, 'b> {
    journal: Journal,
    hands: &'a mut dyn Hands,
    bench: &'a mut Bench<'b>,
    alarm: Option<Alarm>,
}

/// Since when the new version is in place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Since {
    /// This run put it in a moment ago.
    ThisRun,
    /// The update was broken off after it.
    Earlier,
}

/// Whether a stage that was broken off may be tried once more.
enum Again {
    Try,
    GiveUp(Why),
}

const fn door_of(closed: &Closed) -> Door {
    match closed {
        Closed::Shut(_) => Door::Closed,
        Closed::Open(_) | Closed::NotNeeded(_) => Door::Open,
        Closed::NotKnown(_) => Door::NotKnown,
    }
}

impl Work<'_, '_> {
    /// Writes the stage down, then says it. If writing fails, the update stays in the stage that is
    /// on the disk.
    fn step(&mut self, stage: Stage) -> Result<(), String> {
        self.alarm = None;
        let was = (self.journal.stage, self.journal.starts);
        self.journal.stage = stage;
        self.journal.starts = 1;
        self.journal.late = false;
        self.journal.times.push((stage, (self.bench.clock)()));
        if let Err(why) = self.bench.place.write(&self.journal) {
            (self.journal.stage, self.journal.starts) = was;
            return Err(why);
        }
        self.set_alarm();
        (self.bench.on)(stage);
        Ok(())
    }

    fn set_alarm(&mut self) {
        self.alarm = match self.bench.overtime {
            Overtime::EndsItself => None,
            Overtime::EndsProcess => Some(Alarm::set(self.bench.place, &self.journal, self.hands.limit(self.journal.stage).min(MOST_TIME))),
        };
    }

    /// Counts one more start of the stage that was broken off.
    fn again(&mut self) -> Again {
        let stage = self.journal.stage;
        // a person or a restart of the machine takes up what waited: that is a new try
        let (starts, late) = match self.journal.standing {
            Standing::Runs => (self.journal.starts.saturating_add(1), self.journal.late),
            Standing::Waits => {
                self.journal.alerted = false;
                (1, false)
            }
        };
        self.journal.starts = starts;
        self.journal.late = false;
        self.journal.standing = Standing::Runs;
        let _ = self.bench.place.write(&self.journal); // drop: the stage is still the right one; only the count is old
        self.set_alarm();
        (self.bench.on)(stage);
        let has_other_way = stage.most_starts() < TOLD_AT;
        if !has_other_way && starts >= TOLD_AT && !self.journal.alerted {
            let to_type = self.hands.to_type();
            self.hands.trouble(&Trouble { stage, starts, to_type });
            self.journal.alerted = true;
            let _ = self.bench.place.write(&self.journal); // drop: told twice is better than not told
        }
        if starts > stage.most_starts() {
            Again::GiveUp(Why::TooOften(stage))
        } else if late && has_other_way {
            Again::GiveUp(Why::Late(stage))
        } else {
            Again::Try
        }
    }

    fn end(mut self, end: End) -> Report {
        let now = (self.bench.clock)();
        self.alarm = None;
        let record = if end.is_over() {
            self.bench.place.clear()
        } else {
            self.journal.standing = Standing::Waits;
            self.bench.place.write(&self.journal)
        };
        self.hands.tidy(&end);
        let journal = self.journal;
        let ends = journal.times.iter().skip(1).map(|(_, at)| *at).chain([now]);
        let took = journal.times.iter().zip(ends).map(|((stage, began), ended)| (*stage, ended.saturating_sub(*began))).collect();
        Report { part: journal.part, from: journal.from, to: journal.to, end, record: record.map_or_else(Record::NotWritten, |()| Record::Kept), took }
    }

    fn copy(&self) -> String {
        self.journal.copy.clone().unwrap_or_default()
    }

    /// Whether the part is open now, for an end that needs a person.
    fn door(&mut self) -> Door {
        match self.journal.gate {
            Gate::NotNeeded => Door::Open,
            Gate::NotAsked | Gate::Shut => door_of(&self.hands.closed()),
        }
    }

    fn broken(mut self, why: Why, back: &str) -> Report {
        let door = self.door();
        let copy = self.journal.copy.clone();
        let to_type = self.hands.to_type();
        self.end(End::Broken { why, back: short(back), copy, door, to_type })
    }

    fn undecided(mut self, why: Why, loses: Loses) -> Report {
        let door = self.door();
        let copy = self.copy();
        let to_type = self.hands.to_type();
        self.end(End::Undecided { why, copy, loses, door, to_type })
    }

    /// Everything from the beginning to the end.
    fn forward(mut self) -> Report {
        if let Err(why) = self.step(Stage::Known) {
            return self.end(End::StayedOld { why: Why::Disk(why) });
        }
        self.journal.before = self.hands.test(When::Before, &Findings::default());
        if let Err(why) = self.hands.may_begin(&self.journal.before) {
            return self.end(End::StayedOld { why: Why::NotReady(why) });
        }
        if let Err(why) = self.step(Stage::Closing) {
            return self.end(End::StayedOld { why: Why::Disk(why) });
        }
        // written with the next line; a cut before it finds `NotAsked` and asks the part itself
        match self.hands.close() {
            Closed::NotNeeded(_) => self.journal.gate = Gate::NotNeeded,
            Closed::Shut(_) => self.journal.gate = Gate::Shut,
            Closed::Open(why) | Closed::NotKnown(why) => {
                self.journal.gate = Gate::Shut;
                return self.stay_old(Why::NotClosed(why));
            }
        }
        if let Err(why) = self.step(Stage::Keeping) {
            return self.stay_old(Why::Disk(why));
        }
        match self.hands.keep() {
            Ok(copy) => self.journal.copy = Some(copy),
            Err(why) => return self.stay_old(Why::NoCopy(why)),
        }
        if let Err(why) = self.step(Stage::PuttingIn) {
            self.journal.copy = None;
            return self.stay_old(Why::Disk(why));
        }
        if let Err(why) = self.hands.put_in() {
            return self.go_back(Why::NotPutIn(why));
        }
        if let Err(why) = self.step(Stage::PutIn) {
            // without this line on the disk a power cut now takes a good version back; a full disk is no place for a new version either
            return self.go_back(Why::Disk(why));
        }
        self.judge(Since::ThisRun)
    }

    /// The update stops before the old version was replaced. A part that was closed, or stopped for its copy, is started and opened again.
    fn stay_old(self, why: Why) -> Report {
        match self.journal.gate {
            Gate::NotNeeded => self.end(End::StayedOld { why }),
            Gate::NotAsked | Gate::Shut => self.old_in_place(why),
        }
    }

    /// The new version is in place: tests it, then opens it, or goes back when it is worse than the old one was.
    fn judge(mut self, since: Since) -> Report {
        let (closed, sides) = match self.journal.gate {
            Gate::NotNeeded => (Closed::NotNeeded(Said::Text(String::new())), Sides::Both),
            Gate::NotAsked | Gate::Shut => (self.hands.closed(), Sides::Inside),
        };
        let tests = compare(&self.journal.before, &self.hands.test(When::After, &self.journal.before), sides);
        if !tests.worse.is_empty() {
            return self.not_good(Why::Worse(tests.worse), &closed, since);
        }
        match self.journal.gate {
            Gate::NotNeeded => {
                let copy = self.copy();
                self.end(End::Done { copy, tests })
            }
            Gate::NotAsked | Gate::Shut => {
                self.journal.opened_ms = Some((self.bench.clock)());
                if let Err(why) = self.step(Stage::Opening) {
                    // opened without this line, the next start would take it for closed and put the copy back over what came in
                    self.journal.opened_ms = None;
                    return self.not_good(Why::Disk(why), &closed, since);
                }
                self.open_new()
            }
        }
    }

    /// The new version failed its tests before it was opened.
    fn not_good(mut self, why: Why, closed: &Closed, since: Since) -> Report {
        let alone = match (closed, since) {
            // the part was closed since the copy, so the copy is complete
            (Closed::Shut(_), _) | (Closed::NotNeeded(_), Since::ThisRun) => BackAlone::Yes,
            (Closed::NotNeeded(_), Since::Earlier) | (Closed::Open(_) | Closed::NotKnown(_), _) => self.hands.back_alone(),
        };
        match alone {
            BackAlone::Yes => self.go_back(why),
            BackAlone::AskFirst(loses) => {
                self.close_again();
                self.undecided(why, Loses::Said(loses))
            }
        }
    }

    /// Closes a part that belongs closed. Whether it is closed then, [`Work::door`] asks.
    fn close_again(&mut self) {
        match self.journal.gate {
            Gate::NotNeeded => {}
            Gate::NotAsked | Gate::Shut => {
                let _ = self.hands.close(); // drop: `door` asks the part itself
            }
        }
    }

    /// The new version is good and stays.
    fn open_new(mut self) -> Report {
        match self.hands.open() {
            Opened::Answers => {
                let _ = self.step(Stage::Opened); // drop: without the line the next start opens it once more, and that changes nothing
                self.judge_open()
            }
            Opened::NeverAnswered(why) => self.go_back(Why::NotOpened(why)),
            Opened::NotKnown(why) => self.not_opened(Why::NotOpened(why)),
        }
    }

    /// Data may have come in since the copy: the part is closed and waits for a person.
    fn not_opened(mut self, why: Why) -> Report {
        self.close_again();
        self.undecided(why, Loses::PerhapsSinceOpened)
    }

    fn judge_open(mut self) -> Report {
        let tests = compare(&self.journal.before, &self.hands.test(When::Opened, &self.journal.before), Sides::Both);
        if tests.worse.is_empty() {
            let copy = self.copy();
            return self.end(End::Done { copy, tests });
        }
        self.undecided(Why::Worse(tests.worse), Loses::SinceOpened)
    }

    fn go_back(mut self, why: Why) -> Report {
        self.journal.why = Some(short(&why.to_string()));
        let noted = self.step(Stage::GoingBack).err();
        match (self.journal.stage, noted) {
            // without the line the next start opens what is in place then, and that could be half of the old version
            (Stage::Opening | Stage::Opened, Some(disk)) => self.not_opened(Why::Disk(disk)),
            // the stage before leads here as well
            (_, noted) => self.put_back(why, noted),
        }
    }

    fn put_back(mut self, why: Why, noted: Option<String>) -> Report {
        self.close_again();
        if let Err(back) = self.hands.put_back() {
            let back = noted.map_or_else(|| back.to_string(), |disk| format!("{back}; {disk}"));
            return self.broken(why, &back);
        }
        self.old_in_place(why)
    }

    /// The old version is whole in its place: writes that down before anything can come in to it.
    fn old_in_place(mut self, why: Why) -> Report {
        self.journal.why = Some(short(&why.to_string()));
        if let Err(disk) = self.step(Stage::OldInPlace) {
            match (self.journal.gate, &self.journal.copy) {
                // opened without this line, the next start would put the copy back over what came in
                (Gate::NotAsked | Gate::Shut, Some(_)) => return self.broken(why, &disk),
                (Gate::NotNeeded, _) | (_, None) => {}
            }
        }
        self.start_old(why)
    }

    /// Starts and opens the old version.
    fn bring_up_old(&mut self) -> Result<(), Said> {
        self.hands.start_old()?;
        match self.journal.gate {
            Gate::NotNeeded => Ok(()),
            Gate::NotAsked | Gate::Shut => match self.hands.open() {
                Opened::Answers => Ok(()),
                Opened::NeverAnswered(back) | Opened::NotKnown(back) => Err(back),
            },
        }
    }

    fn start_old(mut self, why: Why) -> Report {
        if let Err(back) = self.bring_up_old() {
            return self.broken(why, &back.to_string());
        }
        let tests = compare(&self.journal.before, &self.hands.test(When::Back, &self.journal.before), Sides::Both);
        if !tests.worse.is_empty() {
            return self.broken(why, &Why::Worse(tests.worse).to_string());
        }
        match self.journal.copy {
            Some(_) => self.end(End::WentBack { why, tests }),
            None => self.end(End::StayedOld { why }),
        }
    }

    /// Goes on where the record says.
    fn take_up(mut self) -> Report {
        let stage = self.journal.stage;
        let again = self.again();
        let decided = |journal: &Journal| Why::Decided(journal.why.clone().unwrap_or_default());
        match (stage, again) {
            (Stage::Known, _) => self.end(End::StayedOld { why: Why::BrokenOff(stage) }),
            (Stage::Closing, _) => match self.hands.closed() {
                Closed::NotNeeded(_) => self.end(End::StayedOld { why: Why::BrokenOff(stage) }),
                Closed::Shut(_) | Closed::Open(_) | Closed::NotKnown(_) => {
                    self.journal.gate = Gate::Shut;
                    self.old_in_place(Why::BrokenOff(stage))
                }
            },
            (Stage::Keeping, _) => self.stay_old(Why::BrokenOff(stage)),
            (Stage::PuttingIn, _) => match self.journal.gate {
                Gate::NotAsked | Gate::Shut => self.go_back(Why::BrokenOff(stage)),
                Gate::NotNeeded => match self.hands.back_alone() {
                    BackAlone::Yes => self.go_back(Why::BrokenOff(stage)),
                    // it was put in and used, and only the line about it is missing
                    BackAlone::AskFirst(_) => match self.step(Stage::PutIn) {
                        Ok(()) | Err(_) => self.judge(Since::Earlier),
                    },
                },
            },
            (Stage::PutIn, Again::Try) => self.judge(Since::Earlier),
            (Stage::PutIn, Again::GiveUp(why)) => {
                let closed = match self.journal.gate {
                    Gate::NotNeeded => Closed::NotNeeded(Said::Text(String::new())),
                    Gate::NotAsked | Gate::Shut => self.hands.closed(),
                };
                self.not_good(why, &closed, Since::Earlier)
            }
            (Stage::Opening, Again::Try) => self.open_new(),
            // it passed its tests while it was closed. It is opened without more of them, and a person looks
            (Stage::Opening, Again::GiveUp(why)) => match self.hands.open() {
                Opened::Answers => self.undecided(why, Loses::SinceOpened),
                Opened::NeverAnswered(_) | Opened::NotKnown(_) => self.not_opened(why),
            },
            (Stage::Opened, Again::Try) => self.judge_open(),
            (Stage::Opened, Again::GiveUp(why)) => self.undecided(why, Loses::SinceOpened),
            (Stage::GoingBack, Again::Try) => {
                let why = decided(&self.journal);
                self.put_back(why, None)
            }
            (Stage::OldInPlace, Again::Try) => {
                let why = decided(&self.journal);
                self.start_old(why)
            }
            // the files in place may be half old and half new, so the part stays closed until a person looks
            (Stage::GoingBack, Again::GiveUp(back)) => {
                let why = decided(&self.journal);
                self.broken(why, &back.to_string())
            }
            // the old version is whole and passed its tests before the update: it is opened without more of them
            (Stage::OldInPlace, Again::GiveUp(back)) => {
                let why = decided(&self.journal);
                let back = self.bring_up_old().map_or_else(|failed| format!("{back}; {failed}"), |()| back.to_string());
                self.broken(why, &back)
            }
        }
    }
}

/// Updates one part. `_turn` is the proof that no other update runs on this machine.
///
/// # Errors
///
/// [`NotBegun`]: an earlier update is still open and is taken up first.
pub fn run(_turn: &Turn, task: &Task, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Report, NotBegun> {
    match bench.place.read() {
        Ok(None) => {}
        Ok(Some(journal)) => return Err(NotBegun::Unfinished(Box::new(journal))),
        Err(why) => return Err(NotBegun::Unreadable(why)),
    }
    let journal = Journal::new(&task.part, &task.from, &task.to, (bench.clock)());
    hands.begins(&journal);
    Ok(Work { journal, hands, bench, alarm: None }.forward())
}

/// The update whose record is on the disk.
fn open_one<'a, 'b>(hands: &'a mut dyn Hands, bench: &'a mut Bench<'b>) -> Result<Option<Work<'a, 'b>>, NotBegun> {
    let Some(journal) = bench.place.read().map_err(NotBegun::Unreadable)? else { return Ok(None) };
    hands.begins(&journal);
    Ok(Some(Work { journal, hands, bench, alarm: None }))
}

/// Takes up the update that was broken off; `None` when there is none.
///
/// What it does depends on where the update broke off, for example by a power cut. Before the new version was put in: the old version stays. While it was
/// being put in: the copy is put back. After that: the new version is tested. While the new version was being opened: the opening is finished. After the old
/// version was put back: the old version is started and opened, with the data that came in to it since.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn resume(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    Ok(open_one(hands, bench)?.map(Work::take_up))
}

/// A person decided to go back: from an update that waits for the decision, or from one whose way back failed. `None` when there is none.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn back_by_hand(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    let Some(mut work) = open_one(hands, bench)? else { return Ok(None) };
    Ok(Some(match work.journal.stage {
        // in these stages the old version is in place already, so putting the copy back would only undo what was written since
        Stage::Known | Stage::Closing | Stage::Keeping | Stage::OldInPlace => work.take_up(),
        Stage::PuttingIn | Stage::PutIn | Stage::Opening | Stage::Opened | Stage::GoingBack => {
            work.journal.standing = Standing::Runs;
            let why = Why::Decided(work.journal.why.clone().unwrap_or_else(|| "a person chose it".to_string()));
            work.go_back(why)
        }
    }))
}

/// A person decided to stay with the new version, although something is worse than before. One that is still closed is opened first. `None` when no update
/// waits for that.
///
/// # Errors
///
/// [`NotBegun::Unreadable`].
pub fn stay_by_hand(_turn: &Turn, hands: &mut dyn Hands, bench: &mut Bench<'_>) -> Result<Option<Report>, NotBegun> {
    let Some(mut work) = open_one(hands, bench)? else { return Ok(None) };
    let is_closed = match work.journal.stage {
        Stage::PutIn => work.journal.gate != Gate::NotNeeded,
        Stage::Opening => true,
        Stage::Opened => false,
        Stage::Known | Stage::Closing | Stage::Keeping | Stage::PuttingIn | Stage::GoingBack | Stage::OldInPlace => return Ok(None),
    };
    work.journal.standing = Standing::Runs;
    let when = if work.journal.stage == Stage::PutIn && !is_closed { When::After } else { When::Opened };
    if is_closed {
        work.journal.opened_ms = work.journal.opened_ms.or_else(|| Some((work.bench.clock)()));
        if let Err(disk) = work.step(Stage::Opening) {
            return Ok(Some(work.undecided(Why::Disk(disk), Loses::PerhapsSinceOpened)));
        }
        match work.hands.open() {
            Opened::Answers => {}
            Opened::NeverAnswered(why) | Opened::NotKnown(why) => return Ok(Some(work.not_opened(Why::NotOpened(why)))),
        }
    }
    let tests = compare(&work.journal.before, &work.hands.test(when, &work.journal.before), Sides::Both);
    let copy = work.copy();
    Ok(Some(work.end(End::Done { copy, tests })))
}

#[cfg(test)]
#[path = "flow_test.rs"]
pub(crate) mod tests;
