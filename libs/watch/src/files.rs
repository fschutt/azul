//! The files of a Linux server that say who may do what on it, and what runs there.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher as _},
    io::Read,
    path::{Path, PathBuf},
};

use azul_crypto::hash::{HashRole, Hasher};

use crate::{
    hex,
    item::{Item, Items, Kind, Mark},
    share::{Found, Shared, Shares, Whose},
};

/// The most bytes of a settings file that are read, and of a program.
const MOST_FILE: u64 = 4 << 20;
const MOST_PROGRAM: u64 = 512 << 20;
/// The most names of one folder that are read.
const MOST_NAMES: usize = 4_096;
/// The items of one place that are kept: all of them are of the account that the place belongs to.
static PLACE: Shares = Shares { root: 4_096, account: 512, accounts: 512 };
/// How deep a folder is read: `multi-user.target.wants/x.service`.
const DEPTH: usize = 2;
/// The groups whose members have rights.
static GROUPS: [&str; 10] = ["root", "sudo", "wheel", "admin", "adm", "docker", "lxd", "shadow", "disk", "systemd-journal"];

/// What a place holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Holds {
    /// Each file is one item.
    Files(Kind),
    /// Units of systemd: each file is a service, or a timer when its name says so.
    Units,
    /// Lines with the keys that may sign in.
    Keys,
    Accounts,
    Groups,
}

/// A file or a folder that is looked at.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub path: PathBuf,
    pub holds: Holds,
}

impl Place {
    /// Whether an item is one of this place.
    #[must_use]
    pub fn is_of_here(&self, item: &Item) -> bool {
        let is_below = Path::new(&item.name).starts_with(&self.path);
        match self.holds {
            Holds::Files(kind) => item.kind == kind && is_below,
            Holds::Units => matches!(item.kind, Kind::Service | Kind::Timer) && is_below,
            // PATH DIGEST
            Holds::Keys => item.kind == Kind::Key && item.name.starts_with(&*self.path.to_string_lossy()),
            Holds::Accounts => item.kind == Kind::User,
            Holds::Groups => item.kind == Kind::Group,
        }
    }
}

/// The places of a server. `root` is `/`, and a folder in the tests.
#[must_use]
pub fn places(root: &Path, home: Option<&Path>, programs: &[PathBuf], key_files: &[PathBuf]) -> Vec<Place> {
    let place = |path: PathBuf, holds| Place { path, holds };
    let system = |path: &str, holds| place(root.join(path), holds);
    let mut out = vec![
        system("etc/systemd/system", Holds::Units),
        system("etc/systemd/user", Holds::Units),
        system("usr/lib/systemd/system", Holds::Units),
        system("usr/local/lib/systemd/system", Holds::Units),
        system("etc/passwd", Holds::Accounts),
        system("etc/group", Holds::Groups),
        system("etc/ssh/sshd_config", Holds::Files(Kind::Sshd)),
        system("etc/ssh/sshd_config.d", Holds::Files(Kind::Sshd)),
        system("etc/sudoers", Holds::Files(Kind::Sudo)),
        system("etc/sudoers.d", Holds::Files(Kind::Sudo)),
        system("root/.ssh/authorized_keys", Holds::Keys),
    ];
    for path in ["etc/crontab", "etc/cron.d", "etc/cron.hourly", "etc/cron.daily", "etc/cron.weekly", "etc/cron.monthly", "var/spool/cron/crontabs"] {
        out.push(system(path, Holds::Files(Kind::Cron)));
    }
    for path in ["etc/ld.so.preload", "etc/profile", "etc/profile.d", "etc/bash.bashrc", "etc/environment", "etc/rc.local", "etc/pam.d", "etc/ssh/sshrc"] {
        out.push(system(path, Holds::Files(Kind::Login)));
    }
    if let Some(home) = home {
        out.push(place(home.join(".ssh/authorized_keys"), Holds::Keys));
        out.push(place(home.join(".config/systemd/user"), Holds::Units));
        for name in [".profile", ".bashrc", ".bash_profile", ".bash_login", ".zshenv", ".zshrc", ".ssh/rc", ".ssh/environment"] {
            out.push(place(home.join(name), Holds::Files(Kind::Login)));
        }
    }
    out.extend(key_files.iter().map(|path| place(path.clone(), Holds::Keys)));
    out.extend(programs.iter().map(|path| place(path.clone(), Holds::Files(Kind::Program))));
    out
}

