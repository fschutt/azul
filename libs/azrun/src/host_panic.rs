//! A panic of the engine itself (the host), told apart from what the guest prints. Wasmer 7.6.0 ends `wasmer run` with exit 0
//! after a panic in a worker thread, so the exit code does not say it; the error output does, but the guest writes to the same
//! stream and may print a real panic message of Rust itself.
//!
//! So each process of the engine gets a fresh random tag in its own environment ([`TAG_ENV`]). The guest never sees it: the
//! runner gives the guest its variables only as `--env NAME=VALUE` words. The engine of the tool store prints, after the panic
//! message of Rust, the line `wasmer host panic [<tag>]: panicked at <file>:<line>:<column>: <message>` (the format is defined in
//! libs/azci/src/host_panic.rs). A line of the error output that starts with the head and the tag of the run fails a job
//! ([`reason_in`]), whatever the exit code; a line with another tag, or a panic message without one, is the guest's.

use std::sync::{Arc, Mutex, PoisonError};

use azlin_sdt::rng::{OsRng, Rng};

/// The variable of the engine process that holds the tag of the run.
pub const TAG_ENV: &str = "WASMER_HOST_PANIC_TAG";

/// The head of the line of a host panic, before the tag.
const HEAD: &str = "wasmer host panic [";

/// The most characters of a tagged line that a reason keeps.
pub const REASON_CHARS: usize = 300;

/// The exit code a job records when the engine panicked and still ended with 0: the one of an abort.
pub const PANIC_EXIT: i32 = 134;

/// A new tag: 16 bytes of the random source of the system, as 32 lowercase hex digits.
///
/// # Errors
///
/// A sentence when the system gives no random bytes.
pub fn new_tag() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    OsRng.fill(&mut bytes).map_err(|_| "the system gives no random bytes for the tag of the engine".to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Whether `text` has the form of a tag: 32 lowercase hex digits.
#[must_use]
pub fn is_tag(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The reason a job fails for, when `text` (one line of the error output, from its first character) is the line of a host panic
/// with `tag`: `the engine panicked (host): <rest of the line>`, at most [`REASON_CHARS`] characters of it. `None` for any other
/// line, and for every line when `tag` is not a tag.
#[must_use]
pub fn reason_in(text: &str, tag: &str) -> Option<String> {
    if !is_tag(tag) {
        return None;
    }
    let rest = text.strip_prefix(HEAD)?.strip_prefix(tag)?.strip_prefix("]: ")?;
    let rest = rest.trim_end_matches(['\n', '\r']);
    Some(format!("the engine panicked (host): {}", rest.chars().take(REASON_CHARS).collect::<String>()))
}

/// The tag of one process of the engine and the first reason of a host panic seen in its error output. A clone looks at the same
/// process, so the thread that reads the stream and the one that waits for the process share it.
#[derive(Clone, Debug)]
pub struct Watch {
    tag: String,
    found: Arc<Mutex<Option<String>>>,
}

impl Watch {
    #[must_use]
    pub fn new(tag: String) -> Watch {
        Watch { tag, found: Arc::new(Mutex::new(None)) }
    }

    /// Looks at one line of the error output, from its first character. The first reason found is kept.
    pub fn look(&self, line: &str) {
        if let Some(reason) = reason_in(line, &self.tag) {
            self.found.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(reason);
        }
    }

    /// The reason of the host panic, when its line was seen.
    #[must_use]
    pub fn found(&self) -> Option<String> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
#[path = "host_panic_test.rs"]
mod tests;
