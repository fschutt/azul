//! What runs for an account or starts by itself, and ending it.
//!
//! systemd knows the services that run as the account, and the timers and sockets that start them. The rest is in files: the crontab, the jobs of `at`, the
//! mark of `loginctl enable-linger`, and the lines in files of root that start something as the account.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::server::{
    as_account,
    processes::{all, Process, Signal, State},
    Place,
};
use serde::{Deserialize, Serialize};

use super::{
    sessions::{groups, is_of},
    Person, Server,
};
use crate::{
    accounts::{No, Runs},
    server::system::{Answered, System},
};

/// The crontab of an account has its name in one of these folders.
static CRONTABS: [&str; 3] = ["/var/spool/cron/crontabs", "/var/spool/cron/tabs", "/var/spool/cron"];
/// The jobs of `at` of all accounts. Each file belongs to the account that wants it.
static JOBS: [&str; 3] = ["/var/spool/cron/atjobs", "/var/spool/at", "/var/spool/atjobs"];
static CRON_OF_ROOT: &str = "/etc/crontab";
static CRON_FOLDER_OF_ROOT: &str = "/etc/cron.d";
static LINGER: &str = "/var/lib/systemd/linger";
const FILE_MOST: u64 = 1 << 20;
/// The program that serves websites. It has a folder for each one, for example `/var/lib/azproxy/sites/example.org`, or
/// `~/.local/share/azproxy/sites/example.org` when the account set it up without root. A second azproxy has a folder of its own, for example `azproxy-two`.
static AZPROXY: &str = "azproxy";
static OF_THE_SERVER: &str = "/var/lib";
static OF_THE_ACCOUNT: &str = ".local/share";
/// More websites than one server has. A longer list is not read.
const WEBSITES_MOST: usize = 1000;

/// A unit of systemd, as `systemctl show` describes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Unit {
    pub(super) name: String,
    pub(super) starts: Starts,
    pub(super) active: Active,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Starts {
    /// systemd starts it when the server starts.
    WithTheServer,
    /// Something else has to start it.
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Active {
    Yes,
    No,
}

impl Unit {
    pub(super) fn is_off(&self) -> bool {
        self.starts == Starts::No && self.active == Active::No
    }
}

struct Described {
    unit: Unit,
    user: String,
    started_by: Vec<String>,
}

/// Asks systemd about units by name or pattern. The answer has a block of lines for each, with an empty line between two of them.
fn show(system: &dyn System, names: &[&str]) -> Result<BTreeMap<String, Described>, No> {
    let mut words = vec!["show", "--all", "--no-pager"];
    words.extend(["--property=Id", "--property=User", "--property=TriggeredBy", "--property=UnitFileState", "--property=ActiveState", "--"]);
    words.extend(names);
    let Answered::Well(text) = system.ask("systemctl", &words) else { return Err(No::Runs) };
    let mut found = BTreeMap::new();
    for block in text.split("\n\n").filter(|block| !block.trim().is_empty()) {
        let value = |name: &str| block.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).unwrap_or_default().trim();
        let (name, starts, active) = (value("Id"), value("UnitFileState"), value("ActiveState"));
        if name.is_empty() || active.is_empty() {
            return Err(No::Runs);
        }
        let unit = Unit {
            name: name.to_string(),
            // `generated`: something writes the unit anew at each start of the server, for example out of an old script in /etc/init.d
            starts: if matches!(starts, "enabled" | "enabled-runtime" | "generated") { Starts::WithTheServer } else { Starts::No },
            active: if matches!(active, "inactive" | "failed") { Active::No } else { Active::Yes },
        };
        let started_by = value("TriggeredBy").split_whitespace().map(str::to_string).collect();
        found.insert(name.to_string(), Described { unit, user: value("User").to_string(), started_by });
    }
    Ok(found)
}

/// These units, as they are now.
pub(super) fn units(system: &dyn System, names: &[&str]) -> Result<Vec<Unit>, No> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    Ok(show(system, names)?.into_values().map(|described| described.unit).collect())
}

/// What was read once for all accounts.
pub(super) struct All {
    services: BTreeMap<String, Described>,
    processes: Vec<Process>,
    /// The files of root that start something, with the names of the users they start it as.
    cron: BTreeMap<String, BTreeSet<String>>,
}

impl All {
    pub(super) fn read(server: Server<'_>) -> Result<All, No> {
        let those_that_are_on = ["list-unit-files", "--type=service", "--state=enabled,enabled-runtime", "--no-legend", "--no-pager"];
        let Answered::Well(list) = server.system.ask("systemctl", &those_that_are_on) else { return Err(No::Runs) };
        // a service that is on and does not run can be missing among the loaded ones, so it is asked about by name. A template (`name@.service`) is none itself
        let mut names: Vec<&str> = list.lines().filter_map(|line| line.split_whitespace().next()).filter(|name| !name.contains("@.")).collect();
        names.push("*.service");
        let Read::Known(processes) = all(server.proc) else { return Err(No::Runs) };
        Ok(All { services: show(server.system, &names)?, processes, cron: cron_of_root(server.place)? })
    }

