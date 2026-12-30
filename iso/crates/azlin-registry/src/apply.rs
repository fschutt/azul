//! The apply plumbing every registry transition shares (planning/architecture.md section 1.4
//! rules 1, 3, 10 and 11; section 2.4 "No entry can stop the group" and "the leader first applies
//! each batch in a scratch transaction"; section 2.5 status codes; build unit S9, lane W1-S9a).
//!
//! An apply function is PURE: `fn(&impl RegistryRead, &ApplyCtx, &Cmd) -> Result<Applied<Reply>,
//! ApplyError>`. It reads the registry, knows what [`ApplyCtx`] tells it and nothing else (no clock,
//! no randomness, no node-local configuration: everything arrives in the command, drawn by the
//! proposer), and returns the changes, the events and the effects of its entry together with the
//! reply. The caller commits the changes; an apply that refuses a request still returns `Ok`
//! (the refusal is the reply); an `Err` is an infrastructure failure or a broken invariant.
//!
//! The status code of a refusal is azlin-contract's: [`Code`] is `azlin_contract::native::Status`
//! and [`Class`] is `StatusClass` (COMMON-W1R R3e): the registry defines neither.

use azlin_keys::Span;
use azlin_regbase::{LeaderTime, LogIndex, MetaGroupId};

pub use azlin_contract::native::{Status as Code, StatusClass as Class};
/// Whether the servers agree on the time of an entry.
pub use azlin_proto::raft::Sure;

use crate::error::StoreError;
use crate::events::{DerivedEvent, Effect};
use crate::store::{Change, RegistryRead};

/// ALL an apply may know about its entry: the metadata group it runs in, the entry's Raft log
/// index, the leader's stamp of the entry and whether the servers agree on that stamp. No clock, no
/// randomness, no node-local state (planning/architecture.md section 1.4 rule 1: every voter applies
/// the same entry to the same state and must reach the same verdict).
///
/// **The rule about waits.** An entry whose time is not agreed neither begins nor ends a wait. Whatever counts at once goes on: a
/// file is saved, a stolen laptop is thrown out, a wait is stopped.
/// - *Ends:* somebody who cuts the servers off from the time servers and sends them a false time would have his new device before
///   Anna can say no. [`ApplyCtx::has_ended`] says so.
/// - *Begins:* the time of the group can stand still, for example for thirty hours, and then go on. A wait of 48 hours that began in
///   hour 29 would be over 29 hours early. [`ApplyCtx::waits_begin`] says so.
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
    /// Whether the servers agree that this time has passed.
    pub sure: Sure,
}

/// A second, the smallest step of the leader's time.
const ONE_SECOND: Span = Span::secs(1);

impl ApplyCtx {
    /// The context of one entry.
    pub const fn new(group: MetaGroupId, index: LogIndex, now: LeaderTime, sure: Sure) -> ApplyCtx {
        ApplyCtx {
            group,
            index,
            now,
            sure,
        }
    }

    /// Whether a wait that lasts until `end` is over with this entry.
    ///
    /// Example: Anna's new phone counts from Sunday noon on. An entry of Sunday evening ends that, and one of Sunday evening whose time
    /// is not agreed does not: the phone waits until the servers know the time again.
    pub fn has_ended(&self, end: LeaderTime) -> bool {
        match self.sure {
            Sure::Agreed => end <= self.now,
            Sure::NotAgreed => false,
        }
    }

    /// Whether a wait may begin with this entry.
    ///
    /// # Errors
    ///
    /// The servers do not know the time. Whoever asked hears that and tries again later. What he wants to begin did not begin.
    pub fn waits_begin(&self) -> Result<(), TimeNotAgreed> {
        match self.sure {
            Sure::Agreed => Ok(()),
            Sure::NotAgreed => Err(TimeNotAgreed),
        }
    }

    /// The time that an entry of a signed log gets, the log of an account or the member list of a space. `first_end` is the end of the
    /// first wait that is open in that log ([`LogMark::due`](crate::entries::LogMark)).
    ///
    /// Devices work out from the times in such a log what counts. So the time of an entry that ends no wait has to lie before the end of
    /// the first one, or they would come to another result than the servers.
    ///
    /// Example: the thief's device counts from 12:00 on. At 12:30, while the servers do not agree on the time, Anna stops it. Her entry
    /// gets the time 11:59:59. For the servers and for each device that reads the log later, the stop came before the end.
    pub fn time_in_log(&self, first_end: Option<LeaderTime>) -> LeaderTime {
        match (self.sure, first_end) {
            (Sure::NotAgreed, Some(end)) if end <= self.now => {
                // The first second of 1970 has no second before it, and no wait ends there.
                end.checked_sub(ONE_SECOND).unwrap_or(end)
            }
            (Sure::NotAgreed, _) | (Sure::Agreed, _) => self.now,
        }
    }
}

/// The time up to which the waits in the rows are over, for whoever looks at `now`: never later than the time on which the servers agreed.
///
/// Example: the clock of one server runs a day ahead. Bob becomes an admin in twelve hours, and this server would say that he is one
/// already. The others said ten seconds ago how late it is, and his wait goes by that.
///
/// # Errors
///
/// The store did not answer.
///
/// Caller: whoever settles a signed list or asks whether a lock is over, for an entry and for a question alike.
pub fn settles_to(
    view: &(impl RegistryRead + ?Sized),
    now: LeaderTime,
) -> Result<LeaderTime, StoreError> {
    Ok(now.min(view.agreed_time()?))
}

/// The servers do not agree on the time, so no wait begins now. This is for the moment, and the same request can come again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the servers do not agree on the time now, so no wait can begin")]
pub struct TimeNotAgreed;

impl Refusal for TimeNotAgreed {
    fn code(&self) -> Code {
        Code::NotReady
    }

    fn reason(&self) -> &'static str {
        "time_not_agreed"
    }

    fn spent_nothing(&self) -> bool {
        true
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
