//! Stand-ins for three parts the monitor of the Workspace looks at: the pages it serves, the
//! runners that run its jobs, and the storage account. Each fills the seam the monitor reads
//! ([`PagesApi`], [`RunnersApi`], [`StorageApi`]) with readings a test sets.
//!
//! They are scripted, and nothing here is written from a public document. A test sets the readings, takes a look, changes them, and takes
//! another. A stand-in that is [`Scripted::unset`] answers like the app's own "not set up" stand-in:
//! with the words of the reason.
//!
//! The window reads the pages from azproxy and the runners from azci through the same seam. The storage account has no reader yet.

use std::sync::{Arc, Mutex};

use azworkspace_core::{
    metrics::source_other::{PageReading, PagesApi, Reach, RunnerReading, RunnersApi, StorageApi, StorageReading},
    words::{Outcome, Words},
};

/// Readings a test sets, or the words of why there are none.
#[derive(Clone)]
pub struct Scripted<T: Clone> {
    inner: Arc<Mutex<Result<T, String>>>,
}

impl<T: Clone> Scripted<T> {
    /// Starts with these readings.
    #[must_use]
    pub fn with(readings: T) -> Scripted<T> {
        Scripted { inner: Arc::new(Mutex::new(Ok(readings))) }
    }

    /// Starts with nothing to read, for this reason (the key of its words).
    #[must_use]
    pub fn unset(key: &str) -> Scripted<T> {
        Scripted { inner: Arc::new(Mutex::new(Err(key.to_string()))) }
    }

    /// Changes the readings.
    pub fn set(&self, readings: T) {
        *self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Ok(readings);
    }

    /// Changes the readings with a function; nothing happens while there are none.
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        if let Ok(readings) = &mut *self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            f(readings);
        }
    }

    fn read_now(&self) -> Outcome<T> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().map_err(|key| Words::new(&key))
    }
}

impl PagesApi for Scripted<Vec<PageReading>> {
    fn read(&self) -> Outcome<Vec<PageReading>> {
        self.read_now()
    }
}

impl RunnersApi for Scripted<Vec<RunnerReading>> {
    fn read(&self) -> Outcome<Vec<RunnerReading>> {
        self.read_now()
    }
}

impl StorageApi for Scripted<StorageReading> {
    fn read(&self) -> Outcome<StorageReading> {
        self.read_now()
    }
}

/// A page that is up.
#[must_use]
pub fn page(name: &str, cert_days: f64, response_ms: f64, per_minute: f64) -> PageReading {
    PageReading { name: name.to_string(), up: true, cert_days: Some(cert_days), response_ms: Some(response_ms), per_minute: Some(per_minute) }
}

/// A runner that answers.
#[must_use]
pub fn runner(name: &str, queue: u64, job_seconds: f64) -> RunnerReading {
    RunnerReading { name: name.to_string(), reach: Reach::Answers, queue, job_seconds: Some(job_seconds), failed_day: 0 }
}
