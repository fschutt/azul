#![no_main]
//! azlin-preflate's rebuild with damaged corrections: an error or a stream of at most the given
//! length, never a panic, a hang or a large allocation. The input is a plain text and the
//! corrections of a real stream, both mutated, so the fuzzer starts near valid data.
use std::io::Write;

use arbitrary::Arbitrary;
use azlin_preflate::{preflate_whole_deflate_stream, recreate_whole_deflate_stream, PreflateConfig};
use libfuzzer_sys::fuzz_target;

#[derive(Arbitrary, Debug)]
struct Case {
    plain: Vec<u8>,
    level: u8,
    /// Bytes XORed into the corrections from `at` on.
    at: u16,
    damage: Vec<u8>,
    cut: Option<u16>,
}

fuzz_target!(|case: Case| {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(u32::from(case.level % 10)));
    encoder.write_all(&case.plain).unwrap();
    let stream = encoder.finish().unwrap();
    let Ok((chunk, plain)) = preflate_whole_deflate_stream(&stream, &PreflateConfig::default()) else {
        return;
    };
    let mut corrections = chunk.corrections.clone();
    for (i, byte) in case.damage.iter().enumerate() {
        if let Some(c) = corrections.get_mut(usize::from(case.at) + i) {
            *c ^= byte;
        }
    }
    if let Some(cut) = case.cut {
        corrections.truncate(usize::from(cut));
    }
    if let Ok(rebuilt) = recreate_whole_deflate_stream(plain.text(), &corrections, stream.len()) {
        assert!(rebuilt.len() <= stream.len());
        if corrections == chunk.corrections {
            assert_eq!(rebuilt, stream);
        }
    }
});
