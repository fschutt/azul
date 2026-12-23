//! What the Monitor, Versions and Health screens and the advanced part of the databases ask of the servers of a site: the numbers of
//! the day, the mail server of its app, and the caps of the SQL relay. The real one runs `azproxy` in this process, as [`crate::ws_pages_real`] does for the pages.

use std::sync::{Mutex, PoisonError};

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
    /// The last 24 hours of `host` on every server of `network`.
    fn day(&self, network: &str, host: &str) -> Result<SiteDay, Words>;
    /// The last 24 hours of every site on the servers of `network`, asked once.
    fn every_day(&self, _network: &str) -> Result<Vec<SiteDay>, Words> {
        Err(Words::new("azworkspace-gap-pages-none"))
    }
    /// The numbers of the last `days` days on every server of `network`, put together.
    fn numbers(&self, network: &str, host: &str, days: u32) -> Result<View, Words>;
    /// What was changed on the servers of `network`: on this site, or on all of them.
    fn changes(&self, network: &str, host: Option<&str>) -> Result<Seen, Words>;
    /// `azproxy relay WORDS --site HOST --network NETWORK --json`.
    fn relay(&self, network: &str, host: &str, words: &[&str]) -> Result<Vec<Said>, Words>;
    /// `azproxy mail WORDS --site HOST --network NETWORK --json`; the password goes on the standard input.
    fn mail(&self, _network: &str, _host: &str, _words: &[&str], _password: Option<&Secret>) -> Result<Vec<Said>, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// The hosts that the app of the site reaches, on each server of `network`.
    fn hosts(&self, _network: &str, _host: &str) -> Result<Vec<Said>, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Makes every page of the site again on every server of `network`.
    fn refresh(&self, _network: &str, _host: &str) -> Result<Vec<Said>, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// The deploy keys of a site, and the versions of them that wait for a yes.
    fn deploy_keys(&self, _network: &str, _host: &str) -> Result<ws_site_keys::Seen, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Makes a deploy key and signs it onto the list of the site.
    fn deploy_key_make(&self, _network: &str, _host: &str, _wish: &Wish) -> Result<Made, Words> {
        Err(Words::new("azworkspace-pages-backend-unreachable"))
    }
    /// Puts a new key in the place of the one with this id, with the same name, rights and end. `by` is the account that makes it.
    fn deploy_key_rotate(&self, _network: &str, _host: &str, _id: &str, _by: &str) -> Result<Made, Words> {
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

/// The answers of `azproxy refresh` and `azproxy mail`, with `--network NAME --json`.
fn each_said(out: &[u8]) -> Option<Vec<Said>> {
    let value: Value = serde_json::from_slice(out).ok()?;
    let row = |row: &Value| Said {
        server: row["proxy"].as_str().unwrap_or("").to_string(),
        result: row["error"].as_str().map_or_else(|| Ok(row["answer"].clone()), |why| Err(why.chars().take(300).collect())),
    };
    Some(value.as_array()?.iter().take(64).map(row).collect())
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

    fn every_day(&self, network: &str) -> Result<Vec<SiteDay>, Words> {
        let line = ["status", "--network", network, "--json"].map(str::to_string);
        let ran = self.0.run_up_to(MAX_DAY_BYTES, self.0.keychain()?, &line, None);
        if ran.out.len() >= MAX_DAY_BYTES {
            return Err(failed("the answer is too long"));
        }
        SiteDay::parse_all(&ran.out).ok_or_else(|| failed(&ran.why))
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

    fn mail(&self, network: &str, host: &str, words: &[&str], password: Option<&Secret>) -> Result<Vec<Said>, Words> {
        let line: Vec<String> = std::iter::once("mail").chain(words.iter().copied()).chain(["--site", host, "--network", network, "--json"]).map(str::to_string).collect();
        let ran = self.0.run(self.0.keychain()?, &line, password);
        each_said(&ran.out).ok_or_else(|| failed(&ran.why))
    }

    fn hosts(&self, network: &str, host: &str) -> Result<Vec<Said>, Words> {
        let ran = self.call(&["hosts", "--site", host, "--network", network, "--json"])?;
        each_said(&ran.out).ok_or_else(|| failed(&ran.why))
    }

    fn refresh(&self, network: &str, host: &str) -> Result<Vec<Said>, Words> {
        let ran = self.call(&["refresh", "--site", host, "--network", network, "--json"])?;
        each_said(&ran.out).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_keys(&self, network: &str, host: &str) -> Result<ws_site_keys::Seen, Words> {
        let ran = self.call(&["deploy-key", "list", "--site", host, "--network", network, "--json"])?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        ws_site_keys::Seen::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_key_make(&self, network: &str, host: &str, wish: &Wish) -> Result<Made, Words> {
        let days = wish.days.to_string();
        let mut line = vec!["deploy-key", "create", &wish.name, "--may", wish.may.word(), "--days", &days, "--site", host, "--network", network, "--json"];
        if !wish.by.is_empty() {
            line.extend(["--by", &wish.by]);
        }
        let ran = self.call(&line)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        Made::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_key_rotate(&self, network: &str, host: &str, id: &str, by: &str) -> Result<Made, Words> {
        let mut line = vec!["deploy-key", "rotate", id, "--site", host, "--network", network, "--json"];
        if !by.is_empty() {
            line.extend(["--by", by]);
        }
        let ran = self.call(&line)?;
        let value: Value = serde_json::from_slice(&ran.out).map_err(|_| failed(&ran.why))?;
        Made::of_json(&value).ok_or_else(|| failed(&ran.why))
    }

    fn deploy_key_stop(&self, network: &str, host: &str, id: &str) -> Result<Vec<String>, Words> {
        let ran = self.call(&["deploy-key", "revoke", id, "--site", host, "--network", network, "--json"])?;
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
        let ran = self.call(&line)?;
        if ran.status == 0 { Ok(()) } else { Err(failed(&ran.why)) }
    }
}

/// A site that is made up: a day, a database with its settings, and a mail server.
pub(crate) struct SampleSite {
    now: u64,
    failing: bool,
    keys: Mutex<ws_site_keys::Seen>,
    /// The settings of the mail server as azproxy writes them; null for none.
    mail: Mutex<Value>,
    /// How many keys took the place of another one: each has an id of its own.
    made: std::sync::atomic::AtomicU64,
}

impl SampleSite {
    pub(crate) fn new(now: u64, failing: bool) -> SampleSite {
        SampleSite { now, failing, keys: Mutex::new(ws_site_keys::sample(now)), mail: Mutex::new(json!({ "server": { "host": "smtp.example.org", "port": 587, "user": "shop@example.org", "password": true, "from": "shop@example.org" }, "per_hour": 200 })), made: std::sync::atomic::AtomicU64::new(0) }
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

    fn mail(&self, _network: &str, _host: &str, words: &[&str], _password: Option<&Secret>) -> Result<Vec<Said>, Words> {
        let mut set = self.mail.lock().unwrap_or_else(PoisonError::into_inner);
        let value = |flag: &str| words.iter().find_map(|word| word.strip_prefix(flag)).unwrap_or("").to_string();
        let number = |flag: &str| value(flag).parse::<u64>().unwrap_or(0);
        let answer = match words.first() {
            Some(&"set") => {
                *set = json!({ "server": { "host": value("--host="), "port": number("--port="), "user": value("--user="), "from": value("--from=") }, "per_hour": number("--per-hour=") });
                json!({ "ok": true })
            }
            Some(&"off") => {
                *set = Value::Null;
                json!({ "ok": true })
            }
            Some(&"test") => json!({ "outcome": azproxy::outside::outcome::Outcome::Sent { answer: "250 2.0.0 Ok: queued".to_string() }.to_json() }),
            _ if set.is_null() => json!({ "is": "not-set-up", "last": [] }),
            _ => json!({ "is": "set", "settings": *set, "last": [{ "at": self.now.saturating_sub(180), "is": "sent", "to": "example.net", "recipients": 1, "words": "" }] }),
        };
        Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Ok(answer.clone()) }).to_vec())
    }

    fn hosts(&self, _network: &str, _host: &str) -> Result<Vec<Said>, Words> {
        let answer = json!({ "ok": true, "versions": [{ "version": 7, "hosts": ["api.example.org", "pay.example.org"] }], "refused": [{ "at": self.now.saturating_sub(600), "host": "fonts.example.net", "is": "not-listed", "words": "" }] });
        Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Ok(answer.clone()) }).to_vec())
    }

    fn refresh(&self, _network: &str, _host: &str) -> Result<Vec<Said>, Words> {
        Ok(["pages-1", "pages-2"].map(|server| Said { server: server.to_string(), result: Ok(Value::Null) }).to_vec())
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
        seen.keys.push(ws_site_keys::Key { id: id.clone(), name: wish.name.clone(), may: wish.may, until: self.now + wish.days * 86_400, by: wish.by.clone(), last: None });
        Ok(Made { id, name: wish.name.clone(), key: format!("azlin-deploy-1:{host}:3:{}", "5e".repeat(32)).into(), missed: Vec::new() })
    }

    fn deploy_key_rotate(&self, _network: &str, host: &str, id: &str, by: &str) -> Result<Made, Words> {
        let mut seen = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
        let new = format!("{:064x}", self.made.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 100);
        let key = seen.keys.iter_mut().find(|key| key.id == id).ok_or_else(|| failed("no such key"))?;
        (key.id, key.by) = (new.clone(), by.to_string());
        Ok(Made { id: new, name: key.name.clone(), key: format!("azlin-deploy-1:{host}:3:{}", "6f".repeat(32)).into(), missed: Vec::new() })
    }

    fn deploy_key_stop(&self, _network: &str, _host: &str, id: &str) -> Result<Vec<String>, Words> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).keys.retain(|key| key.id != id);
        Ok(Vec::new())
    }

    fn deploy_key_let(&self, _network: &str, _host: &str, yes: &Yes) -> Result<(), Words> {
        self.keys.lock().unwrap_or_else(PoisonError::into_inner).waiting.retain(|one| one.build != yes.build);
        Ok(())
    }
}
