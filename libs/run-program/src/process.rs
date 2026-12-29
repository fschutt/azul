//! Which process it is. A number alone does not say it: the system gives the number of a process that has ended to another one. So a process is its number,
//! when it started, and since which start of the machine these are counted. Only this value ends a process here.

use std::{fmt, io, str::FromStr};

use crate::sys_process::{ended, moment, name};

/// One process of this machine, for as long as the machine runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Process {
    number: u32,
    moment: String,
}

/// What became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runs {
    Yes,
    /// Also when another process has its number now, or the machine was started again.
    No,
    /// The system does not say. Do not take it for either.
    NotKnown(io::ErrorKind),
}

/// What is ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    TheProcess,
    /// It and the processes of its group, for example a shell and the `sleep` that it started. It has to lead that group, or have led it.
    ///
    /// When it has ended before, one case cannot be told apart: its group was gone completely, a later process got its number, led a group of its own and
    /// ended too, and the children of that one still run. They are left alone when one of them belongs to another user or is older than this process.
    /// Otherwise they are ended. Whoever has a control group (Linux) or a job object (Windows) for a program ends that instead: it holds nobody else.
    ItsGroup,
}

/// How an end went.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The system was told to end it. It is gone when [`Process::runs`] says so, and for a child when somebody has waited for it.
    Told,
    /// It had ended before.
    Gone,
    /// It is in the group of others, for example in the one of the shell that started it, and they would have ended with it. The process keeps running.
    NoGroup,
    /// It has ended, and the group with its number may be the one of a later process: somebody in it is older than this process or belongs to another
    /// user. That group keeps running.
    NotItsGroup,
    Failed(io::ErrorKind),
}

impl Process {
    /// The process that has this number now. Ask right after the start, while nobody has waited for it: then the number is still its own.
    ///
    /// # Errors
    ///
    /// `NotFound` when there is none; `Unsupported` on a system that is not built yet.
    pub fn of(number: u32) -> io::Result<Process> {
        // 0 and 1 are the system, and a signal to them or to their group would go to everything
        if number < 2 || i32::try_from(number).is_err() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Process { number, moment: moment(number)? })
    }

    #[must_use]
    pub fn number(&self) -> u32 {
        self.number
    }

    /// On Linux and macOS a child that has ended is still [`Runs::Yes`] until its parent has waited for it: so long the system keeps its number. On Windows
    /// it is [`Runs::No`] as soon as it has ended.
    #[must_use]
    pub fn runs(&self) -> Runs {
        self.against(moment(self.number))
    }

    /// The name of the file that runs in it, for a message to the person: `vim`. Linux gives the first 15 characters, macOS the first 31.
    ///
    /// # Errors
    ///
    /// `NotFound` when it has ended.
    pub fn name(&self) -> io::Result<String> {
        let name = name(self.number)?;
        // the number may have gone to another process before the question
        if self.runs() == Runs::No { Err(io::ErrorKind::NotFound.into()) } else { Ok(name) }
    }

    /// Whether `other` counts from the same start of the machine. On Windows the moment is one of the clock, which goes on over a restart.
    #[cfg(unix)]
    pub(crate) fn same_start(&self, other: &Process) -> bool {
        let start = |process: &Process| process.moment.split_once('-').map(|(_, start)| start.to_string());
        start(self) == start(other)
    }

    /// When it started, as numbers that can be compared within one start of the machine.
    #[cfg(unix)]
    pub(crate) fn began(&self) -> Option<(u64, u64)> {
        let (began, _) = self.moment.split_once('-')?;
        let (whole, part) = began.split_once('.').unwrap_or((began, "0"));
        Some((whole.parse().ok()?, part.parse().ok()?))
    }

    pub(crate) fn against(&self, found: io::Result<String>) -> Runs {
        match found {
            Ok(moment) if moment == self.moment => Runs::Yes,
            Ok(_) => Runs::No,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Runs::No,
            Err(error) => Runs::NotKnown(error.kind()),
        }
    }

    /// Ends it at once, without a word to it. Another process that has its number now is left alone.
    pub fn end(&self, what: What) -> Ended {
        ended(self, what)
    }
}

/// The words for a file: `NUMBER MOMENT`.
impl fmt::Display for Process {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.number, self.moment)
    }
}

/// These words do not name a process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoProcess;

impl FromStr for Process {
    type Err = NoProcess;

    fn from_str(text: &str) -> Result<Process, NoProcess> {
        let (number, moment) = text.trim_end().split_once(' ').ok_or(NoProcess)?;
        let number = number.parse().map_err(|_| NoProcess)?;
        let known = |letter: char| letter.is_ascii_alphanumeric() || "-:.".contains(letter);
        if number < 2 || i32::try_from(number).is_err() || moment.is_empty() || !moment.chars().all(known) {
            return Err(NoProcess);
        }
        Ok(Process { number, moment: moment.to_string() })
    }
}

#[cfg(test)]
#[path = "process_test.rs"]
mod tests;
