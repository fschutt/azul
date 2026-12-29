//! The database of an app in a file on its server (SQLite). Such a file is on one server and in no other place, so it is for trying out: a
//! new site goes live once its owner gave it the address of a database, and until then its version stays a preview. A site that lives on
//! such a file goes on, and its status says so.

use std::{fs, io};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    sitemeta::SiteMeta,
    sitemeta_run::{Mount, MountSource},
    sitemeta_web::{DatabaseKind, ServerFunction},
};

use crate::{
    outcome::{Answer, Cause},
    relay::{
        backend::BackendKind,
        store::{load_config, relay_dir_for, RelayMode},
    },
    released::{self, Database},
    site::Site,
    store::Store,
};

/// The code of a deploy whose version stays a preview because the site has no database address.
pub static NEEDS_ONE: &str = "site-needs-database";
/// The words with which a server says that. They stand at the start of its sentence, because a computer reads only the first 300 characters.
static STAYS: &str = "it stays a preview, because its app keeps its database in a file";

/// Whether the app would keep its database in a file on the server: a value of its environment names one, or it has a folder for one that a
/// single version may write to.
#[must_use]
pub fn is_in_a_file(meta: &SiteMeta) -> bool {
    let Some(run) = &meta.run else { return false };
    let names_one = |text: &str| {
        let text = text.to_ascii_lowercase();
        text == "sqlite" || text == "sqlite3" || text.starts_with("sqlite:") || [".sqlite", ".sqlite3", ".db"].iter().any(|end| text.ends_with(end))
    };
    let is_word = |text: &str| text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| ["db", "database", "sqlite"].iter().any(|known| word.eq_ignore_ascii_case(known)));
    let is_folder = |mount: &Mount| matches!(&mount.source, MountSource::Persist { name, exclusive: true, .. } if is_word(name) || is_word(&mount.guest));
    run.env.iter().any(|(_, value)| names_one(value)) || run.mounts.iter().any(is_folder)
}

/// What a site does with its database, as its own file says it. Of two versions the greater one is what suits both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// Nothing in it uses a database.
    Nothing,
    /// It only reads.
    Reads,
    /// It has a part that may use one, and the file does not say whether that part writes.
    #[default]
    NotSaid,
    Writes,
}

impl Need {
    /// Its word in the list of the sites.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Need::Nothing => "nothing",
            Need::Reads => "reads",
            Need::NotSaid => "not-said",
            Need::Writes => "writes",
        }
    }

    /// From its word. A proxy of an earlier version has none, and another word is not known here: both are not said.
    #[must_use]
    pub fn of_word(word: Option<&str>) -> Need {
        [Need::Nothing, Need::Reads, Need::Writes].into_iter().find(|need| Some(need.word()) == word).unwrap_or_default()
    }

    /// What the file `meta` says. An app that has its database in a file writes to it. The table `[relay]` speaks for the pages in the
    /// browser alone, so beside an app or a server function "only reads" is not the word of the whole site. A server function counts unless the runner
    /// gives its calls no connection to any place, as one of the site's own program without a variable for a database and without `reach`: the
    /// runner refuses a sandbox by the same rule ([`azlin_sdt::sitemeta_web::names_a_database`]).
    #[must_use]
    pub fn of(meta: &SiteMeta) -> Need {
        let on_the_server = meta.run.is_some() || meta.web.functions.iter().any(ServerFunction::has_a_way_out);
        match &meta.relay {
            _ if is_in_a_file(meta) => Need::Writes,
            Some(relay) if relay.allow_write => Need::Writes,
            Some(_) | None if on_the_server => Need::NotSaid,
            Some(_) => Need::Reads,
            None => Need::Nothing,
        }
    }

    fn of_version(dir: &std::path::Path) -> Need {
        // a version that cannot be read says nothing, one of the first form has files and no program
        crate::site::meta_if_any(dir).map_or(Need::NotSaid, |meta| meta.as_ref().map_or(Need::Nothing, Need::of))
    }

    /// What the site does: the version that is live, the ones of a rollout, and the newest one, because a new site stays a preview until it
    /// has its database.
    #[must_use]
    pub fn of_site(site: &Store, now: u64) -> Need {
        let mut said = Vec::new();
        match site.current() {
            Ok(live) => said.extend(live.map(|dir| Need::of_version(&dir))),
            Err(_) => said.push(Need::NotSaid),
        }
        match crate::plan::Plan::load(site).map(|plan| plan.rollout) {
            Ok(Some(rollout)) => {
                let old = rollout.old.filter(|_| rollout.percent < 100);
                said.extend(old.iter().chain([&rollout.new]).filter_map(|root| site.version_dir(root)).map(|dir| Need::of_version(&dir)));
            }
            Ok(None) => {}
            Err(_) => said.push(Need::NotSaid),
        }
        said.extend(crate::deploykey::take::versions_of_the_site(site, now).into_iter().max().map(|name| Need::of_version(&site.versions_dir().join(name))));
        said.into_iter().max().unwrap_or_default()
    }
}

