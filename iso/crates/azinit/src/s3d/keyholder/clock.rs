//! The keyholder looks at its own clock.
//!
//! Whoever has something signed says which time stands in it: the leader's stamp of an entry, or the time of a head. The keyholder does not
//! believe that alone. An example: somebody takes over the program that asks, for one minute. If he could choose the time, he would leave
//! with heads of a team that are fresh next week and with credentials for a day on which he is thrown out already. So each time has to be
//! near the clock of the server on which the key lies.

use std::sync::Arc;

use azlin_keys::{Clock, ClockError, Span, UnixTime};
use azlin_regbase::LeaderTime;
use serde::{Deserialize, Serialize};

/// So far may a time lie from the clock of this server, before it or after it. The stamp can come from another server, whose clock is some
/// seconds off, and a head counts for ten minutes too.
pub const APART_MOST: Span = Span::minutes(10);

/// A time that is not signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnotherTime {
    #[error("the time {asked} lies more than ten minutes away from the clock of this server, which says {own}")]
    TooFar { asked: u64, own: u64 },
    #[error("the clock of this server does not say the time")]
    NoClock,
}

/// The clock of the server on which the keys lie.
#[derive(Clone)]
pub struct OwnClock(Arc<dyn Clock + Send + Sync>);

/// The clock of the operating system.
struct OfTheSystem;

impl Clock for OfTheSystem {
    fn now(&self) -> Result<UnixTime, ClockError> {
        let now = u64::try_from(crate::util::now());
        now.map(UnixTime::from_secs)
            .map_err(|_| ClockError::BeforeEpoch)
    }
}

impl OwnClock {
    /// The one of this server.
    #[must_use]
    pub fn of_this_server() -> OwnClock {
        OwnClock(Arc::new(OfTheSystem))
    }

    /// Another one, which a test sets.
    #[cfg(test)]
    pub(crate) fn of_a_test(clock: impl Clock + Send + Sync + 'static) -> OwnClock {
        OwnClock(Arc::new(clock))
    }

    /// The time that it shows, in seconds.
    ///
    /// # Errors
    /// It does not say the time.
    pub fn now(&self) -> Result<u64, AnotherTime> {
        let now = self.0.now().map_err(|_| AnotherTime::NoClock)?;
        Ok(now.as_secs())
    }

    /// Looks whether `asked` is near the time that this clock shows.
    ///
    /// # Errors
    /// It is not, or the clock does not say the time. Then nothing is signed.
    pub fn agrees(&self, asked: LeaderTime) -> Result<(), AnotherTime> {
        let (asked, own) = (asked.as_secs(), self.now()?);
        if asked.abs_diff(own) > APART_MOST.as_secs() {
            return Err(AnotherTime::TooFar { asked, own });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "clock_test.rs"]
mod tests;
