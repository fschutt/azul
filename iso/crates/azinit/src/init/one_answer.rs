//! A small program that init starts for one question, up to its one answer.
//!
//! init gives it what the question is about as its standard input: a disk that is open, or a packet from the network. The answer comes over a line of its own,
//! and the end of the program is the end of the answer. What the program is, and what it may do, is a matter of its own file: `disk_program.rs`, `net_reader.rs`.

use std::{
    io::{self, Read as _},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use super::disk_program::ask::{end, process_of, Process};
use crate::util::{
    logrec::Source,
    sys_raw::{self, RunAs},
};

/// How much a program may say, and how long it may take.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: usize,
    pub time: Duration,
}

/// Starts `command` with `input` as all that it has, and gives what it writes until its end. Then it is gone, whatever it does. `role` stands in the log before
/// what it says there.
///
/// # Errors
/// It did not start, it was not done in time, or it said more than an answer has.
pub fn said(
    mut command: Command,
    role: &'static str,
    input: OwnedFd,
    starts_as: RunAs,
    limits: Limits,
) -> io::Result<Vec<u8>> {
    let (line, theirs) = UnixStream::pair()?;
    command
        .env_clear()
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    sys_raw::begin_with(&mut command, starts_as, theirs.into());
    let mut child = command.spawn()?;
    // init's own copy of the other end: with it, the line would never end
    drop(command);
    if let Some(errors) = child.stderr.take() {
        super::log::forward(Source::Init, role, errors);
    }
    let process = process_of(child.id())?;
    let said = up_to_the_end(line, limits);
    match process {
        // it ends by itself after its answer, and one that somebody took over may stay
        Process::Runs(handle) => end(&handle),
        Process::IsGone => {}
    }
    said
}

/// Reads a line up to its end.
///
/// # Errors
/// It does not end in time, or more comes than an answer has.
fn up_to_the_end(mut line: UnixStream, limits: Limits) -> io::Result<Vec<u8>> {
    let since = Instant::now();
    let mut said = Vec::new();
    let mut piece = [0u8; 4096];
    loop {
        let left = limits
            .time
            .checked_sub(since.elapsed())
            .filter(|left| !left.is_zero())
            .ok_or_else(|| {
                let why = format!("no answer in {} s", limits.time.as_secs());
                io::Error::new(io::ErrorKind::TimedOut, why)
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
        if said.len() > limits.bytes {
            let why = format!("more than {} bytes", limits.bytes);
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
    }
}

#[cfg(test)]
#[path = "one_answer_test.rs"]
mod tests;
