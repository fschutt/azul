//! What a running platform request hands its poll in the request queue, the same in every
//! platform file: the slot the platform fills with its outcome, the result the request resumes
//! with, and how long it may wait. The platform file owns its running request inside the poll.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azul_core::refany::RefAny;
use azul_layout::request::{CancelFn, PollFn};

use super::answer::{self, RawAssertion, RawRegistration};
use crate::unified::passkey::{PasskeyAssertion, PasskeyRegistration, PasskeyStatus};

/// How long a request waits when the options name no timeout (WebAuthn's clients use minutes).
pub(super) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(300);
/// The longest a request waits, whatever the options say.
pub(super) const MAX_TIMEOUT: Duration = Duration::from_secs(600);

/// How long a request with the options' `timeout_ms` waits.
#[must_use]
pub(super) fn wait_of(timeout_ms: u32) -> Duration {
    if timeout_ms == 0 {
        DEFAULT_TIMEOUT
    } else {
        Duration::from_millis(u64::from(timeout_ms)).min(MAX_TIMEOUT)
    }
}

/// What the platform hands the poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    Registration(RawRegistration),
    Assertion(RawAssertion),
    Ended(PasskeyStatus, String),
}

impl Outcome {
    /// The request waited its whole timeout.
    #[must_use]
    pub(super) fn timed_out() -> Self {
        Self::Ended(PasskeyStatus::NotAllowed, String::from("the passkey request timed out"))
    }
}

/// Where the platform puts its outcome for the poll.
pub(super) type Slot = Arc<Mutex<Option<Outcome>>>;

/// The platform's outcome for the poll; the first one counts. Wakes the loop so the pump asks.
pub(super) fn fill(slot: &Slot, outcome: Outcome) {
    {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(outcome);
        }
    }
    crate::desktop::loop_waker::wake();
}

/// The outcome, once the platform filled it.
#[must_use]
pub(super) fn take(slot: &Slot) -> Option<Outcome> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Which call a request answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Create,
    Get,
}

/// The result an outcome resumes the request with.
#[must_use]
pub(super) fn result_of(kind: Kind, outcome: Outcome) -> RefAny {
    match (kind, outcome) {
        (_, Outcome::Registration(raw)) => RefAny::new(answer::registration(raw)),
        (_, Outcome::Assertion(raw)) => RefAny::new(answer::assertion(raw)),
        (Kind::Create, Outcome::Ended(status, why)) => RefAny::new(PasskeyRegistration::ended(status, &why)),
        (Kind::Get, Outcome::Ended(status, why)) => RefAny::new(PasskeyAssertion::ended(status, &why)),
    }
}

/// What a request resumes with when the app cancels it: `Abort`.
#[must_use]
pub(super) fn on_cancel(kind: Kind) -> CancelFn {
    Box::new(move || result_of(kind, Outcome::Ended(PasskeyStatus::Abort, String::from("cancelled by the app"))))
}

/// A request the platform is showing: its poll and what it resumes with when cancelled.
pub(super) struct Started {
    pub poll: PollFn,
    pub on_cancel: CancelFn,
}

#[cfg(test)]
#[path = "pending_test.rs"]
mod tests;
