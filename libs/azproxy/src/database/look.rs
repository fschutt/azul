//! What a server says about itself (`look` of `steps.sh`), and the plan made from it: everything that a set-up changes, before it does.

use azworkspace_core::{ssh::Output, stalwart_plan::values};
use serde_json::{json, Value};

use super::Backup;
use crate::remote::pick;

/// Less memory than this and the database and the app of a site push each other out.
const MEMORY_LEAST_MB: u64 = 1_500;
/// The free disk a new database needs, with its backups.
const DISK_LEAST_MB: u64 = 3_072;

/// A database that azproxy set up on the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Own {
    pub site: String,
    pub database: String,
    /// The database the site had before a restore, while it is there.
    pub before: Option<String>,
    /// The one that the site uses now; `None` when it uses one elsewhere.
    pub live: Option<String>,
    pub kilobytes: Option<u64>,
    pub tables: Option<u64>,
    /// How the last backup ended; none was made when this is `None`.
    pub last: Option<Last>,
    /// The newest first.
    pub backups: Vec<Backup>,
}

/// How a backup ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Last {
    pub ok: bool,
    /// Seconds since 1970.
    pub at: u64,
    pub bytes: u64,
    pub tables: u64,
    /// It was loaded into an empty server.
    pub tested: bool,
    /// `server`, `names`, `disk`, `dump`, `write` or `test` for one that failed.
    pub why: String,
}

/// What a server said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub os: String,
    /// `apt`, `dnf` or `none`.
    pub manager: String,
    pub systemd: bool,
    /// The package and the version of the database server that is installed.
    pub have: Option<String>,
    /// azproxy set it up.
    pub ours: bool,
    pub memory_mb: u64,
    pub free_mb: u64,
    /// Something listens on the port of the database.
    pub listens: bool,
    /// The data of a former database server lies there, and azproxy did not make it.
    pub data_left: bool,
    /// The version the system would install; empty before its lists were ever fetched.
    pub candidate: Option<String>,
    /// The packages that come with it, with their versions.
    pub packages: Vec<String>,
    pub sites: Vec<Own>,
}

/// A name of a database or a user of [`super::owner::Names`], as the server wrote it down.
fn plain(word: &str) -> Option<String> {
    (!word.is_empty() && word != "-" && word.len() <= 64 && word.bytes().all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_'))).then(|| word.to_string())
}

fn own_of(line: &str) -> Option<Own> {
    let mut words = line.split(' ').filter(|word| !word.is_empty());
    let site = words.next().filter(|host| crate::store::valid_site_name(host))?.to_string();
    let database = plain(words.next()?)?;
    let (kilobytes, tables, before, live) = (words.next()?.parse().ok(), words.next()?.parse().ok(), plain(words.next()?), plain(words.next()?));
    let mut last = Last::default();
    let mut said = false;
    for (name, value) in words.filter_map(|word| word.split_once('=')) {
        said = true;
        match name {
            "ok" => last.ok = value == "1",
            "at" => last.at = value.parse().unwrap_or(0),
            "bytes" => last.bytes = value.parse().unwrap_or(0),
            "tables" => last.tables = value.parse().unwrap_or(0),
            "tested" => last.tested = value == "1",
            "why" => last.why = value.chars().filter(char::is_ascii_lowercase).take(20).collect(),
            _ => {}
        }
    }
    Some(Own { site, database, before, live, kilobytes, tables, last: said.then_some(last), backups: Vec::new() })
}

impl Look {
    /// Reads the answer of the step `look`.
    #[must_use]
    pub fn parse(output: &Output) -> Look {
        let text = |name: &str| pick(output, name).map(|value| value.trim().to_string()).filter(|value| !value.is_empty());
        let mb = |name: &str| text(name).and_then(|value| value.parse::<u64>().ok()).unwrap_or(0) / 1024;
        let mut sites: Vec<Own> = values(&output.stdout, "SITE", 600).into_iter().filter_map(own_of).collect();
        for (site, backup) in values(&output.stdout, "BACKUP", 600).into_iter().filter_map(|line| line.split_once(' ')).filter_map(|(site, line)| Some((site, Backup::parse(line)?))) {
            if let Some(own) = sites.iter_mut().find(|own| own.site == site) {
                own.backups.push(backup);
            }
        }
        for own in &mut sites {
            own.backups.sort_by(|a, b| b.name.cmp(&a.name));
        }
        Look {
            os: text("OS").unwrap_or_else(|| "unknown".to_string()),
            manager: text("MANAGER").unwrap_or_else(|| "none".to_string()),
            systemd: text("SYSTEMD").as_deref() == Some("1"),
            have: text("HAVE"),
            ours: text("OURS").as_deref() == Some("1"),
            memory_mb: mb("MEMORY_KB"),
            free_mb: mb("FREE_KB"),
            listens: text("LISTENS").as_deref() == Some("1"),
            data_left: text("DATA").as_deref() == Some("1"),
            candidate: text("CANDIDATE"),
            packages: values(&output.stdout, "PACKAGE", 200).into_iter().map(str::to_string).collect(),
            sites,
        }
    }

    /// The memory the database takes for its tables: an eighth of the server, from 128 MB to 2 GB.
    #[must_use]
    pub fn pool_mb(&self) -> u64 {
        (self.memory_mb / 8).clamp(128, 2_048)
    }

    /// Why nothing can be set up there, as a word: `no-systemd`, `no-packages`, `not-ours`, `data-left`, `port`, `disk`.
    #[must_use]
    pub fn blocked(&self) -> Option<&'static str> {
        if !self.systemd {
            Some("no-systemd")
        } else if self.manager == "none" {
            Some("no-packages")
        } else if self.have.is_some() && !self.ours {
            Some("not-ours")
        } else if self.data_left {
            Some("data-left")
        } else if self.listens && self.have.is_none() {
            Some("port")
        } else if self.free_mb < DISK_LEAST_MB && !self.ours {
            Some("disk")
        } else {
            None
        }
    }
}

