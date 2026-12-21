//! Voice messages at work: the microphone into Opus packets while the person records, and a message out of the speaker. The file and
//! the picture are `voice.rs`. While something is recorded the composer mounts azul's `MicrophoneWidget` (`microphone`), so the
//! microphone is open for exactly that long.

use azul::{
    audio::{AudioConfig, AudioDecoder, AudioEncoder, AudioFrame, AudioPlayer},
    callbacks::{TimerCallbackInfo, TimerCallbackReturn},
    misc::{Capability, PermissionState},
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    vec::{F32Vec, U8Vec},
    widgets::{MicrophoneWidget, Waveform},
};
use azul_appkit::l10n::t;
use azul_room_core::entry::{Attachment, Entry, MAX_INLINE_BYTES};

use crate::{
    ui::{self, ChatApp},
    voice,
};

/// How often the picture of a recording, or the place of what plays, is drawn again (ms).
const TICK_MS: u64 = 100;
/// The shortest recording that is a message (ms): less is a slip of the finger.
const MIN_MS: u64 = 500;

/// A recording.
#[derive(Default)]
pub(crate) struct Recording {
    encoder: Option<(u32, AudioEncoder)>,
    packets: Vec<Vec<u8>>,
    bytes: usize,
    /// The loudest sample of each chunk the microphone gave.
    pub levels: Vec<f32>,
    /// The encoder does not open here.
    failed: bool,
}

impl Recording {
    pub(crate) fn length_ms(&self) -> u64 {
        voice::length_ms(self.packets.len())
    }

    /// Takes a chunk of the microphone in. False once the message is as long as one may be.
    pub(crate) fn take(&mut self, frame: &AudioFrame) -> bool {
        let channels = usize::from(frame.channels.max(1));
        let mono: Vec<f32> = frame.samples.as_slice().chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect();
        self.levels.push(mono.iter().fold(0.0_f32, |a, s| a.max(s.abs())));
        if self.encoder.as_ref().is_none_or(|(rate, _)| *rate != frame.sample_rate) {
            let encoder = AudioEncoder::create(AudioConfig { sample_rate: frame.sample_rate, channels: 1 }, voice::KBPS);
            self.failed = !encoder.is_open();
            self.encoder = Some((frame.sample_rate, encoder));
        }
        if let Some((_, encoder)) = self.encoder.as_mut().filter(|_| !self.failed) {
            if encoder.encode(AudioFrame { sample_rate: frame.sample_rate, channels: 1, samples: F32Vec::from(mono) }) {
                while let Some(packet) = encoder.recv_packet().into_option() {
                    self.bytes += packet.as_slice().len() + 1;
                    self.packets.push(packet.as_slice().to_vec());
                }
            }
        }
        self.length_ms() < voice::MAX_MS && self.bytes < MAX_INLINE_BYTES - 16 * 1024
    }

    /// The message it makes; none when nothing (or next to nothing) was recorded.
    pub(crate) fn finish(self) -> Option<Attachment> {
        let ms = self.length_ms();
        if ms < MIN_MS {
            return None;
        }
        let bytes = voice::write(&self.packets);
        Some(Attachment {
            name: String::from("voice.ogg"),
            size: bytes.len() as u64,
            data: azul_pim::data_uri::encode_base64(&bytes),
            ms: ms as u32,
            wave: voice::wave_text(&self.levels),
            ..Attachment::default()
        })
    }
}

/// What plays now.
pub(crate) struct Playing {
    /// The message and the place among its files.
    pub message: String,
    pub file: usize,
    pub at_ms: u64,
    player: AudioPlayer,
}

/// The recording and what plays: one of each at most.
#[derive(Default)]
pub(crate) struct VoiceDesk {
    pub(crate) recording: Option<Recording>,
    pub(crate) playing: Option<Playing>,
}

impl VoiceDesk {
    pub(crate) fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    pub(crate) fn drop_recording(&mut self) {
        self.recording = None;
    }

    pub(crate) fn stop(&mut self) {
        if let Some(mut playing) = self.playing.take() {
            playing.player.stop();
            playing.player.close();
        }
    }

    /// How far file `file` of message `id` has played, ms; none when it does not play.
    pub(crate) fn place_of(&self, id: &str, file: usize) -> Option<u64> {
        self.playing.as_ref().filter(|p| p.message == id && p.file == file).map(|p| p.at_ms)
    }
}

/// The recording starts: the composer shows it and mounts the microphone.
pub(crate) fn start(s: &mut ChatApp, info: &mut CallbackInfo) {
    if matches!(info.get_permission_status(Capability::Microphone), PermissionState::Denied | PermissionState::Restricted) {
        s.notice = t("azchat-voice-refused");
        return;
    }
    s.voice.stop();
    s.voice.recording = Some(Recording::default());
}

