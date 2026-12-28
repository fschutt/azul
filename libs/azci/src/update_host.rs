//! `azci update` on a computer that is in no network of machines: the newest release of the host that the install scripts take.
//!
//! The release is a manifest that the release key signed (`program_source`). The file `.azci.serial` beside the program holds the serial
//! of the release that it came from; the install scripts write the same file. A release with a lower serial is refused, so a host that was
//! taken over cannot bring back an older program. A program without that file did not come from the host: it is replaced only when the
//! version of the release is higher.

use std::{fmt, path::PathBuf};

use serde_json::{json, Value};

use crate::{
    artifact::Machine,
    fsio,
    job::Store,
    mesh::net::release::{self, NotReplaced},
    program_source::{self, Newest, Source},
    runtime, update,
};

/// The program that runs, and what this machine runs.
#[derive(Clone, Debug)]
pub struct Here {
    pub program: PathBuf,
    /// What it says with `--version`, without its name.
    pub azci: String,
    pub os: &'static str,
    pub arch: &'static str,
    /// The processor levels, the best first; none when the machine does not tell its features.
    pub levels: Vec<&'static str>,
}

impl Here {
    pub fn this_computer() -> Result<Here, Trouble> {
        let failed = |e: std::io::Error| Trouble::Program(format!("the file of this program is not known: {e}"));
        let program = std::env::current_exe().and_then(std::fs::canonicalize).map_err(failed)?;
        let levels = Machine::here().map(|machine| machine.baselines).unwrap_or_default();
        Ok(Here { program, azci: update::build(), os: std::env::consts::OS, arch: std::env::consts::ARCH, levels })
    }

    fn serial_file(&self) -> PathBuf {
        self.program.with_file_name(".azci.serial")
    }
}

/// How this program stands to the newest release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Standing {
    /// It is a file of the release.
    Current,
    /// The release has another one, which takes its place.
    Behind,
    /// Its version is higher than the one of the release.
    Ahead,
    /// It has the version of the release, is another build and did not come from the host: which one is newer is not known.
    OtherBuild,
    /// The release has none for this system and processor.
    NoProgram,
}

impl Standing {
    /// The word in the JSON; the first two and `no-release` are the words of a machine in a network.
    fn word(self) -> &'static str {
        match self {
            Standing::Current => "current",
            Standing::Behind => "behind",
            Standing::Ahead => "ahead",
            Standing::OtherBuild => "other-build",
            Standing::NoProgram => "no-release",
        }
    }

    fn sentence(self, here: &Here, newest: &Newest) -> String {
        let (have, release) = (&here.azci, &newest.version);
        match self {
            // the program is the file of the release, also when this process was started before it lay there
            Standing::Current => format!("azci {release} is the newest release, of {}", day_of(newest.issued)),
            Standing::Behind => format!("azci {have}; the newest release is {release}"),
            Standing::Ahead => format!("azci {have} is newer than the newest release, {release}"),
            Standing::OtherBuild => format!("azci {have} is another build than the newest release, {release}: which one is newer is not known, so it stays until you run the install script again"),
            Standing::NoProgram => format!("the newest release, azci {release}, has no program for {}", release::target()),
        }
    }
}

/// The day of a time in seconds since 1970: `2026-12-23`.
fn day_of(seconds: u64) -> String {
    crate::clock::iso_time(seconds.saturating_mul(1000)).chars().take(10).collect()
}

/// Whether the serial of the release stands beside the new program.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum SerialKept {
    Kept,
    /// The program is in place, and the file still holds the serial of the release before.
    NotWritten(String),
}

/// What `--apply` did.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Applied {
    /// Nothing was changed: the program is [`Standing::Current`], [`Standing::Ahead`] or [`Standing::OtherBuild`].
    Stayed { standing: Standing, newest: Newest },
    Updated { to: String, previous: PathBuf, serial: SerialKept },
}

