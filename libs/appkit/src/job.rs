//! Background jobs of the document apps: open, calculate, save, export, import.
//!
//! The UI thread starts a job and applies its result. It reads no file, parses nothing and calls no engine. Everything else runs on a
//! thread, and this module is how the three apps (AzWriter, AzSheets, AzShow) say so in the same way.
//!
//! - [`Board`] is the UI thread's list of running jobs. [`Board::start`] gives a job its [`JobId`] and the [`Token`] the work
//!   holds. [`Board::line`] is the one place that says "Opening ..." with the progress, and [`Board::cancel_newest`] is what the
//!   Cancel button does.
//! - [`Token`] is what the work holds: [`Token::check`] says whether to stop (cancelled, or over its time budget),
//!   [`Token::progress`] reports a fraction and a short plain word, [`Token::ticker`] keeps a tight loop from asking too often.
//! - [`run`] runs the work and turns what it returned into an [`Outcome`]: done, stopped, or failed with a sentence.
//! - With the feature `azul`, `job_ui` starts the work on an azul `Thread`, keeps a timer that repaints while jobs run, and puts
//!   the line and the Cancel button into a status bar.
//!
//! What a cancel can and cannot do. A job stops when its work looks at its token. A loop that calls [`Token::check`] every few
//! thousand steps stops within a few milliseconds. A call into a library that has no such check (IronCalc's evaluation) runs to
//! its end: the board forgets the job, the UI says "Cancelled" and ignores the result, and the thread ends by itself, with the CPU
//! and the memory it needed until then. The shipped profile aborts on a panic, so nothing here relies on catching one: the guard in
//! [`run`] helps in debug builds and tests and does nothing in a shipped app.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
};

use crate::phrase::{Phrase, Text};

/// Why a job ended before its work was done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// The person pressed Cancel (or the app dropped the job).
    Cancelled,
    /// The job took longer than its time budget.
    OutOfTime,
}

impl Stop {
    /// The message of the kit's resources that says it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Stop::Cancelled => "kit-job-cancelled",
            Stop::OutOfTime => "kit-job-out-of-time",
        }
    }
}

/// What a job's work returns when it did not finish: it was stopped, or it failed with a sentence for the person.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Stopped(Stop),
    Said(Text),
}

impl From<Stop> for Failure {
    fn from(stop: Stop) -> Self {
        Failure::Stopped(stop)
    }
}

impl From<Text> for Failure {
    fn from(text: Text) -> Self {
        Failure::Said(text)
    }
}

impl From<Phrase> for Failure {
    fn from(phrase: Phrase) -> Self {
        Failure::Said(Text::from(phrase))
    }
}

/// How a job ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome<T> {
    Done(T),
    Stopped(Stop),
    Failed(Text),
}

impl<T> Outcome<T> {
    /// The result when the job was done.
    #[must_use]
    pub fn done(self) -> Option<T> {
        match self {
            Outcome::Done(value) => Some(value),
            _ => None,
        }
    }
}

/// How long a quiet job ([`Board::start_quiet`]) runs before the status bar mentions it.
pub const QUIET_FOR: Duration = Duration::from_secs(1);

/// The number of a job; the board hands them out, newest last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

/// How far a job is: a fraction of 0 to 1, or `None` when the work cannot say, and a plain word for the step it is in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub fraction: Option<f32>,
    /// A message of the kit's resources (`kit-job-word-*`) or of the app's, or empty.
    pub word: &'static str,
}

#[derive(Debug)]
struct Shared {
    cancel: AtomicBool,
    progress: Mutex<Progress>,
    started: Instant,
    deadline: Option<Instant>,
}

/// What a job's work holds: it asks whether to stop, and it reports its progress. A token is cheap to clone; every clone is the same
/// job.
#[derive(Clone, Debug)]
pub struct Token {
    shared: Arc<Shared>,
}

