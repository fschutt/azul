//! Which server this is. Several servers may write to one drive, and the keep rules of one must
//! never remove the backups of another. So a server draws a random id once and keeps it in its state
//! folder (`server.json`). Each scheduled job of the system has a state folder and so an id of its own:
//! two jobs with databases of one name are two servers here. Two things come from an id:
//!
//! * the MARK, a hash of the id: it goes into the record beside each backup
//!   ([`azul_storage::verbs::retention::record_key`]), and a run removes backups of its own mark only;
//! * the NAME, the name of the computer and the first digits of the id: a set that the user did not
//!   name starts with it, so two servers with a database of one name have two sets.
//!
//! A state folder that was copied to another computer (a cloned machine) gives that computer an id of
//! its own: the file says which computer it was made on. A copy that kept the machine's id and its name
//! has the same mark. So the state folder also keeps the name of every backup made from it (`made/<set>`),
//! and a run removes only what is in there. A container that keeps nothing between two
//! runs would be a new server every time. It has no id, unless `AZDRIVE_SERVER` gives it one. It makes its
//! backups all the same, under the name they always had, and removes none.

use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use azlin_drop::{handover::to_hex, suite::sha256, Entropy};
use azul_storage::verbs::retention::Own;
use serde_json::{json, Value};

use super::{
    config::{self, Settings, Vars},
    exit::{self, Failure},
    perm,
    platform::Platform,
    Ctx,
};

/// The variable (and key of the config file) that gives a server its id.
pub static VARIABLE: &str = "AZDRIVE_SERVER";
/// The file in the state folder.
pub static FILE: &str = "server.json";
const FILE_MAX: u64 = 4096;
/// The folder in the state folder with a file for each set: the keys of the backups made from here.
static MADE: &str = "made";
/// The most bytes that are read of such a file, from its end: some 50 000 backups. What is older is left
/// alone.
const MADE_MAX: u64 = 4 * 1024 * 1024;
/// The most jobs of a computer that are looked at.
const JOBS_MAX: usize = 500;
/// The random bytes of an id.
const ID_BYTES: usize = 16;
/// The shortest and the longest id that `AZDRIVE_SERVER` may give.
const ID_CHARS: std::ops::RangeInclusive<usize> = 8..=64;
/// The characters of the computer's name in the name of a set, and the digits of the id behind them.
const HOST_CHARS: usize = 24;
const ID_IN_NAME: usize = 6;
/// The longest name of a set ([`super::status::valid_set`]).
const SET_CHARS: usize = 64;
/// The digits of the hash that ends a name that was cut.
const CUT_HASH: usize = 8;

/// This server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    id: String,
    host: String,
    /// The user gave the id ([`VARIABLE`]).
    given: bool,
}

fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' })
        .collect()
}

fn short_hash(text: &str, chars: usize) -> String {
    to_hex(&sha256(text.as_bytes())).chars().take(chars).collect()
}

impl Server {
    fn new(id: &str, host: &str) -> Server {
        let host = clean(host);
        let host: String = host.trim_matches(|c| matches!(c, '.' | '-')).chars().take(HOST_CHARS).collect();
        Server {
            id: id.to_string(),
            host: if host.is_empty() { "server".to_string() } else { host },
            given: false,
        }
    }

    /// A server with the id the user gave. Its sets are named after the id: a container has another host
    /// name each time.
    fn given(id: &str) -> Server {
        Server {
            given: true,
            ..Server::new(id, id)
        }
    }

    /// What tells the backups of this server from others, and says nothing else: 16 hexadecimal digits.
    #[must_use]
    pub fn mark(&self) -> String {
        short_hash(&format!("azdrive-server/1\0{}", self.id), azul_storage::verbs::retention::MARK_CHARS)
    }

    /// Whether the names of its backups are kept in the state folder ([`remember`]).
    #[must_use]
    pub fn keeps_names(&self) -> bool {
        !self.given
    }

