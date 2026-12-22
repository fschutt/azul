//! What "On my servers" of the Databases page asks of the servers: `azproxy database` through its library, in this process. The servers are
//! the ones azproxy keeps a record of on this computer. Every call blocks: only a job makes it.

use std::sync::{Mutex, PoisonError};

use azproxy::{
    database::{
        look::{Last, Look, Own, Plan},
        owner::{Ask, Done, Held, Kept, Leave, Owner, Step},
        Backup,
    },
    home::Home,
    unit::Mode,
    Failure,
};
use azul_crypto::rng::OsRng;
use azworkspace_core::words::Words;

use crate::{ws_connect_real::AzproxyConnect, ws_databases_real::serving};

/// Where a website is served.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) network: Option<String>,
    pub(crate) servers: Vec<String>,
}

/// A server, the network it is in, and what it said about its databases.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) server: String,
    pub(crate) network: Option<String>,
    pub(crate) look: Result<Look, Words>,
}

pub(crate) trait OwnDbBackend: Send + Sync {
    fn look(&self) -> Result<Vec<Seen>, Words>;
    fn place(&self, site: &str) -> Result<Place, Words>;
    fn plan(&self, ask: &Ask) -> Result<Plan, Words>;
    fn set_up(&self, ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words>;
    fn back_up(&self, ask: &Ask) -> Result<String, Words>;
    fn backups(&self, ask: &Ask) -> Result<Kept, Words>;
    fn restore(&self, ask: &Ask, from: &str, copy: bool, on: &mut dyn FnMut(Step)) -> Result<Done, Words>;
    fn go_back(&self, ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words>;
    /// The version before and after.
    fn update(&self, server: &str, on: &mut dyn FnMut(Step)) -> Result<(String, String), Words>;
    fn remove(&self, ask: &Ask, leave: Leave, on: &mut dyn FnMut(Step)) -> Result<Done, Words>;
}

/// The words for a failure of azproxy: its code has a sentence of the app, or its own sentence is shown.
pub(crate) fn words_of(failure: &Failure, server: &str) -> Words {
    let key = match failure.code.as_str() {
        "database-not-ours" => "azworkspace-owndb-not-ours",
        "database-data-left" => "azworkspace-owndb-data-left",
        "database-port" => "azworkspace-owndb-port",
        "database-disk" | "database-room" => "azworkspace-owndb-disk",
        "database-no-sudo" => "azworkspace-owndb-no-root",
        "database-no-systemd" | "database-no-packages" => "azworkspace-owndb-system",
        "database-user-mode" => "azworkspace-owndb-user-mode",
        "database-no-site" => "azworkspace-owndb-no-site",
        "database-backup-damaged" => "azworkspace-owndb-backup-damaged",
        "database-away" => "azworkspace-owndb-away",
        "server-too-old" => "azworkspace-owndb-old",
        "ssh-unreachable" => "azworkspace-databases-backend-unreachable",
        _ => return Words::new("azworkspace-owndb-failed").arg("why", failure.message.chars().take(400).collect::<String>()),
    };
    Words::new(key).arg("server", server)
}

/// azproxy in this process.
pub(crate) struct AzproxyOwnDb(pub(crate) AzproxyConnect);

/// The network that has `server`, when one has it.
fn network_of(home: &Home, server: &str) -> Option<String> {
    home.network_names().into_iter().find(|name| home.network(name).is_ok_and(|network| network.members.iter().any(|member| member == server)))
}

impl AzproxyOwnDb {
    fn home(&self) -> Result<Home, Words> {
        self.0.home().ok_or_else(|| Words::new("azworkspace-owndb-failed").arg("why", "azproxy has no home folder"))
    }

    fn with<T>(&self, server: &str, call: impl FnOnce(&Owner<'_>) -> Result<T, Failure>) -> Result<T, Words> {
        let (home, ssh) = (self.home()?, self.0.transport());
        call(&Owner { ssh: ssh.as_ref(), home: &home }).map_err(|failure| words_of(&failure, server))
    }
}

impl OwnDbBackend for AzproxyOwnDb {
    fn look(&self) -> Result<Vec<Seen>, Words> {
        let home = self.home()?;
        // A service of a user has no root, so it has no database either.
        let servers = home.names().into_iter().filter(|name| home.record(name).is_ok_and(|record| record.mode == Mode::System));
        Ok(servers.map(|server| Seen { network: network_of(&home, &server), look: self.with(&server, |owner| owner.look(&server)), server }).collect())
    }

    fn place(&self, site: &str) -> Result<Place, Words> {
        let home = self.home()?;
        let networks = home.network_names();
        let listed: Vec<String> = networks.iter().filter_map(|name| home.network(name).ok()).flat_map(|network| network.members).collect();
        let alone = home.names().into_iter().filter(|name| !listed.contains(name)).map(|name| ("--proxy", name));
        let mut silent = false;
        for (flag, name) in networks.into_iter().map(|name| ("--network", name)).chain(alone) {
            let ran = self.0.run(self.0.keychain()?, &["site", "list", flag, name.as_str(), "--json"].map(str::to_string), None);
            match serving(&ran.out, site, &name) {
                Some(servers) if !servers.is_empty() => return Ok(Place { network: (flag == "--network").then_some(name), servers }),
                Some(_) => {}
                None => silent = true,
            }
        }
        Err(Words::new(if silent { "azworkspace-databases-backend-unreachable" } else { "azworkspace-databases-no-server" }).arg("host", site))
    }

    fn plan(&self, ask: &Ask) -> Result<Plan, Words> {
        self.with(&ask.server, |owner| owner.plan(ask))
    }

    fn set_up(&self, ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        self.with(&ask.server, |owner| owner.set_up(ask, &mut OsRng, on))
    }

    fn back_up(&self, ask: &Ask) -> Result<String, Words> {
        self.with(&ask.server, |owner| owner.back_up(&ask.server, &ask.site, true))
    }

    fn backups(&self, ask: &Ask) -> Result<Kept, Words> {
        self.with(&ask.server, |owner| owner.backups(ask))
    }

    fn restore(&self, ask: &Ask, from: &str, copy: bool, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        self.with(&ask.server, |owner| owner.restore(ask, from, copy, on))
    }

    fn go_back(&self, ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        self.with(&ask.server, |owner| owner.go_back(ask, on))
    }

    fn update(&self, server: &str, on: &mut dyn FnMut(Step)) -> Result<(String, String), Words> {
        self.with(server, |owner| owner.update(server, on))
    }

    fn remove(&self, ask: &Ask, leave: Leave, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        self.with(&ask.server, |owner| owner.remove(ask, leave, on))
    }
}

// ---- invented servers ----

/// Two servers of the network `main`; the first one has the database of a site once it was set up.
pub(crate) struct SampleOwnDb {
    now: u64,
    has: Mutex<Option<Own>>,
    /// The call that fails, for the pictures: `set-up` or `backup`.
    failing: &'static str,
}

const SERVERS: [&str; 2] = ["vps1", "vps2"];
const VERSION: &str = "1:10.11.14-0ubuntu0.24.04.1";

fn sample_backup(day: u8) -> Backup {
    Backup { name: format!("2026-12-{day:02}T023000Z.sql.gz"), bytes: 184_320 + u64::from(day) * 512, sha256: "0a".repeat(32) }
}

impl SampleOwnDb {
    pub(crate) fn new(now: u64) -> SampleOwnDb {
        SampleOwnDb { now, has: Mutex::new(None), failing: "" }
    }

    /// With the database of `site` in place.
    pub(crate) fn with_site(now: u64, site: &str) -> SampleOwnDb {
        let last = Last { ok: true, at: now.saturating_sub(5 * 3_600), bytes: 195_584, tables: 12, tested: true, why: String::new() };
        let own = Own { site: site.to_string(), database: "s_blog_example_com_1f2a3b".to_string(), before: None, live: Some("s_blog_example_com_1f2a3b".to_string()), kilobytes: Some(11_264), tables: Some(12), last: Some(last), backups: (19..=22).rev().map(sample_backup).collect() };
        SampleOwnDb { now, has: Mutex::new(Some(own)), failing: "" }
    }

    pub(crate) fn failing(self, call: &'static str) -> SampleOwnDb {
        SampleOwnDb { failing: call, ..self }
    }

    fn has(&self) -> std::sync::MutexGuard<'_, Option<Own>> {
        self.has.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn walk(on: &mut dyn FnMut(Step), words: &[&'static str]) {
        let of = u8::try_from(words.len()).unwrap_or(u8::MAX);
        for (at, word) in (1..).zip(words) {
            on(Step { at, of, word });
        }
    }

    fn everywhere() -> Done {
        Done { servers: SERVERS.map(str::to_string).to_vec(), version: Some(format!("mariadb-server {VERSION}")), ..Done::default() }
    }
}

impl OwnDbBackend for SampleOwnDb {
    fn look(&self) -> Result<Vec<Seen>, Words> {
        let own = self.has().clone();
        let look = |at: usize| Look { os: "Ubuntu 24.04.3 LTS".to_string(), manager: "apt".to_string(), systemd: true, have: (at == 0 && own.is_some()).then(|| format!("mariadb-server {VERSION}")), ours: at == 0 && own.is_some(), memory_mb: 7_900, free_mb: 41_000, candidate: Some(VERSION.to_string()), sites: own.iter().filter(|_| at == 0).cloned().collect(), ..Look::default() };
        Ok(SERVERS.iter().enumerate().map(|(at, server)| Seen { server: (*server).to_string(), network: Some("main".to_string()), look: Ok(look(at)) }).collect())
    }

    fn place(&self, _site: &str) -> Result<Place, Words> {
        Ok(Place { network: Some("main".to_string()), servers: SERVERS.map(str::to_string).to_vec() })
    }

    fn plan(&self, ask: &Ask) -> Result<Plan, Words> {
        use azproxy::database::look::{Item, Kind, Note};
        let item = |kind: Kind, server: &str, name: &str, detail: &str| Item { kind, server: server.to_string(), name: name.to_string(), detail: detail.to_string() };
        let first = ask.server.as_str();
        let mut items = vec![
            item(Kind::Package, first, "mariadb-server", VERSION),
            item(Kind::Package, first, "mariadb-client", VERSION),
            item(Kind::File, first, "/etc/mysql/mariadb.conf.d/90-azproxy.cnf", "127.0.0.1:3306, 987 MB"),
            item(Kind::Service, first, "mariadb.service", ""),
            item(Kind::Timer, first, "azproxy-database-backup.timer", "02:30, 7 days and 4 weeks"),
            item(Kind::Database, first, "s_blog_example_com_1f2a3b", ""),
            item(Kind::User, first, "s_blog_example_com_1f2a3b", "only s_blog_example_com_1f2a3b"),
        ];
        for server in SERVERS {
            items.push(item(Kind::Secret, server, azproxy::database::SECRET, &ask.site));
            items.push(item(Kind::Site, server, &ask.site, if server == first { "127.0.0.1:3306" } else { "vps1, sealed" }));
        }
        Ok(Plan { site: ask.site.clone(), server: ask.server.clone(), servers: SERVERS.map(str::to_string).to_vec(), os: "Ubuntu 24.04.3 LTS".to_string(), version: Some(VERSION.to_string()), items, notes: vec![Note::Empty], blocked: None })
    }

    fn set_up(&self, ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        if self.failing == "set-up" {
            SampleOwnDb::walk(on, &["look", "packages"]);
            return Err(Words::new("azworkspace-owndb-disk").arg("server", ask.server.as_str()));
        }
        SampleOwnDb::walk(on, &["look", "packages", "database", "connect", "backup", "check"]);
        *self.has() = SampleOwnDb::with_site(self.now, &ask.site).has().clone();
        Ok(SampleOwnDb::everywhere())
    }

    fn back_up(&self, ask: &Ask) -> Result<String, Words> {
        if self.failing == "backup" {
            return Err(Words::new("azworkspace-owndb-disk").arg("server", ask.server.as_str()));
        }
        if let Some(last) = self.has().as_mut().and_then(|own| own.last.as_mut()) {
            last.at = self.now;
        }
        Ok(sample_backup(23).name)
    }

    fn backups(&self, _ask: &Ask) -> Result<Kept, Words> {
        let own = self.has().as_ref().map(|own| own.backups.clone()).unwrap_or_default();
        Ok(Kept { own, copies: Vec::new(), elsewhere: vec![Held { server: "vps2".to_string(), count: 4, newest: sample_backup(22).name }] })
    }

    fn restore(&self, _ask: &Ask, _from: &str, _copy: bool, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        SampleOwnDb::walk(on, &["backup", "load", "connect", "check"]);
        if let Some(own) = self.has().as_mut() {
            let next = format!("{}_r2", own.database);
            own.before = Some(std::mem::replace(&mut own.database, next));
            own.live = Some(own.database.clone());
        }
        Ok(SampleOwnDb::everywhere())
    }

    fn go_back(&self, _ask: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        SampleOwnDb::walk(on, &["connect", "check"]);
        if let Some(own) = self.has().as_mut() {
            if let Some(before) = own.before.take() {
                own.before = Some(std::mem::replace(&mut own.database, before));
                own.live = Some(own.database.clone());
            }
        }
        Ok(SampleOwnDb::everywhere())
    }

    fn update(&self, _server: &str, on: &mut dyn FnMut(Step)) -> Result<(String, String), Words> {
        SampleOwnDb::walk(on, &["backup", "packages"]);
        Ok((format!("mariadb-server {VERSION}"), format!("mariadb-server {VERSION}")))
    }

    fn remove(&self, ask: &Ask, leave: Leave, on: &mut dyn FnMut(Step)) -> Result<Done, Words> {
        SampleOwnDb::walk(on, &["backup", "connect", "remove"]);
        *self.has() = None;
        Ok(Done { kept: (leave != Leave::Nothing).then(|| format!("/var/lib/azproxy-database/backups/{}", ask.site)), server_gone: true, ..SampleOwnDb::everywhere() })
    }
}

#[cfg(test)]
#[path = "ws_owndb_backend_test.rs"]
mod ws_owndb_backend_test;
