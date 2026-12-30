//! init's side of `azinit disk`: it opens the disk, starts the program for one question, and looks at the answer before anybody uses it.
//!
//! init opens a device by the name that the kernel gave it, and the program gets the open device. So the program cannot ask another disk than the one that
//! init means, and it needs no right to open any.
//!
//! A disk that hangs keeps its program waiting in the kernel, where nothing can end it before the disk answers. Whoever calls this therefore does so on a thread
//! that may stay behind, with one question at a time for each disk (`sys::run_bounded` for the census, the thread `smartd` for the health).

use std::{
    fs::File,
    io::{self, Read as _},
    os::{
        fd::{AsFd as _, OwnedFd},
        unix::{fs::OpenOptionsExt as _, net::UnixStream},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azlin_proto::{
    disklife::health::{DiskHealth, Identity, TestKind},
    units::{NodeClock, UnixSecs},
};
use rustix::{
    event::{poll, PollFd, PollFlags},
    fs::OFlags,
    process::{pidfd_open, pidfd_send_signal, Pid, PidfdFlags, Signal},
};
use serde::de::DeserializeOwned;

use super::{this_program, Question, Start, Told, USER};
use crate::{
    contract::roles,
    s3d::smart::Speaks,
    util::{
        logrec::Source,
        safe_fs::open_flags,
        sys_raw::{self, RunAs},
    },
};

/// More than any answer: the longest is the health of a disk with its 21 last self-tests.
const ANSWER_MOST: usize = 64 << 10;
/// How long one answer may take. The longest is that of a SAS disk that answers no command: fifteen of them, five seconds each.
const LONGEST: Duration = Duration::from_secs(120);
/// The longest label that a superblock of XFS and a boot sector of FAT have room for.
const XFS_LABEL_MOST: usize = 12;
const FAT_LABEL_MOST: usize = 11;
/// The longest sentence about what did not work.
const WHY_MOST: usize = 1024;
/// The longest name of a model or of a firmware. A disk has 40 letters for it.
const NAME_MOST: usize = 128;
/// More self-tests than a disk remembers.
const TESTS_MOST: usize = 32;

/// Why there is no answer. The words are for the log.
#[derive(Debug)]
pub struct NoAnswer(String);

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The program that is asked, and as whom it starts. A test asks another one.
pub struct Asked<'a> {
    pub exe: &'a Path,
    pub starts_as: RunAs,
}

/// What is at the start of the device `dev` (`sda`, `nvme0n1p3`).
///
/// # Errors
/// The program did not start or did not answer. That a device does not open is an answer: [`Start::Unreadable`].
pub fn start_of(dev: &str) -> Result<Start, NoAnswer> {
    // without O_NONBLOCK: a card reader says here that it has no card
    let Ok(disk) = open(dev, OFlags::empty()) else {
        return Ok(Start::Unreadable);
    };
    let asked = Asked {
        exe: &this_program(),
        starts_as: RunAs::User(USER),
    };
    asked.start_of(disk)
}

/// The health of the disk `dev` that is mounted as `label`, read at `now`. What fails is named in `error`.
#[must_use]
pub fn health_of(dev: &str, label: &str, now: UnixSecs<NodeClock>) -> DiskHealth {
    let known = DiskHealth {
        label: label.to_string(),
        dev: dev.to_string(),
        at: now.get(),
        ..DiskHealth::default()
    };
    let Some(speaks) = Speaks::of(dev) else {
        return DiskHealth {
            error: Some(format!(
                "{dev} has no SMART the node can reach (a RAID volume, virtio or NVMe); a controller must be in HBA mode"
            )),
            ..known
        };
    };
    let known = DiskHealth {
        protocol: speaks.into(),
        ..known
    };
    match with_rights(dev, Question::Health(speaks)) {
        Ok(said) => as_known(known, said),
        Err(why) => DiskHealth {
            error: Some(why.to_string()),
            ..known
        },
    }
}

/// Starts a self-test on the disk `dev`, or ends the one that runs (none).
///
/// # Errors
/// The disk did not take the command, or it has no self-tests that the node can reach.
pub fn self_test(dev: &str, kind: Option<TestKind>) -> Result<(), String> {
    let speaks =
        Speaks::of(dev).ok_or_else(|| format!("{dev} has no self-tests the node can reach"))?;
    match with_rights(dev, Question::SelfTest(speaks, kind)) {
        Ok(Told::Done) => Ok(()),
        Ok(Told::Refused(why)) => Err(plain(&why, WHY_MOST)),
        Err(why) => Err(why.to_string()),
    }
}

/// A question to the firmware. The program starts as root, because it has to keep one right over the change of its user, and it gives up the others itself.
fn with_rights<A: DeserializeOwned>(dev: &str, question: Question) -> Result<A, NoAnswer> {
    let disk =
        open(dev, OFlags::NONBLOCK).map_err(|error| NoAnswer(format!("/dev/{dev}: {error}")))?;
    let asked = Asked {
        exe: &this_program(),
        starts_as: RunAs::WhoStartsIt,
    };
    asked.answer(disk, question)
}

/// Opens `/dev/<dev>` to read. `dev` is a name of the kernel and never a path.
fn open(dev: &str, more: OFlags) -> io::Result<File> {
    if dev.is_empty() || dev.contains('/') || dev.contains("..") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{dev:?} is not a disk's name"),
        ));
    }
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(open_flags(more))
        .open(format!("/dev/{dev}"))
}

