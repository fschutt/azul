//! Files of a stranger, read by a program that is built as it ships (`cargo test` unwinds, a shipped
//! program aborts). CI runs it: `scripts/ci/contain_abort.sh`.
//!
//! ```text
//! cargo run --release -p azlin-compress --example hostile_file         # "damaged", "contained", ends with 0
//! cargo run --release -p azlin-compress --example hostile_file -- raw  # Lepton without the wall: is aborted
//! ```
//!
//! The file is a Lepton record whose JPEG header is empty: Lepton asks for the height of the first colour
//! channel of an image that has none (lepton_jpeg 0.5.8, truncate_components.rs; found by fuzzing).
//! The reader refuses it before Lepton sees it. To see that the wall holds a real panic of the real
//! decoder, the same bytes go straight to Lepton as well.

use std::{
    io::{Cursor, Write},
    process::ExitCode,
};

use azlin_compress::{transform, Error, Limits, TransformId};
use azlin_contain::{Fault, Parts};

const JPEG_LEN: [u8; 4] = 1000u32.to_le_bytes();

fn lepton() -> std::io::Result<Vec<u8>> {
    let mut header = b"HDR\0\0\0\0".to_vec();
    header.extend_from_slice(b"HH\x01");
    header.extend_from_slice(&[0u8; 16]);
    let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(&header)?;
    let packed = packed.finish()?;

    let mut lepton = vec![0xCF, 0x84, 1, b'Z', 1, 0, 0, 0];
    lepton.extend_from_slice(&[0u8; 12]);
    lepton.extend_from_slice(&JPEG_LEN);
    lepton.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    lepton.extend_from_slice(&packed);
    lepton.extend_from_slice(b"CMP");
    Ok(lepton)
}

/// The record of `lepton` as a file's stream holds it.
fn stream(lepton: &[u8]) -> Vec<u8> {
    let mut stream = vec![0x01];
    stream.extend_from_slice(&JPEG_LEN);
    stream.extend_from_slice(&[16, 0, 16, 0]);
    stream.extend_from_slice(&(lepton.len() as u32).to_le_bytes());
    stream.extend_from_slice(lepton);
    stream.push(0xFF);
    stream
}

/// What Lepton says to these bytes, when it says anything.
fn decode(lepton: &[u8]) -> String {
    let features = lepton_jpeg::EnabledFeatures::compat_lepton_vector_read();
    let pool = lepton_jpeg::SingleThreadPool::default();
    let mut out = Vec::new();
    let decoded = lepton_jpeg::decode_lepton(&mut Cursor::new(lepton), &mut out, &features, &pool);
    format!("{:?}", decoded.is_ok())
}

fn main() -> ExitCode {
    let Ok(lepton) = lepton() else {
        return ExitCode::from(2);
    };
    if std::env::args().nth(1).as_deref() == Some("raw") {
        eprintln!(
            "Lepton did not end the program, this file proves nothing: {}",
            decode(&lepton)
        );
        return ExitCode::SUCCESS;
    }
    let (mut out, limits) = (Vec::new(), Limits::default());
    let file = stream(&lepton);
    match transform::inverse_guarded(TransformId::Jpeg, &file, &mut out, &limits, 1, None) {
        Err(Error::Damaged(why)) => println!("damaged: {why}"),
        other => {
            eprintln!("not a damaged file: {other:?}");
            return ExitCode::FAILURE;
        }
    }
    for _ in 0..3 {
        let lepton = lepton.clone();
        match azlin_contain::run(move |_: &Parts<()>| decode(&lepton), |()| true) {
            Err(Fault::Panicked(place)) => println!("contained: {place}"),
            other => {
                eprintln!("no panic of Lepton was contained: {other:?}");
                return ExitCode::FAILURE;
            }
        }
    }
    println!("still here");
    ExitCode::SUCCESS
}
