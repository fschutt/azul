use super::*;

/// A frame header that names `width` by `height`.
fn frame(marker: u8, width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xff, marker, 0, 17, 8];
    out.extend(height.to_be_bytes());
    out.extend(width.to_be_bytes());
    out.extend([3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    out
}

/// A JPEG header out of `segments`, up to the start of the picture data.
fn jpeg(segments: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2];
    out.extend(segments.concat());
    out.extend([0xff, 0xda, 0, 2, 0]);
    out
}

#[test]
fn a_few_bytes_that_unpack_to_gigabytes_are_not_decoded() {
    let bomb = jpeg(&[frame(0xc0, 65_500, 65_500)]);
    assert_eq!(
        jpeg_size(&bomb, 720),
        JpegSize::TooLarge {
            width: 65_500,
            height: 65_500
        }
    );
    // the progressive kind too, and a picture one line too tall
    assert_eq!(
        jpeg_size(&jpeg(&[frame(0xc2, 65_500, 8)]), 720),
        JpegSize::TooLarge {
            width: 65_500,
            height: 8
        }
    );
    assert_eq!(
        jpeg_size(&jpeg(&[frame(0xc0, 1280, 721)]), 720),
        JpegSize::TooLarge {
            width: 1280,
            height: 721
        }
    );
}

#[test]
fn the_pictures_of_every_rendition_fit_upright_and_on_their_side() {
    for rendition in [90_u16, 180, 360, 720] {
        let width = u16::try_from(routes::rendition_width(rendition)).expect("a small number");
        for (w, h) in [(width, rendition), (rendition, width), (2, 2)] {
            assert_eq!(
                jpeg_size(&jpeg(&[frame(0xc0, w, h)]), rendition),
                JpegSize::Fits,
                "{w} x {h} at {rendition}"
            );
        }
    }
}

#[test]
fn what_this_app_sends_fits() {
    for rendition in [90_u16, 180, 360, 720] {
        let frame = crate::pattern_frame(1, routes::rendition_width(rendition), u32::from(rendition));
        let sent = crate::frame_image(frame).encode_jpeg(crate::JPEG_QUALITY).into_result().expect("a JPEG");
        assert_eq!(jpeg_size(sent.as_slice(), rendition), JpegSize::Fits, "{rendition}");
    }
}

#[test]
fn a_header_that_does_not_say_one_size_is_not_decoded() {
    let small = frame(0xc0, 160, 90);
    for (what, bytes) in [
        ("nothing", Vec::new()),
        ("a PNG", b"\x89PNG\r\n\x1a\n".to_vec()),
        ("no frame header", jpeg(&[])),
        ("two frame headers", jpeg(&[small.clone(), frame(0xc2, 65_500, 65_500)])),
        ("no lines", jpeg(&[frame(0xc0, 160, 0)])),
        ("bytes between two segments", jpeg(&[small.clone(), vec![0]])),
        ("a segment of length 0", jpeg(&[vec![0xff, 0xe1, 0, 0], small.clone()])),
        ("cut off", jpeg(&[small])[..14].to_vec()),
    ] {
        assert_eq!(jpeg_size(&bytes, 720), JpegSize::Unreadable, "{what}");
    }
}
