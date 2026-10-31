//! Outcome types (ARCH27 RF2, classes K5 and K6).
//!
//! A read that a destructive, safety or money decision rests on says whether it found a value,
//! found nothing, or failed ([`Read`]). A call that changes something elsewhere (a Raft proposal,
//! a Turso write, a provider's API) says whether it was done, surely refused, or may have taken
//! effect ([`Outcome`]).
//!
//! Neither type has a default. A failed read never quietly becomes 0, none, empty or "orphan",
//! and a compensation (giving a taken drive back, forgetting a webhook) runs only after a call
//! that surely had no effect.

use std::fmt;

/// What a read gave: a value, nothing, or no answer.
///
/// It has no `Default`, no `From<Result>` and no `unwrap_or`. The site either matches it, or
/// states its policy with one of the exits:
/// - [`Read::absent_is`]: absent reads as a value, a failure stays an error;
/// - [`Read::required`]: absent and failed are both errors;
/// - [`Read::failed_is`]: a failure reads as a value the site chose (fail open or fail closed),
///   with a one-line comment saying why; absent stays `None`.
#[must_use = "a Read can fail: match it, or state the policy with absent_is / required / failed_is"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read<T> {
    /// The read worked and found this.
    Found(T),
    /// The read worked and there is nothing: no row, no file.
    Absent,
    /// The read did not work (an I/O or database error, a value that does not decode). Nothing
    /// is known, in particular not that the thing is absent.
    Failed(String),
}

/// A read that failed (or found nothing where something was required), as an error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ReadFailed(pub String);

impl<T> Read<T> {
    /// A lookup's answer: `Ok(Some)` found, `Ok(None)` absent, `Err` failed.
    pub fn lookup<E: fmt::Display>(r: Result<Option<T>, E>) -> Read<T> {
        match r {
            Ok(Some(v)) => Read::Found(v),
            Ok(None) => Read::Absent,
            Err(e) => Read::Failed(e.to_string()),
        }
    }

    /// The answer of a read that always has a value when it works (a sum, a count, a list):
    /// found or failed, never absent.
    pub fn total<E: fmt::Display>(r: Result<T, E>) -> Read<T> {
        match r {
            Ok(v) => Read::Found(v),
            Err(e) => Read::Failed(e.to_string()),
        }
    }

    /// The found value mapped; absent and failed stay as they are.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Read<U> {
        match self {
            Read::Found(v) => Read::Found(f(v)),
            Read::Absent => Read::Absent,
            Read::Failed(e) => Read::Failed(e),
        }
    }

    /// The found value read further (a decode that may fail, a field that may be missing).
    pub fn and_then<U>(self, f: impl FnOnce(T) -> Read<U>) -> Read<U> {
        match self {
            Read::Found(v) => f(v),
            Read::Absent => Read::Absent,
            Read::Failed(e) => Read::Failed(e),
        }
    }

    /// Absent reads as `v`. A failure stays an error the caller must handle.
    pub fn absent_is(self, v: T) -> Result<T, ReadFailed> {
        match self {
            Read::Found(x) => Ok(x),
            Read::Absent => Ok(v),
            Read::Failed(e) => Err(ReadFailed(e)),
        }
    }

    /// The value; absent (`what` names the thing) and failed are both errors.
    pub fn required(self, what: &str) -> Result<T, ReadFailed> {
        match self {
            Read::Found(x) => Ok(x),
            Read::Absent => Err(ReadFailed(format!("{what}: absent"))),
            Read::Failed(e) => Err(ReadFailed(format!("{what}: {e}"))),
        }
    }

    /// A failure reads as `v`: the site's stated choice, with a comment saying why. Absent stays
    /// `None`; found is `Some`.
    pub fn failed_is(self, v: T) -> Option<T> {
        match self {
            Read::Found(x) => Some(x),
            Read::Absent => None,
            Read::Failed(_) => Some(v),
        }
    }

    /// Whether the read failed.
    pub fn is_failed(&self) -> bool {
        matches!(self, Read::Failed(_))
    }

    /// Why the read failed, when it did.
    pub fn failure(&self) -> Option<&str> {
        match self {
            Read::Failed(e) => Some(e),
            _ => None,
        }
    }

    /// A borrowing view.
    pub fn as_ref(&self) -> Read<&T> {
        match self {
            Read::Found(v) => Read::Found(v),
            Read::Absent => Read::Absent,
            Read::Failed(e) => Read::Failed(e.clone()),
        }
    }
}

/// An error that knows whether the call it ended may have taken effect anyway.
pub trait MayHaveApplied {
    /// True when the call may have taken effect (a timeout after the request was sent, a lost or
    /// undecodable answer, a 5xx from a proxy). False only when it surely did not (refused before
    /// it was sent or applied, a statement or transaction that failed and rolled back).
    fn may_have_applied(&self) -> bool;
}

/// What a call that changes something elsewhere did.
#[must_use = "an Outcome can be Unknown: a compensation may run only on Refused"]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome<T, E> {
    /// It took effect; this is the answer.
    Done(T),
    /// It surely did not take effect. A retry is safe, and so is a compensation.
    Refused(E),
    /// It may or may not have taken effect. No compensation: the effect may be there. Reconcile,
    /// or retry only with an idempotency key.
    Unknown(E),
}

impl<T, E: MayHaveApplied> Outcome<T, E> {
    /// A call's result, its error sorted by [`MayHaveApplied`].
    pub fn of(r: Result<T, E>) -> Outcome<T, E> {
        match r {
            Ok(v) => Outcome::Done(v),
            Err(e) if e.may_have_applied() => Outcome::Unknown(e),
            Err(e) => Outcome::Refused(e),
        }
    }
}

impl<T, E> Outcome<T, E> {
    /// Whether it took effect.
    pub fn is_done(&self) -> bool {
        matches!(self, Outcome::Done(_))
    }

    /// Whether a compensation (undoing the steps before this call) may run: only when this call
    /// surely did not take effect.
    pub fn may_compensate(&self) -> bool {
        matches!(self, Outcome::Refused(_))
    }

    /// Back to a result: the answer, or the error of either kind.
    pub fn into_result(self) -> Result<T, E> {
        match self {
            Outcome::Done(v) => Ok(v),
            Outcome::Refused(e) | Outcome::Unknown(e) => Err(e),
        }
    }
}
