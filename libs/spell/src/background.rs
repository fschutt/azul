//! Loads a dictionary beside the window. An app with a worker thread of its own calls [`crate::store::DictStore::open`] there instead.

use std::sync::mpsc::{channel, Receiver, TryRecvError};

use crate::error::SpellError;

/// Work that runs on a thread of its own.
#[derive(Debug)]
pub struct Loading<T> {
    answer: Option<Receiver<Result<T, SpellError>>>,
}

/// Starts `job` on a thread of its own.
pub fn in_background<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, SpellError> + Send + 'static,
) -> Loading<T> {
    let (send, answer) = channel();
    let failed = send.clone();
    let started = std::thread::Builder::new().name("spell".into()).spawn(move || {
        // the window may be gone: then nobody wants the answer
        let _ = send.send(job());
    });
    if let Err(e) = started {
        let _ = failed.send(Err(SpellError::disk(&e)));
    }
    Loading { answer: Some(answer) }
}

const GONE: SpellError = SpellError::Damaged("the loader ended without an answer");

impl<T> Loading<T> {
    /// The answer once it is there, and only once; `None` while the work goes on and after the answer was given.
    pub fn poll(&mut self) -> Option<Result<T, SpellError>> {
        let answer = match self.answer.as_ref()?.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(GONE),
        };
        self.answer = None;
        Some(answer)
    }

    /// Waits for the answer. Never on the thread of a window.
    ///
    /// # Errors
    /// The job's.
    pub fn wait(self) -> Result<T, SpellError> {
        self.answer.and_then(|a| a.recv().ok()).unwrap_or(Err(GONE))
    }
}

#[cfg(test)]
#[path = "background_test.rs"]
mod background_test;
