//! What the owner's computer does for a database on a server, step by step over ssh. Each function can run again after it broke off: what is
//! as wanted stays.

use std::time::Duration;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{text::hex, Suite};
use azul_crypto::Rng;
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::sh_quote,
};
use zeroize::Zeroizing;

use super::{
    here::no_site,
    look::{is_little, Bound, Item, Kind, Look, Note, Plan},
    valid_backup, Backup, BASE, PORT, SECRET,
};
use crate::{
    home::{split_login, Home},
    networks,
    relay::{
        backend::base64_encode,
        mysql::sha1_digest,
        remote::{ask, set_secret, Servers},
    },
    remote::{pick, script_failure, trust_host, Remote},
    store::valid_site_name,
    unit::Mode,
};

/// The steps that need root.
static STEPS: &str = concat!(include_str!("common.sh"), include_str!("steps.sh"));
static NIGHTLY: &str = concat!("#!/bin/sh\n", include_str!("common.sh"), include_str!("nightly.sh"));
static PROOF: &str = include_str!("proof.sh");
/// How long the packages, and how long a backup or a restore may take.
const PACKAGES_SECONDS: u64 = 1_800;
const DATA_SECONDS: u64 = 3 * 3_600;
const STEP_SECONDS: u64 = 300;
/// The most characters of a host in the name of its database.
const NAME_CHARS: usize = 40;

/// What the first database of a site and its user are called on the server: the host in letters a database takes, and six digits that tell
/// two hosts apart whose letters come out the same. A restore makes `NAME_r2`, `NAME_r3` and so on beside it.
#[must_use]
pub fn names_of(host: &str) -> String {
    let digest = Suite::DEFAULT.digest(&[b"azproxy-database-1", host.as_bytes()]);
    let plain: String = host.chars().take(NAME_CHARS).map(|letter| if letter.is_ascii_lowercase() || letter.is_ascii_digit() { letter } else { '_' }).collect();
    format!("s_{plain}_{}", hex(&digest[..3]))
}

/// What MariaDB keeps of a password (`mysql_native_password`): the password itself never goes to the database.
fn hash_of(password: &str) -> String {
    format!("*{}", hex(&sha1_digest(&sha1_digest(password.as_bytes()))).to_ascii_uppercase())
}

/// The site and the servers a call is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub site: String,
    /// The server of the database.
    pub server: String,
    /// The network whose servers all use it; the one server alone when there is none.
    pub network: Option<String>,
}

/// Where a call is, for whoever shows it: `at` of `of`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub at: u8,
    pub of: u8,
    /// `look`, `packages`, `secret`, `database`, `connect`, `backup`, `check`, `load`, `remove`.
    pub word: &'static str,
}

/// What happens to the backups when a database is removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Leave {
    /// A last one is made, and all stay.
    #[default]
    WithLast,
    /// All stay, and none is made: for a database that cannot be read any more.
    AsTheyAre,
    /// All go, and the copies on the other servers.
    Nothing,
}

/// A server that holds copies of the backups of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub server: String,
    pub count: usize,
    /// The name of the newest.
    pub newest: String,
}

/// The backups of a site.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// On the server of the database, the newest first.
    pub own: Vec<Backup>,
    /// Copies that this server holds of the backups of another one: name and size.
    pub copies: Vec<(String, u64)>,
    /// What the other servers hold.
    pub elsewhere: Vec<Held>,
}

/// What came of a call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    /// The servers whose site uses the database now.
    pub servers: Vec<String>,
    /// The servers that did not take the change, with the reason. After a set-up or a removal the same call brings them in; after a restore
    /// it is [`Owner::set_up`], for a second restore would begin from the backup again.
    pub missed: Vec<(String, String)>,
    /// The version of the database server.
    pub version: Option<String>,
    /// The name of the backup that was made.
    pub backup: Option<String>,
    /// Why the state from before a restore is in no backup: it could not be read. It stays on the server as the database from before.
    pub unsaved: Option<String>,
    /// The folder on the server that still holds the backups of a database that was removed.
    pub kept: Option<String>,
    /// Copies that stayed though the backups were to go, because they are of an older database.
    pub left: Vec<Held>,
    /// The database server itself was removed as well.
    pub server_gone: bool,
}

/// The owner's computer.
pub struct Owner<'a> {
    pub ssh: &'a dyn SshTransport,
    pub home: &'a Home,
}

/// A call after the time in which others may still write to a database that they were cut off from. A server that was not told, or not asked
/// because no network was named, loses its connections within [`crate::peers::pipe::LOOK_EVERY`], when the database is lent no more.
fn once_quiet(call: &str) -> String {
    format!("sleep {}\n{call}", crate::peers::pipe::LOOK_EVERY.as_secs() + 2)
}

