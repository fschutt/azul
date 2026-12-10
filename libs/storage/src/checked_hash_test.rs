//! The BLAKE3 hashes of the checked uploads: the name in hex, a whole file read in pieces and the
//! reader that hashes as it goes. The bytes are those the BLAKE3 crate gave before the hash role of
//! `azlin-crypto` took over. The names of lock files, scratch folders and upload records are cut
//! from this hex, so a change of it would orphan what is on disk.

use std::fs;

use super::*;
use crate::testing::TempDir;

/// The BLAKE3 test vector for the empty input (the reference implementation's `test_vectors.json`).
const EMPTY: &str = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";

fn check_of(bytes: &[u8]) -> FileCheck {
    FileCheck { size: bytes.len() as u64, modified_ns: 0, blake3: blake3_hex(bytes), dev: 0, ino: 0 }
}

#[test]
fn the_name_is_the_blake3_of_the_bytes_as_64_lower_case_digits() {
    assert_eq!(blake3_hex(b""), EMPTY);
    let name = blake3_hex(b"a key text");
    assert_eq!(name.len(), 64);
    assert!(name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
    assert_eq!(name, crate::meta::hex(&blake3_256(b"a key text")));
    assert_ne!(name, blake3_hex(b"a key texu"));
}

#[test]
fn a_check_names_the_bytes_it_was_made_of_and_no_others() {
    let check = check_of(b"what the scan found");
    assert!(check.names(b"what the scan found"));
    assert!(!check.names(b"what the scan found "));
    assert!(!check.names(b""));
    assert!(check_of(b"").names(b""));
    assert_eq!(check_of(b"").blake3, EMPTY);
}

#[test]
fn a_file_is_hashed_in_pieces_to_the_name_of_its_bytes() {
    let dir = TempDir::create();
    // Over two reads of the 256 KiB buffer, and not a multiple of it.
    let data: Vec<u8> = (0..600_001u32).map(|i| (i % 251) as u8).collect();
    let path = dir.0.join("big.bin");
    fs::write(&path, &data).unwrap();
    assert_eq!(hash_file(File::open(&path).unwrap()).unwrap(), blake3_hex(&data));
    let empty = dir.0.join("empty.bin");
    fs::write(&empty, b"").unwrap();
    assert_eq!(hash_file(File::open(&empty).unwrap()).unwrap(), EMPTY);
}

#[test]
fn the_reader_passes_the_named_bytes_through_and_says_nothing() {
    let named = b"the bytes a scan named".to_vec();
    let mut reader = HashCheck::new(&named[..], &blake3_hex(&named));
    let mut out = Vec::new();
    reader.read_to_end(&mut out).unwrap();
    assert_eq!(out, named);
    assert!(!reader.changed());
    assert_eq!(reader.bytes_read(), named.len() as u64);
    // Asked again at the end it is still the end.
    assert_eq!(reader.read(&mut [0u8; 4]).unwrap(), 0);
}

#[test]
fn the_reader_fails_at_the_end_for_bytes_that_are_not_the_named_ones() {
    let named = b"the bytes a scan named";
    let mut reader = HashCheck::new(&b"the bytes a scan changed"[..], &blake3_hex(named));
    let mut out = Vec::new();
    let error = reader.read_to_end(&mut out).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(reader.changed());
    // Said again, it fails again: the upload never completes from a reader that has failed.
    assert!(reader.read(&mut [0u8; 4]).is_err());
}
