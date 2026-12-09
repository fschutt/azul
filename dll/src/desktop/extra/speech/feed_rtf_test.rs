//! The built-in recognizer's real-time factor through the feeds: one to three speakers talk at once, paced as a call paces them, and
//! the time the engine needs per second of sound, and the time from the end of a speaker's words to their text, are measured.
//!
//! Not part of a normal run: it needs the engine's two files and a speech sample, which a runner fetches for the measurement
//! (`scripts/fetch_whistle.sh <folder>`; a sample from any text-to-speech program). It is ignored unless asked for:
//!
//! `AZUL_SPEECH_DIR=<folder> AZUL_RTF_WAV=<sample.wav> cargo test -p azul-dll --lib desktop::extra::speech::feed_rtf_test -- --ignored --nocapture`
//!
//! Each run prints one line starting with `RTF_RESULT`.

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use azul_css::{AzString, F32Vec};

use super::{
    builtin::{engine_file_name, Builtin, CactusEngine, Engine, Tuning, MODEL_FILE_NAME},
    chain::Chain,
    feed::SpeechFeed,
    keeper::MicKeeper,
    recognizer::{SharedClock, SystemClock},
    SpeechEvent, SpeechEventKind, SpeechSession, SpeechStreamOptions,
};

/// What the engine was asked and how long it took.
#[derive(Debug, Default)]
struct Stats {
    busy: Duration,
    audio_s: f64,
    calls: u32,
}

/// The engine, timed.
struct Timed {
    inner: Box<dyn Engine>,
    stats: Arc<Mutex<Stats>>,
}

impl Engine for Timed {
    fn load(&mut self, model: &[u8]) -> Result<(), String> {
        self.inner.load(model)
    }

    fn set_threads(&mut self, threads: u32) {
        self.inner.set_threads(threads);
    }

    fn transcribe(&mut self, pcm: &[f32], language: &str, keywords: &str) -> Result<String, String> {
        let began = Instant::now();
        let answer = self.inner.transcribe(pcm, language, keywords);
        let mut stats = self.stats.lock().unwrap();
        stats.busy += began.elapsed();
        stats.audio_s += pcm.len() as f64 / 16_000.0;
        stats.calls += 1;
        answer
    }
}

/// A 16-bit PCM wave file as mono samples and its rate.
fn read_wav(path: &Path) -> (Vec<f32>, u32) {
    let bytes = std::fs::read(path).expect("the sample can be read");
    assert!(bytes.len() > 44 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE", "a RIFF wave file");
    let (mut at, mut channels, mut rate, mut data) = (12, 1usize, 16_000u32, None);
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        match &bytes[at..at + 4] {
            b"fmt " => {
                let format = u16::from_le_bytes(bytes[body..body + 2].try_into().unwrap());
                channels = usize::from(u16::from_le_bytes(bytes[body + 2..body + 4].try_into().unwrap()));
                rate = u32::from_le_bytes(bytes[body + 4..body + 8].try_into().unwrap());
                let bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().unwrap());
                assert_eq!((format, bits), (1, 16), "16-bit PCM");
            }
            b"data" => data = Some(&bytes[body..(body + size).min(bytes.len())]),
            _ => {}
        }
        at = body + size + (size & 1);
    }
    let data = data.expect("a data chunk");
    let samples: Vec<f32> = data
        .chunks_exact(2 * channels.max(1))
        .map(|frame| {
            let sum: f32 = frame.chunks_exact(2).map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0).sum();
            sum / channels.max(1) as f32
        })
        .collect();
    (samples, rate)
}

/// What one run of `speakers` talking at once measured.
struct Run {
    finals: Vec<(String, u128, String)>,
    stats: Stats,
    wall: Duration,
}