/// Which kinds of database a site can use, as the file of its newest version says it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Kinds {
    /// It has no version here, or one that cannot be read. A proxy of an earlier version does not say it either.
    #[default]
    NotSaid,
    /// These; none for a site that uses no database.
    These(Vec<DatabaseKind>),
}

impl Kinds {
    /// The newest version counts and not the live one: a site moves to another kind with a version that is a preview until it has its database.
    #[must_use]
    pub fn of_site(site: &Store, now: u64) -> Kinds {
        let newest = crate::deploykey::take::versions_of_the_site(site, now).into_iter().max().map(|name| site.versions_dir().join(name));
        let Some(dir) = newest.or_else(|| site.current().ok().flatten()) else { return Kinds::NotSaid };
        crate::site::meta_if_any(&dir).map_or(Kinds::NotSaid, |meta| Kinds::These(meta.map(|meta| meta.databases()).unwrap_or_default()))
    }

    /// For the list of the sites: the words, or null when it is not said.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Kinds::NotSaid => serde_json::Value::Null,
            Kinds::These(kinds) => kinds.iter().map(|kind| kind.word()).collect(),
        }
    }

    /// Reads what [`Kinds::to_json`] wrote. A word that this program does not know is left out.
    #[must_use]
    pub fn from_json(value: Option<&serde_json::Value>) -> Kinds {
        value.and_then(serde_json::Value::as_array).map_or(Kinds::NotSaid, |words| Kinds::These(words.iter().filter_map(|word| DatabaseKind::of_word(word.as_str()?)).collect()))
    }

    /// Refuses a kind that the site says it cannot use. A site that says nothing takes each one, and so does one without a database, whose next
    /// version may have one.
    ///
    /// # Errors
    ///
    /// The refusal (`site-database-kind`).
    pub fn allow(&self, host: &str, engine: BackendKind) -> Result<(), Failure> {
        match self {
            Kinds::These(kinds) if !kinds.is_empty() && kinds.iter().all(|kind| kind.word() != engine.word()) => {
                let can = kinds.iter().map(|kind| kind.word()).collect::<Vec<_>>().join(" or ");
                Err(Failure::new(azdrive_cli::tools::exit::REFUSED, "site-database-kind", format!("{host} works with {can} and not with {} (databases under site in its azproxy.json)", engine.word())))
            }
            Kinds::These(_) | Kinds::NotSaid => Ok(()),
        }
    }
}

fn address(site: &Store) -> Address {
    site.site_name().map_or(Address::Missing, |host| address_of(site, &host))
}

fn has_address(site: &Store) -> bool {
    address(site) == Address::Known
}

/// What to do for a version that stays a preview.
#[must_use]
pub fn advice(host: &str, scope: &str) -> String {
    format!("azproxy relay bind --site {host}{scope} --engine mysql --url mysql://USER@SERVER:3306/NAME --access rw --secret DB_PASSWORD")
}

/// Where the live version of a site keeps the database of its app.
enum Lives {
    /// No version is live here.
    NoVersion,
    OnAFile,
    /// It has none, or one that is not in a file.
    OnNoFile,
    /// As [`Lives::OnNoFile`], and an earlier version lived on its file here.
    LeftAFile,
    /// The live version does not load.
    Unreadable,
}

