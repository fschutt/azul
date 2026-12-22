//! What azlin-compress relies on: every deflate stream the analysis accepts is rebuilt exactly,
//! and damaged input on either side (the deflate stream a user's file holds, the corrections a
//! damaged container holds) is an error, never a panic, a hang or a large allocation.

use std::{
    io::Write,
    panic::{catch_unwind, AssertUnwindSafe},
};

use azlin_preflate::{
    preflate_whole_deflate_stream, recreate_whole_deflate_stream, recreate_whole_deflate_stream_within,
    ExitCode, PreflateConfig,
};

/// xorshift64*: seeded, so every run checks the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

fn deflate(data: &[u8], level: u32) -> Vec<u8> {
    let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::new(level));
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

/// Plain texts of the shapes deflate meets: prose, random bytes, runs, and a mix.
fn plains(rng: &mut Rng) -> Vec<Vec<u8>> {
    const WORDS: &[&str] = &["the", "file", "drive", "stored", "bytes", "and", "back", "again", "every", "one"];
    let mut prose = Vec::new();
    while prose.len() < 12_000 {
        prose.extend_from_slice(WORDS[rng.below(WORDS.len())].as_bytes());
        prose.push(if rng.below(9) == 0 { b'\n' } else { b' ' });
    }
    let mut mixed = rng.bytes(3000);
    mixed.extend(std::iter::repeat_n(7u8, 2000));
    mixed.extend_from_slice(&prose[..4000]);
    vec![prose, rng.bytes(6000), vec![0u8; 9000], mixed, b"x".to_vec()]
}

fn streams(rng: &mut Rng) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for plain in plains(rng) {
        for level in [0, 1, 6, 9] {
            out.push(deflate(&plain, level));
        }
    }
    out
}

fn config() -> PreflateConfig {
    PreflateConfig {
        verify_compression: true,
        ..PreflateConfig::default()
    }
}

#[test]
fn every_stream_the_analysis_accepts_is_rebuilt_exactly() {
    let mut rng = Rng(0x5EED_0001);
    for (i, stream) in streams(&mut rng).iter().enumerate() {
        let (chunk, plain) = preflate_whole_deflate_stream(stream, &config())
            .unwrap_or_else(|e| panic!("stream {i}: {e}"));
        assert_eq!(chunk.compressed_size, stream.len(), "stream {i}");
        let rebuilt = recreate_whole_deflate_stream(plain.text(), &chunk.corrections, stream.len())
            .unwrap_or_else(|e| panic!("stream {i}: {e}"));
        assert_eq!(rebuilt, *stream, "stream {i}");
        // The length is a hard cap: one byte less is an error.
        assert!(recreate_whole_deflate_stream(plain.text(), &chunk.corrections, stream.len() - 1).is_err());
    }
}

/// `bytes` damaged one of several ways.
fn mutate(rng: &mut Rng, bytes: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    match rng.below(6) {
        0 if !out.is_empty() => {
            let at = rng.below(out.len());
            out[at] ^= 1 << rng.below(8);
        }
        1 => out.truncate(rng.below(out.len() + 1)),
        2 => {
            let len = 1 + rng.below(64);
            out.extend(rng.bytes(len));
        }
        3 if !out.is_empty() => {
            let at = rng.below(out.len());
            let len = (1 + rng.below(16)).min(out.len() - at);
            out[at..at + len].copy_from_slice(&rng.bytes(len));
        }
        4 => {
            let len = rng.below(bytes.len() + 64);
            out = rng.bytes(len);
        }
        _ => {
            for _ in 0..1 + rng.below(4) {
                if !out.is_empty() {
                    let at = rng.below(out.len());
                    out[at] = rng.next() as u8;
                }
            }
        }
    }
    out
}

#[test]
fn damaged_corrections_are_an_error_never_a_panic() {
    let mut rng = Rng(0x5EED_0002);
    for (i, stream) in streams(&mut rng).iter().enumerate() {
        let (chunk, plain) = preflate_whole_deflate_stream(stream, &config()).unwrap();
        for case in 0..150 {
            let corrections = mutate(&mut rng, &chunk.corrections);
            let text = if case % 5 == 0 { mutate(&mut rng, plain.text()) } else { plain.text().to_vec() };
            let result = catch_unwind(AssertUnwindSafe(|| {
                recreate_whole_deflate_stream(&text, &corrections, stream.len())
            }));
            match result {
                Ok(Ok(rebuilt)) => assert!(rebuilt.len() <= stream.len(), "stream {i} case {case}"),
                Ok(Err(_)) => {}
                Err(_) => panic!("stream {i} case {case}: the rebuild panicked"),
            }
        }
    }
}

