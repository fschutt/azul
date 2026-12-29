//! Whether a native command may go on running.
//!
//! A command that another member of the network sent runs because three people said yes: the owner of the network, the person at this machine and
//! whoever approved the repository. Each of them can take the yes back while the command runs, and a command may run for hours. So azci asks all of it
//! again every few seconds. Example: somebody types `azci set native-from-members off` on this machine while the tests of another member run. A few
//! seconds later azci ends every program in the box, and the log says which yes is gone.

use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use crate::{own_end::BoxEnd, refusal::Refusal};

/// How often azci asks while the command runs.
pub const EVERY: Duration = Duration::from_secs(5);
/// How long after a "no" azci asks once more. Whoever signs new settings writes their number first and the settings after it, and a look between the two
/// finds a number without its settings.
pub const AGAIN: Duration = Duration::from_secs(1);

type Ask<'a> = &'a dyn Fn() -> Result<(), Refusal>;

enum Said {
    /// It may go on, as of this moment.
    Yes(Instant),
    /// The first "no", at this moment.
    Doubt(Instant),
    /// The second "no" in a row, with its reason. It stays, whatever is switched on again later.
    No(Refusal),
}

enum Whose<'a> {
    Person,
    Member { ask: Ask<'a>, said: RefCell<Said> },
}

/// The permission of a command that runs.
pub struct Leave<'a>(Whose<'a>);

impl<'a> Leave<'a> {
    /// The person at this machine started the command: only they end it, with `azci cancel`.
    pub fn of_the_person() -> Leave<'static> {
        Leave(Whose::Person)
    }

    /// Another member sent it. `ask` looks at everything that let it run here. It was asked directly before the command began.
    pub fn of_a_member(ask: Ask<'a>) -> Leave<'a> {
        Leave(Whose::Member { ask, said: RefCell::new(Said::Yes(Instant::now())) })
    }

    /// Whether it was taken back. The loop that waits for the command calls this many times in a second, and only some of the calls ask.
    pub fn is_gone(&self) -> bool {
        self.is_gone_at(Instant::now())
    }

    pub fn is_gone_at(&self, now: Instant) -> bool {
        let Whose::Member { ask, said } = &self.0 else { return false };
        let mut said = said.borrow_mut();
        let next = match &*said {
            Said::No(_) => return true,
            Said::Yes(at) if now.saturating_duration_since(*at) < EVERY => return false,
            Said::Doubt(at) if now.saturating_duration_since(*at) < AGAIN => return false,
            Said::Yes(_) => ask().map_or(Said::Doubt(now), |()| Said::Yes(now)),
            Said::Doubt(_) => ask().map_or_else(Said::No, |()| Said::Yes(now)),
        };
        *said = next;
        matches!(*said, Said::No(_))
    }

    /// How the command ended: a box that was ended for this reason says so, and not that somebody cancelled the job.
    pub fn end(&self, end: BoxEnd) -> BoxEnd {
        match (&self.0, end) {
            (Whose::Member { said, .. }, BoxEnd::Cancelled) => match &*said.borrow() {
                Said::No(why) => BoxEnd::TakenBack(why.clone()),
                Said::Yes(_) | Said::Doubt(_) => BoxEnd::Cancelled,
            },
            (Whose::Member { .. } | Whose::Person, end) => end,
        }
    }
}

#[cfg(test)]
#[path = "own_leave_test.rs"]
mod tests;
