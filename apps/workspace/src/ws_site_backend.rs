//! What the Monitor, Versions and Health screens and the advanced part of the databases ask of the servers of a site: the numbers of
//! the day, and the commands of the SQL relay. The real one runs `azproxy` in this process, as [`crate::ws_pages_real`] does for the
//! pages; a password goes to its standard input and is in no argument.

use std::sync::{Mutex, PoisonError};

use azproxy::relay::topology::{command::to_json, config::Topology};
use azworkspace_core::{
    site_day::SiteDay,
    site_numbers::{self, tally::View},
    stalwart_plan::Secret,
    words::Words,
};
use serde_json::{json, Value};

use crate::{
    ws_changes::{self, Seen},
    ws_connect_real::AzproxyConnect,
    ws_site_keys::{self, Made, Wish, Yes},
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
    /// Whether a site can have several servers for its database. Off for real servers until the relay of azproxy reads from them
    /// (`relay::topology::open`): the screen must not offer what no visitor would notice.
    fn has_topologies(&self) -> bool;
    /// The last 24 hours of `host` on every server of `network`.
    fn day(&self, network: &str, host: &str) -> Result<SiteDay, Words>;
    /// The numbers of the last `days` days on every server of `network`, put together.
    fn numbers(&self, network: &str, host: &str, days: u32) -> Result<View, Words>;
    /// What was changed on the servers of `network`: on this site, or on all of them.
    fn changes(&self, network: &str, host: Option<&str>) -> Result<Seen, Words>;
    /// `azproxy relay WORDS --site HOST --network NETWORK --json`.
    fn relay(&self, network: &str, host: &str, words: &[&str], input: Option<&Secret>) -> Result<Vec<Said>, Words>;
    /// Makes the replica `name` the primary: the sentences for the person, and the servers that were not told. `admin` is an
    /// administrator of the database and the password, for this one call.
    fn promote(&self, network: &str, host: &str, name: &str, lost: bool, admin: Option<(&str, &Secret)>) -> Result<(Vec<String>, Vec<String>), Words>;
    /// The deploy keys of a site, and the versions of them that wait for a yes.
    fn deploy_keys(&self, _network: &str, _host: &str) -> Result<ws_site_keys::Seen, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Makes a deploy key and signs it onto the list of the site.
    fn deploy_key_make(&self, _network: &str, _host: &str, _wish: &Wish) -> Result<Made, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Stops the key with this id: the servers that were not told.
    fn deploy_key_stop(&self, _network: &str, _host: &str, _id: &str) -> Result<Vec<String>, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Lets a version go live with what the person saw that it asks for.
    fn deploy_key_let(&self, _network: &str, _host: &str, _yes: &Yes) -> Result<(), Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Writes a password on every server of the network.
    fn secret(&self, network: &str, host: &str, name: &str, value: &Secret) -> Result<(), Words>;
}

fn failed(why: &str) -> Words {
    Words::new("azworkspace-site-failed").arg("why", why)
}

/// azproxy in this process.
pub(crate) struct AzproxySite(pub(crate) AzproxyConnect);

