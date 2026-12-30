//! What the engine thread was asked and what it did, kept beside the engine. An engine that panics takes its thread with it
//! (`azlin_contain`): a new one does again what is written here, and the workbook is as it was before the message that failed.

use std::{
    collections::VecDeque,
    sync::{
        mpsc::{Receiver, RecvTimeoutError, Sender},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::Duration,
};

use crate::worker::{Command, EngineMsg, Reply, ViewRequest};

/// The message that is being answered.
struct Asked {
    seq: u64,
    view: ViewRequest,
    reply: Sender<Reply>,
    /// Where the engine panicked over it, one entry for each time.
    panics: Vec<String>,
}

/// The message that made the engine panic: what its answer has to say.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Failed {
    pub seq: u64,
    pub place: String,
    pub view: ViewRequest,
}

/// What comes after a panic of the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterPanic {
    /// A new engine does again what the old one did.
    Restore,
    /// The new one panics as well: the workbook has no engine any more.
    GiveUp,
}

#[derive(Default)]
struct Held {
    /// The messages that came while a workbook was loading, in their order.
    waiting: VecDeque<EngineMsg>,
    asked: Option<Asked>,
    /// The commands that make the workbook as it is: how it began (a load, a new one), and what changed it since.
    past: Vec<Command>,
}

/// The two locks are never held while the engine works: a thread that sleeps after a panic would keep them.
pub(crate) struct Desk {
    /// Only the engine thread takes this one, and it waits for messages while it has it.
    inbox: Mutex<Option<Receiver<EngineMsg>>>,
    held: Mutex<Held>,
}

fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    pub(crate) fn new(inbox: Receiver<EngineMsg>) -> Self {
        Self { inbox: Mutex::new(Some(inbox)), held: Mutex::default() }
    }

    /// The next message; it waits for one. `None`: the workbook was closed.
    pub(crate) fn next(&self) -> Option<EngineMsg> {
        let waiting = locked(&self.held).waiting.pop_front();
        waiting.or_else(|| locked(&self.inbox).as_ref()?.recv().ok())
    }

    /// A message that comes within `time`.
    ///
    /// # Errors
    /// None came, or the workbook was closed.
    pub(crate) fn next_within(&self, time: Duration) -> Result<EngineMsg, RecvTimeoutError> {
        locked(&self.inbox).as_ref().ok_or(RecvTimeoutError::Disconnected)?.recv_timeout(time)
    }

    /// `msg` is answered after everything that came before it.
    pub(crate) fn wait(&self, msg: EngineMsg) {
        locked(&self.held).waiting.push_back(msg);
    }

    /// The engine begins with message `seq`.
    pub(crate) fn begin(&self, seq: u64, view: ViewRequest, reply: Sender<Reply>) {
        locked(&self.held).asked = Some(Asked { seq, view, reply, panics: Vec::new() });
    }

    /// The answer to the message the engine began with.
    pub(crate) fn answer(&self, answer: Reply) {
        let asked = locked(&self.held).asked.take();
        if let Some(asked) = asked {
            // drop: the UI may have stopped listening (a window closed)
            let _ = asked.reply.send(answer);
        }
    }

    /// The workbook is the one `command` makes: what was done before it does not count any more.
    pub(crate) fn began_with(&self, command: Command) {
        locked(&self.held).past = vec![command];
    }

    /// `command` was done and answered with `answer`; `name` is the workbook's.
    pub(crate) fn did(&self, command: Command, answer: &Reply, name: impl FnOnce() -> String) {
        match command {
            Command::Fetch | Command::ExportCsv { .. } | Command::Find { .. } | Command::SumRange { .. } => {}
            Command::New { .. } | Command::Sample { .. } | Command::Load { .. } => {
                if answer.result.is_ok() {
                    self.began_with(command);
                }
            }
            // A file that has everything takes the place of all the commands before it. One that lacks something does not: the engine that
            // is made from it would not know, and the next save would write over the file that still has it.
            Command::Save => {
                if let (Some(bytes), true) = (&answer.saved, answer.lossy.is_empty()) {
                    self.began_with(Command::Load { bytes: Arc::new(bytes.clone()), name: name(), peek: None, token: None });
                }
            }
            // also a refused one: a paste that ends at a protected cell has written the ones before it
            _ => locked(&self.held).past.push(command),
        }
    }

    /// The commands that make the workbook as it is.
    pub(crate) fn past(&self) -> Vec<Command> {
        locked(&self.held).past.clone()
    }

    /// The engine panicked at `place`.
    pub(crate) fn panicked(&self, place: String) -> AfterPanic {
        let mut held = locked(&self.held);
        let Some(asked) = held.asked.as_mut() else {
            return AfterPanic::GiveUp;
        };
        asked.panics.push(place);
        match asked.panics.len() {
            1 => AfterPanic::Restore,
            // showing the cells is what it panics over
            2 => {
                asked.view = ViewRequest { sheet: asked.view.sheet, ..ViewRequest::default() };
                AfterPanic::Restore
            }
            _ => AfterPanic::GiveUp,
        }
    }

    /// The message that made the engine before this one panic.
    pub(crate) fn failed(&self) -> Option<Failed> {
        let held = locked(&self.held);
        let asked = held.asked.as_ref()?;
        Some(Failed { seq: asked.seq, place: asked.panics.first()?.clone(), view: asked.view.clone() })
    }

    /// No engine answers any more: who waits for an answer or sends another message finds out.
    pub(crate) fn close(&self) {
        *locked(&self.inbox) = None;
        *locked(&self.held) = Held::default();
    }
}

#[cfg(test)]
#[path = "desk_test.rs"]
mod desk_test;
