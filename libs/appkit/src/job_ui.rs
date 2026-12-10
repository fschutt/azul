//! The jobs of [`crate::job`] on azul: the work runs on a `Thread`, a timer repaints while jobs run, and one place in the status bar
//! says "Opening ..." with the progress and a Cancel button.
//!
//! ```text
//! let (id, token) = board.start("kit-job-opening", name, Some(BUDGET));   // the work holds the token
//! job_ui::spawn(info, &app, &board, spec, |token| { token.progress(0.2, "kit-job-word-reading"); ... Ok(book) }, on_book, Some(on_stopped));
//! extern "C" fn on_book(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
//!     let Some((id, outcome)) = job_ui::finished::<Book>(&mut msg, &state.board) else { return Update::DoNothing };
//!     ...
//! }
//! // the status bar: segments.extend(job_ui::segments(&board, hooks));
//! ```
//!
//! The UI thread starts the job and applies the result. Progress travels through the job's token (a few atomics), not through
//! messages, and the repaint timer reads it four times a second while a job runs.

use std::time::Duration as StdDuration;

use azul::{
    callbacks::{ButtonOnClickCallbackType, TimerCallbackInfo, TimerCallbackReturn, WriteBackCallbackType},
    prelude::*,
    str::String as AzString,
    task::{Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg, Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::StatusBarSegment,
};

use crate::{
    job::{run, Board, Failure, JobId, Line, Outcome, Stop, Token},
    l10n::{self, Arg},
};

/// How often the window is repainted while a job runs.
const POLL_MS: u64 = 250;

/// What the app does with a job that was stopped from the outside: the person pressed Cancel, or the time budget ran out. The work of
/// such a job may still run to its end; nobody waits for it and its result is ignored. The function gets the app's state (the `app` of
/// [`Hooks`]), the callback info of the Cancel button or of the repaint timer, the job and why it was stopped.
pub type StoppedFn = fn(&mut RefAny, &mut CallbackInfo, JobId, Stop);

/// The app's part of the stop of a job.
#[derive(Clone)]
pub struct Hooks {
    pub app: RefAny,
    pub on_stopped: StoppedFn,
}

/// What a job is for the board and the status bar.
#[derive(Clone, Copy, Debug)]
pub struct Spec<'a> {
    /// The message that says what is done: "kit-job-opening", "kit-job-saving" ...
    pub verb: &'static str,
    /// What it is done to: a file's name.
    pub subject: &'a str,
    /// How long the work may take; the board stops it from the outside after that.
    pub budget: Option<StdDuration>,
}

/// How a job shows on the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The line shows it at once, with Cancel.
    Cancellable,
    /// The line shows it at once, without Cancel: a write that must not stop half way.
    Fixed,
    /// The line shows it after a second, without Cancel: a job that is nearly always over in a blink.
    Quiet,
}

/// The work of a job: it holds the token, asks it between its steps, and ends with its result or the reason it has none.
type Work<R> = Box<dyn FnOnce(&Token) -> Result<R, Failure> + Send>;

/// What the thread is handed.
struct Init<R> {
    work: Option<Work<R>>,
    token: Token,
    id: JobId,
    on_done: WriteBackCallbackType,
}

/// What the thread writes back.
struct Done<R> {
    id: JobId,
    outcome: Option<Outcome<R>>,
}

extern "C" fn job_thread<R: Send + 'static>(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((work, token, id, on_done)) = init
        .downcast_mut::<Init<R>>()
        .and_then(|mut i| Some((i.work.take()?, i.token.clone(), i.id, i.on_done)))
    else {
        return;
    };
    let outcome = run(&token, work);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(Done { id, outcome: Some(outcome) }),
    )));
}

/// Starts `work` on a thread as a job of the board. `on_done(app, message, info)` runs on the UI thread when the work ended, and
/// reads the message with [`finished`]. Returns the job's number.
pub fn spawn<R, W>(
    info: &mut CallbackInfo,
    app: &RefAny,
    board: &Board,
    spec: Spec<'_>,
    work: W,
    on_done: WriteBackCallbackType,
    on_stopped: Option<StoppedFn>,
) -> JobId
where
    R: Send + 'static,
    W: FnOnce(&Token) -> Result<R, Failure> + Send + 'static,
{
    spawn_as(info, app, board, spec, How::Cancellable, work, on_done, on_stopped)
}

