//! The programs and processes of the system that the orders use: `sshd`, `nft`, `systemctl` and the ones of apt.
//!
//! Each is started by its path with words of its own. No shell is between, so a word stays one word whatever is in it.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_known::Read;
use azlin_orders::server::{
    processes::{self, Process, Signal},
    system_path, system_program,
};
use azlin_run_program::{End, Input};
use zeroize::Zeroizing;

/// How a program of the system answered.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answered {
    /// It ended with 0, and printed this.
    Well(String),
    /// It ended with another code.
    Badly,
    /// The server does not have it.
    NotThere,
    /// It did not start, took too long, or printed something that is no text.
    NoAnswer,
}

pub trait System {
    /// Where the program is.
    fn path(&self, program: &str) -> Read<PathBuf>;
    /// Runs it with these words and this input, for `time` at the most.
    fn run(&self, program: &str, words: &[&str], input: &str, time: Duration) -> Answered;

    /// Runs it without an input. All programs here answer at once.
    fn ask(&self, program: &str, words: &[&str]) -> Answered {
        self.run(program, words, "", Duration::from_secs(60))
    }

    /// Tells a process to end. `proc` is `/proc`. [`Read::NotThere`] when it has ended already.
    fn end(&self, proc: &Path, process: &Process, signal: Signal) -> Read<()> {
        processes::end(proc, process, signal)
    }

    /// Lets time go by, for a program that needs a moment to end.
    fn wait(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// The server that the program runs on.
pub struct Real;

impl System for Real {
    fn path(&self, program: &str) -> Read<PathBuf> {
        system_path(program)
    }

    fn run(&self, program: &str, words: &[&str], input: &str, time: Duration) -> Answered {
        let run = match system_program(program, words, time) {
            Read::Known(run) => run,
            Read::NotThere => return Answered::NotThere,
            Read::NotKnown(_) => return Answered::NoAnswer,
        };
        match run.input(Input::Bytes(Zeroizing::new(input.as_bytes().to_vec()))).run() {
            Ok(ran) if ran.went_well() => match ran.out.whole().map(|printed| String::from_utf8(printed.to_vec())) {
                Ok(Ok(text)) => Answered::Well(text),
                Ok(Err(_)) | Err(_) => Answered::NoAnswer,
            },
            Ok(ran) => match ran.end {
                End::Code(_) => Answered::Badly,
                End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Answered::NoAnswer,
            },
            Err(_) => Answered::NoAnswer,
        }
    }
}