impl Token {
    /// A token that nobody can cancel, with no time budget: for a call that wants a token and has no job (a test, a tool).
    #[must_use]
    pub fn free() -> Self {
        Self::new(None)
    }

    fn new(budget: Option<Duration>) -> Self {
        let started = Instant::now();
        Self {
            shared: Arc::new(Shared {
                cancel: AtomicBool::new(false),
                progress: Mutex::new(Progress { fraction: None, word: "" }),
                started,
                deadline: budget.map(|b| started + b),
            }),
        }
    }

    fn progress_lock(&self) -> MutexGuard<'_, Progress> {
        self.shared.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the job was cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Acquire)
    }

    /// `Err` when the work should stop: cancelled first, then over the time budget. The work calls this between its steps and
    /// returns the error with `?`.
    ///
    /// # Errors
    /// [`Stop::Cancelled`] after a cancel, [`Stop::OutOfTime`] after the budget.
    pub fn check(&self) -> Result<(), Stop> {
        if self.is_cancelled() {
            return Err(Stop::Cancelled);
        }
        match self.shared.deadline {
            Some(deadline) if Instant::now() >= deadline => Err(Stop::OutOfTime),
            _ => Ok(()),
        }
    }

    /// Reports how far the job is. `fraction` is clamped to 0 to 1; a value that is no number clears it ("working, no end in sight").
    pub fn progress(&self, fraction: f32, word: &'static str) {
        let fraction = if fraction.is_nan() { None } else { Some(fraction.clamp(0.0, 1.0)) };
        *self.progress_lock() = Progress { fraction, word };
    }

    /// Reports a step that has no end in sight: a word and no fraction.
    pub fn working(&self, word: &'static str) {
        *self.progress_lock() = Progress { fraction: None, word };
    }

    /// What the job reported last.
    #[must_use]
    pub fn reported(&self) -> Progress {
        *self.progress_lock()
    }

    /// The time since the job started.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.shared.started.elapsed()
    }

    /// A counter for a tight loop: it asks [`Token::check`] once in `every` calls of [`Ticker::tick`].
    #[must_use]
    pub fn ticker(&self, every: u32) -> Ticker {
        Ticker { token: self.clone(), every: every.max(1), seen: 0 }
    }

    fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Release);
    }

    fn over_budget(&self) -> bool {
        self.shared.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

/// See [`Token::ticker`].
#[derive(Debug)]
pub struct Ticker {
    token: Token,
    every: u32,
    seen: u32,
}

impl Ticker {
    /// One step of the loop.
    ///
    /// # Errors
    /// What [`Token::check`] says, every `every` steps.
    pub fn tick(&mut self) -> Result<(), Stop> {
        self.seen += 1;
        if self.seen >= self.every {
            self.seen = 0;
            return self.token.check();
        }
        Ok(())
    }
}

/// The text of a panic's payload.
fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        String::from("unknown panic")
    }
}

/// Runs `work` for the job of `token` and says how it ended. A job that was stopped before it began does not start.
///
/// A debug build and a test catch a panic of the work and report it as a failure. The shipped profile is `panic = "abort"`, so a shipped
/// app never gets here with a panic: the work must not have one.
pub fn run<T>(token: &Token, work: impl FnOnce(&Token) -> Result<T, Failure>) -> Outcome<T> {
    if let Err(stop) = token.check() {
        return Outcome::Stopped(stop);
    }
    match catch_unwind(AssertUnwindSafe(|| work(token))) {
        Ok(Ok(value)) => Outcome::Done(value),
        Ok(Err(Failure::Stopped(stop))) => Outcome::Stopped(stop),
        Ok(Err(Failure::Said(text))) => Outcome::Failed(text),
        Err(payload) => Outcome::Failed(Text::from(Phrase::new("kit-job-panicked").arg("why", panic_text(payload.as_ref())))),
    }
}

