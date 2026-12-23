//! The last 24 hours of one site, as its servers counted them: what the Monitor, Versions and Health screens of the Pages section show.
//!
//! The numbers are those of `azproxy status --network NAME --site HOST --json`. Each server counts its own visitors in steps of five
//! minutes; [`SiteDay::merged`] puts the servers of a network together. Requests and errors add up. A server tells its speed
//! and not each request, so the speed of several servers together is the one of the slowest: that many answers of every server kept it. The
//! time in the app is a mean, weighted with the requests that went to the app.

use serde_json::Value;

/// The most servers, steps and versions of one answer that are read.
const MAX_SERVERS: usize = 64;
const MAX_STEPS: usize = 288;
const MAX_VERSIONS: usize = 12;
/// A server writes its numbers at least every ten minutes. Older than this, its azproxy has stopped or cannot write.
const OLD_SECONDS: u64 = 1_200;

/// Five minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// Seconds since 1970.
    pub start: u64,
    pub requests: u64,
    pub errors: u64,
    /// Half of the answers took at most this long, in microseconds.
    pub p50_us: u64,
    pub p95_us: u64,
    pub cache_hits: u64,
    pub cache_asks: u64,
    /// The mean time in the app and in the database for one request that the app answered.
    pub app_us: u64,
    pub database_us: u64,
    pub memory_bytes: u64,
    /// The most requests of one minute. For several servers together it is the most there can have been: their minutes need not be the same one.
    pub peak: u64,
    /// The requests that went to the app: what the two times above are means of.
    pub app_count: u64,
}

/// The certificate of a site on one server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Certificate {
    #[default]
    None,
    /// The pair that the server made itself: a visitor gets a warning.
    SelfSigned,
    Ended,
    /// The days it is still valid.
    Days(u64),
}

/// The requests and errors of one version in the last ten minutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VersionTally {
    pub version: u64,
    pub requests: u64,
    pub errors: u64,
}

/// The visitors of one version, and how many of them saw it fail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VersionCrowd {
    pub version: u64,
    pub visitors: u64,
    pub failed: u64,
}

/// A version that a server took back by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TakenBack {
    pub at: u64,
    pub new: VersionCrowd,
    pub old: VersionCrowd,
}

/// The app or the SQL relay of a site on one server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Service {
    /// `ready`, `starting` or `failed`.
    pub state: String,
    pub since: u64,
    pub note: String,
}

/// What all processes of the app of a site hold together on one server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMemory {
    Holds {
        held_bytes: u64,
        /// The limit that the site has for all of them; `None` for a site without one.
        limit_bytes: Option<u64>,
        processes: u64,
        /// How often the system ended a process of the app because of the memory.
        ends_for_memory: u64,
    },
    /// The app sleeps, starts, or failed.
    NoProcess { ends_for_memory: u64 },
    /// The app runner of the server has no such site.
    NotAtRunner,
    /// The app runner did not answer.
    NoAnswer,
    /// The server says something that this program does not know.
    NotKnown,
}

/// One server of the network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerDay {
    pub name: String,
    pub reachable: bool,
    /// Whether the server counts: one of an earlier version does not.
    pub counts: bool,
    pub checked: u64,
    pub requests: u64,
    pub errors: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub steps: Vec<Step>,
    pub surges: Vec<(u64, u64)>,
    pub versions: Vec<VersionTally>,
    pub live: Option<u64>,
    /// The new version, the old one, and the percent of the visitors that get the new one.
    pub rollout: Option<(u64, Option<u64>, u8)>,
    pub taken_back: Option<TakenBack>,
    pub pinned: bool,
    /// The memory the site holds, and what the server has for all sites.
    pub memory_bytes: u64,
    pub memory_total: u64,
    /// The memory that is kept free for a page that suddenly has many visitors.
    pub memory_free: u64,
    pub certificate: Certificate,
    pub app: Option<Service>,
    pub relay: Option<Service>,
    /// `None` for a site without an app.
    pub app_memory: Option<AppMemory>,
}

/// One site on every server of its network.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SiteDay {
    pub host: String,
    pub servers: Vec<ServerDay>,
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text(value: &Value, key: &str, most: usize) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or("").chars().filter(|c| !c.is_control()).take(most).collect()
}

fn tally(value: &Value) -> VersionTally {
    VersionTally { version: number(value, "version"), requests: number(value, "requests"), errors: number(value, "errors") }
}

fn crowd(value: &Value) -> VersionCrowd {
    VersionCrowd { version: number(value, "version"), visitors: number(value, "visitors"), failed: number(value, "failed") }
}

fn service(value: Option<&Value>) -> Option<Service> {
    let value = value.filter(|value| value.is_object())?;
    Some(Service { state: text(value, "state", 20), since: number(value, "since"), note: text(value, "note", 300) })
}

