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
    sitemeta::{SiteMeta, Source},
    sitemeta_run::{MountSource, Run},
    Limits,
};

use super::{
    browser::{served_folder, tree_root},
    htaccess::{Effect, Rules},
    passwords::MODE,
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

/// Where the proxy itself sends the files of the folder `dir` of an app: below a prefix of `[routes] static`, whatever folder the app serves.
fn sent_at(meta: &SiteMeta, dir: &str) -> Vec<String> {
    // What lies above such a folder guards all of it.
    let of = |prefix: &str, folder: &str| dir.strip_prefix(folder).map(|inside| format!("{prefix}{inside}")).or_else(|| folder.starts_with(dir).then(|| prefix.to_string()));
    let of_route = |(prefix, from): (&str, &Source)| match from {
        Source::Tree => of(prefix, prefix),
        Source::Folder(folder) => of(prefix, &format!("/{folder}/")),
        // Its files are in no package: see `kept_folders`.
        Source::Mount(_) => None,
    };
    meta.routes.statics.iter().filter_map(|route| of_route((route.prefix.as_str(), &route.from))).collect()
}

/// A folder that may hold an `.htaccess`: on the disk, in the package, and where visitors find it.
struct Place {
    on_disk: PathBuf,
    dir: String,
    addresses: Vec<String>,
}

/// The folders of files that stay across versions and that the proxy sends itself (`"from": "mount:uploads"`). The package leaves them out, and their files
/// come to the server in another way, but the `.htaccess` in them guarded them on the old server.
fn kept_folders(meta: &SiteMeta, run: &Run, root: &Path) -> Vec<Place> {
    let mut out = Vec::new();
    for route in &meta.routes.statics {
        let Source::Mount(name) = &route.from else { continue };
        let guest = run.mounts.iter().find(|mount| matches!(&mount.source, MountSource::Persist { name: kept, .. } if kept == name)).map(|mount| mount.guest.trim_end_matches('/'));
        // It lies over a folder of the app, or the app has it elsewhere (`/data/uploads`) and the files of before lie where their addresses say.
        let of_app = guest.and_then(|guest| guest.strip_prefix(tree_root(run))).filter(|rest| rest.starts_with('/')).map(|rest| rest.trim_matches('/').to_string());
        let of_address = served_folder(run).map(|served| format!("{served}{}", route.prefix.trim_matches('/')));
        let inside: BTreeSet<String> = of_app.into_iter().chain(of_address).filter(|inside| !inside.is_empty()).collect();
        for inside in inside {
            let mut waiting = vec![(root.join(&inside), String::new())];
            while let Some((on_disk, below)) = waiting.pop() {
                // One that cannot be read is told by the look at its `.htaccess`.
                for entry in fs::read_dir(&on_disk).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())) {
                    waiting.push((entry.path(), format!("{below}{}/", entry.file_name().to_string_lossy())));
                }
                out.push(Place { on_disk, dir: format!("/{inside}/{below}"), addresses: vec![format!("{}{below}", route.prefix)] });
            }
        }
    }
    out
}

/// Whether `azproxy.json` keeps everybody out of all that begins with `address` (`/members/`), or lets only a preview link or a sign-in in.
fn is_shut(meta: &SiteMeta, address: &str) -> bool {
    let closes = |text: &String| Pattern::parse(text).is_ok_and(|pattern| pattern.text().strip_suffix('*').is_some_and(|start| address.starts_with(start)));
    meta.routes.deny.iter().chain(&meta.routes.preview_only).chain(meta.access.iter().flat_map(|access| &access.require)).any(closes)
}

fn refusal(what: &str, address: &str) -> Failure {
    let place = if address == "/" { "the whole site" } else { address };
    let rule = format!("\"access\": {{ \"mode\": \"{}\", \"require\": [\"{address}*\"] }}", MODE.word());
    Failure::new(exit::REFUSED, "pkg-closed", format!("{what} {place}. azproxy does not take over this protection, so everybody could open it. Write {rule} into azproxy.json, so that visitors sign in: {DOCS_URL}"))
}

/// Looks at the `.htaccess` of each folder that has something in the package of `folder`, at the ones above them, and at the ones of the folders that stay
/// across versions.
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
    let place = |on_disk: PathBuf, dir: &str| {
        let mut addresses = addresses(meta.run.as_ref(), dir);
        addresses.extend(meta.run.iter().flat_map(|_| sent_at(meta, dir)));
        Place { on_disk, dir: dir.to_string(), addresses }
    };
    let mut places: Vec<Place> = root.ancestors().skip(1).take_while(|dir| dir.starts_with(folder)).map(|dir| place(dir.to_path_buf(), "/")).collect();
    places.reverse();
    places.extend(inside.into_iter().map(|dir| place(root.join(&dir[1..]), dir)));
    places.extend(meta.run.iter().flat_map(|run| kept_folders(meta, run, &root)));
    // The last file that closes the whole site, until one below it opens it again.
    let mut whole = None;
    for Place { on_disk, dir, addresses } in places {
        let Some(address) = addresses.into_iter().find(|address| !is_shut(meta, address)) else { continue };
        let file = on_disk.join(FILE);
        let shown = file.strip_prefix(folder).unwrap_or(&file).display().to_string();
        match Says::of(&file, &shown, &dir) {
            Says::Open if dir == "/" => whole = None,
            Says::Open | Says::Nothing => {}
            Says::SignIn(line) => return Err(refusal(&format!("{line} asks for a password for"), &address)),
            Says::Unread => return Err(refusal(&format!("{shown} cannot be read or is too large, and it may close"), &address)),
            // Plugins and frameworks close their folders of scripts this way: of an app only a password counts.
            Says::Closed if meta.run.is_some() => {}
            Says::Closed if dir == "/" => whole = Some(shown),
            Says::Closed => return Err(refusal(&format!("{shown} closes"), &address)),
        }
    }
    whole.map_or(Ok(()), |shown| Err(refusal(&format!("{shown} closes"), "/")))
}

#[cfg(test)]
#[path = "closed_test.rs"]
mod tests;
