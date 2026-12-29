//! Starts the programs that azul-doc needs, for example git and python3.
//!
//! Each start says which variables the program gets, how long it may take, and what of its output is read. A program that is not there is an error with a
//! sentence: `git is not on this machine`.

use std::{ffi::OsStr, path::Path, time::Duration};

use azlin_run_program::{Cap, Env, Output, Program, Rest, Run, Time, GIT, SYSTEM};

/// git works on the files of this computer. A clone of the repository takes some minutes on a slow disk.
const GIT_LIMIT: Duration = Duration::from_secs(15 * 60);

/// A build, or the download of an iOS runtime with its 7 GB.
const LONGEST_STEP: Duration = Duration::from_secs(6 * 3600);

/// The most that is read of an output. A diff between two releases has some megabytes.
const KEPT_BYTES: usize = 256 << 20;

/// What git prints in `folder`, or what went wrong: `git ended with the code 128: fatal: not a git repository`.
pub fn git(folder: &Path, words: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<String, String> {
    let run = Run::new(Program::on_path("git"), words, Env::ours(&[SYSTEM, GIT]), Time::AtMost(GIT_LIMIT));
    text("git", run.folder(folder))
}

/// A script of the repository, which starts in its folder. It may start git and other programs of the path.
pub fn python(repository: &Path, words: impl IntoIterator<Item = impl AsRef<OsStr>>, limit: Duration) -> Run {
    Run::new(Program::on_path("python3"), words, Env::ours(&[SYSTEM, GIT]), Time::AtMost(limit)).folder(repository)
}

/// What the program prints, or what went wrong. `name` stands in that sentence.
pub fn text(name: &str, run: Run) -> Result<String, String> {
    bytes(name, run).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// As [`text`], for a program that prints a picture.
pub fn bytes(name: &str, run: Run) -> Result<Vec<u8>, String> {
    let ran = run.out(Output::Kept(Cap::first(KEPT_BYTES))).run().map_err(|e| e.to_string())?;
    if !ran.went_well() {
        return Err(format!("{name} {}: {}", ran.end, ran.err.text().trim()));
    }
    match ran.out.rest {
        // a server that the program started can hold the output open; what the program itself printed is there
        Rest::Complete | Rest::StillOpen { dropped: 0 } => Ok(ran.out.bytes),
        Rest::Dropped(_) | Rest::StillOpen { .. } => Err(format!("{name} printed more than {KEPT_BYTES} bytes")),
        Rest::Broken(why) => Err(format!("the output of {name} could not be read: {why}")),
    }
}

/// A step of a build, or a tool whose words belong to the person: they appear at the terminal, it can ask there, and Ctrl+C reaches it.
///
/// It gets the environment of the person, as if its command line were typed at the terminal: a build reads settings of cargo, Xcode and the Android
/// tools that no list can name.
pub fn step(program: Program, words: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Run {
    let person = Env::WholeOfThePerson { because: "a step of a build in the checkout of the person, as if it were typed at the terminal" };
    Run::new(program, words, person, Time::AtMost(LONGEST_STEP)).may_ask_at_the_terminal().out(Output::Ours).err(Output::Ours)
}

/// Runs a [`step`]. `name` stands in the sentence about an error.
pub fn done(name: &str, step: Run) -> Result<(), String> {
    let ran = step.run().map_err(|e| e.to_string())?;
    if ran.went_well() {
        Ok(())
    } else {
        Err(format!("{name} {}", ran.end))
    }
}

/// Opens a report in the browser of the person.
pub fn show(report: &Path) {
    println!("Opening report in browser...");
    if let Err(e) = open::that_detached(report) {
        eprintln!("{} could not be opened: {e}", report.display());
    }
}

#[cfg(test)]
#[path = "tool_test.rs"]
mod tests;
