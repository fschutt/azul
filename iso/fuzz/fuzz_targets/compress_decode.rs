#![no_main]
//! AzDrive's compression container: any bytes decode to an error or to a file, never a panic, and
//! never past the caps (a decompression bomb stops at max_decoded_len).
use azlin_compress::{decode, Limits, Options};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let options = Options {
        threads: 1,
        limits: Limits {
            max_decoded_len: 16 << 20,
            max_jpeg_pixels: 4_000_000,
            ..Limits::default()
        },
        ..Options::upload()
    };
    if let Ok(out) = decode(data, &options) {
        assert!(out.len() as u64 <= options.limits.max_decoded_len);
    }
    // The segment layer alone, as AZL1 calls it: the first byte is the codec.
    if let Some((&codec, rest)) = data.split_first() {
        let expected = rest.len().saturating_mul(4).min(1 << 20);
        let _ = azlin_compress::segment::decode_segment(codec, rest, expected);
    }
});
