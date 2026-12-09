//! Streams over pushed sound through the public face (`SpeechSession::start_feed_stream`,
//! `SpeechStream::add_feed`, `SpeechFeed`): events carry the speaker's label, only the built-in
//! recognizer takes pushed sound, and the recognizers that cannot are passed over without being
//! marked refused for the microphone.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azul_css::{AzString, F32Vec};

use super::{
    builtin::{Builtin, Engine, Tuning},
    chain::Chain,
    feed::SpeechFeed,
    keeper::MicKeeper,
    mock::{words_of, ManualClock, MockSpeech, Step},
    recognizer::{Kind, SharedClock, SystemClock},
    HeardStatus, SpeechEvent, SpeechEventKind, SpeechRecognizer, SpeechSession, SpeechStream, SpeechStreamOptions,
};

struct FakeEngine;

impl Engine for FakeEngine {
    fn load(&mut self, _model: &[u8]) -> Result<(), String> {
        Ok(())
    }

    fn set_threads(&mut self, _threads: u32) {}

    fn transcribe(&mut self, _pcm: &[f32], _language: &str, _keywords: &str) -> Result<String, String> {
        Ok(r#"{"text":"hello there","language":"en","words":[{"word":"hello","start":0.1,"end":0.4,"probability":0.9},{"word":"there","start":0.4,"end":0.8,"probability":0.9}]}"#.to_string())
    }
}

fn builtin() -> Builtin {
    Builtin::with_engine(Box::new(FakeEngine), &[0u8; 16], MicKeeper::without_microphone(), Tuning::default()).expect("a model")
}

/// A session whose system recognizer (scripted) comes first and whose built-in recognizer is the
/// scripted engine, on the wall clock.
fn session_with_builtin(native: Vec<Step>) -> SpeechSession {
    let clock: SharedClock = Arc::new(SystemClock::new());
    let chain = Chain::new(clock)
        .with(Box::new(MockSpeech::new(Kind::Native, native)))
        .with(Box::new(builtin()));
    SpeechSession::on_chain(chain)
}

fn options(partials: bool) -> SpeechStreamOptions {
    SpeechStreamOptions {
        partials,
        endpoint_ms: 600,
        max_ms: 0,
        max_utterances: 0,
        pre_roll_ms: 0,
    }
}

fn english() -> AzString {
    AzString::from("en".to_string())
}

fn feed(label: &str, rate: u32) -> SpeechFeed {
    SpeechFeed::create(AzString::from(label.to_string()), rate)
}

fn speech(rate: u32, ms: u32) -> Vec<f32> {
    let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
    (0..n)
        .map(|i| 0.05 * (2.0 * std::f32::consts::PI * 250.0 * i as f32 / rate as f32).sin())
        .collect()
}

fn room(rate: u32, ms: u32) -> Vec<f32> {
    let n = (u64::from(rate) * u64::from(ms) / 1000) as usize;
    (0..n).map(|i| 0.0004 * (i as f32 * 0.37).sin()).collect()
}

fn push(feed: &SpeechFeed, samples: Vec<f32>) {
    feed.push(F32Vec::from_vec(samples));
}

/// Collects events until one of `kind` has come (the events before it and it).
fn until(stream: &SpeechStream, kind: SpeechEventKind) -> Vec<SpeechEvent> {
    let mut all = Vec::new();
    let began = Instant::now();
    loop {
        all.extend(stream.wait_events(50).as_slice().iter().cloned());
        if all.iter().any(|e| e.kind == kind) {
            return all;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "no {kind:?} came: {all:?}");
    }
}

fn kinds(events: &[SpeechEvent]) -> Vec<SpeechEventKind> {
    events.iter().map(|e| e.kind).collect()
}

#[test]
fn a_feed_stream_gives_ready_then_partials_then_the_final_of_the_speaker_then_the_end() {
    let session = session_with_builtin(vec![Step::Silence]);
    let stream = session.start_feed_stream(english(), options(true));
    let ana = feed("Ana", 48_000);
    assert_eq!(stream.add_feed(&ana).as_str(), "");
    // The room first: the end-pointer takes its noise floor from the first frames.
    let mut signal = room(48_000, 300);
    signal.extend(speech(48_000, 1_500));
    push(&ana, signal);
    let mut events = until(&stream, SpeechEventKind::Partial);
    push(&ana, room(48_000, 1_200));
    events.extend(until(&stream, SpeechEventKind::Final));
    stream.stop();
    events.extend(until(&stream, SpeechEventKind::Ended));
    assert_eq!(events.first().map(|e| e.kind), Some(SpeechEventKind::Ready), "{:?}", kinds(&events));
    let last_but_one = &events[events.len() - 2];
    assert_eq!(last_but_one.kind, SpeechEventKind::Final, "{:?}", kinds(&events));
    assert_eq!(last_but_one.source.as_str(), "Ana");
    assert_eq!(last_but_one.heard.text.as_str(), "hello there");
    assert_eq!(last_but_one.heard.recognizer, SpeechRecognizer::Builtin);
    assert_eq!(last_but_one.heard.status, HeardStatus::Heard);
    let partials = events.iter().filter(|e| e.kind == SpeechEventKind::Partial).count();
    assert!(partials >= 1);
    assert!(events.iter().filter(|e| e.kind == SpeechEventKind::Partial).all(|e| e.source.as_str() == "Ana"));
    // The events of the stream as a whole belong to no speaker.
    let ended = events.last().unwrap();
    assert_eq!(ended.kind, SpeechEventKind::Ended);
    assert_eq!(ended.source.as_str(), "");
    assert_eq!(ended.heard.status, HeardStatus::Heard, "{}", ended.heard.message.as_str());
    assert!(!stream.is_running());
}

#[test]
fn a_speaker_added_while_the_stream_runs_is_heard_and_a_feed_that_is_taken_cannot_be_added_again() {
    let session = session_with_builtin(vec![Step::Silence]);
    let stream = session.start_feed_stream(english(), options(false));
    let ana = feed("Ana", 16_000);
    assert_eq!(stream.add_feed(&ana).as_str(), "");
    assert_eq!(stream.add_feed(&ana).as_str(), "the feed is in a stream already");
    let mut signal = speech(16_000, 1_000);
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let events = until(&stream, SpeechEventKind::Final);
    assert_eq!(events.last().unwrap().source.as_str(), "Ana");
    // A second speaker, later.
    let ben = feed("Ben", 16_000);
    assert_eq!(stream.add_feed(&ben).as_str(), "");
    let mut signal = speech(16_000, 1_000);
    signal.extend(room(16_000, 1_200));
    push(&ben, signal);
    let events = until(&stream, SpeechEventKind::Final);
    assert_eq!(events.last().unwrap().source.as_str(), "Ben");
    stream.cancel();
}

#[test]
fn a_feed_that_leaves_has_its_words_finished_without_a_pause() {
    let session = session_with_builtin(vec![Step::Silence]);
    let stream = session.start_feed_stream(english(), options(false));
    let ana = feed("Ana", 16_000);
    assert_eq!(stream.add_feed(&ana).as_str(), "");
    push(&ana, speech(16_000, 1_000));
    ana.close();
    let events = until(&stream, SpeechEventKind::Final);
    assert_eq!(events.last().unwrap().source.as_str(), "Ana");
    stream.cancel();
}

#[test]
fn without_a_recognizer_that_takes_pushed_sound_the_stream_ends_unavailable_and_says_why() {
    // Only a system recognizer, which listens to the microphone.
    let clock = ManualClock::shared(1_700_000_000_000);
    let chain = Chain::new(clock).with(Box::new(MockSpeech::new(Kind::Native, vec![Step::Silence])));
    let session = SpeechSession::on_chain(chain);
    let stream = session.start_feed_stream(english(), options(true));
    let events = until(&stream, SpeechEventKind::Ended);
    let ended = events.last().unwrap();
    assert_eq!(ended.heard.status, HeardStatus::Unavailable);
    assert!(
        ended.heard.message.as_str().contains("microphone"),
        "{}",
        ended.heard.message.as_str()
    );
    assert!(!stream.is_running());
    // A feed given to a stream that is over is told so, and is free for another.
    let ana = feed("Ana", 16_000);
    assert_eq!(stream.add_feed(&ana).as_str(), "this stream is over");
    assert!(!ana.is_closed());
}

#[test]
fn a_system_recognizer_that_cannot_take_pushed_sound_is_not_marked_refused_for_the_microphone() {
    let words = words_of("move the label", 100, 300, 0.9);
    let spoken = Step::Say {
        delay_ms: 1_200,
        words,
        language: "en".to_string(),
    };
    let session = session_with_builtin(vec![spoken]);
    // A feed stream first: the system recognizer is passed over, the built-in one answers.
    let stream = session.start_feed_stream(english(), options(false));
    let ana = feed("Ana", 16_000);
    assert_eq!(stream.add_feed(&ana).as_str(), "");
    let mut signal = speech(16_000, 1_000);
    signal.extend(room(16_000, 1_200));
    push(&ana, signal);
    let events = until(&stream, SpeechEventKind::Final);
    assert_eq!(events.last().unwrap().heard.recognizer, SpeechRecognizer::Builtin);
    stream.stop();
    let _ = until(&stream, SpeechEventKind::Ended);
    // Then the microphone: the system recognizer is still asked, and answers.
    let stream = session.start_stream(english(), SpeechStreamOptions { max_utterances: 1, ..options(false) });
    let events = until(&stream, SpeechEventKind::Ended);
    let heard = events.iter().find(|e| e.kind == SpeechEventKind::Final).expect("a final from the microphone");
    assert_eq!(heard.heard.recognizer, SpeechRecognizer::Native);
    assert_eq!(heard.heard.text.as_str(), "move the label");
    assert_eq!(heard.source.as_str(), "", "a microphone has no speaker's label");
}

#[test]
fn a_microphone_stream_takes_no_feed_and_says_how_to_make_one_that_does() {
    let session = session_with_builtin(vec![Step::Silence]);
    let stream = session.start_stream(english(), options(false));
    let ana = feed("Ana", 16_000);
    let why = stream.add_feed(&ana);
    assert!(why.as_str().contains("start_feed_stream"), "{}", why.as_str());
    stream.cancel();
    // A handle that is not a feed, and a stream that is not there.
    let session = session_with_builtin(vec![Step::Silence]);
    let stream = session.start_feed_stream(english(), options(false));
    assert!(stream.add_feed(&SpeechFeed::default()).as_str().contains("default handle"));
    assert!(SpeechStream::default().add_feed(&ana).as_str().contains("closed"));
    stream.cancel();
}

#[test]
fn a_feed_nobody_takes_keeps_ten_seconds_and_counts_the_rest() {
    let ana = feed("Ana", 8_000);
    push(&ana, vec![0.1; 8_000 * 11]);
    assert_eq!(ana.dropped_samples(), 8_000, "one second beyond the ten that are kept");
    assert!(!ana.is_closed());
    ana.close();
    push(&ana, vec![0.1; 100]);
    assert_eq!(ana.dropped_samples(), 8_100, "sound after the close is counted too");
}

#[test]
fn a_stream_of_a_closed_session_ends_at_once() {
    let session = SpeechSession::default();
    let stream = session.start_feed_stream(english(), options(false));
    let events = stream.poll_events();
    let ended = events.as_slice().last().expect("an end");
    assert_eq!(ended.kind, SpeechEventKind::Ended);
    assert_eq!(ended.heard.status, HeardStatus::Unavailable);
    assert_eq!(ended.source.as_str(), "");
}
