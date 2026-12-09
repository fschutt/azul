//! `StorageCancel`: a flag that stops a long call at its next step.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::handle::handle;

pub(crate) struct CancelInner {
    flag: AtomicBool,
}

handle!(
    /// A stop flag. Make one, give it to a call that takes one, and `cancel` it from anywhere to
    /// stop that call at its next step. A clone is the same flag.
    StorageCancel,
    CancelInner
);

impl StorageCancel {
    /// A new flag, not set.
    #[must_use]
    pub fn create() -> StorageCancel {
        StorageCancel::wrap(CancelInner { flag: AtomicBool::new(false) })
    }

    /// Sets the flag. A call that holds it stops at its next step.
    pub fn cancel(&self) {
        if let Some(inner) = self.inner() {
            inner.flag.store(true, Ordering::SeqCst);
        }
    }

    /// Whether the flag is set.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.inner().is_some_and(|inner| inner.flag.load(Ordering::SeqCst))
    }

    /// The flag, for the engine's calls. `None` for a handle that holds nothing.
    pub(crate) fn flag(&self) -> Option<&AtomicBool> {
        self.inner().map(|inner| &inner.flag)
    }
}
