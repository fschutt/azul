//! A server: CPU, load, memory, swap, disks, inodes, network, uptime, the need to restart,
//! failed units, the state of the services, the errors of the journal, and how long the server
//! took to answer.
//!
//! The app asks with a signed order ([`crate::server_orders::watch`]). The program that carries it out takes its numbers from
//! `azlin_metrics::host`, as `azdrive monitor sample` does on the server once a minute, so a number from the app and a number from the server's own
//! history are the same number. A look changes nothing.
//!
//! The history of the time the app was closed is read with [`backfill`]: it asks the server for
//! what the timer wrote (`azdrive monitor dump`). A server without the timer has no such history,
//! and the page says so ([`sampler_gap`]).

use std::{sync::Arc, time::Instant};

use azlin_metrics::{
    dump::{ingest, Ingest},
    Kind, Sample, Store, Time, AHEAD_MAX,
};

use crate::{
    metrics::source::{with_label, Collected, Context, Gap, Part, Source},
    server_orders::watch::{unreadable, Asks, History, Measured, Server, Silent, Timer},
    words::{Outcome, Words},
};

/// A server the app looks at.
#[derive(Clone)]
pub struct ServerSource {
    /// The id of the server in the workspace (the label `server`).
    pub id: String,
    pub asks: Arc<dyn Asks>,
    /// Of a mail server the mail ports are looked at from inside, and the services of the mail.
    pub is: Server,
}

impl Source for ServerSource {
    fn id(&self) -> String {
        format!("server:{}", self.id)
    }

    fn part(&self) -> Part {
        Part::Servers
    }

    fn collect(&self, ctx: &Context) -> Collected {
        let mut out = Collected::default();
        let started = Instant::now();
        let answer = self.asks.look(self.is);
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let labels = [("server", self.id.as_str())];
        // 2 is "does not answer", 1 is "look at it"
        let down = |out: &mut Collected, how: f64| out.put(&ctx.limits, "server.reach.down", &labels, Kind::State, how);
        match answer {
            Err(why) => match Silent::of(&why) {
                Silent::Unreachable => {
                    down(&mut out, 2.0);
                    out.gaps.push(Gap::unreachable(Part::Servers, &self.id(), "all", why));
                }
                Silent::NoAnswer => {
                    down(&mut out, 1.0);
                    out.gaps.push(Gap::not_available(Part::Servers, &self.id(), "all", why));
                }
                Silent::NotAsked => out.gaps.push(Gap::not_available(Part::Servers, &self.id(), "all", why)),
            },
            Ok(numbers) => {
                // the numbers come from outside: a name or a label that does not fit is left out here
                let sample = |number: &Measured| {
                    let labels: Vec<(&str, &str)> = number.labels.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
                    Sample::new(&number.name, &labels, number.kind, number.value, &ctx.limits).ok()
                };
                let samples: Vec<Sample> = numbers.iter().filter_map(sample).collect();
                if samples.is_empty() {
                    down(&mut out, 1.0);
                    out.gaps.push(Gap::not_available(Part::Servers, &self.id(), "all", unreadable()));
                } else {
                    out.samples.extend(with_label(samples, "server", &self.id, &ctx.limits));
                    down(&mut out, 0.0);
                    out.put(&ctx.limits, "server.reach.ms", &labels, Kind::Gauge, ms);
                }
            }
        }
        out
    }
}

/// What the timer on a server is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampler {
    /// The program is not on the server.
    Missing,
    /// The program is there but is too old to know `monitor`.
    Old,
    /// The timer has written nothing yet.
    None,
    /// The newest look is older than ten minutes: the timer stopped.
    Stale,
    /// The times of the timer are later than our own clock, and none is recent.
    ClockAhead,
    /// Alive.
    Ok,
}

/// The gap a server without a live timer leaves: its history exists only while the app runs.
#[must_use]
pub fn sampler_gap(server: &str, state: Sampler) -> Option<Gap> {
    let key = match state {
        Sampler::Ok => return None,
        Sampler::Missing => "azworkspace-gap-sampler-missing",
        Sampler::Old => "azworkspace-gap-sampler-old",
        Sampler::None => "azworkspace-gap-sampler-none",
        Sampler::Stale => "azworkspace-gap-sampler-stale",
        Sampler::ClockAhead => "azworkspace-gap-sampler-clock",
    };
    Some(Gap::not_available(Part::Servers, &format!("server:{server}"), "history", Words::new(key)))
}

