//! The sample clips are encoded only where the machine has an H.264 encoder.

use super::*;

#[test]
fn a_clip_is_encoded_exactly_when_the_machine_has_an_encoder() {
    let (_, pattern, frames) = &CLIPS[0];
    // A few frames are enough: the test is about whether the encode happens, not about its length.
    let bytes = encode_clip(pattern, (*frames).min(2));
    assert_eq!(bytes.is_some(), can_encode());
}

#[test]
fn a_machine_without_an_encoder_returns_before_composing_any_frame() {
    if can_encode() {
        return;
    }
    let start = std::time::Instant::now();
    let (_, pattern, frames) = &CLIPS[1];
    assert!(encode_clip(pattern, *frames).is_none());
    assert!(start.elapsed().as_millis() < 500, "the clip was composed before the encoder was asked");
}
