use std::io::Write;

use super::*;
use crate::{
    transform::{forward, inverse_guarded, records, Forward},
    Kind, Limits, Options, TransformId,
};

const JPEGS: [&[u8]; 4] = [
    include_bytes!("../../tests/fixtures/baseline.jpg"),
    include_bytes!("../../tests/fixtures/progressive.jpg"),
    include_bytes!("../../tests/fixtures/small.jpg"),
    include_bytes!("../../tests/fixtures/embedded.jpg"),
];

/// The first Lepton record of what the writer makes of `jpeg`: its size, the length of the JPEG and
/// Lepton's data.
fn record(jpeg: &[u8]) -> ([u8; 4], usize, Vec<u8>) {
    let options = Options {
        threads: 4,
        ..Options::idle()
    };
    let Forward::Applied(made) = forward(jpeg, Kind::Jpeg, &options) else {
        panic!("the transform applies");
    };
    let mut at = 0;
    while made.bytes[at] == records::TAG_LITERAL {
        at += 5 + u32::from_le_bytes(made.bytes[at + 1..at + 5].try_into().unwrap()) as usize;
    }
    assert_eq!(made.bytes[at], records::TAG_LEPTON);
    let number =
        |at: usize| u32::from_le_bytes(made.bytes[at..at + 4].try_into().unwrap()) as usize;
    let size = made.bytes[at + 5..at + 9].try_into().unwrap();
    let data = made.bytes[at + 13..][..number(at + 9)].to_vec();
    (size, number(at + 1), data)
}

fn unpacked(lepton: &[u8]) -> Vec<u8> {
    let len = u32::from_le_bytes(lepton[24..28].try_into().unwrap()) as usize;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(&lepton[28..28 + len])
        .read_to_end(&mut out)
        .unwrap();
    out
}

