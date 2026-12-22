//! What is said in a review goes into the recording that is going: one line of its transcript for each utterance the dictation heard, with the
//! moment of every word on the recording's clock. Pure: the words, the two clocks, a line.

use crate::{
    dictation::Said,
    recorder_manifest::{TranscriptLine, Word},
};

/// The line of the transcript for `said`, when the recording's clock shows `now_us` and the wall clock `now_unix_ms`. A word that was said before
/// the recording began stands at its start, one that is said to be later than now stands at now, and none stands before the one before it
/// (a recogniser's times are its own). `None`: nothing was said.
#[must_use]
pub fn line_of(said: &Said, lang: &str, engine: &str, conv: Option<u64>, now_us: u64, now_unix_ms: u64) -> Option<TranscriptLine> {
    let text = said.text.trim();
    if text.is_empty() {
        return None;
    }
    let at = |unix_ms: u64| now_us.saturating_sub(now_unix_ms.saturating_sub(unix_ms).saturating_mul(1_000));
    let began = if said.started_unix_ms == 0 { now_unix_ms } else { said.started_unix_ms };
    let mut before = at(began);
    let mut words = Vec::with_capacity(said.words.len());
    for word in &said.words {
        let t0_us = at(began.saturating_add(u64::from(word.start_ms))).max(before);
        let t1_us = at(began.saturating_add(u64::from(word.end_ms))).max(t0_us);
        before = t0_us;
        let p = Some(word.probability).filter(|p| (0.0..=1.0).contains(p));
        words.push(Word { w: word.text.clone(), t0_us, t1_us, p });
    }
    let t0_us = words.first().map_or(at(began), |w| w.t0_us);
    let t1_us = words.last().map_or(now_us, |w| w.t1_us).max(t0_us);
    Some(TranscriptLine { t0_us, t1_us, text: text.to_string(), lang: lang.to_string(), engine: engine.to_string(), conv, words })
}

#[cfg(test)]
#[path = "recorder_heard_test.rs"]
mod recorder_heard_test;
