use super::*;

/// About half a megabyte of text that packs well.
fn payload() -> Vec<u8> {
    (0..20_000u32)
        .flat_map(|n| format!("line {} of a program, number {}\n", n % 977, n % 13).into_bytes())
        .collect()
}

fn container(plain: &[u8]) -> Vec<u8> {
    let options = Options { segment_size: 1 << 16, transforms: false, ..Options::default() };
    azlin_compress::encode(plain, &options).unwrap().bytes.to_vec()
}

fn frames(plain: &[u8]) -> Vec<u8> {
    zstd::encode_all(plain, 3).unwrap()
}

fn decoded(encoding: Encoding, stored: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    decode_into(encoding, stored, &mut out)?;
    Ok(out)
}

#[test]
fn an_identity_stream_is_the_plain_bytes() {
    let plain = payload();
    assert_eq!(decoded(Encoding::Identity, &plain).unwrap(), plain);
}

#[test]
fn a_container_unpacks_to_the_plain_bytes_in_several_segments() {
    let plain = payload();
    let stored = container(&plain);
    assert!(stored.len() < plain.len() / 2, "{} of {}", stored.len(), plain.len());
    assert_eq!(decoded(Encoding::Azc1, &stored).unwrap(), plain);
}

#[test]
fn zstd_frames_unpack_to_the_plain_bytes() {
    let plain = payload();
    let stored = frames(&plain);
    assert!(stored.len() < plain.len() / 2);
    assert_eq!(decoded(Encoding::Zstd, &stored).unwrap(), plain);
}

#[test]
fn the_number_of_bytes_is_the_result() {
    let plain = payload();
    let mut out = Vec::new();
    let wrote = decode_into(Encoding::Zstd, &frames(&plain)[..], &mut out).unwrap();
    assert_eq!(wrote, plain.len() as u64);
}

#[test]
fn a_container_that_was_cut_off_is_refused() {
    let stored = container(&payload());
    for keep in [stored.len() - 1, stored.len() / 2, 40, 14, 5, 0] {
        let why = decoded(Encoding::Azc1, &stored[..keep]).unwrap_err();
        assert!(why.starts_with("azc1:"), "{keep}: {why}");
    }
}

#[test]
fn bytes_after_the_end_of_a_container_are_refused() {
    let mut stored = container(&payload());
    stored.push(0);
    let why = decoded(Encoding::Azc1, &stored).unwrap_err();
    assert!(why.starts_with("azc1:"), "{why}");
}

#[test]
fn a_damaged_segment_is_refused() {
    let mut stored = container(&payload());
    let middle = stored.len() / 2;
    stored[middle] ^= 0xFF;
    assert!(decoded(Encoding::Azc1, &stored).is_err());
}

#[test]
fn a_container_with_a_transform_is_not_taken_for_a_tool() {
    let mut stored = container(&payload());
    stored[AZC1_TRANSFORM] = 1;
    let why = decoded(Encoding::Azc1, &stored).unwrap_err();
    assert!(why.contains("transform"), "{why}");
}

#[test]
fn something_that_is_not_a_container_is_refused() {
    let why = decoded(Encoding::Azc1, b"hello world, this is plain text").unwrap_err();
    assert!(why.contains("not an AZC1 container"), "{why}");
    let why = decoded(Encoding::Azc1, b"AZC").unwrap_err();
    assert!(why.contains("shorter"), "{why}");
}

#[test]
fn zstd_frames_that_were_cut_off_are_refused() {
    let stored = frames(&payload());
    for keep in [stored.len() - 1, stored.len() / 2, 9] {
        let why = decoded(Encoding::Zstd, &stored[..keep]).unwrap_err();
        assert!(why.starts_with("zstd:"), "{keep}: {why}");
    }
}

#[test]
fn bytes_after_the_last_zstd_frame_are_refused() {
    let mut stored = frames(&payload());
    stored.extend_from_slice(b"this is not a frame");
    let why = decoded(Encoding::Zstd, &stored).unwrap_err();
    assert!(why.starts_with("zstd:"), "{why}");
}

#[test]
fn bytes_that_are_not_zstd_are_refused() {
    let why = decoded(Encoding::Zstd, b"hello world, this is plain text").unwrap_err();
    assert!(why.starts_with("zstd:"), "{why}");
}

#[test]
fn a_stream_that_unpacks_to_more_than_the_cap_stops_at_it() {
    let plain = payload();
    for (encoding, stored) in [
        (Encoding::Identity, plain.clone()),
        (Encoding::Azc1, container(&plain)),
        (Encoding::Zstd, frames(&plain)),
    ] {
        let mut out = Vec::new();
        let result = decode_capped(encoding, &stored[..], &mut out, 1000);
        assert!(result.is_err(), "{}", encoding.name());
        assert!(out.len() <= 1000, "{}: {} bytes came out", encoding.name(), out.len());
    }
}

#[test]
fn an_unknown_encoding_is_refused_by_name() {
    let why = Encoding::parse("lz4").unwrap_err();
    assert!(why.contains("lz4") && why.contains("identity, azc1, zstd"), "{why}");
    let long = format!("x\n{}", "y".repeat(500));
    assert!(Encoding::parse(&long).unwrap_err().len() < 200);
}

#[test]
fn a_row_without_an_encoding_is_identity() {
    assert_eq!(Encoding::parse(""), Ok(Encoding::Identity));
    assert_eq!(Encoding::parse("identity"), Ok(Encoding::Identity));
    assert_eq!(Encoding::parse("azc1"), Ok(Encoding::Azc1));
    assert_eq!(Encoding::parse("zstd"), Ok(Encoding::Zstd));
}

#[test]
fn the_chunks_of_a_packed_blob_are_keyed_with_their_encoding() {
    let digest = "sha384:ab";
    assert_eq!(Encoding::Identity.chunk_key(digest), "sha384:ab");
    assert_eq!(Encoding::Zstd.chunk_key(digest), "zstd:sha384:ab");
    assert_eq!(Encoding::Azc1.chunk_key(digest), "azc1:sha384:ab");
}

#[test]
fn the_tee_writes_to_both() {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    let mut both = Tee(&mut a, &mut b);
    both.write_all(b"hello ").unwrap();
    both.write_all(b"world").unwrap();
    both.flush().unwrap();
    assert_eq!((a.as_slice(), b.as_slice()), (&b"hello world"[..], &b"hello world"[..]));
}