    /// The services that run as the account, and what starts them.
    pub(super) fn units_of(&self, system: &dyn System, person: &Person) -> Result<Vec<Unit>, No> {
        let number = person.account.user.to_string();
        // the one of the account's own systemd runs as the account while it is signed in. It is no service that somebody set up
        let own = |found: &&Described| (found.user == person.login.as_str() || found.user == number) && !found.unit.name.starts_with("user@");
        let services: Vec<&Described> = self.services.values().filter(own).collect();
        let starters: BTreeSet<&str> = services.iter().flat_map(|service| &service.started_by).map(String::as_str).collect();
        let starters = units(system, &starters.into_iter().collect::<Vec<_>>())?;
        Ok(services.into_iter().map(|service| service.unit.clone()).chain(starters).collect())
    }

    /// Whether an SSH connection is above the process. Then it ends with the connection, or it is a part of it.
    fn is_in_a_connection(&self, process: &Process) -> bool {
        let mut at = process.parent;
        // the count ends a row that goes in a circle, because processes ended and their numbers were given again
        for _ in 0..64 {
            match self.processes.iter().find(|other| other.number == at) {
                Some(above) if above.user == 0 && above.name.starts_with("sshd") => return true,
                Some(above) => at = above.parent,
                None => return false,
            }
        }
        false
    }

    /// The programs of the account that belong to no unit in `known` and to no connection, and the services that the account started itself.
    fn programs(&self, proc: &Path, person: &Person, known: &[Unit]) -> Result<BTreeSet<Runs>, No> {
        let mut found = BTreeSet::new();
        let own = format!("user@{}.service", person.account.user);
        for process in self.processes.iter().filter(|process| process.is_of(person.account.user) && process.state == State::Runs) {
            // for example `0::/user.slice/user-1001.slice/user@1001.service/app.slice/site.service`
            let groups = match groups(proc, process.number) {
                Read::Known(groups) => groups,
                // it ended while we looked
                Read::NotThere => continue,
                Read::NotKnown(_) => return Err(No::Runs),
            };
            let mut parts = groups.split(['/', '\n']).skip_while(|part| *part != own).skip(1);
            if let Some(service) = parts.find(|part| part.ends_with(".service")) {
                found.insert(Runs::OwnUnit(service.into()));
                continue;
            }
            let of_a_unit = groups.split(['/', '\n']).any(|part| known.iter().any(|unit| unit.name == part));
            // systemd runs for each account that is signed in
            let of_systemd = matches!(process.name.as_str(), "systemd" | "(sd-pam)") && groups.contains(&own);
            if !of_a_unit && !of_systemd && !self.is_in_a_connection(process) {
                found.insert(Runs::Program(process.name.as_str().into()));
            }
        }
        Ok(found)
    }

    fn jobs_of_root(&self, person: &Person) -> BTreeSet<Runs> {
        self.cron.iter().filter(|(_, users)| users.contains(person.login.as_str())).map(|(file, _)| Runs::JobOfRoot(file.as_str().into())).collect()
    }

    /// Whatever runs for the account now, without the programs of its SSH connections, and whatever can start.
    pub(super) fn of(&self, server: Server<'_>, person: &Person) -> Result<BTreeSet<Runs>, No> {
        let units = self.units_of(server.system, person)?;
        let mut found = self.programs(server.proc, person, &units)?;
        found.extend(self.jobs_of_root(person));
        found.extend(units.iter().map(|unit| Runs::Unit(unit.name.as_str().into())));
        found.extend(files(server.place, person)?);
        if self.processes.iter().any(|process| process.is_of(person.account.user) && process.state == State::Runs && process.name == AZPROXY) {
            found.extend(websites(server.place, person));
        }
        Ok(found)
    }

    /// What starts or goes on without anybody, out of what whoever is signed in as the account can set up. For root and for the account that the app signs
    /// in with: everything else that runs as they do is the server itself.
    pub(super) fn set_up_by(&self, server: Server<'_>, person: &Person) -> Result<BTreeSet<Runs>, No> {
        let mut found = files(server.place, person)?;
        // without the mark its own services end with its last session
        if found.contains(&Runs::Lingers) {
            found.extend(self.programs(server.proc, person, &[])?.into_iter().filter(|run| matches!(run, Runs::OwnUnit(_))));
        }
        Ok(found)
    }

