//! A new computer comes into an account: `azdrive cloud join`, which runs for as long as the person needs.
//!
//! ```text
//! phone                                              laptop, which is in the account
//! join: makes its keys, shows a code and words
//!                                                    invite: reads the code; the person types the words
//!                                                            signs, and prints one line `azlin://...&account=...`
//! gets the line on its standard input, asks the
//! storage whether it is in, and ends
//! ```
//!
//! Until it is in, the keys of the new computer are in the memory of this one process and nowhere else. So `join`
//! is one process with a line in the middle, and not two commands.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use azlin_run_program::{Input, Running, Time};
use serde::Deserialize;

use super::computers::{came_of, Came, Computer};
use crate::ctl::look;

/// How long a new computer may take until it shows its code. It makes its keys first.
const CODE_WITHIN: Duration = Duration::from_secs(30);
/// How long `join` runs at most, with the time that the other computer needs.
const JOIN: Duration = Duration::from_secs(300);
/// The pause between two looks for the code.
const LOOK: Duration = Duration::from_millis(50);

/// What a new computer has on its screen. `azdrive` writes the file whole or not at all.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Shown {
    /// What the other computer reads.
    pub code: String,
    /// What the person compares.
    pub words: String,
}

impl Shown {
    /// The same words in the opposite order, as from a person who did not look.
    ///
    /// # Errors
    /// They would be the same.
    pub fn other_words(&self) -> Result<String, String> {
        let turned: Vec<&str> = self.words.split_whitespace().rev().collect();
        let turned = turned.join(" ");
        if turned == self.words {
            return Err(format!("no words to compare: {:?}", self.words));
        }
        Ok(turned)
    }
}

/// A new computer that waits for the line. When this is dropped, its program ends.
pub struct Waiting {
    pub computer: Computer,
    pub shown: Shown,
    running: Running,
}

/// What a `join` does at first.
pub enum Begins {
    Shows(Box<Waiting>),
    /// It ended without a code, for example because this computer is in an account already.
    Ended(Came),
}

impl Waiting {
    /// The person gives it the line that the other computer has printed.
    ///
    /// # Errors
    /// The line cannot be handed over, or the program gave no answer that can be read.
    pub async fn hears(mut self, line: &str) -> Result<Came, String> {
        let what = format!("{} join", self.computer.name());
        let input = self.running.input().take();
        let mut input = input.ok_or_else(|| format!("{what}: it has no input"))?;
        match writeln!(input, "{line}") {
            Ok(()) => {}
            // it has ended already, and its answer says why
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => {}
            Err(e) => return Err(format!("{what}: its input: {e}")),
        }
        drop(input);
        let running = self.running;
        let ran = tokio::task::spawn_blocking(move || running.wait()).await;
        came_of(&ran.map_err(|e| format!("{what}: {e}"))?).map_err(|why| format!("{what}: {why}"))
    }
}

impl Computer {
    /// Begins to come into an account, up to the code that it shows. `file` is a name that this computer has not
    /// used yet.
    ///
    /// # Errors
    /// It cannot be started, or it shows no code and does not end either.
    pub async fn begins_to_join(&self, file: &str) -> Result<Begins, String> {
        let what = format!("{} join", self.name());
        let file = self.beside(file);
        let more = [OsString::from("--out"), file.clone().into_os_string()];
        let run = self.run_of("join", &more, Time::AtMost(JOIN))?;
        let running = run.input(Input::Written).start();
        let mut running = running.map_err(|e| format!("{what}: {e}"))?;
        let started = Instant::now();
        loop {
            if let Some(shown) = shown_in(&file)? {
                let computer = self.clone();
                let waiting = Waiting {
                    computer,
                    shown,
                    running,
                };
                return Ok(Begins::Shows(Box::new(waiting)));
            }
            if !running.runs() {
                let came = came_of(&running.wait()).map_err(|why| format!("{what}: {why}"))?;
                return Ok(Begins::Ended(came));
            }
            if started.elapsed() > CODE_WITHIN {
                return Err(format!(
                    "{what}: no code within {} s",
                    CODE_WITHIN.as_secs()
                ));
            }
            tokio::time::sleep(LOOK).await;
        }
    }
}

/// # Errors
/// The disk, or the file has another form.
fn shown_in(file: &Path) -> Result<Option<Shown>, String> {
    if !look::present(file).map_err(|e| format!("{e:#}"))? {
        return Ok(None);
    }
    let fault = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let bytes = std::fs::read(file).map_err(|e| fault(&e))?;
    let shown: Shown = serde_json::from_slice(&bytes).map_err(|e| fault(&e))?;
    if shown.code.is_empty() {
        return Err(fault(&"the code is empty"));
    }
    Ok(Some(shown))
}

#[cfg(test)]
#[path = "joining_tests.rs"]
mod tests;
