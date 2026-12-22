use super::*;
use crate::resources::RawImageFormat;

/// 3 x 2 of one byte each:
/// ```text
/// 1 2 3
/// 4 5 6
/// ```
const ROWS: [u8; 6] = [1, 2, 3, 4, 5, 6];

const fn by(quarters: u8) -> Turn {
    Turn {
        quarters,
        mirror: false,
    }
}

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
    let up = turned_frame(frame, by(1));
    assert_eq!((up.width, up.height), (2, 4));
    assert_eq!(up.format, RawImageFormat::NV12Rec709Video);
    assert_eq!(up.bytes.as_ref(), [5, 1, 6, 2, 7, 3, 8, 4, 10, 11, 20, 21]);
    let half = turned_frame(up, by(2));
    assert_eq!(half.bytes.as_ref()[8..], [20, 21, 10, 11]);
}

#[test]
fn a_frame_that_cannot_be_turned_comes_back_as_it_is() {
    let short = VideoFrame::with_format(3, 2, vec![1, 2, 3].into(), RawImageFormat::RGBA8);
    let back = turned_frame(short, Turn { quarters: 1, mirror: true });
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

/// Every way a picture can lie, by its matrix: the point where the picture's top left corner goes
/// is where [`turned`] puts it.
#[test]
fn a_matrix_and_its_turn_move_a_picture_the_same_way() {
    const ONE: i32 = 0x1_0000;
    for (a, b, c, d) in [
        (ONE, 0, 0, ONE),
        (0, ONE, -ONE, 0),
        (-ONE, 0, 0, -ONE),
        (0, -ONE, ONE, 0),
        (-ONE, 0, 0, ONE),
        (ONE, 0, 0, -ONE),
        (0, ONE, ONE, 0),
        (0, -ONE, -ONE, 0),
    ] {
        let turn = Turn::of_matrix(a, b, c, d);
        let out = turned(&src(&ROWS, RawImageFormat::R8), turn.quarters, turn.mirror);
        let (w, h) = turn.size(3, 2);
        // Each source pixel's centre through the matrix, moved back into the picture.
        let mut expected = vec![0; 6];
        for (i, value) in ROWS.iter().enumerate() {
            let (x, y) = (2 * (i as i32 % 3) + 1 - 3, 2 * (i as i32 / 3) + 1 - 2);
            let (a, b, c, d) = (a / ONE, b / ONE, c / ONE, d / ONE);
            let to_x = (a * x + c * y + w as i32 - 1) / 2;
            let to_y = (b * x + d * y + h as i32 - 1) / 2;
            expected[(to_y * w as i32 + to_x) as usize] = *value;
        }
        assert_eq!(out, expected, "[{a} {b}; {c} {d}] is {turn:?}");
    }
    assert_eq!(Turn::of_matrix(0, 0, 0, 0), Turn::default());
    assert_eq!(Turn::of_matrix(i32::MIN, 0, 0, i32::MIN), by(2));
    assert_eq!(Turn::of_matrix(ONE, ONE / 100, -ONE / 100, ONE), by(0));
}
