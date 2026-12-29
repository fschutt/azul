//! What this computer knows of who may see a site, beside what the servers say: a site that may ask its visitors to sign in never goes out open
//! because a server is silent, or because it was taken out of the list.
//!
//! `access/HOST.txt` says one of three things ([`Known`]). `access/HOST.newest` has how new the newest settings are that this computer read or gave
//! out ([`newest`]). `unheard/ID` names a server that was taken out of this computer and did not say which
//! sites it had: what it knew of a site is known nowhere else.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};

use super::access::Mode;
use crate::{
    home::Home,
    records::{fingerprint, FINGERPRINT_DIGITS},
};

/// The most bytes of a note: the first line, and one line for each of 64 servers.
const MOST: u64 = 16 << 10;

/// A server by its fingerprint: another one may get its name later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub id: String,
    pub name: String,
}

/// What this computer knows of a site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    /// The site has settings, and its visitors sign in.
    Closed(Mode),
    /// A version of it went to a server from here, and nobody knew of settings that close it.
    Out,
    /// A deploy waits for these servers: they did not answer, and may have the site with settings.
    Waits(Vec<Server>),
}

impl Known {
    fn to_text(&self) -> String {
        match self {
            Known::Closed(mode) => format!("closed {}\n", mode.word()),
            Known::Out => "out\n".to_string(),
            Known::Waits(servers) => servers.iter().fold("waits\n".to_string(), |text, server| format!("{text}{} {}\n", server.id, server.name)),
        }
    }

    fn parse(text: &str) -> Option<Known> {
        let mut lines = text.lines();
        let known = match lines.next()?.split_once(' ') {
            Some(("closed", word)) => Known::Closed(Mode::from_word(word)?),
            Some(_) => return None,
            None if text == "out\n" => Known::Out,
            None if text.starts_with("waits\n") => return lines.map(server_of).collect::<Option<Vec<_>>>().filter(|servers| !servers.is_empty()).map(Known::Waits),
            None => return None,
        };
        lines.next().is_none().then_some(known)
    }
}

fn server_of(line: &str) -> Option<Server> {
    let (id, name) = line.split_once(' ')?;
    (id.len() == FINGERPRINT_DIGITS && id.bytes().all(|b| b.is_ascii_hexdigit()) && !name.is_empty()).then(|| Server { id: id.to_string(), name: name.to_string() })
}

/// The file with what is known of `site`.
#[must_use]
pub fn file(home: &Home, site: &str) -> PathBuf {
    home.dir().join("access").join(format!("{site}.txt"))
}

/// The bytes of a file that may not be there.
fn read(path: &Path) -> Result<Option<String>, Failure> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    let bytes = perm::read_capped(path, MOST)?;
    String::from_utf8(bytes).map(Some).map_err(|_| Failure::config("access-note", format!("{} is no text", path.display())))
}

/// What is known of `site`; `None` for a site that this computer has never put anywhere.
///
/// # Errors
///
/// `access-note` (78) for a file that cannot be read: it may be the one that says that the site is closed.
pub fn of(home: &Home, site: &str) -> Result<Option<Known>, Failure> {
    let path = file(home, site);
    let Some(text) = read(&path)? else { return Ok(None) };
    Known::parse(&text).map(Some).ok_or_else(|| {
        Failure::config("access-note", format!("{} says who may see {site} and cannot be read. Look at what the servers hold, that writes it again: azproxy access show --site {site} --network NAME", path.display()))
    })
}

/// Whether a server that takes `site` from another one has to wait for the settings that say who may see it: this computer knows that there are some,
/// or does not know that there are none.
#[must_use]
pub fn asks_for_sign_in(home: &Home, site: &str) -> bool {
    match of(home, site) {
        Ok(Some(Known::Closed(_) | Known::Waits(_))) | Err(_) => true,
        Ok(Some(Known::Out) | None) => false,
    }
}

/// Writes what is known of `site`.
///
/// # Errors
///
/// An IO failure (74).
pub fn note(home: &Home, site: &str, known: &Known) -> Result<(), Failure> {
    perm::make_private_dir(&home.dir().join("access"))?;
    perm::write_file(&file(home, site), known.to_text().as_bytes(), 0o600, true)
}

fn newest_file(home: &Home, site: &str) -> PathBuf {
    home.dir().join("access").join(format!("{site}.newest"))
}

