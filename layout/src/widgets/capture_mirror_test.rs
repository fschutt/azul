//! A person sees their own camera as in a mirror; everybody else gets the picture as it is.

use azul_core::{resources::RawImageFormat, video::FrameConsumer};

use super::*;

/// 4 x 2 one-colour columns: 0, 60, 120, 180.
fn columns() -> Vec<u8> {
    (0..8u8).flat_map(|i| [i % 4 * 60, 0, 0, 255]).collect()
}

fn reds(frame: &VideoFrame) -> Vec<u8> {
    frame.bytes.as_ref()[..frame.width as usize * 4]
        .chunks(4)
        .map(|px| px[0])
        .collect()
}

fn cut(targets: &CaptureTargets, mirror: bool) -> CapturedFrames {
    cut_frame(
        targets,
        &mut columns(),
        (4, 2, RawImageFormat::RGBA8),
        image_scale::resample_frame_rect,
        mirror,
        &Arc::new(AtomicBool::new(false)),
    )
}

#[test]
fn only_the_tile_is_mirrored() {
    let targets = CaptureTargets {
        // The tile is as large as the capture: no cut is needed, the mirror still is.
        preview: Some((4, 2)),
        consumers: vec![FrameConsumer::new(7, 4, 2)],
        wants_source: true,
    };
    let own = cut(&targets, true);
    assert_eq!(reds(own.preview.as_ref().unwrap()), [180, 120, 60, 0]);
    assert_eq!(reds(own.source.as_ref().unwrap()), [0, 60, 120, 180], "the hook");
    assert_eq!(reds(&own.consumers[0].frame), [0, 60, 120, 180], "the call");

    let other = cut(&targets, false);
    assert!(other.preview.is_none(), "the source is the tile's picture");
    assert_eq!(reds(other.source.as_ref().unwrap()), [0, 60, 120, 180]);
}

#[test]
fn a_smaller_tile_is_cut_and_mirrored() {
    let targets = CaptureTargets {
        preview: Some((2, 1)),
        ..CaptureTargets::default()
    };
    let shown = reds(cut(&targets, true).preview.as_ref().unwrap());
    assert_eq!(shown.len(), 2);
    assert!(shown[0] > shown[1], "{shown:?}");
}
