//! `azproxy network` without more words: the networks of this computer, the servers of each one, and whether each server answers. `default`
//! stands first, because it is what `install` and `deploy` mean when nobody names a network. A server that is in no network stands at the end.
//!
//! ```text
//! default: 2 servers
//!   web1   answers           203.0.113.5
//!   web2   does not answer   203.0.113.6 (the server could not be reached)
//! shop: 1 server
//!   web3   answers           203.0.113.7
//! ```

use azdrive_cli::tools::exit::Failure;
use serde_json::{json, Value};

use crate::{home::Home, networks::DEFAULT, sitelist::Listing};

/// What was heard of one server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Answers,
    /// It was asked and did not answer, with the reason.
    Silent(String),
    /// Another computer of the owner put it into the network, and this one has no login to ask it with.
    NoLogin,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    /// Empty for a server that this computer has no login for.
    pub address: String,
    pub heard: Heard,
}

/// One network. `servers` is the reason when its file cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub name: String,
    pub servers: Result<Vec<Row>, String>,
}

/// Whether every server answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    All,
    /// A server did not answer, or a network could not be read.
    NotAll,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overview {
    pub networks: Vec<Shown>,
    /// The servers of this computer that are in no network.
    pub outside: Vec<Row>,
}

/// The names of the networks of this computer: `default` first, then the others by name.
#[must_use]
pub fn names(home: &Home) -> Vec<String> {
    let mut names = home.network_names();
    names.sort_by_key(|name| (name != DEFAULT, name.clone()));
    names
}

impl Overview {
    /// `listing` is what the servers of this computer said when they were asked. `foreign` gives the servers of a network that only its signed list
    /// names, because another computer put them in.
    #[must_use]
    pub fn of(home: &Home, listing: &Listing, foreign: &dyn Fn(&str) -> Result<Vec<String>, Failure>) -> Overview {
        let row = |name: &String| match listing.proxies.iter().find(|proxy| proxy.proxy == *name) {
            Some(proxy) => Row {
                name: name.clone(),
                address: proxy.address.clone(),
                heard: match &proxy.sites {
                    Ok(_) => Heard::Answers,
                    Err(why) => Heard::Silent(why.clone()),
                },
            },
            None => Row { name: name.clone(), address: String::new(), heard: Heard::NoLogin },
        };
        let networks: Vec<Shown> = names(home)
            .into_iter()
            .map(|name| {
                let servers = home.network(&name).and_then(|network| Ok(network.members.iter().chain(&foreign(&name)?).map(row).collect::<Vec<Row>>()));
                Shown { servers: servers.map_err(|failure| failure.message), name }
            })
            .collect();
        let is_in_one = |name: &str| networks.iter().any(|network| network.servers.as_ref().is_ok_and(|servers| servers.iter().any(|server| server.name == name)));
        let outside = home.names().iter().filter(|name| !is_in_one(name)).map(row).collect();
        Overview { networks, outside }
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.networks.iter().filter_map(|network| network.servers.as_ref().ok()).flatten().chain(&self.outside)
    }

    #[must_use]
    pub fn reach(&self) -> Reach {
        let heard = |row: &Row| match row.heard {
            Heard::Answers | Heard::NoLogin => true,
            Heard::Silent(_) => false,
        };
        if self.networks.iter().all(|network| network.servers.is_ok()) && self.rows().all(heard) { Reach::All } else { Reach::NotAll }
    }

    /// What to type next.
    #[must_use]
    pub fn next(&self) -> String {
        let has_default = self.networks.iter().any(|network| network.name == DEFAULT);
        let outside: Vec<&str> = self.outside.iter().map(|row| row.name.as_str()).collect();
        // While a network cannot be read, a server that seems to be in none may be in that one.
        if !outside.is_empty() && self.networks.iter().all(|network| network.servers.is_ok()) {
            return format!("azproxy network {} {DEFAULT} {}", if has_default { "add" } else { "create" }, outside.join(" "));
        }
        match self.networks.iter().find(|network| network.servers.as_ref().is_ok_and(|servers| !servers.is_empty())) {
            None => "azproxy install USER@HOST".to_string(),
            Some(network) if network.name == DEFAULT => "azproxy deploy FOLDER".to_string(),
            Some(network) => format!("azproxy deploy FOLDER --network {}", network.name),
        }
    }

    #[must_use]
    pub fn text(&self) -> String {
        let wide = |of: fn(&Row) -> usize| self.rows().map(of).max().unwrap_or(0).min(32);
        let (name_width, words_width) = (wide(|row| row.name.chars().count()), wide(|row| words(&row.heard).chars().count()));
        let line = |row: &Row| {
            let mut text = format!("  {:<name_width$}   {:<words_width$}   {}", row.name, words(&row.heard), row.address);
            if let Heard::Silent(why) = &row.heard {
                text.push_str(&format!(" ({why})"));
            }
            format!("{}\n", text.trim_end())
        };
        let mut text = String::new();
        for network in &self.networks {
            match &network.servers {
                Ok(servers) => {
                    text.push_str(&format!("{}: {}\n", network.name, count(servers.len())));
                    servers.iter().for_each(|row| text.push_str(&line(row)));
                }
                Err(why) => text.push_str(&format!("{}: it cannot be read: {why}\n", network.name)),
            }
        }
        if self.networks.is_empty() && self.outside.is_empty() {
            text.push_str("no network and no server yet\n");
        }
        if !self.outside.is_empty() {
            text.push_str(if self.networks.iter().all(|network| network.servers.is_ok()) { "in no network:\n" } else { "in no network that can be read:\n" });
            self.outside.iter().for_each(|row| text.push_str(&line(row)));
        }
        text.push_str(&format!("Next: {}\n", self.next()));
        text
    }

    #[must_use]
    pub fn to_json(&self) -> Value {
        let row = |row: &Row| {
            let (answers, why) = match &row.heard {
                Heard::Answers => (Value::Bool(true), Value::Null),
                Heard::Silent(why) => (Value::Bool(false), json!(why)),
                Heard::NoLogin => (Value::Null, json!(words(&row.heard))),
            };
            json!({ "name": row.name, "address": row.address, "answers": answers, "why": why })
        };
        let rows = |of: &[Row]| of.iter().map(row).collect::<Vec<Value>>();
        let networks: Vec<Value> = self
            .networks
            .iter()
            .map(|network| match &network.servers {
                Ok(servers) => json!({ "name": network.name, "servers": rows(servers), "problem": null }),
                Err(why) => json!({ "name": network.name, "servers": [], "problem": why }),
            })
            .collect();
        json!({ "networks": networks, "outside": rows(&self.outside), "next": self.next() })
    }
}

fn words(heard: &Heard) -> &'static str {
    match heard {
        Heard::Answers => "answers",
        Heard::Silent(_) => "does not answer",
        Heard::NoLogin => "no login on this computer",
    }
}

fn count(servers: usize) -> String {
    match servers {
        0 => "no server".to_string(),
        1 => "1 server".to_string(),
        many => format!("{many} servers"),
    }
}

#[cfg(test)]
#[path = "network_overview_test.rs"]
mod tests;
