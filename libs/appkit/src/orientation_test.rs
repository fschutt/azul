use super::*;

/// The head of a JPEG with an APP0 and an Exif segment that says orientation `o`.
fn jpeg(o: u16, little: bool) -> Vec<u8> {
    let two = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
    let four = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
    let mut tiff: Vec<u8> = if little { b"II".to_vec() } else { b"MM".to_vec() };
    tiff.extend(two(42));
    tiff.extend(four(8));
    tiff.extend(two(2));
    for (tag, value) in [(0x0100u16, 640u16), (0x0112, o)] {
        tiff.extend(two(tag));
        tiff.extend(two(3));
        tiff.extend(four(1));
        tiff.extend(two(value));
        tiff.extend(two(0));
    }
    let mut out = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xe1];
    out.extend(((tiff.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend(tiff);
    out.extend([0xff, 0xda, 0, 2]);
    out
}

#[test]
fn the_orientation_of_a_phone_photo_is_read_in_both_byte_orders() {
    for o in 1..=8u8 {
        assert_eq!(of(&jpeg(u16::from(o), true)), o);
        assert_eq!(of(&jpeg(u16::from(o), false)), o);
    }
    assert_eq!(of(&jpeg(99, true)), 1, "no such orientation");
}

#[test]
fn a_file_cut_anywhere_and_a_file_that_is_no_jpeg_are_upright() {
    let file = jpeg(6, true);
    for len in 0..file.len() {
        assert!((1..=8).contains(&of(&file[..len])), "cut at {len}");
    }
    assert_eq!(of(b"\x89PNG\r\n\x1a\n"), 1);
}

/// Three pixels in one row, named by their red value.
fn row() -> Vec<u8> {
    vec![1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 0, 255]
}

fn reds(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4).map(|p| p[0]).collect()
}

#[test]
fn the_rows_are_turned_the_way_the_tag_says() {
    let turned = |o| {
        let (w, h, rgba) = upright(3, 1, row(), o);
        (w, h, reds(&rgba))
    };
    assert_eq!(turned(1), (3, 1, vec![1, 2, 3]));
    assert_eq!(turned(3), (3, 1, vec![3, 2, 1]));
    // 6: turned clockwise, the left end comes to the top; 8: counter-clockwise.
    assert_eq!(turned(6), (1, 3, vec![1, 2, 3]));
    assert_eq!(turned(8), (1, 3, vec![3, 2, 1]));
    // Two rows: 6 puts the lower row on the left.
    let two: Vec<u8> = [1u8, 2, 3, 4].iter().flat_map(|r| [*r, 0, 0, 255]).collect();
    let (w, h, rgba) = upright(2, 2, two, 6);
    assert_eq!((w, h, reds(&rgba)), (2, 2, vec![3, 1, 4, 2]));
}
