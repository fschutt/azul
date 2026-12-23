//! The state of the Changes screen (`ws_changes_ui`): what was changed on the servers of a site, by whom and when, as `azproxy changes` reads it
//! from the logs of the servers. Read only.

use std::collections::BTreeMap;

use azproxy::changes::{csv, joined, what, Entry, Log};
use azworkspace_core::words::Words;

use crate::ws_monitor::Export;

/// The changes of each server that are asked for.
pub(crate) const ASKED: usize = 1_000;
/// The rows that are shown at first, and that each press on More adds.
const PAGE: usize = 50;
/// The same change on several servers within this time is one row.
const TOGETHER_S: u64 = 300;
/// The answers that are kept.
const MOST_KEPT: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChangesAct {
    /// The changes of every site and of the servers, or of the site only.
    All(bool),
    /// Shows older ones.
    More,
    /// Asks the servers now.
    Look,
    Export,
}

/// What the servers answered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) logs: Vec<Log>,
    /// The servers that did not answer.
    pub(crate) missed: Vec<String>,
}

/// What was asked: the networks, and the site or everything.
pub(crate) type Scope = (Vec<String>, Option<String>);

#[derive(Clone, Debug)]
pub(crate) struct ChangesUi {
    pub(crate) all: bool,
    /// How many rows are shown.
    pub(crate) rows: usize,
    seen: BTreeMap<Scope, Seen>,
    asked: BTreeMap<Scope, u64>,
    pub(crate) problem: BTreeMap<Scope, Words>,
}

impl Default for ChangesUi {
    fn default() -> ChangesUi {
        ChangesUi { all: false, rows: PAGE, seen: BTreeMap::new(), asked: BTreeMap::new(), problem: BTreeMap::new() }
    }
}

impl ChangesUi {
    pub(crate) fn scope(&self, networks: &[String], host: &str) -> Scope {
        (networks.to_vec(), (!self.all).then(|| host.to_string()))
    }

    pub(crate) fn shown(&self, scope: &Scope) -> Option<&Seen> {
        self.seen.get(scope)
    }

    pub(crate) fn is_due(&self, scope: &Scope, now: u64) -> bool {
        self.asked.get(scope).is_none_or(|at| now.saturating_sub(*at) >= crate::ws_site::LOOK_EVERY)
    }

    pub(crate) fn ask(&mut self, scope: &Scope, now: u64) {
        self.asked.insert(scope.clone(), now);
    }

    pub(crate) fn choose(&mut self, all: bool) {
        (self.all, self.rows) = (all, PAGE);
    }

    pub(crate) fn more(&mut self) {
        self.rows = self.rows.saturating_add(PAGE);
    }

    /// Takes an answer. A failure leaves the last one, with the reason over it.
    pub(crate) fn take(&mut self, scope: Scope, result: Result<Seen, Words>) {
        match result {
            Ok(seen) => {
                self.problem.remove(&scope);
                self.seen.insert(scope, seen);
                while self.seen.len() > MOST_KEPT {
                    let oldest = self.seen.keys().min_by_key(|key| self.asked.get(*key).copied().unwrap_or(0)).cloned();
                    let Some(oldest) = oldest else { break };
                    self.seen.remove(&oldest);
                    self.asked.remove(&oldest);
                }
            }
            Err(words) => {
                self.problem.insert(scope, words);
            }
        }
    }

    /// Every change that was read, as a file.
    pub(crate) fn export(&self, scope: &Scope) -> Option<Export> {
        let seen = self.shown(scope)?;
        let name = scope.1.clone().unwrap_or_else(|| scope.0.join("-"));
        Some(Export { title: "azworkspace-graphs-export-csv", text: csv(&seen.logs), file: format!("{name}-changes.csv"), note: None })
    }
}

/// A change as the page shows it: one for all servers that made it at about the same time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// When the first server made it.
    pub(crate) at: u64,
    pub(crate) site: String,
    pub(crate) text: Words,
    pub(crate) who: Words,
    pub(crate) servers: Vec<String>,
}

