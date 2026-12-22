//! A round: one account's chosen address books, or calendars, synced one after the other, and what to tell
//! the person about it. The app runs it on a worker thread and shows [`Round`] in its own words
//! ([`Problem`]).

use std::{sync::Arc, time::Duration};

use crate::{
    account::{Account, AccountError, Accounts},
    client::{Client, DavError, Kind, Login},
    discover::{collections_in, DiscoverError},
    http::{Http, NetError},
    shelf::ShelfError,
    sync::{sync, Options, Report, SyncError},
    url::Url,
};

/// What went wrong, as the person is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// No connection: tried again by itself.
    Offline,
    /// The name or the password is not taken.
    Login,
    /// The server wants a sign-in this program does not have.
    LoginKind(String),
    /// The keyring does not give the password.
    Keyring,
    /// The certificate of the server is not valid: its host, or the words of the check.
    Certificate(String),
    /// The server has only an older encryption: its host.
    OldEncryption(String),
    /// The way leads to another server: its host.
    OtherHost(String),
    /// The address book or the calendar is not on the server any more.
    Gone,
    /// The server is busy, or has a fault: tried again by itself.
    Busy,
    /// The answers make no sense.
    Strange(String),
    /// Files of this device cannot be read or written.
    Disk(String),
    /// Another program does it in this moment.
    Running,
}

impl Problem {
    /// Whether it may be over the next time, without the person.
    #[must_use]
    pub fn passes(&self) -> bool {
        matches!(self, Problem::Offline | Problem::Busy | Problem::Running)
    }

    /// Whether the other collections of the account are of no use to try.
    fn stops_all(&self) -> bool {
        matches!(
            self,
            Problem::Offline | Problem::Login | Problem::LoginKind(_) | Problem::Certificate(_) | Problem::OldEncryption(_) | Problem::OtherHost(_) | Problem::Busy
        )
    }
}

impl From<&DavError> for Problem {
    fn from(e: &DavError) -> Problem {
        match e {
            DavError::Net(NetError::Offline(_) | NetError::Timeout) => Problem::Offline,
            DavError::Net(NetError::Certificate(why)) => Problem::Certificate(why.clone()),
            DavError::Net(NetError::OldEncryption(host)) => Problem::OldEncryption(host.clone()),
            DavError::Net(e) => Problem::Strange(e.to_string()),
            DavError::Login => Problem::Login,
            DavError::LoginKind(kind) => Problem::LoginKind(kind.clone()),
            DavError::OtherHost(host) => Problem::OtherHost(host.clone()),
            DavError::Gone => Problem::Gone,
            DavError::Busy(_) | DavError::Server(_) => Problem::Busy,
            e => Problem::Strange(e.to_string()),
        }
    }
}

impl From<&SyncError> for Problem {
    fn from(e: &SyncError) -> Problem {
        match e {
            SyncError::Dav(e) => e.into(),
            SyncError::Shelf(ShelfError::Busy) | SyncError::Running | SyncError::Stopped => Problem::Running,
            SyncError::Shelf(e) => Problem::Disk(e.to_string()),
        }
    }
}

impl From<&AccountError> for Problem {
    fn from(e: &AccountError) -> Problem {
        match e {
            AccountError::Keyring(_) => Problem::Keyring,
            e => Problem::Disk(e.to_string()),
        }
    }
}

impl From<&DiscoverError> for Problem {
    fn from(e: &DiscoverError) -> Problem {
        match e {
            DiscoverError::Dav(e) => e.into(),
            DiscoverError::OtherHost(host) => Problem::OtherHost(host.clone()),
            e => Problem::Strange(e.to_string()),
        }
    }
}

/// What a round did.
#[derive(Debug, Clone, Default)]
pub struct Round {
    /// The account as it is now (names, colours and rights may be new).
    pub account: Option<Account>,
    /// For each collection that was synced: its id, what was done, what went wrong.
    pub done: Vec<(String, Report, Option<Problem>)>,
    /// What stopped the whole round.
    pub problem: Option<Problem>,
    /// How long the server asks to be left alone.
    pub wait: Option<Duration>,
}

impl Round {
    /// The first thing that went wrong.
    #[must_use]
    pub fn first_problem(&self) -> Option<&Problem> {
        self.problem.as_ref().or_else(|| self.done.iter().find_map(|(_, _, p)| p.as_ref()))
    }