#[derive(Debug)]
struct Entry {
    id: JobId,
    verb: &'static str,
    subject: String,
    token: Token,
    /// A job that must not be stopped half way (a save) is shown without a Cancel button, and no cancel reaches it.
    cancellable: bool,
    /// The line shows the job only after it has run this long (an edit that calculates in a blink is no news).
    show_after: Duration,
    /// Set when the job was cancelled or ran out of time: its result is ignored, and the line no longer shows it.
    stopped: Option<Stop>,
}

#[derive(Debug, Default)]
struct Inner {
    next: u64,
    jobs: Vec<Entry>,
    polling: bool,
}

/// What the status area says about the job in front.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: JobId,
    /// The message ("kit-job-opening") that says what is being done, with `$name`.
    pub verb: &'static str,
    /// What it is done to (a file's name).
    pub subject: String,
    pub progress: Progress,
    pub elapsed: Duration,
    /// More jobs run behind this one.
    pub others: usize,
    /// The status bar offers Cancel for it.
    pub can_cancel: bool,
}

impl Line {
    /// The whole percent, `None` when the work cannot say.
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn percent(&self) -> Option<u32> {
        // a fraction is clamped to 0 to 1, so the product is 0 to 100
        self.progress.fraction.map(|f| (f * 100.0).round() as u32)
    }
}

/// What a [`Line`] says, as data: the words are the app's to say (`job_ui::text`), and a test checks the facts.
#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    /// "Opening book.xlsx".
    pub head: Phrase,
    /// The step the work is in (a message of the resources), when it named one.
    pub word: Option<&'static str>,
    /// The whole percent, when the work can say.
    pub percent: Option<u32>,
    /// The seconds the job has taken, from the second one on: the line changes every second, so a person sees that the app is alive.
    pub seconds: Option<u64>,
    /// How many more jobs run behind this one.
    pub others: usize,
}

impl Line {
    /// The line as data.
    #[must_use]
    pub fn said(&self) -> Said {
        let seconds = self.elapsed.as_secs();
        Said {
            head: Phrase::new(self.verb).arg("name", self.subject.as_str()),
            word: (!self.progress.word.is_empty()).then_some(self.progress.word),
            percent: self.percent(),
            seconds: (seconds >= 2).then_some(seconds),
            others: self.others,
        }
    }
}

/// The UI thread's list of running jobs. A board is a handle: a clone is the same list, so the app's state, the repaint timer and a
/// callback can each hold one. It is no global.
#[derive(Clone, Debug, Default)]
pub struct Board {
    inner: Arc<Mutex<Inner>>,
}

impl Board {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a job: `verb` is the message that says what is done ("kit-job-opening"), `subject` what it is done to, `budget` how long it
    /// may take (`None`: as long as it likes). Returns the job's number and the token its work holds.
    pub fn start(&self, verb: &'static str, subject: &str, budget: Option<Duration>) -> (JobId, Token) {
        self.start_as(verb, subject, budget, true, Duration::ZERO)
    }

    /// [`Board::start`] for a job that must not be stopped half way: a save. The status bar says what it does and offers no Cancel, and
    /// neither [`Board::cancel`] nor [`Board::cancel_all`] reaches it.
    pub fn start_fixed(&self, verb: &'static str, subject: &str) -> (JobId, Token) {
        self.start_as(verb, subject, None, false, Duration::ZERO)
    }

    /// [`Board::start_fixed`] for a job that is nearly always over in a blink (an edit and the calculation it makes): the status bar says
    /// nothing until it has run for [`QUIET_FOR`].
    pub fn start_quiet(&self, verb: &'static str, subject: &str) -> (JobId, Token) {
        self.start_as(verb, subject, None, false, QUIET_FOR)
    }

    fn start_as(&self, verb: &'static str, subject: &str, budget: Option<Duration>, cancellable: bool, show_after: Duration) -> (JobId, Token) {
        let mut inner = self.lock();
        inner.next += 1;
        let id = JobId(inner.next);
        let token = Token::new(budget);
        inner.jobs.push(Entry { id, verb, subject: subject.to_string(), token: token.clone(), cancellable, show_after, stopped: None });
        (id, token)
    }

