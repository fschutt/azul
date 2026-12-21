//! Batch MP4-to-frames pipeline: demuxes H.264 Annex-B units and feeds [`VideoDecoder`].
//!
//! Hardware decode is gated on platform decoder support (Vulkan Video / VideoToolbox /
//! MediaCodec); without hardware decode, demux and feed still run and report stream geometry.
//! Enabled behind `video-native`; `azul_layout::widgets::video` is the streaming counterpart.

use azul_core::video::{OptionVideoFrame, VideoFrameVec};
use azul_css::{impl_option, U8Vec};

use super::{demux::demux_mp4_h264, VideoDecoder};

/// C-ABI (`#[repr(C)]`) decoded clip holding stream geometry and a `VideoFrameVec`, returned as `OptionDecodedVideo` by `decode_mp4_h264`.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct DecodedVideo {
    /// Coded frame width in pixels from the H.264 SPS / `avcC`.
    pub width: u32,
    /// Coded height in pixels.
    pub height: u32,
    /// Nominal frame rate.
    pub fps: f32,
    /// Decoded RGBA frames, in order. Empty when no hardware decoder is present
    /// (the demux + feed still ran - see module docs).
    pub frames: VideoFrameVec,
    /// Access units fed to the decoder (== demuxed chunk count). Lets a caller /
    /// test confirm the whole stream was pushed even when `frames` is empty.
    pub access_units_fed: usize,
}

// FFI Option wrapper — the C ABI has no `Result`, so `decode_mp4_h264` reports
// failure as `None`. `copy = false` (carries a `VideoFrameVec`).
impl_option!(
    DecodedVideo,
    OptionDecodedVideo,
    copy = false,
    [Clone, Debug]
);

/// Result of `decode_mp4_h264`. `video` is `None` on any demux / decode
/// error.
#[repr(C)]
#[derive(Debug, Clone)]
pub struct VideoDecodeResult {
    /// Decoded video handle if decoding succeeded, or `None` on failure.
    pub video: OptionDecodedVideo,
}

impl_option!(
    VideoDecodeResult,
    OptionVideoDecodeResult,
    copy = false,
    [Clone, Debug]
);

impl VideoDecodeResult {
    /// Downcast the `result` RefAny delivered to a ResumeCallback.
    ///
    /// # Arguments
    ///
    /// * `result` - Result parameter (`RefAny`, for example `RefAny::new(MyState::default())`).
    ///
    /// # Returns
    ///
    /// `OptionVideoDecodeResult::Some(VideoDecodeResult)` when available, or `OptionVideoDecodeResult::None` if absent.
    pub fn downcast(mut result: azul_core::refany::RefAny) -> OptionVideoDecodeResult {
        result.downcast_ref::<Self>().map(|r| r.clone()).into()
    }
}

/// Demuxes and decodes an in-memory H.264 MP4 clip and invokes `on_result` with a `VideoDecodeResult`.
///
/// # Arguments
///
/// * `bytes` - Raw byte slice/buffer (`U8Vec`, for example `b"\x89PNG..."`).
/// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
/// * `on_result` - Callback of type `ResumeCallback` invoked by `DecodedVideo::decode_mp4_h264` (`ResumeCallback` callback wrapper).
///
/// # Returns
///
/// Resulting `RequestId` value from `DecodedVideo::decode_mp4_h264`.
pub fn decode_mp4_h264(
    bytes: azul_css::U8Vec,
    data: azul_core::refany::RefAny,
    on_result: azul_layout::callbacks::ResumeCallback,
) -> azul_core::task::RequestId {
    // An e2e scenario can ask for a codec-free answer.
    if azul_layout::request::mock::video_decode_mocked() {
        return azul_layout::request::complete(
            data,
            on_result,
            VideoDecodeResult {
                video: OptionDecodedVideo::None,
            },
        );
    }
    let video = match decode_mp4_h264_bytes(bytes.as_ref()) {
        Ok(d) => OptionDecodedVideo::Some(d),
        Err(_) => OptionDecodedVideo::None,
    };
    azul_layout::request::complete(data, on_result, VideoDecodeResult { video })
}

