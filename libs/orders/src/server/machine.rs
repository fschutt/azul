//! What the order loop asks of the machine. A test brings a machine of its own, and so runs without root and without systemd.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::{Read, Why};
use azlin_run_program::{variables::Variables, Env, Program, Run, Time};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    kernel::{self, Limit, Moment, Right},
    place::{Content, Place},
    session::CameBy,
};
use crate::{
    frame::{Facts, PROGRAM_MOST},
    program_path, read_answer,
};

/// Which start of the machine it is. The kernel draws a new one each time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Boot(pub String);

/// Why the timer that brings old settings back does not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoTimer {
    /// The machine has no systemd.
    NoSystemd,
    /// Its files could not be written.
    Files(Why),
    /// systemd did not do it.
    Refused,
}

/// Why the file of a new program does not become the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fails {
    NotStarted,
    /// It ended with an error, or took too long.
    Ended,
    NoAnswer,
}

pub trait Machine {
    /// The user that the program acts as.
    fn user(&self) -> u32;
    fn boot(&self) -> Read<Boot>;
    fn now(&self) -> Read<Moment>;
    /// When the SSH connection began over which this order came. [`Read::NotThere`] when the program was not started over SSH.
    fn connected(&self) -> Read<Moment>;
    /// At which port of this machine that connection came in. A firewall has to leave it open.
    fn way_in(&self) -> Read<BTreeSet<u16>>;
    /// The process of that connection, and who signed in. An order that ends connections has to leave this one open.
    fn came_by(&self) -> Read<CameBy>;
    /// The file of the running program.
    fn own_file(&self) -> Read<Zeroizing<Vec<u8>>>;
    fn limit(&self, limit: Limit);
    /// # Errors
    ///
    /// The kernel refused it, and no order may begin.
    fn keep_only(&self, rights: &[Right]) -> io::Result<()>;
    /// From now on `NAME undo` is started once a minute, also after a restart of the machine.
    ///
    /// # Errors
    ///
    /// [`NoTimer`]. Then nothing may be changed that needs it.
    fn wake(&self, name: &'static str) -> Result<(), NoTimer>;
    /// Ends that.
    ///
    /// # Errors
    ///
    /// [`NoTimer`]. The timer goes on, finds nothing to do and tries to end itself.
    fn rest(&self, name: &'static str) -> Result<(), NoTimer>;
    /// Starts another file of the program with the word `check`, which says what it is.
    ///
    /// # Errors
    ///
    /// [`Fails`].
    fn ask(&self, program: &Path) -> Result<Facts, Fails>;
}

/// The machine that the program runs on.
pub struct Real;

/// The words of systemd for "once a minute". When it is time, the program decides itself, with its own clock.
///
/// `OnActiveSec` counts from the start of the timer, and systemd starts it at each start of the machine too. `OnBootSec` would be wrong here: on a machine
/// that runs for longer, that time is over already, and the undo would start at once, in the middle of the order that makes the change.
fn units(name: &str) -> [(String, String); 2] {
    let about = "Settings that nobody confirmed go back";
    [
        (format!("{name}-undo.service"), format!("[Unit]\nDescription={about}\n\n[Service]\nType=oneshot\nExecStart={} undo\n", program_path(name))),
        (
            format!("{name}-undo.timer"),
            format!("[Unit]\nDescription={about}\n\n[Timer]\nOnActiveSec=1min\nOnUnitActiveSec=1min\nAccuracySec=5s\n\n[Install]\nWantedBy=timers.target\n"),
        ),
    ]
}

/// The folders of the programs of a system, for a started program.
static FOLDERS: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// Where a program of the system is, for example `/usr/bin/systemctl`. It is looked for in the folders of the system only.
///
/// [`Read::NotThere`] when the machine does not have it.
pub fn system_path(name: &str) -> Read<PathBuf> {
    for folder in FOLDERS.split(':') {
        let path = Path::new(folder).join(name);
        match fs::metadata(&path) {
            Ok(about) if about.is_file() => return Read::Known(path),
            Ok(_) => {}
            Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => {}
            Err(error) => return Read::NotKnown(Why::Failed(error.kind())),
        }
    }
    Read::NotThere
}

/// A program of the system, which starts with `PATH` as its one variable.
///
/// [`Read::NotThere`] when the machine does not have it.
pub fn system_program<W: AsRef<std::ffi::OsStr>>(name: &str, words: impl IntoIterator<Item = W>, time: Duration) -> Read<Run> {
    system_path(name).and_then(|path| {
        let mut variables = Variables::none();
        match variables.set("PATH", FOLDERS) {
            Ok(()) => Read::Known(Run::new(Program::file(path), words, Env::Named(variables), Time::AtMost(time))),
            Err(_) => Read::NotKnown(Why::Unreadable),
        }
    })
}

fn systemctl(words: &[&str]) -> Result<(), NoTimer> {
    let run = match system_program("systemctl", words, Duration::from_secs(60)) {
        Read::Known(run) => run,
        Read::NotThere => return Err(NoTimer::NoSystemd),
        Read::NotKnown(_) => return Err(NoTimer::Refused),
    };
    match run.run() {
        Ok(ran) if ran.went_well() => Ok(()),
        Ok(_) | Err(_) => Err(NoTimer::Refused),
    }
}

impl Machine for Real {
    fn user(&self) -> u32 {
        kernel::user()
    }

    fn boot(&self) -> Read<Boot> {
        azlin_known::text_of(Path::new("/proc/sys/kernel/random/boot_id"), 64).and_then(|text| match text.trim() {
            "" => Read::NotKnown(Why::Unreadable),
            id => Read::Known(Boot(id.to_string())),
        })
    }

    fn now(&self) -> Read<Moment> {
        kernel::now()
    }

    fn connected(&self) -> Read<Moment> {
        super::session::connected()
    }

    fn way_in(&self) -> Read<BTreeSet<u16>> {
        super::session::way_in()
    }

    fn came_by(&self) -> Read<CameBy> {
        super::session::came_by()
    }

    fn own_file(&self) -> Read<Zeroizing<Vec<u8>>> {
        azlin_known::bytes_of(Path::new("/proc/self/exe"), PROGRAM_MOST).map(Zeroizing::new)
    }

    fn limit(&self, limit: Limit) {
        kernel::limit(limit);
    }

    fn keep_only(&self, rights: &[Right]) -> io::Result<()> {
        kernel::keep_only(rights)
    }

    fn wake(&self, name: &'static str) -> Result<(), NoTimer> {
        let place = Place::machine();
        for (unit, text) in units(name) {
            let content = Content { bytes: Zeroizing::new(text.into_bytes()), mode: 0o644 };
            place.put(&Path::new("/etc/systemd/system").join(unit), &content).map_err(NoTimer::Files)?;
        }
        systemctl(&["daemon-reload"])?;
        systemctl(&["enable", "--now", "--quiet", &format!("{name}-undo.timer")])
    }

    fn rest(&self, name: &'static str) -> Result<(), NoTimer> {
        systemctl(&["disable", "--now", "--quiet", &format!("{name}-undo.timer")])
    }

    fn ask(&self, program: &Path) -> Result<Facts, Fails> {
        let run = Run::new(Program::file(program), ["check"], Env::Empty, Time::AtMost(Duration::from_secs(30))).run();
        match run {
            Ok(ran) if ran.went_well() => match ran.out.whole() {
                Ok(printed) => read_answer(printed).map_err(|_| Fails::NoAnswer),
                Err(_) => Err(Fails::NoAnswer),
            },
            Ok(_) => Err(Fails::Ended),
            Err(_) => Err(Fails::NotStarted),
        }
    }
}

#[cfg(test)]
#[path = "machine_test.rs"]
mod machine_test;
