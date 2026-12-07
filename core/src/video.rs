//! POD types for video playback and frame consumers.
//!
//! Kept in `azul-core` so configuration, status, and frame buffers cross FFI without
//! depending on `azul-layout`.

use azul_css::{AzString, U8Vec};

use crate::{resources::RawImageFormat, url::Url};
#[allow(variant_size_differences)]
// repr(C,u8) FFI enum: boxing the large variant would change the C ABI (api.json bindings); size
// disparity accepted
/// Where a video widget pulls its H.264/MP4 data from - strongly typed so the
/// decode worker matches on it directly (no `RefAny` downcast). Mirrors
/// `ScreenCaptureSource`.
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)] // #[repr(C,u8)] FFI enum: boxing a variant changes the C
                                     // ABI/api.json
pub enum VideoSource {
    /// An HTTP(S) URL, fetched on the decode thread via an HTTP range request.
    Url(Url),
    /// A local filesystem path.
    File(AzString),
    /// Raw MP4 bytes already in memory.
    Bytes(U8Vec),
}

impl Default for VideoSource {
    fn default() -> Self {
        Self::Url(Url::default())
    }
}

/// Requested video-playback configuration.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct VideoConfig {
    /// Where to load the video from (URL / file path / in-memory bytes).
    pub source: VideoSource,
    /// Seek position in seconds; changing this across relayouts tells the persistent decode
    /// worker to scrub to the new timestamp.
    pub timestamp: f32,
    /// Start playing as soon as the first frame is decoded. `false` decodes
    /// the first frame and holds it as a poster: the video starts paused,
    /// whatever `paused` says.
    pub autoplay: bool,
    /// Restart from the beginning when the stream ends.
    pub looping: bool,
    /// Holds playback on the current frame; toggling this field across relayouts pauses (`true`)
    /// or resumes (`false`) the running decoder.
    pub paused: bool,
    /// Texture format the decoder delivers. `BGRA8` is the portable default;
    /// `Nv12` (a later `RawImageFormat` addition) is the zero-copy path.
    pub output_format: RawImageFormat,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self {
            source: VideoSource::default(),
            timestamp: 0.0,
            autoplay: true,
            looping: false,
            paused: false,
            output_format: RawImageFormat::BGRA8,
        }
    }
}

impl VideoConfig {
    /// A default config playing `source` (autoplay on, no loop, BGRA8, t=0).
    #[must_use]
    pub fn new(source: VideoSource) -> Self {
        Self {
            source,
            ..Self::default()
        }
    }

    /// A default config playing the video file at `path`.
    #[must_use]
    pub fn from_file(path: AzString) -> Self {
        Self::new(VideoSource::File(path))
    }

    /// Whether the video starts playing as soon as its first frame is decoded.
    #[must_use]
    pub const fn with_autoplay(mut self, autoplay: bool) -> Self {
        self.autoplay = autoplay;
        self
    }

    /// Whether the video restarts when the stream ends.
    #[must_use]
    pub const fn with_looping(mut self, looping: bool) -> Self {
        self.looping = looping;
        self
    }

    /// Whether playback is held on the current frame.
    #[must_use]
    pub const fn with_paused(mut self, paused: bool) -> Self {
        self.paused = paused;
        self
    }

    /// The seek position in seconds.
    #[must_use]
    pub const fn with_timestamp(mut self, timestamp: f32) -> Self {
        self.timestamp = timestamp;
        self
    }
}

/// Where a video's pipeline stands, as the widget's `on_status` hook reports
/// it.
#[repr(C)]
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum VideoPhase {
    /// Downloading, demuxing, or decoding the initial frame (no frame available yet).
    #[default]
    Loading,
    /// A frame is on screen and the clock is held: the poster before the
    /// first play, or a pause.
    Paused,
    /// The clock runs and the frames follow it.
    Playing,
    /// A video that does not loop reached its end; its last frame stays up.
    Ended,
    /// The pipeline failed. `VideoStatus::message` says why.
    Failed,
}

/// Decoder status snapshot reporting playback phase, clock position, duration, and any
/// failure reason.
///
/// Sent on phase transitions, after seeks, and roughly four times per second during playback
/// to `VideoWidget::with_on_status`. Fields are ordered by descending alignment for C-ABI checks.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct VideoStatus {
    /// Why the pipeline failed, in words for the user. Empty unless `phase`
    /// is `VideoPhase::Failed`.
    pub message: AzString,
    /// Playback position, in seconds from the start.
    pub position_s: f32,
    /// Length in seconds, `0.0` while it is not known yet.
    pub duration_s: f32,
    /// Where the pipeline stands.
    pub phase: VideoPhase,
}

impl Default for VideoStatus {
    fn default() -> Self {
        Self::loading()
    }
}

