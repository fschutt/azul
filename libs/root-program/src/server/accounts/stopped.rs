//! What an account had running when it was ended, so that it can start again.
//!
//! ```text
//! /var/lib/azlin-root/ended/1001-3f0c5a7be1d29846.json    { "login": "clara", "units": [ site.service, was on ], "lingers": "yes", "files": [ crontab ] }
//! /var/lib/azlin-root/ended/1001-3f0c5a7be1d29846-0       her crontab, as it was
//! ```
//!
//! The name has the number of the account and the start of the digest of its login. When the account is deleted, a new one often gets the same number, and
//! it has nothing to do with the old list.
//!
//! It is written before anything is stopped. When the server loses its power in the middle, the list has more than was stopped, and never less.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use azlin_known::Read;
use azlin_orders::{
    server::{Content, Place},
    Digest,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    runs::{jobs, linger_file, lingers, units, Active, Lingers, Starts, Unit},
    Person, Server,
};
use crate::accounts::{Login, No, Runs};

const FILE_MOST: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stopped {
    login: Login,
    units: Vec<Unit>,
    lingers: Lingers,
    files: Vec<Aside>,
}

/// A crontab or a job that was put aside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Aside {
    was: PathBuf,
    is: PathBuf,
}

/// The list of one account, and where it is.
pub(super) struct List<'a> {
    place: &'a Place,
    /// The path without an ending. The files that were put aside stand beside the list and have a number after it.
    stem: PathBuf,
    file: PathBuf,
    stopped: Stopped,
}

impl<'a> List<'a> {
    fn paths(home: &Path, person: &Person) -> (PathBuf, PathBuf) {
        let login = Digest::of(person.login.as_str().as_bytes()).to_string();
        let stem = home.join("ended").join(format!("{}-{}", person.account.user, &login[..16]));
        let file = stem.with_extension("json");
        (stem, file)
    }

    fn load(place: &Place, file: &Path, person: &Person) -> Read<Result<Stopped, No>> {
        place.read(file, FILE_MOST).map(|content| match serde_json::from_slice::<Stopped>(&content.bytes) {
            Ok(stopped) if stopped.login == person.login => Ok(stopped),
            // one that nobody can read, or that somebody changed by hand
            Ok(_) | Err(_) => Err(No::NotRecorded),
        })
    }