/// Why there is no answer, or no new program. The program is as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Trouble {
    /// The file of the running program cannot be read or found.
    Program(String),
    /// The host was not reached, or what it gave is not a release that the release key signed.
    Host(String),
    /// The file beside the program that holds the serial cannot be read, or holds something else.
    Serial(String),
    /// The release is older than the one that this program came from.
    Older { release: u128, installed: u128 },
    /// Another update of this program runs.
    Busy(PathBuf),
    /// This user may not write into the folder of the program.
    NotYours(PathBuf),
    NoProgram { version: String },
    /// Every file that this processor should run stopped on an illegal instruction.
    NoLevelRuns { version: String, tried: Vec<String> },
    NotReplaced(NotReplaced),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Program(why) | Trouble::Host(why) | Trouble::Serial(why) => write!(f, "{why}"),
            Trouble::Older { release, installed } => write!(f, "the release of the host has the serial {release}, and this program came from a release with {installed}: it is refused"),
            Trouble::Busy(lock) => write!(f, "another update of this program runs ({})", lock.display()),
            Trouble::NotYours(folder) => write!(f, "you may not write into {}: run the update as the user who put azci there", folder.display()),
            Trouble::NoProgram { version } => write!(f, "the newest release, azci {version}, has no program for {}", release::target()),
            Trouble::NoLevelRuns { version, tried } => write!(f, "this processor runs no program of azci {version} (tried: {}); the program is unchanged", tried.join(", ")),
            Trouble::NotReplaced(why) => write!(f, "{why}"),
        }
    }
}

impl From<Trouble> for String {
    fn from(why: Trouble) -> String {
        why.to_string()
    }
}

/// Where the program came from, as the file beside it says.
enum Origin {
    /// No such file: a person put the program there.
    NotTheHost,
    /// A release with this serial.
    Release(u128),
}

fn origin_of(here: &Here) -> Result<Origin, Trouble> {
    let file = here.serial_file();
    // `symlink_metadata`: a link that leads nowhere is not "no file"
    match std::fs::symlink_metadata(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Origin::NotTheHost),
        Err(e) => return Err(Trouble::Serial(fsio::io_error(&file, &e))),
        Ok(_) => {}
    }
    let bytes = fsio::read_capped(&file, 64).map_err(Trouble::Serial)?;
    let text = String::from_utf8_lossy(&bytes);
    let digits = text.trim();
    let serial = if (1..=20).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) { digits.parse::<u128>().ok() } else { None };
    serial.map(Origin::Release).ok_or_else(|| Trouble::Serial(format!("{} holds something else than a serial (1 to 20 digits)", file.display())))
}

/// How the program stands to `newest`.
pub fn standing(here: &Here, newest: &Newest) -> Result<Standing, Trouble> {
    let origin = origin_of(here)?;
    if let Origin::Release(installed) = origin {
        if newest.serial < installed {
            return Err(Trouble::Older { release: newest.serial, installed });
        }
    }
    let mut files = newest.files.iter().filter(|file| file.os == here.os && file.arch == here.arch).peekable();
    if files.peek().is_none() {
        return Ok(Standing::NoProgram);
    }
    let sha256 = runtime::sha256(&here.program).map_err(Trouble::Program)?;
    if files.any(|file| file.sha256 == sha256) {
        return Ok(Standing::Current);
    }
    let ahead = update::newer(&here.azci, &newest.version);
    Ok(match origin {
        // the serial says which release is the later one, whatever the versions are
        Origin::Release(installed) if newest.serial > installed => Standing::Behind,
        Origin::Release(_) | Origin::NotTheHost if ahead => Standing::Ahead,
        // the program before the release was put back, or another build lies in its place
        Origin::Release(_) => Standing::Behind,
        Origin::NotTheHost if update::newer(&newest.version, &here.azci) => Standing::Behind,
        Origin::NotTheHost => Standing::OtherBuild,
    })
}