impl VideoStatus {
    /// Creates an initial `VideoStatus` in the loading phase before any frame is decoded.
    ///
    /// # Returns
    ///
    /// A new `VideoStatus` instance initialized via `loading` (for example `VideoStatus::loading(...)`).
    #[must_use]
    pub const fn loading() -> Self {
        Self::create(VideoPhase::Loading, 0.0, 0.0)
    }

    /// `phase` at `position_s` of a video `duration_s` long, with no message.
    ///
    /// # Arguments
    ///
    /// * `phase` - Phase parameter (`VideoPhase`, passed as `VideoPhase`).
    /// * `position_s` - Position s value as `f32` (for example `1.0`).
    /// * `duration_s` - Duration s value as `f32` (for example `1.0`).
    ///
    /// # Returns
    ///
    /// A newly constructed `VideoStatus` instance ready for configuration or use.
    #[must_use]
    pub const fn create(phase: VideoPhase, position_s: f32, duration_s: f32) -> Self {
        Self {
            message: AzString::from_const_str(""),
            position_s,
            duration_s,
            phase,
        }
    }

    /// The pipeline failed; `message` says why, in words for the user.
    ///
    /// # Arguments
    ///
    /// * `message` - Message string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// A new `VideoStatus` instance initialized via `failed` (for example `VideoStatus::failed(...)`).
    #[must_use]
    pub const fn failed(message: AzString) -> Self {
        Self {
            message,
            position_s: 0.0,
            duration_s: 0.0,
            phase: VideoPhase::Failed,
        }
    }

    /// How far through the video the position is, `0.0..=1.0`: `0.0` while
    /// the length is unknown, so a progress bar with no end stays empty.
    ///
    /// # Returns
    ///
    /// Computed `f32` result (for example `1.0`).
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.duration_s > 0.0 {
            let p = self.position_s / self.duration_s;
            if p.is_nan() {
                0.0
            } else {
                p.clamp(0.0, 1.0)
            }
        } else {
            0.0
        }
    }
}

/// One captured or decoded video frame containing tightly packed pixels in `format`.
///
/// - Defined in `azul-core` (like `AudioFrame`) so `set_on_frame` and media transport can
///   cross FFI without depending on `azul-layout`.
/// - `bytes` holds `RGBA8` / `BGRA8` (`width * height * 4` bytes) or NV12 planes
///   (`azul_core::resources::Nv12Layout`).
/// - Defaults to `RGBA8`, or uses `output_format` / `set_output_format` when supported (such
///   as native NV12 or BGRA8 on Apple platforms).
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    /// Frame width in px.
    pub width: u32,
    /// Frame height in px.
    pub height: u32,
    /// Tightly packed pixel bytes in `format`.
    pub bytes: U8Vec,
    /// The byte layout of `bytes`.
    pub format: RawImageFormat,
}

impl VideoFrame {
    /// A frame wrapping `bytes` (tightly-packed RGBA8, `width * height * 4`).
    #[must_use]
    pub const fn new(width: u32, height: u32, bytes: U8Vec) -> Self {
        Self::with_format(width, height, bytes, RawImageFormat::RGBA8)
    }

    /// A frame wrapping `bytes` in `format` (see [`VideoFrame::format`]).
    #[must_use]
    pub const fn with_format(
        width: u32,
        height: u32,
        bytes: U8Vec,
        format: RawImageFormat,
    ) -> Self {
        Self {
            width,
            height,
            bytes,
            format,
        }
    }

    /// The byte length a frame of this size and format must have (`None` on
    /// overflow, or for a format frames do not use).
    #[must_use]
    pub fn expected_len(&self) -> Option<usize> {
        let (w, h) = (self.width as usize, self.height as usize);
        if self.format.is_nv12() {
            crate::resources::Nv12Layout::new(w, h).checked_total_len()
        } else {
            match self.format {
                RawImageFormat::RGBA8 | RawImageFormat::BGRA8 => w.checked_mul(h)?.checked_mul(4),
                _ => None,
            }
        }
    }
}

// FFI Option wrapper for a frame-pull hook / accessor. `copy = false` (U8Vec).
impl_option!(VideoFrame, OptionVideoFrame, copy = false, [Clone, Debug]);

/// Output size specification for one consumer of a camera or screen-capture source.
///
/// - Capture runs once at the smallest size covering all consumers
///   (`azul_layout::image_scale::covering_size`) and resamples per consumer
///   (`azul_layout::image_scale::fan_out`), never exceeding the consumer's requested size.
/// - Registered via `CameraWidget::with_consumer` or `ScreenCaptureWidget::with_consumer`;
///   resampled frames arrive in `on_consumer_frame` as `ConsumerFrame`.
/// - Caller-assigned `id` identifies the consumer (`FrameConsumer::PREVIEW_ID`, `0`, is
///   reserved for the widget's on-screen preview tile).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FrameConsumer {
    /// Caller-chosen id, handed back with every cut frame. 0 is the preview.
    pub id: u32,
    /// Requested output width in px (0 = invalid, the consumer is skipped).
    pub width: u32,
    /// Requested output height in px (0 = invalid, the consumer is skipped).
    pub height: u32,
}