    /// Cancels the job: its token says so at the next check, the line forgets it, its result is ignored. `false` for a job that is not
    /// on the board or was stopped already.
    pub fn cancel(&self, id: JobId) -> bool {
        let mut inner = self.lock();
        match inner.jobs.iter_mut().find(|e| e.id == id) {
            Some(entry) if entry.stopped.is_none() && entry.cancellable => {
                entry.stopped = Some(Stop::Cancelled);
                entry.token.cancel();
                true
            }
            _ => false,
        }
    }

    /// Cancels the job the line shows (the Cancel button); nothing when that job cannot be cancelled.
    pub fn cancel_newest(&self) -> Option<JobId> {
        let id = self.line().map(|line| line.id)?;
        self.cancel(id).then_some(id)
    }

    /// Cancels every running job (the window closes, the document is replaced).
    pub fn cancel_all(&self) -> usize {
        let mut inner = self.lock();
        let mut count = 0;
        for entry in inner.jobs.iter_mut().filter(|e| e.stopped.is_none() && e.cancellable) {
            entry.stopped = Some(Stop::Cancelled);
            entry.token.cancel();
            count += 1;
        }
        count
    }

    /// Stops the jobs that are over their time budget, and returns them. The UI calls this from its repaint timer: a work that has no
    /// check in it is stopped from the outside, as a cancel is (its result is ignored).
    pub fn expire(&self) -> Vec<JobId> {
        let mut inner = self.lock();
        let mut out = Vec::new();
        for entry in inner.jobs.iter_mut().filter(|e| e.stopped.is_none() && e.token.over_budget()) {
            entry.stopped = Some(Stop::OutOfTime);
            out.push(entry.id);
        }
        out
    }

    /// The job is over (its result arrived). Returns why it was stopped, `None` when it ran to its end; the result of a stopped job is
    /// to be ignored.
    pub fn finish(&self, id: JobId) -> Option<Stop> {
        let mut inner = self.lock();
        let at = inner.jobs.iter().position(|e| e.id == id)?;
        inner.jobs.remove(at).stopped
    }

    /// The job in front: the newest that runs and was not stopped.
    #[must_use]
    pub fn line(&self) -> Option<Line> {
        let inner = self.lock();
        let live: Vec<&Entry> = inner.jobs.iter().filter(|e| e.stopped.is_none() && e.token.elapsed() >= e.show_after).collect();
        let front = live.last()?;
        Some(Line {
            id: front.id,
            verb: front.verb,
            subject: front.subject.clone(),
            progress: front.token.reported(),
            elapsed: front.token.elapsed(),
            others: live.len() - 1,
            can_cancel: front.cancellable,
        })
    }

    /// How many jobs run and were not stopped.
    #[must_use]
    pub fn running(&self) -> usize {
        self.lock().jobs.iter().filter(|e| e.stopped.is_none()).count()
    }

    /// How many threads still work for a job nobody waits for (stopped, result not arrived).
    #[must_use]
    pub fn detached(&self) -> usize {
        self.lock().jobs.iter().filter(|e| e.stopped.is_some()).count()
    }

    /// Whether the job runs and was not stopped.
    #[must_use]
    pub fn is_running(&self, id: JobId) -> bool {
        self.lock().jobs.iter().any(|e| e.id == id && e.stopped.is_none())
    }

    /// The repaint timer asks whether it should start: `true` once, until [`Board::disarm_poll`].
    #[must_use]
    pub fn arm_poll(&self) -> bool {
        let mut inner = self.lock();
        !std::mem::replace(&mut inner.polling, true)
    }

    /// The repaint timer ended.
    pub fn disarm_poll(&self) {
        self.lock().polling = false;
    }
}

#[cfg(test)]
#[path = "job_test.rs"]
mod job_test;