/// How long an update waits for its turn. A program that this process starts at the same moment holds the open file, and the lock with it, until its
/// exec: without a wait, an update that nobody else makes is refused now and then. Another update takes longer than this.
const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Takes the turn of an update of this program; it lasts as long as the file is open.
fn turn(here: &Here) -> Result<std::fs::File, Trouble> {
    let lock = here.program.with_file_name(".azci.serial.lock");
    if crate::private::options_for_lock(&lock).is_err_and(|e| matches!(e.kind(), std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem)) {
        return Err(Trouble::NotYours(here.program.parent().unwrap_or(&here.program).to_path_buf()));
    }
    fsio::lock_file_for(&lock, TURN_WAIT).map_err(Trouble::Program)?.ok_or(Trouble::Busy(lock))
}

/// Writes the serial of the release beside the program. It is no secret: the next one who asks can be another user than root.
fn keep_serial(here: &Here, serial: u128) -> SerialKept {
    let file = here.serial_file();
    let written = fsio::write_private(&file, format!("{serial}\n"));
    #[cfg(unix)]
    let written = written.and_then(|()| std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o644)).map_err(|e| fsio::io_error(&file, &e)));
    match written {
        Ok(()) => SerialKept::Kept,
        Err(why) => SerialKept::NotWritten(why),
    }
}

/// Puts the program of the newest release in the place of this one.
pub fn apply(source: &Source, here: &Here) -> Result<Applied, Trouble> {
    release::replaceable(&here.program).map_err(Trouble::NotReplaced)?;
    let newest = program_source::look(source).map_err(Trouble::Host)?;
    let _turn = match standing(here, &newest)? {
        Standing::NoProgram => return Err(Trouble::NoProgram { version: newest.version }),
        stays @ (Standing::Ahead | Standing::OtherBuild) => return Ok(Applied::Stayed { standing: stays, newest }),
        Standing::Current => {
            // the bytes say that it came from this release: an update that was ended before its last step did not write that down
            if !matches!(origin_of(here)?, Origin::Release(installed) if installed == newest.serial) {
                if let Ok(_turn) = turn(here) {
                    let _ = keep_serial(here, newest.serial); // drop: the program is the right one, and the next look tries it again
                }
            }
            return Ok(Applied::Stayed { standing: Standing::Current, newest });
        }
        Standing::Behind => turn(here)?,
    };
    // another update can have put it there before this one had its turn
    match standing(here, &newest)? {
        Standing::Behind => {}
        Standing::NoProgram => return Err(Trouble::NoProgram { version: newest.version }),
        stays @ (Standing::Current | Standing::Ahead | Standing::OtherBuild) => return Ok(Applied::Stayed { standing: stays, newest }),
    }
    let mut tried = Vec::new();
    for file in newest.files_for(here.os, here.arch, &here.levels) {
        let was_here = program_source::place_of(source.store_root, file).is_file();
        let fetched = program_source::fetch(source, &newest, file).map_err(Trouble::Host)?;
        let done = release::install(&fetched, &here.program, &newest.version, release::Digest::Sha256(&file.sha256));
        match done {
            Ok(previous) => {
                if !was_here {
                    let _ = std::fs::remove_file(&fetched); // drop: a second copy of the program that is in place now
                }
                let serial = keep_serial(here, newest.serial);
                return Ok(Applied::Updated { to: newest.version, previous, serial });
            }
            Err(NotReplaced::IllegalInstruction) => {
                let _ = std::fs::remove_file(&fetched); // drop: a program that this processor does not run
                tried.push(if file.level.is_empty() { file.name.clone() } else { file.level.clone() });
            }
            Err(why @ (NotReplaced::Owned { .. } | NotReplaced::ThisSystem | NotReplaced::OtherBytes(_) | NotReplaced::DoesNotFit(_) | NotReplaced::Disk(_))) => return Err(Trouble::NotReplaced(why)),
        }
    }
    Err(Trouble::NoLevelRuns { version: newest.version, tried })
}

