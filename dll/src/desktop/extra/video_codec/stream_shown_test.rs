//! What the player hands the widget of a film that was made on a phone.

use azul_core::{image_turn::Turn, resources::RawImageFormat, video::VideoFrame};

use super::shown;

/// 16 x 8, dark on the left and bright on the right.
fn lying() -> VideoFrame {
    let bytes: Vec<u8> = (0..16 * 8)
        .flat_map(|i| if i % 16 < 8 { [10, 10, 10, 255] } else { [240, 240, 240, 255] })
        .collect();
    VideoFrame::with_format(16, 8, bytes.into(), RawImageFormat::BGRA8)
}

fn at(frame: &VideoFrame, x: u32, y: u32) -> u8 {
    frame.bytes.as_ref()[((y * frame.width + x) * 4) as usize]
}

const QUARTER: Turn = Turn {
    quarters: 1,
    mirror: false,
};

#[test]
fn an_upright_film_keeps_its_shape_in_a_wide_box() {
    // 8 x 16 upright in a box of 64 x 4: as high as the box, a quarter of its shape's width.
    let frame = shown(&lying(), QUARTER, Some((64, 4)));
    assert_eq!((frame.width, frame.height), (2, 4));
    assert_eq!(at(&frame, 0, 0), 10, "the sensor's left is the top");
    assert_eq!(at(&frame, 1, 3), 240);
}

#[test]
fn a_box_of_the_films_shape_is_filled() {
    let frame = shown(&lying(), QUARTER, Some((8, 16)));
    assert_eq!((frame.width, frame.height), (8, 16));
    assert_eq!((at(&frame, 0, 0), at(&frame, 7, 15)), (10, 240));
}

#[test]
fn before_the_box_has_a_size_the_film_has_its_own_and_a_mirrored_one_is_flipped() {
    let frame = shown(&lying(), QUARTER, None);
    assert_eq!((frame.width, frame.height), (8, 16));
    let still = shown(&lying(), Turn::default(), Some((8, 4)));
    assert_eq!((still.width, still.height), (8, 4));
    assert_eq!((at(&still, 0, 2), at(&still, 7, 2)), (10, 240));
    let mirror = Turn {
        quarters: 0,
        mirror: true,
    };
    let flipped = shown(&lying(), mirror, Some((16, 8)));
    assert_eq!((at(&flipped, 0, 4), at(&flipped, 15, 4)), (240, 10));
}
