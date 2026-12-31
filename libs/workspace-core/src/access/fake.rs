//! Systems in memory that really check who signs in, for the tests and the sample run. A place can be
//! off, can miss a change on one of its machines, and can come back with an old copy of itself.

use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{
    access::{
        model::{Account, AccountUse, Aside, Entry, Names, Place, Ref, RefKind, Refs, Seen, Session, SessionBy, Sessions, Stops},
        seam::{AccessSystems, Off, Take, Taken},
    },
    words::Words,
};

/// One thing that lets somebody in, and what they show to get in (a password, a key, a token).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Door {
    entry: Entry,
    shows: String,
}

/// An account of a server.
#[derive(Clone, Debug)]
struct Login {
    usage: AccountUse,
    /// The fingerprints that sign in as this account. `None`: every key of the server does.
    keys: Option<Vec<String>>,
    /// The fingerprints that were taken out of it.
    had: Vec<String>,
    programs: Vec<String>,
    /// What ran before all programs of the account were ended.
    stopped: Vec<String>,
    /// A key that a program of the account writes into its file again, and what somebody shows who has it.
    writes: Option<Door>,
}

impl Default for Login {
    fn default() -> Login {
        Login { usage: AccountUse::Shared, keys: None, had: Vec::new(), programs: Vec::new(), stopped: Vec::new(), writes: None }
    }
}

#[derive(Clone, Debug, Default)]
struct System {
    doors: Vec<Door>,
    off: bool,
    /// Machines of the place that do not take a change now, each with the doors it still opens.
    behind: BTreeMap<String, Vec<Door>>,
    hours: Option<u64>,
    open_mode: Option<String>,
    passwords: bool,
    /// Raised by every lock and every new administrator's password.
    made: u64,
    accounts: BTreeMap<String, Login>,
    /// The open SSH sessions, and what shows that somebody sits in one.
    sessions: Vec<(Session, String)>,
    /// The server cannot say which sessions there are.
    hides_sessions: bool,
}

impl System {
    fn is_there(&self, item: &Ref) -> bool {
        let runs = |(name, login): (&String, &Login)| starts(name, login).iter().any(|one| one.same(item));
        self.doors.iter().any(|door| door.entry.item.same(item)) || self.accounts.iter().any(runs)
    }

    /// The fingerprints that sign in as an account.
    fn keys_of(&self, login: &Login) -> Vec<String> {
        let here = || self.doors.iter().filter(|door| door.entry.item.kind == RefKind::SshKey).map(|door| door.entry.item.id.clone());
        match &login.keys {
            None => here().collect(),
            Some(keys) => here().filter(|key| keys.contains(key)).collect(),
        }
    }

    /// Ends the programs of an account. They can start again.
    fn end(&mut self, account: &str) -> Option<Aside> {
        let login = self.accounts.get_mut(account)?;
        // whatever wrote the key back was one of them
        login.writes = None;
        let programs = std::mem::take(&mut login.programs);
        login.stopped.extend(programs);
        self.sessions.retain(|(session, _)| session.account != account);
        let login = self.accounts.get(account)?;
        Some(Aside { account: account.to_string(), programs: Names::Of(login.stopped.clone()) })
    }
}

/// The stand-in.
#[derive(Debug, Default)]
pub struct FakeSystems {
    places: Mutex<BTreeMap<Place, System>>,
    /// Every call, for the order of the work.
    calls: Mutex<Vec<String>>,
}

fn off() -> Off {
    Off::unreachable(Words::new("azworkspace-ssh-unreachable").arg("host", "192.0.2.1"))
}

impl FakeSystems {
    #[must_use]
    pub fn new() -> FakeSystems {
        FakeSystems::default()
    }

    fn all(&self) -> MutexGuard<'_, BTreeMap<Place, System>> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes a place, which is made when there is none.
    fn change<T>(&self, place: &Place, how: impl FnOnce(&mut System) -> T) -> T {
        how(self.all().entry(place.clone()).or_default())
    }

    /// Adds a thing that opens `place` for whoever shows `shows`.
    pub fn door(&self, place: &Place, item: Ref, person: Option<&str>, shows: &str) {
        self.entry(place, Entry { person: person.map(str::to_string), ..Entry::of(item) }, shows);
    }

    /// [`Self::door`], with everything that the place says about it.
    pub fn entry(&self, place: &Place, entry: Entry, shows: &str) {
        let door = Door { entry, shows: shows.to_string() };
        self.change(place, |system| system.doors.push(door));
    }

    /// Somebody at the system takes a thing away by hand.
    pub fn close(&self, place: &Place, item: &Ref) {
        self.change(place, |system| system.doors.retain(|door| !door.entry.item.same(item)));
    }

    /// Makes a place known with nothing in it.
    pub fn place(&self, place: &Place) {
        self.change(place, |_| ());
    }