    /// Whether anything that is shown is new.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.done
            .iter()
            .any(|(_, r, _)| r.received + r.removed + r.kept_both.len() + r.came_back.len() + r.refused.len() > 0)
    }
}

/// How long to wait after `failures` rounds that failed one after the other: a minute, twice as long each
/// time, two hours at most; never shorter than the server asks.
#[must_use]
pub fn pause(failures: u32, asked: Option<Duration>) -> Duration {
    let own = Duration::from_secs(60 << failures.saturating_sub(1).min(7)).min(Duration::from_secs(7_200));
    own.max(asked.unwrap_or_default())
}

fn how_long(e: &SyncError) -> Option<Duration> {
    match e {
        SyncError::Dav(DavError::Busy(wait)) => *wait,
        _ => None,
    }
}

/// Syncs the chosen collections of `kind` of the account `id`, over `http`, signed in with `password`.
/// `look_around` asks for the list of the collections too.
#[must_use]
pub fn round(accounts: &Accounts, id: &str, kind: Kind, http: &Arc<dyn Http>, password: &str, look_around: bool, options: &Options<'_>) -> Round {
    let mut out = Round::default();
    let account = match accounts.update(id, |_| {}) {
        Ok(account) => account,
        Err(e) => return Round { problem: Some((&e).into()), ..out },
    };
    let login = Login { user: account.user.clone(), password: password.to_string() };
    let client = Client::new(http.clone(), Some(login), account.hosts.clone());
    out.account = Some(account.clone());
    let chosen: Vec<_> = out.account.iter().flat_map(|a| a.chosen(kind).cloned()).collect();
    let mut whole = true;
    for collection in chosen {
        let (Some(url), Ok(shelf)) = (collection.at(), accounts.shelf(id, &collection)) else { continue };
        let (report, result) = sync(&client, &shelf, &url, options);
        let problem = result.as_ref().err().map(Problem::from);
        let gone = problem == Some(Problem::Gone);
        if gone || report.about.is_some() {
            let about = report.about.clone();
            let updated = accounts.update(id, |account| {
                for c in account.collections.iter_mut().filter(|c| c.id == collection.id) {
                    match &about {
                        Some(about) => {
                            c.now_is(about);
                        }
                        None => c.gone = gone,
                    }
                }
            });
            if let Ok(account) = updated {
                out.account = Some(account);
            }
        }
        whole &= problem.is_none();
        if let Err(e) = &result {
            out.wait = out.wait.max(how_long(e));
        }
        let stop = problem.as_ref().is_some_and(Problem::stops_all) || matches!(result, Err(SyncError::Stopped));
        if stop {
            out.problem = problem.clone();
        }
        out.done.push((collection.id.clone(), report, problem));
        if stop {
            break;
        }
    }
    // After the syncs: they say where a collection is that the server moved.
    if look_around && !out.problem.as_ref().is_some_and(Problem::stops_all) && !(options.stop)() {
        let mut all = Vec::new();
        let mut complete = true;
        for home in account.homes.iter().filter(|(k, _)| *k == kind).filter_map(|(_, h)| Url::parse(h).ok()) {
            match collections_in(&client, &home, kind) {
                Ok(found) => all.extend(found),
                Err(e) => {
                    complete = false;
                    let problem = Problem::from(&e);
                    if problem.stops_all() {
                        out.problem = Some(problem);
                        if let DavError::Busy(wait) = e {
                            out.wait = out.wait.max(wait);
                        }
                        return out;
                    }
                }
            }
        }
        // a list that is not whole says of none that it is gone
        if complete && !all.is_empty() {
            match accounts.listed(id, kind, &all) {
                Ok(account) => out.account = Some(account),
                Err(e) => out.problem = out.problem.or_else(|| Some((&e).into())),
            }
        }
    }
    if whole && out.problem.is_none() {
        let now = azul_storage::time::now_unix();
        if let Ok(account) = accounts.update(id, |account| match kind {
            Kind::Contacts => account.synced_contacts = Some(now),
            Kind::Events => account.synced_events = Some(now),
        }) {
            out.account = Some(account);
        }
    }
    out
}

#[cfg(test)]
#[path = "round_test.rs"]
mod round_test;
