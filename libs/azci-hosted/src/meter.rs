//! How long a job may go on: until the next look could use up its ticket, or its time is over.

use azlin_credits::server::ticket::Ticket;

/// Why a job is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The credit that was held for it is used.
    Credit,
    /// Its time is over.
    Time,
}

impl Stop {
    /// The line in the job's log.
    #[must_use]
    pub fn line(self) -> &'static str {
        match self {
            Stop::Credit => "azci: stopped, the credit held for this job is used up",
            Stop::Time => "azci: stopped, the time held for this job is over",
        }
    }
}

/// The meter of one job on one server.
#[derive(Debug, Clone)]
pub struct Meter {
    pub ticket: Ticket,
    /// Unix seconds: the token server's end for the job.
    pub stop_at: u64,
    /// The cores the job may use.
    pub cores: u32,
}

impl Meter {
    /// Whether the job has to stop NOW: when it goes on at full speed until the next look, `next_look_s` seconds away, it
    /// would pass its ticket or its time. So the cost never passes what was held, however fast the last seconds are.
    #[must_use]
    pub fn stop(&self, cpu_ms: u64, egress_bytes: u64, now_s: u64, next_look_s: u64) -> Option<Stop> {
        if now_s.saturating_add(next_look_s) >= self.stop_at.min(self.ticket.expires_at) {
            return Some(Stop::Time);
        }
        let most_ms = cpu_ms.saturating_add(next_look_s.saturating_mul(1000).saturating_mul(u64::from(self.cores)));
        let used = self.ticket.used_micros(whole_seconds(most_ms), egress_bytes);
        (used > self.ticket.cap_micros).then_some(Stop::Credit)
    }

    /// The receipt of a job: its CPU seconds, a begun one counted whole, and what it sent out; never more than the ticket
    /// pays, so a look that came late costs Azlin and not the customer.
    #[must_use]
    pub fn receipt(&self, cpu_ms: u64, egress_bytes: u64) -> (u64, u64) {
        let mut egress = egress_bytes;
        if self.ticket.used_micros(0, egress) > self.ticket.cap_micros {
            egress = largest(egress, |bytes| self.ticket.used_micros(0, bytes) <= self.ticket.cap_micros);
        }
        let cpu_s = largest(whole_seconds(cpu_ms), |s| self.ticket.used_micros(s, egress) <= self.ticket.cap_micros);
        (cpu_s, egress)
    }
}

fn whole_seconds(ms: u64) -> u64 {
    ms.div_ceil(1000)
}

/// The largest number up to `most` that `fits`; `fits` holds for 0 and, once it does not, never again.
fn largest(most: u64, fits: impl Fn(u64) -> bool) -> u64 {
    if fits(most) {
        return most;
    }
    let (mut good, mut bad) = (0, most);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if fits(middle) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    good
}

/// Whether a server can have used `cpu_s` seconds in `wall_s` seconds on `cores` cores (two seconds of slack for the clocks):
/// what the client checks a receipt with.
#[must_use]
pub fn is_credible(cpu_s: u64, wall_s: u64, cores: u32) -> bool {
    cpu_s <= wall_s.saturating_add(2).saturating_mul(u64::from(cores))
}

#[cfg(test)]
#[path = "meter_test.rs"]
mod tests;
