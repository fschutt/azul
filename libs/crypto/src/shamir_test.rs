//! Shamir over GF(256): the field's known answers (FIPS-197), the known splits of `azlin-storage`
//! and `azlin-keys` byte for byte (all three copies give the same shares), the properties, the wire
//! form and the limits.

use super::*;
use crate::error::RngError;
use crate::rng::testing::SeqRng;
use crate::vectors::{decode_hex, encode_hex};

/// The coefficients of the known splits of `azlin-storage`: bytes from `start`, each the last times
/// 5 plus 1 (mod 256).
struct Counter(u8);

impl Rng for Counter {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for byte in out.iter_mut() {
            *byte = self.0;
            self.0 = self.0.wrapping_mul(5).wrapping_add(1);
        }
        Ok(())
    }
}

/// A deterministic source for the property tests (SplitMix64).
struct Source(u64);

impl Source {
    fn draw(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.draw() % n
    }
}

impl Rng for Source {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        for byte in out.iter_mut() {
            *byte = self.draw().to_le_bytes()[0];
        }
        Ok(())
    }
}

/// A source that fails: no share may exist then.
struct Broken;

impl Rng for Broken {
    fn fill(&mut self, _out: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

fn ys(shares: &[Share]) -> Vec<String> {
    shares.iter().map(|s| encode_hex(&s.y)).collect()
}

fn share(x: u8, y: &[u8]) -> Share {
    Share { x, y: Zeroizing::new(y.to_vec()) }
}

fn hex(text: &str) -> Vec<u8> {
    decode_hex(text).unwrap()
}

#[test]
fn the_field_is_the_aes_field_of_fips_197() {
    // FIPS-197 section 4.2: {57} x {83} = {c1}; section 4.2.1: {57} x {13} = {fe} and the xtime
    // steps {57} x {02}, {04}, {08}, {10}.
    assert_eq!(gf_mul(0x57, 0x83), 0xC1);
    assert_eq!(gf_mul(0x57, 0x13), 0xFE);
    assert_eq!([0x02, 0x04, 0x08, 0x10].map(|b| gf_mul(0x57, b)), [0xAE, 0x47, 0x8E, 0x07]);
    // The products of the vectors of azlin-keys.
    assert_eq!(gf_mul(0x00, 0x91), 0x00);
    assert_eq!(gf_mul(0x01, 0xC3), 0xC3);
    assert_eq!(gf_mul(0xFF, 0xFF), 0x13);
    assert_eq!(gf_mul(0x80, 0x02), 0x1B);
    assert_eq!(gf_mul(0x53, 0xCA), 0x01);
    // The inverse the S-box starts from: {53}^-1 = {ca}.
    assert_eq!(gf_inv(0x53), 0xCA);
    for a in 1..=255u8 {
        assert_eq!(gf_mul(a, gf_inv(a)), 1, "a times its inverse, a = {a}");
        assert_eq!(gf_mul(a, 1), a);
        assert_eq!(gf_mul(a, 0), 0);
    }
    assert_eq!(gf_inv(0), 0);
    assert_eq!(gf_inv(1), 1);
}

#[test]
fn a_one_byte_split_is_the_line_through_the_secret() {
    // f(x) = 01 + 57 x: f(1) = 56, f(2) = 01 + ae = af, f(3) = 01 + (ae + 57) = f8.
    let shares = split(&[0x01], 2, 3, &mut SeqRng::new(&[0x57])).unwrap();
    let points: Vec<(u8, String)> = shares.iter().map(|s| (s.x, encode_hex(&s.y))).collect();
    assert_eq!(points, [(1, "56".to_string()), (2, "af".to_string()), (3, "f8".to_string())]);
}

#[test]
fn the_known_splits_of_azul_storage_come_out_byte_for_byte() {
    // azlin-storage `tests/shamir.rs`: "Azlin", 2 of 3, coefficients counter(7).
    let shares = split(b"Azlin", 2, 3, &mut Counter(7)).unwrap();
    assert_eq!(ys(&shares), ["465ed9e3dd", "4f321d6613", "4816a8eca0"]);
    for pair in [[0, 1], [0, 2], [1, 2]] {
        let picked: Vec<Share> = pair.iter().map(|&i| shares[i].duplicate()).collect();
        assert_eq!(combine(&picked).unwrap().as_slice(), b"Azlin", "shares {pair:?}");
    }
    // The bytes 0 to 15, 3 of 5, coefficients counter(200): the shares at x = 1 and x = 5 are the
    // answers azlin-storage pins, and the others are the ones azlin-keys pins.
    let secret: Vec<u8> = (0..16).collect();
    let shares = split(&secret, 3, 5, &mut Counter(200)).unwrap();
    assert_eq!(
        ys(&shares),
        [
            "2148933a051c970e2900fb12cd343f46",
            "02371e409bee8a02311f2dde8570542a",
            "237e8f799af71b0b1016dcc744496563",
            "1fcbae416381e7518d35110b45cb5aaf",
            "3e823f7862987658ac3ce01284f26be6",
        ]
    );
    let picked = [shares[0].duplicate(), shares[2].duplicate(), shares[4].duplicate()];
    assert_eq!(combine(&picked).unwrap().as_slice(), &secret[..]);
    assert_eq!(combine(&shares[1..4]).unwrap().as_slice(), &secret[..]);
}

#[test]
fn the_known_splits_of_azlin_keys_come_out_byte_for_byte() {
    // azlin-keys `tests/vectors/shamir_kat.json`.
    let line = split(&[1u8; 16], 2, 3, &mut SeqRng::new(&[0x57; 16])).unwrap();
    assert_eq!(ys(&line), ["56".repeat(16), "af".repeat(16), "f8".repeat(16)]);

    let pat = split(&hex("303132333435363738393a3b3c3d3e3f"), 2, 3, &mut SeqRng::counting(0x80, 16)).unwrap();
    assert_eq!(ys(&pat), ["b0".repeat(16), "2b282d2e27242122333035363f3c393a".to_string(), "aba9afada3a1a7a5bbb9bfbdb3b1b7b5".to_string()]);

    let code = split(&hex("101112131415161718191a1b1c1d1e1f"), 2, 3, &mut SeqRng::counting(0x80, 16)).unwrap();
    assert_eq!(ys(&code), ["90".repeat(16), "0b080d0e07040102131015161f1c191a".to_string(), "8b898f8d838187859b999f9d93919795".to_string()]);

    let pat5 = split(&hex("a0a1a2a3a4a5a6a7a8a9aaabacadaeaf"), 3, 5, &mut SeqRng::counting(0, 32)).unwrap();
    assert_eq!(
        ys(&pat5),
        [
            "a1a0a3a2a5a4a7a6a9a8abaaadacafae",
            "a4a9beb3909d8a87ccc1d6dbf8f5e2ef",
            "a5a8bfb2919c8b86cdc0d7daf9f4e3ee",
            "b099e2cb143d466fe3cab198476e153c",
            "b198e3ca153c476ee2cbb099466f143d",
        ]
    );
}

#[test]
fn the_edge_splits_of_azlin_keys_hold() {
    // 2 of 255: the first, a middle, and the last two shares.
    let shares = split(&hex("4445464748494a4b4c4d4e4f50515253"), 2, 255, &mut SeqRng::counting(0xc0, 16)).unwrap();
    assert_eq!(shares.len(), 255);
    let at = |x: u8| encode_hex(&shares.iter().find(|s| s.x == x).unwrap().y);
    assert_eq!(at(1), "848484848c8c8c8c848484849c9c9c9c");
    assert_eq!(at(128), "93128a0ba928b031f776ee6fdd5cc445");
    assert_eq!(at(254), "5ea1bb448778629de71802fd2ed1cb34");
    assert_eq!(at(255), "9e60798743bda45a2fd1c836e21c05fb");

    // 255 of 255 with zero coefficients: every share is the secret, and all of them give it back.
    let secret = hex("000102030405060708090a0b0c0d0e0f");
    let zero = vec![0u8; 16 * 254];
    let all = split(&secret, 255, 255, &mut SeqRng::new(&zero)).unwrap();
    assert!(all.iter().all(|s| s.y.as_slice() == &secret[..]));
    assert_eq!(combine(&all).unwrap().as_slice(), &secret[..]);
}

#[test]
fn every_subset_of_the_threshold_gives_the_secret_and_every_smaller_one_does_not() {
    let secret: Vec<u8> = (100..132).collect();
    let (threshold, count) = (3u8, 5u8);
    let shares = split(&secret, threshold, count, &mut Source(7)).unwrap();
    for mask in 1u32..(1 << count) {
        let picked: Vec<Share> = (0..count).filter(|i| ((mask >> i) & 1) == 1).map(|i| shares[usize::from(i)].duplicate()).collect();
        let joined = combine(&picked).unwrap();
        if picked.len() >= usize::from(threshold) {
            assert_eq!(joined.as_slice(), &secret[..], "subset {mask:05b}");
        } else {
            assert_ne!(joined.as_slice(), &secret[..], "subset {mask:05b}");
        }
    }
}

#[test]
fn any_threshold_of_shares_gives_the_secret_back_in_any_order() {
    let mut source = Source(20_261_210);
    for _ in 0..100 {
        let threshold = 2 + u8::try_from(source.below(4)).unwrap();
        let count = threshold + u8::try_from(source.below(4)).unwrap();
        let len = 1 + usize::try_from(source.below(40)).unwrap();
        let mut secret = vec![0u8; len];
        source.fill(&mut secret).unwrap();
        let shares = split(&secret, threshold, count, &mut source).unwrap();
        assert_eq!(shares.len(), usize::from(count));
        assert!(shares.iter().all(|s| s.y.len() == len));
        let mut order: Vec<usize> = (0..shares.len()).collect();
        for i in (1..order.len()).rev() {
            order.swap(i, usize::try_from(source.below(i as u64 + 1)).unwrap());
        }
        let take = usize::from(threshold) + usize::try_from(source.below(u64::from(count - threshold) + 1)).unwrap();
        let picked: Vec<Share> = order[..take].iter().map(|&i| shares[i].duplicate()).collect();
        assert_eq!(combine(&picked).unwrap().as_slice(), &secret[..], "{threshold} of {count}");
    }
}

#[test]
fn one_share_of_a_two_of_n_split_is_uniform_whatever_the_secret() {
    // For each secret byte and each x, the share's byte runs through all 256 values as the
    // coefficient does: one share alone fits every secret equally.
    for secret in [0x00u8, 0x01, 0x5A, 0xFF] {
        for x in [1u8, 2, 3, 200] {
            let mut seen = [false; 256];
            for coefficient in 0..=255u8 {
                let shares = split(&[secret], 2, x.max(3), &mut SeqRng::new(&[coefficient])).unwrap();
                let at_x = shares.iter().find(|s| s.x == x).unwrap();
                seen[usize::from(at_x.y[0])] = true;
            }
            assert!(seen.iter().all(|&s| s), "secret {secret:#04x}, x = {x}");
        }
    }
}

#[test]
fn two_splits_of_one_secret_differ_and_each_gives_it_back() {
    let mut source = Source(11);
    let a = split(b"the same secret", 2, 3, &mut source).unwrap();
    let b = split(b"the same secret", 2, 3, &mut source).unwrap();
    assert_ne!(a[0], b[0]);
    assert_eq!(combine(&b[1..]).unwrap().as_slice(), b"the same secret");
    assert_eq!(combine(&a[..2]).unwrap().as_slice(), b"the same secret");
    // Shares of two different splits do not join to the secret.
    let mixed = [a[0].duplicate(), b[1].duplicate()];
    assert_ne!(combine(&mixed).unwrap().as_slice(), b"the same secret");
}

#[test]
fn a_split_that_cannot_work_names_the_field() {
    let rng = &mut Source(1);
    let err = |threshold, count| split(b"k", threshold, count, &mut Source(1)).unwrap_err();
    assert_eq!(err(1, 3), CryptoError::CostOutOfRange { what: "shamir-threshold", value: 1, min: 2, max: 3 });
    assert_eq!(err(0, 3), CryptoError::CostOutOfRange { what: "shamir-threshold", value: 0, min: 2, max: 3 });
    assert_eq!(err(4, 3), CryptoError::CostOutOfRange { what: "shamir-threshold", value: 4, min: 2, max: 3 });
    assert_eq!(err(2, 1), CryptoError::CostOutOfRange { what: "shamir-count", value: 1, min: 2, max: 255 });
    assert_eq!(err(2, 0), CryptoError::CostOutOfRange { what: "shamir-count", value: 0, min: 2, max: 255 });
    assert_eq!(split(b"k", 2, MAX_SHARES, rng).unwrap().len(), 255);
    assert_eq!(split(b"k", 255, 255, rng).unwrap().len(), 255);
}

#[test]
fn the_secret_is_capped_and_never_empty() {
    let mut source = Source(2);
    assert_eq!(split(b"", 2, 3, &mut source).err(), Some(CryptoError::Malformed("shamir-secret-empty")));
    let longest = vec![7u8; MAX_SECRET_BYTES];
    let shares = split(&longest, 2, 3, &mut source).unwrap();
    assert_eq!(combine(&shares[1..]).unwrap().as_slice(), &longest[..]);
    let too_long = vec![7u8; MAX_SECRET_BYTES + 1];
    assert_eq!(
        split(&too_long, 2, 3, &mut source).err(),
        Some(CryptoError::TooLarge { what: "shamir-secret", len: MAX_SECRET_BYTES + 1, max: MAX_SECRET_BYTES })
    );
}

#[test]
fn a_failing_random_source_makes_no_share() {
    assert_eq!(split(b"secret", 2, 3, &mut Broken).err(), Some(CryptoError::Rng));
}

#[test]
fn shares_that_cannot_be_joined_are_refused_with_the_reason() {
    assert_eq!(combine(&[]).err(), Some(CryptoError::Malformed("shamir-no-share")));
    assert_eq!(combine(&[share(0, b"a"), share(1, b"b")]).err(), Some(CryptoError::Malformed("shamir-share-index")));
    assert_eq!(combine(&[share(1, b"a"), share(1, b"a")]).err(), Some(CryptoError::Malformed("shamir-share-repeated")));
    assert_eq!(combine(&[share(1, b"a"), share(2, b"bb")]).err(), Some(CryptoError::Malformed("shamir-share-length")));
    assert_eq!(combine(&[share(1, b""), share(2, b"")]).err(), Some(CryptoError::Malformed("shamir-share-length")));
    let long = vec![0u8; MAX_SECRET_BYTES + 1];
    assert_eq!(
        combine(&[share(1, &long), share(2, &long)]).err(),
        Some(CryptoError::TooLarge { what: "shamir-share", len: MAX_SECRET_BYTES + 1, max: MAX_SECRET_BYTES })
    );
    // More shares than there are indices.
    let many: Vec<Share> = (0..256).map(|i| share(u8::try_from(i % 255 + 1).unwrap(), b"a")).collect();
    assert_eq!(combine(&many).err(), Some(CryptoError::TooLarge { what: "shamir-shares", len: 256, max: 255 }));
}

#[test]
fn a_share_has_a_wire_form_and_never_prints_its_bytes() {
    let one = share(2, b"secret");
    assert_eq!(format!("{one:?}"), "Share(x = 2, 6 bytes)");
    let bytes = one.to_bytes();
    assert_eq!(bytes.as_slice(), b"\x02secret");
    assert_eq!(Share::from_bytes(&bytes).unwrap(), one);
    assert_eq!(one.duplicate(), one);
    assert_ne!(one, share(3, b"secret"));
    assert_ne!(one, share(2, b"secreT"));
}

#[test]
fn a_wire_form_that_is_no_share_is_refused() {
    assert_eq!(Share::from_bytes(b"").err(), Some(CryptoError::Malformed("shamir-share-length")));
    assert_eq!(Share::from_bytes(b"\x05").err(), Some(CryptoError::Malformed("shamir-share-length")));
    assert_eq!(Share::from_bytes(b"\x00abc").err(), Some(CryptoError::Malformed("shamir-share-index")));
    let long = vec![1u8; MAX_SECRET_BYTES + 2];
    assert_eq!(
        Share::from_bytes(&long).err(),
        Some(CryptoError::TooLarge { what: "shamir-share", len: MAX_SECRET_BYTES + 2, max: MAX_SECRET_BYTES + 1 })
    );
    let longest = vec![1u8; MAX_SECRET_BYTES + 1];
    assert!(Share::from_bytes(&longest).is_ok());
}