/// What a word of `steps.sh` or `nightly.sh` means.
fn sentence(word: &str) -> Option<&'static str> {
    Some(match word {
        "no-sudo" => "the login of this server is not root and sudo asks for a password: a database needs root, or sudo without a password",
        "disk" => "a file could not be written (is the disk full?)",
        "no-systemd" => "the server does not run systemd",
        "not-ours" => "the server has a MariaDB or MySQL that azproxy did not set up, and it is left alone. Make a database for the site in it and enter its address",
        "no-packages" => "the server has neither apt nor dnf",
        "data-left" => "the data of a former MariaDB or MySQL lies in /var/lib/mysql, and azproxy did not make it. It is left alone: move it away, or delete it, when nobody needs it",
        "sql" => "the database did not take a command",
        "listens-wide" => "the database listens on more than the loopback address: a setting of this server overrules the one of azproxy. Nothing was connected to it",
        "timer" => "the clock of the backups could not be started",
        "no-backup" => "there is no such backup",
        "backup-damaged" => "the backup is not the file that was written: it is not used",
        "backup-busy" => "another backup runs",
        "backup" => "the backup failed",
        "packages" => "the packages could not be installed",
        "start" => "the database does not start",
        "restore" => "the backup could not be read back whole; the site stays on its database as it is",
        "room" => "less disk is free than this backup needs when it is loaded; the site stays on its database as it is",
        "conf" => "the note about the database of this site in /var/lib/azproxy-database/sites is damaged",
        "other-proxy" => "the database of this site belongs to another azproxy on this machine",
        _ => return None,
    })
}

fn failed(output: &Output, server: &str, step: &str) -> Failure {
    let line = |name: &str| output.stderr.lines().find_map(|line| line.strip_prefix(name)).map(str::trim).filter(|text| !text.is_empty());
    let Some((word, words)) = line("AZ-ERROR=").and_then(|word| Some((word, sentence(word)?))) else { return script_failure(output, &format!("{server}: {step}")) };
    let more = line("AZ-NOTE=").map_or_else(String::new, |note| format!(": {}", note.chars().filter(|letter| !letter.is_control()).take(280).collect::<String>()));
    Failure::new(exit::FAILED, &format!("database-{word}"), format!("{server}: {words}{more}"))
}

/// The script that runs `calls` of `steps.sh` as root, with `values` in front. A value is a word for the shell already.
fn as_root(values: &[(&str, String)], calls: &str) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(STEPS.len() + 2_048));
    text.push_str("set -u\nif [ \"$(id -u)\" = 0 ]; then S=''; elif sudo -n true 2>/dev/null; then S='sudo -n'; else echo 'AZ-ERROR=no-sudo' >&2; exit 40; fi\n$S sh -s <<'AZ_STEPS'\n");
    for (name, value) in values {
        text.push_str(&format!("{name}={}\n", sh_quote(value)));
    }
    text.push_str(STEPS);
    text.push_str(calls);
    text.push_str("\nAZ_STEPS\n");
    text
}

