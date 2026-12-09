//! Unified `Speech` and `SpeechSession` types.
//!
//! Re-exports `desktop::extra::speech` on desktop/mobile; on wasm, provides layout-compatible
//! `#[repr(C)]` stubs that report `Unavailable`.

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::{impl_option, impl_vec, impl_vec_clone, impl_vec_debug, impl_vec_partialeq, AzString, StringVec};

#[cfg(az_desktop)]
pub use crate::desktop::extra::speech::{
    BuiltinSpeechStatus, HeardStatus, OptionSpeechEvent, OptionSpeechWord, Speech, SpeechEvent, SpeechEventKind,
    SpeechEventVec, SpeechEventVecDestructor, SpeechEventVecDestructorType, SpeechEventVecSlice, SpeechFeed,
    SpeechHeard, SpeechLimits, SpeechModelDownload, SpeechModelPhase, SpeechModelState, SpeechPreference, SpeechRecognizer,
    SpeechSession, SpeechStandby, SpeechState, SpeechStatus, SpeechStream, SpeechStreamOptions, SpeechWord,
    SpeechWordVec, SpeechWordVecDestructor, SpeechWordVecDestructorType, SpeechWordVecSlice,
};

/// wasm stub of the desktop `SpeechStatus`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechStatus {
    Queued,
    Unavailable,
}

/// wasm stub of the desktop `HeardStatus`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum HeardStatus {
    Heard,
    NothingHeard,
    Denied,
    Unavailable,
    Failed,
}

/// wasm stub of the desktop `SpeechRecognizer`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechRecognizer {
    Native,
    Builtin,
    Scripted,
    None,
}

/// wasm stub of the desktop `BuiltinSpeechStatus`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum BuiltinSpeechStatus {
    Ready,
    EngineMissing,
    EngineIncompatible,
    ModelMissing,
    ModelRejected,
}

/// wasm stub of the desktop `SpeechPreference`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechPreference {
    Automatic,
    NativeFirst,
    BuiltinFirst,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechPreference {
    fn default() -> Self {
        Self::Automatic
    }
}

/// wasm stub of the desktop `SpeechState`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechState {
    Cold,
    Warm,
    Armed,
    Listening,
}

/// wasm stub of the desktop `SpeechStandby`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechStandby {
    Off,
    OnDemand,
    WhileArmed,
    Always,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechStandby {
    fn default() -> Self {
        Self::OnDemand
    }
}

/// wasm stub of the desktop `SpeechModelDownload`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechModelDownload {
    Never,
    Ask,
    Automatic,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechModelDownload {
    fn default() -> Self {
        Self::Ask
    }
}

/// wasm stub of the desktop `SpeechModelPhase`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechModelPhase {
    Present,
    Downloading,
    NeedsConsent,
    Missing,
    Failed,
    Offline,
    NoFolder,
}

/// wasm stub of the desktop `SpeechModelState`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechModelState {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub message: AzString,
    pub path: AzString,
    pub url: AzString,
    pub phase: SpeechModelPhase,
}

/// wasm stub of the desktop `SpeechLimits`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct SpeechLimits {
    pub min_listen_ms: u32,
    pub max_listen_ms: u32,
    pub max_keywords: u32,
    pub max_model_mb: u32,
    pub mic_keep_ms: u32,
    pub armed_idle_ms: u32,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechLimits {
    fn default() -> Self {
        Self {
            min_listen_ms: 500,
            max_listen_ms: 60_000,
            max_keywords: 200,
            max_model_mb: 128,
            mic_keep_ms: 5_000,
            armed_idle_ms: 60_000,
        }
    }
}

/// wasm stub of the desktop `SpeechWord`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechWord {
    pub text: AzString,
    pub start_ms: u32,
    pub end_ms: u32,
    pub probability: f32,
    pub biased: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_option!(SpeechWord, OptionSpeechWord, copy = false, [Debug, Clone, PartialEq]);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec!(
    SpeechWord,
    SpeechWordVec,
    SpeechWordVecDestructor,
    SpeechWordVecDestructorType,
    SpeechWordVecSlice,
    OptionSpeechWord
);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_debug!(SpeechWord, SpeechWordVec);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_clone!(SpeechWord, SpeechWordVec, SpeechWordVecDestructor);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_partialeq!(SpeechWord, SpeechWordVec);

