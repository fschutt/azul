//! Pure AAudio stream-read retry and reconnect state machine (compiled on all hosts; NDK calls live in `aaudio.rs`).
//!
//! Empty 100 ms reads (`0` frames) retry up to `MAX_EMPTY_READS` rather than stopping immediately, since
//! newly started or rerouted input streams can delay their first buffer beyond 100 ms. Stream
//! disconnects (`AAUDIO_ERROR_DISCONNECTED`) reopen up to `MAX_REOPENS` before stopping.

/// `AAUDIO_ERROR_DISCONNECTED`: the device behind the stream went away.
pub const ERROR_DISCONNECTED: i32 = -899;

/// Consecutive empty 100 ms reads before stopping (5 s total, covering slow first-buffer startup).
pub const MAX_EMPTY_READS: u32 = 50;

/// Times a disconnected stream is opened again before the microphone is given up.
pub const MAX_REOPENS: u32 = 3;

/// What the reader of the stream does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// `frames` frames arrived: deliver them.
    Deliver(u32),
    /// No frames ready yet: read again.
    Retry,
    /// The system disconnected the stream: open a new one, then read again.
    Reopen,
    /// Stream dead (error or prolonged silence): stop microphone capture.
    Stop,
}

/// How much patience is left, across the reads of one `mic_read`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Patience {
    empty_reads: u32,
    reopens: u32,
}

impl Patience {
    /// A reader with all its patience.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            empty_reads: 0,
            reopens: 0,
        }
    }

    /// What to do after a read that answered `rc` (frames read, or a negative error).
    #[must_use]
    pub fn next(&mut self, rc: i32) -> Action {
        if rc > 0 {
            // Data: the silence so far is over.
            self.empty_reads = 0;
            return Action::Deliver(rc.unsigned_abs());
        }
        if rc == 0 {
            self.empty_reads += 1;
            return if self.empty_reads >= MAX_EMPTY_READS {
                Action::Stop
            } else {
                Action::Retry
            };
        }
        if rc == ERROR_DISCONNECTED && self.reopens < MAX_REOPENS {
            self.reopens += 1;
            self.empty_reads = 0;
            return Action::Reopen;
        }
        Action::Stop
    }
}

#[cfg(test)]
#[path = "aaudio_read_test.rs"]
mod tests;