impl Owner<'_> {
    fn run(&self, server: &str, values: &[(&str, String)], calls: &str, seconds: u64, step: &str) -> Result<Output, Failure> {
        let record = self.home.record(server)?;
        if record.mode == Mode::User {
            return Err(Failure::new(exit::REFUSED, "database-user-mode", format!("{server} is installed as a service of a user, and a database needs root: install azproxy as a service of the system there")));
        }
        let (user, host) = split_login(&record.login)?;
        let target = Target { host: host.to_string(), port: record.ssh_port, user: user.to_string(), key_path: record.key.clone(), known_hosts: self.home.known_hosts() };
        let remote = Remote::new(self.ssh, target);
        remote.validate()?;
        trust_host(self.ssh, self.home, host, record.ssh_port, None, &mut |_: &HostKey| false)?;
        let output = remote.run(&as_root(values, calls), seconds)?;
        if output.code == 0 {
            Ok(output)
        } else {
            Err(failed(&output, server, step))
        }
    }

    fn check(ask: &Ask) -> Result<(), Failure> {
        if valid_site_name(&ask.site) {
            Ok(())
        } else {
            Err(Failure::usage(format!("{:?} is not a host name", ask.site)))
        }
    }

    /// The servers that use the database, the one that has it first.
    fn servers(&self, ask: &Ask) -> Result<Vec<String>, Failure> {
        Owner::check(ask)?;
        self.home.record(&ask.server)?;
        let Some(network) = &ask.network else { return Ok(vec![ask.server.clone()]) };
        let members = networks::members_of(self.home, network)?.members;
        if !members.contains(&ask.server) {
            return Err(Failure::usage(format!("{} is no server of the network {network} ({})", ask.server, members.join(", "))));
        }
        Ok(std::iter::once(ask.server.clone()).chain(members.into_iter().filter(|name| *name != ask.server)).collect())
    }

    /// What the server of a database says about itself.
    ///
    /// # Errors
    ///
    /// The failure of the connection, a refusal for a login that is not root.
    pub fn look(&self, server: &str) -> Result<Look, Failure> {
        self.run(server, &[], "look", STEP_SECONDS, "looking at it").map(|output| Look::parse(&output))
    }

    fn bound(&self, server: &str, site: &str) -> Result<Bound, Failure> {
        ask(self.ssh, self.home, server, &["database", "here", "--site", site, "--json"], None, None).map(|value| Bound::of(&value))
    }

    /// What every step about a site needs.
    fn values(&self, to: &Ask) -> Result<Vec<(&'static str, String)>, Failure> {
        let server = self.home.record(&to.server)?.server()?;
        Ok(vec![("HOST", to.site.clone()), ("USER", names_of(&to.site)), ("GROUP", server.user()), ("ROOT", server.root())])
    }

    /// The database of the site on the server, as its relay uses it. When a restore broke off before its last step, that is put right here,
    /// before anything else is done; `None`: there is none.
    fn where_it_is(&self, to: &Ask) -> Result<Option<Here>, Failure> {
        let output = self.run(&to.server, &self.values(to)?, "where_it_is", STEP_SECONDS, "looking for the database of the site")?;
        let text = |name: &str| pick(&output, name).map(|text| text.trim().to_string()).filter(|text| !text.is_empty());
        if text("NONE").is_some() {
            return Ok(None);
        }
        let ours = |name: Option<String>| name.filter(|name| is_name_of(name, &to.site));
        let database = ours(text("DB")).ok_or_else(|| Failure::new(exit::FAILED, "database-conf", format!("{}: {}", to.server, sentence("conf").unwrap_or_default())))?;
        Ok(Some(Here { database, before: ours(text("BEFORE")), live: text("LIVE").as_deref() == Some("1"), moved: text("MOVED").as_deref() == Some("1"), was_before: ours(text("WAS_BEFORE")) }))
    }

    /// The same for a call that needs a database which the site uses.
    fn in_use(&self, to: &Ask) -> Result<Here, Failure> {
        let here = self.where_it_is(to)?.ok_or_else(|| none(to))?;
        if here.live {
            Ok(here)
        } else {
            Err(Failure::new(exit::REFUSED, "database-away", format!("{} does not use its database on {} any more, and would leave the one it uses now. If that is right, connect it first: azproxy database install --site {} --proxy {}", to.site, to.server, to.site, to.server)))
        }
    }

    /// Everything that [`Owner::set_up`] would change. Nothing is changed.
    ///
    /// # Errors
    ///
    /// The failure of the connection to the server of the database, a refusal for a site that is not there.
    pub fn plan(&self, ask: &Ask) -> Result<Plan, Failure> {
        let servers = self.servers(ask)?;
        let look = self.look(&ask.server)?;
        let mut seen = Vec::new();
        let mut silent = Vec::new();
        for server in &servers {
            match self.bound(server, &ask.site) {
                Ok(bound) if !bound.site => return Err(no_site(&ask.site, server)),
                Ok(bound) => seen.push((server.clone(), bound)),
                // An old program is said now and not after the packages are in place.
                Err(failure) if *server == ask.server || failure.code == "server-too-old" => return Err(failure),
                Err(_) => silent.push(server.clone()),
            }
        }
        Ok(plan_of(ask, &servers, &look, &seen, silent))
    }

    /// Sets the database up and connects the site to it on every server. A database that is there already keeps its rows; its password is made
    /// anew when a server of the network does not have it yet. This is also the way to bring in a server that missed a restore.
    ///
    /// # Errors
    ///
    /// A refusal that names what stands in the way before anything is changed, or the step that failed.
    pub fn set_up(&self, to: &Ask, rng: &mut dyn Rng, on: &mut dyn FnMut(Step)) -> Result<Done, Failure> {
        let step = |at: u8, word: &'static str| Step { at, of: 6, word };
        on(step(1, "look"));
        let servers = self.servers(to)?;
        let look = self.look(&to.server)?;
        if let Some(word) = look.blocked() {
            return Err(blocked(word, &to.server));
        }
        let user = names_of(&to.site);
        let there = if look.sites.iter().any(|own| own.site == to.site) { self.where_it_is(to)? } else { None };
        let mut done = Done::default();
        // Every server, before anything is changed: is it there, new enough, and does it use this very database already?
        let mut to_connect = Vec::new();
        for server in &servers {
            match self.bound(server, &to.site) {
                Ok(bound) if !bound.site => return Err(no_site(&to.site, server)),
                Ok(bound) if there.as_ref().is_some_and(|here| is_this(&bound, to, server, &servers, &user, &here.database)) && self.works(server, &to.site) => done.servers.push(server.clone()),
                Ok(_) => to_connect.push(server.clone()),
                Err(failure) if *server == to.server || failure.code == "server-too-old" => return Err(failure),
                Err(failure) => done.missed.push((server.clone(), failure.message)),
            }
        }
        on(step(2, "packages"));
        let output = self.run(&to.server, &[("POOL_MB", look.pool_mb().to_string())], "packages", PACKAGES_SECONDS, "installing the database")?;
        done.version = pick(&output, "VERSION").map(|text| text.trim().to_string());
        // The clock of the backups comes first: no site ever runs on a database without one.
        let scripts = [("NIGHTLY", base64_encode(NIGHTLY.as_bytes())), ("PROOF", base64_encode(PROOF.as_bytes()))];
        self.run(&to.server, &scripts, "timer", STEP_SECONDS, "setting the backups up")?;
        if !to_connect.is_empty() {
            on(step(3, "database"));
            // A server that works already gets the new password too: there is one.
            let all: Vec<String> = servers.iter().filter(|server| !done.missed.iter().any(|(missed, _)| missed == *server)).cloned().collect();
            done.servers.clear();
            let password = Zeroizing::new(crate::random::hex_token(rng, 24)?);
            let secret = Zeroizing::new(password.as_bytes().to_vec());
            let mut takers = Vec::new();
            for server in &all {
                match self.give_secret(server, &to.site, &secret) {
                    Ok(()) => takers.push(server.clone()),
                    Err(failure) if *server == to.server => return Err(failure),
                    Err(failure) => done.missed.push((server.clone(), failure.message)),
                }
            }
            let mut values = self.values(to)?;
            values.push(("HASH", hash_of(&password)));
            let output = self.run(&to.server, &values, "database", STEP_SECONDS, "making the database").map_err(|failure| {
                // The servers have the new password already, and the database that was there still wants the old one.
                let more = if there.is_some() { ". Until this command has run through, the site does not sign in to its database: run it again" } else { "" };
                Failure::new(failure.exit, &failure.code, format!("{}{more}", failure.message))
            })?;
            let database = pick(&output, "DB").map(|text| text.trim().to_string()).filter(|name| is_name_of(name, &to.site)).unwrap_or_else(|| user.clone());
            on(step(4, "connect"));
            for server in takers {
                match self.connect(to, &server, &servers, &user, &database) {
                    Ok(()) => done.servers.push(server),
                    Err(failure) if server == to.server => return Err(failure),
                    Err(failure) => done.missed.push((server, failure.message)),
                }
            }
        }
        on(step(5, "backup"));
        done.backup = Some(self.back_up(&to.server, &to.site, true)?);
        on(step(6, "check"));
        self.check_all(to, &mut done);
        Ok(done)
    }

    fn give_secret(&self, server: &str, site: &str, secret: &Zeroizing<Vec<u8>>) -> Result<(), Failure> {
        set_secret(self.ssh, self.home, &Servers::Proxy(server.to_string()), site, SECRET, secret)?.into_iter().try_for_each(|one| one.result)
    }

    /// Whether the site of a server signs in to its database.
    fn works(&self, server: &str, site: &str) -> bool {
        self.signs_in(server, site).is_ok()
    }

    fn signs_in(&self, server: &str, site: &str) -> Result<(), String> {
        let value = ask(self.ssh, self.home, server, &["relay", "check", "--site", site, "--json"], None, Some(exit::REFUSED)).map_err(|failure| failure.message)?;
        if value["ok"] == true {
            Ok(())
        } else {
            Err(value["message"].as_str().unwrap_or("it did not say why").to_string())
        }
    }

    /// Moves the servers that do not reach the database from the done to the missed.
    fn check_all(&self, to: &Ask, done: &mut Done) {
        for server in std::mem::take(&mut done.servers) {
            match self.signs_in(&server, &to.site) {
                Ok(()) => done.servers.push(server),
                Err(why) => done.missed.push((server, why)),
            }
        }
    }

    /// The site on `server` uses the database `database` of `to.server` from now on.
    fn connect(&self, to: &Ask, server: &str, servers: &[String], user: &str, database: &str) -> Result<(), Failure> {
        let before = self.bound(server, &to.site)?;
        let address = format!("mysql://{user}@127.0.0.1:{PORT}/{database}");
        let link = format!("link:{}", to.server);
        let own = server == to.server;
        let mut words = vec!["relay", "bind", "--site", &to.site, "--alias", before.alias.as_deref().unwrap_or("main"), "--engine", "mysql", "--url", &address, "--secret", SECRET, "--access", "rw"];
        words.extend(if own { ["--tls", "loopback"] } else { ["--tls", link.as_str()] });
        if own {
            words.extend(["--lend", if servers.len() > 1 { "on" } else { "off" }]);
        }
        words.push("--json");
        ask(self.ssh, self.home, server, &words, None, None).map(|_| ())
    }

    /// Makes a backup now, and with `test` loads it into an empty server. Returns its name.
    ///
    /// # Errors
    ///
    /// The step that failed.
    pub fn back_up(&self, server: &str, site: &str, test: bool) -> Result<String, Failure> {
        let call = format!("[ -x \"$LIB/backup\" ] || fail not-ours 43\n\"$LIB/backup\" {} \"$HOST\"", if test { "" } else { "--no-test" });
        let output = self.run(server, &[("HOST", site.to_string())], &call, DATA_SECONDS, "making a backup")?;
        pick(&output, "AZ-BACKUP").filter(|name| valid_backup(name)).ok_or_else(|| Failure::new(exit::FAILED, "database-none", format!("{server}: {site} has no database there")))
    }

    /// The backups of a site, and who has copies.
    ///
    /// # Errors
    ///
    /// The failure of the connection to `to.server`; another server that does not answer is left out.
    pub fn backups(&self, to: &Ask) -> Result<Kept, Failure> {
        let servers = self.servers(to)?;
        let look = self.look(&to.server)?;
        let own = look.sites.into_iter().find(|own| own.site == to.site).map(|own| own.backups).unwrap_or_default();
        let copies = self.bound(&to.server, &to.site)?.copies;
        let elsewhere = servers[1..].iter().filter_map(|server| held(server, &self.bound(server, &to.site).ok()?)).collect();
        Ok(Kept { own, copies, elsewhere })
    }

    /// Loads the backup `from` into a new database beside the present one and moves the site over. The present one stays, as the way back
    /// ([`Owner::go_back`]). `from_copy`: the backup is a copy that this server holds for another one.
    ///
    /// Nothing is dropped but databases from before *earlier* restores, each only after it was saved into a backup of its own, which was read
    /// back, and only when every server was moved: one that was missed may still write to one of them. A present database that cannot be read
    /// any more does not stop a restore: it is what a restore is for.
    ///
    /// # Errors
    ///
    /// The step that failed. Until the site was moved it stays where it is.
    pub fn restore(&self, to: &Ask, from: &str, from_copy: bool, on: &mut dyn FnMut(Step)) -> Result<Done, Failure> {
        let step = |at: u8, word: &'static str| Step { at, of: 4, word };
        if !valid_backup(from) {
            return Err(Failure::usage(format!("{from:?} is no name of a backup")));
        }
        on(step(1, "backup"));
        let servers = self.servers(to)?;
        let here = self.in_use(to)?;
        let mut done = Done::default();
        match self.back_up(&to.server, &to.site, false) {
            Ok(name) => done.backup = Some(name),
            Err(failure) if failure.code == "database-backup" => done.unsaved = Some(failure.message),
            Err(failure) => return Err(failure),
        }
        on(step(2, "load"));
        let user = names_of(&to.site);
        let mut values = self.values(to)?;
        let root = self.home.record(&to.server)?.server()?.root();
        values.extend([("FROM", if from_copy { format!("copy:{from}") } else { from.to_string() }), ("SECRET", format!("{root}/secrets/{}/{SECRET}", to.site))]);
        let output = self.run(&to.server, &values, "restore", DATA_SECONDS, "loading the backup")?;
        let database = pick(&output, "NEW").map(|text| text.trim().to_string()).filter(|name| is_name_of(name, &to.site) && *name != here.database).ok_or_else(|| Failure::new(exit::FAILED, "database-restore", format!("{} did not say where it loaded the backup", to.server)))?;
        on(step(3, "connect"));
        // What each server uses until now stays, whatever the notes say: a request that runs may still write to it.
        let used: Vec<String> = servers.iter().filter_map(|server| self.bound(server, &to.site).ok()?.address?.rsplit('/').next().map(str::to_string)).filter(|name| is_name_of(name, &to.site)).collect();
        self.move_over(to, &servers, &user, &database, &mut done)?;
        // The server writes down what the site uses. When this does not arrive, the next call about the site or the backup of the night does it.
        let noted = self.where_it_is(to).is_ok_and(|now| now.is_some_and(|now| now.database == database));
        if noted && done.unsaved.is_none() && done.missed.is_empty() {
            let mut values = self.values(to)?;
            values.push(("KEEP", used.join(" ")));
            // They stay when they cannot be saved, or when the connection is gone: nobody waits for their room.
            let _ = self.run(&to.server, &values, &once_quiet("let_go"), DATA_SECONDS, "saving the databases from before earlier restores");
        }
        on(step(4, "check"));
        self.check_all(to, &mut done);
        Ok(done)
    }

    /// Moves the site back to the database it had before the last restore. The two change places. One that broke off after the move is
    /// finished, not turned round.
    ///
    /// # Errors
    ///
    /// A refusal when there is none, or the step that failed.
    pub fn go_back(&self, to: &Ask, on: &mut dyn FnMut(Step)) -> Result<Done, Failure> {
        let step = |at: u8, word: &'static str| Step { at, of: 2, word };
        on(step(1, "connect"));
        let servers = self.servers(to)?;
        let here = self.in_use(to)?;
        let went_already = here.moved && here.was_before.as_ref() == Some(&here.database);
        let target = if went_already { Some(here.database) } else { here.before }.ok_or_else(|| Failure::new(exit::REFUSED, "database-no-before", format!("{} has no database from before a restore on {}", to.site, to.server)))?;
        let mut done = Done::default();
        self.move_over(to, &servers, &names_of(&to.site), &target, &mut done)?;
        let _ = self.where_it_is(to);
        on(step(2, "check"));
        self.check_all(to, &mut done);
        Ok(done)
    }

    /// Connects every server to `database`; the one with the database first, and it alone may stop the move.
    fn move_over(&self, to: &Ask, servers: &[String], user: &str, database: &str, done: &mut Done) -> Result<(), Failure> {
        for server in servers {
            match self.connect(to, server, servers, user, database) {
                Ok(()) => done.servers.push(server.clone()),
                Err(failure) if *server == to.server => return Err(failure),
                Err(failure) => done.missed.push((server.clone(), failure.message)),
            }
        }
        Ok(())
    }

    /// Brings the database server to the newest version of its system, after a backup of each site.
    ///
    /// # Errors
    ///
    /// The step that failed.
    pub fn update(&self, server: &str, on: &mut dyn FnMut(Step)) -> Result<(String, String), Failure> {
        on(Step { at: 1, of: 2, word: "backup" });
        self.run(server, &[], "[ -x \"$LIB/backup\" ] || fail not-ours 43\n\"$LIB/backup\"", DATA_SECONDS, "making a backup")?;
        on(Step { at: 2, of: 2, word: "packages" });
        let output = self.run(server, &[], "update", PACKAGES_SECONDS, "updating the database")?;
        let text = |name: &str| pick(&output, name).map(|text| text.trim().to_string()).unwrap_or_default();
        Ok((text("BEFORE"), text("VERSION")))
    }

    /// Takes the database of a site away: a last backup, the connection on every server, the databases and their user, and the database server
    /// when nothing else is in it. It can run again for a server that was missed.
    ///
    /// # Errors
    ///
    /// The step that failed; a server that did not take the change is one of the missed.
    pub fn remove(&self, to: &Ask, leave: Leave, on: &mut dyn FnMut(Step)) -> Result<Done, Failure> {
        let step = |at: u8, word: &'static str| Step { at, of: 3, word };
        on(step(1, "backup"));
        let servers = self.servers(to)?;
        let here = self.where_it_is(to)?;
        let mut done = Done::default();
        if here.is_some() && leave == Leave::WithLast {
            // Read back before anything is touched: when this one fails, the site goes on as it is.
            done.backup = Some(self.back_up(&to.server, &to.site, true)?);
        }
        on(step(2, "connect"));
        let mut was_connected = false;
        for server in &servers {
            // A site that has moved to another database keeps that one.
            let result = self.bound(server, &to.site).and_then(|bound| {
                if !is_on(&bound, &to.site, server, &to.server) {
                    return Ok(());
                }
                was_connected = true;
                ask(self.ssh, self.home, server, &["relay", "unbind", "--site", &to.site, "--json"], None, None).map(|_| ())
            });
            match result {
                Ok(()) => done.servers.push(server.clone()),
                Err(failure) if *server == to.server => return Err(failure),
                Err(failure) => done.missed.push((server.clone(), failure.message)),
            }
        }
        on(step(3, "remove"));
        let mut oldest = None;
        if here.is_some() {
            if leave == Leave::WithLast {
                // What was written while the first one was read back, and the databases from before a restore, whose rows may be in no backup.
                let output = self.run(&to.server, &self.values(to)?, &once_quiet("save_all"), DATA_SECONDS, "making the last backup").map_err(|failure| Failure::new(failure.exit, &failure.code, format!("{}. The site is not connected to its database any more; everything is still there. Run the command again, or with --without-last-backup when a database cannot be read", failure.message)))?;
                done.backup = pick(&output, "AZ-BACKUP").filter(|name| valid_backup(name)).or(done.backup);
            }
            let mut values = self.values(to)?;
            values.push(("WITH_BACKUPS", u8::from(leave == Leave::Nothing).to_string()));
            let output = self.run(&to.server, &values, "remove", PACKAGES_SECONDS, "removing the database")?;
            done.server_gone = pick(&output, "SERVER").as_deref() == Some("removed");
            done.kept = pick(&output, "KEPT").filter(|folder| folder.starts_with(BASE));
            oldest = pick(&output, "OLDEST");
        } else if leave == Leave::Nothing {
            // The database went before; a server that was off then may still have copies.
            oldest = pick(&self.run(&to.server, &[("HOST", to.site.clone())], "remove_backups", STEP_SECONDS, "deleting the backups")?, "OLDEST");
        } else if !was_connected {
            return Err(none(to));
        }
        if leave == Leave::Nothing {
            self.forget(to, &servers, oldest.filter(|name| valid_backup(name)).as_deref(), &mut done);
        }
        Ok(done)
    }

    /// Deletes the copies of the backups on the servers. They are the rows of people too: a server that keeps them is one of the missed. A
    /// server whose site is linked to a database on another server by now holds copies of that one, and keeps them. So does every server with
    /// copies that are older than `oldest`, the oldest backup of the database that went: they are of one that was there before it.
    fn forget(&self, to: &Ask, servers: &[String], oldest: Option<&str>, done: &mut Done) {
        for server in servers {
            let result = self.bound(server, &to.site).and_then(|bound| {
                if bound.tls.starts_with("link:") && bound.tls != format!("link:{}", to.server) {
                    return Ok(None);
                }
                let Some(oldest) = oldest else { return Ok(held(server, &bound)) };
                let left = ask(self.ssh, self.home, server, &["database", "forget", "--site", &to.site, "--from", oldest, "--json"], None, None)?;
                let count = left["left"].as_u64().and_then(|count| usize::try_from(count).ok()).unwrap_or(0);
                Ok(left["newest"].as_str().filter(|name| count > 0 && valid_backup(name)).map(|name| Held { server: server.clone(), count, newest: name.to_string() }))
            });
            match result {
                Ok(left) => done.left.extend(left),
                Err(failure) => {
                    done.servers.retain(|name| name != server);
                    if !done.missed.iter().any(|(name, _)| name == server) {
                        done.missed.push((server.clone(), failure.message));
                    }
                }
            }
        }
    }
}

