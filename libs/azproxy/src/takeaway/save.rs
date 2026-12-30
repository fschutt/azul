//! Puts what [`super::look`] lists into one folder of its own, before anything on the server is deleted.
//!
//! On the disk of the server the files are linked and not copied, so that a server that is nearly full can let go of azproxy too; elsewhere they are
//! copied when there is room. The folder has a name with `.part` until it is whole. Whoever sees `DATE-TIME` without it may delete the rest.

use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
    timefmt::{size, utc},
};

use super::{below, earlier_of, folders_of, is_file, look, people, plain, places, secrets, trouble, version_of, Listing, Part, SiteHas};
use crate::store::{Store, SIGNED_FILE};

/// What stays free on a disk that files are copied to.
const LEAVE_FREE: u64 = 64 * 1024 * 1024;
/// The bytes that are copied at once.
const BLOCK: usize = 1024 * 1024;

/// What came of the files of one run.
#[derive(Default)]
struct Run {
    /// The paths of links, sockets and pipes, which are not kept, with the target of a link.
    others: Vec<String>,
}

impl Run {
    /// Copies the folder `from` to the new folder `to`. A link in it stays a link: `uploads/x -> /etc/shadow` does not bring /etc/shadow into the copy.
    fn tree(&mut self, from: &Path, to: &Path) -> Result<(), Failure> {
        let mut pending = vec![(from.to_path_buf(), to.to_path_buf())];
        while let Some((source, target)) = pending.pop() {
            folder(&target)?;
            for (name, kind) in entries_of_any_name(&source)? {
                let (here, there) = (source.join(&name), target.join(&name));
                if kind.is_dir() {
                    pending.push((here, there));
                } else if kind.is_file() {
                    file(&here, &there)?;
                } else {
                    let leads = if kind.is_symlink() { fs::read_link(&here).map_err(|error| trouble(&here, &error))?.display().to_string() } else { "no file".to_string() };
                    self.others.push(format!("{} -> {}", one_line(&here.display().to_string()), one_line(&leads)));
                }
            }
            // The names in a folder are on the disk only when the folder is.
            sync(&target)?;
        }
        Ok(())
    }
}

fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// The entries of a folder in an app's data: a name there can be any bytes.
fn entries_of_any_name(dir: &Path) -> Result<Vec<(std::ffi::OsString, fs::FileType)>, Failure> {
    fs::read_dir(dir)
        .and_then(|entries| entries.map(|entry| entry.and_then(|entry| Ok((entry.file_name(), entry.file_type()?)))).collect::<io::Result<Vec<_>>>())
        .map_err(|error| trouble(dir, &error))
}

fn folder(path: &Path) -> Result<(), Failure> {
    fs::DirBuilder::new().mode(0o700).create(path).map_err(|error| trouble(path, &error))
}

fn sync(dir: &Path) -> Result<(), Failure> {
    fs::File::open(dir).and_then(|dir| dir.sync_all()).map_err(|error| trouble(dir, &error))
}

/// The same file under a second name; a copy where the disk is another one or takes no more names for it.
fn file(from: &Path, to: &Path) -> Result<(), Failure> {
    if fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    // Any refusal of the link ends in a copy, and what is really wrong (no room, a disk that cannot be read) stops that.
    let mut source = fs::File::open(from).map_err(|error| trouble(from, &error))?;
    let meta = source.metadata().map_err(|error| trouble(from, &error))?;
    let looked = fs::symlink_metadata(from).map_err(|error| trouble(from, &error))?;
    if !meta.is_file() || !looked.is_file() || (meta.ino(), meta.dev()) != (looked.ino(), looked.dev()) {
        return Err(Failure::new(exit::FAILED, "link", format!("{} changed while it was read", from.display())));
    }
    let mut target = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(to).map_err(|error| trouble(to, &error))?;
    let mut buffer = vec![0u8; BLOCK];
    let mut copied = 0u64;
    loop {
        let read = io::Read::read(&mut source, &mut buffer).map_err(|error| trouble(from, &error))?;
        if read == 0 {
            break;
        }
        io::Write::write_all(&mut target, &buffer[..read]).map_err(|error| trouble(to, &error))?;
        copied += read as u64;
    }
    if copied != meta.len() {
        return Err(Failure::new(exit::FAILED, "short-copy", format!("{} has {} bytes and {copied} were read", from.display(), meta.len())));
    }
    target.sync_all().map_err(|error| trouble(to, &error))
}

