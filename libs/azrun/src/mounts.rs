//! The folders a version sees: the tree (the files of the version, read only), and the persistent folders of the site, which stay
//! between versions. A preview runs on what each folder says it wants: a copy that is thrown away (`copy`), an empty folder (`empty`), or
//! an empty folder with the live one behind it (`ro`): the pictures of the live site are shown, and the app of the preview cannot reach them,
//! since the engine has no folder that is read only. While no version of the site has been live or is announced as live, a preview uses the live
//! folders, so that the work of the installer stays.
//!
//! The persistent folders are made with mode 0750, and files get 0640 from the umask of the service. Where each site has a user of its own they belong to
//! it, and nobody else reads them; the runner does it as the site ([`crate::users`]).

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs,
    io::{self, Read},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use azlin_sdt::sitemeta_run::{MountSource, PreviewMode};
use azul_storage::beneath::{
    theirs::{self, Refused, Step},
    Kind,
};

use crate::{
    files::MOST_FILES,
    notes::{self, Notes},
    plan::{Mode, Plan},
    quota,
    users::SiteUser,
};

/// One folder of a version: the path on the machine and the path the guest sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountPath {
    pub guest: String,
    pub host: PathBuf,
    /// For a persistent folder: its name, quota in MiB and whether the gate keeps other users away while a job holds it.
    pub persist: Option<Persist>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Persist {
    pub name: String,
    pub quota_mb: u64,
    pub exclusive: bool,
    /// Every server of the network has the files of it: one that is not here may be on another one.
    pub everywhere: bool,
    /// The live folder of the site, which the quota check looks at (a preview's own copy is not checked).
    pub live: bool,
    /// The live folder behind the own one of a preview (`ro`): the static routes read from it what the own folder does not have. It is never
    /// given to the engine.
    pub behind: Option<PathBuf>,
}

/// The mode of a folder that the runner makes.
pub const PRIVATE: u32 = 0o750;

/// Makes a folder with mode 0750 (and its parents).
///
/// # Errors
///
/// The error of the file system.
pub fn make_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(PRIVATE).create(path)
}

/// Opens a folder that an app may write in. Every step of the runner in such a folder begins here.
///
/// The folder can be replaced by the app where the walls of the system do not hold. Example: the app of `shop` takes its empty folder `mounts/shop/uploads`
/// away and puts a link of that name there, to `mounts/bank/uploads`. A runner that follows the link gives `shop` the files of `bank` at the next start.
/// So a link in the place of the folder is refused. The folders above it belong to the runner, and an administrator may move those by a link.
///
/// # Errors
///
/// [`Refused::Another`] for a link or a file.
pub fn of_app(path: &Path) -> Result<theirs::Folder, Refused> {
    theirs::Folder::open_itself(path)
}

/// Makes a folder that an app may write in, unless it is there ([`make_private_dir`]), and opens it ([`of_app`]).
///
/// # Errors
///
/// The error of the file system, or a sentence for a link in the place of the folder.
pub fn made_for_app(path: &Path) -> io::Result<theirs::Folder> {
    // a link that leads to a folder counts as a folder here, so the look at it comes after
    make_private_dir(path)?;
    of_app(path).map_err(|refused| {
        let error = io::Error::from(refused);
        io::Error::new(error.kind(), format!("{}, so the app does not get it", error))
    })
}

/// The folder of a persistent mount of the live site: `home/mounts/SITE/NAME`, or `NAME@vN` for a mount whose scope is the version.
#[must_use]
pub fn live_folder(home: &Path, site: &str, name: &str, version: u64, per_version: bool) -> PathBuf {
    let leaf = if per_version { format!("{name}@v{version}") } else { name.to_string() };
    home.join("mounts").join(site).join(leaf)
}

/// The folder of a version while it runs: `home/apps/SITE/vN`. The runner alone writes there. The app gets two folders in it:
///
/// - [`own`]: it may write everything there (its home, temporary files, PHP sessions, the code that its engine compiled);
/// - [`given`]: it may read there (its secrets, its variables).
///
/// What the runner writes down for itself lies beside the two, for example which processes it started. So the app cannot put a link where the
/// runner writes, and cannot tell it to end a process of another site.
#[must_use]
pub fn run_dir(home: &Path, site: &str, version: u64) -> PathBuf {
    home.join("apps").join(site).join(format!("v{version}"))
}