/// What the server of a database says about the one of a site, after it put its note right.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Here {
    database: String,
    /// The one from before the last restore.
    before: Option<String>,
    /// The site uses it.
    live: bool,
    /// The note was wrong: a restore or its undoing had broken off after the move of the site.
    moved: bool,
    /// The one from before, as the wrong note had it.
    was_before: Option<String>,
}

fn none(to: &Ask) -> Failure {
    Failure::new(exit::REFUSED, "database-none", format!("{} has no database of {}", to.server, to.site))
}

/// Whether a database here is one of the site: its first one, or one that a restore made.
fn is_name_of(name: &str, site: &str) -> bool {
    name.strip_prefix(names_of(site).as_str()).is_some_and(|rest| rest.is_empty() || rest.strip_prefix("_r").is_some_and(|number| !number.is_empty() && number.len() <= 6 && number.bytes().all(|byte| byte.is_ascii_digit())))
}

/// What a server holds of the backups of another one.
fn held(server: &str, bound: &Bound) -> Option<Held> {
    let newest = bound.copies.iter().map(|(name, _)| name).max()?;
    Some(Held { server: server.to_string(), count: bound.copies.len(), newest: newest.clone() })
}

/// Whether the site of `server` is on a database of its own on `home`. The names say nothing alone: when a site moved to another server
/// after a loss, its database there is called the same.
fn is_on(bound: &Bound, site: &str, server: &str, home: &str) -> bool {
    let way = if server == home { bound.tls == "disabled" } else { bound.tls == format!("link:{home}") };
    way && bound.address.as_deref().and_then(|address| address.split_once(&format!("@127.0.0.1:{PORT}/"))).is_some_and(|(_, name)| is_name_of(name, site))
}

