//! A photo is upright once it is decoded, whichever way the phone was held.

use azul_core::resources::RawImageData;
use image::{codecs::jpeg::JpegEncoder, ExtendedColorType};

use super::decode::{decode_raw_image_from_any_bytes, ResultRawImageDecodeImageError};

/// A 32 x 16 JPEG, dark on the left and bright on the right, whose EXIF block names `orientation`
/// (`None`: a file without the block).
fn photo(orientation: Option<u8>) -> Vec<u8> {
    let rows: Vec<u8> = (0..32 * 16)
        .map(|i| if i % 32 < 16 { 0 } else { 255 })
        .collect();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode(&rows, 32, 16, ExtendedColorType::L8)
        .unwrap();
    let Some(orientation) = orientation else {
        return jpeg;
    };
    // One directory with one entry: tag 0x0112, SHORT, one value (little endian).
    let mut exif = b"Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
    exif.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
    let mut file = jpeg[..2].to_vec();
    file.extend_from_slice(&[0xff, 0xe1, 0, u8::try_from(exif.len() + 2).unwrap()]);
    file.extend_from_slice(&exif);
    file.extend_from_slice(&jpeg[2..]);
    file
}

/// The size, and whether the picture is bright at its left, right, top and bottom edge.
fn seen(file: &[u8]) -> ((usize, usize), [bool; 4]) {
    let raw = match decode_raw_image_from_any_bytes(file) {
        ResultRawImageDecodeImageError::Ok(raw) => raw,
        ResultRawImageDecodeImageError::Err(e) => panic!("{e}"),
    };
    let (w, h) = (raw.width, raw.height);
    let RawImageData::U8(bytes) = &raw.pixels else {
        panic!("eight bits a channel");
    };
    let channels = bytes.as_ref().len() / (w * h);
    let bright = |x: usize, y: usize| bytes.as_ref()[(y * w + x) * channels] > 127;
    (
        (w, h),
        [bright(1, h / 2), bright(w - 2, h / 2), bright(w / 2, 1), bright(w / 2, h - 2)],
    )
}

#[test]
fn a_photo_turns_the_way_its_exif_says() {
    for (orientation, size, (dark, bright)) in [
        (None, (32, 16), (0, 1)),
        (Some(1), (32, 16), (0, 1)),
        (Some(2), (32, 16), (1, 0)),
        (Some(3), (32, 16), (1, 0)),
        (Some(4), (32, 16), (0, 1)),
        // A phone held upright: the left of the sensor is the top of the picture.
        (Some(6), (16, 32), (2, 3)),
        (Some(8), (16, 32), (3, 2)),
    ] {
        let (found, edges) = seen(&photo(orientation));
        assert_eq!(found, size, "{orientation:?}");
        assert!(!edges[dark] && edges[bright], "{orientation:?}: {edges:?}");
    }
}

#[test]
fn a_broken_exif_block_turns_nothing_and_refuses_nothing() {
    for orientation in [0, 9, 255] {
        assert_eq!(seen(&photo(Some(orientation))).0, (32, 16), "{orientation}");
    }
    let mut cut = photo(Some(6));
    // The directory's offset points behind the block.
    cut[16] = 0xf0;
    assert_eq!(seen(&cut).0, (32, 16));
}
