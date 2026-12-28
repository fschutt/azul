//! Which process it is. A number alone does not say it: the system gives the number of a process that has ended to another one. So a process is its number,
//! when it started, and since which start of the machine these are counted. Only this value ends a process here.

use std::{fmt, io, str::FromStr};

use crate::sys_process::{ended, moment};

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
    /// It and the processes of its group. It has to lead that group, or have led it.
    ItsGroup,
}

/// How an end went.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The system was told to end it. It is gone when [`Process::runs`] says so, and for a child when somebody has waited for it.
    Told,
    /// There was nothing left to end.
    Gone,
    /// It leads no group of its own: its neighbours would have ended with it. Nothing was done.
    NoGroup,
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

    /// On Linux and macOS a process that has ended counts until its parent has waited for it.
    #[must_use]
    pub fn runs(&self) -> Runs {
        self.against(moment(self.number))
    }

    /// Whether `other` counts from the same start of the machine. On Windows the moment is one of the clock, which goes on over a restart.
    #[cfg(unix)]
    pub(crate) fn same_start(&self, other: &Process) -> bool {
        let start = |process: &Process| process.moment.split_once('-').map(|(_, start)| start.to_string());
        start(self) == start(other)
    }

    fn against(&self, found: io::Result<String>) -> Runs {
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