/// The folder in the one of a running version that the app may write ([`run_dir`]).
#[must_use]
pub fn own(run_dir: &Path) -> PathBuf {
    run_dir.join("own")
}

/// The folder in the one of a running version that the app may read ([`run_dir`]).
#[must_use]
pub fn given(run_dir: &Path) -> PathBuf {
    run_dir.join("given")
}

/// Where the files go that were replaced or taken away in a folder that every server has ([`crate::files`]).
#[must_use]
pub fn old_folder(home: &Path, site: &str, name: &str) -> PathBuf {
    home.join("old").join(site).join(name)
}

/// The folder a preview works on, thrown away when it ends: `home/previews/SITE/vN/NAME`.
#[must_use]
pub fn preview_folder(home: &Path, site: &str, version: u64, name: &str) -> PathBuf {
    home.join("previews").join(site).join(format!("v{version}")).join(name)
}

/// Copies a folder, at most `max_bytes` of files and `max_entries` entries; a link is skipped. The app of the live site may change the folder
/// meanwhile: what is gone when its turn comes is skipped too.
///
/// # Errors
///
/// A sentence when the copy would pass a cap, or the error of the file system.
pub fn copy_tree(from: &Path, to: &Path, max_bytes: u64, max_entries: usize) -> Result<(), String> {
    let wrong = |at: &Path, error: &dyn std::fmt::Display| format!("{}: {error}", at.display());
    let too_many = |what: String| format!("{} holds more than {what}: the copy for a preview stops here", from.display());
    make_private_dir(to).map_err(|error| wrong(to, &error))?;
    let copy = of_app(to).map_err(|refused| wrong(to, &refused))?;
    let mut walk = of_app(from).and_then(|live| live.walk(max_entries)).map_err(|refused| wrong(from, &refused))?;
    let mut bytes = 0u64;
    while let Some(step) = walk.step() {
        let entry = match step {
            Step::Entry(entry) => entry,
            Step::Unreadable(at, error) => return Err(wrong(&from.join(at), &error)),
            Step::TooDeep(at) => return Err(wrong(&from.join(at), &"the folder lies too deep in the others")),
            Step::TooMany => return Err(too_many(format!("{max_entries} entries"))),
        };
        let target = to.join(&entry.path);
        let folders = entry.path.parent().into_iter().flatten();
        match entry.stat.kind {
            Kind::Dir => copy.below_made(&entry.path, PRIVATE).map(drop).map_err(|refused| wrong(&target, &refused))?,
            Kind::File => {
                let (mut file, stat) = match entry.folder.read(&entry.name) {
                    Err(Refused::Missing | Refused::Another) => continue,
                    file => file.map_err(|refused| wrong(&from.join(&entry.path), &refused))?,
                };
                bytes = bytes.saturating_add(stat.size);
                if bytes > max_bytes {
                    return Err(too_many(format!("{} MiB", max_bytes / (1024 * 1024))));
                }
                let mut made = copy.below_made(folders, PRIVATE).and_then(|at| at.new_file(&entry.name, 0o640)).map_err(|refused| wrong(&target, &refused))?;
                // No more than was counted, should the app write to it meanwhile.
                io::copy(&mut Read::by_ref(&mut file).take(stat.size), &mut made).map_err(|error| wrong(&target, &error))?;
            }
            Kind::Link | Kind::Fifo | Kind::Socket | Kind::Device | Kind::Other => {}
        }
    }
    Ok(())
}

/// Gives the live folders that this version uses to its site, with everything in them, where they still belong to the runner ([`SiteUser::folder`]). One that
/// is not there yet is made by [`prepare`].
///
/// # Errors
///
/// As [`SiteUser::folder`].
pub fn take_over(home: &Path, plan: &Plan) -> Result<(), String> {
    for mount in &plan.run.mounts {
        if let MountSource::Persist { name, version_scope, .. } = &mount.source {
            let live = live_folder(home, &plan.site, name, plan.version, *version_scope);
            if live.is_dir() {
                plan.user.folder(&live)?;
            }
        }
    }
    Ok(())
}

