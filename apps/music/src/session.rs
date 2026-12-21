//! Where the listener was: the queue, the position in its song and the volume, kept over a
//! restart in ONE file of the data tree, `music/session.json`. Plain Rust, tested without a
//! window.

use serde::{Deserialize, Serialize};

use crate::queue::PlayQueue;

/// The session's file, in the app's folder of the data tree.
pub const SESSION_FILE: &str = "session.json";

/// While a song plays the position is written this often (seconds).
pub const EVERY_S: u64 = 10;

/// The most songs of a queue that are kept.
const MAX_QUEUE: usize = 100_000;

/// The session file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub queue: PlayQueue,
    pub position_s: f64,
    /// `0.0..=1.0`; the level before a mute while muted.
    pub volume: Option<f32>,
}

impl Session {
    /// The session of a file's text: what does not make sense in it is left out.
    #[must_use]
    pub fn from_json(text: &str) -> Self {
        let mut session: Self = serde_json::from_str(text).unwrap_or_default();
        if !session.queue.is_sound() || session.queue.items.len() > MAX_QUEUE {
            session.queue = PlayQueue::default();
        }
        if !session.position_s.is_finite() || session.position_s < 0.0 {
            session.position_s = 0.0;
        }
        session.volume = session.volume.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        session
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[cfg(test)]
#[path = "session_test.rs"]
mod tests;