    /// The name of a set for `what` (`postgres-shop`) that no other server has:
    /// `web1-3f9a2c-postgres-shop`. A name that is too long ends with a hash of all of it.
    #[must_use]
    pub fn set_name(&self, what: &str) -> String {
        let full = format!("{}-{}-{}", self.host, short_hash(&format!("name\0{}", self.id), ID_IN_NAME), clean(what));
        if full.len() <= SET_CHARS {
            return full;
        }
        let head: String = full.chars().take(SET_CHARS - CUT_HASH - 1).collect();
        format!("{head}-{}", short_hash(&format!("{full}\0{what}"), CUT_HASH))
    }
}

fn valid_id(text: &str) -> bool {
    ID_CHARS.contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A new random id.
///
/// # Errors
///
/// A failure (1) when the random source gives nothing.
pub fn new_id(entropy: &mut dyn Entropy) -> Result<String, Failure> {
    let mut bytes = [0u8; ID_BYTES];
    entropy
        .fill(&mut bytes)
        .map_err(|_| Failure::new(exit::FAILED, "entropy", "the system's random source gave nothing"))?;
    Ok(to_hex(&bytes))
}

/// The id that the environment or the config file gives.
///
/// # Errors
///
/// A failure (78) for one that is too short, too long or has other characters.
pub fn given_id(settings: &Settings) -> Result<Option<String>, Failure> {
    let given = [&settings.vars, &settings.file]
        .into_iter()
        .find_map(|vars| vars.get(VARIABLE).filter(|v| !v.is_empty()));
    match given {
        None => Ok(None),
        Some(id) if valid_id(id) => Ok(Some(id.clone())),
        Some(_) => Err(Failure::config(
            "server-bad",
            format!("{VARIABLE} takes 8 to 64 letters, digits, . _ -"),
        )),
    }
}

/// A line of `/proc/self/mountinfo`: where a file system is mounted, which folder of it, and its kind.
struct Mount {
    point: PathBuf,
    folder: String,
    kind: String,
}

fn mounts(text: &str) -> Vec<Mount> {
    text.lines()
        .filter_map(|line| {
            let (front, back) = line.split_once(" - ")?;
            let mut fields = front.split(' ').skip(3);
            let (folder, point) = (fields.next()?, fields.next()?);
            Some(Mount {
                point: PathBuf::from(point.replace("\\040", " ")),
                folder: folder.to_string(),
                kind: back.split(' ').next()?.to_string(),
            })
        })
        .collect()
}

fn mounts_of(platform: &Platform) -> Vec<Mount> {
    perm::read_capped(&platform.physical(Path::new("/proc/self/mountinfo")), 1 << 20)
        .map(|bytes| mounts(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default()
}

/// Where a path is mounted. The last one that is mounted at a place is the one that is seen there.
fn mount_at<'a>(list: &'a [Mount], path: &Path) -> Option<&'a Mount> {
    list.iter().filter(|m| path.starts_with(&m.point)).max_by_key(|m| m.point.components().count())
}

fn layered(mount: &Mount) -> bool {
    matches!(mount.kind.as_str(), "overlay" | "aufs" | "fuse.fuse-overlayfs")
}

fn in_container(platform: &Platform, list: &[Mount]) -> bool {
    ["/.dockerenv", "/run/.containerenv", "/var/run/secrets/kubernetes.io"]
        .iter()
        .any(|path| platform.physical(Path::new(path)).exists())
        || mount_at(list, Path::new("/")).is_some_and(layered)
}

/// The path without links, as far as it is there.
fn real(path: &Path) -> PathBuf {
    let whole = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    for there in whole.ancestors() {
        if let (Ok(real), Ok(rest)) = (std::fs::canonicalize(there), whole.strip_prefix(there)) {
            return if rest.as_os_str().is_empty() { real } else { real.join(rest) };
        }
    }
    whole
}

/// Whether the state folder is still there at the next run. In a container it is, when a volume is
/// mounted there; the container's own files, its memory and a Kubernetes `emptyDir` go with it.
/// Outside of a container only a file system in memory is gone.
#[must_use]
pub fn state_lasts(platform: &Platform, state_dir: &Path) -> bool {
    let list = mounts_of(platform);
    let here = mount_at(&list, &real(state_dir));
    if here.is_some_and(|m| matches!(m.kind.as_str(), "tmpfs" | "ramfs")) {
        return false;
    }
    !in_container(platform, &list)
        || here.is_some_and(|m| m.point != Path::new("/") && !layered(m) && !m.folder.contains("kubernetes.io~empty-dir"))
}

/// Tells one computer from its copy: a hash of the machine's id and of the name in its files. Not of
/// `HOSTNAME`: a job and a shell can have two of them. In a container the name is a new one every time,
/// so there it says nothing.
fn computer(platform: &Platform) -> String {
    if in_container(platform, &mounts_of(platform)) {
        return "container".to_string();
    }
    let read = |path: &str| {
        let bytes = perm::read_capped(&platform.physical(Path::new(path)), FILE_MAX).unwrap_or_default();
        String::from_utf8_lossy(&bytes).trim().to_string()
    };
    short_hash(&format!("azdrive-computer/1\0{}\0{}", read("/etc/machine-id"), read("/etc/hostname")), 16)
}

/// What the state folder says.
enum Found {
    Nothing,
    /// A file that is not one of ours.
    Unusable,
    /// This server and the computer the file was made on.
    Kept(Server, String),
}

/// A state folder may belong to another user than the one who looks: what is no file there (a pipe that
/// nobody writes to, a link) is not opened.
fn plain_file(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.is_file() {
        return Ok(());
    }
    Err(io::Error::other("it is no file"))
}

/// On Windows somebody else may have made the state folder of the computer. No backup is taken for one of this computer because he says so.
fn read(vars: &Vars, path: &Path) -> Result<Found, Failure> {
    match plain_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Found::Nothing),
        Err(e) => return Err(Failure::io(&path.display().to_string(), &e)),
        Ok(()) => {}
    }
    let bytes = match config::open_file(vars, path).and_then(|file| file.read(FILE_MAX)) {
        Ok(bytes) => bytes,
        Err(failure) if failure.code == "file-missing" => return Ok(Found::Nothing),
        Err(failure) if failure.code == "file-too-big" => return Ok(Found::Unusable),
        // Another user's file stays as it is.
        Err(failure) => return Err(failure),
    };
    let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let text = |name: &str| value.get(name).and_then(Value::as_str);
    Ok(match (text("id").filter(|id| valid_id(id)), text("host"), text("computer")) {
        (Some(id), Some(host), Some(computer)) => Found::Kept(Server::new(id, host), computer.to_string()),
        _ => Found::Unusable,
    })
}

