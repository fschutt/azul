use super::{crc, take_out, Place};

fn put(out: &mut Vec<u8>, little: bool, number: u32, bytes: usize) {
    if little {
        out.extend_from_slice(&number.to_le_bytes()[..bytes]);
    } else {
        out.extend_from_slice(&number.to_be_bytes()[4 - bytes..]);
    }
}

/// An EXIF block: the orientation, the place, the rights ("Me 26"), and a latitude of three fractions.
fn exif(little: bool, place: bool) -> Vec<u8> {
    let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    put(&mut out, little, 8, 4);
    let entries = if place { 3 } else { 2 };
    let after = 8 + 2 + 3 * 12 + 4;
    put(&mut out, little, entries, 2);
    let entry = |out: &mut Vec<u8>, tag: u32, kind: u32, many: u32, value: u32| {
        put(out, little, tag, 2);
        put(out, little, kind, 2);
        put(out, little, many, 4);
        put(out, little, value, 4);
    };
    entry(&mut out, 0x0112, 4, 1, 6);
    if place {
        entry(&mut out, 0x8825, 4, 1, after + 6);
    }
    entry(&mut out, 0x8298, 2, 6, after);
    put(&mut out, little, 0, 4);
    out.resize(after as usize, 0);
    out.extend_from_slice(b"Me 26\0");
    if place {
        let values = after + 6 + 2 + 12 + 4;
        put(&mut out, little, 1, 2);
        entry(&mut out, 2, 5, 3, values);
        put(&mut out, little, 0, 4);
        out.extend_from_slice(&[7; 24]);
    } else {
        out.resize(out.len() + 2 + 12 + 4 + 24, 0);
    }
    out
}

fn jpeg(exif: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8, 0xff, 0xe1];
    out.extend_from_slice(&((exif.len() + 8) as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(exif);
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

#[test]
fn the_place_goes_and_all_else_stays() {
    for little in [true, false] {
        let with = exif(little, true);
        let mut without = exif(little, false);
        // One directory entry less, and the count of the empty GPS directory is left as it was.
        let gps = 8 + 2 + 3 * 12 + 4 + 6;
        without[gps..gps + 2].copy_from_slice(&with[gps..gps + 2]);
        assert_eq!(take_out(&jpeg(&with)), Place::TakenOut(jpeg(&without)));
        assert_eq!(take_out(&jpeg(&without)), Place::NotNamed);

        let mut webp = b"RIFF\0\0\0\0WEBPEXIF".to_vec();
        webp.extend_from_slice(&(with.len() as u32).to_le_bytes());
        let head = webp.clone();
        webp.extend_from_slice(&with);
        assert_eq!(take_out(&webp), Place::TakenOut([head, without.clone()].concat()));

        let png = |exif: &[u8]| {
            let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
            out.extend_from_slice(&(exif.len() as u32).to_be_bytes());
            out.extend_from_slice(b"eXIf");
            out.extend_from_slice(exif);
            let sum = crc(&out[12..]);
            out.extend_from_slice(&sum.to_be_bytes());
            out
        };
        assert_eq!(take_out(&png(&with)), Place::TakenOut(png(&without)));
    }
}

#[test]
fn the_sum_is_the_one_of_png() {
    assert_eq!(crc(b"IEND"), 0xae42_6082);
}

#[test]
fn the_place_in_the_text_beside_it_goes_too() {
    let text = |lat: &str, long: &str| format!("\u{0}<x exif:GPSLatitude=\"{lat}\" tiff:Orientation=\"6\"><exif:GPSLongitude>{long}</exif:GPSLongitude></x>").into_bytes();
    let photo = |text: Vec<u8>| [vec![0xff, 0xd8], text].concat();
    assert_eq!(take_out(&photo(text("48,1N", "11E"))), Place::TakenOut(photo(text("     ", "   "))));
    assert_eq!(take_out(&photo(text("     ", "   "))), Place::NotNamed);
}

#[test]
fn a_broken_photo_is_no_danger() {
    for little in [true, false] {
        let whole = jpeg(&exif(little, true));
        for end in 0..whole.len() {
            match take_out(&whole[..end]) {
                Place::TakenOut(out) => assert_eq!(out.len(), end),
                Place::NotNamed | Place::Unclear => assert!(end < whole.len()),
            }
        }
        for at in 0..whole.len() {
            for byte in [0, 0x7f, 0xff] {
                let mut broken = whole.clone();
                broken[at] = byte;
                match take_out(&broken) {
                    Place::TakenOut(out) => assert_eq!(out.len(), whole.len()),
                    Place::NotNamed | Place::Unclear => {}
                }
            }
        }
    }
}

#[test]
fn notes_that_cannot_be_followed_are_no_answer() {
    let mut odd = jpeg(&exif(true, true));
    odd[12] = b'?';
    assert_eq!(take_out(&odd), Place::Unclear);
    assert_eq!(take_out(b"\xff\xd8<x exif:GPSLatitude=\"48,1N"), Place::Unclear);
}