/// [`spawn`] for a job that shows on the status bar as `how` says. A job that is not [`How::Cancellable`] has no time budget.
#[allow(clippy::too_many_arguments)]
pub fn spawn_as<R, W>(
    info: &mut CallbackInfo,
    app: &RefAny,
    board: &Board,
    spec: Spec<'_>,
    how: How,
    work: W,
    on_done: WriteBackCallbackType,
    on_stopped: Option<StoppedFn>,
) -> JobId
where
    R: Send + 'static,
    W: FnOnce(&Token) -> Result<R, Failure> + Send + 'static,
{
    let (id, token) = match how {
        How::Cancellable => board.start(spec.verb, spec.subject, spec.budget),
        How::Fixed => board.start_fixed(spec.verb, spec.subject),
        How::Quiet => board.start_quiet(spec.verb, spec.subject),
    };
    let init = Init::<R> { work: Some(Box::new(work)), token, id, on_done };
    info.add_thread(ThreadId::unique(), Thread::create(RefAny::new(init), app.clone(), job_thread::<R>));
    ensure_poll(info, board, on_stopped.map(|on_stopped| Hooks { app: app.clone(), on_stopped }));
    id
}

/// What the write-back of a job reads: the job's number and how it ended. A job that was cancelled (or ran out of time) while its work
/// went on is `Outcome::Stopped` whatever the work returned: its result is ignored. `None` when the message is no job's.
pub fn finished<R: Send + 'static>(msg: &mut RefAny, board: &Board) -> Option<(JobId, Outcome<R>)> {
    let (id, outcome) = {
        let mut done = msg.downcast_mut::<Done<R>>()?;
        (done.id, done.outcome.take()?)
    };
    let outcome = match board.finish(id) {
        Some(stop) => Outcome::Stopped(stop),
        None => outcome,
    };
    Some((id, outcome))
}

struct Poll {
    board: Board,
    hooks: Option<Hooks>,
}

extern "C" fn poll_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some((board, hooks)) = data.downcast_ref::<Poll>().map(|p| (p.board.clone(), p.hooks.clone())) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let expired = board.expire();
    if let Some(hooks) = hooks {
        let mut callback_info = info.callback_info;
        for id in expired {
            let mut app = hooks.app.clone();
            (hooks.on_stopped)(&mut app, &mut callback_info, id, Stop::OutOfTime);
        }
    }
    if board.running() == 0 {
        board.disarm_poll();
        return TimerCallbackReturn::terminate_and_refresh_dom();
    }
    TimerCallbackReturn::continue_and_refresh_dom()
}

/// Starts the repaint timer when none runs. [`spawn`] does it; an app that starts a job with [`Board::start`] and runs the work on a
/// thread of its own (AzSheets' engine) calls this. `hooks` tell the app of a job the board stopped because it ran out of time.
pub fn ensure_poll(info: &mut CallbackInfo, board: &Board, hooks: Option<Hooks>) {
    if !board.arm_poll() {
        return;
    }
    let timer = Timer::create(RefAny::new(Poll { board: board.clone(), hooks }), poll_tick, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(POLL_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// The Cancel button was pressed: the job in front is cancelled, and the app is told.
extern "C" fn on_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((board, hooks)) = data.downcast_ref::<Poll>().map(|p| (p.board.clone(), p.hooks.clone())) else {
        return Update::DoNothing;
    };
    if let Some(id) = board.cancel_newest() {
        if let Some(hooks) = hooks {
            let mut app = hooks.app.clone();
            (hooks.on_stopped)(&mut app, &mut info, id, Stop::Cancelled);
        }
    }
    Update::RefreshDom
}

/// The words of the line: "Opening book.xlsx - Calculating 42 % (7 s)". The percent is left out when the work cannot say, the seconds
/// until it has taken two.
#[must_use]
pub fn text(line: &Line) -> String {
    let said = line.said();
    let mut text = l10n::t_args(&said.head.key, &[("name", Arg::from(line.subject.as_str()))]);
    if let Some(word) = said.word {
        text.push_str(" - ");
        text.push_str(&l10n::t(word));
    }
    if let Some(percent) = said.percent {
        text.push_str(&format!(" {percent} %"));
    }
    if let Some(seconds) = said.seconds {
        text.push_str(&format!(" ({seconds} s)"));
    }
    if said.others > 0 {
        text.push_str(" (");
        text.push_str(&l10n::t_args("kit-job-more", &[("count", Arg::from(said.others))]));
        text.push(')');
    }
    text
}

/// The status bar's part of the jobs: the line of the job in front and, beside it, Cancel. Empty while no job runs. `hooks` tell the
/// app that the person cancelled.
#[must_use]
pub fn segments(board: &Board, hooks: Option<Hooks>) -> Vec<StatusBarSegment> {
    let Some(line) = board.line() else {
        return Vec::new();
    };
    let mut segments = vec![StatusBarSegment::create(AzString::from(text(&line))).with_icon(AzString::from("hourglass_empty"))];
    if line.can_cancel {
        segments.push(
            StatusBarSegment::create(l10n::label("kit-job-cancel"))
                .with_icon(AzString::from("close"))
                .with_on_click(RefAny::new(Poll { board: board.clone(), hooks }), on_cancel as ButtonOnClickCallbackType),
        );
    }
    segments
}
