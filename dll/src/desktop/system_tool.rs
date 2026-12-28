//! Questions to the small programs of a desktop: `gsettings get org.gnome.desktop.interface font-name`, `defaults read -g AppleLocale`, `pactl list`.
//!
//! They are asked while the window waits, at the start or when a list of loudspeakers opens. A session that is broken (no D-Bus, a sound server that
//! hangs) must not stop the window for long, so one answer may take half a second, and all answers of one [`Questions`] together one second.

use std::time::{Duration, Instant};

use azlin_run_program::{Cap, Env, Output, Program, Run, Time, DESKTOP, SYSTEM};

const ONE: Duration = Duration::from_millis(500);
const ALL: Duration = Duration::from_secs(1);
/// More than a list of monitors with all of their modes.
const MOST: usize = 4 << 20;

/// Questions that belong together, for example those about the look of the desktop at the start.
pub struct Questions {
    until: Instant,
}

impl Questions {
    pub fn new() -> Questions {
        Questions { until: Instant::now() + ALL }
    }

    /// What `program` prints, without the white space around it. `None`: it is not on this machine, it said no with its exit code, or the time is over.
    pub fn ask(&self, program: &'static str, words: &[&str]) -> Option<String> {
        let left = self.until.saturating_duration_since(Instant::now()).min(ONE);
        if left.is_zero() {
            return None;
        }
        let short = Duration::from_millis(100);
        let run = Run::new(Program::on_path(program), words, Env::ours(&[SYSTEM, DESKTOP]), Time::AtMost(left)).plain_words().grace(short).drain(short);
        let ran = run.out(Output::Kept(Cap::first(MOST))).err(Output::Dropped).run().ok()?;
        ran.went_well().then(|| ran.out.text().trim().to_string())
    }
}

#[cfg(all(test, unix))]
#[path = "system_tool_test.rs"]
mod tests;
