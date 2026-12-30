//! Which keys an order took out of which account, and which sessions of it should have ended by that.
//!
//! ```text
//! /var/lib/azlin-root/taken.json    { "boot": "...", "accounts": [ { "login": "deploy", "user": 1001, "keys": [ "SHA256:..." ], "old": "none" } ] }
//! ```
//!
//! It is written before the first key file changes. When the server does not get to the end of the order, or its answer is lost, the key is in no file any
//! more, and only this list says of which account the sessions have to end. Until an order wrote down which ones are left, all of them count.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use azlin_known::Read;
use azlin_orders::server::{Boot, Content, Place};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    sessions::{self, Id, Own, Session},
    Person, Server,
};
use crate::accounts::{KeyPrint, Login, No, OldSession};

const FILE_MOST: u64 = 4 << 20;
/// More accounts than a server of a team ever has, and more keys than go out of one in years. The oldest ones go then.
const ACCOUNTS_MOST: usize = 1000;
const KEYS_MOST: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    /// No session outlives a start of the server.
    boot: Boot,
    accounts: Vec<One>,
}

/// An account is known by its login and its number: a new one often gets the number of one that was deleted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct One {
    login: Login,
    user: u32,
    keys: Vec<KeyPrint>,
    old: Old,
}

/// Which of its sessions should have ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Old {
    None,
    /// The order did not come to its end: every one, whenever it began.
    All,
    These(BTreeSet<Id>),
}

impl One {
    fn is_of(&self, person: &Person) -> bool {
        self.login == person.login && self.user == person.account.user
    }

    fn is_old(&self, session: &Session) -> bool {
        match &self.old {
            Old::None => false,
            Old::All => true,
            Old::These(ids) => ids.contains(&session.id),
        }
    }
}

pub(super) struct Taken<'a> {
    place: &'a Place,
    file: PathBuf,
    list: List,
}

impl<'a> Taken<'a> {
    /// `home` is the folder of this program.
    ///
    /// # Errors
    ///
    /// [`No::NotRecorded`]: the list cannot be read, or somebody changed it by hand.
    pub(super) fn load(place: &'a Place, home: &Path, boot: Read<Boot>) -> Result<Taken<'a>, No> {
        let Read::Known(boot) = boot else { return Err(No::NotRecorded) };
        let file = home.join("taken.json");
        let mut list = match place.read(&file, FILE_MOST) {
            Read::Known(content) => serde_json::from_slice::<List>(&content.bytes).map_err(|_| No::NotRecorded)?,
            Read::NotThere => List { boot: boot.clone(), accounts: Vec::new() },
            Read::NotKnown(_) => return Err(No::NotRecorded),
        };
        if list.boot != boot {
            list.accounts.iter_mut().for_each(|one| one.old = Old::None);
            list.boot = boot;
        }
        Ok(Taken { place, file, list })
    }

    fn one(&self, person: &Person) -> Option<&One> {
        self.list.accounts.iter().find(|one| one.is_of(person))
    }

    /// The keys that went out of the files of this account.
    pub(super) fn keys_of(&self, person: &Person) -> BTreeSet<KeyPrint> {
        self.one(person).map(|one| one.keys.iter().cloned().collect()).unwrap_or_default()
    }

    /// The sessions that should have ended.
    pub(super) fn old(&self, server: Server<'_>, people: &[Person], own: CameBy) -> Read<Vec<OldSession>> {
        let accounts: Vec<&Person> = people.iter().filter(|person| self.one(person).is_some_and(|one| one.old != Old::None)).collect();
        if accounts.is_empty() {
            return Read::Known(Vec::new());
        }
        let Ok(own) = Own::find(server, own) else { return Read::NotKnown(azlin_known::Why::NoAnswer) };
        sessions::of(server, people, &accounts, &own).map(|found| {
            let shown = |session: &Session| {
                let one = self.list.accounts.iter().find(|one| one.login == session.login && one.is_old(session))?;
                Some(session.shown(&self.list.boot, one.keys.iter().cloned().collect()))
            };
            found.iter().filter_map(shown).collect()
        })
    }

    /// Whether an earlier order should have ended this session.
    pub(super) fn is_old(&self, session: &Session) -> bool {
        self.list.accounts.iter().any(|one| one.login == session.login && one.is_old(session))
    }

    /// These keys go out of these accounts now, or with no key only their sessions end. From here on all their sessions count as old.
    ///
    /// # Errors
    ///
    /// [`No::NotRecorded`]: the list cannot be written.
    pub(super) fn begin(&mut self, accounts: &[&Person], keys: &BTreeSet<KeyPrint>) -> Result<(), No> {
        for person in accounts {
            let mut one = match self.list.accounts.iter().position(|one| one.is_of(person)) {
                Some(at) => self.list.accounts.remove(at),
                None => One { login: person.login.clone(), user: person.account.user, keys: Vec::new(), old: Old::None },
            };
            one.keys.retain(|key| !keys.contains(key));
            one.keys.extend(keys.iter().cloned());
            one.keys.drain(..one.keys.len().saturating_sub(KEYS_MOST));
            one.old = Old::All;
            // the last one is the newest
            self.list.accounts.push(one);
        }
        while self.list.accounts.len() > ACCOUNTS_MOST {
            // one that still has a session to end is not forgotten
            let Some(at) = self.list.accounts.iter().position(|one| one.old == Old::None) else { return Err(No::NotRecorded) };
            self.list.accounts.remove(at);
        }
        self.save()
    }

    /// What is left of the sessions of these accounts. Not known: all of them still count.
    ///
    /// # Errors
    ///
    /// [`No::NotRecorded`]: the list cannot be written. Then the one of [`Taken::begin`] stays, and in the next look every session of them is an old one.
    pub(super) fn finish(&mut self, accounts: &[&Person], left: &Read<Vec<Session>>) -> Result<(), No> {
        let Read::Known(left) = left else { return Ok(()) };
        for person in accounts {
            let ids: BTreeSet<Id> = left.iter().filter(|session| session.login == person.login).map(|session| session.id.clone()).collect();
            if let Some(one) = self.list.accounts.iter_mut().find(|one| one.is_of(person)) {
                one.old = if ids.is_empty() { Old::None } else { Old::These(ids) };
            }
        }
        self.save()
    }

    fn save(&self) -> Result<(), No> {
        let bytes = serde_json::to_vec(&self.list).map_err(|_| No::NotRecorded)?;
        self.place.put(&self.file, &Content { bytes: Zeroizing::new(bytes), mode: 0o600 }).map_err(|_| No::NotRecorded)
    }
}

#[cfg(test)]
#[path = "taken_test.rs"]
mod taken_test;