fn app_memory(value: Option<&Value>) -> Option<AppMemory> {
    let value = value.filter(|value| value.is_object())?;
    let mib = |key: &str| value.get(key).and_then(Value::as_u64).map(|mib| mib.saturating_mul(1 << 20));
    let ends_for_memory = value["ends_for_memory"].as_u64();
    Some(match value["is"].as_str() {
        Some("holds") => match (mib("held_mib"), value["processes"].as_u64(), ends_for_memory) {
            (Some(held_bytes), Some(processes), Some(ends_for_memory)) => AppMemory::Holds { held_bytes, limit_bytes: mib("limit_mib"), processes, ends_for_memory },
            (None, _, _) | (_, None, _) | (_, _, None) => AppMemory::NotKnown,
        },
        Some("no-process") => ends_for_memory.map_or(AppMemory::NotKnown, |ends_for_memory| AppMemory::NoProcess { ends_for_memory }),
        Some("not-at-runner") => AppMemory::NotAtRunner,
        Some("no-answer") => AppMemory::NoAnswer,
        Some(_) | None => AppMemory::NotKnown,
    })
}

fn certificate(value: Option<&Value>) -> Certificate {
    let Some(value) = value.filter(|value| value.is_object()) else { return Certificate::None };
    // A server of tomorrow says `none` and `self_signed` for its own pair, the one of today says it in the state.
    if value["self_signed"] == true || value["state"] == "self-signed" {
        return Certificate::SelfSigned;
    }
    match (value["state"].as_str(), value["ended"] == true) {
        (None | Some("none"), _) => Certificate::None,
        (_, true) => Certificate::Ended,
        _ => Certificate::Days(number(value, "days_left")),
    }
}

fn server(value: &Value, host: &str) -> ServerDay {
    let mut out = ServerDay { name: text(value, "name", 100), reachable: value.get("reachable").and_then(Value::as_bool) == Some(true), ..ServerDay::default() };
    if let Some(memory) = value.get("memory") {
        (out.memory_total, out.memory_free) = (number(memory, "total_bytes"), number(memory, "surge_headroom_bytes"));
    }
    let Some(site) = list(value, "sites").iter().find(|site| site.get("host").and_then(Value::as_str) == Some(host)) else { return out };
    out.live = site.get("live").and_then(|live| live.get("version")).and_then(Value::as_u64);
    out.rollout = site.get("rollout").and_then(|rollout| Some((rollout.get("new_version")?.as_u64()?, rollout.get("old_version").and_then(Value::as_u64), u8::try_from(number(rollout, "percent")).ok()?)));
    out.taken_back = site.get("rolled_back").filter(|back| back.is_object()).map(|back| TakenBack { at: number(back, "at"), new: crowd(&back["new"]), old: crowd(&back["old"]) });
    out.pinned = site.get("pinned").and_then(Value::as_bool).unwrap_or(false);
    out.memory_bytes = number(site, "memory_index_bytes") + number(site, "memory_body_bytes") + number(site, "app_cache_bytes");
    out.certificate = certificate(site.get("certificate"));
    out.app_memory = app_memory(site.get("app_memory"));
    if let Some(services) = site.get("services") {
        (out.app, out.relay) = (service(services.get("app")), service(services.get("relay")));
    }
    let Some(traffic) = site.get("traffic").filter(|traffic| traffic.is_object()) else { return out };
    out.counts = true;
    (out.checked, out.requests, out.errors, out.p50_us, out.p95_us) = (number(traffic, "checked"), number(traffic, "requests"), number(traffic, "errors"), number(traffic, "p50_us"), number(traffic, "p95_us"));
    out.versions = list(traffic, "versions").iter().take(MAX_VERSIONS).map(tally).collect();
    out.surges = list(traffic, "surges").iter().take(MAX_STEPS).filter_map(|pair| Some((pair.get(0)?.as_u64()?, pair.get(1)?.as_u64()?))).collect();
    out.steps = list(traffic, "steps")
        .iter()
        .take(MAX_STEPS)
        .map(|row| {
            let at = |index: usize| row.get(index).and_then(Value::as_u64).unwrap_or(0);
            Step { start: at(0), requests: at(1), errors: at(2), p50_us: at(3), p95_us: at(4), cache_hits: at(5), cache_asks: at(6), app_us: at(7), database_us: at(8), memory_bytes: at(9), peak: at(10), app_count: at(11) }
        })
        .collect();
    out
}

/// `part` of `whole` in tenths of a percent.
#[must_use]
pub fn per_mille(part: u64, whole: u64) -> u64 {
    part.saturating_mul(1_000).checked_div(whole).unwrap_or(0)
}

