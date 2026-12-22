//! What a server says about itself to the other servers of its network, and what they make of it: a report of a few lines every two
//! seconds, and a standing that does not flap.

use std::collections::{BTreeMap, VecDeque};

use azlin_sdt::text::{hex, unhex};

use super::{
    seat::{self, Need, Seat},
    secrets::{self, Told},
};
use crate::store::valid_site_name;

/// The first line of a report.
pub static HEADER: &str = "azproxy-health 1";
/// The most lines of a report that are read.
const MOST_LINES: usize = 4096;
/// The last line of a report that has no room for more.
const CUT: &str = "cut\n";
/// The most bytes of a report.
pub const MOST_BYTES: usize = 128 * 1024;
/// The seconds between two questions to a server.
pub const EVERY_SECONDS: u64 = 2;
/// The failures in a row after which a server is down.
pub const DOWN_AFTER: u32 = 3;
/// The good answers in a row after which a server that was down is up again.
pub const UP_AFTER: u32 = 3;
/// The same for a server that went down [`FLAPS`] times within [`FLAP_SECONDS`].
pub const UP_AFTER_FLAPS: u32 = 15;
pub const FLAPS: usize = 3;
pub const FLAP_SECONDS: u64 = 300;

/// How the app of a site stands on a server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum App {
    /// The site has no app, or the server has no runner.
    #[default]
    None,
    Starting,
    Ready,
    Failed,
}

impl App {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            App::None => "none",
            App::Starting => "starting",
            App::Ready => "ready",
            App::Failed => "failed",
        }
    }

    fn of(word: &str) -> Option<App> {
        [App::None, App::Starting, App::Ready, App::Failed].into_iter().find(|app| app.word() == word)
    }
}

/// One site of a report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteLine {
    pub host: String,
    /// The version that is live, and the first 8 bytes of its root.
    pub version: u64,
    pub root: [u8; 8],
    pub app: App,
    /// The requests the app takes at the same moment.
    pub places: u32,
    /// The requests of the app that run now, with the ones that came from other servers.
    pub running: u32,
    /// Whether the app keeps files and nobody has said yet where it runs ([`seat`]).
    pub need: Need,
    /// How often the site was written to here since the start of the server ([`Report::boot`]).
    pub writes: u64,
    /// The secrets of the app that the server has, all but the ones of a database.
    pub secrets: Vec<Told>,
}

/// What a server says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// The version of azproxy.
    pub version: String,
    /// The version of the app runner, when there is one that answers.
    pub runner: Option<String>,
    /// A number made at the start of the server.
    pub boot: u64,
    pub cores: u32,
    /// The requests of all apps that run now.
    pub running: u32,
    /// The signed lists it holds: each network with its serial.
    pub lists: Vec<(String, u64)>,
    /// Where the apps that keep files run, as it has written it down.
    pub seats: BTreeMap<String, Seat>,
    /// The apps of which it says a seat that this version cannot read: nobody gives another one meanwhile.
    pub odd_seats: std::collections::BTreeSet<String>,
    pub sites: Vec<SiteLine>,
    /// The text ended before all of it was said.
    pub cut: bool,
}

fn plain(word: &str) -> bool {
    !word.is_empty() && word.len() <= 64 && word.bytes().all(|b| b.is_ascii_graphic())
}

fn optional(text: Option<String>) -> String {
    text.unwrap_or_else(|| "-".to_string())
}