impl Asked<'_> {
    /// What is at the start of the open device `disk`.
    ///
    /// # Errors
    /// The program did not start, or what it said is no answer.
    pub fn start_of(&self, disk: File) -> Result<Start, NoAnswer> {
        looked_at(self.answer(disk, Question::Start)?)
    }

    /// Starts the program with `disk` as all that it has, and waits for its answer.
    fn answer<A: DeserializeOwned>(&self, disk: File, question: Question) -> Result<A, NoAnswer> {
        let word = question.word();
        let no =
            |why: &dyn std::fmt::Display| NoAnswer(format!("azinit {} {word}: {why}", roles::DISK));
        let said = self
            .said(disk, question, LONGEST)
            .map_err(|error| no(&error))?;
        // the text is not repeated: a disk may have written it
        serde_json::from_slice(&said).map_err(|_| {
            no(&format!(
                "{} bytes that are no answer to this question",
                said.len()
            ))
        })
    }

    /// What the program writes until its end, within `longest`. After that it is gone, whatever it does.
    ///
    /// # Errors
    /// It did not start, it was not done in time, or it said more than any answer has.
    pub fn said(&self, disk: File, question: Question, longest: Duration) -> io::Result<Vec<u8>> {
        let (line, theirs) = UnixStream::pair()?;
        let mut command = Command::new(self.exe);
        command
            .args([roles::DISK, question.word()])
            .env_clear()
            .stdin(OwnedFd::from(disk))
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        sys_raw::begin_with(&mut command, self.starts_as, theirs.into());
        let mut child = command.spawn()?;
        // init's own copy of the other end: with it, the line would never end
        drop(command);
        if let Some(errors) = child.stderr.take() {
            crate::init::log::forward(Source::Init, roles::DISK, errors);
        }
        let process = process_of(child.id())?;
        let said = up_to_the_end(line, longest);
        match process {
            // It ends by itself after its answer. One that a disk took over may stay, and one that is late waits for the disk.
            Process::Runs(handle) => end(&handle),
            Process::IsGone => {}
        }
        said
    }
}

/// The program after its start.
#[derive(Debug)]
pub(in crate::init) enum Process {
    /// The main loop takes the exit of every child. This handle means the same process also after that, and never one that got its number later.
    Runs(OwnedFd),
    /// It has ended, and the main loop has taken its exit already. What it wrote still stands in the line.
    IsGone,
}

/// The child with the number `number`, which was started just now.
///
/// # Errors
/// init gets no handle for it, for example because it has too many open. Its line breaks when this comes back, but nobody can end it.
pub(in crate::init) fn process_of(number: u32) -> io::Result<Process> {
    let pid = i32::try_from(number)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("it has no number"))?;
    match pidfd_open(pid, PidfdFlags::empty()) {
        Ok(handle) => Ok(Process::Runs(handle)),
        Err(rustix::io::Errno::SRCH) => Ok(Process::IsGone),
        Err(error) => Err(io::Error::other(format!(
            "no handle for process {number}, which may still run: {error}"
        ))),
    }
}

/// Ends a process and waits until it is gone, which a disk that hangs can hold up.
pub(in crate::init) fn end(process: &OwnedFd) {
    // drop: an error means that it has ended already
    let _ = pidfd_send_signal(process, Signal::KILL);
    let mut gone = [PollFd::new(process, PollFlags::IN)];
    while let Err(rustix::io::Errno::INTR) = poll(&mut gone, None) {}
}

/// Reads a line up to its end.
///
/// # Errors
/// It does not end within `longest`, or more comes than an answer has.
fn up_to_the_end(mut line: UnixStream, longest: Duration) -> io::Result<Vec<u8>> {
    let since = Instant::now();
    let mut said = Vec::new();
    let mut piece = [0u8; 4096];
    loop {
        let left = longest
            .checked_sub(since.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("no answer in {} s", longest.as_secs()),
                )
            })?;
        line.set_read_timeout(Some(left))?;
        let more = match line.read(&mut piece) {
            Ok(0) => return Ok(said),
            Ok(more) => more,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::Interrupted
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(error) => return Err(error),
        };
        said.extend(piece.iter().take(more));
        if said.len() > ANSWER_MOST {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("more than {ANSWER_MOST} bytes"),
            ));
        }
    }
}

/// The start of a device, when it can be one. A label is a folder's name later, and part of an answer to the store.
fn looked_at(start: Start) -> Result<Start, NoAnswer> {
    if let Start::Read { xfs, fat, .. } = &start {
        let volume = xfs.as_ref().map_or(0, |v| v.label.chars().count());
        let fat = fat.as_ref().map_or(0, |label| label.chars().count());
        if volume > XFS_LABEL_MOST || fat > FAT_LABEL_MOST {
            let why = "a label that is longer than the place for it on a disk";
            return Err(NoAnswer(why.into()));
        }
    }
    Ok(start)
}

/// What the program said of a disk, with what init knows itself: which disk it is, how it was asked, and when. The program is not believed there.
fn as_known(known: DiskHealth, said: DiskHealth) -> DiskHealth {
    let DiskHealth {
        label: _,
        dev: _,
        at: _,
        protocol: _,
        smart,
        identity,
        mut tests,
        predicts_failure,
        error,
    } = said;
    tests.log.truncate(TESTS_MOST);
    DiskHealth {
        smart,
        identity: identity.map(|i| Identity {
            model: plain(&i.model, NAME_MOST),
            firmware: plain(&i.firmware, NAME_MOST),
            zoned: plain(&i.zoned, NAME_MOST),
            ..i
        }),
        tests,
        predicts_failure,
        error: error.map(|why| plain(&why, WHY_MOST)),
        ..known
    }
}

/// A text of the program, no longer than `most` letters and without the signs that move the cursor of a terminal.
pub(in crate::init) fn plain(text: &str, most: usize) -> String {
    text.chars()
        .take(most)
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect()
}

#[cfg(test)]
#[path = "ask_test.rs"]
mod tests;
