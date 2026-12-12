use super::*;

#[test]
fn sha384_has_the_published_test_vectors() {
    assert_eq!(
        hash_bytes(HashAlg::Sha384, b"abc").hex,
        "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
    );
    assert_eq!(
        hash_bytes(HashAlg::Sha384, b"").hex,
        "38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b"
    );
}

#[test]
fn sha256_still_has_its_published_test_vector() {
    assert_eq!(hash_bytes(HashAlg::Sha256, b"abc").hex, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn a_file_has_the_digest_of_its_bytes() {
    let dir = crate::testdir::TestDir::new("digest-file");
    let path = dir.path().join("f.bin");
    let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &data).unwrap();
    for alg in [HashAlg::Sha256, HashAlg::Sha384] {
        assert_eq!(hash_file(alg, &path).unwrap(), hash_bytes(alg, &data));
    }
}

#[test]
fn the_default_is_the_strong_one_and_the_numbers_are_the_registry_numbers() {
    assert_eq!(HashAlg::DEFAULT, HashAlg::Sha384);
    assert_eq!(HashAlg::Sha256.id(), 32);
    assert_eq!(HashAlg::Sha384.id(), 33);
    for alg in [HashAlg::Sha256, HashAlg::Sha384] {
        assert_eq!(HashAlg::from_id(alg.id()), Some(alg));
        assert_eq!(hash_bytes(alg, b"x").hex.len(), alg.hex_len());
    }
}

#[test]
fn a_digest_reads_back_what_it_wrote() {
    let d = hash_bytes(HashAlg::Sha384, b"hello");
    let line = d.to_string();
    assert!(line.starts_with("33:"));
    assert_eq!(Digest::parse(&line), Ok(d));
}

#[test]
fn a_malformed_or_unknown_line_is_an_error_not_a_guess() {
    assert_eq!(Digest::parse("nothing"), Err(DigestError::Shape));
    assert_eq!(Digest::parse("x:abc"), Err(DigestError::Shape));
    assert_eq!(Digest::parse("99:00"), Err(DigestError::UnknownAlg(99)));
    assert_eq!(Digest::parse("33:abcd"), Err(DigestError::Hex));
    let upper = format!("33:{}", "A".repeat(96));
    assert_eq!(Digest::parse(&upper), Err(DigestError::Hex));
    assert_eq!(DigestError::UnknownAlg(1).key(), "ai-digest-unknown-algorithm");
    assert_eq!(DigestError::Hex.key(), "ai-digest-malformed");
}
