//! One bridge per user: `serve` holds a lock in the state folder for as long as it runs
//! (azlin-cloud-kit's [`LockDir`]: the OS's own file lock, dropped with its process, so a crash
//! leaves nothing to clear) and writes who it is and on which ports into `running.json`; a
//! second `serve` of the same state folder - a login item and a hand-started one, two terminals
//! - is refused and names the process that serves.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azcloud_kit::{lock::HeldLock, LockDir};
use serde::{Deserialize, Serialize};

/// The folder of the bridge's locks in its state folder, and the lock `serve` holds.
pub use azcloud_kit::bridge::{LOCKS_DIR, LOCK_NAME};
/// Who serves, in the state folder.
pub const RUNNING_FILE: &str = "running.json";

/// The bridge that serves: its process and ports, since when (seconds since 1970).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Running {
    pub pid: u32,
    pub imap: u16,
    pub smtp: u16,
    pub dav: u16,
    pub pim: u16,
    pub started: u64,
}

impl Running {
    /// The sentence a second `serve` says.
    #[must_use]
    pub fn sentence(&self) -> String {
        format!(
            "azul-bridge already serves this user: process {} (IMAP {}, SMTP {}, WebDAV {}, \
             CalDAV / CardDAV {}); stop it first, or use another --state-dir",
            self.pid, self.imap, self.smtp, self.dav, self.pim
        )
    }
}

/// The lock of a `serve`: released when dropped (or when the process ends).
#[derive(Debug)]
pub struct Instance {
    _lock: HeldLock,
    state: PathBuf,
}

impl Instance {
    /// Writes who serves on which ports, for a second `serve` and `status`.
    pub fn announce(&self, running: &Running) {
        let _ = azcloud_kit::state::write_json(&self.state.join(RUNNING_FILE), running, false);
    }

    /// Whether `folder` is the state folder this lock protects, or one below it: no other `serve` runs on it while
    /// this lock is held, so whatever another process left there is a dead process's (the records of a replacing COPY
    /// or MOVE, [`crate::dav::SwapRecords::guarded_by`]).
    #[must_use]
    pub fn guards(&self, folder: &Path) -> bool {
        folder.starts_with(&self.state)
    }
}

/// Takes the bridge's lock of the state folder `state`.
///
/// # Errors
///
/// Another `serve` holds it: the sentence naming it (its process and ports when it said them).
pub fn claim(state: &Path) -> Result<Instance, String> {
    claim_within(state, Duration::ZERO)
}

/// [`claim`] for `serve`: a window that looks whether a bridge runs has the lock for a moment.
///
/// # Errors
///
/// As [`claim`].
pub fn claim_to_serve(state: &Path) -> Result<Instance, String> {
    claim_within(state, Duration::from_secs(3))
}

fn claim_within(state: &Path, wait: Duration) -> Result<Instance, String> {
    match LockDir::new(state.join(LOCKS_DIR)).lock(LOCK_NAME, wait) {
        Ok(lock) => Ok(Instance {
            _lock: lock,
            state: state.to_path_buf(),
        }),
        Err(_) => Err(match read_running(state) {
            Some(running) => running.sentence(),
            None => String::from(
                "azul-bridge already serves this user (another process holds its lock); stop it \
                 first, or use another --state-dir",
            ),
        }),
    }
}

fn read_running(state: &Path) -> Option<Running> {
    azcloud_kit::state::read_json(&state.join(RUNNING_FILE)).ok().flatten()
}

/// The bridge that serves the state folder `state` now, if one does (and said who it is).
#[must_use]
pub fn running(state: &Path) -> Option<Running> {
    match claim(state) {
        Ok(_free) => None,
        Err(_) => read_running(state),
    }
}

/// A file in the state folder that asks the bridge which serves it to end.
const STOP_FILE: &str = "stop";
/// How long a bridge may take to end, and to say that it serves.
const WAIT: Duration = Duration::from_secs(15);
const LOOK: Duration = Duration::from_millis(200);

/// Whether the bridge of `state` was asked to end; the question is taken with it.
///
/// # Errors
///
/// The question is there and cannot be taken: every bridge that starts would end at it.
pub fn take_stop(state: &Path) -> Result<bool, String> {
    let file = state.join(STOP_FILE);
    match std::fs::remove_file(&file) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{} cannot be removed: {e}", file.display())),
    }
}