/// The folders of a version, made and filled as its mode says. `has_been_live` says whether the site has or had a live version, one that is
/// still starting among them.
///
/// # Errors
///
/// A sentence for a folder that cannot be made or copied.
pub fn prepare(home: &Path, plan: &Plan, has_been_live: bool, max_entries: usize) -> Result<Vec<MountPath>, String> {
    let mut paths = Vec::new();
    for mount in &plan.run.mounts {
        match &mount.source {
            MountSource::Tree => paths.push(MountPath { guest: mount.guest.clone(), host: plan.tree.clone(), persist: None }),
            MountSource::Persist { name, quota_mb, exclusive, preview, version_scope, everywhere } => {
                let live = live_folder(home, &plan.site, name, plan.version, *version_scope);
                let preview_run = plan.mode == Mode::Preview && has_been_live;
                // Whatever a preview writes or deletes, it is in a folder of its own.
                let host = if preview_run { preview_folder(home, &plan.site, plan.version, name) } else { live.clone() };
                let behind = (preview_run && *preview == PreviewMode::ReadOnly).then(|| live.clone());
                if preview_run {
                    plan.user.remove(&host).map_err(|error| format!("{}: {error}", host.display()))?;
                }
                plan.user.folder(&host)?;
                if preview_run && *preview == PreviewMode::Copy && live.is_dir() {
                    // it may not have belonged to its site yet
                    plan.user.folder(&live)?;
                    let _as = plan.user.put_on().map_err(|error| error.to_string())?;
                    copy_tree(&live, &host, quota_mb.saturating_mul(1024 * 1024), max_entries)?;
                }
                paths.push(MountPath { guest: mount.guest.clone(), host, persist: Some(Persist { name: name.clone(), quota_mb: *quota_mb, exclusive: *exclusive, everywhere: *everywhere, live: !preview_run, behind }) });
            }
        }
    }
    // The app reads here which of its folders are full. A folder of a preview has no quota.
    if paths.iter().any(|path| path.persist.as_ref().is_some_and(|persist| persist.live)) {
        let host = notes::full_folder(home, &plan.site);
        plan.user.folder(&host)?;
        paths.push(MountPath { guest: notes::GUEST_FULL.to_string(), host, persist: None });
    }
    Ok(paths)
}

/// Removes what a preview made (its copies and empty folders).
pub fn drop_preview(home: &Path, site: &str, version: u64, user: SiteUser) {
    let folder = home.join("previews").join(site).join(format!("v{version}"));
    for one in fs::read_dir(&folder).into_iter().flatten().flatten() {
        // drop: what stays here goes when a preview of this number starts again
        let _ = user.remove(&one.path());
    }
    // drop: a folder in it stayed, and goes as said above
    let _ = fs::remove_dir(&folder);
}

/// Makes the folder of the secrets of a version and writes one 0400 file for each. Returns the folder.
///
/// # Errors
///
/// A sentence for a folder or a file that cannot be written.
pub fn write_secrets(run_dir: &Path, plan: &Plan) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    plan.user.folder(&given(run_dir))?;
    let dir = given(run_dir).join("secrets");
    let _as = plan.user.put_on().map_err(|error| error.to_string())?;
    let _ = fs::remove_dir_all(&dir);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for (name, value) in &plan.secrets {
        let file = dir.join(name);
        fs::write(&file, value).map_err(|error| format!("{}: {error}", file.display()))?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o400)).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    // The names of the runner stand before the ones of the version.
    let mut own: Vec<(&str, String)> = plan.relay.iter().map(|relay| (crate::engine::DB_PASSWORD_ENV, relay.password.clone())).collect();
    own.extend(plan.outside.iter().flat_map(crate::outside::Outside::files));
    own.extend(crate::phpwire::prepend_for(plan).map(|text| (crate::phpwire::PREPEND_FILE, text)));
    own.extend(crate::phprouter::router_for(plan).map(|text| (crate::phprouter::ROUTER_FILE, text)));
    for (name, value) in own {
        let file = dir.join(name);
        let _ = fs::remove_file(&file);
        fs::write(&file, value).and_then(|()| fs::set_permissions(&file, fs::Permissions::from_mode(0o400))).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    // The folder is read by the guest, which runs as the user of its site: the files are mode 0400 (the guest reads them as the user that owns them) and the folder is not
    // reachable by anybody else.
    Ok(dir)
}