/// This server: the id that was given, else the one in the state folder, which is made now when there
/// is none. `None` when the state folder does not last, so an id would be another one every time.
///
/// # Errors
///
/// A failure (78) for a bad `AZDRIVE_SERVER`; (74) when the state folder cannot be read or written.
pub fn this(cx: &mut Ctx<'_, '_>) -> Result<Option<Server>, Failure> {
    if let Some(id) = given_id(cx.settings)? {
        return Ok(Some(Server::given(&id)));
    }
    if !state_lasts(&cx.parts.platform, &cx.settings.state_dir) {
        return Ok(None);
    }
    let path = cx.settings.state_dir.join(FILE);
    let here = computer(&cx.parts.platform);
    let first = match read(&cx.settings.vars, &path)? {
        Found::Kept(server, computer) if computer == here => return Ok(Some(server)),
        Found::Nothing => true,
        Found::Kept(..) | Found::Unusable => false,
    };
    let id = new_id(&mut *cx.parts.entropy)?;
    let mine = Server::new(&id, &cx.parts.host);
    let text = json!({ "version": 1, "id": id, "host": mine.host, "computer": here }).to_string();
    match perm::write_file(&path, text.as_bytes(), 0o600, !first) {
        Ok(()) => {}
        // Two first runs at one moment: the second one takes the id of the first.
        Err(failure) if first && failure.code == "exists" => {}
        Err(failure) => return Err(failure),
    }
    if first {
        cx.note(&format!(
            "azdrive: this server is new here and has an id now, in {}. Backups from before are left alone by the keep rules",
            path.display()
        ));
    } else {
        let _ = writeln!(
            cx.io.stderr,
            "azdrive: warning: {} was made on another computer or under another name of this one. This server has a new id now, and its keep rules leave the older backups alone",
            path.display()
        );
    }
    match read(&cx.settings.vars, &path)? {
        Found::Kept(server, _) => Ok(Some(server)),
        Found::Nothing | Found::Unusable => Err(Failure::io(&path.display().to_string(), &io::Error::other("it cannot be read back"))),
    }
}