/// What one line of a plan is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Package,
    File,
    Service,
    Timer,
    Database,
    User,
    Secret,
    Site,
}

impl Kind {
    /// The word of the JSON output.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Package => "package",
            Kind::File => "file",
            Kind::Service => "service",
            Kind::Timer => "timer",
            Kind::Database => "database",
            Kind::User => "user",
            Kind::Secret => "secret",
            Kind::Site => "site",
        }
    }
}

/// One thing that a set-up makes or changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    pub server: String,
    pub name: String,
    pub detail: String,
}

/// What a person should know before the yes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The database is empty, and what the site has now does not move into it.
    Empty,
    /// The site has a database here from another time, which it does not use now, and would go back to it.
    Rows { tables: u64, newest: Option<String> },
    /// These servers hold copies of the backups of an earlier database of the site.
    Copies(Vec<super::owner::Held>),
    /// There is one server: the backups lie on the disk of the database.
    Alone,
    /// The site leaves the database at this address.
    Leaves(String),
    /// The server has little memory (MB).
    Memory(u64),
    /// These servers did not answer and have to be told later.
    Silent(Vec<String>),
}

impl Note {
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Note::Empty => "empty",
            Note::Rows { .. } => "rows",
            Note::Copies(_) => "copies",
            Note::Alone => "alone",
            Note::Leaves(_) => "leaves",
            Note::Memory(_) => "memory",
            Note::Silent(_) => "silent",
        }
    }

    /// The sentence of the command line.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Note::Empty => "The database is empty at first. What the site has now does not move into it: a WordPress begins with its installation".to_string(),
            Note::Rows { tables, newest } => format!("There is a database of this site here already, with {tables} tables, which it does not use now{}. The site goes back to these rows; what was written elsewhere since is not among them", newest.as_ref().map_or_else(String::new, |name| format!(" (last backup {})", super::time_of(name)))),
            Note::Copies(held) => format!("{}. To go on from them, set the database up on that server and restore it there from copy:NAME", held.iter().map(|one| format!("{} holds {} copies of backups of this site, the newest of {}", one.server, one.count, super::time_of(&one.newest))).collect::<Vec<_>>().join("; ")),
            Note::Alone => "The backups lie on the same server as the database".to_string(),
            Note::Leaves(address) => format!("The site leaves its database {address}, which stays as it is"),
            Note::Memory(mb) => format!("The server has {mb} MB of memory, which is little for a database beside an app"),
            Note::Silent(names) => format!("No answer from {}: run this again when it is back", names.join(", ")),
        }
    }
}

/// What the server and the other servers of the site say about it now (`database here`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bound {
    pub site: bool,
    pub address: Option<String>,
    pub tls: String,
    pub lend: bool,
    pub alias: Option<String>,
    pub browser: Option<String>,
    pub damaged: bool,
    /// The backups it holds for the server of the database, by name and size.
    pub copies: Vec<(String, u64)>,
}

impl Bound {
    #[must_use]
    pub fn of(value: &Value) -> Bound {
        let text = |value: &Value| value.as_str().map(str::to_string);
        let bound = &value["bound"];
        Bound {
            site: value["site"] == true,
            address: text(&bound["address"]),
            tls: text(&bound["tls"]).unwrap_or_default(),
            lend: bound["lend"] == true,
            alias: text(&bound["alias"]),
            browser: text(&bound["browser"]),
            damaged: value["damaged"] == true,
            copies: value["copies"].as_array().into_iter().flatten().filter_map(|copy| Some((text(&copy["name"]).filter(|name| super::valid_backup(name))?, copy["bytes"].as_u64()?))).take(100).collect(),
        }
    }
}

/// Everything a set-up changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub site: String,
    /// The server with the database.
    pub server: String,
    /// All servers that will use it.
    pub servers: Vec<String>,
    pub os: String,
    /// The version that is there or will be installed, when it is known.
    pub version: Option<String>,
    pub items: Vec<Item>,
    pub notes: Vec<Note>,
    /// Why it cannot be done, as a word.
    pub blocked: Option<String>,
}

impl Plan {
    /// The plan as JSON.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let items: Vec<Value> = self.items.iter().map(|item| json!({ "kind": item.kind.word(), "server": item.server, "name": item.name, "detail": item.detail })).collect();
        let notes: Vec<Value> = self.notes.iter().map(|note| json!({ "note": note.word(), "text": note.text() })).collect();
        json!({ "site": self.site, "server": self.server, "servers": self.servers, "os": self.os, "version": self.version, "items": items, "notes": notes, "blocked": self.blocked })
    }

    /// The lines of the command line.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut out = format!("{} gets a database on {} ({})\n", self.site, self.server, self.os);
        let width = self.items.iter().map(|item| item.server.len()).max().unwrap_or(0);
        for item in &self.items {
            out.push_str(&format!("  {:<width$}  {:<8}  {}{}\n", item.server, item.kind.word(), item.name, if item.detail.is_empty() { String::new() } else { format!("  {}", item.detail) }));
        }
        for note in &self.notes {
            out.push_str(&format!("{}\n", note.text()));
        }
        out
    }
}

/// The least memory a server should have, for a note.
#[must_use]
pub fn is_little(memory_mb: u64) -> bool {
    memory_mb > 0 && memory_mb < MEMORY_LEAST_MB
}

#[cfg(test)]
#[path = "look_test.rs"]
mod tests;