impl FrameConsumer {
    /// The id of the widget's own on-screen preview: its size follows the
    /// laid-out node (device pixels), never the caller.
    pub const PREVIEW_ID: u32 = 0;

    /// A consumer `id` that wants `width` x `height` frames.
    ///
    /// # Arguments
    ///
    /// * `id` - Id value as `u32` (for example `0` or `1`).
    /// * `width` - Width in physical pixels (for example `800`).
    /// * `height` - Height in physical pixels (for example `600`).
    ///
    /// # Returns
    ///
    /// A newly constructed `FrameConsumer` instance ready for configuration or use.
    #[must_use]
    pub const fn new(id: u32, width: u32, height: u32) -> Self {
        Self { id, width, height }
    }

    /// `false` for a zero-sized request (skipped by the fan-out) or the
    /// reserved preview id.
    #[must_use]
    pub const fn is_valid(&self) -> bool {
        self.id != Self::PREVIEW_ID && self.width > 0 && self.height > 0
    }
}

impl_vec!(
    FrameConsumer,
    FrameConsumerVec,
    FrameConsumerVecDestructor,
    FrameConsumerVecDestructorType,
    FrameConsumerVecSlice,
    OptionFrameConsumer
);
impl_vec_debug!(FrameConsumer, FrameConsumerVec);
impl_vec_clone!(FrameConsumer, FrameConsumerVec, FrameConsumerVecDestructor);
impl_vec_partialeq!(FrameConsumer, FrameConsumerVec);
impl_vec_eq!(FrameConsumer, FrameConsumerVec);
impl_vec_partialord!(FrameConsumer, FrameConsumerVec);
impl_vec_ord!(FrameConsumer, FrameConsumerVec);
impl_vec_hash!(FrameConsumer, FrameConsumerVec);

impl_option!(
    FrameConsumer,
    OptionFrameConsumer,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

/// Frame resampled to a `FrameConsumer`'s requested dimensions, carrying the target
/// `FrameConsumer` (for routing by `consumer.id`) and RGBA8 pixels (`consumer.width * consumer.height * 4` bytes).
#[repr(C)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumerFrame {
    /// Which consumer this frame was cut for.
    pub consumer: FrameConsumer,
    /// The frame at the consumer's size.
    pub frame: VideoFrame,
}

impl ConsumerFrame {
    /// Pair a cut frame with the consumer it was cut for.
    ///
    /// # Arguments
    ///
    /// * `consumer` - Consumer parameter (`FrameConsumer`, passed as `FrameConsumer`).
    /// * `frame` - Frame parameter (`VideoFrame`, passed as `VideoFrame`).
    ///
    /// # Returns
    ///
    /// A newly constructed `ConsumerFrame` instance ready for configuration or use.
    #[must_use]
    pub const fn new(consumer: FrameConsumer, frame: VideoFrame) -> Self {
        Self { consumer, frame }
    }
}

impl_option!(
    ConsumerFrame,
    OptionConsumerFrame,
    copy = false,
    [Clone, Debug]
);

// FFI `Vec<VideoFrame>` wrapper for batch-decoded frames (omits `PartialOrd` because `VideoFrame` is not `PartialOrd`).
impl_vec!(
    VideoFrame,
    VideoFrameVec,
    VideoFrameVecDestructor,
    VideoFrameVecDestructorType,
    VideoFrameVecSlice,
    OptionVideoFrame
);
impl_vec_debug!(VideoFrame, VideoFrameVec);
impl_vec_clone!(VideoFrame, VideoFrameVec, VideoFrameVecDestructor);
impl_vec_partialeq!(VideoFrame, VideoFrameVec);

/// One encoded video access unit (Annex-B start-code-prefixed NAL units, with parameter sets
/// preceding keyframes), its presentation timestamp, and keyframe flag, ready for `VideoDecoder::decode`.
#[repr(C)]
#[derive(Debug, Clone, PartialEq)]
pub struct VideoChunk {
    /// Presentation time in milliseconds from the start of the stream.
    pub pts_ms: f64,
    /// Annex-B bytes of the access unit.
    pub data: U8Vec,
    /// A keyframe (IDR): decoding can start here.
    pub is_keyframe: bool,
}

// FFI Option wrapper for the demuxer's by-index accessor. `copy = false` (U8Vec).
impl_option!(VideoChunk, OptionVideoChunk, copy = false, [Clone, Debug]);

#[cfg(test)]
#[path = "video_test.rs"]
mod video_test;
