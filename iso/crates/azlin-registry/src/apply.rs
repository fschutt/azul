//! The apply plumbing every registry transition shares (planning/architecture.md section 1.4
//! rules 1, 3, 10 and 11; section 2.4 "No entry can stop the group" and "the leader first applies
//! each batch in a scratch transaction"; section 2.5 status codes; build unit S9, lane W1-S9a).
//!
//! An apply function is PURE: `fn(&impl RegistryRead, &ApplyCtx, &Cmd) -> Result<Applied<Reply>,
//! ApplyError>`. It reads the registry, knows what [`ApplyCtx`] tells it and nothing else (no clock,
//! no randomness, no node-local configuration: everything arrives in the command, drawn by the
//! proposer), and returns the changes, the events and the effects of its entry together with the
//! reply. The caller commits the changes; an apply that refuses a request still returns `Ok`
//! (a refusal with effects, like the revocation of a reused token's family, is an `Ok(Applied)`
//! whose reply is the refusal); an `Err` is an infrastructure failure or a broken invariant.
//!
//! The status code of a refusal is azlin-contract's: [`Code`] is `azlin_contract::native::Status`
//! and [`Class`] is `StatusClass` (COMMON-W1R R3e): the registry defines neither.

use azlin_regbase::{LeaderTime, LogIndex, MetaGroupId};

pub use azlin_contract::native::{Status as Code, StatusClass as Class};

use crate::events::{DerivedEvent, Effect};
use crate::store::Change;

/// ALL an apply may know about its entry: the metadata group it runs in, the entry's Raft log
/// index and the leader's stamp of the entry. No clock, no randomness, no node-local state
/// (planning/architecture.md section 1.4 rule 1: every voter applies the same entry to the same
/// state and must reach the same verdict).
///
/// Implements planning/architecture.md section 2.4 ("Time is the leader's stamp, checked").
///
/// Caller: every `apply_*` function; S9i builds one per entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplyCtx {
    /// The metadata group the entry belongs to.
    pub group: MetaGroupId,
    /// The entry's Raft log index.
    pub index: LogIndex,
    /// The time the leader stamped into the entry.
    pub now: LeaderTime,
}

impl ApplyCtx {
    /// The context of one entry.
    pub const fn new(group: MetaGroupId, index: LogIndex, now: LeaderTime) -> ApplyCtx {
        ApplyCtx { group, index, now }
    }
}

/// What an apply returns: the changes to commit (in order), the events derived from the entry, the
/// effects other units carry out, and the reply for the requester. Dropping it without committing
/// is the dry run.
///
/// Implements planning/architecture.md section 1.4 rule 3 (a pure function of the entry) and
/// section 5.13 (events).
///
/// Caller: every `apply_*` function; `Fixture::commit`; S9i's batch.
#[must_use = "an Applied holds the changes of an entry: commit them or drop them on purpose"]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Applied<R> {
    /// The writes, in order.
    pub changes: Vec<Change>,
    /// The events derived from the entry.
    pub events: Vec<DerivedEvent>,
    /// The effects for other units.
    pub effects: Vec<Effect>,
    /// The reply for the requester.
    pub reply: R,
}

impl<R> Applied<R> {
    /// A reply with no change, no event and no effect: a request that changed nothing (a refusal
    /// that spent nothing, a repeat).
    pub fn nothing(reply: R) -> Applied<R> {
        Applied {
            changes: Vec::new(),
            events: Vec::new(),
            effects: Vec::new(),
            reply,
        }
    }

    /// The same changes, events and effects with another reply.
    pub fn map<S>(self, reply: impl FnOnce(R) -> S) -> Applied<S> {
        Applied {
            changes: self.changes,
            events: self.events,
            effects: self.effects,
            reply: reply(self.reply),
        }
    }
}

/// A refusal of a request: the status code of planning/architecture.md section 2.5 (its class
/// says how the client retries), a stable machine word for the one refusal, and whether the
/// request spent nothing (a token that was refused but not consumed can be presented again).
///
/// Every unit's refusal enum implements it; the tests of each unit run its variants through
/// [`refusal_defects`].
///
/// Implements planning/architecture.md section 2.5 and section 1.4 rule 10 ("Every error has one
/// class").
///
/// Caller: the refusal enums of S9b, S9c, S9d, S9f, S9g; the node answers with `code` and `reason`.
pub trait Refusal: core::fmt::Debug {
    /// The status code of the answer (never `ok`).
    fn code(&self) -> Code;

    /// The stable machine word of this refusal (`token_reuse`): lower-case snake case, unique
    /// within its unit.
    fn reason(&self) -> &'static str;

    /// Whether the request spent nothing: its token or proof may be presented again.
    fn spent_nothing(&self) -> bool;
}

/// What is wrong with a refusal, as words; empty when it is well formed: the code is a status that
/// is a refusal (not `ok`, and with a class), the reason is a non-empty lower-case snake case ASCII
/// word. A test of each unit runs every variant of its refusal enum through it.
///
/// Seam: the refusal tables of S9b, S9c, S9d, S9f and S9g (their `refusals_are_named_in_2_5`
/// checks) and `testkit`.
pub fn refusal_defects(refusal: &dyn Refusal) -> Vec<&'static str> {
    let mut defects = Vec::new();
    if refusal.code() == Code::Ok {
        defects.push("the code is ok: a refusal has a status that is a failure");
    }
    if refusal.code().class().is_none() {
        defects.push("the code has no class");
    }
    let reason = refusal.reason();
    if reason.is_empty() {
        defects.push("the reason is empty");
    }
    if !reason
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        defects.push("the reason is not lower-case snake case ASCII");
    }
    if reason.starts_with('_') || reason.ends_with('_') || reason.contains("__") {
        defects.push("the reason has a stray underscore");
    }
    defects
}