/// The folder that the release is fetched into: the store, and for root in the name of a person one that goes with this value. In the
/// store it would leave files that the person cannot write again.
struct Fetched {
    folder: PathBuf,
    goes: bool,
}

impl Fetched {
    fn into(store: &Store) -> Result<Fetched, String> {
        if !crate::private::is_by_sudo() {
            return Ok(Fetched { folder: store.root.clone(), goes: false });
        }
        let folder = std::env::temp_dir().join(crate::door_secrets::word("azci-update-")?);
        crate::private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
        Ok(Fetched { folder, goes: true })
    }
}

impl Drop for Fetched {
    fn drop(&mut self) {
        if self.goes {
            let _ = std::fs::remove_dir_all(&self.folder); // drop: a manifest and a program in the folder for temporary files
        }
    }
}

/// One machine in the shape that `azci update --json` has for the machines of a network.
fn machine(here: &Here, newest: &Newest, standing: Standing) -> Value {
    json!({
        "name": crate::system::host_name(), "azci": here.azci, "target": release::target(), "latest": newest.version, "state": standing.word(),
        "why": standing.sentence(here, newest), "this_machine": true,
    })
}

/// `azci update` without a network.
pub fn show(store: &Store, json_out: bool) -> Result<u8, String> {
    let fetched = Fetched::into(store)?;
    let (source, here) = (Source::of_this_computer(&fetched.folder), Here::this_computer()?);
    let newest = program_source::look(&source)?;
    let standing = standing(&here, &newest)?;
    if json_out {
        // version 1: as in a network, `mesh` is null and `source` names the host
        crate::say_json(&json!({"v": 1, "mesh": Value::Null, "source": source.base, "machines": [machine(&here, &newest, standing)]}));
    } else {
        crate::say(&standing.sentence(&here, &newest));
    }
    Ok(0)
}

/// `azci update --apply` without a network.
pub fn take(store: &Store, json_out: bool) -> Result<u8, String> {
    let fetched = Fetched::into(store)?;
    let (source, here) = (Source::of_this_computer(&fetched.folder), Here::this_computer()?);
    let applied = apply(&source, &here)?;
    if json_out {
        crate::say_json(&answer(&source.base, &here, &applied));
        return Ok(0);
    }
    match applied {
        Applied::Stayed { standing, newest } => crate::say(&standing.sentence(&here, &newest)),
        Applied::Updated { to, previous, serial } => {
            crate::say(&format!("updated azci {} -> {to} (from {}): {}", here.azci, source.base, here.program.display()));
            crate::say(&format!("the old file is {}; `azci update --rollback` puts it back.", previous.display()));
            match serial {
                SerialKept::Kept => {}
                SerialKept::NotWritten(why) => crate::say(&format!("the program is in place, but the serial of the release was not written: {why}")),
            }
        }
    }
    Ok(0)
}

/// The JSON of `--apply`: the keys are the ones of an update from a member of a network.
fn answer(base: &str, here: &Here, applied: &Applied) -> Value {
    match applied {
        Applied::Stayed { standing, newest } => json!({
            "v": 1, "ok": true, "updated": false, "version": here.azci, "target": release::target(), "source": base, "latest": newest.version,
            "state": standing.word(), "why": standing.sentence(here, newest),
        }),
        Applied::Updated { to, previous, serial } => json!({
            "v": 1, "ok": true, "updated": true, "from": here.azci, "to": to, "source": base, "file": here.program.display().to_string(),
            "previous": previous.display().to_string(), "listener": Value::Null,
            "serial_not_written": match serial { SerialKept::Kept => None, SerialKept::NotWritten(why) => Some(why) },
        }),
    }
}

#[cfg(all(test, unix))]
#[path = "update_host_test.rs"]
mod tests;
