//! The backups of a database on the other servers of its network. Each server whose site uses the database of another one asks that one every
//! hour for the list of its backups, and takes the newest that it does not have. So a server that is lost takes neither the shop nor its last
//! backups along. A copy is only kept: nothing here reads from it, and nothing moves over to it by itself.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azdrive_cli::tools::perm;
use azlin_sdt::text::hex;
use azul_crypto::hash::{HashAlg, Hasher};

use super::{valid_backup, Backup, BASE};
use crate::{
    peers::{
        channel::{Channel, Kind, PIECE},
        hub::Hub,
        pipe,
    },
    relay::{backend::TlsMode, store::load_config},
    store::{valid_site_name, Store},
};

/// The days that are kept, with all their files: the newest that have one. Days and not files, or seven presses of "Back up now" would push
/// the week out.
pub const KEEP_DAYS: usize = 7;
/// The first look after the start, and the time between two.
const FIRST: Duration = Duration::from_secs(120);
const EVERY: Duration = Duration::from_secs(3_600);
/// The most bytes of a list.
const MOST_LIST: u64 = 256 * 1024;
/// The bytes of a second: a backup goes out beside the visitors, not before them.
const RATE: u64 = 20 * 1024 * 1024;
/// What stays free on the disk whatever a backup needs.
const FREE_LEAST: u64 = 4 * 1024 * 1024 * 1024;
static INDEX: &str = "index";

// ---- the server of the database ----

fn refuse(channel: &mut Channel, why: &str) -> io::Result<()> {
    channel.send(Kind::Reply, format!("refused {why}").as_bytes())?;
    channel.send(Kind::End, b"")
}

/// The folder of the backups of `site` in `base`, when its database is lent to the other servers.
fn lent(hub: &Hub, base: &Path, site: &str) -> Option<PathBuf> {
    let good = hub.shares_apps() && valid_site_name(site) && pipe::address_here(hub.store_root(), site).is_ok();
    good.then(|| base.join("backups").join(site))
}

/// Answers `backups SITE`: the list of the backups.
pub(crate) fn say_list(hub: &Arc<Hub>, channel: &mut Channel, site: &str) -> io::Result<()> {
    list_from(hub, channel, Path::new(BASE), site)
}

fn list_from(hub: &Hub, channel: &mut Channel, base: &Path, site: &str) -> io::Result<()> {
    let Some(folder) = lent(hub, base, site) else { return refuse(channel, &format!("it lends no database of {site}")) };
    let text = perm::read_capped(&folder.join(INDEX), MOST_LIST).unwrap_or_default();
    channel.send(Kind::Reply, b"ok")?;
    for piece in text.chunks(PIECE) {
        channel.send(Kind::Data, piece)?;
    }
    channel.send(Kind::End, b"")
}

/// Answers `backup SITE NAME`: the bytes of the file.
pub(crate) fn say_file(hub: &Arc<Hub>, channel: &mut Channel, site: &str, name: &str) -> io::Result<()> {
    file_from(hub, channel, Path::new(BASE), site, name)
}

fn file_from(hub: &Hub, channel: &mut Channel, base: &Path, site: &str, name: &str) -> io::Result<()> {
    let opened = lent(hub, base, site).filter(|_| valid_backup(name)).and_then(|folder| File::open(folder.join(name)).ok());
    let Some(mut file) = opened else { return refuse(channel, "it has no such backup") };
    channel.send(Kind::Reply, b"ok")?;
    let (started, mut sent) = (Instant::now(), 0u64);
    let mut buffer = vec![0u8; PIECE];
    loop {
        // An error in the middle ends the link: the other side sees that it has a part.
        let count = file.read(&mut buffer)?;
        if count == 0 {
            return channel.send(Kind::End, b"");
        }
        channel.send(Kind::Data, &buffer[..count])?;
        sent += count as u64;
        let due = Duration::from_millis(sent.saturating_mul(1_000) / RATE);
        if let Some(early) = due.checked_sub(started.elapsed()) {
            thread::sleep(early);
        }
    }
}

// ---- the other servers ----

