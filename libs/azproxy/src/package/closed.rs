//! The guards in a folder that has an `azproxy.json` already, or holds finished pages. Nothing here reads an `.htaccess`, so a folder that
//! asked for a password on the old server, or was closed there, would be open to everybody. Such a folder makes no package until
//! `azproxy.json` closes it where visitors find it. A build of `azproxy package` itself is not looked at: its rules are the ones of these files.

use std::{
    collections::BTreeSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    pack_checks::check_root_dir,
    pack_walk::{walk, Excludes},
    pattern::Pattern,
    sitemeta::SiteMeta,
    sitemeta_run::Run,
    Limits,
};

use super::{
    browser::served_folder,
    htaccess::{Effect, Rules},
    BUILD_MARKER,
};
use crate::packager::failure;

/// The page that shows how a folder is closed in `azproxy.json`.
const DOCS_URL: &str = "https://azlin.io/pages/proxy/docs/access";
const FILE: &str = ".htaccess";
/// A larger one was not written by a person.
const MOST_BYTES: u64 = 1024 * 1024;

/// What the `.htaccess` of one folder says of who may read it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Says {
    Nothing,
    Open,
    Closed,
    /// It asks for a password, at `PATH:LINE`.
    SignIn(String),
    Unread,
}

impl Says {
    fn of(file: &Path, shown: &str, dir: &str) -> Says {
        let bytes = match fs::metadata(file) {
            Ok(meta) if meta.is_file() && meta.len() <= MOST_BYTES => fs::read(file).ok(),
            Ok(_) => None,
            // A link to nothing is there.
            Err(_) if fs::symlink_metadata(file).is_err_and(|error| error.kind() == ErrorKind::NotFound) => return Says::Nothing,
            Err(_) => None,
        };
        let Some(bytes) = bytes else { return Says::Unread };
        let mut rules = Rules::default();
        rules.read(shown, dir, &String::from_utf8_lossy(&bytes));
        if let Some(note) = rules.sign_ins.first() {
            return Says::SignIn(note.place.clone());
        }
        match rules.access.iter().rev().find(|row| row.files.is_none()).map(|row| row.effect) {
            Some(Effect::Deny) => Says::Closed,
            Some(Effect::Allow) => Says::Open,
            Some(Effect::NoScripts) | None => Says::Nothing,
        }
    }
}

/// Where visitors find the folder `dir` of the package (`/public/members/`): nowhere when an app does not serve it. What lies above the
/// served folder guards the whole site.
fn addresses(run: Option<&Run>, dir: &str) -> Vec<String> {
    let Some(run) = run else { return vec![dir.to_string()] };
    let Some(served) = served_folder(run).map(|served| format!("/{served}")) else {
        // The command does not say which folder it serves: it is the whole path, or any end of it.
        return dir.match_indices('/').map(|(at, _)| dir[at..].to_string()).collect();
    };
    if served.starts_with(dir) {
        return vec!["/".to_string()];
    }
    dir.strip_prefix(&served).map(|inside| format!("/{inside}")).into_iter().collect()
}

/// Whether `azproxy.json` keeps everybody out of all that begins with `address` (`/members/`), or lets only a preview link in.
fn is_shut(meta: &SiteMeta, address: &str) -> bool {
    let closes = |text: &String| Pattern::parse(text).is_ok_and(|pattern| pattern.text().strip_suffix('*').is_some_and(|start| address.starts_with(start)));
    meta.routes.deny.iter().chain(&meta.routes.preview_only).any(closes)
}

fn refusal(meta: &SiteMeta, what: &str, address: &str) -> Failure {
    let place = if address == "/" { "the whole site" } else { address };
    let next = if meta.run.is_some() { format!("How to close a folder in azproxy.json: {DOCS_URL}") } else { format!("Way out: have visitors sign in with \"require\" of azproxy access set ({DOCS_URL}), then take the {FILE} out of the folder that you package") };
    Failure::new(exit::REFUSED, "pkg-closed", format!("{what} {place}. azproxy does not take over this protection, so everybody could open it. {next}"))
}

/// Looks at the `.htaccess` of each folder that has something in the package of `folder`, and at the ones above them.
///
/// # Errors
///
/// `pkg-closed` for the first one with a guard that `azproxy.json` does not have, and what the walk of the packager refuses.
pub fn look(folder: &Path, meta: &SiteMeta, limits: &Limits) -> Result<(), Failure> {
    if folder.join(BUILD_MARKER).is_file() {
        return Ok(());
    }
    let excludes = Excludes::new(&meta.package.exclude).map_err(|error| failure(&error))?;
    let root = check_root_dir(folder, &meta.package.root).map_err(|error| failure(&error))?;
    let found = walk(&root, &excludes, &[], limits).map_err(|error| failure(&error))?;
    // Behind a folder with nothing else in it there may be pages of an app, but no finished ones.
    let content = found.files.iter().map(|file| file.path.as_str()).filter(|path| meta.run.is_some() || !path.ends_with("/.htaccess"));
    let inside: BTreeSet<&str> = content.flat_map(|path| path.match_indices('/').map(|(at, _)| &path[..=at])).collect();
    // From the top down, as Apache reads them.
    let mut places: Vec<(PathBuf, &str)> = root.ancestors().skip(1).take_while(|dir| dir.starts_with(folder)).map(|dir| (dir.to_path_buf(), "/")).collect();
    places.reverse();
    places.extend(inside.into_iter().map(|dir| (root.join(&dir[1..]), dir)));
    // The last file that closes the whole site, until one below it opens it again.
    let mut whole = None;
    for (on_disk, dir) in places {
        let Some(address) = addresses(meta.run.as_ref(), dir).into_iter().find(|address| !is_shut(meta, address)) else { continue };
        let file = on_disk.join(FILE);
        let shown = file.strip_prefix(folder).unwrap_or(&file).display().to_string();
        match Says::of(&file, &shown, dir) {
            Says::Open if dir == "/" => whole = None,
            Says::Open | Says::Nothing => {}
            Says::SignIn(line) => return Err(refusal(meta, &format!("{line} asks for a password for"), &address)),
            Says::Unread => return Err(refusal(meta, &format!("{shown} cannot be read or is too large, and it may close"), &address)),
            // Plugins and frameworks close their folders of scripts this way: of an app only a password counts.
            Says::Closed if meta.run.is_some() => {}
            Says::Closed if dir == "/" => whole = Some(shown),
            Says::Closed => return Err(refusal(meta, &format!("{shown} closes"), &address)),
        }
    }
    whole.map_or(Ok(()), |shown| Err(refusal(meta, &format!("{shown} closes"), "/")))
}

#[cfg(test)]
#[path = "closed_test.rs"]
mod tests;