/// Removes the lock that SQLite leaves on a database when a process ends without letting it go. The engine has no file locks, so SQLite
/// locks with a folder named after the database (`NAME.lock`), and a process that the runner ended leaves it there: every later open waits
/// for the busy time and answers "database is locked". The caller holds every place of the gate of the site, so no process of the site has
/// a database open and a lock that is here is stale. Only an empty folder `NAME.lock` next to a file `NAME` that starts as a SQLite file goes.
/// Returns how many folders were removed.
#[must_use]
pub fn clear_stale_locks(paths: &[MountPath], user: SiteUser) -> usize {
    let mut removed = 0;
    let Ok(_as) = user.put_on() else { return removed };
    for path in paths.iter().filter(|path| path.persist.is_some()) {
        let Ok(folder) = of_app(&path.host) else { continue };
        for name in folder.names(MOST_FILES).map(|found| found.names).unwrap_or_default() {
            let Some(database) = name.to_str().and_then(|name| name.strip_suffix(".lock")) else { continue };
            if folder.look(&name).is_ok_and(|stat| stat.kind == Kind::Dir) && is_sqlite_file(&folder, database).is_some() && folder.remove_folder(&name).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// The SQLite files in the exclusive folders of a site, each with its length. A process of the engine that has a database open keeps the length
/// that the file had then: when another process has made it longer, every request of it fails until it starts again.
#[must_use]
pub fn databases(paths: &[MountPath], user: SiteUser) -> BTreeMap<PathBuf, u64> {
    let mut found = BTreeMap::new();
    let Ok(_as) = user.put_on() else { return found };
    for path in paths.iter().filter(|path| path.persist.as_ref().is_some_and(|persist| persist.exclusive)) {
        let Ok(folder) = of_app(&path.host) else { continue };
        for name in folder.names(MOST_FILES).map(|found| found.names).unwrap_or_default() {
            if let Some(length) = is_sqlite_file(&folder, &name) {
                found.insert(path.host.join(&name), length);
            }
        }
    }
    found
}

/// The length of the file `name` when it starts as a SQLite file.
fn is_sqlite_file(folder: &theirs::Folder, name: impl AsRef<OsStr>) -> Option<u64> {
    let (mut file, stat) = folder.read(name).ok()?;
    let mut head = [0u8; 16];
    file.read_exact(&mut head).ok()?;
    (&head == b"SQLite format 3\0").then_some(stat.size)
}

/// Whether a file (or a link) lies in the folder, however deep. A folder that is not there has none. One that cannot be read is an error:
/// nobody may take it for empty. After `max_entries` folders without a file, or very deep in it, it counts as one with files.
///
/// # Errors
///
/// The error of the file system.
pub fn has_files(folder: &Path, max_entries: usize) -> io::Result<bool> {
    let mut walk = match of_app(folder) {
        Err(Refused::Missing) => return Ok(false),
        folder => folder?.walk(max_entries)?,
    };
    while let Some(step) = walk.step() {
        match step {
            Step::Entry(entry) if entry.stat.kind == Kind::Dir => {}
            Step::Entry(_) | Step::TooDeep(_) | Step::TooMany => return Ok(true),
            Step::Unreadable(_, error) => return Err(error),
        }
    }
    Ok(false)
}

/// The quota check of every persistent folder of the live site. Returns what was found for each folder.
#[must_use]
pub fn check_quotas(home: &Path, site: &str, paths: &[MountPath], user: SiteUser, max_entries: usize) -> Vec<(String, quota::Check)> {
    let Ok(_as) = user.put_on() else { return Vec::new() };
    let live = paths.iter().filter_map(|path| path.persist.as_ref().filter(|persist| persist.live).map(|persist| (path, persist)));
    live.map(|(path, persist)| (persist.name.clone(), quota::check(&path.host, &Notes::of(home, site, &persist.name), persist.quota_mb, max_entries))).collect()
}

#[cfg(test)]
#[path = "mounts_test.rs"]
mod tests;