fn folder_of(root: &Path, site: &str) -> PathBuf {
    root.join("copies").join(site)
}

/// The copies that the proxy of `root` holds of a site's backups, the newest first.
#[must_use]
pub fn held(root: &Path, site: &str) -> Vec<Backup> {
    let folder = folder_of(root, site);
    let text = perm::read_capped(&folder.join(INDEX), MOST_LIST).unwrap_or_default();
    let mut list = Backup::list(&String::from_utf8_lossy(&text));
    list.retain(|copy| fs::metadata(folder.join(&copy.name)).is_ok_and(|meta| meta.is_file() && meta.len() == copy.bytes));
    list
}

/// Deletes the copies of a site's backups: its database was removed, and the owner said that its backups go too. With `from` only the ones
/// that are not older than this backup: older ones are of another database, one that was lost with its server for example, and may be the last
/// there are. Returns what is left.
///
/// # Errors
///
/// A sentence when a file could not be deleted.
pub fn forget(root: &Path, site: &str, from: Option<&str>) -> Result<Vec<Backup>, String> {
    if !valid_site_name(site) {
        return Err(format!("{site:?} is not a host name"));
    }
    let failed = |error: io::Error| format!("the copies of the backups of {site} are not deleted: {error}");
    let folder = folder_of(root, site);
    let (left, gone): (Vec<Backup>, Vec<Backup>) = held(root, site).into_iter().partition(|copy| from.is_some_and(|from| copy.name.as_str() < from));
    if left.is_empty() {
        return match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed(error)),
            _ => Ok(left),
        };
    }
    write_index(&folder, &left)?;
    gone.iter().try_for_each(|copy| fs::remove_file(folder.join(&copy.name))).map_err(failed)?;
    Ok(left)
}

/// How many of the files, the newest first, are of the newest [`KEEP_DAYS`] days.
fn of_the_last_days(list: &[Backup]) -> usize {
    let mut days: Vec<&str> = Vec::new();
    list.iter()
        .take_while(|backup| {
            let day = &backup.name[..10];
            if !days.contains(&day) {
                days.push(day);
            }
            days.len() <= KEEP_DAYS
        })
        .count()
}

/// The bytes that are free where `path` is; nothing is known on an error.
#[cfg(target_os = "linux")]
fn free_at(path: &Path) -> Option<u64> {
    let seen = rustix::fs::statvfs(path).ok()?;
    seen.f_bavail.checked_mul(seen.f_frsize)
}

#[cfg(not(target_os = "linux"))]
fn free_at(_: &Path) -> Option<u64> {
    None
}

/// Another server that has the backups.
trait Source {
    fn list(&self) -> io::Result<String>;
    fn file(&self, name: &str) -> io::Result<Box<dyn Read + '_>>;
}

struct Linked {
    way: pipe::Way,
    site: String,
}

impl Source for Linked {
    fn list(&self) -> io::Result<String> {
        let mut text = String::new();
        self.way.begin(&format!("backups {}", self.site))?.1.take(MOST_LIST).read_to_string(&mut text)?;
        Ok(text)
    }

    fn file(&self, name: &str) -> io::Result<Box<dyn Read + '_>> {
        Ok(Box::new(self.way.begin(&format!("backup {} {name}", self.site))?.1))
    }
}

/// Takes one file, whole and with the hash of its list, or nothing.
fn take(folder: &Path, source: &dyn Source, want: &Backup) -> io::Result<()> {
    let part = folder.join(format!("{}.part", want.name));
    let result = (|| {
        let mut from = source.file(&want.name)?.take(want.bytes.saturating_add(1));
        let mut to = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&part)?;
        let mut hash = Hasher::new(HashAlg::Sha256);
        let (mut buffer, mut count) = (vec![0u8; PIECE], 0u64);
        loop {
            let read = from.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            count += read as u64;
            hash.update(&buffer[..read]);
            to.write_all(&buffer[..read])?;
        }
        if count != want.bytes || hex(&hash.finalize().bytes) != want.sha256 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} is not the file of the list", want.name)));
        }
        to.sync_all()?;
        fs::rename(&part, folder.join(&want.name))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// One look at the server of the database: takes the newest backups that are not here and lets old ones go. Returns how many came.