/// The most families of settings that are noted for one host.
const MOST_FAMILIES: usize = 8;

fn families(home: &Home, site: &str) -> Result<Vec<(String, u64)>, Failure> {
    let path = newest_file(home, site);
    let Some(text) = read(&path)? else { return Ok(Vec::new()) };
    let line = |line: &str| line.split_once(' ').and_then(|(family, serial)| Some((family.to_string(), serial.parse().ok()?)));
    text.lines().map(line).collect::<Option<Vec<_>>>().filter(|found| !found.is_empty() && text.ends_with('\n')).ok_or_else(|| {
        Failure::config("access-note", format!("{} says how new the settings of {site} are and cannot be read. When every server of the site answers, remove it: the next look writes it again", path.display()))
    })
}

/// The serial of the newest settings of `site` that this computer has read or given to a server; 0 when it has seen none. One host name can stand on
/// servers of two owners who do not know each other: `family` ([`super::access::Access::family`]) says whose settings are meant.
///
/// # Errors
///
/// `access-note` (78) for a file that cannot be read: what the servers say now may be older than what was known.
pub fn newest(home: &Home, site: &str, family: &str) -> Result<u64, Failure> {
    Ok(families(home, site)?.into_iter().find(|(one, _)| one == family).map_or(0, |(_, serial)| serial))
}

/// Notes `serial` as the newest one of the settings `family` of `site`.
///
/// # Errors
///
/// As [`newest`], and an IO failure (74).
pub fn note_newest(home: &Home, site: &str, family: &str, serial: u64) -> Result<(), Failure> {
    let mut all = families(home, site)?;
    if all.first().is_some_and(|(one, have)| one == family && *have == serial) {
        return Ok(());
    }
    all.retain(|(one, _)| one != family);
    all.insert(0, (family.to_string(), serial));
    all.truncate(MOST_FAMILIES);
    let text: String = all.iter().map(|(family, serial)| format!("{family} {serial}\n")).collect();
    perm::make_private_dir(&home.dir().join("access"))?;
    perm::write_file(&newest_file(home, site), text.as_bytes(), 0o600, true)
}

/// [`note_newest`] for an owner who begins again: a note that cannot be read is left behind.
///
/// # Errors
///
/// An IO failure (74).
pub fn begin_newest(home: &Home, site: &str, family: &str, serial: u64) -> Result<(), Failure> {
    match families(home, site) {
        Err(failure) if failure.code == "access-note" => {
            perm::make_private_dir(&home.dir().join("access"))?;
            perm::write_file(&newest_file(home, site), format!("{family} {serial}\n").as_bytes(), 0o600, true)
        }
        // The settings of others under this name, and the ones from before, are still known.
        Ok(_) | Err(_) => note_newest(home, site, family, serial),
    }
}

/// A version of `site` went to a server from here. What is known of settings stays.
///
/// # Errors
///
/// As [`of`] and [`note`].
pub fn went_out(home: &Home, site: &str) -> Result<(), Failure> {
    match of(home, site)? {
        Some(Known::Closed(_) | Known::Out) => Ok(()),
        Some(Known::Waits(_)) | None => note(home, site, &Known::Out),
    }
}

/// The fingerprints of the servers of this computer.
fn ids_here(home: &Home) -> Result<Vec<String>, Failure> {
    home.names().iter().map(|name| Ok(fingerprint(&home.record(name)?.bridge_public))).collect()
}

/// The servers that were taken out of this computer without a word on their sites, and are not back.
///
/// # Errors
///
/// An IO failure (74), and the failures of the records.
pub fn unheard(home: &Home) -> Result<Vec<Server>, Failure> {
    let dir = home.dir().join("unheard");
    let entries = match fs::read_dir(&dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries.map_err(|error| Failure::io(&dir.display().to_string(), &error))?,
    };
    let here = ids_here(home)?;
    let mut servers = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| Failure::io(&dir.display().to_string(), &error))?;
        let id = entry.file_name().to_string_lossy().into_owned();
        if id.len() != FINGERPRINT_DIGITS || here.contains(&id) {
            continue;
        }
        let name = read(&entry.path())?.unwrap_or_default().trim().to_string();
        servers.push(Server { name: if name.is_empty() { id.chars().take(12).collect() } else { name }, id });
    }
    servers.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(servers)
}

