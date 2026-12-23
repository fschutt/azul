//! The database of an app in a file on its server (SQLite). Such a file is on one server and in no other place, so it is for trying out: a
//! new site goes live once its owner gave it the address of a database, and until then its version stays a preview. A site that lives on
//! such a file goes on, and its status says so.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    sitemeta::SiteMeta,
    sitemeta_run::{Mount, MountSource},
};

use crate::{
    released::{self, Database},
    site::Site,
    store::Store,
};

/// The code of a deploy whose version stays a preview because the site has no database address.
pub static NEEDS_ONE: &str = "site-needs-database";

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

fn has_address(site: &Store) -> bool {
    site.site_name().is_some_and(|host| crate::app::has_database_elsewhere(site, &host))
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
    /// The live version does not load.
    Unreadable,
}

fn lives(site: &Store) -> Lives {
    let Ok(current) = site.current() else { return Lives::Unreadable };
    let Some(dir) = current else { return Lives::NoVersion };
    match Site::load(&dir) {
        Ok(live) if live.meta.as_deref().is_some_and(is_in_a_file) => Lives::OnAFile,
        Ok(_) => Lives::OnNoFile,
        Err(_) => Lives::Unreadable,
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
            Holds::NoAddress { host } => write!(f, "it stays a preview, because its app keeps its database in a file on this server, and {host} has no database address: {}", advice(host, "")),
        }
    }
}

/// Whether a version with `meta` may go live on `site`. A site that lives on a file already, here or on another server of its network, goes on; so does
/// one whose live version does not load, because the new one is what repairs it.
pub fn holds(site: &Store, meta: Option<&SiteMeta>) -> Holds {
    // A folder that is served without the name of a host has no place for an address.
    let (Some(meta), Some(host)) = (meta, site.site_name()) else { return Holds::Nothing };
    // What the owner released says how the other servers of the network keep it. One that has the address somewhere else does not count: this server
    // would begin with an empty file.
    if !is_in_a_file(meta) || has_address(site) || released::held(site.proxy_root(), &host).is_some_and(|release| release.database == Database::OnAFile) {
        return Holds::Nothing;
    }
    match lives(site) {
        Lives::OnAFile | Lives::Unreadable => Holds::Nothing,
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
    match Site::load(version) {
        Ok(new) if new.meta.as_deref().is_some_and(is_in_a_file) && !has_address(site) => Database::OnAFile,
        Ok(_) | Err(_) => Database::NotOnAFile,
    }
}

/// The word by which a server that took a rollout says [`Database::OnAFile`].
pub static ON_A_FILE: &str = "(database-on-a-file)";
/// What is said of a server that needed an address and got the release instead.
pub static FOLLOWS: &str = "the site lives on a file on another server of the network, so this server follows the release";

/// What a server did with a rollout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Answer {
    Took(Database),
    /// It keeps the version back, because it has no database address.
    NeedsAddress,
    /// It refused for another reason, or was not reached.
    NotDone,
}

impl Answer {
    /// Reads the lines of a server; `is_done` when it took the rollout.
    pub fn of(is_done: bool, said: &str) -> Answer {
        match is_done {
            true if said.contains(ON_A_FILE) => Answer::Took(Database::OnAFile),
            true => Answer::Took(Database::NotOnAFile),
            false if keeps_back(said) => Answer::NeedsAddress,
            false => Answer::NotDone,
        }
    }
}

/// Whether a server said that it keeps a version back because it has no database address.
#[must_use]
pub fn keeps_back(said: &str) -> bool {
    said.contains(&format!("({NEEDS_ONE})"))
}

/// Who gets the signed release after a rollout, and what it says about the database. The servers that took the rollout do. When the site lives on a
/// file there, one that has no address gets it too, for it goes on as they do.
#[must_use]
pub fn release_for(answers: &[(String, Answer)]) -> (Database, Vec<String>) {
    let database = if answers.iter().any(|(_, answer)| *answer == Answer::Took(Database::OnAFile)) { Database::OnAFile } else { Database::NotOnAFile };
    let gets_it = |answer: Answer| match (answer, database) {
        (Answer::Took(_), _) | (Answer::NeedsAddress, Database::OnAFile) => true,
        (Answer::NeedsAddress, Database::NotOnAFile) | (Answer::NotDone, _) => false,
    };
    (database, answers.iter().filter(|(_, answer)| gets_it(*answer)).map(|(name, _)| name.clone()).collect())
}

/// The line of `azproxy status` for a site that lives on such a file.
#[must_use]
pub fn status_line(site: &Store) -> Option<&'static str> {
    match lives(site) {
        Lives::OnAFile if !has_address(site) => Some("a file on this server, for trying out (azproxy relay bind gives the site a database)"),
        Lives::OnAFile | Lives::OnNoFile | Lives::NoVersion | Lives::Unreadable => None,
    }
}

#[cfg(test)]
#[path = "app_database_test.rs"]
mod tests;