    /// Writes down what the account has now, on top of what an earlier order stopped. `home` is the folder of this program.
    pub(super) fn begin(server: Server<'a>, home: &Path, person: &Person, units: &[Unit]) -> Result<List<'a>, No> {
        let place = server.place;
        let (stem, file) = List::paths(home, person);
        place.make_folder(&home.join("ended"), 0o700).map_err(|_| No::NotRecorded)?;
        let mut stopped = match List::load(place, &file, person) {
            Read::Known(stopped) => stopped?,
            Read::NotThere => Stopped { login: person.login.clone(), units: Vec::new(), lingers: Lingers::No, files: Vec::new() },
            Read::NotKnown(_) => return Err(No::NotRecorded),
        };
        // one that an earlier order stopped is off by now, and the list has it as it was before
        for unit in units.iter().filter(|unit| !unit.is_off()) {
            match stopped.units.iter_mut().find(|before| before.name == unit.name) {
                Some(before) => {
                    before.starts = if unit.starts == Starts::WithTheServer { unit.starts } else { before.starts };
                    before.active = if unit.active == Active::Yes { unit.active } else { before.active };
                }
                None => stopped.units.push(unit.clone()),
            }
        }
        if lingers(place, person)? == Lingers::Yes {
            stopped.lingers = Lingers::Yes;
        }
        let list = List { place, stem, file, stopped };
        list.save()?;
        Ok(list)
    }

    /// What [`bring_back`] starts again.
    pub(super) fn stopped(&self) -> BTreeSet<Runs> {
        let Stopped { login: _, units, lingers, files } = &self.stopped;
        let lingers = match lingers {
            Lingers::Yes => Some(Runs::Lingers),
            Lingers::No => None,
        };
        let files = files.iter().map(|aside| Runs::Job((&*aside.was.to_string_lossy()).into()));
        units.iter().map(|unit| Runs::Unit(unit.name.as_str().into())).chain(files).chain(lingers).collect()
    }

    fn save(&self) -> Result<(), No> {
        let bytes = serde_json::to_vec(&self.stopped).map_err(|_| No::NotRecorded)?;
        self.place.put(&self.file, &Content { bytes: Zeroizing::new(bytes), mode: 0o600 }).map_err(|_| No::NotRecorded)
    }

    /// Takes the mark away with which the services of the account start without a sign-in, and puts its crontab and its jobs aside. What stays is in the
    /// look afterwards.
    pub(super) fn put_aside(&mut self, person: &Person) {
        // drop: the look afterwards names it
        let _ = self.place.remove(&linger_file(person));
        let Ok(jobs) = jobs(self.place, person) else { return };
        for was in jobs {
            let mut names = (0..=self.stopped.files.len()).map(|number| PathBuf::from(format!("{}-{number}", self.stem.display())));
            let Some(is) = names.find(|name| self.stopped.files.iter().all(|aside| aside.is != *name)) else { return };
            self.stopped.files.push(Aside { was: was.clone(), is: is.clone() });
            // a file that no list names would be lost
            if self.save().is_err() || fs::rename(self.place.at(&was), self.place.at(&is)).is_err() {
                self.stopped.files.pop();
            }
        }
    }
}

/// Starts again what was stopped, and answers with what did not start. The list keeps that part, for another try.
pub(super) fn bring_back(server: Server<'_>, home: &Path, person: &Person) -> Result<BTreeSet<Runs>, No> {
    let place = server.place;
    let (stem, file) = List::paths(home, person);
    let mut stopped = match List::load(place, &file, person) {
        Read::Known(stopped) => stopped?,
        Read::NotThere => return Err(No::NothingStopped),
        Read::NotKnown(_) => return Err(No::NotRecorded),
    };
    let mut stays_away = BTreeSet::new();
    stopped.files.retain(|aside| {
        let is_back = put_back(place, aside);
        if is_back == IsBack::No {
            stays_away.insert(Runs::Job((&*aside.was.to_string_lossy()).into()));
        }
        is_back == IsBack::No
    });
    if stopped.lingers == Lingers::Yes {
        match place.put(&linger_file(person), &Content { bytes: Zeroizing::new(Vec::new()), mode: 0o644 }) {
            Ok(()) => stopped.lingers = Lingers::No,
            Err(_) => _ = stays_away.insert(Runs::Lingers),
        }
    }
    for unit in &stopped.units {
        let mut words = match (unit.starts, unit.active) {
            (Starts::WithTheServer, Active::Yes) => vec!["enable", "--now"],
            (Starts::WithTheServer, Active::No) => vec!["enable"],
            (Starts::No, Active::Yes) => vec!["start"],
            (Starts::No, Active::No) => continue,
        };
        words.extend(["--quiet", "--", unit.name.as_str()]);
        // drop: the look below says whether it did
        let _ = server.system.ask("systemctl", &words);
    }
    let names: Vec<&str> = stopped.units.iter().map(|unit| unit.name.as_str()).collect();
    // not known counts as not started: the person looks at it then
    let now = units(server.system, &names).unwrap_or_default();
    let is_as_before = |unit: &Unit| {
        let now = now.iter().find(|now| now.name == unit.name);
        now.is_some_and(|now| (unit.starts == Starts::No || now.starts == unit.starts) && (unit.active == Active::No || now.active == unit.active))
    };
    let left: Vec<Unit> = stopped.units.iter().filter(|unit| !is_as_before(unit)).cloned().collect();
    stays_away.extend(left.iter().map(|unit| Runs::Unit(unit.name.as_str().into())));
    stopped.units = left;
    if stays_away.is_empty() {
        place.remove(&file).map_err(|_| No::NotRecorded)?;
    } else {
        List { place, stem, file, stopped }.save()?;
    }
    Ok(stays_away)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IsBack {
    Yes,
    No,
}

/// A file that the account has made in the meantime stays, and the old one stays aside.
fn put_back(place: &Place, aside: &Aside) -> IsBack {
    let (is, was) = (place.at(&aside.is), place.at(&aside.was));
    match (fs::symlink_metadata(&is), fs::symlink_metadata(&was)) {
        // the list was written, and the file was not moved any more. Or it was moved back, and the list stayed
        (Err(gone), _) if gone.kind() == io::ErrorKind::NotFound => IsBack::Yes,
        (Ok(_), Err(free)) if free.kind() == io::ErrorKind::NotFound => match fs::rename(&is, &was) {
            Ok(()) => IsBack::Yes,
            Err(_) => IsBack::No,
        },
        (Ok(_) | Err(_), _) => IsBack::No,
    }
}

#[cfg(test)]
#[path = "stopped_test.rs"]
mod stopped_test;
