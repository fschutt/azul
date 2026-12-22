//! What is said in a review goes into the recording that is going: one line of its transcript for each utterance the dictation heard, with the
//! moment of every word on the recording's clock. A recogniser's text comes seconds after the words, so what counts is when a word was said:
//! what was said in a pause, or before the recording began, is nobody's to keep, and what was said just before a pause belongs to the recording
//! although its text comes in the pause. Pure: the words, the two clocks, a line.

use crate::{
    dictation::Said,
    recorder_manifest::{TranscriptLine, Word},
};

/// The two clocks at one moment: the recording's, and the wall's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub us: u64,
    pub unix_ms: u64,
}

impl Now {
    /// When it was `unix_ms` on the wall, on the recording's clock; `None` before that clock began. What is said to be later than now is now.
    fn at(self, unix_ms: u64) -> Option<u64> {
        self.us.checked_sub(self.unix_ms.saturating_sub(unix_ms).saturating_mul(1_000))
    }
}

/// The line of the transcript for `said`: the words that were said in one of the `runs` (from and to, on the recording's clock; the one that is
/// going ends now). No word stands before the one before it (a recogniser's times are its own). An utterance whose words have no times counts
/// when all of it, from its beginning to now, is in one run. `None`: nothing was said that belongs to the recording.
#[must_use]
pub fn line_of(said: &Said, lang: &str, engine: &str, conv: Option<u64>, runs: &[(u64, u64)], now: Now) -> Option<TranscriptLine> {
    let text = said.text.trim();
    if text.is_empty() || said.started_unix_ms == 0 {
        // (words that nobody says the time of may be from a pause)
        return None;
    }
    let recorded = |from: u64, to: u64| runs.iter().any(|(a, b)| *a <= from && to <= *b);
    let began = said.started_unix_ms;
    let line = |t0_us: u64, t1_us: u64, text: String, words: Vec<Word>| TranscriptLine { t0_us, t1_us, text, lang: lang.to_string(), engine: engine.to_string(), conv, words };
    if said.words.is_empty() {
        let from = now.at(began)?;
        return recorded(from, now.us).then(|| line(from, now.us, text.to_string(), Vec::new()));
    }
    let mut before = 0;
    let mut words = Vec::with_capacity(said.words.len());
    for word in &said.words {
        let Some(from) = now.at(began.saturating_add(u64::from(word.start_ms))) else {
            continue;
        };
        let t0_us = from.max(before);
        let t1_us = now.at(began.saturating_add(u64::from(word.end_ms))).unwrap_or(0).max(t0_us);
        before = t0_us;
        if recorded(t0_us, t1_us) {
            let p = Some(word.probability).filter(|p| (0.0..=1.0).contains(p));
            words.push(Word { w: word.text.clone(), t0_us, t1_us, p });
        }
    }
    let (from, to) = (words.first()?.t0_us, words.last()?.t1_us);
    // the recogniser's own text has its punctuation; of a part of it only the words are known
    let text = if words.len() == said.words.len() { text.to_string() } else { words.iter().map(|w| w.w.trim()).collect::<Vec<_>>().join(" ") };
    Some(line(from, to, text, words))
}

#[cfg(test)]
#[path = "recorder_heard_test.rs"]
mod recorder_heard_test;