fn made_file(dir: &Path, set: &str) -> PathBuf {
    dir.join(MADE).join(set)
}

/// Keeps in mind that this computer made the backup at `key` of the set: only then its keep rules may
/// remove it one day. A line is added to a file, so two jobs at one moment both leave theirs.
///
/// # Errors
///
/// A failure (74) when the state folder cannot be written.
pub fn remember(settings: &Settings, set: &str, key: &str) -> Result<(), Failure> {
    let path = made_file(&settings.state_dir, set);
    let failed = |e: io::Error| Failure::io(&path.display().to_string(), &e);
    perm::make_private_dir(&settings.state_dir.join(MADE))?;
    let mut file = fs::OpenOptions::new().create(true).append(true).open(&path).map_err(failed)?;
    // The line ends the one before it too: a run that was cut leaves half a line, and costs only that one.
    file.write_all(format!("\n{key}\n").as_bytes()).and_then(|()| file.sync_data()).map_err(failed)
}

fn made_in(dir: &Path, set: &str) -> HashSet<String> {
    let read = || -> io::Result<Vec<u8>> {
        let path = made_file(dir, set);
        plain_file(&path)?;
        let mut file = fs::File::open(path)?;
        let skip = file.metadata()?.len().saturating_sub(MADE_MAX);
        file.seek(SeekFrom::Start(skip))?;
        let mut bytes = Vec::new();
        file.take(MADE_MAX).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    // A list that cannot be read names nothing, and what is not named stays.
    let bytes = read().unwrap_or_default();
    String::from_utf8_lossy(&bytes).lines().filter(|line| !line.is_empty()).map(str::to_string).collect()
}

/// The backups of the set that are this computer's: those of each state folder of its jobs that this user
/// may read, each folder by itself. A job may do nothing but prune, and has none of its own.
///
/// # Errors
///
/// A failure (78) for a bad `AZDRIVE_SERVER`.
pub fn owners(cx: &Ctx<'_, '_>, set: &str) -> Result<Vec<Own>, Failure> {
    let mut all = Vec::new();
    if let Some(id) = given_id(cx.settings)? {
        all.push(Own {
            mark: Server::given(&id).mark(),
            made: None,
            new: None,
        });
    }
    // Each job of the system has its state folder under this one.
    let root = cx.parts.platform.physical(&config::state_dir(&cx.settings.vars, true));
    let here = computer(&cx.parts.platform);
    let mut dirs = vec![cx.settings.state_dir.clone(), root.clone()];
    let jobs = fs::read_dir(&root).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.is_dir());
    dirs.extend(jobs.take(JOBS_MAX));
    dirs.sort();
    dirs.dedup();
    for dir in dirs {
        match read(&cx.settings.vars, &dir.join(FILE)) {
            Ok(Found::Kept(server, computer)) if computer == here => all.push(Own {
                mark: server.mark(),
                made: Some(made_in(&dir, set)),
                new: None,
            }),
            _ => {}
        }
    }
    Ok(all)
}

/// What the keep rules of a run of `server` may look at: what was made from this state folder. Another job
/// of the computer may keep another database in the same set, or the same one with other rules.
#[must_use]
pub fn own(cx: &Ctx<'_, '_>, server: &Server, set: &str) -> Own {
    Own {
        mark: server.mark(),
        made: (!server.given).then(|| made_in(&cx.settings.state_dir, set)),
        new: None,
    }
}

/// The set of a backup whose set the user did not name: `what` with this server's name in front. A server
/// that already keeps its backups in the set `what` goes on there (`settled`), and so does one that has no
/// name that lasts: a job that ran until now must not stop, and a new name each time would be a new set
/// each time.
pub fn default_set(cx: &mut Ctx<'_, '_>, what: &str, settled: bool) -> String {
    if settled || !state_lasts(&cx.parts.platform, &cx.settings.state_dir) {
        return what.to_string();
    }
    match this(cx) {
        Ok(Some(server)) => server.set_name(what),
        // The run says what is wrong with the state folder.
        Ok(None) | Err(_) => what.to_string(),
    }
}

#[cfg(test)]
#[path = "server_test.rs"]
mod server_test;
