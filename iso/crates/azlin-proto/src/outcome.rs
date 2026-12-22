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

// ---- the failure vocabulary (RF13, class K18) ------------------------------------------------------

/// What a failed call says about its payload and the far end. One per error type, from one
/// exhaustive `match` in the type's own module ([`Classified`]); every consumer asks here and none
/// rebuilds a reaction from a status number, a variant list or English (the event queue's drop, the
/// copier's set-aside, the refund undo and `give_back` each did, five different ways: K18).
///
/// Two questions are answered, and nothing else: did the call surely have no effect
/// ([`Failure::may_have_applied`], so a compensation may run), and did the far end judge the
/// payload itself ([`Failure::drops_payload`], so dropping it is legal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Failure {
    /// The far end judged the payload and refused it: a statement that failed and rolled back, a
    /// guard that did not hold, 400/413/422, a path rule. Nothing took effect, and the same
    /// payload fails again. The ONLY failure that may drop a payload.
    Rejected,
    /// The far end refused the caller, not the payload: a 401/403 on a token, an expired
    /// credential. Nothing took effect, the payload is fine, and a person has to act.
    Denied,
    /// The far end said "not now" before it looked: 429, a lock, a checkpoint, a full disk.
    /// Nothing took effect; wait and send it again.
    Busy,
    /// The request never left: a refused connection, no route, DNS, a certificate it does not
    /// trust. Nothing took effect, and the payload was not judged.
    NotSent,
    /// The request left and no usable answer came back: a timeout, a reset, a body cut short, a
    /// 5xx from a front, an answer that does not read. The call MAY have applied.
    NoAnswer,
}

impl Failure {
    /// Every failure, for the table tests that walk them all.
    pub const ALL: [Failure; 5] = [
        Failure::Rejected,
        Failure::Denied,
        Failure::Busy,
        Failure::NotSent,
        Failure::NoAnswer,
    ];

    /// Whether the call may have taken effect: only when it left and nothing usable came back.
    #[must_use]
    pub const fn may_have_applied(self) -> bool {
        matches!(self, Failure::NoAnswer)
    }

    /// Whether the payload may be dropped for good: only when the far end judged it.
    #[must_use]
    pub const fn drops_payload(self) -> bool {
        matches!(self, Failure::Rejected)
    }

    /// Whether waiting does not help and a person has to act.
    #[must_use]
    pub const fn needs_operator(self) -> bool {
        matches!(self, Failure::Denied)
    }

    /// The word for a log line or an event: `rejected`, `denied`, `busy`, `not_sent`,
    /// `no_answer`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Failure::Rejected => "rejected",
            Failure::Denied => "denied",
            Failure::Busy => "busy",
            Failure::NotSent => "not_sent",
            Failure::NoAnswer => "no_answer",
        }
    }
}

/// An error type that sorts itself into a [`Failure`]: one exhaustive `match`, no `_` arm, in the
/// type's own module. A new variant does not compile until it says what it means for a payload.
/// `ar3_1_no_second_classifier` (azlin-proto's tests) fails on a status list or a message search
/// anywhere else.
pub trait Classified {
    /// What this error says about the call that ended in it.
    fn failure(&self) -> Failure;
}

/// Proof that a call surely had no effect: the only licence for a compensation (a drive given
/// back, an id forgotten, a refund undone, a set-aside key dropped). It is minted by
/// [`Undoable::of`] from a classified error, or by [`Outcome::undoable`] from a refused call, and
/// by nothing else: it cannot be built, cloned, defaulted or read from the wire, and a
/// compensation takes it by value.
///
/// ```compile_fail,E0599
/// use azlin_proto::outcome::Undoable;
/// fn undo(_proof: Undoable) {}
/// # fn mint(u: Undoable) {
/// undo(u.clone()); // one proof licenses one compensation
/// # }
/// ```
///
/// ```compile_fail,E0423
/// use azlin_proto::outcome::Undoable;
/// let _ = Undoable(()); // no constructor outside this module
/// ```
#[must_use = "an Undoable is the licence for one compensation: hand it to the compensation"]
#[derive(Debug)]
pub struct Undoable(());

impl Undoable {
    /// The proof for an error whose call surely had no effect; none when it may have applied.
    pub fn of<E: Classified>(e: &E) -> Option<Undoable> {
        (!e.failure().may_have_applied()).then_some(Undoable(()))
    }
}

