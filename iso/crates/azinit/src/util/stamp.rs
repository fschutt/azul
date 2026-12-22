//! A stamp judged against a clock that may have stepped back: the one derivation of "how old" and "due again" for
//! a time that a file or a row kept (D11 of the de-sync suite, ARCH29 9.10.10; `planning/architecture.md` 1.4 rule 2,
//! clock faults, and S40, time; X-AR2-C1, X-DELTA-NODE-INIT-26, B3-12).
//!
//! A node's clock is wrong in both directions for a while - a bad RTC before SNTP, an NTP step - and what a file
//! kept while it was ahead is a stamp from the future once it is corrected. A plain `now - stamp` goes negative or
//! saturates to zero: a freshness test reads such a copy as fresh for as long as the clock needs to catch up, and a
//! daily job waits that long plus its interval. A stamp ahead of the clock by more than one [`STEP`] (a step of the
//! clock is no reason to run a check twice in a row) has NO age: what it dates is unknown. A freshness test takes it
//! as stale and a schedule as due: every check that waits on a stamp is safe to run again, and none is safe to
//! skip for a year.

use azlin_proto::units::{Clock, Secs, UnixSecs};

/// How far ahead of the clock a stamp may be and still be the same moment: one step of the clock (an NTP correction).
pub const STEP: Secs = Secs::mins(10);

/// How old `stamp` is at `now`, both on clock `C`. A stamp ahead of `now` by no more than [`STEP`] is as old as `now`
/// (zero); one further ahead has no age (`None`): the clock that wrote it was ahead, or this one stepped back, and it
/// says nothing of when the thing happened.
#[must_use]
pub fn age<C: Clock>(stamp: UnixSecs<C>, now: UnixSecs<C>) -> Option<Secs> {
    match now.since(stamp) {
        Some(age) => Some(age),
        None if stamp.since(now).is_some_and(|ahead| ahead <= STEP) => Some(Secs::ZERO),
        None => None,
    }
}

/// Whether something last done at `last` is due again at `now`, `every` apart: its age has reached `every`, or it has
/// no age because `last` lies ahead of the clock (the check runs again: it is safe to).
#[must_use]
pub fn due<C: Clock>(last: UnixSecs<C>, now: UnixSecs<C>, every: Secs) -> bool {
    age(last, now).is_none_or(|age| age >= every)
}

#[cfg(test)]
mod tests {
    use azlin_proto::units::NodeClock;

    use super::*;

    const T: i64 = 1_800_000_000;
    const DAY: Secs = Secs::hours(24);

    fn at(secs: i64) -> UnixSecs<NodeClock> {
        UnixSecs::new(secs)
    }

    /// D11 (S40): behind the clock a stamp has its age; ahead by a step or less it is the present; further ahead -
    /// a day, a year, the end of the number line - it has none, and a check that waits on it is due. The edges
    /// (the interval's own second, the step's own second, a stamp that overflows the subtraction) are in it.
    #[test]
    fn d11_a_stamp_ahead_of_the_clock_by_more_than_a_step_has_no_age_and_its_check_is_due() {
        assert_eq!(age(at(T - 90), at(T)), Some(Secs::new(90)));
        assert!(
            !due(at(T - 86_399), at(T), DAY),
            "a second short of the interval"
        );
        assert!(due(at(T - 86_400), at(T), DAY), "the interval's own second");
        for ahead in [0, 1, 300, STEP.to_i64()] {
            assert_eq!(
                age(at(T + ahead), at(T)),
                Some(Secs::ZERO),
                "{ahead} s ahead is a step"
            );
            assert!(
                !due(at(T + ahead), at(T), DAY),
                "{ahead} s ahead was done just now"
            );
        }
        for ahead in [
            STEP.to_i64() + 1,
            3_600,
            86_400,
            6 * 86_400,
            400 * 86_400,
            i64::MAX,
        ] {
            let stamp = at(T.saturating_add(ahead));
            assert_eq!(age(stamp, at(T)), None, "{ahead} s ahead has no age");
            assert!(due(stamp, at(T), DAY), "{ahead} s ahead is no run: due");
        }
        assert_eq!(
            age(at(i64::MIN), at(i64::MAX)),
            None,
            "a difference that overflows is no age"
        );
    }
}