pub(crate) fn until(mut done: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + WAIT;
    while !done() {
        if std::time::Instant::now() > end {
            return false;
        }
        std::thread::sleep(LOOK);
    }
    true
}

/// Ends the bridge that serves `state`, if one does.
///
/// # Errors
///
/// It cannot be asked, or it goes on.
pub fn stop(state: &Path) -> Result<(), String> {
    if claim(state).is_ok() {
        return Ok(());
    }
    std::fs::write(state.join(STOP_FILE), b"").map_err(|e| format!("the bridge could not be asked to end: {e}"))?;
    if until(|| claim(state).is_ok()) {
        return Ok(());
    }
    take_stop(state)?;
    // one of before: it knows no such question
    Err(match read_running(state) {
        Some(one) => format!("an older azul-bridge serves: end the process {} first", one.pid),
        None => String::from("the bridge does not end"),
    })
}

/// Starts `program` serving `state`, apart from this one, and waits until it serves.
///
/// # Errors
///
/// It cannot be started, or it ended or was silent: the last line it wrote.
pub fn start(program: &crate::autostart::Program, state: &Path) -> Result<(), String> {
    take_stop(state)?;
    let path = state.join("bridge.log");
    let log = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut command = std::process::Command::new(&program.file);
    command
        .args(program.args(state))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(log);
    // Its own group: what ends this program in a terminal does not end the bridge.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = azlin_start_mode::no_console_window(&mut command)
        .spawn()
        .map_err(|e| format!("{}: {e}", program.file.display()))?;
    let mut ended = false;
    let serves = until(|| {
        ended = matches!(child.try_wait(), Ok(Some(_)) | Err(_));
        // Not `running`: it takes the lock for a moment, and the bridge that starts would find it taken.
        ended || read_running(state).is_some_and(|one| one.pid == child.id())
    });
    if serves && !ended {
        return Ok(());
    }
    // the login item was faster
    if running(state).is_some() {
        return Ok(());
    }
    if !ended {
        return Err(match child.kill().and_then(|()| child.wait()) {
            Ok(_) => String::from("the bridge did not start in time"),
            Err(e) => format!("the bridge did not start in time, and the process {} could not be ended: {e}", child.id()),
        });
    }
    let said = std::fs::read_to_string(&path).map_err(|e| format!("the bridge did not start ({}: {e})", path.display()))?;
    Err(said.lines().last().unwrap_or("the bridge did not start").trim_start_matches("azul-bridge: ").to_string())
}

#[cfg(test)]
mod tests {
    use azul_storage::testing::TempDir;

    use super::*;

    /// A second `serve` of the same state folder is refused and names the process that serves
    /// and its ports; once that one ends, the lock is free (the OS drops it with its process, so
    /// a crash leaves nothing to clear).
    #[test]
    fn a_second_serve_is_refused_and_names_the_one_running() {
        let dir = TempDir::new("bridge-single");
        let first = claim(&dir.0).expect("the first serve");
        first.announce(&Running {
            pid: 4242,
            imap: 1143,
            smtp: 1025,
            dav: 1180,
            pim: 1181,
            started: 1_790_843_400,
        });
        let second = claim(&dir.0).expect_err("the second is refused");
        assert!(second.contains("4242") && second.contains("1143"), "{second}");
        assert_eq!(running(&dir.0).map(|r| r.pid), Some(4242));
        drop(first);
        assert_eq!(running(&dir.0), None, "nobody serves");
        assert!(claim(&dir.0).is_ok(), "free once the first ends");
    }

    /// A bridge that is asked to end takes the question with it, so that the next one is not ended by it.
    #[test]
    fn a_bridge_ends_when_it_is_asked_to() {
        let dir = TempDir::new("bridge-stop");
        stop(&dir.0).expect("nobody serves");
        assert_eq!(take_stop(&dir.0), Ok(false), "nobody was asked");
        let state = dir.0.clone();
        let held = claim(&state).expect("it serves");
        let serving = std::thread::spawn(move || {
            while take_stop(&state) != Ok(true) {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(held);
        });
        stop(&dir.0).expect("it ended");
        serving.join().unwrap();
        assert_eq!(take_stop(&dir.0), Ok(false));
        std::fs::create_dir(dir.0.join(STOP_FILE)).unwrap();
        assert!(take_stop(&dir.0).is_err(), "a question that stays is said");
    }
}