/// `lepton` with `header` for its packed header.
fn with_header(lepton: &[u8], header: &[u8]) -> Vec<u8> {
    let old = u32::from_le_bytes(lepton[24..28].try_into().unwrap()) as usize;
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    packed.write_all(header).unwrap();
    let packed = packed.finish().unwrap();
    let mut out = lepton[..24].to_vec();
    out.extend_from_slice(&u32::try_from(packed.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&packed);
    out.extend_from_slice(&lepton[28 + old..]);
    out
}

fn why(result: Result<Header, Error>) -> String {
    match result {
        Err(Error::Damaged(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

/// The parts of an unpacked header: up to "HH", its parts, what follows them.
fn around_the_parts(header: &[u8]) -> (&[u8], &[u8], &[u8]) {
    let at = 7 + u32::from_le_bytes(header[3..7].try_into().unwrap()) as usize;
    let hh = at + header[at..].windows(2).position(|w| w == b"HH").unwrap();
    let end = hh + 3 + PART * usize::from(header[hh + 2]);
    (&header[..hh], &header[hh..end], &header[end..])
}

#[test]
fn what_the_writer_makes_passes() {
    for jpeg in JPEGS {
        let (_, len, lepton) = record(jpeg);
        assert!(check(&lepton, len).is_ok());
        // The helper of these tests changes nothing by itself.
        let same = with_header(&lepton, &unpacked(&lepton));
        assert!(check(&same, len).is_ok());
    }
}

/// F-01: a header that does not say how the image is cut. Lepton takes the part before the first one
/// and panics (`thread_handoff[num_threads - 1]`), and in a shipped program that was the end.
#[test]
fn an_image_without_parts_is_refused_and_not_given_to_lepton() {
    let (size, len, lepton) = record(JPEGS[0]);
    let header = unpacked(&lepton);
    let (before, _, after) = around_the_parts(&header);
    let hostile = with_header(&lepton, &[before, after].concat());
    assert!(why(check(&hostile, len)).contains("no part"));

    let mut stream = vec![records::TAG_LEPTON];
    stream.extend_from_slice(&u32::try_from(len).unwrap().to_le_bytes());
    stream.extend_from_slice(&size);
    stream.extend_from_slice(&u32::try_from(hostile.len()).unwrap().to_le_bytes());
    stream.extend_from_slice(&hostile);
    stream.push(records::TAG_END);
    let read = inverse_guarded(
        TransformId::Jpeg,
        &stream,
        &mut Vec::new(),
        &Limits::default(),
        1,
        None,
    );
    assert!(matches!(read, Err(Error::Damaged(_))), "{read:?}");
}

/// Found by fuzzing: 916 bytes that made Lepton reserve and fill 4 GiB.
#[test]
fn a_length_that_is_not_there_reserves_nothing() {
    let (_, len, lepton) = record(JPEGS[0]);
    let header = unpacked(&lepton);
    let (before, parts, _) = around_the_parts(&header);
    for name in [b"GRB", b"FRS"] {
        let more = [
            before,
            parts,
            name,
            &0xFF00_0000u32.to_le_bytes(),
            &[0xFF, 0xD9],
        ]
        .concat();
        let hostile = with_header(&lepton, &more);
        assert!(why(check(&hostile, len)).contains("more bytes than it has"));
    }
    let mut first = header.clone();
    first[3..7].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(why(check(&with_header(&lepton, &first), len)).contains("more bytes than it has"));
}

/// Zeros pack a thousand to one: a few kilobytes of header must not become gigabytes.
#[test]
fn a_header_longer_than_its_image_explains_is_refused() {
    let (_, len, lepton) = record(JPEGS[0]);
    let header = unpacked(&lepton);
    let (before, parts, _) = around_the_parts(&header);
    let zeros = vec![0u8; len * 3 + 200_000];
    let long = u32::try_from(zeros.len()).unwrap().to_le_bytes();
    let hostile = with_header(&lepton, &[before, parts, b"GRB", &long, &zeros].concat());
    why(check(&hostile, len));
    // The same, cut so that the allowance ends exactly between two fields.
    let room = len * 3 + usize::try_from(SPARE).unwrap() - before.len() - parts.len() - 7;
    let long = u32::try_from(room).unwrap().to_le_bytes();
    let fields = [before, parts, b"GRB", &long, &zeros[..room], b"P0D\x01"].concat();
    assert!(why(check(&with_header(&lepton, &fields), len)).contains("longer than"));
}

#[test]
fn parts_out_of_order_and_unknown_fields_are_refused() {
    let (_, len, lepton) = record(JPEGS[0]);
    let header = unpacked(&lepton);
    let (before, _, after) = around_the_parts(&header);
    let part = |row: u16| [&row.to_le_bytes()[..], &[0u8; PART - 2]].concat();
    let cut = |rows: &[u16]| {
        let parts: Vec<u8> = rows.iter().flat_map(|row| part(*row)).collect();
        let count = [b'H', b'H', u8::try_from(rows.len()).unwrap()];
        with_header(&lepton, &[before, &count, &parts, after].concat())
    };
    assert!(check(&cut(&[0, 4, 9]), len).is_ok());
    assert!(why(check(&cut(&[0, 9, 4]), len)).contains("out of order"));
    assert!(why(check(&cut(&[0; 17]), len)).contains("more than there can be"));
    // Found by fuzzing: 255 bits of a byte (jpeg_write.rs:308 "shouldnt have a remainder after padding").
    let bits = |bits: u8| {
        let mut one = part(0);
        one[7] = bits;
        with_header(&lepton, &[before, &b"HH\x01"[..], &one, after].concat())
    };
    assert!(check(&bits(7), len).is_ok());
    assert!(why(check(&bits(8), len)).contains("outside of a byte"));
    let unknown = with_header(&lepton, &[&header[..], b"ABC"].concat());
    assert!(why(check(&unknown, len)).contains("nobody knows"));
}

#[test]
fn a_cut_stream_is_refused_at_every_length_of_its_header() {
    let (_, len, lepton) = record(JPEGS[2]);
    let packed = u32::from_le_bytes(lepton[24..28].try_into().unwrap()) as usize;
    for end in 0..FIXED + packed {
        why(check(&lepton[..end], len));
    }
}

/// The header of a JPEG that `check` reads: `segments` in front of a scan of ours.
fn with_jpeg_header(lepton: &[u8], jpeg_header: &[u8]) -> Vec<u8> {
    let header = unpacked(lepton);
    let (_, parts, after) = around_the_parts(&header);
    let len = u32::try_from(jpeg_header.len()).unwrap().to_le_bytes();
    with_header(
        lepton,
        &[&b"HDR"[..], &len, jpeg_header, parts, after].concat(),
    )
}

/// Found by fuzzing: a header that comes to its end before it comes to a scan. Lepton asks for the
/// height of the first channel of an image that has none and panics (truncate_components.rs:76).
#[test]
fn a_header_without_an_image_is_refused() {
    let (_, len, lepton) = record(JPEGS[0]);
    let comment = [0xFF, 0xFE, 0, 6, 0xFF, 0xDA, 0, 2];
    for jpeg_header in [&[][..], &[0xFF], &[0xFF, 0xD9], &comment, b"no segment"] {
        let hostile = with_jpeg_header(&lepton, jpeg_header);
        assert!(
            why(check(&hostile, len)).contains("no image"),
            "{jpeg_header:?}"
        );
    }
}

/// The review of F-01: Lepton writes the picture once for every scan, so scans are what is paid for.
#[test]
fn scans_are_counted_as_lepton_goes_through_them() {
    let (_, len, baseline) = record(JPEGS[0]);
    let one = check(&baseline, len).unwrap();
    assert_eq!(one.scans, 1);
    let (_, len, progressive) = record(JPEGS[1]);
    let many = check(&progressive, len).unwrap();
    assert!(many.scans > 5 && many.segments > many.scans, "{many:?}");

    let header = unpacked(&progressive);
    let jpeg_header = &header[7..7 + u32::from_le_bytes(header[3..7].try_into().unwrap()) as usize];
    let scan = [0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0, 0];
    let more = [jpeg_header, &scan.repeat(1000)].concat();
    let hostile = with_jpeg_header(&progressive, &more);
    // Behind an end nothing is read any more.
    let expected = if jpeg_header.ends_with(&[0xFF, 0xD9]) {
        0
    } else {
        1000
    };
    assert_eq!(check(&hostile, len).unwrap().scans, many.scans + expected);
}

/// Restart markers of a scan: our writer never makes the field, and a wrong one kept 306 MB.
#[test]
fn a_field_our_writer_never_makes_is_refused() {
    let (_, len, lepton) = record(JPEGS[0]);
    let more = [&unpacked(&lepton)[..], b"CRS\x01\0\0\0\x05\0\0\0"].concat();
    assert!(why(check(&with_header(&lepton, &more), len)).contains("nobody knows"));
}
