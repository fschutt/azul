//! How long a rollout waits before a gate that is shut.
//!
//! There are two reasons to wait, and each has its own time. A server that is not healthy gets two minutes: longer than that it is no
//! hiccup, and a person has to look. The pieces of a server that was away need as long as the repair does, half an hour for
//! example.
//!
//! The two minutes count from the look at which the first server was not healthy, and they begin anew when all are healthy again.
//! With one clock for both, a rollout that had waited half an hour for pieces ended at the first heartbeat that came late.

use std::time::{Duration, Instant};

/// Why the gate is shut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shut {
    /// A server is not ready, says nothing, or misses pieces.
    NotHealthy,
    /// All servers are healthy, and some pieces are not at home yet.
    PiecesAway,
}

/// Whether to look once more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Then {
    LooksAgain,
    GivesUp,
}

/// The wait of a rollout before one server.
#[derive(Debug)]
pub struct Patience {
    began: Instant,
    /// Since when a server is not healthy, without a look in between at which all were.
    unhealthy_since: Option<Instant>,
    healthy_in: Duration,
    home_in: Duration,
}

impl Patience {
    /// `home_in` is the most for everything together, so a server that comes and goes does not hold a rollout for ever.
    #[must_use]
    pub fn new(began: Instant, healthy_in: Duration, home_in: Duration) -> Patience {
        Patience {
            began,
            unhealthy_since: None,
            healthy_in,
            home_in: home_in.max(healthy_in),
        }
    }

    /// The gate was shut at this look.
    pub fn after(&mut self, shut: Shut, now: Instant) -> Then {
        let waited = |since: Instant| now.saturating_duration_since(since);
        let too_long_unhealthy = match shut {
            Shut::NotHealthy => {
                let since = *self.unhealthy_since.get_or_insert(now);
                waited(since) >= self.healthy_in
            }
            Shut::PiecesAway => {
                self.unhealthy_since = None;
                false
            }
        };
        if too_long_unhealthy || waited(self.began) >= self.home_in {
            Then::GivesUp
        } else {
            Then::LooksAgain
        }
    }
}

#[cfg(test)]
#[path = "patience_test.rs"]
mod tests;