#[test]
fn damaged_deflate_data_is_an_error_never_a_panic_and_what_is_accepted_is_rebuilt() {
    let mut rng = Rng(0x5EED_0003);
    let mut inputs: Vec<Vec<u8>> = Vec::new();
    for stream in streams(&mut rng) {
        for _ in 0..40 {
            inputs.push(mutate(&mut rng, &stream));
        }
    }
    for _ in 0..200 {
        let len = rng.below(3000);
        inputs.push(rng.bytes(len));
    }
    for (i, input) in inputs.iter().enumerate() {
        let result = catch_unwind(AssertUnwindSafe(|| preflate_whole_deflate_stream(input, &config())));
        match result {
            Ok(Ok((chunk, plain))) => {
                let rebuilt = recreate_whole_deflate_stream(plain.text(), &chunk.corrections, chunk.compressed_size)
                    .unwrap_or_else(|e| panic!("input {i}: accepted but not rebuilt: {e}"));
                assert_eq!(rebuilt, input[..chunk.compressed_size], "input {i}");
            }
            Ok(Err(_)) => {}
            Err(_) => panic!("input {i}: the analysis panicked"),
        }
    }
}

/// The corrections begin with the predictor's parameters (48 bytes). Every value one of those
/// bytes can take - each bit flipped, and the boundary values of the ranges - is an error or a
/// rebuild that is checked, never a panic: a window of 0 bits, a chain of 0 hops, a hash shift
/// past 15 passed the parameter reading once and made the arithmetic of the matching overflow
/// (a panic in a build with overflow checks, a rebuild of garbage without).
#[test]
fn every_value_of_a_parameter_byte_is_an_error_or_a_checked_rebuild_never_a_panic() {
    let mut rng = Rng(0x5EED_0004);
    let all = streams(&mut rng);
    // The prose stream at a few levels: it has references, so the matching code runs.
    for stream in [&all[1], &all[2], &all[3]] {
        let (chunk, plain) = preflate_whole_deflate_stream(stream, &config()).unwrap();
        for at in 0..48usize.min(chunk.corrections.len()) {
            let mut values: Vec<u8> = (0..8)
                .map(|bit| chunk.corrections[at] ^ (1 << bit))
                .collect();
            values.extend([0u8, 1, 3, 8, 9, 15, 16, 17, 31, 32, 127, 128, 255]);
            for value in values {
                let mut corrections = chunk.corrections.clone();
                corrections[at] = value;
                let result = catch_unwind(AssertUnwindSafe(|| {
                    recreate_whole_deflate_stream(plain.text(), &corrections, stream.len())
                }));
                match result {
                    Ok(Ok(rebuilt)) => {
                        assert!(rebuilt.len() <= stream.len(), "byte {at} = {value}")
                    }
                    Ok(Err(_)) => {}
                    Err(_) => panic!("byte {at} = {value}: the rebuild panicked"),
                }
            }
        }
    }
}

/// Every stream rebuilds within the steps its analysis took, an allowance goes from one stream to
/// the next, and one that is too small is an error of its own.
#[test]
fn a_prediction_stops_at_its_allowance() {
    let mut rng = Rng(0x5EED_0004);
    let stream = deflate(&plains(&mut rng)[0], 9);
    let (chunk, plain) = preflate_whole_deflate_stream(&stream, &config()).unwrap();

    let mut steps = 1 << 40;
    let rebuild = |steps: &mut u64| {
        recreate_whole_deflate_stream_within(plain.text(), &chunk.corrections, stream.len(), steps)
    };
    assert_eq!(rebuild(&mut steps).unwrap(), stream);
    let taken = (1 << 40) - steps;
    assert!(taken > 1000, "a text at level 9 walks its chains: {taken} steps");

    let mut enough = taken;
    assert_eq!(rebuild(&mut enough).unwrap(), stream);
    assert_eq!(enough, 0);
    let mut short = taken - 1;
    let refused = rebuild(&mut short).unwrap_err();
    assert_eq!(refused.exit_code(), ExitCode::TooMuchWork);
    assert_eq!(short, 0, "nothing is left for the next stream");

    let little = PreflateConfig {
        max_steps: 100,
        ..config()
    };
    let refused = preflate_whole_deflate_stream(&stream, &little).err().unwrap();
    assert_eq!(refused.exit_code(), ExitCode::TooMuchWork);
}

/// Ten bits are an empty block, and a block took a hundred bytes of memory: a file of 64 MiB took
/// five gigabytes.
#[test]
fn a_stream_of_empty_blocks_is_refused() {
    // Four blocks (not the last, static codes, end of block at once) in five bytes.
    let mut bits = 0u64;
    for block in 0..4 {
        bits |= 0b010 << (block * 10);
    }
    let mut stream = bits.to_le_bytes()[..5].repeat(100_000);
    // An empty last block of static codes.
    stream.extend_from_slice(&[0b011, 0]);
    let refused = preflate_whole_deflate_stream(&stream, &config()).err().unwrap();
    assert_eq!(refused.exit_code(), ExitCode::OutOfMemory);
}