    /// A program runs for an account of a server. Every key of the server signs in as this account.
    pub fn program(&self, place: &Place, account: &str, name: &str) {
        self.change(place, |system| system.accounts.entry(account.to_string()).or_default().programs.push(name.to_string()));
    }

    /// Only these keys sign in as the account.
    pub fn account(&self, place: &Place, account: &str, usage: AccountUse, keys: &[&str]) {
        self.change(place, |system| {
            let login = system.accounts.entry(account.to_string()).or_default();
            (login.usage, login.keys) = (usage, Some(keys.iter().map(|key| (*key).to_string()).collect()));
        });
    }

    /// A program of the account writes the key into its file again, each time that it is taken out.
    pub fn writes_back(&self, place: &Place, account: &str, item: Ref, shows: &str) {
        let door = Door { entry: Entry::of(item), shows: shows.to_string() };
        self.change(place, |system| system.accounts.entry(account.to_string()).or_default().writes = Some(door));
    }

    /// Somebody signed in at a server and stays there. Whoever is in it shows `shows`.
    pub fn session(&self, place: &Place, account: &str, name: &str, by: SessionBy, shows: &str) {
        let session = Session { item: Ref::new(RefKind::Session, format!("{account}/{name}"), account), account: account.to_string(), by };
        self.change(place, |system| {
            system.accounts.entry(account.to_string()).or_default();
            system.sessions.push((session, shows.to_string()));
        });
    }

    /// The server says which sessions there are, or that it does not know.
    pub fn hide_sessions(&self, place: &Place, hides: bool) {
        self.change(place, |system| system.hides_sessions = hides);
    }

    /// What runs for an account of a server.
    #[must_use]
    pub fn programs(&self, place: &Place, account: &str) -> Vec<String> {
        self.all().get(place).and_then(|system| system.accounts.get(account)).map(|login| login.programs.clone()).unwrap_or_default()
    }

    /// Changes how a place is.
    pub fn set(&self, place: &Place, hours: Option<u64>, open_mode: Option<&str>, passwords: bool) {
        self.change(place, |system| {
            system.hours = hours;
            system.open_mode = open_mode.map(str::to_string);
            system.passwords = passwords;
        });
    }

    /// Switches a place off or on.
    pub fn switch(&self, place: &Place, on: bool) {
        self.change(place, |system| system.off = !on);
    }

    /// A machine of the place stops taking changes and keeps what it has, or catches up.
    pub fn behind(&self, place: &Place, machine: &str, is_behind: bool) {
        self.change(place, |system| {
            if is_behind {
                let doors = system.doors.clone();
                system.behind.insert(machine.to_string(), doors);
            } else {
                system.behind.remove(machine);
            }
        });
    }

    /// What the place is now, to bring back later.
    #[must_use]
    pub fn copy(&self, place: &Place) -> OldCopy {
        OldCopy(self.all().get(place).cloned().unwrap_or_default())
    }

    /// The place comes back from an old copy.
    pub fn bring_back(&self, place: &Place, copy: OldCopy) {
        self.all().insert(place.clone(), copy.0);
    }

    /// Whether `shows` opens the place, on any of its machines, or somebody who shows it is in it. A place that is off opens for nobody.
    #[must_use]
    pub fn opens(&self, place: &Place, shows: &str) -> bool {
        let all = self.all();
        let Some(system) = all.get(place).filter(|system| !system.off) else { return false };
        system.doors.iter().chain(system.behind.values().flatten()).any(|door| door.shows == shows) || system.sessions.iter().any(|(_, sits)| sits == shows)
    }

    /// What was asked, in order: `take <place>`.
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn called(&self, what: &str, place: &Place) {
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).push(format!("{what} {}", place.label()));
    }
}

/// An old copy of a place.
#[derive(Clone, Debug)]
pub struct OldCopy(System);

/// What runs in an account.
fn starts(account: &str, login: &Login) -> Vec<Ref> {
    login.programs.iter().map(|program| Ref::new(RefKind::Starts, format!("{account}/unit/{program}"), program.as_str())).collect()
}

/// What the list of a server says about its accounts.
fn accounts(system: &System) -> Vec<Account> {
    let of = |names: &[String]| Names::Of(names.to_vec());
    let account = |(name, login): (&String, &Login)| Account {
        name: name.clone(),
        usage: login.usage,
        keys: system.keys_of(login),
        had: login.had.clone(),
        stops: Stops { services: of(&login.programs), jobs: of(&[]), root_jobs: of(&[]), sites: of(&[]) },
        starts: Refs::Of(starts(name, login)),
    };
    system.accounts.iter().map(account).collect()
}