impl AzproxySite {
    fn call(&self, words: &[&str], input: Option<&Secret>) -> Result<crate::ws_connect_real::Ran, Words> {
        let line: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        Ok(self.0.run(self.0.keychain()?, &line, input))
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

    fn has_topologies(&self) -> bool {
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
        let ran = self.call(&["numbers", "--network", network, "--site", host, "--days", &days.to_string(), "--json"], None)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        View::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn changes(&self, network: &str, host: Option<&str>) -> Result<Seen, Words> {
        let limit = ws_changes::ASKED.to_string();
        let mut line = vec!["changes", "--network", network, "--limit", &limit, "--json"];
        if let Some(host) = host {
            line.extend(["--site", host]);
        }
        let ran = self.call(&line, None)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        let mut logs = value["servers"].as_array().and_then(|logs| logs.iter().take(64).map(azproxy::changes::Log::of_json).collect::<Option<Vec<_>>>()).ok_or_else(|| failed(&ran.why))?;
        logs.iter_mut().for_each(|log| log.entries.truncate(ws_changes::ASKED));
        Ok(Seen { logs, missed: value["missed"].as_array().into_iter().flatten().filter_map(Value::as_str).take(64).map(str::to_string).collect() })
    }

    fn relay(&self, network: &str, host: &str, words: &[&str], input: Option<&Secret>) -> Result<Vec<Said>, Words> {
        let line: Vec<&str> = std::iter::once("relay").chain(words.iter().copied()).chain(["--site", host, "--network", network, "--json"]).collect();
        let ran = self.call(&line, input)?;
        said_of(&ran.out).ok_or_else(|| failed(&ran.why))
    }

    fn promote(&self, network: &str, host: &str, name: &str, lost: bool, admin: Option<(&str, &Secret)>) -> Result<(Vec<String>, Vec<String>), Words> {
        let mut line = vec!["relay", "promote", name, "--site", host, "--network", network, "--json"];
        if lost {
            line.push("--lost");
        }
        if let Some((user, _)) = admin {
            line.extend(["--admin", user]);
        }
        let ran = self.call(&line, admin.map(|(_, password)| password))?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        let list = |key: &str| value[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        Ok((list("notes"), list("missed")))
    }

    fn deploy_keys(&self, network: &str, host: &str) -> Result<ws_site_keys::Seen, Words> {
        let ran = self.call(&["deploy-key", "list", "--site", host, "--network", network, "--json"], None)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        ws_site_keys::Seen::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_key_make(&self, network: &str, host: &str, wish: &Wish) -> Result<Made, Words> {
        let days = wish.days.to_string();
        let ran = self.call(&["deploy-key", "create", &wish.name, "--may", wish.may.word(), "--days", &days, "--site", host, "--network", network, "--json"], None)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        Made::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_key_stop(&self, network: &str, host: &str, id: &str) -> Result<Vec<String>, Words> {
        let ran = self.call(&["deploy-key", "revoke", id, "--site", host, "--network", network, "--json"], None)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        if ran.status != 0 {
            return Err(failed(&ran.why));
        }
        Ok(value["failed"].as_array().into_iter().flatten().filter_map(|one| one["proxy"].as_str()).take(64).map(str::to_string).collect())
    }

    fn deploy_key_let(&self, network: &str, host: &str, yes: &Yes) -> Result<(), Words> {
        let mut line = vec!["deploy-key", "approve", &yes.build, "--asks", &yes.asks, "--site", host, "--network", network];
        if yes.sure {
            line.push("--yes");
        }
        let ran = self.call(&line, None)?;
        if ran.status == 0 { Ok(()) } else { Err(failed(&ran.why)) }
    }

    fn secret(&self, network: &str, host: &str, name: &str, value: &Secret) -> Result<(), Words> {
        let ran = self.call(&["set", "--site", host, "--secret", name, "--network", network], Some(value))?;
        if ran.status == 0 {
            Ok(())
        } else {
            // Each server has a line on the standard output; the error output has none.
            let out = String::from_utf8_lossy(&ran.out);
            let line = out.lines().find(|line| line.contains(": failed: ")).map(|line| line.trim().chars().take(300).collect::<String>());
            Err(failed(line.as_deref().unwrap_or(&ran.why)))
        }
    }
}

/// A site that is made up: a day, a database with its settings, and servers that do what they are told.
pub(crate) struct SampleSite {
    now: u64,
    failing: bool,
    topology: Mutex<Option<Topology>>,
    keys: Mutex<ws_site_keys::Seen>,
}

impl SampleSite {
    pub(crate) fn new(now: u64, failing: bool, topology: Option<Topology>) -> SampleSite {
        SampleSite { now, failing, topology: Mutex::new(topology), keys: Mutex::new(ws_site_keys::sample(now)) }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Option<Topology>> {
        self.topology.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, words: &[&str], input: Option<&Secret>) -> Result<Value, String> {
        let mut held = self.held();
        match words {
            ["settings", ..] => Ok(azproxy::relay::settings::to_json(&azproxy::relay::store::RelayConfig { address: Some("mysql://shop@db1.example.net:3306/shop".to_string()), secret_name: "DB_PASSWORD".to_string(), ..Default::default() })),
            ["topology"] => Ok(held.as_ref().map_or_else(|| json!({ "kind": "single", "epoch": 0, "nodes": [] }), to_json)),
            ["topology", "set", ..] => {
                *held = Some(Topology::parse(input.map_or("", Secret::expose))?);
                Ok(json!({ "ok": true }))
            }
            ["topology", "remove"] => {
                if let Some(topology) = held.as_mut() {
                    let primary = topology.primary("").or(topology.nodes.first()).cloned();
                    *topology = Topology { epoch: topology.epoch + 1, nodes: primary.into_iter().collect(), ..Topology::default() };
                }
                Ok(json!({ "ok": true }))
            }
            ["nodes"] => {
                let topology = held.as_ref().ok_or("one database")?;
                let rows: Vec<Value> = topology
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(at, node)| json!({ "name": node.name, "role": node.role.word(), "up": true, "writable": node.role.word() != "replica", "member": true, "lag_ms": if node.role.word() == "replica" { Some(at * 140) } else { None }, "latency_ms": 2 + at, "served": 48_211 / (at + 1), "failed": 0 }))
                    .collect();
                Ok(json!({ "epoch": topology.epoch, "nodes": rows }))
            }
            _ => Err("not known".to_string()),
        }
    }
}

impl SiteBackend for SampleSite {
    fn is_sample(&self) -> bool {
        true
    }

    fn has_topologies(&self) -> bool {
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

    fn relay(&self, _network: &str, _host: &str, words: &[&str], input: Option<&Secret>) -> Result<Vec<Said>, Words> {
        Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: self.answer(words, input) }).to_vec())
    }

    fn promote(&self, _network: &str, _host: &str, name: &str, _lost: bool, _admin: Option<(&str, &Secret)>) -> Result<(Vec<String>, Vec<String>), Words> {
        use azproxy::relay::topology::config::Role;
        let mut held = self.held();
        let topology = held.as_mut().ok_or_else(|| failed("one database"))?;
        let shard = topology.node(name).map(|node| node.shard.clone()).ok_or_else(|| failed(name))?;
        for node in topology.nodes.iter_mut().filter(|node| node.shard == shard && node.role != Role::Router) {
            node.role = if node.name == name { Role::Primary } else { Role::Replica };
        }
        topology.epoch += 1;
        Ok((Vec::new(), Vec::new()))
    }

    fn deploy_keys(&self, _network: &str, _host: &str) -> Result<ws_site_keys::Seen, Words> {
        Ok(self.keys.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }

    fn deploy_key_make(&self, _network: &str, host: &str, wish: &Wish) -> Result<Made, Words> {
        let mut seen = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.keys.iter().any(|key| key.name == wish.name) {
            return Err(failed(&format!("{host} has a deploy key {} already", wish.name)));
        }
        let id = format!("{:064x}", seen.keys.len() + 1);
        seen.keys.push(ws_site_keys::Key { id: id.clone(), name: wish.name.clone(), may: wish.may, until: self.now + wish.days * 86_400, last: None });
        Ok(Made { id, name: wish.name.clone(), key: format!("azlin-deploy-1:{host}:3:{}", "5e".repeat(32)).into(), missed: Vec::new() })
    }

    fn deploy_key_stop(&self, _network: &str, _host: &str, id: &str) -> Result<Vec<String>, Words> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).keys.retain(|key| key.id != id);
        Ok(Vec::new())
    }

    fn deploy_key_let(&self, _network: &str, _host: &str, yes: &Yes) -> Result<(), Words> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).waiting.retain(|one| one.build != yes.build);
        Ok(())
    }

    fn secret(&self, _network: &str, _host: &str, _name: &str, _value: &Secret) -> Result<(), Words> {
        Ok(())
    }
}