/// The folder in what is kept for the websites of networks that the server went out of, each in the folder with the name of its network.
static NETWORKS_BEFORE: &str = "networks-before";

/// Where the website `site` goes in the folder `kept`.
fn place_of(kept: &Path, site: &SiteHas) -> PathBuf {
    site.from.map_or_else(|| kept.to_path_buf(), |from| kept.join(NETWORKS_BEFORE).join(from.to_string())).join(&site.host)
}

/// Whether there is room at `to` for what does not lie on the same disk.
fn room(listing: &Listing, parts: &[Part], to: &Path) -> Result<(), Failure> {
    let disk = |path: &Path| fs::metadata(path).map(|meta| meta.dev());
    let target = disk(to).map_err(|error| trouble(to, &error))?;
    // One that cannot be looked at counts as another disk: the check is then too strict, never too loose.
    let is_elsewhere = |path: PathBuf| !disk(&path).is_ok_and(|disk| disk == target);
    let mut needed = 0u64;
    for (site, part) in listing.sites.iter().filter_map(|site| Some((site, parts.iter().find(|part| part.from == site.from)?))) {
        if let Some((_, amount)) = site.version.filter(|_| is_elsewhere(part.store.room_root().join("sites"))) {
            needed = needed.saturating_add(amount.bytes);
        }
        let Some(runner) = &part.runner else { continue };
        for (name, amount) in &site.data {
            if is_elsewhere(runner.join("mounts").join(&site.host).join(name)) {
                needed = needed.saturating_add(amount.bytes);
            }
        }
        if site.replaced.files > 0 && is_elsewhere(runner.join("old").join(&site.host)) {
            needed = needed.saturating_add(site.replaced.bytes);
        }
    }
    if needed == 0 {
        return Ok(());
    }
    let free = azrun::files::free(to).ok_or_else(|| Failure::new(exit::FAILED, "disk", format!("the system does not say how much is free at {}", to.display())))?;
    if needed.saturating_add(LEAVE_FREE) > free {
        return Err(Failure::new(exit::FAILED, "disk", format!("{} lies on another disk with {} free, and {} have to go there", to.display(), size(free), size(needed))));
    }
    Ok(())
}

/// Saves everything that [`super::look`] lists below `to` and gives the folder: `to/DATE-TIME`. `None` for a server without a file to keep; then no folder is
/// made. The services must not run: a database in a file that is written to meanwhile would be kept half.
///
/// # Errors
///
/// Every failure leaves the server as it was: the part that was made is taken away again.
pub fn save(proxy: &Store, runner: Option<&Path>, to: &Path, now: u64) -> Result<Option<PathBuf>, Failure> {
    let (listing, parts) = (look(proxy, runner, None)?, folders_of(proxy, runner)?);
    if listing.has_nothing() {
        return Ok(None);
    }
    if let Some(parent) = to.parent() {
        perm::make_dir(parent, 0o755)?;
    }
    if below(to, &[])?.is_none() {
        folder(to)?;
    }
    let meta = fs::symlink_metadata(to).map_err(|error| trouble(to, &error))?;
    if meta.mode() & 0o077 != 0 {
        return Err(Failure::config("dir-too-open", format!("{} is open to other users: chmod 700 it", to.display())));
    }
    room(&listing, &parts, to)?;
    let stamp: String = utc(now).chars().map(|c| match c { ' ' => '-', ':' => '.', c => c }).collect();
    let taken = |name: &str| fs::symlink_metadata(to.join(name)).is_ok() || fs::symlink_metadata(to.join(format!("{name}.part"))).is_ok();
    let name = std::iter::once(stamp.clone()).chain((2..1000).map(|number| format!("{stamp}-{number}"))).find(|name| !taken(name)).ok_or_else(|| Failure::new(exit::FAILED, "exists", format!("{} is full of folders of this second", to.display())))?;
    let (part, whole) = (to.join(format!("{name}.part")), to.join(&name));
    folder(&part)?;
    let done = fill(&Kept { base: proxy.base_root(), runner, listing: &listing, whole: &whole, now }, &parts, &part).and_then(|()| fs::rename(&part, &whole).map_err(|error| trouble(&whole, &error))).and_then(|()| sync(to));
    if let Err(failure) = done {
        // The folder was made above and holds second names and copies: the originals are where they were.
        let left = if part.exists() { fs::remove_dir_all(&part).err() } else { None };
        return Err(match left {
            Some(error) => Failure { message: format!("{}. Part of a copy is left in {} ({error})", failure.message, part.display()), ..failure },
            None => failure,
        });
    }
    Ok(Some(whole))
}