/// Proof that the far end judged the payload: the one reason to drop it for good (an event batch
/// the database rejected, a version the provider will never take). Minted by [`Judged::of`]
/// only; same rules as [`Undoable`].
///
/// ```compile_fail,E0599
/// use azlin_proto::outcome::Judged;
/// # fn mint(j: Judged) {
/// let _ = j.clone();
/// # }
/// ```
#[must_use = "a Judged is the licence to drop a payload: hand it to the drop"]
#[derive(Debug)]
pub struct Judged(());

impl Judged {
    /// The proof for an error the far end judged the payload with; none for anything else.
    pub fn of<E: Classified>(e: &E) -> Option<Judged> {
        e.failure().drops_payload().then_some(Judged(()))
    }
}

impl<T, E: Classified> Outcome<T, E> {
    /// A call's result, its error sorted by [`Classified`] (the same sorting as [`Outcome::of`]
    /// for a type that has not moved from [`MayHaveApplied`] yet).
    pub fn classified(r: Result<T, E>) -> Outcome<T, E> {
        match r {
            Ok(v) => Outcome::Done(v),
            Err(e) if e.failure().may_have_applied() => Outcome::Unknown(e),
            Err(e) => Outcome::Refused(e),
        }
    }
}

impl<T, E> Outcome<T, E> {
    /// The licence for a compensation: only a call that surely had no effect gives one. For a
    /// type that is [`Classified`] use [`Undoable::of`]; this is the same proof from an
    /// [`Outcome`] already sorted by [`MayHaveApplied`].
    pub fn undoable(&self) -> Option<Undoable> {
        self.may_compensate().then_some(Undoable(()))
    }
}

// ---- evidence (RF15, class K30) --------------------------------------------------------------------

/// What a check looked at (class K30, RF15): a pass is an observation, not a sentence. A harness
/// check that passes returns one of these, and the only way to make one is to say how many
/// things it looked at ([`Evidence::looked`], which refuses 0: "nothing observed" is a failure,
/// never a pass) or to name why nothing could be looked at ([`Evidence::vacuous`], the single
/// counted exit that the run's summary lists by its reason).
///
/// Its fields are private and it has no `Default`: a pass cannot be written without one of the
/// two constructors.
///
/// ```compile_fail,E0451
/// use azlin_proto::outcome::Evidence;
/// let _ = Evidence { seen: None, of: "x", detail: String::new() };
/// ```
///
/// ```compile_fail,E0599
/// let _ = azlin_proto::outcome::Evidence::default();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// How many things were looked at; none for a vacuous pass.
    seen: Option<std::num::NonZeroU64>,
    /// What kind of thing was looked at (`"disks"`, `"requests"`); for a vacuous pass, why
    /// nothing was.
    of: &'static str,
    /// What was found, in a sentence an operator reads.
    detail: String,
}

impl Evidence {
    /// The check looked at `n` things of kind `of` and found what `detail` says. Looking at
    /// nothing is not evidence: `Err("nothing observed: no <of>")`, so a check that observed no
    /// disk, no request, no row cannot pass by finding nothing wrong.
    ///
    /// # Errors
    ///
    /// When `n` is 0.
    pub fn looked(
        n: usize,
        of: &'static str,
        detail: impl std::fmt::Display,
    ) -> Result<Evidence, String> {
        match std::num::NonZeroU64::new(u64::try_from(n).unwrap_or(u64::MAX)) {
            Some(seen) => Ok(Evidence {
                seen: Some(seen),
                of,
                detail: detail.to_string(),
            }),
            None => Err(format!("nothing observed: no {of}")),
        }
    }

    /// A pass that observed nothing, on purpose: the property holds because nothing could break
    /// it here (a precondition-only step, a scenario that needs no load). The reason is the
    /// summary's line, so the number of these is visible and each is justified.
    #[must_use]
    pub fn vacuous(because: &'static str) -> Evidence {
        Evidence {
            seen: None,
            of: because,
            detail: String::new(),
        }
    }

    /// How many things were looked at (0 for a vacuous pass).
    #[must_use]
    pub fn seen(&self) -> u64 {
        self.seen.map_or(0, std::num::NonZeroU64::get)
    }

    /// What kind of thing was looked at, or, for a vacuous pass, why nothing was.
    #[must_use]
    pub fn of(&self) -> &'static str {
        self.of
    }

    /// What was found.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// Whether this is a pass that observed nothing on purpose.
    #[must_use]
    pub fn is_vacuous(&self) -> bool {
        self.seen.is_none()
    }
}

impl fmt::Display for Evidence {
    /// `found what (12 disks looked at)`; for a vacuous pass `vacuous: why`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.seen {
            Some(n) => write!(f, "{} ({n} {} looked at)", self.detail, self.of),
            None => write!(f, "vacuous: {}", self.of),
        }
    }
}