/// What the file system says about a file besides its content.
struct About {
    mode: u32,
    owner: u32,
    changed: i64,
}

#[cfg(unix)]
fn about(meta: &fs::Metadata) -> About {
    use std::os::unix::fs::MetadataExt;
    About { mode: meta.mode() & 0o7777, owner: meta.uid(), changed: meta.ctime().saturating_mul(1_000_000_000).saturating_add(meta.ctime_nsec()) }
}

#[cfg(not(unix))]
fn about(_: &fs::Metadata) -> About {
    About { mode: 0, owner: 0, changed: 0 }
}

/// The number of the account that a file belongs to.
#[must_use]
pub fn owner(meta: &fs::Metadata) -> u32 {
    about(meta).owner
}

/// What changes with a change of a file or a folder: its number, the time of the kernel, its size.
///
/// The kernel counts this time in steps of up to 10 ms. Example: `one` is written and read, and 2 ms later `two` is written over it. The size is the same
/// and the time may be the same, so the stamp is too. That is why the watch reads a place that changed once more with its next look.
pub type Stamp = (u64, i64, u64);

/// A file that changed so many milliseconds ago can change again without another stamp. It is far more than one step of the time of a kernel.
const FRESH_MS: u64 = 1_000;

/// Whether the next change can leave the stamp as it is.
#[must_use]
pub fn is_fresh(stamp: &PlaceStamp, now_ms: u64) -> bool {
    u64::try_from(stamp.latest / 1_000_000).is_ok_and(|changed| changed.saturating_add(FRESH_MS) > now_ms)
}

/// The stamp of a place. A folder does not change when a file in it is written in its place, for example when `/etc/sudoers.d/90-admin` gets one more line,
/// so the stamps of the files in it are here too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceStamp {
    own: Stamp,
    /// The latest time of them all.
    latest: i64,
    /// The sum of a digest of each file below, so their order does not count.
    below: u64,
}

/// The stamp of the file; `None` when it does not exist.
#[must_use]
pub fn stamp(path: &Path) -> Option<Stamp> {
    fs::metadata(path).ok().map(|meta| stamp_of(&meta))
}

fn stamp_of(meta: &fs::Metadata) -> Stamp {
    #[cfg(unix)]
    let number = std::os::unix::fs::MetadataExt::ino(meta);
    #[cfg(not(unix))]
    let number = 0;
    (number, about(meta).changed, meta.len())
}

/// The stamp of a place; `None` when it does not exist. This is asked with each look, so it reads no content: about 1 ms for the 450 names of a server.
#[must_use]
pub fn place_stamp(place: &Place) -> Option<PlaceStamp> {
    let meta = fs::metadata(&place.path).ok()?;
    let own = stamp_of(&meta);
    let mut stamp = PlaceStamp { own, latest: own.1, below: 0 };
    if meta.is_dir() {
        // whoever can fill a folder does not make each look long: what is behind that is found by the word of the kernel, or when the place is read again
        let mut names = MOST_NAMES;
        stamp_below(&place.path, DEPTH, place.holds, &mut names, &mut stamp);
    }
    Some(stamp)
}

/// Adds the files that [`look`] reads. A link counts itself, and not what it leads to.
fn stamp_below(path: &Path, depth: usize, holds: Holds, names: &mut usize, stamp: &mut PlaceStamp) {
    for entry in fs::read_dir(path).into_iter().flatten().flatten() {
        let Some(left) = names.checked_sub(1) else { return };
        *names = left;
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_folder && holds == Holds::Units && !is_unit(&entry.file_name().to_string_lossy()) {
            continue;
        }
        // drop: a file that went away in between, which the next look sees
        let Ok(meta) = entry.metadata() else { continue };
        let of_file = stamp_of(&meta);
        let mut hasher = DefaultHasher::new();
        (entry.file_name(), of_file).hash(&mut hasher);
        stamp.below = stamp.below.wrapping_add(hasher.finish());
        stamp.latest = stamp.latest.max(of_file.1);
        if is_folder && depth > 1 {
            stamp_below(&entry.path(), depth - 1, holds, names, stamp);
        }
    }
}