fn lives(site: &Store) -> Lives {
    let Ok(current) = site.current() else { return Lives::Unreadable };
    let Some(dir) = current else { return Lives::NoVersion };
    match Site::load(&dir) {
        Ok(live) if live.meta.as_deref().is_some_and(is_in_a_file) => Lives::OnAFile,
        Ok(_) if site.database_file_note().exists() && address(site) == Address::Missing => Lives::LeftAFile,
        Ok(_) => Lives::OnNoFile,
        Err(_) => Lives::Unreadable,
    }
}

/// Remembers, before another version becomes the live one, that this site lives on a file here: the way back to that file stays open. Once the site
/// has a database address, what is in the file is old, and nothing goes back to it.
///
/// # Errors
///
/// An IO failure (74).
pub fn note_file(site: &Store) -> Result<(), Failure> {
    let note = site.database_file_note();
    match address(site) {
        Address::Known if note.exists() => std::fs::remove_file(&note).map_err(|error| Failure::io(&note.display().to_string(), &error)),
        Address::Missing if site.current().ok().flatten().and_then(|dir| crate::site::meta_of(&dir)).is_some_and(|meta| is_in_a_file(&meta)) => {
            azdrive_cli::tools::perm::write_file(&note, b"azproxy-database-file 1\n", 0o600, true)
        }
        Address::Known | Address::Missing | Address::Unreadable => Ok(()),
    }
}

/// What the database of its app means for a version that is to go live. Its text is the sentence for the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Holds {
    /// Nothing holds it back.
    Nothing,
    /// The app would keep its database in a file, and the site `host` has no database address: the version stays a preview.
    NoAddress { host: String },
}

impl std::fmt::Display for Holds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Holds::Nothing => f.write_str("this site is in the mode staged, and a rollout makes it live"),
            Holds::NoAddress { host } => write!(f, "{STAYS} on this server, and {host} has no database address: {}", advice(host, "")),
        }
    }
}

/// Whether a version with `meta` may go live on `site`. A site that lives on a file already, here or on another server of its network, goes on, and one
/// that left its file here may go back to it; so does one whose live version does not load, because the new one is what repairs it.
pub fn holds(site: &Store, meta: Option<&SiteMeta>) -> Holds {
    // A folder that is served without the name of a host has no place for an address.
    let (Some(meta), Some(host)) = (meta, site.site_name()) else { return Holds::Nothing };
    // What the owner released says how the other servers of the network keep it. One that has the address somewhere else does not count: this server
    // would begin with an empty file.
    if !is_in_a_file(meta) || has_address(site) || released::database_of(site.proxy_root(), &host) == Database::OnAFile {
        return Holds::Nothing;
    }
    match lives(site) {
        Lives::OnAFile | Lives::LeftAFile | Lives::Unreadable => Holds::Nothing,
        Lives::NoVersion | Lives::OnNoFile => Holds::NoAddress { host },
    }
}

/// [`holds`] for a version that is on the disk.
///
/// # Errors
///
/// The failure of a version that does not load.
pub fn holds_version(site: &Store, version: &std::path::Path) -> Result<Holds, Failure> {
    Ok(holds(site, Site::load(version)?.meta.as_deref()))
}

/// Where the app of `version` keeps its database when that goes live on `site`.
#[must_use]
pub fn database_of(site: &Store, version: &std::path::Path) -> Database {
    match (Site::load(version), address(site)) {
        (Ok(new), Address::Missing) if new.meta.as_deref().is_some_and(is_in_a_file) => Database::OnAFile,
        (Ok(_) | Err(_), Address::Missing | Address::Known | Address::Unreadable) => Database::NotOnAFile,
    }
}

/// The word by which a server that took a rollout says [`Database::OnAFile`].
pub static ON_A_FILE: &str = "(database-on-a-file)";
/// What is said of a server that needed an address and got the release instead.
pub static FOLLOWS: &str = "the site lives on a file on another server of the network, so this server follows the release";

/// What a server did with a rollout, as far as the release for the network goes by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Rolled {
    Took(Database),
    /// It keeps the version back, because it has no database address.
    NeedsAddress,
    /// It refused for another reason, or was not reached.
    NotDone,
}

