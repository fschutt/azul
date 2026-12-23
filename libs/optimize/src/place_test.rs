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
                Place::NotNamed | Place::Unclear(_) => assert!(end < whole.len()),
            }
        }
        for at in 0..whole.len() {
            for byte in [0, 0x7f, 0xff] {
                let mut broken = whole.clone();
                broken[at] = byte;
                match take_out(&broken) {
                    Place::TakenOut(out) => assert_eq!(out.len(), whole.len()),
                    Place::NotNamed | Place::Unclear(_) => {}
                }
            }
        }
    }
}

#[test]
fn no_byte_of_any_kind_of_file_stops_it() {
    let note = |kind: &[u8], data: &[u8]| [&(data.len() as u32).to_be_bytes()[..], kind, data, b"sums"].concat();
    let xmp = b"XML:com.adobe.xmp\0\0\0\0\0<x a:GpsLatitude='4'><b:gpsX>5</b:gpsX>";
    let files = [
        [&b"\x89PNG\r\n\x1a\n"[..], &note(b"eXIf", &exif(true, true)), &note(b"iTXt", xmp), &note(b"tEXt", b"exif:GPSLatitude\048")].concat(),
        [&b"\0\0\0\x18ftypheicExif\0\0"[..], &exif(false, true), xmp].concat(),
        [&exif(true, true)[..], xmp].concat(),
        [&b"GIF89a"[..], xmp].concat(),
    ];
    for whole in files {
        assert!(matches!(take_out(&whole), Place::TakenOut(_)));
        for at in 0..whole.len() {
            assert!(!matches!(take_out(&whole[..at]), Place::TakenOut(out) if out.len() != at));
            for byte in [0, b':', b'=', b'<', 0xff] {
                let mut broken = whole.clone();
                broken[at] = byte;
                assert!(!matches!(take_out(&broken), Place::TakenOut(out) if out.len() != broken.len()));
            }
        }
    }
}

#[test]
fn notes_that_cannot_be_followed_are_no_answer() {
    let mut odd = jpeg(&exif(true, true));
    odd[12] = b'?';
    assert_eq!(take_out(&odd), Place::Unclear(None));
    assert_eq!(take_out(b"\xff\xd8<x exif:GPSLatitude=\"48,1N"), Place::Unclear(None));
}

#[test]
fn a_value_that_was_cut_off_costs_no_byte_of_the_picture() {
    // The sign that would end it stands in the picture.
    assert_eq!(take_out(b"\xff\xd8<x a:GpsLatitude=\"48.1\xff\xdb\0\x43\"\xff\xd9"), Place::Unclear(None));
    assert_eq!(take_out(&[b"\xff\xd8<x a:GpsLatitude=\"", &[b'4'; 300][..], b"\""].concat()), Place::Unclear(None));
    // The one before it goes, and the sum of the note is the one of what is there now.
    let png = |text: &[u8]| {
        let data = [b"XML:com.adobe.xmp\0\0\0\0\0", text].concat();
        let mut out = [&b"\x89PNG\r\n\x1a\n"[..], &(data.len() as u32).to_be_bytes(), b"iTXt", &data].concat();
        let sum = crc(&out[12..]);
        out.extend_from_slice(&sum.to_be_bytes());
        out
    };
    let (with, without) = (png(b"<x a:GpsLatitude='48' a:GpsLongitude='11"), png(b"<x a:GpsLatitude='  ' a:GpsLongitude='11"));
    assert_eq!(take_out(&with), Place::Unclear(Some(without)));
}

#[test]
fn an_element_whose_value_stands_elsewhere_is_unclear() {
    for text in ["<exif:GPSLatitude xml:lang='x'>48</exif:GPSLatitude>", "<exif:GPSAltitude><rdf:Seq><rdf:li>48</rdf:li></rdf:Seq></exif:GPSAltitude>"] {
        assert_eq!(take_out(format!("GIF89a{text}").as_bytes()), Place::Unclear(None), "{text}");
    }
    assert_eq!(take_out(b"GIF89a<exif:GPSLatitude/><exif:GPSLongitude></exif:GPSLongitude>"), Place::NotNamed);
}

/// A TIFF with the values, the GPS directory and a picture in front of its first directory. `next`: the address of a second page.
fn tiff(little: bool, gps: u32, many: u32, next: u32) -> Vec<u8> {
    let mut out = if little { b"II*\0".to_vec() } else { b"MM\0*".to_vec() };
    put(&mut out, little, 100, 4);
    out.extend_from_slice(&[7; 24]);
    put(&mut out, little, 1, 2);
    put(&mut out, little, 2, 2);
    put(&mut out, little, 5, 2);
    put(&mut out, little, many, 4);
    put(&mut out, little, 8, 4);
    out.resize(100, 9);
    put(&mut out, little, 1, 2);
    put(&mut out, little, 0x8825, 2);
    put(&mut out, little, 4, 2);
    put(&mut out, little, 1, 4);
    put(&mut out, little, gps, 4);
    put(&mut out, little, next, 4);
    out
}