/// The mean of two means, each weighted with its count.
fn weighted(a: u64, a_count: u64, b: u64, b_count: u64) -> u64 {
    a.saturating_mul(a_count).saturating_add(b.saturating_mul(b_count)).checked_div(a_count.saturating_add(b_count)).unwrap_or(0)
}

impl ServerDay {
    /// Whether the numbers are so old that nobody can say how the server is now.
    #[must_use]
    pub fn is_old(&self, now: u64) -> bool {
        self.counts && now.saturating_sub(self.checked) > OLD_SECONDS
    }
}

impl SiteDay {
    /// Reads the answer of `azproxy status ... --json`; `None` for a text that is none.
    #[must_use]
    pub fn parse(json: &[u8], host: &str) -> Option<SiteDay> {
        let value: Value = serde_json::from_slice(json).ok()?;
        let servers = value.get("proxies")?.as_array()?.iter().take(MAX_SERVERS).map(|proxy| server(proxy, host)).collect();
        Some(SiteDay { host: host.to_string(), servers })
    }

    /// The same for every site that a server in the answer has, in the order of the names.
    #[must_use]
    pub fn parse_all(json: &[u8]) -> Option<Vec<SiteDay>> {
        let value: Value = serde_json::from_slice(json).ok()?;
        let proxies: Vec<&Value> = value.get("proxies")?.as_array()?.iter().take(MAX_SERVERS).collect();
        let hosts: std::collections::BTreeSet<&str> = proxies.iter().flat_map(|proxy| list(proxy, "sites")).filter_map(|site| site.get("host")?.as_str()).collect();
        let has = |proxy: &Value, host: &str| list(proxy, "sites").iter().any(|site| site.get("host").and_then(Value::as_str) == Some(host));
        // a server that answers and does not have the site is no server of this site
        let of = |host: &str| proxies.iter().filter(|proxy| has(proxy, host)).map(|proxy| server(proxy, host)).collect();
        Some(hosts.into_iter().map(|host| SiteDay { host: host.to_string(), servers: of(host) }).collect())
    }

    /// The steps of all servers put together, the oldest first.
    #[must_use]
    pub fn merged(&self) -> Vec<Step> {
        let mut out: std::collections::BTreeMap<u64, Step> = std::collections::BTreeMap::new();
        for step in self.servers.iter().flat_map(|server| &server.steps) {
            let sum = out.entry(step.start).or_insert(Step { start: step.start, ..Step::default() });
            (sum.p50_us, sum.p95_us) = (sum.p50_us.max(step.p50_us), sum.p95_us.max(step.p95_us));
            for (mine, theirs) in [(&mut sum.app_us, step.app_us), (&mut sum.database_us, step.database_us)] {
                *mine = weighted(*mine, sum.app_count, theirs, step.app_count);
            }
            sum.app_count += step.app_count;
            sum.requests += step.requests;
            sum.errors += step.errors;
            sum.cache_hits += step.cache_hits;
            sum.cache_asks += step.cache_asks;
            sum.memory_bytes += step.memory_bytes;
            sum.peak += step.peak;
        }
        out.into_values().collect()
    }

    /// The names of the servers whose visitors are in none of the sums: they do not answer, or they do not count.
    #[must_use]
    pub fn missing(&self) -> Vec<&str> {
        self.servers.iter().filter(|server| !server.reachable || !server.counts).map(|server| server.name.as_str()).collect()
    }

    /// The share that is on. Servers can differ, because each one goes back by itself: the one that still gives the most counts.
    #[must_use]
    pub fn rollout(&self) -> Option<(u64, Option<u64>, u8)> {
        self.servers.iter().filter_map(|server| server.rollout).filter(|(_, _, percent)| (1..100).contains(percent)).max_by_key(|(_, _, percent)| *percent)
    }

    /// The servers that count their visitors.
    pub fn counting(&self) -> impl Iterator<Item = &ServerDay> {
        self.servers.iter().filter(|server| server.counts)
    }

    #[must_use]
    pub fn requests(&self) -> u64 {
        self.counting().map(|server| server.requests).sum()
    }

    #[must_use]
    pub fn errors(&self) -> u64 {
        self.counting().map(|server| server.errors).sum()
    }

    /// The speed that half, and that 95 of 100 answers kept, in microseconds.
    #[must_use]
    pub fn speed_us(&self) -> (u64, u64) {
        self.counting().fold((0, 0), |(p50, p95), server| (p50.max(server.p50_us), p95.max(server.p95_us)))
    }

    /// The busiest five minutes: the requests of its busiest minute, and when it began.
    #[must_use]
    pub fn peak(&self) -> Option<(u64, u64)> {
        self.merged().into_iter().max_by_key(|step| step.peak).filter(|step| step.peak > 0).map(|step| (step.peak, step.start))
    }

