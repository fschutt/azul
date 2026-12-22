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
    assert!(is_within(&claims(4_000, 4_000), MAX_SHOWN_POINTS) && !is_within(&claims(4_001, 4_000), MAX_SHOWN_POINTS));
    assert!(is_within(&claims(10_000, 5_000), MAX_POINTS) && !is_within(&claims(10_001, 5_000), MAX_POINTS));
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

/// 31 messages with four pictures each: the first ones were thrown out for the last ones, and all were decoded again in every layout.
#[test]
fn the_pictures_the_window_shows_are_decoded_once_and_a_few_at_a_time() {
    let data = azul_pim::data_uri::encode_base64(azul_chat_core::sample::file("harbour.jpg").expect("the sample's picture"));
    let files: Vec<Attachment> = (0..4).map(|i| Attachment { name: format!("{i}.jpg"), data: data.clone(), ..Attachment::default() }).collect();
    let mut pictures = Pictures::default();
    let layout = |pictures: &mut Pictures, from: usize| {
        pictures.begin();
        for m in from..from + 40 {
            pictures.keep_files(&format!("m{m}"), &files);
        }
        pictures.shown.values().filter(|kept| kept.shown.as_ref().is_some_and(|shown| shown.image.is_some())).count()
    };
    let first = layout(&mut pictures, 0);
    assert!(first < MAX_KEPT && pictures.waits(), "{first}: the others come with the next layouts");
    assert!(pictures.file("m29", 3).is_some_and(|shown| shown.image.is_none()), "there is room for it already");
    while pictures.waits() {
        layout(&mut pictures, 0);
    }
    assert_eq!(layout(&mut pictures, 0), MAX_KEPT);
    assert!(pictures.file("m0", 0).is_some() && pictures.file("m39", 0).is_none(), "what is shown stays, the rest is a file");
    pictures.begin();
    let left = pictures.left;
    pictures.keep_files("m0", &files);
    assert_eq!(pictures.left, left, "nothing is decoded a second time");
    layout(&mut pictures, 100);
    assert!(pictures.file("m0", 0).is_none(), "what is no longer shown makes room");
}

#[test]
fn a_picture_of_one_colour_that_claims_millions_of_points_is_a_file() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0x0f, 0, 0, 0, 0x0f, 0]);
    let file = Attachment { name: String::from("flat.png"), data: azul_pim::data_uri::encode_base64(&png), ..Attachment::default() };
    let mut pictures = Pictures::default();
    pictures.begin();
    pictures.keep_files("m", &[file]);
    assert!(pictures.file("m", 0).is_none() && !pictures.waits());
}
