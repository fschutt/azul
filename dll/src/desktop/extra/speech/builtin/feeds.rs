//! The built-in recognizer on sound that an app pushes ([`SpeechFeed`](super::super::feed)): one
//! lane per speaker, all served by one thread and one engine.
//!
//! Each lane has its own resampler and end-pointer, so two speakers who talk at once are two
//! utterances. The engine decodes one utterance at a time: finals before partials, and a partial
//! costs a lane no more than a fifth of the thread's time (less with more speakers).

use std::sync::Arc;

use super::{
    audio::{Endpointer, Progress, Resampler, Segment},
    model_language, Builtin, State, MAX_ENDPOINT_MS, MAX_UTTERANCE_MS, MIN_ENDPOINT_MS, PARTIAL_BUDGET, PARTIAL_EVERY_MS,
    PARTIAL_MIN_MS,
};
use super::super::{
    feed::{FeedSet, FeedShared},
    recognizer::{Answer, EventKind, Listen, Outcome, StreamOptions, STREAM_ENDPOINT_MS},
};

/// A gap this long without sound from a speaker is a pause that can end an utterance: the lane is
/// given silence for it, ms.
pub const IDLE_GAP_MS: u64 = 300;
/// How far ahead of the clock a speaker's sound may run, ms: a burst from a jitter buffer is not a
/// credit that holds up the silence of a speaker who muted after it.
const MAX_AHEAD_MS: u64 = 1_000;
/// The most silence put in at once, ms (the thread was busy for longer than this: a stall, not a pause).
const MAX_FILL_MS: u64 = 10_000;
/// How long the thread waits for sound when there is none, ms.
const IDLE_WAIT_MS: u64 = 50;

/// One speaker.
struct Lane {
    feed: Arc<FeedShared>,
    resampler: Resampler,
    endpointer: Endpointer,
    progress: Progress,
    /// Sound has come (the lane's time begins there).
    started: bool,
    /// When the sound fed so far is over, on the call's clock, ms.
    due: u64,
    /// When the audio of the lane began, ms since the Unix epoch.
    began_unix_ms: u64,
    last_partial_at: u64,
    partial_cost_ms: u64,
}

impl Lane {
    fn new(feed: Arc<FeedShared>, vad: super::audio::Vad) -> Self {
        Self {
            resampler: Resampler::new(feed.rate()),
            endpointer: Endpointer::new(vad),
            progress: Progress::Waiting,
            started: false,
            due: 0,
            began_unix_ms: 0,
            last_partial_at: 0,
            partial_cost_ms: 0,
            feed,
        }
    }
}

