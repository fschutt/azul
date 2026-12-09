//! The built-in recognizer on pushed sound: one lane per speaker, partials while an utterance goes on,
//! finals with the speaker's label, silence put in for a speaker who went mute, the tail of a speaker
//! who left, and what a recognizer that is not set up or an engine that breaks answers. The engine is
//! scripted; the sound is a tone for voice and a ripple for the room, as in the microphone tests.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use azul_css::{AzString, F32Vec};

use super::{
    super::{engine::Engine, Builtin, Tuning},
    IDLE_GAP_MS,
};
use super::super::super::{
    feed::{FeedSet, SpeechFeed},
    keeper::MicKeeper,
    mock::ManualClock,
    recognizer::{Answer, EventKind, Listen, Outcome, Recognizer, StreamOptions},
};

const ORIGIN: u64 = 1_700_000_000_000;
const WAIT: Duration = Duration::from_secs(20);

/// What the scripted engine was asked.
#[derive(Debug, Default)]
struct Seen {
    pcm: Vec<Vec<f32>>,
    languages: Vec<String>,
}

/// An engine that answers "Ben ..." for loud sound and "Ana ..." for the rest, so that a text says
/// whose sound it was made from.
struct FakeEngine {
    seen: Arc<Mutex<Seen>>,
    broken: bool,
}

impl Engine for FakeEngine {
    fn load(&mut self, _model: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn set_threads(&mut self, _threads: u32) {}

    fn transcribe(&mut self, pcm: &[f32], language: &str, _keywords: &str) -> Result<String, String> {
        {
            let mut seen = self.seen.lock().unwrap();
            seen.pcm.push(pcm.to_vec());
            seen.languages.push(language.to_string());
        }
        if self.broken {
            return Err("the engine broke".to_string());
        }
        let loud = pcm.iter().fold(0.0f32, |most, s| most.max(s.abs())) > 0.12;
        let who = if loud { "Ben" } else { "Ana" };
        Ok(format!(
            r#"{{"text":"{who} says hello","language":"en","words":[{{"word":"{who}","start":0.1,"end":0.3,"probability":0.9}},{{"word":"says","start":0.3,"end":0.5,"probability":0.9}},{{"word":"hello","start":0.5,"end":0.8,"probability":0.9}}]}}"#
        ))
    }
}

fn rig(broken: bool) -> (Builtin, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let engine = Box::new(FakeEngine {
        seen: Arc::clone(&seen),
        broken,
    });
    let builtin = Builtin::with_engine(engine, &[0u8; 16], MicKeeper::without_microphone(), Tuning::default()).expect("a model");
    (builtin, seen)
}

fn tone(rate: u32, ms: u32, amplitude: f32) -> Vec<f32> {
    let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
    (0..n)
        .map(|i| amplitude * (2.0 * std::f32::consts::PI * 250.0 * i as f32 / rate as f32).sin())
        .collect()
}

fn room(rate: u32, ms: u32) -> Vec<f32> {
    let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
    (0..n).map(|i| 0.0004 * (i as f32 * 0.37).sin()).collect()
}

/// `speech` after 300 ms of the room: the end-pointer takes the noise floor from the first frames, so sound that begins with a tone
/// has no floor to rise above (a call's first sound is the room too).
fn in_a_room(rate: u32, speech: Vec<f32>) -> Vec<f32> {
    let mut signal = room(rate, 300);
    signal.extend(speech);
    signal
}

fn push(feed: &SpeechFeed, samples: Vec<f32>) {
    feed.push(F32Vec::from_vec(samples));
}

fn feed(label: &str, rate: u32) -> SpeechFeed {
    SpeechFeed::create(AzString::from(label.to_string()), rate)
}

/// What a stream gave: kind, who, text.
type Heard = (EventKind, String, Answer);

/// A recognizer running on its own thread over a feed set.
struct Run {
    set: FeedSet,
    events: Receiver<Heard>,
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    clock: Arc<ManualClock>,
    flowed: Arc<Mutex<u32>>,
    thread: JoinHandle<Answer>,
}

fn run(mut builtin: Builtin, options: StreamOptions, language: &'static str) -> Run {
    let set = FeedSet::new();
    let (sender, events) = mpsc::channel::<Heard>();
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let clock = ManualClock::shared(ORIGIN);
    let flowed = Arc::new(Mutex::new(0u32));
    let thread = {
        let (set, stop, cancel, clock, flowed) =
            (set.clone(), Arc::clone(&stop), Arc::clone(&cancel), Arc::clone(&clock), Arc::clone(&flowed));
        std::thread::spawn(move || {
            let cancelled = || cancel.load(Ordering::SeqCst);
            let stopped = || stop.load(Ordering::SeqCst);
            let flowing = || *flowed.lock().unwrap() += 1;
            builtin.listen_feeds(
                &Listen {
                    language,
                    timeout_ms: 600_000,
                    clock: &*clock,
                    cancel: &cancelled,
                    flowing: &flowing,
                },
                &set,
                &options,
                &stopped,
                &|kind, source, answer| {
                    let _ = sender.send((kind, source.to_string(), answer));
                },
            )
        })
    };
    Run {
        set,
        events,
        stop,
        cancel,
        clock,
        flowed,
        thread,
    }
}

impl Run {
    fn add(&self, feed: &SpeechFeed) {
        assert_eq!(self.set.add(&feed.arc().expect("a feed")), Ok(()));
    }

