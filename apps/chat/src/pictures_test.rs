use super::*;

#[test]
fn a_picture_says_its_size_in_its_header() {
    let jpeg = azul_chat_core::sample::file("harbour.jpg").expect("the sample's picture");
    assert_eq!(size_of(jpeg), Some((560, 340)));
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 2, 0, 0, 0, 1, 0]);
    assert_eq!(size_of(&png), Some((512, 256)));
    assert_eq!(size_of(b"GIF89a\x0a\x00\x05\x00"), Some((10, 5)));
    assert_eq!(size_of(b"no picture"), None);
    for cut in 0..jpeg.len().min(700) {
        let _ = size_of(&jpeg[..cut]);
    }
    assert_eq!(size_of(&[0xff, 0xd8, 0xff, 0xe0, 0, 0, 0xff]), None, "a header that ends early is no picture");
}

#[test]
fn a_small_file_that_claims_a_huge_picture_is_not_decoded() {
    let claims = |w: u16, h: u16| {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([&[0, 0][..], &w.to_be_bytes(), &[0, 0], &h.to_be_bytes()].concat());
        png
    };
    assert!(is_within(&claims(6_000, 4_000), MAX_POINTS) && !is_within(&claims(6_001, 4_000), MAX_POINTS));
    assert!(is_within(&claims(96, 96), MAX_FACE_POINTS) && !is_within(&claims(4_900, 4_900), MAX_FACE_POINTS));
    assert!(!is_within(b"no picture", MAX_POINTS));
}

#[test]
fn a_picture_is_shown_no_bigger_than_it_is_and_inside_its_box() {
    assert_eq!(shown_size((560, 340), BOX), (389, 236));
    assert_eq!(shown_size((100, 50), (420, 300)), (100, 50));
    assert_eq!(shown_size((10_000, 10), (420, 300)), (420, 24));
    assert_eq!(shown_size((0, 0), (420, 300)), (24, 24));
}

#[test]
fn a_file_is_a_picture_by_its_name() {
    assert!(is_picture("a.PNG") && is_picture("b.c.jpeg"));
    assert!(!is_picture("quarter.pdf") && !is_picture("png"));
}