impl Report {
    #[must_use]
    pub fn site(&self, host: &str) -> Option<&SiteLine> {
        self.sites.iter().find(|site| site.host == host)
    }

    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\nversion {}\nrunner {}\nboot {}\ncores {}\nrunning {}\n", self.version, optional(self.runner.clone()), self.boot, self.cores, self.running);
        let lists = self.lists.iter().map(|(network, serial)| format!("list {network} {serial}\n"));
        let seats = self.seats.iter().map(|(host, seat)| format!("seat {host} {}\n", seat.to_word()));
        let sites = self.sites.iter().map(|site| {
            format!(
                "site {} {} {} {} {} {} {} {} {}\n",
                site.host,
                site.version,
                hex(&site.root),
                site.app.word(),
                site.places,
                site.running,
                site.need.word(),
                site.writes,
                optional((!site.secrets.is_empty()).then(|| site.secrets.iter().map(Told::to_word).collect::<Vec<_>>().join(","))),
            )
        });
        let mut count = text.lines().count();
        for line in lists.chain(seats).chain(sites) {
            count += 1;
            if text.len() + line.len() + CUT.len() > MOST_BYTES || count >= MOST_LINES {
                text.push_str(CUT);
                break;
            }
            text.push_str(&line);
        }
        text
    }

    /// Reads a report. Words after the ones this version knows are left alone, so a newer server can say more.
    #[must_use]
    pub fn parse(text: &str) -> Option<Report> {
        let mut lines = text.lines().take(MOST_LINES);
        if text.len() > MOST_BYTES || lines.next() != Some(HEADER) {
            return None;
        }
        let mut report = Report::default();
        for line in lines {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["version", version] if plain(version) => report.version = (*version).to_string(),
                ["runner", runner] if plain(runner) => report.runner = (*runner != "-").then(|| (*runner).to_string()),
                ["boot", boot] => report.boot = boot.parse().ok()?,
                ["cores", cores] => report.cores = cores.parse().ok()?,
                ["running", running] => report.running = running.parse().ok()?,
                ["list", network, serial] if crate::home::valid_name(network) => report.lists.push(((*network).to_string(), serial.parse().ok()?)),
                // The word of a newer azproxy that this one cannot read costs this seat, and not the report.
                ["seat", host, word, ..] if valid_site_name(host) && report.seats.len() + report.odd_seats.len() < seat::MOST => match Seat::parse(word).filter(|_| words.len() == 3) {
                    Some(seat) => drop(report.seats.insert((*host).to_string(), seat)),
                    None => drop(report.odd_seats.insert((*host).to_string())),
                },
                ["cut"] => report.cut = true,
                ["site", host, version, root, app, places, running, need, writes, told, ..] => report.sites.push(SiteLine {
                    host: valid_site_name(host).then(|| (*host).to_string())?,
                    version: version.parse().ok()?,
                    root: unhex::<8>(root)?,
                    app: App::of(app)?,
                    places: places.parse().ok()?,
                    running: running.parse().ok()?,
                    need: Need::of(need)?,
                    writes: writes.parse().ok()?,
                    secrets: if *told == "-" { Vec::new() } else { told.split(',').take(secrets::MOST).map(Told::parse).collect::<Option<Vec<_>>>()? },
                }),
                _ => {}
            }
        }
        (!report.version.is_empty()).then_some(report)
    }
}

/// Whether a server counts as up. One answer brings up a server that was never seen; [`DOWN_AFTER`] failures in a row take one down, and
/// [`UP_AFTER`] good answers bring it back, or [`UP_AFTER_FLAPS`] when it went down often.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Standing {
    up: bool,
    seen: bool,
    failures: u32,
    good: u32,
    /// When it went down, the last [`FLAPS`] times.
    drops: VecDeque<u64>,
}

impl Standing {
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.up
    }

    /// Whether the last try failed.
    #[must_use]
    pub fn is_doubtful(&self) -> bool {
        self.failures > 0
    }

    /// Whether it has answered or failed often enough that its state is known.
    #[must_use]
    pub fn is_known(&self) -> bool {
        self.seen || self.failures >= DOWN_AFTER
    }

    fn is_flapping(&self, now: u64) -> bool {
        self.drops.len() >= FLAPS && self.drops.front().is_some_and(|first| now.saturating_sub(*first) < FLAP_SECONDS)
    }

    /// Whether the next answers decide something: a server that is up missed one, or one that was down answers again. One that goes up and
    /// down all the time is not asked faster for it.
    #[must_use]
    pub fn is_turning(&self, now: u64) -> bool {
        if self.up { self.failures > 0 } else { self.good > 0 && !self.is_flapping(now) }
    }

    /// Notes an answer or a failure at `now`; returns the new state when it changed.
    pub fn note(&mut self, answered: bool, now: u64) -> Option<bool> {
        if !answered {
            self.good = 0;
            self.failures = self.failures.saturating_add(1);
            if self.up && self.failures >= DOWN_AFTER {
                self.up = false;
                self.drops.push_back(now);
                while self.drops.len() > FLAPS {
                    self.drops.pop_front();
                }
                return Some(false);
            }
            return None;
        }
        self.failures = 0;
        if self.up {
            return None;
        }
        self.good = self.good.saturating_add(1);
        let needed = match (self.seen, self.is_flapping(now)) {
            (false, _) => 1,
            (true, true) => UP_AFTER_FLAPS,
            (true, false) => UP_AFTER,
        };
        if self.good < needed {
            return None;
        }
        (self.up, self.seen) = (true, true);
        Some(true)
    }
}

#[cfg(test)]
#[path = "health_test.rs"]
mod tests;