impl Builtin {
    /// Recognizes the sound of `feeds` until `stop`, `call.cancel`, the time or a failure; `emit`
    /// gets the label of the speaker with each event (no `Quiet` events: a room that says nothing
    /// is not news in a call).
    pub(super) fn run_feeds(
        &mut self,
        call: &Listen<'_>,
        feeds: &FeedSet,
        options: &StreamOptions,
        stop: &dyn Fn() -> bool,
        emit: &dyn Fn(EventKind, &str, Answer),
    ) -> Answer {
        if let Some(message) = self.load_discovered() {
            return Answer::none(Outcome::Unavailable, &message);
        }
        if let State::Refused(message) = &self.state {
            return Answer::none(Outcome::Unavailable, message);
        }
        let began = call.clock.now_ms();
        let budget_ms = u64::from(call.timeout_ms);
        let mut vad = self.tuning.vad;
        vad.hangover_ms = if options.endpoint_ms > 0 { options.endpoint_ms } else { STREAM_ENDPOINT_MS }
            .clamp(MIN_ENDPOINT_MS, MAX_ENDPOINT_MS);
        let (code, mut note) = match (model_language(call.language), call.language.trim().is_empty()) {
            (Some(code), _) => (code, None),
            (None, true) => ("", None),
            (None, false) => (
                "",
                Some(format!(
                    "the built-in model does not know {}: the language was detected",
                    call.language.trim()
                )),
            ),
        };
        let mut lanes: Vec<Lane> = Vec::new();
        let mut raw: Vec<f32> = Vec::new();
        let mut flowed = false;
        let mut finals = 0u32;
        let mut cancelled = false;
        let mut failure: Option<Answer> = None;
        'run: loop {
            if (call.cancel)() {
                cancelled = true;
                break;
            }
            if stop() || call.clock.now_ms().saturating_sub(began) >= budget_ms {
                break;
            }
            for feed in feeds.take_new() {
                lanes.push(Lane::new(feed, vad));
            }
            // Speakers who are talking share the thread: a partial waits longer for each of them.
            let talking = lanes.iter().filter(|lane| lane.progress == Progress::Speaking).count().max(1) as u64;
            let mut busy = false;
            let mut partial_given = false;
            let mut at = 0;
            while at < lanes.len() {
                let now = call.clock.now_ms();
                raw.clear();
                let taken = lanes[at].feed.take(&mut raw);
                let lane = &mut lanes[at];
                if !raw.is_empty() {
                    busy = true;
                    if !flowed {
                        // The first sound of the stream: a UI may say "listening".
                        flowed = true;
                        (call.flowing)();
                    }
                    if !lane.started {
                        lane.started = true;
                        lane.began_unix_ms = call.clock.unix_ms();
                        lane.due = now;
                    }
                    let lasts_ms = raw.len() as u64 * 1000 / u64::from(lane.feed.rate().max(1));
                    lane.due = (lane.due.max(now) + lasts_ms).min(now + MAX_AHEAD_MS);
                    lane.progress = lane.endpointer.push(&lane.resampler.process(&raw));
                } else if lane.started && !taken.finished && now.saturating_sub(lane.due) >= IDLE_GAP_MS {
                    // Nothing came for a while: a pause the end-pointer has to be told about.
                    let gap = (now - lane.due).min(MAX_FILL_MS);
                    lane.due = now;
                    lane.feed.add_silence_ms(gap);
                    let silence = vec![0.0f32; (u64::from(lane.feed.rate()) * gap / 1000) as usize];
                    lane.progress = lane.endpointer.push(&lane.resampler.process(&silence));
                    busy = true;
                }
                // Utterances that ended: their finals.
                while lane.progress == Progress::Done {
                    let segment = lane.endpointer.take();
                    lane.endpointer.next_utterance();
                    lane.last_partial_at = 0;
                    if let Some(segment) = segment {
                        finals += 1;
                        if let Err(answer) = self.give_final(&segment, code, lane.began_unix_ms, lane.feed.label(), &mut note, emit) {
                            failure = Some(answer);
                            break 'run;
                        }
                        if options.max_utterances > 0 && finals >= options.max_utterances {
                            break 'run;
                        }
                    }
                    lane.progress = lane.endpointer.push(&[]);
                }
                if lane.progress == Progress::Speaking && lane.endpointer.speech_ms() >= MAX_UTTERANCE_MS {
                    // Too long for the model: what there is is an utterance, the rest is the next.
                    let segment = lane.endpointer.finish();
                    lane.endpointer.next_utterance();
                    lane.progress = Progress::Waiting;
                    lane.last_partial_at = 0;
                    if let Some(segment) = segment {
                        finals += 1;
                        if let Err(answer) = self.give_final(&segment, code, lane.began_unix_ms, lane.feed.label(), &mut note, emit) {
                            failure = Some(answer);
                            break 'run;
                        }
                        if options.max_utterances > 0 && finals >= options.max_utterances {
                            break 'run;
                        }
                    }
                } else if lane.progress == Progress::Speaking
                    && options.partials
                    && !partial_given
                    && lane.endpointer.speech_ms() >= PARTIAL_MIN_MS
                    && lane.endpointer.elapsed_ms()
                        >= lane.last_partial_at + PARTIAL_EVERY_MS.max(lane.partial_cost_ms * PARTIAL_BUDGET) * talking
                {
                    if let Some(segment) = lane.endpointer.peek() {
                        partial_given = true;
                        let started = call.clock.now_ms();
                        lane.last_partial_at = lane.endpointer.elapsed_ms();
                        match self.decode(&segment, code, lane.began_unix_ms) {
                            Ok(Some(answer)) => emit(EventKind::Partial, lane.feed.label(), answer),
                            Ok(None) => {}
                            Err(answer) => {
                                failure = Some(answer);
                                break 'run;
                            }
                        }
                        lane.partial_cost_ms = call.clock.now_ms().saturating_sub(started);
                    }
                }
                if taken.finished {
                    // The speaker is gone: what they were saying is finished and the lane is let go.
                    let tail = lane.endpointer.finish();
                    let gone = lanes.remove(at);
                    feeds.release(&gone.feed);
                    if let Some(segment) = tail {
                        finals += 1;
                        if let Err(answer) = self.give_final(&segment, code, gone.began_unix_ms, gone.feed.label(), &mut note, emit) {
                            failure = Some(answer);
                            break 'run;
                        }
                        if options.max_utterances > 0 && finals >= options.max_utterances {
                            break 'run;
                        }
                    }
                    busy = true;
                    continue;
                }
                at += 1;
            }
            if !busy {
                feeds.wait(IDLE_WAIT_MS);
            }
        }
        // Asked to stop: what the speakers were saying is finished (unless it was a cancel or the engine failed).
        if !cancelled && failure.is_none() {
            for lane in &mut lanes {
                if let Some(segment) = lane.endpointer.finish() {
                    finals += 1;
                    if let Err(answer) = self.give_final(&segment, code, lane.began_unix_ms, lane.feed.label(), &mut note, emit) {
                        failure = Some(answer);
                        break;
                    }
                }
            }
        }
        for lane in lanes {
            feeds.release(&lane.feed);
        }
        for feed in feeds.take_new() {
            feeds.release(&feed);
        }
        failure.unwrap_or_else(|| Answer::none(if finals > 0 { Outcome::Heard } else { Outcome::NothingHeard }, ""))
    }

    /// The final of one utterance of `source`: nothing is emitted when the engine hears no words in it.
    fn give_final(
        &mut self,
        segment: &Segment,
        code: &str,
        began_unix_ms: u64,
        source: &str,
        note: &mut Option<String>,
        emit: &dyn Fn(EventKind, &str, Answer),
    ) -> Result<(), Answer> {
        if let Some(mut answer) = self.decode(segment, code, began_unix_ms)? {
            if let Some(note) = note.take() {
                answer.message = note;
            }
            emit(EventKind::Final, source, answer);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "feeds_test.rs"]
mod feeds_test;