///
/// A copy goes only when the other server itself has older ones, for then it is one of a row that goes on there. A server that was set up
/// anew under its old name begins such a row with an empty database: the copies of the one that was lost are older than everything it has,
/// and stay. A copy whose name is held is never taken again: a file that was damaged there would lie over the good one.
fn round(root: &Path, site: &str, source: &dyn Source, free: &dyn Fn(&Path) -> Option<u64>) -> Result<usize, String> {
    let said = |error: io::Error| error.to_string();
    let list = Backup::list(&source.list().map_err(said)?);
    if list.is_empty() {
        return Ok(0);
    }
    let folder = folder_of(root, site);
    perm::make_private_dir(&root.join("copies")).map_err(|failure| failure.message)?;
    perm::make_private_dir(&folder).map_err(|failure| failure.message)?;
    let mut have = held(root, site);
    let mut came = 0;
    // The newest first: when the disk or the time does not last, it is the one that counts.
    for want in &list[..of_the_last_days(&list)] {
        if have.iter().any(|copy| copy.name == want.name) {
            continue;
        }
        if free(&folder).is_some_and(|free| free < want.bytes.saturating_add(FREE_LEAST)) {
            return Err(format!("no copy of the backup {} of {site}: the disk is nearly full", want.name));
        }
        take(&folder, source, want).map_err(said)?;
        have.push(want.clone());
        have.sort_by(|a, b| b.name.cmp(&a.name));
        came += 1;
        write_index(&folder, &have)?;
    }
    let oldest = list.last().map(|backup| backup.name.clone()).unwrap_or_default();
    let (stay, old): (Vec<Backup>, Vec<Backup>) = have.split_off(of_the_last_days(&have)).into_iter().partition(|copy| copy.name < oldest);
    have.extend(stay);
    if !old.is_empty() {
        write_index(&folder, &have)?;
        for one in old {
            let _ = fs::remove_file(folder.join(one.name));
        }
    }
    Ok(came)
}

fn write_index(folder: &Path, have: &[Backup]) -> Result<(), String> {
    let text: String = have.iter().map(|one| format!("{}\n", one.line())).collect();
    perm::write_file(&folder.join(INDEX), text.as_bytes(), 0o600, true).map_err(|failure| failure.message)
}

/// The sites of this server whose database is on another one, with the name of that server.
fn elsewhere(store: &Store) -> Vec<(String, String)> {
    let names = fs::read_dir(store.root().join("sites")).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok()).filter(|name| valid_site_name(name));
    let mut found: Vec<(String, String)> = names
        .filter_map(|site| match load_config(&store.site(&site).ok()?.relay_dir()).ok()?.tls {
            TlsMode::Link(link) => Some((site, link.server)),
            _ => None,
        })
        .collect();
    found.sort();
    found
}

/// Looks every hour, until `stop`. What goes wrong with a site is said once.
pub fn run(store: &Store, stop: &AtomicBool, log: &mut dyn FnMut(&str)) {
    let store = Store::new(store.proxy_root());
    let mut next = Instant::now() + FIRST;
    let mut said: BTreeMap<String, String> = BTreeMap::new();
    while !stop.load(Ordering::SeqCst) {
        if Instant::now() < next {
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        for (site, server) in elsewhere(&store) {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let result = pipe::way(store.root(), &server).and_then(|way| round(store.root(), &site, &Linked { way, site: site.clone() }, &free_at));
            let why = match result {
                Ok(0) => String::new(),
                Ok(count) => {
                    log(&format!("{count} backups of {site} came from {server}"));
                    String::new()
                }
                Err(why) => why,
            };
            let before = said.insert(site.clone(), why.clone()).unwrap_or_default();
            if !why.is_empty() && why != before {
                log(&format!("no backup of {site} from {server}: {why}"));
            }
        }
        next = Instant::now() + EVERY;
    }
}

#[cfg(test)]
#[path = "copies_test.rs"]
mod tests;