/// Demux + decode an MP4 file at `path`.
pub fn decode_mp4_h264_file(path: &str) -> Result<DecodedVideo, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
    decode_mp4_h264_bytes(&bytes)
}

/// Demux + decode an in-memory MP4.
pub fn decode_mp4_h264_bytes(mp4: &[u8]) -> Result<DecodedVideo, String> {
    let demuxed = demux_mp4_h264(mp4)?;
    // A film made on a phone held upright: its pictures are turned as they come out.
    let upright = |frame| azul_core::image_turn::turned_frame(frame, demuxed.quarters, false);
    // Decode synchronously on the calling thread rather than spawning a codec thread.
    let decoder = VideoDecoder::open_on_this_thread(false /* h264 */);

    let mut frames = Vec::new();
    let mut access_units_fed = 0usize;
    for chunk in &demuxed.chunks {
        // A chunk can yield 0..N frames (pipelining + B-frame reorder); drain all.
        let _accepted = decoder.decode(U8Vec::from_vec(chunk.annexb.clone()));
        let mut f = decoder.next_frame();
        while let OptionVideoFrame::Some(frame) = f {
            frames.push(upright(frame));
            f = decoder.next_frame();
        }
        access_units_fed += 1;
    }
    // End of stream: flush frames held back for reordering.
    let mut f = decoder.flush();
    while let OptionVideoFrame::Some(frame) = f {
        frames.push(upright(frame));
        f = decoder.next_frame();
    }

    let (width, height) =
        azul_core::image_turn::turned_size(demuxed.width, demuxed.height, demuxed.quarters);
    Ok(DecodedVideo {
        width,
        height,
        fps: demuxed.fps,
        frames: VideoFrameVec::from_vec(frames),
        access_units_fed,
    })
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    /// End-to-end demux and decode test on `/tmp/video-media-samples/big-buck-bunny-360p.mp4`.
    ///
    /// Verifies stream geometry and tightly packed RGBA8 frames when hardware decode is active
    /// (set `AZ_REQUIRE_HW_DECODE=1` to fail if no frames are produced; skips if sample missing).
    #[test]
    fn pipeline_demuxes_and_decodes_the_whole_stream() {
        let path = "/tmp/video-media-samples/big-buck-bunny-360p.mp4";
        if !std::path::Path::new(path).exists() {
            eprintln!("[pipeline test] sample absent — skipping");
            return;
        }
        let d = decode_mp4_h264_file(path).expect("pipeline runs on a valid H.264 MP4");
        assert!(
            d.width >= 320 && d.height >= 180,
            "real geometry expected, got {}x{}",
            d.width,
            d.height
        );
        assert!(d.fps > 10.0, "plausible fps, got {}", d.fps);
        assert!(
            d.access_units_fed > 50,
            "the whole stream was fed: {} AUs",
            d.access_units_fed
        );
        eprintln!(
            "[pipeline] {}x{} @{:.1}fps — fed {} AUs, produced {} frames",
            d.width,
            d.height,
            d.fps,
            d.access_units_fed,
            d.frames.len()
        );
        // Whenever frames were decoded, each must be a full RGBA8 frame at the
        // coded resolution (catches stride / conversion / geometry bugs).
        for fr in d.frames.as_slice() {
            assert_eq!(fr.width, d.width, "frame width matches stream");
            assert_eq!(fr.height, d.height, "frame height matches stream");
            assert_eq!(
                fr.bytes.len(),
                (d.width as usize) * (d.height as usize) * 4,
                "frame is tightly-packed RGBA8"
            );
        }
        if std::env::var("AZ_REQUIRE_HW_DECODE").is_ok() {
            assert!(
                !d.frames.is_empty(),
                "AZ_REQUIRE_HW_DECODE set but no frames were decoded"
            );
            assert!(
                (d.frames.len() as f32) > (d.access_units_fed as f32) * 0.5,
                "expected most AUs to decode to frames: {} frames / {} AUs",
                d.frames.len(),
                d.access_units_fed
            );
        }
    }
}
