//! Stand-ins for the three parts of the Workspace that have no model yet: the pages it serves, the
//! runners that run its jobs, and the storage account. Each fills the seam the monitor reads
//! ([`PagesApi`], [`RunnersApi`], [`StorageApi`]) with readings a test sets.
//!
//! There is no real service behind these in the Workspace today, so nothing here is written from a
//! public document: they are scripted. A test sets the readings, takes a look, changes them, and takes
//! another. A stand-in that is [`Scripted::unset`] answers like the app's own "not set up" stand-in:
//! with the words of the reason.
//!
//! Where they differ from a real service: none exists yet. When the page proxy, the runners and the
//! storage account get a reader, it fills the same seam, and these tests keep their meaning.

use std::sync::{Arc, Mutex};

use azworkspace_core::{
    metrics::source_other::{PageReading, PagesApi, RunnerReading, RunnersApi, StorageApi, StorageReading},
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
pub fn page(name: &str, cert_days: f64, response_ms: f64, served: u64) -> PageReading {
    PageReading { name: name.to_string(), up: true, cert_days: Some(cert_days), response_ms: Some(response_ms), served: Some(served) }
}

/// A runner that is online.
#[must_use]
pub fn runner(name: &str, queue: u64, job_seconds: f64) -> RunnerReading {
    RunnerReading { name: name.to_string(), online: true, queue, job_seconds: Some(job_seconds), failed_jobs: 0, secrets_used: 2 }
}