/// The server `gone` is taken out of this computer, and says of each site that closes it with which mode; `None` when it said nothing at all,
/// and no mode for settings that it cannot read itself. A site is noted before the server is out of the list.
///
/// # Errors
///
/// As [`of`] and [`note`].
pub fn leaves(home: &Home, gone: &Server, said: Option<&[(String, Option<Mode>)]>) -> Result<(), Failure> {
    let Some(closed) = said else {
        let dir = home.dir().join("unheard");
        perm::make_private_dir(&dir)?;
        return perm::write_file(&dir.join(&gone.id), format!("{}\n", gone.name).as_bytes(), 0o600, true);
    };
    // An earlier try may have found it silent.
    let silent = home.dir().join("unheard").join(&gone.id);
    match fs::remove_file(&silent) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        done => done.map_err(|error| Failure::io(&silent.display().to_string(), &error))?,
    }
    let access = home.dir().join("access");
    let entries = match fs::read_dir(&access) {
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        entries => entries.and_then(Iterator::collect::<Result<Vec<_>, _>>).map_err(|error| Failure::io(&access.display().to_string(), &error))?,
    };
    // It has answered: no deploy waits for it any more.
    for site in entries.iter().filter_map(|entry| entry.file_name().to_str()?.strip_suffix(".txt").map(str::to_string)) {
        if let Some(Known::Waits(mut servers)) = of(home, &site)? {
            servers.retain(|server| server.id != gone.id);
            let known = if servers.is_empty() { Known::Out } else { Known::Waits(servers) };
            note(home, &site, &known)?;
        }
    }
    for (site, mode) in closed {
        match (of(home, site)?, mode) {
            (Some(Known::Closed(_)), _) => {}
            (Some(Known::Out | Known::Waits(_)) | None, Some(mode)) => note(home, site, &Known::Closed(*mode))?,
            // It has settings and cannot say which: whoever deploys the site next says who may see it.
            (Some(Known::Waits(mut servers)), None) => {
                servers.push(gone.clone());
                note(home, site, &Known::Waits(servers))?;
            }
            (Some(Known::Out) | None, None) => note(home, site, &Known::Waits(vec![gone.clone()]))?,
        }
    }
    Ok(())
}

/// The fingerprints of the servers that were taken out of this computer and are not back: the owner said that they are gone, so no list waits
/// for them.
///
/// # Errors
///
/// The failures of the records of this computer.
pub fn removed(home: &Home) -> Result<Vec<String>, Failure> {
    let here = ids_here(home)?;
    Ok(home.removed_records().iter().map(|record| fingerprint(&record.bridge_public)).filter(|id| !here.contains(id)).collect())
}

/// Why a site does not go out: the ways on are the same wherever it is found.
#[must_use]
pub fn unsure(site: &str, silent: &[String], gone: &[Server], place: &str) -> Failure {
    let taken_out: Vec<String> = gone.iter().map(|server| format!("{} (taken out of this computer without an answer)", server.name)).collect();
    let who: Vec<&str> = silent.iter().chain(&taken_out).map(String::as_str).collect();
    let (again, settled) = match silent {
        [] => ("", "To settle it"),
        [_] => ("Try again when it answers. ", "When it is gone for good"),
        [_, _, ..] => ("Try again when they answer. ", "When they are gone for good"),
    };
    Failure::new(
        exit::REFUSED,
        "access-unsure",
        format!(
            "nobody who answered knows whether the visitors of {site} have to sign in, and there is no word from {}. The site would be open to everybody. {again}{settled}, say who may see it: azproxy access set --site {site} {place} --replace < FILE (for a site that everybody may see, the file is {{\"mode\":\"anonymous\"}})",
            who.join(", ")
        ),
    )
}

/// Why the settings of `site` are not changed: the servers that answered hold older ones than this computer has seen, and `silent` did not
/// answer, so what is newer may be there. Somebody who was taken off the site would be back.
#[must_use]
pub fn behind(site: &str, silent: &[String], place: &str) -> Failure {
    Failure::new(
        exit::TRY_LATER,
        "access-behind",
        format!(
            "the servers that answered have older sign-in settings of {site} than this computer has seen, and there is no word from {}. Made from the old ones, a change could let in who was taken off since. Try again when everybody answers. For a server that is gone for good, begin again: azproxy access set --site {site} {place} --replace < FILE (the people of the site get new ids)",
            silent.join(", ")
        ),
    )
}

#[cfg(test)]
#[path = "known_test.rs"]
mod tests;
