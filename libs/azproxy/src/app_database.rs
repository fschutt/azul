//! The database of an app in a file on its server (SQLite). Such a file is on one server and in no other place, so it is for trying out: a
//! new site goes live once its owner gave it the address of a database, and until then its version stays a preview. A site that lives on
//! such a file goes on, and its status says so.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    sitemeta::SiteMeta,
    sitemeta_run::{Mount, MountSource},
};

use crate::{released, site::Site, store::Store};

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
    /// browser alone, so beside an app or a server function "only reads" is not the word of the whole site.
    #[must_use]
    pub fn of(meta: &SiteMeta) -> Need {
        let on_the_server = meta.run.is_some() || !meta.web.functions.is_empty();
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
        crate::site::meta_in(dir).map_or(Need::NotSaid, |meta| meta.as_ref().map_or(Need::Nothing, Need::of))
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
    if !is_in_a_file(meta) || has_address(site) || released::held(site.proxy_root(), &host).is_some() {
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