    /// The next event of `kind`, with everything before it.
    fn until(&self, kind: EventKind) -> (Vec<Heard>, Heard) {
        let mut before = Vec::new();
        loop {
            let event = self.events.recv_timeout(WAIT).unwrap_or_else(|_| panic!("no {kind:?} came; before it: {before:?}"));
            if event.0 == kind {
                return (before, event);
            }
            before.push(event);
        }
    }

    /// Every event until the thread is over.
    fn finish(self) -> (Answer, Vec<Heard>) {
        self.stop.store(true, Ordering::SeqCst);
        self.set.wake();
        let answer = self.thread.join().expect("the recognizer's thread");
        (answer, self.events.try_iter().collect())
    }
}

fn options() -> StreamOptions {
    StreamOptions {
        partials: true,
        endpoint_ms: 600,
        max_ms: 0,
        max_utterances: 0,
        pre_roll_ms: 0,
    }
}

#[test]
fn speech_goes_on_as_a_partial_and_ends_as_a_final_with_the_speakers_label_and_the_moment_it_began() {
    let (builtin, seen) = rig(false);
    let run = run(builtin, options(), "en-US");
    let ana = feed("Ana", 48_000);
    run.add(&ana);
    let mut signal = room(48_000, 300);
    signal.extend(tone(48_000, 1_500, 0.05));
    push(&ana, signal);
    let (_, partial) = run.until(EventKind::Partial);
    assert_eq!(partial.1, "Ana");
    assert_eq!(partial.2.text, "Ana says hello");
    // The room after the speech ends the utterance.
    push(&ana, room(48_000, 1_200));
    let (before, last) = run.until(EventKind::Final);
    assert!(before.iter().all(|e| e.0 == EventKind::Partial), "{before:?}");
    assert_eq!(last.1, "Ana");
    assert_eq!(last.2.text, "Ana says hello");
    assert_eq!(last.2.language, "en");
    assert_eq!(last.2.words.len(), 3);
    // The audio began with the speaker's first sound: on the manual clock, at its origin.
    assert!((last.2.started_unix_ms as i64 - ORIGIN as i64).abs() <= 400, "{}", last.2.started_unix_ms);
    assert_eq!(*run.flowed.lock().unwrap(), 1, "the first sound is announced once");
    let (answer, rest) = run.finish();
    assert_eq!(answer.outcome, Outcome::Heard, "{}", answer.message);
    assert!(rest.iter().all(|e| e.0 != EventKind::Quiet), "a call has no Quiet events: {rest:?}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.languages.last().map(String::as_str), Some("en"), "en-US is the model's en");
    // What the engine got is 16 kHz sound: the speech and a little around it, not 48 kHz samples.
    let handed = seen.pcm.last().unwrap().len();
    assert!((30_000..=36_000).contains(&handed), "{handed} samples for 1.5 s of speech and its edges");
}

#[test]
fn partials_are_left_out_when_not_asked_for() {
    let (builtin, _) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    let mut signal = tone(16_000, 1_500, 0.05);
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let (before, last) = run.until(EventKind::Final);
    assert!(before.is_empty(), "{before:?}");
    assert_eq!(last.1, "Ana");
    let (_, rest) = run.finish();
    assert!(rest.is_empty(), "{rest:?}");
}

#[test]
fn two_speakers_are_two_utterances_each_with_their_own_label() {
    let (builtin, _) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "en");
    let ana = feed("Ana", 48_000);
    let ben = feed("Ben", 16_000);
    run.add(&ana);
    run.add(&ben);
    // They talk at the same time; Ben is the louder.
    let mut a = tone(48_000, 1_500, 0.05);
    a.extend(room(48_000, 1_200));
    let mut b = tone(16_000, 1_500, 0.3);
    b.extend(room(16_000, 1_200));
    push(&ana, a);
    push(&ben, b);
    let mut finals: Vec<(String, String)> = Vec::new();
    while finals.len() < 2 {
        let (_, event) = run.until(EventKind::Final);
        finals.push((event.1, event.2.text));
    }
    finals.sort();
    assert_eq!(
        finals,
        [
            ("Ana".to_string(), "Ana says hello".to_string()),
            ("Ben".to_string(), "Ben says hello".to_string())
        ],
        "the label is the speaker's, whoever the engine heard"
    );
    let (answer, _) = run.finish();
    assert_eq!(answer.outcome, Outcome::Heard, "{}", answer.message);
}

#[test]
fn a_speaker_who_goes_mute_is_given_silence_so_that_the_utterance_ends() {
    let (builtin, _) = rig(false);
    let run = run(builtin, options(), "en");
    let ana = feed("Ana", 48_000);
    run.add(&ana);
    push(&ana, in_a_room(48_000, tone(48_000, 1_200, 0.05)));
    let _ = run.until(EventKind::Partial);
    // Nothing more comes, and the clock goes on: the utterance cannot end by itself.
    assert!(run.events.recv_timeout(Duration::from_millis(300)).is_err(), "no final without a pause");
    assert_eq!(ana.silence_ms(), 0, "no gap yet");
    // The sound ran ahead of the clock by a second (its cap). A gap that is shorter than the least
    // that counts as a pause changes nothing.
    run.clock.advance(1_000 + IDLE_GAP_MS - 50);
    assert!(run.events.recv_timeout(Duration::from_millis(300)).is_err());
    assert_eq!(ana.silence_ms(), 0);
    // Two seconds later the speaker is plainly silent: all the time since the sound ran out is silence.
    run.clock.advance(2_000);
    let (_, last) = run.until(EventKind::Final);
    assert_eq!(last.1, "Ana");
    assert_eq!(ana.silence_ms(), 1_000 + IDLE_GAP_MS - 50 + 2_000 - 1_000, "the silence is the time since the sound ran out");
    drop(run.finish());
}

#[test]
fn a_burst_ahead_of_the_clock_does_not_hold_up_the_silence_of_a_speaker_who_muted_after_it() {
    let (builtin, _) = rig(false);
    let run = run(builtin, options(), "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    // Two and a half seconds of sound delivered at once (a jitter buffer let go). A steady tone longer than the three seconds the noise
    // floor looks back over would become the floor itself, so the burst stays under it.
    push(&ana, in_a_room(16_000, tone(16_000, 2_200, 0.05)));
    let _ = run.until(EventKind::Partial);
    // The clock moves 1.8 s: the burst is no credit beyond one second, so 0.8 s of it is a pause.
    run.clock.advance(1_800);
    let (_, last) = run.until(EventKind::Final);
    assert_eq!(last.1, "Ana");
    drop(run.finish());
}

#[test]
fn a_speaker_who_leaves_has_the_utterance_finished_and_the_stream_goes_on_with_the_others() {
    let (builtin, _) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    push(&ana, tone(16_000, 1_000, 0.05));
    ana.close();
    // No pause, no stop: the close finishes what was said.
    let (_, last) = run.until(EventKind::Final);
    assert_eq!(last.1, "Ana");
    // The stream takes a speaker who comes after.
    let ben = feed("Ben", 16_000);
    run.add(&ben);
    let mut signal = tone(16_000, 1_000, 0.3);
    signal.extend(room(16_000, 1_200));
    push(&ben, signal);
    let (_, last) = run.until(EventKind::Final);
    assert_eq!(last.1, "Ben");
    let (answer, _) = run.finish();
    assert_eq!(answer.outcome, Outcome::Heard);
}

#[test]
fn a_stop_finishes_what_goes_on_and_a_cancel_drops_it() {
    let (builtin, _) = rig(false);
    let run = run(builtin, options(), "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    push(&ana, in_a_room(16_000, tone(16_000, 1_200, 0.05)));
    let _ = run.until(EventKind::Partial);
    let (answer, rest) = run.finish();
    assert_eq!(answer.outcome, Outcome::Heard, "{}", answer.message);
    assert!(rest.iter().any(|e| e.0 == EventKind::Final && e.1 == "Ana"), "{rest:?}");

    let (builtin, _) = rig(false);
    let run = run_cancelled(builtin);
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    push(&ana, in_a_room(16_000, tone(16_000, 1_200, 0.05)));
    let _ = run.until(EventKind::Partial);
    run.cancel.store(true, Ordering::SeqCst);
    run.set.wake();
    let answer = run.thread.join().unwrap();
    assert_eq!(answer.outcome, Outcome::NothingHeard, "{}", answer.message);
    assert!(run.events.try_iter().all(|e| e.0 != EventKind::Final), "a cancel gives no final");
}

fn run_cancelled(builtin: Builtin) -> Run {
    run(builtin, options(), "en")
}

#[test]
fn the_stream_ends_when_the_utterances_asked_for_are_heard() {
    let (builtin, _) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, max_utterances: 1, ..options() }, "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    let mut signal = tone(16_000, 1_000, 0.05);
    signal.extend(room(16_000, 1_200));
    signal.extend(tone(16_000, 1_000, 0.05));
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let answer = run.thread.join().unwrap();
    assert_eq!(answer.outcome, Outcome::Heard, "{}", answer.message);
    assert_eq!(run.events.try_iter().filter(|e| e.0 == EventKind::Final).count(), 1);
}

#[test]
fn an_engine_that_breaks_ends_the_stream_with_its_words() {
    let (builtin, _) = rig(true);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "en");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    let mut signal = tone(16_000, 1_000, 0.05);
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let answer = run.thread.join().unwrap();
    assert_eq!(answer.outcome, Outcome::Failed);
    assert!(answer.message.contains("the engine broke"), "{}", answer.message);
}

#[test]
fn a_recognizer_that_is_not_set_up_says_so_and_takes_no_sound() {
    let mut refused = Builtin::refused(MicKeeper::without_microphone(), "no model here".to_string());
    assert!(refused.takes_feeds());
    let set = FeedSet::new();
    let ana = feed("Ana", 16_000);
    assert_eq!(set.add(&ana.arc().unwrap()), Ok(()));
    let clock = ManualClock::shared(ORIGIN);
    let answer = refused.listen_feeds(
        &Listen {
            language: "en",
            timeout_ms: 1_000,
            clock: &*clock,
            cancel: &|| false,
            flowing: &|| {},
        },
        &set,
        &options(),
        &|| false,
        &|_, _, _| {},
    );
    assert_eq!(answer.outcome, Outcome::Unavailable);
    assert_eq!(answer.message, "no model here");
}

#[test]
fn a_language_the_model_does_not_know_is_detected_and_the_first_final_says_so() {
    let (builtin, seen) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "sv");
    let ana = feed("Ana", 16_000);
    run.add(&ana);
    let mut signal = tone(16_000, 1_000, 0.05);
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let (_, first) = run.until(EventKind::Final);
    assert!(first.2.message.contains("does not know sv"), "{}", first.2.message);
    assert_eq!(seen.lock().unwrap().languages[0], "");
    drop(run.finish());
}

