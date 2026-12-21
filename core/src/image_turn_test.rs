use super::*;
use crate::resources::RawImageFormat;

/// 3 x 2 of one byte each:
/// ```text
/// 1 2 3
/// 4 5 6
/// ```
const ROWS: [u8; 6] = [1, 2, 3, 4, 5, 6];

fn src(bytes: &[u8], format: RawImageFormat) -> SrcImage<'_> {
    SrcImage {
        bytes,
        format,
        width: 3,
        height: 2,
    }
}

#[test]
fn a_picture_turns_clockwise_and_mirrors_after_the_turn() {
    let one = |quarters, mirror| turned(&src(&ROWS, RawImageFormat::R8), quarters, mirror);
    assert_eq!(one(0, false), [1, 2, 3, 4, 5, 6]);
    assert_eq!(one(1, false), [4, 1, 5, 2, 6, 3]);
    assert_eq!(one(2, false), [6, 5, 4, 3, 2, 1]);
    assert_eq!(one(3, false), [3, 6, 2, 5, 1, 4]);
    assert_eq!(one(0, true), [3, 2, 1, 6, 5, 4]);
    assert_eq!(one(1, true), [1, 4, 2, 5, 3, 6]);
    assert_eq!(one(4, false), one(0, false), "four quarters are none");
    assert_eq!(turned_size(3, 2, 1), (2, 3));
    assert_eq!(turned_size(3, 2, 2), (3, 2));
}

#[test]
fn every_channel_of_a_pixel_stays_together() {
    let bgra: Vec<u8> = ROWS.iter().flat_map(|v| [*v, 10 * v, 100, 255]).collect();
    let out = turned(&src(&bgra, RawImageFormat::BGRA8), 1, false);
    let expected: Vec<u8> = [4u8, 1, 5, 2, 6, 3]
        .iter()
        .flat_map(|v| [*v, 10 * v, 100, 255])
        .collect();
    assert_eq!(out, expected);
    let rgb: Vec<u8> = ROWS.iter().flat_map(|v| [*v, 0, 9]).collect();
    let out = turned(&src(&rgb, RawImageFormat::RGB8), 2, false);
    assert_eq!(out[..6], [6, 0, 9, 5, 0, 9]);
}

#[test]
fn both_planes_of_an_nv12_frame_turn() {
    // 4 x 2: eight luma samples, two chroma pairs side by side.
    let bytes = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 20, 21];
    let frame = VideoFrame::with_format(4, 2, bytes.to_vec().into(), RawImageFormat::NV12Rec709Video);
    let up = turned_frame(frame, 1, false);
    assert_eq!((up.width, up.height), (2, 4));
    assert_eq!(up.format, RawImageFormat::NV12Rec709Video);
    assert_eq!(up.bytes.as_ref(), [5, 1, 6, 2, 7, 3, 8, 4, 10, 11, 20, 21]);
    let half = turned_frame(up, 2, false);
    assert_eq!(half.bytes.as_ref()[8..], [20, 21, 10, 11]);
}

#[test]
fn a_frame_that_cannot_be_turned_comes_back_as_it_is() {
    let short = VideoFrame::with_format(3, 2, vec![1, 2, 3].into(), RawImageFormat::RGBA8);
    let back = turned_frame(short, 1, true);
    assert_eq!((back.width, back.height), (3, 2));
    assert_eq!(back.bytes.as_ref(), [1, 2, 3]);
    assert!(turned(&src(&ROWS, RawImageFormat::R16), 1, false).is_empty());
    let empty = SrcImage {
        bytes: &[],
        format: RawImageFormat::R8,
        width: 0,
        height: 0,
    };
    assert!(turned(&empty, 1, true).is_empty());
}

#[test]
fn single_rows_and_columns_turn() {
    let line = SrcImage {
        bytes: &[1, 2, 3],
        format: RawImageFormat::R8,
        width: 3,
        height: 1,
    };
    assert_eq!(turned(&line, 1, false), [1, 2, 3]);
    assert_eq!(turned(&line, 3, false), [3, 2, 1]);
    assert_eq!(turned(&line, 1, true), [1, 2, 3]);
}

#[test]
fn an_angle_becomes_quarter_turns() {
    for (degrees, quarters) in [(0, 0), (90, 1), (180, 2), (270, 3), (360, 0), (-90, 3), (89, 1), (400, 0)] {
        assert_eq!(quarter_turns(degrees), quarters, "{degrees}");
    }
}
