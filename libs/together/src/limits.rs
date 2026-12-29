//! What is too much. Everything a stranger or a member sends is counted; what goes over is dropped, and the
//! steps among it come again (they are asked for, or come with the log).

/// The largest frame that is looked at, in bytes: a line of the log on its way to the device it lies on.
pub const FRAME_MAX: usize = 100 * 1024;
/// The largest first word of a connection.
pub const HELLO_MAX: usize = 12 * 1024;
/// The most connections for one document.
pub const PEERS_MAX: usize = 128;
/// Of them, those that have not said who they are.
pub const STRANGERS_MAX: usize = 16;
/// How long somebody may take to say it (ms).
pub const STRANGER_MS: u64 = 20_000;
/// Momentary messages: one in so many milliseconds.
pub const MOMENT_EVERY_MS: u64 = 100;
/// Bytes of steps from one connection: at once, and each second. (A pasted page is about 5,000.)
pub const STEP_BYTES: (f64, f64) = (2_000_000.0, 200_000.0);
/// Frames from one connection: at once, and each second.
pub const FRAMES: (f64, f64) = (3_000.0, 300.0);
/// After so many frames that were none, or not allowed, a connection ends.
pub const BAD_MAX: u32 = 50;
/// How long a device whose connection ended for that is not heard again (ms).
pub const BAD_MS: u64 = 60_000;
/// The longest name somebody shows, in characters.
pub const NAME_MAX: usize = 40;
/// Questions of one guest that wait for the device the document lies on. (A guest's program has eight at a time.)
pub const QUESTIONS_MAX: usize = 32;
/// Messages for the session that wait for its next tick.
pub const INBOX_MAX: usize = 10_000;
/// Connections from one device: two devices may dial each other at the same moment, and an old one ends slowly.
pub const EACH_MAX: usize = 3;
/// Frames under a key that is not known here, one after the other, until that counts as rubbish.
pub const UNKNOWN_KEY_MAX: u32 = 300;
/// The lists are read again because of such a frame at most so often (ms).
pub const KEY_LOOK_MS: u64 = 3_000;
/// Looks at the log and the lists because one connection says that it knows more: at once, and each second.
pub const LOOKS: (f64, f64) = (20.0, 0.5);
/// Whoever is so many lines behind is not waited for: what others type names the newer lines, and they see it with the log.
pub const BEHIND: u64 = 64;
/// Lines of the log that are read at once.
pub const PAGE: usize = if cfg!(test) { 8 } else { 256 };
/// Lines of the past read at once: few, because the newest ones wait meanwhile.
pub const OLD_PAGE: usize = if cfg!(test) { 8 } else { 32 };
/// When lines of the past are asked for again that could not be read.
pub const OLD_AGAIN_MS: u64 = 60_000;
/// A snapshot after so many lines.
pub const SNAPSHOT_EVERY: u64 = if cfg!(test) { 12 } else { 400 };

/// So much at once, and so much more each second.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bucket {
    has: f64,
    most: f64,
    each: f64,
    at: u64,
}

impl Bucket {
    pub(crate) fn new((most, each): (f64, f64), now: u64) -> Bucket {
        Bucket { has: most, most, each, at: now }
    }

    /// Takes so much if it is there.
    pub(crate) fn take(&mut self, much: f64, now: u64) -> bool {
        self.has = (self.has + now.saturating_sub(self.at) as f64 / 1000.0 * self.each).min(self.most);
        self.at = self.at.max(now);
        let there = self.has >= much;
        if there {
            self.has -= much;
        }
        there
    }
}