/// The microphone while something is recorded: a capture widget with no picture.
pub(crate) fn microphone(app: &RefAny) -> Dom {
    MicrophoneWidget::create(AudioConfig { sample_rate: voice::RATE, channels: 1 })
        .with_on_frame(app.clone(), on_frame)
        .dom()
        .with_css("width: 1px; height: 1px; overflow: hidden;")
}

extern "C" fn on_frame(mut data: RefAny, mut info: CallbackInfo, frame: AudioFrame) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<ChatApp>() else { return Update::DoNothing };
    let s = &mut *guard;
    let Some(recording) = s.voice.recording.as_mut() else { return Update::DoNothing };
    let before = recording.length_ms() / TICK_MS;
    let goes_on = recording.take(&frame);
    if recording.failed {
        s.voice.drop_recording();
        s.notice = t("azchat-voice-no-encoder");
        return Update::RefreshDom;
    }
    if !goes_on {
        send(s);
        s.notice = t("azchat-voice-longest");
        ui::scroll_later(&mut info, &app);
        return Update::RefreshDom;
    }
    if s.voice.recording.as_ref().is_some_and(|r| r.length_ms() / TICK_MS != before) {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// The recording is sent as a message.
pub(crate) fn send(s: &mut ChatApp) {
    let Some(file) = s.voice.recording.take().and_then(Recording::finish) else { return };
    let mut entry = Entry::message("", None, 0);
    entry.files = vec![file];
    entry.re = s.quote.take();
    if let Some(id) = s.write(entry) {
        println!("AZCHAT_SENT {id}");
        s.mark_read();
    }
}

/// The sound of a voice message as a WAV file: every platform's player takes it.
fn sound_of(file: &Attachment) -> Option<Vec<u8>> {
    let packets = voice::read(&azul_pim::data_uri::decode_base64(&file.data)?)?;
    let mut decoder = AudioDecoder::create(AudioConfig { sample_rate: voice::RATE, channels: 1 });
    if !decoder.is_open() {
        return None;
    }
    let mut samples: Vec<f32> = Vec::with_capacity(packets.len() * 960);
    for packet in packets {
        if let Some(frame) = decoder.decode(U8Vec::from(packet)).into_option() {
            samples.extend_from_slice(frame.samples.as_slice());
        }
    }
    (!samples.is_empty()).then(|| Waveform::encode_wav(F32Vec::from(samples), voice::RATE, 1).as_slice().to_vec())
}

/// A voice message plays; one that plays already stops.
pub(crate) fn play(s: &mut ChatApp, info: &mut CallbackInfo, app: &RefAny, id: &str, i: usize, file: &Attachment) {
    let same = s.voice.place_of(id, i).is_some();
    s.voice.stop();
    if same {
        return;
    }
    let Some(sound) = sound_of(file) else {
        s.notice = t("azchat-file-not-sent");
        return;
    };
    s.sound_on = true;
    let player = AudioPlayer::create();
    let _track = player.load_bytes(U8Vec::from(sound), "wav");
    player.play();
    s.voice.playing = Some(Playing { message: id.to_string(), file: i, at_ms: 0, player });
    let timer = Timer::create(app.clone(), on_tick, info.get_system_time_fn()).with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// While something plays: its place is drawn, and the end puts the button back.
extern "C" fn on_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut s) = data.downcast_mut::<ChatApp>() else { return TimerCallbackReturn::terminate_unchanged() };
    let Some(playing) = s.voice.playing.as_mut() else { return TimerCallbackReturn::terminate_unchanged() };
    let state = playing.player.get_state();
    playing.at_ms = (state.position_s.max(0.0) * 1000.0) as u64;
    if state.finished || state.failed_track != 0 {
        s.voice.stop();
        return TimerCallbackReturn::terminate_and_refresh_dom();
    }
    TimerCallbackReturn::continue_and_refresh_dom()
}

/// A recording made without a microphone (the scenarios): `ms` of a tone that swells, through the same encoder.
pub(crate) fn sample_recording(ms: u64) -> Recording {
    let mut recording = Recording::default();
    let chunk = (voice::RATE / 50) as usize;
    for i in 0..(ms / 20) as usize {
        let samples: Vec<f32> = (0..chunk)
            .map(|n| {
                let at = (i * chunk + n) as f32 / voice::RATE as f32;
                (at * 220.0 * std::f32::consts::TAU).sin() * 0.5 * (at * 5.0).sin().abs()
            })
            .collect();
        if !recording.take(&AudioFrame { sample_rate: voice::RATE, channels: 1, samples: F32Vec::from(samples) }) {
            break;
        }
    }
    recording
}
