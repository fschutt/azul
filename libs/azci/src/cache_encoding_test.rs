use super::*;

fn text(len: usize) -> Vec<u8> {
    "the part of a file that a compile made, with names and paths and symbols\n".bytes().cycle().take(len).collect()
}

/// Bytes that no encoder shortens: a counter through a mixing function.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

#[test]
fn a_part_that_shrinks_is_stored_as_zstd_and_decodes_to_the_same_bytes() {
    let plain = text(PART_BYTES);
    let part = encode(&plain, LEVEL).unwrap();
    assert_eq!(part.encoding, ZSTD);
    assert_eq!(part.plain, plain.len());
    assert!(part.bytes.len() < plain.len() / 10, "{} of {}", part.bytes.len(), plain.len());
    assert_eq!(decode(part.encoding, &part.bytes, part.plain).unwrap(), plain);
    // every level reads the same way
    for level in [1, 3, LEVEL, 19] {
        let part = encode(&plain, level).unwrap();
        assert_eq!(decode(part.encoding, &part.bytes, part.plain).unwrap(), plain, "level {level}");
    }
}

#[test]
fn a_part_that_does_not_shrink_and_an_empty_one_are_stored_as_they_are() {
    let plain = noise(5000);
    let part = encode(&plain, LEVEL).unwrap();
    assert_eq!((part.encoding, part.bytes.len()), (IDENTITY, 5000));
    assert_eq!(decode(IDENTITY, &part.bytes, 5000).unwrap(), plain);
    let empty = encode(&[], LEVEL).unwrap();
    assert_eq!((empty.encoding, empty.plain, empty.bytes.len()), (IDENTITY, 0, 0));
    assert_eq!(decode(IDENTITY, &[], 0).unwrap(), Vec::<u8>::new());
}

#[test]
fn a_part_longer_than_a_part_is_never_made_and_never_read() {
    assert!(encode(&text(PART_BYTES + 1), LEVEL).unwrap_err().contains("at most"));
    let line = decode(ZSTD, &[1, 2, 3], PART_BYTES + 1).unwrap_err();
    assert!(line.contains("at most"), "{line}");
}

#[test]
fn a_small_frame_that_decodes_to_far_more_than_it_says_is_refused_with_one_line_and_never_allocates_that_much() {
    // 64 MiB of zeros are a frame of a few KiB
    let bomb = zstd::bulk::compress(&vec![0u8; 64 << 20], 3).unwrap();
    assert!(bomb.len() < 16 * 1024, "{}", bomb.len());
    let line = decode(ZSTD, &bomb, 100).unwrap_err();
    println!("{line}");
    assert!(!line.contains('\n'));
    assert!(line.contains("says it holds 100 bytes") && line.contains("holds more"), "{line}");
    // the same frame under the largest size a part may have is refused too
    let line = decode(ZSTD, &bomb, PART_BYTES).unwrap_err();
    assert!(line.contains(&format!("says it holds {PART_BYTES} bytes")), "{line}");
}

#[test]
fn a_part_that_says_another_size_than_it_has_is_refused() {
    let part = encode(&text(1000), LEVEL).unwrap();
    assert_eq!(part.encoding, ZSTD);
    // fewer bytes than the part says
    let line = decode(ZSTD, &part.bytes, 1500).unwrap_err();
    assert!(line.contains("says it holds 1500 bytes") && line.contains("holds 1000"), "{line}");
    // more bytes than the part says
    assert!(decode(ZSTD, &part.bytes, 999).unwrap_err().contains("says it holds 999 bytes"));
    assert!(decode(IDENTITY, &[1, 2, 3], 4).unwrap_err().contains("says it holds 4 bytes and has 3"));
    assert!(decode(IDENTITY, &[1, 2, 3], 2).unwrap_err().contains("says it holds 2 bytes and has 3"));
}

#[test]
fn bytes_that_are_no_frame_and_an_encoding_nobody_reads_are_refused() {
    let line = decode(ZSTD, b"this is not a zstd frame", 24).unwrap_err();
    assert!(line.contains("not a frame") || line.contains("holds more"), "{line}");
    let line = decode("brotli", &[1], 1).unwrap_err();
    assert!(line.contains("\"brotli\"") && line.contains("identity, zstd"), "{line}");
    assert!(decode("", &[1], 1).is_err());
}

#[test]
fn the_size_of_each_part_of_a_file_follows_from_its_size() {
    let size = 2 * PART_BYTES as u64 + 10;
    assert_eq!([0, 1, 2, 3].map(|seq| plain_of(size, seq)), [PART_BYTES, PART_BYTES, 10, 0]);
    assert_eq!(plain_of(0, 0), 0);
    assert_eq!(plain_of(PART_BYTES as u64, 0), PART_BYTES);
    assert_eq!(plain_of(PART_BYTES as u64, 1), 0);
}