/// wasm stub of the desktop `SpeechHeard`; `#[repr(C)]` layout MUST match: the desktop
/// type's fields in the desktop type's order (the C ABI transmutes between this and
/// `AzSpeechHeard`, which api.json lays out so).
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechHeard {
    pub text: AzString,
    pub message: AzString,
    pub language: AzString,
    pub words: SpeechWordVec,
    pub started_unix_ms: u64,
    pub confidence: f32,
    pub status: HeardStatus,
    pub recognizer: SpeechRecognizer,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl SpeechHeard {
    fn unavailable(message: &str) -> Self {
        Self {
            text: AzString::from(String::new()),
            message: AzString::from(message.to_string()),
            language: AzString::from(String::new()),
            words: SpeechWordVec::from_vec(Vec::new()),
            started_unix_ms: 0,
            confidence: 0.0,
            status: HeardStatus::Unavailable,
            recognizer: SpeechRecognizer::None,
        }
    }
}

/// wasm stub of the desktop `Speech` namespace; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, Default)]
pub struct Speech {
    pub _reserved: u8,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Speech {
    pub const fn new() -> Self {
        Self { _reserved: 0 }
    }
    /// Queues `text` for text-to-speech in BCP 47 `language` (empty uses system voice).
    pub fn speak(_text: AzString, _language: AzString) -> SpeechStatus {
        SpeechStatus::Unavailable
    }
    /// No speech on wasm.
    pub fn speak_now(_text: AzString, _language: AzString) -> SpeechStatus {
        SpeechStatus::Unavailable
    }
    /// No speech on wasm.
    pub fn stop() {}
    /// No speech on wasm.
    pub fn is_speaking() -> bool {
        false
    }
    /// No speech on wasm.
    pub fn is_available() -> bool {
        false
    }
    /// Listens on the microphone for speech in `language` (empty uses system default) for up to `timeout_ms`. Blocking: call from a background thread.
    pub fn listen_blocking(_language: AzString, _timeout_ms: u32) -> SpeechHeard {
        SpeechHeard::unavailable("no speech recognition on the web yet")
    }
}

/// wasm stub of the desktop `SpeechEventKind`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum SpeechEventKind {
    Ready,
    Partial,
    Final,
    Quiet,
    Ended,
}

/// wasm stub of the desktop `SpeechEvent`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct SpeechEvent {
    pub kind: SpeechEventKind,
    pub at_ms: u32,
    pub heard: SpeechHeard,
    pub source: AzString,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_option!(SpeechEvent, OptionSpeechEvent, copy = false, [Debug, Clone, PartialEq]);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec!(
    SpeechEvent,
    SpeechEventVec,
    SpeechEventVecDestructor,
    SpeechEventVecDestructorType,
    SpeechEventVecSlice,
    OptionSpeechEvent
);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_debug!(SpeechEvent, SpeechEventVec);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_clone!(SpeechEvent, SpeechEventVec, SpeechEventVecDestructor);
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl_vec_partialeq!(SpeechEvent, SpeechEventVec);

/// wasm stub of the desktop `SpeechStreamOptions`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub struct SpeechStreamOptions {
    pub partials: bool,
    pub endpoint_ms: u32,
    pub max_ms: u32,
    pub max_utterances: u32,
    pub pre_roll_ms: u32,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechStreamOptions {
    fn default() -> Self {
        Self {
            partials: true,
            endpoint_ms: 0,
            max_ms: 0,
            max_utterances: 0,
            pre_roll_ms: 1_000,
        }
    }
}

/// wasm stub of the desktop `SpeechFeed`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
pub struct SpeechFeed {
    pub ptr: *mut core::ffi::c_void,
    pub run_destructor: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl core::fmt::Debug for SpeechFeed {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SpeechFeed(closed)")
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechFeed {
    fn default() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Clone for SpeechFeed {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl SpeechFeed {
    /// A feed that takes nothing on wasm.
    pub fn create(_label: AzString, _sample_rate: u32) -> Self {
        Self::default()
    }
    /// No-op on wasm.
    pub fn push(&self, _samples: azul_css::F32Vec) {}
    /// No-op on wasm.
    pub fn close(&self) {}
    /// Always `true` on wasm.
    pub fn is_closed(&self) -> bool {
        true
    }
    /// Always `0` on wasm.
    pub fn dropped_samples(&self) -> u64 {
        0
    }
    /// Always `0` on wasm.
    pub fn silence_ms(&self) -> u64 {
        0
    }
    /// Nothing is kept to a limit on wasm.
    pub fn note(&self) -> AzString {
        AzString::from(String::new())
    }
}

/// wasm stub of the desktop `SpeechStream`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
pub struct SpeechStream {
    pub ptr: *mut core::ffi::c_void,
    pub run_destructor: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl core::fmt::Debug for SpeechStream {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SpeechStream(closed)")
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechStream {
    fn default() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Clone for SpeechStream {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl SpeechStream {
    /// No events on wasm.
    pub fn poll_events(&self) -> SpeechEventVec {
        SpeechEventVec::from_vec(Vec::new())
    }
    /// No events on wasm.
    pub fn wait_events(&self, _timeout_ms: u32) -> SpeechEventVec {
        SpeechEventVec::from_vec(Vec::new())
    }
    /// No-op on wasm.
    pub fn stop(&self) {}
    /// No-op on wasm.
    pub fn cancel(&self) {}
    /// No speech on wasm: nothing takes the feed.
    pub fn add_feed(&self, _feed: &SpeechFeed) -> AzString {
        AzString::from("no speech recognition on the web yet".to_string())
    }
    /// Always returns `false` on wasm.
    pub fn is_running(&self) -> bool {
        false
    }
}

/// wasm stub of the desktop `SpeechSession`; `#[repr(C)]` layout MUST match.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
pub struct SpeechSession {
    pub ptr: *mut core::ffi::c_void,
    pub run_destructor: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl core::fmt::Debug for SpeechSession {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("SpeechSession(closed)")
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for SpeechSession {
    fn default() -> Self {
        Self {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Clone for SpeechSession {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl SpeechSession {
    /// Returns an inactive stub session on wasm.
    pub fn new() -> Self {
        Self::default()
    }
    /// No built-in recognizer on wasm.
    pub fn set_builtin_files(&self, _engine_path: AzString, _model_path: AzString) -> BuiltinSpeechStatus {
        BuiltinSpeechStatus::EngineMissing
    }
    /// No built-in recognizer on wasm.
    pub fn set_builtin_bytes(&self, _engine_path: AzString, _model: azul_core::gl::U8VecRef) -> BuiltinSpeechStatus {
        BuiltinSpeechStatus::EngineMissing
    }
    /// No built-in recognizer on wasm.
    pub fn set_vocabulary(&self, _words: StringVec) -> AzString {
        AzString::from(String::new())
    }
    /// No-op on wasm.
    pub fn set_limits(&self, _limits: SpeechLimits) {}
    /// No-op on wasm.
    pub fn set_preference(&self, _preference: SpeechPreference) {}
    /// No speech on wasm: a stream that is over at once.
    pub fn start_stream(&self, _language: AzString, _options: SpeechStreamOptions) -> SpeechStream {
        SpeechStream::default()
    }
    /// No speech on wasm: a stream that is over at once.
    pub fn start_feed_stream(&self, _language: AzString, _options: SpeechStreamOptions) -> SpeechStream {
        SpeechStream::default()
    }
    /// Always returns `SpeechState::Cold` on wasm.
    pub fn state(&self) -> SpeechState {
        SpeechState::Cold
    }
    /// There is no microphone on wasm.
    pub fn arm(&self) -> AzString {
        AzString::from("no microphone on the web yet".to_string())
    }
    /// No-op on wasm.
    pub fn disarm(&self) {}
    /// No-op on wasm.
    pub fn set_standby(&self, _standby: SpeechStandby) {}
    /// No model to fetch on wasm.
    pub fn set_model_download(&self, _policy: SpeechModelDownload) {}
    /// No model to fetch on wasm.
    pub fn set_offline(&self, _offline: bool) {}
    /// No model to keep on wasm.
    pub fn set_model_folder(&self, _folder: AzString) {}
    /// No model on wasm.
    pub fn model_state(&self) -> SpeechModelState {
        SpeechModelState {
            bytes_done: 0,
            bytes_total: 0,
            message: AzString::from("no speech recognition on the web yet".to_string()),
            path: AzString::from(String::new()),
            url: AzString::from(String::new()),
            phase: SpeechModelPhase::Missing,
        }
    }
    /// No model on wasm.
    pub fn allow_model_download(&self) -> SpeechModelState {
        self.model_state()
    }
    /// No-op on wasm.
    pub fn cancel_model_download(&self) {}
    /// No sound flows on wasm.
    pub fn audio_flowing(&self) -> bool {
        false
    }
    /// No speech on wasm.
    pub fn listen_blocking(&self, _language: AzString, _timeout_ms: u32) -> SpeechHeard {
        SpeechHeard::unavailable("no speech recognition on the web yet")
    }
    /// No-op on wasm.
    pub fn cancel(&self) {}
    /// No recognizer on wasm.
    pub fn recognizers(&self) -> StringVec {
        StringVec::from_vec(Vec::new())
    }
    /// No-op on wasm.
    pub fn reset(&self) {}
}