/// A sweep (a chirp from 300 to 3000 Hz) at `rate`, then the room.
fn sweep(rate: u32) -> Vec<f32> {
    let seconds = 1.5f64;
    let n = (f64::from(rate) * seconds) as usize;
    let (from, to) = (300.0f64, 3_000.0f64);
    let mut out: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f64 / f64::from(rate);
            let phase = 2.0 * std::f64::consts::PI * (from * t + (to - from) * t * t / (2.0 * seconds));
            (0.1 * phase.sin()) as f32
        })
        .collect();
    out.extend(room(rate, 1_200));
    out
}

/// What the engine was handed for the sweep pushed at `rate`.
fn handed_for_a_sweep_at(rate: u32) -> Vec<f32> {
    let (builtin, seen) = rig(false);
    let run = run(builtin, StreamOptions { partials: false, ..options() }, "en");
    let ana = feed("Ana", rate);
    run.add(&ana);
    push(&ana, sweep(rate));
    let _ = run.until(EventKind::Final);
    drop(run.finish());
    let pcm = seen.lock().unwrap().pcm.last().cloned().expect("the engine was asked");
    pcm
}

fn rms(samples: &[f32]) -> f64 {
    (samples.iter().map(|s| f64::from(*s) * f64::from(*s)).sum::<f64>() / samples.len().max(1) as f64).sqrt()
}

#[test]
fn a_sweep_pushed_at_48_khz_reaches_the_engine_as_the_same_sweep_pushed_at_16_khz() {
    let reference = handed_for_a_sweep_at(16_000);
    let resampled = handed_for_a_sweep_at(48_000);
    // The end-pointer cuts on frames of 20 ms: the two may differ by one at either end.
    let difference = reference.len().abs_diff(resampled.len());
    assert!(difference <= 640, "{} against {} samples", reference.len(), resampled.len());
    let level = rms(&resampled) / rms(&reference);
    assert!((0.97..=1.03).contains(&level), "the level is {level} of the reference");
    // The best alignment within a frame: what is left over is the filter, not a different sound.
    let mut best = f64::MAX;
    for lag in -400i64..=400 {
        let (a, b) = if lag >= 0 {
            (&reference[lag as usize..], &resampled[..])
        } else {
            (&reference[..], &resampled[(-lag) as usize..])
        };
        let n = a.len().min(b.len()).min(16_000);
        let error: Vec<f32> = a[..n].iter().zip(&b[..n]).map(|(x, y)| x - y).collect();
        best = best.min(rms(&error) / rms(&a[..n]));
    }
    assert!(best < 0.1, "the error against the reference is {best} of its level");
}