    /// What is left after [`stop`]: a unit that is off is no longer in it, and every program is, wherever it belongs.
    pub(super) fn left_of(&self, server: Server<'_>, person: &Person) -> Result<BTreeSet<Runs>, No> {
        let units = self.units_of(server.system, person)?;
        let mut found = BTreeSet::new();
        for process in self.processes.iter().filter(|process| process.state == State::Runs) {
            match is_of(server.proc, process, person.account.user) {
                Read::Known(true) => _ = found.insert(Runs::Program(process.name.as_str().into())),
                Read::Known(false) | Read::NotThere => {}
                Read::NotKnown(_) => return Err(No::Runs),
            }
        }
        found.extend(self.jobs_of_root(person));
        found.extend(units.iter().filter(|unit| !unit.is_off()).map(|unit| Runs::Unit(unit.name.as_str().into())));
        found.extend(files(server.place, person)?);
        Ok(found)
    }
}

/// Its jobs, and whether its services start without a sign-in.
fn files(place: &Place, person: &Person) -> Result<BTreeSet<Runs>, No> {
    let mut found: BTreeSet<Runs> = jobs(place, person)?.iter().map(|job| Runs::Job((&*job.to_string_lossy()).into())).collect();
    if lingers(place, person)? == Lingers::Yes {
        found.insert(Runs::Lingers);
    }
    Ok(found)
}

/// The websites that azproxy serves as the account. The folders are read with the rights of the account, because it can put links into them.
fn websites(place: &Place, person: &Person) -> BTreeSet<Runs> {
    let user = person.account.user;
    let folders = [PathBuf::from(OF_THE_SERVER), Path::new(&person.home).join(OF_THE_ACCOUNT)].map(|folder| place.at(&folder));
    match as_account(person.account, move || websites_in(&folders, user)) {
        Read::Known(Ok(names)) => names.iter().map(|name| Runs::Website(name.as_str().into())).collect(),
        Read::Known(Err(_)) | Read::NotThere | Read::NotKnown(_) => BTreeSet::from([Runs::WebsitesNotRead]),
    }
}

/// The names of the websites in the folders of azproxy that belong to this user. Without such a folder it is an error: azproxy runs, and it keeps its
/// websites where nobody looked.
fn websites_in(folders: &[PathBuf], user: u32) -> io::Result<BTreeSet<String>> {
    let is_missing = |error: &io::Error| matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory);
    let (mut names, mut folders_with_sites) = (BTreeSet::new(), 0);
    for folder in folders {
        let entries = match fs::read_dir(folder) {
            Err(error) if is_missing(&error) => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with(AZPROXY) || fs::metadata(entry.path())?.uid() != user {
                continue;
            }
            let sites = match fs::read_dir(entry.path().join("sites")) {
                Err(error) if is_missing(&error) => continue,
                sites => sites?,
            };
            folders_with_sites += 1;
            for site in sites {
                names.insert(site?.file_name().to_string_lossy().into_owned());
                if names.len() > WEBSITES_MOST {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
            }
        }
    }
    if folders_with_sites == 0 { Err(io::ErrorKind::NotFound.into()) } else { Ok(names) }
}

/// The user of a line in a crontab of root: `*/5 * * * * deploy /srv/site/run`, or `@daily deploy /srv/site/run`.
fn user_of(line: &str) -> Option<&str> {
    let mut words = line.split_whitespace();
    let first = words.next().filter(|first| !first.starts_with('#'))?;
    if first.starts_with('@') { words.next() } else { words.nth(4) }
}