/// Asks the server whether its timer is alive. The server judges that by its own clock. When it says that its newest look is later than `now`,
/// our own clock, the answer is [`Sampler::ClockAhead`].
///
/// # Errors
///
/// The server could not be reached, or did not take the order.
pub fn check(asks: &dyn Asks, now: Time) -> Outcome<Sampler> {
    let by = |newest: Time, state| if newest > now.saturating_add(AHEAD_MAX) { Sampler::ClockAhead } else { state };
    Ok(match asks.timer()? {
        Timer::NoProgram => Sampler::Missing,
        Timer::OldProgram => Sampler::Old,
        Timer::NoTimer | Timer::Empty => Sampler::None,
        Timer::Stale { newest } => by(newest, Sampler::Stale),
        Timer::Alive { newest } => by(newest, Sampler::Ok),
    })
}

/// What a backfill did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Backfill {
    /// Lines read in all, across the pages.
    pub lines: usize,
    pub skipped: usize,
    /// Of the skipped lines, those with a time later than our own clock.
    pub ahead: usize,
    /// The newest time that was read (0 when nothing was).
    pub newest: Time,
    /// The server has no timer (or an old program): there was nothing to read.
    pub sampler: Option<Sampler>,
}

/// The most pages a backfill reads in one go. The whole history that a server keeps has about thirty.
pub const BACKFILL_PAGES: usize = 40;

/// What the timer on a server said, as the text of its pages, not yet put anywhere. A worker reads
/// it (it waits on the network); the thread that owns the history puts it in with [`absorb`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fetched {
    /// The pages, oldest first. Each is the text of one `azdrive monitor dump`.
    pub pages: Vec<String>,
    /// Set when the server has no readable timer: the pages are then empty.
    pub sampler: Option<Sampler>,
}

/// Asks the server for what its timer wrote since `since` (seconds since 1970). A long history
/// comes in pages: each page starts at the newest time of the one before. `now` is our own clock.
///
/// # Errors
///
/// The server could not be reached, or did not take the order.
pub fn fetch(asks: &dyn Asks, server: &str, since: Time, now: Time) -> Outcome<Fetched> {
    let mut fetched = Fetched::default();
    let mut from = since;
    // the pages are read once to find where the next one starts; the text is kept for `absorb`
    let mut scratch = Store::standard();
    for _ in 0..BACKFILL_PAGES {
        let page = match asks.history(from)? {
            History::Page(page) => page,
            History::NoProgram => return Ok(Fetched { sampler: Some(Sampler::Missing), ..fetched }),
            History::OldProgram => return Ok(Fetched { sampler: Some(Sampler::Old), ..fetched }),
            History::NoTimer => return Ok(Fetched { sampler: Some(Sampler::None), ..fetched }),
        };
        let got: Ingest = ingest(&mut scratch, &page, &[("server", server)], now);
        fetched.pages.push(page);
        if !got.truncated || got.newest <= from {
            break;
        }
        from = got.newest;
    }
    Ok(fetched)
}

/// Puts what [`fetch`] found into `store`, every series with the label `server`. `now` is our own clock: a line with a later time is left out.
pub fn absorb(store: &mut Store, server: &str, fetched: &Fetched, now: Time) -> Backfill {
    let mut report = Backfill { sampler: fetched.sampler, ..Backfill::default() };
    for page in &fetched.pages {
        let got: Ingest = ingest(store, page, &[("server", server)], now);
        report.lines += got.points + got.buckets;
        report.skipped += got.skipped;
        report.ahead += got.ahead;
        report.newest = report.newest.max(got.newest);
    }
    report
}

/// Reads what the timer on the server wrote since `since` into `store`: [`fetch`], then [`absorb`].
///
/// # Errors
///
/// The server could not be reached, or did not take the order.
pub fn backfill(asks: &dyn Asks, server: &str, store: &mut Store, since: Time, now: Time) -> Outcome<Backfill> {
    let fetched = fetch(asks, server, since, now)?;
    Ok(absorb(store, server, &fetched, now))
}
