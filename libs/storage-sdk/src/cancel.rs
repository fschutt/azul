//! `StorageCancel`: a flag that stops a long call at its next step.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::handles::StorageCancel;

pub(crate) struct CancelInner {
    flag: AtomicBool,
}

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