fn cron_of_root(place: &Place) -> Result<BTreeMap<String, BTreeSet<String>>, No> {
    let mut paths = vec![PathBuf::from(CRON_OF_ROOT)];
    match place.folder(Path::new(CRON_FOLDER_OF_ROOT)) {
        Read::Known(()) => {
            for entry in fs::read_dir(place.at(Path::new(CRON_FOLDER_OF_ROOT))).map_err(|_| No::Runs)? {
                paths.push(Path::new(CRON_FOLDER_OF_ROOT).join(entry.map_err(|_| No::Runs)?.file_name()));
            }
        }
        Read::NotThere => {}
        Read::NotKnown(_) => return Err(No::Runs),
    }
    let mut found = BTreeMap::new();
    for path in paths {
        match place.read(&path, FILE_MOST) {
            Read::Known(content) => {
                let users = String::from_utf8_lossy(&content.bytes).lines().filter_map(user_of).map(str::to_string).collect();
                found.insert(path.to_string_lossy().into_owned(), users);
            }
            Read::NotThere => {}
            Read::NotKnown(_) => return Err(No::Runs),
        }
    }
    Ok(found)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Lingers {
    Yes,
    No,
}

/// The file with which systemd marks such an account. It writes every sign that is no plain one as `\x` and two digits.
pub(super) fn linger_file(person: &Person) -> PathBuf {
    let mut name = String::new();
    for byte in person.login.as_str().bytes() {
        if (b' '..=b'~').contains(&byte) && byte != b'\\' {
            name.push(char::from(byte));
        } else {
            name.push_str(&format!("\\x{byte:02x}"));
        }
    }
    Path::new(LINGER).join(name)
}

pub(super) fn lingers(place: &Place, person: &Person) -> Result<Lingers, No> {
    match place.open(&linger_file(person)) {
        Read::Known(_) => Ok(Lingers::Yes),
        Read::NotThere => Ok(Lingers::No),
        Read::NotKnown(_) => Err(No::Runs),
    }
}

/// The crontab and the jobs of `at` of the account.
///
/// Others than root can write in these folders: the programs `crontab` and `at` do it for everybody. The folder itself stands in one that only root can
/// change, so its path leads where it should, and whoever writes in it can only take away or add files of his own.
pub(super) fn jobs(place: &Place, person: &Person) -> Result<Vec<PathBuf>, No> {
    let mut found = Vec::new();
    for folder in CRONTABS {
        let path = Path::new(folder).join(person.login.as_str());
        if is_folder(place, Path::new(folder))? == Folder::There && is_job(&place.at(&path), None)? == Job::Yes {
            found.push(path);
        }
    }
    for folder in JOBS {
        if is_folder(place, Path::new(folder))? == Folder::Missing {
            continue;
        }
        for entry in fs::read_dir(place.at(Path::new(folder))).map_err(|_| No::Runs)? {
            let path = Path::new(folder).join(entry.map_err(|_| No::Runs)?.file_name());
            if is_job(&place.at(&path), Some(person.account.user))? == Job::Yes {
                found.push(path);
            }
        }
    }
    Ok(found)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Folder {
    There,
    Missing,
}

fn is_folder(place: &Place, path: &Path) -> Result<Folder, No> {
    match place.folder(path.parent().ok_or(No::Runs)?) {
        Read::Known(()) => {}
        Read::NotThere => return Ok(Folder::Missing),
        Read::NotKnown(_) => return Err(No::Runs),
    }
    match fs::symlink_metadata(place.at(path)) {
        Ok(about) if about.is_dir() => Ok(Folder::There),
        // a link, which root does not follow here
        Ok(_) => Err(No::Runs),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Folder::Missing),
        Err(_) => Err(No::Runs),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Yes,
    No,
}

fn is_job(at: &Path, of: Option<u32>) -> Result<Job, No> {
    match fs::symlink_metadata(at) {
        Ok(about) if about.is_file() && of.is_none_or(|user| about.uid() == user) => Ok(Job::Yes),
        Ok(_) => Ok(Job::No),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Job::No),
        Err(_) => Err(No::Runs),
    }
}

/// How long systemd has to stop services. It ends one by force after 90 seconds.
pub(super) const TO_STOP: Duration = Duration::from_secs(150);

/// Ends the services and programs of the account, and keeps the services from starting with the server. What somebody started with `sudo` in a session of
/// the account ends too. Whether it worked is looked at afterwards
/// ([`All::left_of`]), so nothing is said here.
pub(super) fn stop(server: Server<'_>, person: &Person, units: &[Unit]) {
    let own = format!("user@{}.service", person.account.user);
    for unit in units.iter().filter(|unit| unit.starts == Starts::WithTheServer) {
        // drop: the look afterwards names a service that is still on
        let _ = server.system.ask("systemctl", &["disable", "--quiet", "--", &unit.name]);
    }
    let mut words = vec!["stop", "--quiet", "--"];
    words.extend(units.iter().map(|unit| unit.name.as_str()));
    words.push(&own);
    // drop: the look afterwards names what still runs
    let _ = server.system.run("systemctl", &words, "", TO_STOP);

    for signal in [Signal::End, Signal::Kill, Signal::Kill, Signal::Kill, Signal::Kill] {
        let Read::Known(processes) = all(server.proc) else { return };
        // drop: the look afterwards says it when a process could not be looked at
        let is_theirs = |process: &&Process| process.state == State::Runs && matches!(is_of(server.proc, process, person.account.user), Read::Known(true));
        let theirs: Vec<&Process> = processes.iter().filter(is_theirs).collect();
        if theirs.is_empty() {
            return;
        }
        for process in theirs {
            // drop: the next round, and then the look afterwards, finds one that is still there
            let _ = server.system.end(server.proc, process, signal);
        }
        server.system.wait(Duration::from_secs(1));
    }
}

#[cfg(test)]
#[path = "runs_test.rs"]
mod runs_test;