#[test]
fn a_tiff_whose_directory_stands_last_loses_the_numbers_too() {
    for little in [true, false] {
        match take_out(&tiff(little, 32, 3, 0)) {
            Place::TakenOut(out) => {
                assert_eq!(out[8..32], [0; 24], "the numbers");
                assert_eq!(out[34..46], [0; 12], "their entry");
                assert_eq!(out[46..100], [9; 54], "the picture");
                assert_eq!(out[100..102], [0, 0], "no entry is left");
            }
            other => panic!("{other:?}"),
        }
        // A directory that is none: the picture stays, and nothing points to it any more.
        for gps in [46, 60, 99] {
            match take_out(&tiff(little, gps, 3, 0)) {
                Place::Unclear(Some(out)) => assert_eq!((&out[8..100], &out[100..102]), (&tiff(little, gps, 3, 0)[8..100], &[0, 0][..]), "{gps}"),
                other => panic!("{gps}: {other:?}"),
            }
        }
        // A value that is longer than any: the picture stays, and the owner hears of it.
        assert!(matches!(take_out(&[tiff(little, 32, 1000, 0), vec![9; 9000]].concat()), Place::Unclear(Some(out)) if out[46..100] == [9; 54]));
        // The second page is not looked at.
        assert!(matches!(take_out(&tiff(little, 32, 3, 8)), Place::Unclear(Some(out)) if out[8..32] == [0; 24]));
    }
}

#[test]
fn the_place_that_was_found_goes_also_when_other_notes_cannot_be_followed() {
    let (whole, mut odd) = (jpeg(&exif(true, true)), jpeg(&exif(true, true)));
    odd[12] = b'?';
    let clean = match take_out(&whole) {
        Place::TakenOut(clean) => clean,
        other => panic!("{other:?}"),
    };
    assert_eq!(take_out(&[whole, odd.clone()].concat()), Place::Unclear(Some([clean, odd].concat())));
}

#[test]
fn a_block_ends_where_its_part_of_the_file_ends() {
    let mut photo = jpeg(&exif(true, true));
    let end = photo.len() - 2;
    // The latitude of 24 bytes is said to lie behind the part, in the picture.
    let value = photo.windows(4).rposition(|part| part == 24u32.to_le_bytes() || part == 3u32.to_le_bytes()).unwrap() + 4;
    photo[value..value + 4].copy_from_slice(&((end - 12 + 40) as u32).to_le_bytes());
    photo.extend_from_slice(&[9; 200]);
    match take_out(&photo) {
        Place::TakenOut(out) => assert_eq!(out[end..], photo[end..]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn drones_and_other_programs_write_it_in_their_own_way() {
    let photo = |lat: &str| format!("\u{ff}<x drone-dji:GpsLatitude = \"{lat}\" drone-dji:RelativeAltitude='{lat}' tiff:Make=\"DJI\"><Camera:Longitude>{lat}</Camera:Longitude></x>").into_bytes();
    let of = |lat: &str| [b"GIF89a".to_vec(), photo(lat)].concat();
    assert_eq!(take_out(&of("+48.1")), Place::TakenOut(of("     ")));
    let target = |lat: &str| format!("GIF89a<x drone-dji:LRFTargetLat=\"{lat}\" x:gps_lat='{lat}'>").into_bytes();
    assert_eq!(take_out(&target("48.1")), Place::TakenOut(target("    ")));
    for text in ["a:latitude", "http://gps.test/a:gps=1", "</exif:GPSLatitude>48", "x:Latitude=48"] {
        assert_eq!(take_out(format!("GIF89a{text}").as_bytes()), Place::NotNamed, "{text}");
    }
}

#[test]
fn notes_of_a_png_that_hold_a_photo_are_unclear_and_plain_ones_go() {
    let png = |kind: &[u8], data: &[u8]| {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let sum = crc(&out[12..]);
        out.extend_from_slice(&sum.to_be_bytes());
        out
    };
    assert_eq!(take_out(&png(b"tEXt", b"exif:GPSLatitude\048/1")), Place::TakenOut(png(b"tEXt", b"exif:GPSLatitude\0    ")));
    assert_eq!(take_out(&png(b"zTXt", b"Raw profile type exif\0\0x")), Place::Unclear(None));
    assert_eq!(take_out(&png(b"iTXt", b"XML:com.adobe.xmp\0\x01\0\0\0x")), Place::Unclear(None));
    assert_eq!(take_out(&png(b"tEXt", b"Software\0gimp")), Place::NotNamed);
}

#[test]
fn a_photo_of_a_phone_in_a_box_loses_it_too() {
    let file = |exif: &[u8]| [&b"\0\0\0\x18ftypheic\0\0\0\0infe....Exif....mdat\0\0\0\x06Exif\0\0"[..], exif].concat();
    let (with, mut without) = (exif(false, true), exif(false, false));
    let gps = 8 + 2 + 3 * 12 + 4 + 6;
    without[gps..gps + 2].copy_from_slice(&with[gps..gps + 2]);
    assert_eq!(take_out(&file(&with)), Place::TakenOut(file(&without)));
    assert_eq!(take_out(b"\0\0\0\x18ftypavif\0\0\0\0infe....Exif....mdat\0\0\0\0"), Place::Unclear(None), "the list names a block that is not found");
    assert_eq!(take_out(&with), Place::TakenOut(without), "a TIFF");
}
