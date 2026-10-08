//! The runner: one azctl subprocess per job, on an azul `Thread`.
//!
//! Its pure half (tested without a window): bytes become lines across reads ([`LineBuffer`]),
//! the last lines of a stream are kept ([`Tail`]).

use std::collections::VecDeque;

/// Splits a byte stream into lines across reads (`\n`, a `\r` before it dropped; invalid UTF-8
/// replaced, never lost).
#[derive(Debug, Default)]
pub struct LineBuffer {
    pending: Vec<u8>,
}

impl LineBuffer {
    /// The lines `bytes` completes.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let _ = (bytes, &self.pending);
        todo!()
    }

    /// The last line, if the stream ended without a newline.
    #[must_use]
    pub fn finish(self) -> Option<String> {
        todo!()
    }
}

/// The last `cap` lines of a stream, and how many there were.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tail {
    lines: VecDeque<String>,
    cap: usize,
    total: usize,
}

impl Tail {
    /// Keeps the last `cap` lines.
    #[must_use]
    pub fn new(cap: usize) -> Self {
        let _ = cap;
        todo!()
    }

    pub fn push(&mut self, line: String) {
        let _ = line;
        todo!()
    }

    /// The lines kept, oldest first.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        todo!()
    }

    /// How many lines went through.
    #[must_use]
    pub fn total(&self) -> usize {
        self.total
    }
}

#[cfg(test)]
#[path = "tests/runner_tests.rs"]
mod tests;