/// `speakers` voices say `speech` (at `rate`), each starting at once, then the room is quiet for two seconds; `partials` asks for
/// the words while they are said. The sound is pushed in 20 ms chunks at the pace of a clock.
fn run(dir: &Path, speech: &[f32], rate: u32, speakers: usize, partials: bool) -> Run {
    let stats = Arc::new(Mutex::new(Stats::default()));
    let library = dir.join(engine_file_name(std::env::consts::OS));
    let model = std::fs::read(dir.join(MODEL_FILE_NAME)).expect("the model file");
    let engine = CactusEngine::open(&library).expect("the engine library");
    let timed = Timed { inner: Box::new(engine), stats: stats.clone() };
    let builtin = Builtin::with_engine(Box::new(timed), &model, MicKeeper::without_microphone(), Tuning::default()).expect("a model");
    let clock: SharedClock = Arc::new(SystemClock::new());
    let session = SpeechSession::on_chain(Chain::new(clock).with(Box::new(builtin)));
    let stream = session.start_feed_stream(
        AzString::from("en".to_string()),
        SpeechStreamOptions { partials, endpoint_ms: 800, max_ms: 0, max_utterances: 0, pre_roll_ms: 0 },
    );
    let feeds: Vec<SpeechFeed> = (0..speakers)
        .map(|i| {
            let feed = SpeechFeed::create(AzString::from(format!("Speaker {i}")), rate);
            assert_eq!(stream.add_feed(&feed).as_str(), "");
            feed
        })
        .collect();
    let chunk = (rate / 50) as usize;
    let quiet: Vec<f32> = (0..2 * rate as usize).map(|i| 0.0004 * (i as f32 * 0.37).sin()).collect();
    let mut signal = speech.to_vec();
    let speech_ends = Duration::from_secs_f64(speech.len() as f64 / f64::from(rate));
    signal.extend_from_slice(&quiet);
    let began = Instant::now();
    let mut finals: Vec<(String, u128, String)> = Vec::new();
    let take = |finals: &mut Vec<(String, u128, String)>| {
        for event in stream.poll_events().as_slice() {
            record(event, began, speech_ends, finals);
        }
    };
    for (n, part) in signal.chunks(chunk).enumerate() {
        let due = began + Duration::from_millis(20 * n as u64);
        if let Some(wait) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        for feed in &feeds {
            feed.push(F32Vec::from_vec(part.to_vec()));
        }
        take(&mut finals);
    }
    let wall = began.elapsed();
    let limit = Instant::now() + Duration::from_secs(60);
    while finals.len() < speakers && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(50));
        take(&mut finals);
    }
    stream.stop();
    let limit = Instant::now() + Duration::from_secs(30);
    while stream.is_running() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(50));
        take(&mut finals);
    }
    take(&mut finals);
    let stats = std::mem::take(&mut *stats.lock().unwrap());
    Run { finals, stats, wall }
}

/// A final of the stream: who, how long after the words ended, what.
fn record(event: &SpeechEvent, began: Instant, speech_ends: Duration, finals: &mut Vec<(String, u128, String)>) {
    if event.kind == SpeechEventKind::Final {
        let after = began.elapsed().saturating_sub(speech_ends).as_millis();
        finals.push((event.source.as_str().to_string(), after, event.heard.text.as_str().to_string()));
    }
}

#[test]
#[ignore = "needs the engine's files and a speech sample: AZUL_SPEECH_DIR and AZUL_RTF_WAV"]
fn the_built_in_recognizer_keeps_up_with_speakers_who_talk_at_once() {
    let (Some(dir), Some(wav)) = (std::env::var_os("AZUL_SPEECH_DIR"), std::env::var_os("AZUL_RTF_WAV")) else {
        eprintln!("RTF_SKIPPED the engine's folder (AZUL_SPEECH_DIR) or the sample (AZUL_RTF_WAV) is not named");
        return;
    };
    let (speech, rate) = read_wav(Path::new(&wav));
    let seconds = speech.len() as f64 / f64::from(rate);
    let mut worst: f64 = 0.0;
    for (speakers, partials) in [(1, false), (1, true), (2, false), (3, false), (3, true)] {
        let run = run(Path::new(&dir), &speech, rate, speakers, partials);
        let busy = run.stats.busy.as_secs_f64();
        let rtf = if run.stats.audio_s > 0.0 { busy / run.stats.audio_s } else { f64::NAN };
        let load = busy / run.wall.as_secs_f64();
        let latency: Vec<u128> = run.finals.iter().map(|(_, ms, _)| *ms).collect();
        let texts: Vec<String> = run.finals.iter().map(|(who, _, text)| format!("{who}: {text}")).collect();
        eprintln!(
            "RTF_RESULT speakers={speakers} partials={partials} sample_s={seconds:.1} engine_calls={} decoded_audio_s={:.1} engine_busy_s={busy:.2} \
             rtf={rtf:.3} busy_share_of_wall={load:.3} finals={} final_after_speech_ms={latency:?} texts={texts:?}",
            run.stats.calls,
            run.stats.audio_s,
            run.finals.len(),
        );
        assert!(run.finals.len() >= speakers, "every speaker's words came out: {texts:?}");
        worst = worst.max(rtf);
    }
    assert!(worst < 1.0, "the engine decodes faster than the sound comes: the worst factor was {worst:.3}");
}