/// Whether the site of `server` is connected to the database as it should be.
fn is_this(bound: &Bound, to: &Ask, server: &str, servers: &[String], user: &str, database: &str) -> bool {
    let way = if server == to.server { bound.tls == "disabled" && bound.lend == (servers.len() > 1) } else { bound.tls == format!("link:{}", to.server) };
    way && bound.address.as_deref() == Some(format!("mysql://{user}@127.0.0.1:{PORT}/{database}").as_str())
}

/// The refusal of a server that cannot take a database, by the word of [`Look::blocked`].
#[must_use]
pub fn blocked(word: &str, server: &str) -> Failure {
    let why = match word {
        "port" => "something else listens on port 3306 there",
        "disk" => "it has less than 3 GB of free disk",
        other => sentence(other).unwrap_or("it cannot take a database"),
    };
    Failure::new(exit::REFUSED, &format!("database-{word}"), format!("{server}: {why}"))
}

/// The plan of a set-up: what is there already is not listed. `seen`: the servers that answered, the one of the database first.
fn plan_of(ask: &Ask, servers: &[String], look: &Look, seen: &[(String, Bound)], silent: Vec<String>) -> Plan {
    let user = names_of(&ask.site);
    let there = look.sites.iter().find(|own| own.site == ask.site);
    let database = there.map_or(user.as_str(), |own| own.live.as_deref().unwrap_or(&own.database));
    let mut items = Vec::new();
    let mut add = |kind: Kind, server: &str, name: &str, detail: String| items.push(Item { kind, server: server.to_string(), name: name.to_string(), detail });
    if look.have.is_none() {
        if look.packages.is_empty() {
            add(Kind::Package, &ask.server, "mariadb-server", look.candidate.clone().unwrap_or_default());
        }
        for package in &look.packages {
            let (name, version) = package.split_once(' ').unwrap_or((package, ""));
            add(Kind::Package, &ask.server, name, version.to_string());
        }
    }
    if !look.ours {
        add(Kind::File, &ask.server, if look.manager == "dnf" { "/etc/my.cnf.d/90-azproxy.cnf" } else { "/etc/mysql/mariadb.conf.d/90-azproxy.cnf" }, format!("127.0.0.1:{PORT}, {} MB", look.pool_mb()));
        add(Kind::Service, &ask.server, "mariadb.service", String::new());
        add(Kind::Timer, &ask.server, "azproxy-database-backup.timer", "02:30, 7 days and 4 weeks".to_string());
        add(Kind::File, &ask.server, BASE, "backups".to_string());
    }
    if there.is_none() {
        add(Kind::Database, &ask.server, database, String::new());
        add(Kind::User, &ask.server, &user, format!("only {database}"));
    }
    for server in servers.iter().filter(|server| !silent.contains(server)) {
        add(Kind::Secret, server, SECRET, ask.site.clone());
        add(Kind::Site, server, &ask.site, if *server == ask.server { format!("127.0.0.1:{PORT}/{database}") } else { format!("{}, sealed", ask.server) });
    }
    let mut notes = Vec::new();
    match there {
        None => notes.push(Note::Empty),
        // The rows of a server that the site has left, after a loss for example.
        Some(own) if own.live.is_none() => notes.push(Note::Rows { tables: own.tables.unwrap_or(0), newest: own.backups.first().map(|backup| backup.name.clone()) }),
        Some(_) => {}
    }
    // Whoever sets a lost server up again under its name has its rows on the others, and would begin with nothing beside them.
    let copies: Vec<Held> = if there.is_none() { seen.iter().filter_map(|(server, bound)| held(server, bound)).collect() } else { Vec::new() };
    if !copies.is_empty() {
        notes.push(Note::Copies(copies));
    }
    if let Some(address) = seen.first().filter(|(server, bound)| *server == ask.server && !is_on(bound, &ask.site, server, &ask.server)).and_then(|(_, bound)| bound.address.clone()) {
        notes.push(Note::Leaves(address));
    }
    if servers.len() == 1 {
        notes.push(Note::Alone);
    }
    if is_little(look.memory_mb) {
        notes.push(Note::Memory(look.memory_mb));
    }
    if !silent.is_empty() {
        notes.push(Note::Silent(silent));
    }
    let version = look.have.as_ref().and_then(|have| have.split_once(' ')).map(|(_, version)| version.to_string()).or_else(|| look.candidate.clone());
    Plan { site: ask.site.clone(), server: ask.server.clone(), servers: servers.to_vec(), os: look.os.clone(), version, items, notes, blocked: look.blocked().map(str::to_string) }
}

/// What a person types to remove a database: the first digits of a hash of what goes, so that the yes is for this one.
#[must_use]
pub fn removal_code(to: &Ask, leave: Leave) -> String {
    let digest = Suite::DEFAULT.digest(&[b"azproxy-database-remove", to.site.as_bytes(), b"|", to.server.as_bytes(), &[leave as u8]]);
    hex(&digest[..3])
}

/// The time a step of data may take, for whoever shows a clock.
pub const LONGEST: Duration = Duration::from_secs(DATA_SECONDS);

#[cfg(all(test, target_os = "linux"))]
#[path = "bench_test.rs"]
mod bench_tests;
#[cfg(all(test, target_os = "linux"))]
#[path = "owner_test.rs"]
mod tests;
