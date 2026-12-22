//! What a model took on this device: the time to load it, the memory of the program at its highest, the words per second. One line on
//! standard output after each piece of work (Android's log has it, `adb logcat | grep AZLIN_AI_MEASURED`), so the numbers of a phone come from
//! the app a person uses and not from a second program. It holds counts and times, never a word of a mail or a meeting.

use std::time::Duration;

/// One piece of work of one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measured {
    pub model_id: &'static str,
    /// The load, when this piece of work caused one.
    pub load: Option<Duration>,
    /// The words read (the sorter) or written (a writer), and how long that took without the load.
    pub words: usize,
    pub work: Duration,
    /// The highest memory the program had so far, megabytes; `None` where the system does not say.
    pub peak_mb: Option<u64>,
}

impl Measured {
    /// Tenths of a word per second; 0 for no time at all.
    #[must_use]
    pub fn words_per_second_tenths(&self) -> u64 {
        let words = u64::try_from(self.words).unwrap_or(u64::MAX).saturating_mul(10_000);
        words.checked_div(u64::try_from(self.work.as_millis()).unwrap_or(u64::MAX)).unwrap_or(0)
    }

    /// `AZLIN_AI_MEASURED model=qwen3-0.6b load_ms=2100 peak_mb=1580 words=212 work_ms=23000 words_per_s=9.2`.
    #[must_use]
    pub fn line(&self) -> String {
        let number = |n: Option<u128>| n.map_or_else(|| "-".to_string(), |n| n.to_string());
        let speed = self.words_per_second_tenths();
        format!(
            "AZLIN_AI_MEASURED model={} load_ms={} peak_mb={} words={} work_ms={} words_per_s={}.{}",
            self.model_id,
            number(self.load.map(|t| t.as_millis())),
            number(self.peak_mb.map(u128::from)),
            self.words,
            self.work.as_millis(),
            speed / 10,
            speed % 10
        )
    }
}

/// How many words a text has.
#[must_use]
pub fn words_in(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The highest memory of this program so far, megabytes, from the text of `/proc/self/status`.
fn peak_of(status: &str) -> Option<u64> {
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().next()?.parse().ok()?;
    Some(kb / 1024)
}

/// The highest memory of this program so far, megabytes: Linux and Android say it, `None` elsewhere.
#[must_use]
pub fn peak_mb() -> Option<u64> {
    if cfg!(any(target_os = "linux", target_os = "android")) {
        peak_of(&std::fs::read_to_string("/proc/self/status").ok()?)
    } else {
        None
    }
}

#[cfg(test)]
#[path = "measured_test.rs"]
mod measured_test;
