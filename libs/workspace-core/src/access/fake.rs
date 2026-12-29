//! Systems in memory that really check who signs in, for the tests and the sample run. A place can be
//! off, can miss a change on one of its machines, and can come back with an old copy of itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, MutexGuard, PoisonError},
};

use crate::{
    access::{
        model::{Entry, Passwords, Place, Ref, RefKind, Seen},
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

#[derive(Clone, Debug, Default)]
struct System {
    doors: Vec<Door>,
    off: bool,
    /// Machines of the place that do not take a change now, each with the doors it still opens.
    behind: BTreeMap<String, Vec<Door>>,
    hours: Option<u64>,
    open_mode: Option<String>,
    passwords: bool,
    /// Raised by every lock: the mark of a mailbox.
    locks: u64,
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

    /// Adds a thing that opens `place` for whoever shows `shows`.
    pub fn door(&self, place: &Place, item: Ref, person: Option<&str>, shows: &str) {
        let door = Door { entry: Entry { item, person: person.map(str::to_string), made_at: None }, shows: shows.to_string() };
        self.all().entry(place.clone()).or_default().doors.push(door);
    }

    /// Makes a place known with nothing in it.
    pub fn place(&self, place: &Place) {
        self.all().entry(place.clone()).or_default();
    }

    /// Changes how a place is.
    pub fn set(&self, place: &Place, hours: Option<u64>, open_mode: Option<&str>, passwords: bool) {
        let mut all = self.all();
        let system = all.entry(place.clone()).or_default();
        system.hours = hours;
        system.open_mode = open_mode.map(str::to_string);
        system.passwords = passwords;
    }

    /// Switches a place off or on.
    pub fn switch(&self, place: &Place, on: bool) {
        self.all().entry(place.clone()).or_default().off = !on;
    }

    /// A machine of the place stops taking changes and keeps what it has, or catches up.
    pub fn behind(&self, place: &Place, machine: &str, is_behind: bool) {
        let mut all = self.all();
        let system = all.entry(place.clone()).or_default();
        if is_behind {
            let doors = system.doors.clone();
            system.behind.insert(machine.to_string(), doors);
        } else {
            system.behind.remove(machine);
        }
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

    /// Whether `shows` opens the place, on any of its machines. A place that is off opens for nobody.
    #[must_use]
    pub fn opens(&self, place: &Place, shows: &str) -> bool {
        self.all().get(place).is_some_and(|s| !s.off && s.doors.iter().chain(s.behind.values().flatten()).any(|d| d.shows == shows))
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

impl AccessSystems for FakeSystems {
    fn look(&self, place: &Place) -> Result<Seen, Off> {
        let all = self.all();
        let system = all.get(place).filter(|s| !s.off).ok_or_else(off)?;
        let mut entries: Vec<Entry> = Vec::new();
        for door in &system.doors {
            if !entries.iter().any(|e| e.item.same(&door.entry.item)) {
                entries.push(door.entry.clone());
            }
        }
        Ok(Seen { entries, cut: false, hours: system.hours, open_mode: system.open_mode.clone(), passwords: if system.passwords { Passwords::Taken } else { Passwords::KeysOnly }, partial: false, outside: Vec::new(), ..Seen::default() })
    }

    fn take(&self, take: &Take) -> Result<Taken, Off> {
        self.called("take", &take.place);
        let mut all = self.all();
        let system = all.get_mut(&take.place).filter(|s| !s.off).ok_or_else(off)?;
        let theirs = |door: &Door| {
            take.items.iter().any(|i| i.same(&door.entry.item)) || (take.whole && door.entry.person.as_deref().is_some_and(|p| take.person.is(p)))
        };
        let gone: BTreeSet<Ref> = system.doors.iter().filter(|d| theirs(d)).map(|d| d.entry.item.clone()).chain(take.items.iter().cloned()).collect();
        let mailbox = gone.iter().any(|i| i.kind == RefKind::Mailbox);
        let mut marks = Vec::new();
        if mailbox {
            system.locks += 1;
            let label = format!("lock-{}", system.locks);
            // a mailbox stays, with a password that nobody knows
            for door in system.doors.iter_mut().filter(|d| d.entry.item.kind == RefKind::Mailbox && theirs(d)) {
                door.shows = format!("known to nobody {label}");
                door.entry.item.label.clone_from(&label);
            }
            marks = gone.iter().filter(|i| i.kind == RefKind::Mailbox).map(|i| (i.id.clone(), label.clone())).collect();
        }
        system.doors.retain(|d| d.entry.item.kind == RefKind::Mailbox || !theirs(d));
        Ok(Taken { gone: gone.into_iter().collect(), left: Vec::new(), missed: system.behind.keys().cloned().collect(), open: None, marks, ..Taken::default() })
    }

    fn limit_hours(&self, place: &Place, hours: u64) -> Result<Vec<String>, Off> {
        self.called("hours", place);
        let mut all = self.all();
        let system = all.get_mut(place).filter(|s| !s.off).ok_or_else(off)?;
        system.hours = Some(system.hours.map_or(hours, |h| h.min(hours)));
        Ok(system.behind.keys().cloned().collect())
    }
}

#[cfg(test)]
#[path = "fake_test.rs"]
mod fake_test;
