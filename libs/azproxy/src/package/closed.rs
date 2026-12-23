//! The guards in a folder that has an `azproxy.json` already, or holds finished pages. An `.htaccess` is nothing that a server of azproxy
//! reads, so a folder that asked for a password on the old server, or was closed there, would be open to everybody. Such a folder makes no
//! package until `azproxy.json` closes it too. A build of `azproxy package` itself is not looked at: its rules are the ones of these files.

use std::{fs, path::Path};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    pack_checks::check_root_dir,
    pack_walk::{walk, Excludes},
    pattern::Pattern,
    sitemeta::SiteMeta,
    Limits,
};

use super::{
    htaccess::{Effect, Rules},
    BUILD_MARKER,
};
use crate::packager::failure;

/// A larger `.htaccess` was not written by a person.
const MOST_BYTES: u64 = 1024 * 1024;

/// What such a file does that nobody would do for it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Guard {
    /// `PATH:LINE: AuthType ...`
    SignIn(String),
    Closed,
    Unread,
}

/// Whether `azproxy.json` keeps everybody out of the folder at `dir` (`/members/`), or lets only a preview link in. The site of an app may be
/// served from a folder of the package (`public/`), so there the address may be the shorter one.
fn is_shut(meta: &SiteMeta, dir: &str) -> bool {
    let patterns: Vec<Pattern> = meta.routes.deny.iter().chain(&meta.routes.preview_only).filter_map(|text| Pattern::parse(text).ok()).collect();
    let shorter = dir.match_indices('/').map(|(at, _)| &dir[at..]).skip(1).filter(|address| meta.run.is_some() && address.len() > 1);
    std::iter::once(dir).chain(shorter).any(|address| patterns.iter().any(|pattern| pattern.text().strip_suffix('*').is_some_and(|start| address.starts_with(start))))
}

/// The guard of the file with `text` in the folder `dir`. What an app has closed for its own server is that server's; there only a password counts.
fn guard_of(meta: &SiteMeta, path: &str, dir: &str, text: &str) -> Option<Guard> {
    let mut rules = Rules::default();
    rules.read(path, dir, text);
    if let Some(note) = rules.sign_ins.first() {
        return Some(Guard::SignIn(format!("{}: {}", note.place, note.text)));
    }
    let closes = rules.access.iter().any(|row| row.files.is_none() && row.effect == Effect::Deny);
    (closes && meta.run.is_none()).then_some(Guard::Closed)
}

/// Looks at each `.htaccess` that would go into the package of `folder`.
///
/// # Errors
///
/// `pkg-closed` for the first one with a guard that `azproxy.json` does not have, and what the walk of the packager refuses.
pub fn look(folder: &Path, meta: &SiteMeta, limits: &Limits) -> Result<(), Failure> {
    if folder.join(BUILD_MARKER).is_file() {
        return Ok(());
    }
    let excludes = Excludes::new(&meta.package.exclude).map_err(|error| failure(&error))?;
    let found = check_root_dir(folder, &meta.package.root).and_then(|root| walk(&root, &excludes, &[], limits)).map_err(|error| failure(&error))?;
    for file in &found.files {
        let Some(dir) = file.path.strip_suffix(".htaccess").filter(|dir| dir.ends_with('/')) else { continue };
        if is_shut(meta, dir) {
            continue;
        }
        let path = &file.path[1..];
        let text = if file.len > MOST_BYTES { None } else { fs::read(&file.disk).ok() };
        let guard = text.map_or(Some(Guard::Unread), |bytes| guard_of(meta, path, dir, &String::from_utf8_lossy(&bytes)));
        let why = match guard {
            None => continue,
            Some(Guard::SignIn(line)) => line,
            Some(Guard::Closed) => format!("{path} closes this folder"),
            Some(Guard::Unread) => format!("{path} cannot be read or is too large"),
        };
        // Pages without an app know no preview link that opens a closed folder.
        let list = if meta.run.is_some() { "\"deny\" or \"preview_only\"" } else { "\"deny\"" };
        return Err(Failure::new(
            exit::REFUSED,
            "pkg-closed",
            format!("{why}, and azproxy.json does not close it: everybody could open it. Way out: \"{dir}*\" in {list} under \"routes\", or in \"exclude\" under \"package\". When everybody may see it, take the .htaccess out of the folder that you package"),
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "closed_test.rs"]
mod tests;
