#![no_main]
//! AzDrive's compression: decode(encode(x)) == x for any bytes and any options, through every
//! transform: the input is the fuzzer's bytes as they are, behind a JPEG marker, or wrapped in a
//! real gzip file, PNG image, ZIP member or PDF stream (deflated, so the deflate analysis, the
//! JPEG scan and Lepton all parse what the fuzzer chose).
use std::io::Write;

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
    /// 0: as it is, 1: behind a JPEG SOI marker, 2: gzip, 3: PNG, 4: ZIP member, 5: PDF stream.
    shape: u8,
    level: u8,
    extension: Option<u8>,
    body: Vec<u8>,
}

const EXTENSIONS: &[&str] = &["jpg", "pdf", "docx", "json", "csv", "txt", "rs", "mp4", "bin", "png", "gz"];

fn deflated(data: &[u8], level: u8, zlib: bool) -> Vec<u8> {
    let level = flate2::Compression::new(u32::from(level % 10));
    if zlib {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), level);
        e.write_all(data).unwrap();
        e.finish().unwrap()
    } else {
        let mut e = flate2::write::DeflateEncoder::new(Vec::new(), level);
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc = crc32fast::Hasher::new();
    crc.update(kind);
    crc.update(data);
    out.extend_from_slice(&crc.finalize().to_be_bytes());
}

fn input(case: &Case) -> Vec<u8> {
    let body = &case.body;
    match case.shape % 6 {
        1 => [&[0xFF, 0xD8, 0xFF][..], body].concat(),
        2 => {
            let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(u32::from(case.level % 10)));
            e.write_all(body).unwrap();
            e.finish().unwrap()
        }
        3 => {
            let mut out = b"\x89PNG\r\n\x1A\n".to_vec();
            chunk(&mut out, b"IHDR", &[0, 0, 0, 16, 0, 0, 0, 16, 8, 2, 0, 0, 0]);
            for part in deflated(body, case.level, true).chunks(1 + usize::from(case.level) * 97) {
                chunk(&mut out, b"IDAT", part);
            }
            chunk(&mut out, b"IEND", b"");
            out
        }
        4 => {
            let packed = deflated(body, case.level, false);
            let mut out = b"PK\x03\x04\x14\x00\x00\x00\x08\x00\x00\x00\x00\x00".to_vec();
            out.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&[5, 0, 0, 0]);
            out.extend_from_slice(b"a.xml");
            out.extend_from_slice(&packed);
            out.extend_from_slice(b"PK\x05\x06\x00\x00\x00\x00\x01\x00\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00");
            out
        }
        5 => [
            &b"%PDF-1.7\n1 0 obj\n<< /Filter /FlateDecode >>\nstream\n"[..],
            &deflated(body, case.level, true),
            b"\nendstream\nendobj\n%%EOF\n",
        ]
        .concat(),
        _ => body.clone(),
    }
}

fuzz_target!(|case: Case| {
    let input = input(&case);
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