/// What is kept from which server, and where it lies in the end.
struct Kept<'a> {
    /// The folder of the proxy.
    base: &'a Path,
    /// The home of the app runner.
    runner: Option<&'a Path>,
    listing: &'a Listing,
    whole: &'a Path,
    now: u64,
}

fn fill(kept: &Kept<'_>, parts: &[Part], part: &Path) -> Result<(), Failure> {
    let mut run = Run::default();
    if parts.len() > 1 {
        folder(&part.join(NETWORKS_BEFORE))?;
    }
    for of in parts {
        fill_from(of, kept.listing, part, &mut run)?;
    }
    if !run.others.is_empty() {
        perm::write_file(&part.join("not-kept.txt"), format!("{}\n", run.others.join("\n")).as_bytes(), 0o600, false)?;
    }
    perm::write_file(&part.join("PUT-BACK.txt"), how_to(kept, part, !run.others.is_empty()).as_bytes(), 0o600, false)?;
    sync(part)
}

/// Keeps the websites from the folder of one network.
fn fill_from(of: &Part, listing: &Listing, part: &Path, run: &mut Run) -> Result<(), Failure> {
    let (root, runner) = (of.store.room_root(), of.runner.as_deref());
    if let Some(from) = of.from {
        folder(&part.join(NETWORKS_BEFORE).join(from.to_string()))?;
    }
    let places = places(root, runner)?;
    for site in listing.sites.iter().filter(|site| site.from == of.from) {
        let to = place_of(part, site);
        folder(&to)?;
        let place = places.get(&site.host).and_then(|place| place.folder.as_deref());
        let version = place.map(version_of).transpose()?.flatten().and_then(|(_, name)| place.map(|from| from.join("versions").join(name)));
        if let Some(dir) = version {
            if is_file(&dir.join(SIGNED_FILE))? {
                file(&dir.join(SIGNED_FILE), &to.join("site.sdt"))?;
            } else {
                run.tree(&dir, &to.join("version"))?;
            }
        }
        if let Some(runner) = runner {
            for (folder, name) in [("mounts", "data"), ("old", "replaced")] {
                if let Some(from) = below(runner, &[folder, &site.host])? {
                    run.tree(&from, &to.join(name))?;
                }
            }
        }
        let keys = secrets(root, &site.host, place)?.keys;
        if !keys.is_empty() {
            folder(&to.join("keys"))?;
            for key in &keys {
                file(&root.join("secrets").join(&site.host).join(key), &to.join("keys").join(key))?;
            }
            sync(&to.join("keys"))?;
        }
        for (from, name) in place.map(people).transpose()?.unwrap_or_default() {
            file(&from, &to.join(name))?;
        }
        let earlier = earlier_of(root, &site.host, place)?;
        if !earlier.is_empty() {
            folder(&to.join("earlier"))?;
        }
        for (name, from) in &earlier {
            let to = to.join("earlier").join(name);
            folder(&to)?;
            for (from, name) in people(from)? {
                file(&from, &to.join(name))?;
            }
            sync(&to)?;
        }
        if !earlier.is_empty() {
            sync(&to.join("earlier"))?;
        }
        sync(&to)?;
    }
    match of.from {
        Some(from) => sync(&part.join(NETWORKS_BEFORE).join(from.to_string())).and_then(|()| sync(&part.join(NETWORKS_BEFORE))),
        None => Ok(()),
    }
}