    /// The spells with far more visitors than usual, seen by any server, joined where they touch.
    #[must_use]
    pub fn surges(&self) -> Vec<(u64, u64)> {
        let mut all: Vec<(u64, u64)> = self.counting().flat_map(|server| server.surges.iter().copied()).collect();
        all.sort_unstable();
        let mut out: Vec<(u64, u64)> = Vec::new();
        for (from, to) in all {
            match out.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => out.push((from, to)),
            }
        }
        out
    }

    /// The versions that answered in the last ten minutes, the newest first.
    #[must_use]
    pub fn versions(&self) -> Vec<VersionTally> {
        let mut out: Vec<VersionTally> = Vec::new();
        for one in self.counting().flat_map(|server| &server.versions) {
            match out.iter_mut().find(|sum| sum.version == one.version) {
                Some(sum) => (sum.requests, sum.errors) = (sum.requests + one.requests, sum.errors + one.errors),
                None => out.push(*one),
            }
        }
        out.sort_by_key(|one| std::cmp::Reverse(one.version));
        out
    }

    /// A company with one busy day, for the pictures and the tests: two servers, a surge after noon, and a version that is being
    /// rolled out. With `failing`, the new version failed and one server took it back.
    #[must_use]
    pub fn sample(host: &str, now: u64, failing: bool) -> SiteDay {
        let start = now - now % 300 - 287 * 300;
        // The surge begins at two in the afternoon, whenever the day of the picture starts.
        let two = (0..288u64).find(|at| (start + at * 300) % 86_400 == 14 * 3_600).unwrap_or(0).min(284);
        let server = |name: &str, tilt: u64| {
            let steps: Vec<Step> = (0..288u64)
                .map(|at| {
                    // The curve of a day: quiet at night, full in the afternoon, with a surge of twenty minutes.
                    let hour = ((start + at * 300) / 3_600) % 24;
                    let base = [6, 4, 3, 3, 4, 8, 18, 34, 52, 64, 70, 74, 78, 76, 72, 70, 66, 60, 54, 46, 38, 28, 18, 10][usize::try_from(hour).unwrap_or(0)];
                    let surge = if (two..two + 4).contains(&at) { 5 } else { 1 };
                    let wave = (at * 7 + tilt * 3) % 9;
                    let requests = (base * 5 + wave * 4) * surge;
                    Step {
                        start: start + at * 300,
                        requests,
                        errors: if at % 23 == tilt % 23 { 1 } else { 0 } + u64::from(surge > 1),
                        p50_us: 31_000 + wave * 900 + surge * 1_500,
                        p95_us: 118_000 + wave * 3_600 + surge * 9_000,
                        cache_hits: requests * 7 / 10,
                        cache_asks: requests * 9 / 10,
                        app_us: 84_000 + wave * 2_000 + surge * 6_000,
                        database_us: 22_000 + wave * 700 + surge * 2_400,
                        memory_bytes: (96 + wave + surge * 3) << 20,
                        peak: requests / 5 + wave,
                        app_count: requests / 5,
                    }
                })
                .collect();
            let requests = steps.iter().map(|step| step.requests).sum();
            let errors = steps.iter().map(|step| step.errors).sum();
            let (new, old) = (VersionTally { version: 15, requests: 240, errors: if failing { 21 } else { 1 } }, VersionTally { version: 14, requests: 2_160, errors: 2 });
            ServerDay {
                name: name.to_string(),
                reachable: true,
                counts: true,
                checked: now - 12,
                requests,
                errors,
                p50_us: 38_000,
                p95_us: 140_000,
                surges: vec![(start + two * 300, start + (two + 4) * 300)],
                steps,
                versions: vec![old, new],
                live: Some(14),
                rollout: Some((15, Some(14), if failing { 0 } else { 10 })),
                taken_back: failing.then_some(TakenBack { at: now - 190, new: VersionCrowd { version: 15, visitors: 118, failed: 11 }, old: VersionCrowd { version: 14, visitors: 1_042, failed: 1 } }),
                pinned: true,
                memory_bytes: 106 << 20,
                memory_total: 2_048 << 20,
                memory_free: 512 << 20,
                certificate: Certificate::Days(61),
                app: Some(Service { state: "ready".to_string(), since: now - 86_400, note: String::new() }),
                relay: Some(Service { state: "ready".to_string(), since: now - 86_400, note: String::new() }),
                app_memory: Some(AppMemory::Holds { held_bytes: (1_280 + tilt * 32) << 20, limit_bytes: None, processes: 3, ends_for_memory: 0 }),
            }
        };
        SiteDay { host: host.to_string(), servers: vec![server("pages-1", 1), server("pages-2", 4)] }
    }
}

#[cfg(test)]
#[path = "site_day_test.rs"]
mod site_day_test;