/// The changes of all servers, the newest first.
pub(crate) fn rows(logs: &[Log]) -> Vec<Row> {
    let mut out: Vec<(&Entry, Row)> = Vec::new();
    for (server, entry) in joined(logs) {
        let same = |one: &Entry| (&one.what, &one.site, &one.name, &one.who, &one.more) == (&entry.what, &entry.site, &entry.name, &entry.who, &entry.more);
        let near = out.iter_mut().rev().take_while(|(_, row)| row.at.saturating_sub(entry.at) <= TOGETHER_S).find(|(one, row)| same(one) && !row.servers.iter().any(|have| have == server));
        match near {
            Some((_, row)) => {
                row.at = entry.at;
                row.servers.push(server.to_string());
            }
            None => out.push((entry, Row { at: entry.at, site: entry.site.clone(), text: text(entry), who: who(&entry.who), servers: vec![server.to_string()] })),
        }
    }
    let mut out: Vec<Row> = out
        .into_iter()
        .map(|(_, mut row)| {
            row.servers.sort();
            row
        })
        .collect();
    // A row has the time of the first server that made the change.
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

/// Who, without the word of the log in front.
fn who(text: &str) -> Words {
    let of = |key: &'static str, rest: &str| Words::new(key).arg("name", rest);
    match text.rsplit_once(' ') {
        Some(("control key", key)) => of("azworkspace-changes-who-control", key),
        Some(("publisher", key)) => of("azworkspace-changes-who-publisher", key),
        Some(("login", name)) => of("azworkspace-changes-who-login", name),
        _ if text == "azproxy" => Words::new("azworkspace-changes-who-itself"),
        _ => of("azworkspace-changes-who-login", text),
    }
}

/// What was changed, in a few words. The mode of a sign-in is said as the settings of azproxy have it. A change that a newer server knows and this program does not is shown as the log has it.
fn text(entry: &Entry) -> Words {
    let more = entry.more.split(';').next().unwrap_or("").trim();
    let (name, on) = (entry.name.as_str(), entry.name == "on");
    let of = |key: &'static str| Words::new(key).arg("name", name).arg("more", more);
    let known: &[(&str, &'static str)] = &[
        (what::VERSION, "azworkspace-changes-version"),
        (what::WAITING, "azworkspace-changes-waiting"),
        (what::SHARE, "azworkspace-changes-share"),
        (what::WENT_BACK, "azworkspace-changes-went-back"),
        (what::PAUSE, if name == "on" { "azworkspace-changes-pause-on" } else { "azworkspace-changes-pause-off" }),
        (what::MODE, if name == "auto" { "azworkspace-changes-mode-auto" } else { "azworkspace-changes-mode-staged" }),
        (what::PREVIEW, "azworkspace-changes-preview"),
        (what::ACCESS, match name {
            "anonymous" => "azworkspace-changes-access-open",
            "team" => "azworkspace-changes-access-team",
            _ => "azworkspace-changes-access",
        }),
        (what::RUNS_ON, "azworkspace-changes-runs-on"),
        (what::DEPLOY_KEYS, if more == "none" { "azworkspace-changes-no-deploy-keys" } else { "azworkspace-changes-deploy-keys" }),
        (what::KEY_PREVIEW, "azworkspace-changes-key-preview"),
        (what::BROWSERS, "azworkspace-changes-browsers"),
        (what::APPROVAL, if name == "off" { "azworkspace-changes-no-approval" } else { "azworkspace-changes-approval" }),
        (what::PINNED, if on { "azworkspace-changes-pinned" } else { "azworkspace-changes-unpinned" }),
        (what::REMOVED, "azworkspace-changes-removed"),
        (what::SETTINGS, "azworkspace-changes-settings"),
        (what::OWNER_KEY, "azworkspace-changes-owner-key"),
        (what::CONTROL_LINK, if on { "azworkspace-changes-link" } else { "azworkspace-changes-no-link" }),
        (what::NETWORK, "azworkspace-changes-network"),
        (what::DATABASE, "azworkspace-changes-database"),
        (what::NO_DATABASE, "azworkspace-changes-no-database"),
        (what::DATABASE_SETTINGS, "azworkspace-changes-database-settings"),
        (what::STATEMENTS, "azworkspace-changes-statements"),
        (what::STATEMENT_ON, "azworkspace-changes-statement-on"),
        (what::STATEMENT_OFF, "azworkspace-changes-statement-off"),
        (what::SECRET, "azworkspace-changes-secret"),
    ];
    match known.iter().find(|(word, _)| *word == entry.what) {
        Some((_, key)) => of(key),
        None => Words::new("azworkspace-changes-other").arg("text", format!("{} {name} {more}", entry.what).trim()),
    }
}

/// The logs of two servers for the pictures: a week of a shop.
pub(crate) fn sample(now: u64, host: Option<&str>) -> Seen {
    let shop = host.unwrap_or("shop.example.net");
    let hour = 3_600;
    let rows: [(u64, &str, &str, &str, &str, &str, bool); 14] = [
        (2 * hour, "publisher 3ca9caeed3ccf2d6", what::VERSION, shop, "42", "fe83274380ee", true),
        (2 * hour + 600, "control key 77b0d1c2aa01f4e9", what::APPROVAL, shop, "42", "signed", true),
        (3 * hour, "login ada", what::SECRET, shop, "PAYMENT_KEY", "", true),
        (26 * hour, "azproxy", what::WENT_BACK, shop, "41", "9 of 120 visitors saw it fail", false),
        (27 * hour, "control key 77b0d1c2aa01f4e9", what::SHARE, shop, "41", "25 %; signed", true),
        (28 * hour, "publisher 3ca9caeed3ccf2d6", what::WAITING, shop, "41", "0b2c77aa91d4", true),
        (50 * hour, "login ada", what::STATEMENTS, shop, "14", "", true),
        (51 * hour, "login ada", what::STATEMENT_OFF, shop, "orders.delete_all", "", true),
        (73 * hour, "control key 77b0d1c2aa01f4e9", what::ACCESS, shop, "passkeys", "number 2", true),
        (73 * hour + 600, "login ada", what::RUNS_ON, shop, "pages-1", "", true),
        (74 * hour, "login ada", what::DATABASE, shop, "main", "mysql, claim, TLS system", true),
        (75 * hour, "control key 77b0d1c2aa01f4e9", what::MODE, shop, "staged", "signed", true),
        (100 * hour, "control key 77b0d1c2aa01f4e9", what::REMOVED, "old.example.net", "", "signed", true),
        (120 * hour, "control key 77b0d1c2aa01f4e9", what::SETTINGS, "", "", "memory-mb=2048 sites=8; signed", true),
    ];
    let log = |server: &str, first: bool| {
        let own = rows.iter().filter(|row| (first || row.6) && host.is_none_or(|host| row.3 == host));
        let count = own.clone().count() as u64;
        let entries = own.enumerate().map(|(at, row)| Entry { seq: count - at as u64, at: now.saturating_sub(row.0) + u64::from(first), who: row.1.to_string(), what: row.2.to_string(), site: row.3.to_string(), name: row.4.to_string(), more: row.5.to_string(), hash: "00".to_string() });
        Log { server: server.to_string(), broken: None, entries: entries.collect() }
    };
    Seen { logs: vec![log("pages-1", true), log("pages-2", false)], missed: Vec::new() }
}

#[cfg(test)]
#[path = "ws_changes_test.rs"]
mod ws_changes_test;
