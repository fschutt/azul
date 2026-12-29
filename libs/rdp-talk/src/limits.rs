//! How long and how much. A server that sends without end, asks for a huge picture or stays silent meets one of these.

use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// From the connection to the end of the sign-in.
    pub sign_in: Duration,
    /// From the sign-in until the server has taken our folder. The first sign-in of an account makes its profile, which takes a minute on a small server.
    pub desktop: Duration,
    /// From then to the first key press: the desktop comes up.
    pub settle: Duration,
    /// How long one try to start the script has.
    pub start: Duration,
    /// How long Windows may take to go on after the question for the rights of the administrator.
    pub consent: Duration,
    /// How long the server has to sign the session out after the script ended.
    pub leave: Duration,
    /// All bytes that the server sends in one connection.
    pub received: u64,
    /// The bytes that wait to be sent, when the server asks for more than it takes.
    pub waiting: usize,
    /// One message of the sign-in.
    pub sign_in_message: usize,
    /// One message of the folder. Windows writes at most 64 KiB at a time.
    pub channel_message: usize,
    /// One change of the picture that comes in parts.
    pub picture_parts: usize,
    /// Everything the script writes into the answer.
    pub answer: usize,
    /// The picture of the server.
    pub width: u16,
    pub height: u16,
    /// How often the server may start the picture anew.
    pub restarts: u8,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            sign_in: Duration::from_secs(30),
            desktop: Duration::from_secs(120),
            settle: Duration::from_secs(5),
            start: Duration::from_secs(35),
            consent: Duration::from_secs(60),
            leave: Duration::from_secs(20),
            received: 512 << 20,
            waiting: 4 << 20,
            sign_in_message: 64 << 10,
            channel_message: 1 << 20,
            picture_parts: 16 << 20,
            answer: 4 << 20,
            width: 1920,
            height: 1200,
            restarts: 16,
        }
    }
}

/// How often the line that starts the script is typed at most.
const TRIES: u32 = 5;
/// The line has a time limit on the server; the script gets this much on top to say so.
const AFTER_LINE: Duration = Duration::from_secs(90);

impl Limits {
    /// How long the server has for a line that may run `seconds`, before the connection ends.
    #[must_use]
    pub fn of_line(&self, seconds: u32) -> Duration {
        Duration::from_secs(u64::from(seconds)).saturating_add(AFTER_LINE)
    }

    /// The longest time that a whole connection takes when each step takes as long as it may. `seconds` is the one of the job, and 0 for a look.
    #[must_use]
    pub fn whole(&self, seconds: u32) -> Duration {
        // once for the time after the last try, once for a new password
        let starts = self.start.saturating_mul(TRIES + 2);
        [self.sign_in, self.desktop, self.settle, starts, self.consent, self.of_line(seconds), self.leave].into_iter().fold(Duration::ZERO, Duration::saturating_add)
    }
}