/// The commands that put it back, for a person who reads the folder a year later.
fn how_to(kept: &Kept<'_>, part: &Path, others: bool) -> String {
    let Kept { base, runner, listing, whole, now } = *kept;
    let user_of = |folder: &Path| folder.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    // A service of the system has a folder and a user of the same name; one of a user has its files in his home.
    let of_the_system = base.starts_with("/var/lib");
    // The folder of the network that the server is in when the files come back. `now` is a link that the service itself can change, so nobody but the user of the
    // service goes through it: the commands read a file as root and hand its text over.
    let root = base.join(crate::store::rooms::NOW).display().to_string();
    let as_user = |folder: &Path| if of_the_system { format!("runuser -u {} -- ", user_of(folder)) } else { String::new() };
    let as_service = as_user(base);
    let make = |folders: &str| format!("  {as_service}install -d -m 0700 {folders}\n");
    let put = |from: &str, to: &str| format!("  {as_service}sh -c 'umask 077; cat > \"$1\"' sh {to} < {from}\n");
    let mut text = format!(
        "This is what azproxy kept when it was taken away from this server on {} UTC.\n\nTo put a website back, install azproxy on a server first (azproxy install USER@HOST, with --runner for a website with an app). Copy this\nfolder there, go into it and run the commands of the website{}, in this order.\n",
        utc(now),
        if of_the_system { " as root" } else { "" }
    );
    if runner.is_some() && listing.sites.iter().any(|site| site.from.is_none() && !site.data.is_empty()) {
        text.push_str(&format!("\nFirst, for the files of the apps: the name of the network that the server is in now\n  network=$({as_service}readlink {root}); network=${{network##*/}}\n"));
    }
    for site in &listing.sites {
        let host = &site.host;
        text.push_str(&format!("\n== {}\n{}\n", site.label(), site.kept_text()));
        if let Some(from) = site.from {
            text.push_str(&format!("  # it lies in {NETWORKS_BEFORE}/{from}/{host}. The server had gone out of that network, so nothing puts it back by itself\n"));
            continue;
        }
        if !site.keys.is_empty() {
            text.push_str("  # the keys of the app; in a network on every server\n");
            text.push_str(&make(&format!("{root}/secrets {root}/secrets/{host}")));
            text.push_str(&format!("  tar -C {host}/keys -cf - . | {as_service}tar -C {root}/secrets/{host} -xf -\n"));
        }
        if let Some(runner) = runner.filter(|_| !site.data.is_empty()) {
            let (own, home) = (as_user(runner), runner.display());
            let at = format!("{home}/networks/\"$network\"");
            text.push_str(&format!("  # the files of the app\n  {own}install -d -m 0750 {home}/networks {at} {at}/mounts {at}/mounts/{host}\n  tar -C {host}/data -cf - . | {own}tar -C {at}/mounts/{host} -xf -\n  {own}find {at}/mounts/{host} -type d -exec chmod 0750 {{}} +\n  {own}find {at}/mounts/{host} -type f -exec chmod 0640 {{}} +\n"));
        }
        if site.access {
            text.push_str("  # how visitors sign in, before the deploy: without it the website would be open, and its visitors would be strangers to the app\n");
            text.push_str(&make(&format!("{root}/sites {root}/sites/{host} {root}/sites/{host}/visitor")));
            text.push_str(&put(&format!("{host}/access.txt"), &format!("{root}/sites/{host}/visitor/access.txt")));
        }
        if site.version.is_some() {
            text.push_str(&how_to_deploy(site, whole, part.join(host).join("site.sdt").is_file(), of_the_system));
        }
        if site.visitors {
            text.push_str("  # the visitors with their passkeys, after the deploy\n");
            text.push_str(&make(&format!("{root}/sites/{host}/visitor")));
            text.push_str(&put(&format!("{host}/visitors.txt"), &format!("{root}/sites/{host}/visitor/visitors.txt")));
        }
        if !site.earlier.is_empty() {
            text.push_str(&format!("  # {host}/earlier holds the visitors and the sign-in of the times before the website was taken away and came again. Nothing uses them\n"));
        }
        if !site.passwords.is_empty() {
            text.push_str(&format!("  # these passwords were not kept, give them again: {}\n  azproxy set --site {host} --secret NAME --network NETWORK\n", site.passwords.iter().map(|name| plain(name)).collect::<Vec<_>>().join(", ")));
        }
        if site.certificate {
            text.push_str(&format!("  # the certificate was not kept, ask for a new one\n  azproxy cert {host} --acme --accept-terms\n"));
        }
    }
    if others {
        text.push_str("\nnot-kept.txt names the links in the folders of the apps. A link is not kept.\n");
    }
    text
}

fn how_to_deploy(site: &SiteHas, whole: &Path, signed: bool, of_the_system: bool) -> String {
    let host = &site.host;
    if !signed {
        return format!("  # the server had no signed file of the website: {host}/version holds its pages as they were served. Deploy the folder that it was made from\n");
    }
    format!("  # the website, on your own computer\n  scp {}@SERVER:{}/{host}/site.sdt {host}.sdt\n  azproxy deploy {host}.sdt --site {host}\n", if of_the_system { "root" } else { "USER" }, whole.display())
}

#[cfg(test)]
#[path = "save_test.rs"]
mod tests;
