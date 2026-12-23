use super::*;

#[test]
fn a_photo_is_turned_the_way_its_file_says() {
    // 3 wide, 2 high: a b c / d e f
    let pixel = |name: u8| [name, 0, 0, 255];
    let rgba: Vec<u8> = b"abcdef".iter().flat_map(|&name| pixel(name)).collect();
    for (turn, width, shown) in [(1, 3, "abcdef"), (2, 3, "cbafed"), (3, 3, "fedcba"), (4, 3, "defabc"), (5, 2, "adbecf"), (6, 2, "daebfc"), (7, 2, "fcebda"), (8, 2, "cfbead")] {
        let (new_width, _, out) = turned(3, 2, rgba.clone(), turn);
        let names: String = out.chunks_exact(4).map(|p| char::from(p[0])).collect();
        assert_eq!((new_width, names.as_str()), (width, shown), "{turn}");
    }
}

#[test]
fn the_orientation_is_read_from_both_kinds_of_exif_and_never_outside_of_it() {
    let little = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0";
    let big = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0";
    assert_eq!((orientation(little), orientation(big)), (6, 8));
    assert_eq!(orientation(&[b"Exif\0\0".as_slice(), little].concat()), 6);
    for cut in 0..little.len() - 2 {
        assert_eq!(orientation(&little[..cut]), 1, "{cut}");
    }
    assert_eq!(orientation(b"II*\0\xff\xff\xff\xff"), 1);
}

#[test]
fn a_profile_is_known_by_what_it_says() {
    assert_eq!(profile(None), Profile::Srgb);
    assert_eq!(profile(Some(b"..desc sRGB IEC61966-2.1".to_vec())), Profile::Srgb);
    assert!(matches!(profile(Some(b"\0D\0i\0s\0p\0l\0a\0y\0 \0P\x003".to_vec())), Profile::DisplayP3(_)));
    assert!(matches!(profile(Some(b"Adobe RGB (1998)".to_vec())), Profile::Other(_)));
}
