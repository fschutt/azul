//! A program that is given text on its standard input and answers on its standard output - a formatter -
//! run to its end, with a time it has and a size it may write. The thread it runs on is
//! [`crate::procrun::spawn_filter`].

use std::{path::PathBuf, time::Duration};

use azlin_run_program::{Cap, End, Env, Input, Output, Program, Run, Time, Zeroizing};

/// A program, what it is given, and its limits.
pub struct Filter {
    pub program: String,
    pub args: Vec<String>,
    /// The folder it runs in.
    pub folder: PathBuf,
    /// The PATH it gets (`None`: the app's own).
    pub path: Option<String>,
    /// What it reads.
    pub input: Vec<u8>,
    /// The time it has, and the bytes it may write.
    pub time: Duration,
    pub max_output: usize,
}

/// The time a filter has and the output it may write, unless the caller says otherwise.
pub const TIME: Duration = Duration::from_secs(30);
pub const MAX_OUTPUT: usize = 64 * 1024 * 1024;
/// The bytes of a filter's standard error that are kept.
const ERROR_BYTES: usize = 64 * 1024;

/// How a filter ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterEnd {
    /// The process ended with this exit code (`None`: a signal).
    Exited(Option<i32>),
    /// The process could not start: why.
    NotStarted(String),
    /// It did not end within its time and was ended, with what it had started.
    TimedOut,
    /// It wrote more than it may and was ended.
    TooLarge,
}

/// The process of `filter` run to its end: how it ended, what it wrote (nothing when it was ended by us) and what
/// it said on its standard error.
#[must_use]
pub fn run(filter: Filter) -> (FilterEnd, Vec<u8>, String) {
    let env = Env::WholeOfThePerson { because: "it is a tool of the person, which finds its own settings there, for example RUSTUP_HOME" };
    let mut run = Run::new(Program::named(&filter.program), &filter.args, env, Time::AtMost(filter.time))
        .folder(&filter.folder)
        .input(Input::Bytes(Zeroizing::new(filter.input)))
        .out(Output::Kept(Cap::first(filter.max_output).ends_over()))
        .err(Output::Kept(Cap::first(ERROR_BYTES)))
        .variable("NO_COLOR", "1")
        .variable("TERM", "dumb");
    if let Some(path) = &filter.path {
        run = run.variable("PATH", path);
    }
    let ran = match run.run() {
        Ok(ran) => ran,
        Err(not) => return (FilterEnd::NotStarted(not.to_string()), Vec::new(), String::new()),
    };
    let said = ran.err.text().into_owned();
    match ran.end {
        End::Code(code) => (FilterEnd::Exited(Some(code)), ran.out.bytes, said),
        End::Signal(_) | End::Stopped | End::NotKnown(_) => (FilterEnd::Exited(None), ran.out.bytes, said),
        End::OverTime(_) | End::Quiet(_) => (FilterEnd::TimedOut, Vec::new(), said),
        End::TooMuch => (FilterEnd::TooLarge, Vec::new(), said),
    }
}

#[cfg(test)]
#[path = "filter_test.rs"]
mod tests;
