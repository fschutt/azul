//! A panic of the engine itself (the host), told apart from what the guest prints. Wasmer 7.6.0 ends `wasmer run` with exit 0
//! after a panic in a worker thread, so the exit code does not say it; the error output does, but the guest writes to the same
//! stream and may print a real panic message of Rust itself (a `#[should_panic]` test does).
//!
//! So each run of the engine gets a fresh random tag in the environment of the engine process ([`TAG_ENV`]). The guest never
//! sees it: AzCI gives the guest its variables only as `--env NAME=VALUE` words, never the environment of the host. The engine of
//! the tool store and the Wasmer inside AzCI print one line after the panic message of Rust, made by [`line`]. A line of the error
//! output that starts with that line's head and the tag of the run fails the job ([`reason_in`]), whatever the exit code; a line
//! with another tag, or a panic message without one, is the guest's and fails nothing.

use std::{
    io::{BufRead, BufReader, Read, Write},
    process::Command,
    sync::{Arc, Mutex, PoisonError},
};

use azul_crypto::{rng::OsRng, Rng};

use crate::{job::Status, secrets::Copied};

/// The variable of the engine process that holds the tag of the run.
pub const TAG_ENV: &str = "WASMER_HOST_PANIC_TAG";

/// The head of the line of a host panic, before the tag.
const HEAD: &str = "wasmer host panic [";

/// The most characters of a tagged line that a reason keeps.
pub const REASON_CHARS: usize = 300;

/// The exit code a job records when the engine panicked and still ended with 0: the one of an abort.
pub const PANIC_EXIT: i32 = 134;

/// A new tag: 16 bytes of the random source of the system, as 32 lowercase hex digits.
pub fn new_tag() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    OsRng.fill(&mut bytes).map_err(|_| "the system gives no random bytes for the tag of the engine run".to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether `text` has the form of a tag: 32 lowercase hex digits.
pub fn is_tag(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The line the engine prints after a panic of its own: `wasmer host panic [<tag>]: panicked at <place>: <message>`, every run
/// of white space in it one space. `place` is `<file>:<line>:<column>`.
#[cfg_attr(not(all(feature = "embedded", panic = "unwind")), allow(dead_code))]
pub fn line(tag: &str, place: &str, message: &str) -> String {
    let text = format!("panicked at {place}: {message}");
    format!("{HEAD}{tag}]: {}", text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The reason a job fails for, when `text` (one line of the error output, from its first character) is the line of a host panic
/// with `tag`: `the engine panicked (host): <rest of the line>`, at most [`REASON_CHARS`] characters of it. `None` for any other line,
/// and for every line when `tag` is not a tag.
pub fn reason_in(text: &str, tag: &str) -> Option<String> {
    if !is_tag(tag) {
        return None;
    }
    let rest = text.strip_prefix(HEAD)?.strip_prefix(tag)?.strip_prefix("]: ")?;
    let rest = rest.trim_end_matches(['\n', '\r']);
    Some(format!("the engine panicked (host): {}", rest.chars().take(REASON_CHARS).collect::<String>()))
}

/// The first reason in a whole error output, line by line.
pub fn reason_in_output(output: &str, tag: &str) -> Option<String> {
    output.lines().find_map(|text| reason_in(text, tag))
}

/// The status and the exit code of a job whose engine ended with `ended`, given the reason of a host panic when there was one. A
/// panic fails a job the exit code passed, which then records [`PANIC_EXIT`]; a job that failed or was cancelled stays so.
pub fn judge(ended: (Status, Option<i32>), panic: Option<&str>) -> (Status, Option<i32>) {
    match (ended, panic) {
        ((Status::Passed, _), Some(_)) => (Status::Failed, Some(PANIC_EXIT)),
        (ended, _) => ended,
    }
}

/// The tag of one engine run and the first reason of a host panic seen in its error output. A clone looks at the same run, so the
/// thread that reads the stream and the one that waits for the process share it.
#[derive(Clone, Debug)]
pub struct Watch {
    tag: String,
    found: Arc<Mutex<Option<String>>>,
}

impl Watch {
    /// A watch with a new tag ([`new_tag`]).
    pub fn new() -> Result<Watch, String> {
        Ok(Watch::with_tag(new_tag()?))
    }

    /// A watch for a given tag.
    pub fn with_tag(tag: String) -> Watch {
        Watch { tag, found: Arc::new(Mutex::new(None)) }
    }

    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// Puts the tag into the environment of the engine process. It goes nowhere else: never into a `--env` word, which is what the
    /// guest gets.
    pub fn give(&self, command: &mut Command) {
        command.env(TAG_ENV, &self.tag);
    }

    /// Looks at one line of the error output, from its first byte. The first reason found is kept.
    pub fn look(&self, line: &[u8]) {
        if !line.starts_with(HEAD.as_bytes()) {
            return;
        }
        if let Some(reason) = reason_in(&String::from_utf8_lossy(line), &self.tag) {
            self.found.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(reason);
        }
    }

    /// The reason of the host panic of the run, when its line was seen.
    pub fn found(&self) -> Option<String> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Copies a stream to `to` and looks at each of its lines. A line that runs on is read in pieces of 64 KiB, and only its first
    /// piece is looked at.
    pub fn pass(&self, from: impl Read, mut to: impl Write) -> Copied {
        let mut end = Copied::Whole;
        let mut from = BufReader::new(from);
        let (mut piece, mut fresh) = (Vec::new(), true);
        loop {
            piece.clear();
            match (&mut from).take(1 << 16).read_until(b'\n', &mut piece) {
                Ok(0) => return end,
                Err(why) => return Copied::Unread(why),
                Ok(_) => {}
            }
            if fresh {
                self.look(&piece);
            }
            fresh = piece.ends_with(b"\n");
            if let (Err(why), Copied::Whole) = (to.write_all(&piece), &end) {
                end = Copied::Unwritten(why);
            }
        }
    }
}

#[cfg(test)]
#[path = "host_panic_test.rs"]
mod tests;