fn closed(meta: &fs::Metadata) -> Mark {
    let About { mode, owner, changed } = about(meta);
    Mark::Closed { size: if meta.is_dir() { 0 } else { meta.len() }, changed, mode, owner }
}

/// The digest of a file of at most `most` bytes; `None` when it cannot be read whole.
fn digest_of(path: &Path, most: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Hasher::new(HashRole::Content.alg());
    let mut buffer = vec![0; 64 << 10];
    let mut left = most;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Some(hex(&hasher.finalize().bytes)),
            Ok(count) => {
                left = left.checked_sub(count as u64)?;
                hasher.update(&buffer[..count]);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return None,
        }
    }
}

/// The current state of the file; `None` when it does not exist or is not a regular file.
#[must_use]
pub fn mark_of(path: &Path, kind: Kind) -> Option<Mark> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.is_symlink() && kind != Kind::Program {
        return Some(Mark::Link { to: fs::read_link(path).ok()?.to_string_lossy().into_owned() });
    }
    // A program is looked at through its link: what counts is what runs.
    let meta = fs::metadata(path).ok()?;
    // A pipe would keep the watch waiting.
    if !meta.is_file() {
        return None;
    }
    let most = if matches!(kind, Kind::Program | Kind::Setuid) { MOST_PROGRAM } else { MOST_FILE };
    Some(match digest_of(path, most) {
        Some(digest) => {
            let About { mode, owner, .. } = about(&meta);
            Mark::File { digest, mode, owner }
        }
        None => closed(&meta),
    })
}

/// The whole text of a file; `None` when it cannot be read, or has more than [`MOST_FILE`] bytes.
fn text_of(path: &Path) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MOST_FILE + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MOST_FILE).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn is_unit(name: &str) -> bool {
    [".service", ".timer", ".socket", ".path", ".conf", ".mount", ".target"].iter().any(|end| name.ends_with(end))
}

/// The items of one place while it is read.
struct Out {
    whose: Whose,
    list: Shared<Item, Mark>,
}

impl Out {
    fn put(&mut self, item: Item, mark: Mark) {
        self.list.put(self.whose, item, || Some(mark));
    }
}

fn folder(path: &Path, depth: usize, holds: Holds, out: &mut Out) {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(_) => {
            if let Ok(meta) = fs::metadata(path) {
                out.put(Item::new(kind_of(holds, ""), path.to_string_lossy()), closed(&meta));
            }
            return;
        }
    };
    for (at, entry) in entries.flatten().enumerate() {
        if at >= MOST_NAMES {
            out.list.leave(out.whose);
            return;
        }
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
        // a link to a folder is an item, not a folder: `is_dir` of the entry does not follow it
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if depth > 1 {
                folder(&path, depth - 1, holds, out);
            }
            continue;
        }
        if holds == Holds::Units && !is_unit(&name) {
            continue;
        }
        let kind = kind_of(holds, &name);
        out.list.put(out.whose, Item::new(kind, path.to_string_lossy()), || mark_of(&path, kind));
    }
}

fn kind_of(holds: Holds, name: &str) -> Kind {
    match holds {
        Holds::Files(kind) => kind,
        Holds::Units if name.ends_with(".timer") => Kind::Timer,
        Holds::Units => Kind::Service,
        Holds::Keys => Kind::Key,
        Holds::Accounts => Kind::User,
        Holds::Groups => Kind::Group,
    }
}

/// The items of the lines of a file with keys. The key itself is no secret and is not kept either: its digest is enough to know it again.
fn keys(path: &Path, text: &str, out: &mut Out) {
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let digest = crate::digest(line.as_bytes());
        out.put(Item::new(Kind::Key, format!("{} {}", path.to_string_lossy(), crate::cut(&digest, 16))), Mark::Line { digest });
    }
}

