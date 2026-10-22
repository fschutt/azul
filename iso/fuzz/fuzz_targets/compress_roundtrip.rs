#![no_main]
//! AzDrive's compression: decode(encode(x)) == x for any bytes and any options, including the
//! JPEG transform on whatever the input claims to be (the scan and Lepton parse untrusted files).
use arbitrary::Arbitrary;
use azlin_compress::{decode, encode, Budget, Limits, Options};
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
struct Case {
    /// 0: 1 KiB segments, 1: 4 KiB, else 1 MiB.
    segment: u8,
    unlimited_time: bool,
    transforms: bool,
    dictionaries: bool,
    /// Put a JPEG SOI marker in front, so the JPEG scan and Lepton see the input.
    as_jpeg: bool,
    extension: Option<u8>,
    body: Vec<u8>,
}

const EXTENSIONS: &[&str] = &["jpg", "pdf", "docx", "json", "csv", "txt", "rs", "mp4", "bin"];

fuzz_target!(|case: Case| {
    let mut input = Vec::with_capacity(case.body.len() + 3);
    if case.as_jpeg {
        input.extend_from_slice(&[0xFF, 0xD8, 0xFF]);
    }
    input.extend_from_slice(&case.body);
    let options = Options {
        segment_size: match case.segment {
            0 => 1024,
            1 => 4096,
            _ => 1 << 20,
        },
        transforms: case.transforms,
        dictionaries: case.dictionaries,
        threads: 1,
        extension: case
            .extension
            .map(|e| EXTENSIONS[usize::from(e) % EXTENSIONS.len()].to_string()),
        limits: Limits {
            codec_time: if case.unlimited_time { Budget::UNLIMITED } else { Budget::ZERO },
            transform_time: Budget::UNLIMITED,
            max_jpeg_pixels: 4_000_000,
            ..Limits::default()
        },
        ..Options::upload()
    };
    let encoded = encode(&input, &options).expect("encode never fails on bytes in memory");
    let decoded = decode(&encoded.bytes, &options).expect("what encode wrote decodes");
    assert_eq!(&decoded[..], &input[..]);
});
