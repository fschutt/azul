//! The folders a version sees: the tree (the files of the version, read only), and the persistent folders of the site, which stay
//! between versions. A preview runs on what each folder says it wants: a copy that is thrown away (`copy`), an empty folder (`empty`), or
//! an empty folder with the live one behind it (`ro`): the pictures of the live site are shown, and the app of the preview cannot reach them,
//! since the engine has no folder that is read only. While no version of the site has been live or is announced as live, a preview uses the live
//! folders, so that the work of the installer stays.
//!
//! The persistent folders are made with mode 0750 and files get 0640 from the umask of the service, so the proxy, which is in the
//! group of the runner, reads the uploads and nobody else does. The guest has no chmod; the folders are as the host made them.

use std::{
    collections::BTreeMap,
    fs,
    io,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use azlin_sdt::sitemeta_run::{MountSource, PreviewMode};

use crate::{
    plan::{Mode, Plan},
    quota,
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

/// Makes a folder with mode 0750 (and its parents).
///
/// # Errors
///
/// The error of the file system.
pub fn make_private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o750).create(path)
}

/// The folder of a persistent mount of the live site: `home/mounts/SITE/NAME`, or `NAME@vN` for a mount whose scope is the version.
#[must_use]
pub fn live_folder(home: &Path, site: &str, name: &str, version: u64, per_version: bool) -> PathBuf {
    let leaf = if per_version { format!("{name}@v{version}") } else { name.to_string() };
    home.join("mounts").join(site).join(leaf)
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

/// Copies a folder, at most `max_bytes` of files and `max_entries` entries; a link is skipped.
///
/// # Errors
///
/// A sentence when the copy would pass a cap, or the error of the file system.
pub fn copy_tree(from: &Path, to: &Path, max_bytes: u64, max_entries: usize) -> Result<(), String> {
    let mut bytes = 0u64;
    let mut entries = 0usize;
    let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, target)) = pending.pop() {
        make_private_dir(&target).map_err(|error| format!("{}: {error}", target.display()))?;
        let Ok(read) = fs::read_dir(&source) else { continue };
        for entry in read.flatten() {
            entries += 1;
            if entries > max_entries {
                return Err(format!("{} holds more than {max_entries} entries: the copy for a preview stops here", from.display()));
            }
            let Ok(kind) = entry.file_type() else { continue };
            let destination = target.join(entry.file_name());
            if kind.is_dir() {
                pending.push((entry.path(), destination));
            } else if kind.is_file() {
                bytes += entry.metadata().map_or(0, |meta| meta.len());
                if bytes > max_bytes {
                    return Err(format!("{} holds more than {} MiB: the copy for a preview stops here", from.display(), max_bytes / (1024 * 1024)));
                }
                fs::copy(entry.path(), &destination).map_err(|error| format!("{}: {error}", destination.display()))?;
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
                if preview_run && *preview == PreviewMode::Copy {
                    let _ = fs::remove_dir_all(&host);
                    if live.is_dir() {
                        copy_tree(&live, &host, quota_mb.saturating_mul(1024 * 1024), max_entries)?;
                    }
                } else if preview_run {
                    let _ = fs::remove_dir_all(&host);
                }
                make_private_dir(&host).map_err(|error| format!("{}: {error}", host.display()))?;
                paths.push(MountPath { guest: mount.guest.clone(), host, persist: Some(Persist { name: name.clone(), quota_mb: *quota_mb, exclusive: *exclusive, everywhere: *everywhere, live: !preview_run, behind }) });
            }
        }
    }
    Ok(paths)
}

/// Removes what a preview made (its copies and empty folders).
pub fn drop_preview(home: &Path, site: &str, version: u64) {
    let _ = fs::remove_dir_all(home.join("previews").join(site).join(format!("v{version}")));
}

/// Makes the folder of the secrets of a version and writes one 0400 file for each. Returns the folder.
///
/// # Errors
///
/// A sentence for a folder or a file that cannot be written.
pub fn write_secrets(run_dir: &Path, plan: &Plan) -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;
    let dir = run_dir.join("secrets");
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
    // The folder is read by the guest, which runs as the service user: the files are mode 0400 (the guest reads them as the user that owns them) and the folder is not
    // reachable by anybody else.
    Ok(dir)
}

/// Removes the lock that SQLite leaves on a database when a process ends without letting it go. The engine has no file locks, so SQLite
/// locks with a folder named after the database (`NAME.lock`), and a process that the runner ended leaves it there: every later open waits
/// for the busy time and answers "database is locked". The caller holds every place of the gate of the site, so no process of the site has
/// a database open and a lock that is here is stale. Only an empty folder `NAME.lock` next to a file `NAME` that starts as a SQLite file goes.
/// Returns how many folders were removed.
#[must_use]
pub fn clear_stale_locks(paths: &[MountPath]) -> usize {
    let mut removed = 0;
    for path in paths.iter().filter(|path| path.persist.is_some()) {
        let Ok(entries) = fs::read_dir(&path.host) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".lock").filter(|stem| !stem.is_empty()) else { continue };
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) && is_sqlite_file(&path.host.join(stem)) && fs::remove_dir(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// The SQLite files in the exclusive folders of a site, each with its length. A process of the engine that has a database open keeps the length
/// that the file had then: when another process has made it longer, every request of it fails until it starts again.
#[must_use]
pub fn databases(paths: &[MountPath]) -> BTreeMap<PathBuf, u64> {
    let exclusive = paths.iter().filter(|path| path.persist.as_ref().is_some_and(|persist| persist.exclusive));
    let files = exclusive.filter_map(|path| fs::read_dir(&path.host).ok()).flat_map(|entries| entries.flatten().map(|entry| entry.path()));
    files.filter(|file| is_sqlite_file(file)).filter_map(|file| fs::metadata(&file).ok().map(|meta| (file, meta.len()))).collect()
}

fn is_sqlite_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_ok() && &head == b"SQLite format 3\0"
}

/// Whether a file (or a link) lies in the folder, however deep. A folder that is not there has none. One that cannot be read is an error:
/// nobody may take it for empty. After `max_entries` folders without a file it counts as one with files.
///
/// # Errors
///
/// The error of the file system.
pub fn has_files(folder: &Path, max_entries: usize) -> io::Result<bool> {
    let mut pending = vec![folder.to_path_buf()];
    let mut seen = 0usize;
    while let Some(at) = pending.pop() {
        let entries = match fs::read_dir(&at) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            seen += 1;
            if entry.file_type()?.is_dir() && seen <= max_entries {
                pending.push(entry.path());
            } else if entry.file_name() != quota::FULL_MARKER && entry.file_name() != crate::files::MARK {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The quota check of every persistent folder of the live site. Returns the marker state of each folder.
#[must_use]
pub fn check_quotas(paths: &[MountPath], max_entries: usize) -> Vec<(String, quota::Check)> {
    paths.iter().filter_map(|path| path.persist.as_ref().filter(|persist| persist.live).map(|persist| (persist.name.clone(), quota::check(&path.host, persist.quota_mb, max_entries)))).collect()
}

#[cfg(test)]
#[path = "mounts_test.rs"]
mod tests;