fn accounts(text: &str, out: &mut Out) {
    for line in text.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        let [name, _, number, group, _, home, shell] = parts[..] else { continue };
        let (Ok(number), Ok(group)) = (number.parse(), group.parse()) else { continue };
        out.put(Item::new(Kind::User, name), Mark::Account { number, group, home: home.to_string(), shell: shell.to_string() });
    }
}

fn groups(text: &str, out: &mut Out) {
    for line in text.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        let [name, _, _, members] = parts[..] else { continue };
        if GROUPS.contains(&name) {
            let mut names: Vec<String> = members.split(',').filter(|name| !name.is_empty()).map(str::to_string).collect();
            names.sort();
            out.put(Item::new(Kind::Group, name), Mark::Members { names });
        }
    }
}

/// The current items of one place; an empty list when the place does not exist.
pub fn look(place: &Place) -> Found<Items> {
    let meta = fs::metadata(&place.path).ok();
    let whose = meta.as_ref().map_or(Whose::Root, |meta| Whose::of(owner(meta)));
    let mut out = Out { whose, list: Shared::new(PLACE) };
    read(place, meta.as_ref(), &mut out);
    out.list.end().map(Items)
}

fn read(place: &Place, meta: Option<&fs::Metadata>, out: &mut Out) {
    let path = &place.path;
    let Some(meta) = meta else {
        // a link that leads nowhere, or a file in a folder that is closed: the folder says more, when it can be seen
        if let (Holds::Files(kind), Some(mark @ Mark::Link { .. })) = (place.holds, mark_of(path, kind_of(place.holds, ""))) {
            out.put(Item::new(kind, path.to_string_lossy()), mark);
        }
        return;
    };
    if meta.is_dir() {
        folder(path, DEPTH, place.holds, out);
        return;
    }
    let lines: fn(&Path, &str, &mut Out) = match place.holds {
        Holds::Keys => keys,
        Holds::Accounts => |_, text, out| accounts(text, out),
        Holds::Groups => |_, text, out| groups(text, out),
        Holds::Files(_) | Holds::Units => {
            let kind = kind_of(place.holds, &path.to_string_lossy());
            if let Some(mark) = mark_of(path, kind) {
                out.put(Item::new(kind, path.to_string_lossy()), mark);
            }
            return;
        }
    };
    match text_of(path) {
        Some(text) => lines(path, &text, out),
        None => {
            out.put(Item::new(kind_of(place.holds, ""), path.to_string_lossy()), closed(meta));
            // the ssh service reads a key behind 4 MB of comments, so its lines are not gone
            if meta.len() > MOST_FILE {
                out.list.leave(out.whose);
            }
        }
    }
}

/// The lines of a unit that say what it starts and as whom. Its environment stays on the server: it may hold secrets.
#[must_use]
pub fn unit_lines(path: &Path) -> Vec<String> {
    static SHOWN: [&str; 12] = ["ExecStart", "ExecStartPre", "ExecStartPost", "ExecStop", "ExecReload", "User", "Group", "WantedBy", "OnCalendar", "OnBootSec", "OnUnitActiveSec", "ListenStream"];
    let text = text_of(path).unwrap_or_default();
    text.lines().filter(|line| line.split_once('=').is_some_and(|(name, _)| SHOWN.contains(&name.trim()))).take(20).map(without_secrets).collect()
}

/// `line` without what stands behind a name that says it is secret.
fn without_secrets(line: &str) -> String {
    static NAMES: [&str; 6] = ["token", "secret", "passw", "key", "auth", "credential"];
    let is_secret = |word: &str| NAMES.iter().any(|name| word.to_ascii_lowercase().contains(name));
    let mut hide_next = false;
    let words = line.split(' ').map(|word| {
        let hidden = std::mem::replace(&mut hide_next, is_secret(word) && !word.contains('='));
        match word.rsplit_once('=') {
            _ if hidden => "...".to_string(),
            Some((name, _)) if is_secret(name) => format!("{name}=..."),
            _ => word.to_string(),
        }
    });
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
#[path = "files_test.rs"]
mod tests;
