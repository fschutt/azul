//! The database of an app in a file on its server (SQLite). Such a file is on one server and in no other place, so it is for trying out: a
//! new site goes live once its owner gave it the address of a database, and until then its version stays a preview. A site that lives on
//! such a file goes on, and its status says so.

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

/// The version that is live here, when its app keeps its database in a file.
fn lives_on_a_file(site: &Store) -> bool {
    site.current().ok().flatten().and_then(|dir| Site::load(&dir).ok()).and_then(|live| live.meta).is_some_and(|meta| is_in_a_file(&meta))
}

fn has_address(site: &Store) -> bool {
    site.site_name().is_some_and(|host| crate::app::has_database_elsewhere(site, &host))
}

/// What to do for a version that stays a preview.
#[must_use]
pub fn advice(host: &str, scope: &str) -> String {
    format!("azproxy relay bind --site {host}{scope} --engine mysql --url mysql://USER@SERVER:3306/NAME --access rw --secret DB_PASSWORD")
}

/// Why a version with `meta` does not go live on `site`: its app would keep its database in a file, the site has no database address, and it
/// does not live on a file already, here or on another server of its network.
#[must_use]
pub fn waits(site: &Store, meta: &SiteMeta) -> Option<String> {
    let host = site.site_name()?;
    if !is_in_a_file(meta) || has_address(site) || released::held(site.proxy_root(), &host).is_some() || lives_on_a_file(site) {
        return None;
    }
    Some(format!("it stays a preview, because its app keeps its database in a file on this server, and {host} has no database address: {}", advice(&host, "")))
}

/// [`waits`] for a version that is on the disk.
#[must_use]
pub fn holds_back(site: &Store, version: &std::path::Path) -> Option<String> {
    waits(site, Site::load(version).ok()?.meta.as_deref()?)
}

/// The line of `azproxy status` for a site that lives on such a file.
#[must_use]
pub fn status_line(site: &Store) -> Option<&'static str> {
    (lives_on_a_file(site) && !has_address(site)).then_some("a file on this server, for trying out (azproxy relay bind gives the site a database)")
}

#[cfg(test)]
#[path = "app_database_test.rs"]
mod tests;
