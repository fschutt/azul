//! What the Monitor, Versions and Health screens and the advanced part of the databases ask of the servers of a site: the numbers of
//! the day, and the caps of the SQL relay. The real one runs `azproxy` in this process, as [`crate::ws_pages_real`] does for the pages.

use azworkspace_core::{
    site_day::SiteDay,
    site_numbers::{self, tally::View},
    words::Words,
};
use serde_json::Value;

use crate::{
    ws_changes::{self, Seen},
    ws_connect_real::AzproxyConnect,
};

/// What one server of the network said.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Said {
    pub(crate) server: String,
    pub(crate) result: Result<Value, String>,
}

/// The most bytes of the day of a site. A server has 288 steps of twelve numbers, each on a line of its own: some 90 KB.
pub(crate) const MAX_DAY_BYTES: usize = 8 * 1024 * 1024;

pub(crate) trait SiteBackend: Send + Sync {
    /// Whether the numbers are invented.
    fn is_sample(&self) -> bool;
    /// The last 24 hours of `host` on every server of `network`.
    fn day(&self, network: &str, host: &str) -> Result<SiteDay, Words>;
    /// The numbers of the last `days` days on every server of `network`, put together.
    fn numbers(&self, network: &str, host: &str, days: u32) -> Result<View, Words>;
    /// What was changed on the servers of `network`: on this site, or on all of them.
    fn changes(&self, network: &str, host: Option<&str>) -> Result<Seen, Words>;
    /// `azproxy relay WORDS --site HOST --network NETWORK --json`.
    fn relay(&self, network: &str, host: &str, words: &[&str]) -> Result<Vec<Said>, Words>;
}

fn failed(why: &str) -> Words {
    Words::new("azworkspace-site-failed").arg("why", why)
}

/// azproxy in this process.
pub(crate) struct AzproxySite(pub(crate) AzproxyConnect);

impl AzproxySite {
    fn call(&self, words: &[&str]) -> Result<crate::ws_connect_real::Ran, Words> {
        let line: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        Ok(self.0.run(self.0.keychain()?, &line, None))
    }
}

/// The answers of `azproxy relay ... --network NAME --json`.
pub(crate) fn said_of(out: &[u8]) -> Option<Vec<Said>> {
    let value: Value = serde_json::from_slice(out).ok()?;
    let row = |row: &Value| Said {
        server: row["proxy"].as_str().unwrap_or("").to_string(),
        result: if row["ok"] == true { Ok(row["answer"].clone()) } else { Err(row["message"].as_str().unwrap_or("").chars().take(300).collect()) },
    };
    Some(value.get("proxies")?.as_array()?.iter().take(64).map(row).collect())
}

impl SiteBackend for AzproxySite {
    fn is_sample(&self) -> bool {
        false
    }

    fn day(&self, network: &str, host: &str) -> Result<SiteDay, Words> {
        let line = ["status", "--network", network, "--site", host, "--json"].map(str::to_string);
        let ran = self.0.run_up_to(MAX_DAY_BYTES, self.0.keychain()?, &line, None);
        if ran.out.len() >= MAX_DAY_BYTES {
            return Err(failed("the answer is too long"));
        }
        let day = SiteDay::parse(&ran.out, host).ok_or_else(|| failed(&ran.why))?;
        if day.servers.iter().any(|server| server.reachable) {
            Ok(day)
        } else {
            Err(Words::new("azworkspace-pages-backend-unreachable"))
        }
    }

    fn numbers(&self, network: &str, host: &str, days: u32) -> Result<View, Words> {
        let ran = self.call(&["numbers", "--network", network, "--site", host, "--days", &days.to_string(), "--json"])?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        View::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn changes(&self, network: &str, host: Option<&str>) -> Result<Seen, Words> {
        let limit = ws_changes::ASKED.to_string();
        let mut line = vec!["changes", "--network", network, "--limit", &limit, "--json"];
        if let Some(host) = host {
            line.extend(["--site", host]);
        }
        let ran = self.call(&line)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        let mut logs = value["servers"].as_array().and_then(|logs| logs.iter().take(64).map(azproxy::changes::Log::of_json).collect::<Option<Vec<_>>>()).ok_or_else(|| failed(&ran.why))?;
        logs.iter_mut().for_each(|log| log.entries.truncate(ws_changes::ASKED));
        Ok(Seen { logs, missed: value["missed"].as_array().into_iter().flatten().filter_map(Value::as_str).take(64).map(str::to_string).collect() })
    }

    fn relay(&self, network: &str, host: &str, words: &[&str]) -> Result<Vec<Said>, Words> {
        let line: Vec<&str> = std::iter::once("relay").chain(words.iter().copied()).chain(["--site", host, "--network", network, "--json"]).collect();
        let ran = self.call(&line)?;
        said_of(&ran.out).ok_or_else(|| failed(&ran.why))
    }
}

/// A site that is made up: a day, and a database with its settings.
pub(crate) struct SampleSite {
    now: u64,
    failing: bool,
}

impl SampleSite {
    pub(crate) fn new(now: u64, failing: bool) -> SampleSite {
        SampleSite { now, failing }
    }
}

impl SiteBackend for SampleSite {
    fn is_sample(&self) -> bool {
        true
    }

    fn day(&self, _network: &str, host: &str) -> Result<SiteDay, Words> {
        Ok(SiteDay::sample(host, self.now, self.failing))
    }

    fn numbers(&self, _network: &str, _host: &str, days: u32) -> Result<View, Words> {
        Ok(site_numbers::sample(days, self.now))
    }

    fn changes(&self, _network: &str, host: Option<&str>) -> Result<Seen, Words> {
        Ok(ws_changes::sample(self.now, host))
    }

    fn relay(&self, _network: &str, _host: &str, _words: &[&str]) -> Result<Vec<Said>, Words> {
        let config = azproxy::relay::store::RelayConfig { address: Some("mysql://shop@db1.example.net:3306/shop".to_string()), secret_name: "DB_PASSWORD".to_string(), ..Default::default() };
        Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Ok(azproxy::relay::settings::to_json(&config)) }).to_vec())
    }
}