impl AccessSystems for FakeSystems {
    fn look(&self, place: &Place) -> Result<Seen, Off> {
        let all = self.all();
        let system = all.get(place).filter(|system| !system.off).ok_or_else(off)?;
        let mut entries: Vec<Entry> = Vec::new();
        for door in &system.doors {
            if !entries.iter().any(|entry| entry.item.same(&door.entry.item)) {
                entries.push(door.entry.clone());
            }
        }
        let is_server = matches!(place, Place::Shell { .. });
        if is_server && system.passwords {
            entries.push(Entry::of(Ref::new(RefKind::PasswordSignIn, "", "")));
        }
        let sessions = match system.hides_sessions {
            _ if !is_server => Sessions::NotAsked,
            true => Sessions::NotKnown,
            false => Sessions::Of(system.sessions.iter().map(|(session, _)| session.clone()).collect()),
        };
        Ok(Seen {
            entries,
            own: Vec::new(),
            part: Seen::missed(system.behind.keys().cloned().collect()).into_iter().collect(),
            hours: system.hours,
            open_mode: system.open_mode.clone(),
            accounts: accounts(system),
            sessions,
        })
    }

    fn take(&self, take: &Take) -> Result<Taken, Off> {
        self.called("take", &take.place);
        let mut all = self.all();
        let system = all.get_mut(&take.place).filter(|system| !system.off).ok_or_else(off)?;
        let mut taken = Taken::default();
        for account in &take.accounts {
            taken.kept.extend(system.end(account).filter(|aside| aside.programs != Names::Of(Vec::new())));
        }
        for item in &take.items {
            match item.kind {
                // a mailbox stays, with a password that nobody knows, and whatever else opens it ends
                RefKind::Mailbox => {
                    system.made += 1;
                    let mark = format!("lock-{}", system.made);
                    for door in system.doors.iter_mut().filter(|door| door.entry.item.same(item)) {
                        door.shows = format!("known to nobody {mark}");
                        door.entry.item.label.clone_from(&mark);
                    }
                    let opens_it = |door: &Door| !matches!(door.entry.item.kind, RefKind::Mailbox | RefKind::MailRights) && door.entry.person.as_deref().is_some_and(|address| address.eq_ignore_ascii_case(&item.id));
                    system.doors.retain(|door| !opens_it(door));
                    taken.marks.push((item.id.clone(), mark));
                }
                RefKind::AdminPassword => {
                    system.made += 1;
                    let id = format!("{:016}", system.made);
                    for door in system.doors.iter_mut().filter(|door| door.entry.item.same(item)) {
                        door.shows = format!("known to nobody {id}");
                        door.entry.item.id.clone_from(&id);
                    }
                }
                RefKind::Session => system.sessions.retain(|(session, _)| !session.item.same(item)),
                RefKind::SshKey => {
                    let signs_in = |system: &System, login: &Login| system.keys_of(login).contains(&item.id);
                    let opened: Vec<String> = system.accounts.iter().filter(|(_, login)| signs_in(system, login)).map(|(name, _)| name.clone()).collect();
                    system.doors.retain(|door| !door.entry.item.same(item));
                    system.sessions.retain(|(session, _)| !opened.contains(&session.account));
                    for (name, login) in system.accounts.iter_mut().filter(|(name, _)| opened.contains(name)) {
                        login.had.push(item.id.clone());
                        if let Some(door) = login.writes.as_ref().filter(|door| door.entry.item.same(item)) {
                            system.doors.push(door.clone());
                            taken.back.push(Account { name: name.clone(), usage: login.usage, keys: vec![item.id.clone()], had: Vec::new(), stops: Stops::default(), starts: Refs::NotKnown });
                        }
                    }
                }
                _ => system.doors.retain(|door| !door.entry.item.same(item)),
            }
            let is_left = item.kind != RefKind::Mailbox && system.is_there(item);
            if is_left { taken.left.push(item.clone()) } else { taken.gone.push(item.clone()) }
        }
        Ok(taken)
    }

    fn limit_hours(&self, place: &Place, hours: u64) -> Result<Vec<String>, Off> {
        self.called("hours", place);
        let mut all = self.all();
        let system = all.get_mut(place).filter(|system| !system.off).ok_or_else(off)?;
        system.hours = Some(system.hours.map_or(hours, |h| h.min(hours)));
        Ok(system.behind.keys().cloned().collect())
    }

    fn start_again(&self, server: &str, account: &str) -> Result<Vec<String>, Off> {
        let place = Place::Shell { server: server.to_string() };
        self.called("start", &place);
        let mut all = self.all();
        let system = all.get_mut(&place).filter(|system| !system.off).ok_or_else(off)?;
        if let Some(login) = system.accounts.get_mut(account) {
            let programs = std::mem::take(&mut login.stopped);
            login.programs.extend(programs);
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
#[path = "fake_test.rs"]
mod fake_test;
