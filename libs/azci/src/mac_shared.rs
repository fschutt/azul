//! Shared memory, message queues and semaphores that a job on a Mac makes and leaves.
//!
//! The system has 32 places for all its users together, and what a job leaves there stays until the Mac starts again. The list of calls in the profile
//! refuses a job to make one. The rule of the sandbox for shared memory alone does not: with it a job made a segment and could then neither read nor remove
//! it (macOS 15.5). In case that a later list opens the call, azci ends a job that has more than [`MOST`], and takes them away after it.
//!
//! A job with a user of its own is known by that user. Without one there is only the number of the program that made it: azci removes what a program of the
//! job made that it has seen, and names every other new one and leaves it, for it can be of the person. Semaphores have no such number.

use std::{collections::BTreeSet, ffi::OsString, process::{Command, Stdio}};

use crate::{
    mac_box::{Process, State, User},
    mac_user,
};

/// The most that a job may have at a time.
pub const MOST: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Memory,
    Queue,
    Semaphores,
}

impl Kind {
    /// The option of `ipcrm`.
    fn option(self) -> &'static str {
        match self {
            Kind::Memory => "-m",
            Kind::Queue => "-q",
            Kind::Semaphores => "-s",
        }
    }

    fn words(self) -> &'static str {
        match self {
            Kind::Memory => "shared memory",
            Kind::Queue => "message queue",
            Kind::Semaphores => "set of semaphores",
        }
    }
}

/// One line of `ipcs -c -p`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub kind: Kind,
    id: String,
    owner: String,
    creator: String,
    /// The number of the program that made it. Only shared memory has one.
    maker: Option<u32>,
}

/// Reads `ipcs -c -p`. A line of a known kind that cannot be read is an error.
pub fn listed(text: &str) -> Result<Vec<Place>, String> {
    let one = |line: &str| -> Option<Place> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let kind = match *words.first()? {
            "m" => Kind::Memory,
            "q" => Kind::Queue,
            "s" => Kind::Semaphores,
            _ => return None,
        };
        let [_, id, _key, _mode, owner, _group, creator, _creators_group, rest @ ..] = words.as_slice() else { return None };
        id.parse::<u32>().ok()?;
        let maker = match kind {
            Kind::Memory => Some(rest.first()?.parse().ok()?),
            // these numbers are those of the last use
            Kind::Queue | Kind::Semaphores => None,
        };
        Some(Place { kind, id: id.to_string(), owner: owner.to_string(), creator: creator.to_string(), maker })
    };
    let lines = text.lines().filter(|line| ["m ", "q ", "s "].iter().any(|kind| line.starts_with(kind)));
    lines.map(|line| one(line).ok_or_else(|| format!("ipcs said {line:?}"))).collect()
}

fn there() -> Result<Vec<Place>, String> {
    let said = Command::new("/usr/bin/ipcs").args(["-c", "-p"]).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("ipcs: {e}"))?;
    if said.status.success() { listed(&String::from_utf8_lossy(&said.stdout)) } else { Err("ipcs failed".to_string()) }
}

/// Whose one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    Job,
    /// It was there before the job, or belongs to another user.
    Others,
    /// It is new, but it may belong to another program: it cannot be told whether the job made it.
    NotKnown,
}

/// What was there before a job, and which programs of it were seen.
pub struct Shared {
    before: BTreeSet<Place>,
    seen: BTreeSet<u32>,
    me: String,
}

impl Shared {
    pub fn begin() -> Result<Shared, String> {
        let me = Command::new("/usr/bin/id").arg("-un").stdin(Stdio::null()).output().map_err(|e| format!("id: {e}"))?;
        Ok(Shared { before: there()?.into_iter().collect(), seen: BTreeSet::new(), me: String::from_utf8_lossy(&me.stdout).trim().to_string() })
    }

    pub fn saw(&mut self, pid: u32) {
        self.seen.insert(pid);
    }

    fn whose(&self, place: &Place, user: &User) -> Whose {
        match user {
            User::Separate(_) if place.creator == mac_user::NAME => Whose::Job,
            User::Separate(_) => Whose::Others,
            // its maker made it, so it counts, also when it was given to another user since
            User::Person { .. } if place.creator != self.me || self.before.contains(place) => Whose::Others,
            User::Person { .. } if place.maker.is_some_and(|maker| self.seen.contains(&maker)) => Whose::Job,
            User::Person { .. } => Whose::NotKnown,
        }
    }

    /// How many the job has now, as far as azci knows its programs.
    pub fn has(&self, user: &User) -> Result<usize, String> {
        Ok(there()?.iter().filter(|place| self.whose(place, user) == Whose::Job).count())
    }

    /// Takes away what the job made, when all its programs have ended. What stays, in sentences. `lives`: the processes of this Mac now.
    pub fn removed(&self, user: &User, lives: &[Process]) -> Result<Vec<String>, String> {
        let mut told = Vec::new();
        for place in there()? {
            match self.sorted(&place, user, lives) {
                Whose::Others => {}
                Whose::Job => {
                    if !remove(&place, user)? {
                        told.push(format!("{} {} of the job cannot be removed", place.kind.words(), place.id));
                    }
                }
                Whose::NotKnown => told.push(format!("{} {} was made while the job ran, and azci does not know by whom: it is left alone", place.kind.words(), place.id)),
            }
        }
        Ok(told)
    }

    /// Like [`Shared::whose`], after the end of the job: a program that lives now under the number of the maker is none of the job.
    fn sorted(&self, place: &Place, user: &User, lives: &[Process]) -> Whose {
        match (self.whose(place, user), user) {
            (Whose::Job, User::Person { .. }) if lives.iter().any(|one| Some(one.pid) == place.maker && one.state == State::Lives) => Whose::NotKnown,
            (whose, User::Person { .. } | User::Separate(_)) => whose,
        }
    }
}

/// Removes all that the job user has, before a job starts. Never one of a person.
pub fn swept(user: &User) -> Result<(), String> {
    match user {
        User::Person { .. } => return Ok(()),
        User::Separate(_) => {}
    }
    for place in there()?.iter().filter(|place| place.creator == mac_user::NAME) {
        if !remove(place, user)? {
            return Err(format!("{} {} of an earlier job cannot be removed", place.kind.words(), place.id));
        }
    }
    Ok(())
}

/// As the user of the job, who may remove only its own.
fn remove(place: &Place, user: &User) -> Result<bool, String> {
    let words: Vec<OsString> = user.words().into_iter().chain(["/usr/bin/ipcrm", place.kind.option(), &place.id].map(Into::into)).collect();
    crate::mac_box::quiet(&words)
}

#[cfg(test)]
#[path = "mac_shared_test.rs"]
mod tests;