impl Rolled {
    /// Reads the lines of a server; `is_done` when it took the rollout.
    pub fn of(is_done: bool, said: &str) -> Rolled {
        match is_done {
            true if said.contains(ON_A_FILE) => Rolled::Took(Database::OnAFile),
            true => Rolled::Took(Database::NotOnAFile),
            false if keeps_back(said) => Rolled::NeedsAddress,
            false => Rolled::NotDone,
        }
    }

    /// The same from the row of the server with its lines.
    pub fn of_row(row: &Answer<Vec<String>>) -> Rolled {
        match row {
            Answer::Done(said) => Rolled::of(true, &said.join("\n")),
            Answer::Refused(reason) if reason.why == Cause::NeedsDatabase => Rolled::NeedsAddress,
            // The word of a long sentence is cut off on its way.
            Answer::Refused(reason) => Rolled::of(false, &reason.text),
            Answer::Partly { .. } | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => Rolled::NotDone,
        }
    }
}

/// Whether a server said that it keeps a version back because it has no database address.
#[must_use]
pub fn keeps_back(said: &str) -> bool {
    said.contains(STAYS)
}

/// Who gets the signed release after a rollout, and what it says about the database. `servers` are all servers of the network, also those that were not
/// asked. The ones that took the rollout get it. When the site lives on a file on all of them, one that has no address gets it too, for it goes on as
/// they do. When one of them has an address, or did not say so, the database of the site may be there, and a server without it would begin with an
/// empty file.
#[must_use]
pub fn release_for(servers: &[(String, Rolled)]) -> (Database, Vec<String>) {
    let is_live_on_a_file = servers.iter().any(|(_, did)| *did == Rolled::Took(Database::OnAFile));
    let all_are_without_address = servers.iter().all(|(_, did)| match did {
        Rolled::Took(Database::OnAFile) | Rolled::NeedsAddress => true,
        Rolled::Took(Database::NotOnAFile) | Rolled::NotDone => false,
    });
    let database = if is_live_on_a_file && all_are_without_address { Database::OnAFile } else { Database::NotOnAFile };
    let gets_it = |did: Rolled| match (did, database) {
        (Rolled::Took(_), _) | (Rolled::NeedsAddress, Database::OnAFile) => true,
        (Rolled::NeedsAddress, Database::NotOnAFile) | (Rolled::NotDone, _) => false,
    };
    (database, servers.iter().filter(|(_, did)| gets_it(*did)).map(|(name, _)| name.clone()).collect())
}

/// The line of `azproxy status` for a site that lives on such a file.
#[must_use]
pub fn status_line(site: &Store) -> Option<&'static str> {
    match lives(site) {
        Lives::OnAFile if !has_address(site) => Some("a file on this server, for trying out (azproxy relay bind gives the site a database)"),
        Lives::OnAFile | Lives::LeftAFile | Lives::OnNoFile | Lives::NoVersion | Lives::Unreadable => None,
    }
}

/// Whether the app of a site has its database on another machine, so that a folder for a database file holds nothing of it: the site has a
/// database that the relay hands to the app ([`AppWay::Door`]; without it the app does not start). A database for the visitors alone
/// ([`AppWay::Apart`]) says nothing about the file of the app.
pub(crate) fn has_database_elsewhere(store: &Store, host: &str) -> bool {
    address_of(store, host) == Address::Known
}

/// The address of the database that the relay hands to the app of a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Address {
    Known,
    /// The settings of the relay are there and cannot be read.
    Unreadable,
    Missing,
}

pub(crate) fn address_of(store: &Store, host: &str) -> Address {
    let folder = relay_dir_for(store.proxy_root(), host);
    match load_config(&folder) {
        Ok(config) if config.engine == BackendKind::MySql && config.mode == RelayMode::Text => Address::Known,
        Ok(_) => Address::Missing,
        Err(_) if matches!(fs::symlink_metadata(folder.join("config.toml")), Err(error) if error.kind() == io::ErrorKind::NotFound) => Address::Missing,
        Err(_) => Address::Unreadable,
    }
}

#[cfg(test)]
#[path = "app_database_test.rs"]
mod tests;
