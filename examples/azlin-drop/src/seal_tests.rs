//! Sealing and opening: the round trip, the exact size, and every way a drop is refused.

use crate::{
    entropy::{OsEntropy, Seeded},
    error::DropError,
    header::HEADER_LEN,
    keys::DropSecret,
    seal::{open, peek_header, seal, MAX_PLAINTEXT, OVERHEAD},
    suite::SUITE_HYBRID_1024,
};

const ACCEPT: [u16; 1] = [SUITE_HYBRID_1024];
const CTX: &[u8] = b"drop:0123456789abcdef0123456789abcdef";

fn pair(seed: &[u8]) -> (DropSecret, crate::keys::DropPublic) {
    DropSecret::generate(&mut Seeded::new(seed)).unwrap()
}

#[test]
fn a_message_opens_to_itself() {
    let (secret, public) = pair(b"seal-1");
    for plain in [
        &b""[..],
        b"x",
        b"Subject: hello\r\n\r\nbody",
        &vec![7u8; 300_000][..],
    ] {
        let sealed = seal(&public, CTX, plain, &mut OsEntropy).unwrap();
        assert_eq!(
            open(&secret, &ACCEPT, CTX, &sealed).unwrap().as_slice(),
            plain,
            "length {}",
            plain.len()
        );
    }
}

#[test]
fn the_overhead_is_exact_and_the_header_names_the_suite_and_the_key() {
    let (_, public) = pair(b"seal-2");
    let sealed = seal(&public, CTX, b"twelve bytes", &mut OsEntropy).unwrap();
    assert_eq!(sealed.len(), OVERHEAD + 12);
    assert_eq!(OVERHEAD, 24 + 32 + 1568 + 24 + 4 + 16);
    let header = peek_header(&sealed).unwrap();
    assert_eq!(header.suite, SUITE_HYBRID_1024);
    assert_eq!(header.key_id, public.key_id());
    assert_eq!(&sealed[..HEADER_LEN][..4], b"AZX\x01");
}

#[test]
fn two_seals_of_one_message_differ_and_one_seed_gives_one_file() {
    let (_, public) = pair(b"seal-3");
    let a = seal(&public, CTX, b"same", &mut OsEntropy).unwrap();
    let b = seal(&public, CTX, b"same", &mut OsEntropy).unwrap();
    assert_ne!(a, b);
    let c = seal(&public, CTX, b"same", &mut Seeded::new(b"fixed")).unwrap();
    let d = seal(&public, CTX, b"same", &mut Seeded::new(b"fixed")).unwrap();
    assert_eq!(c, d);
}

#[test]
fn the_draws_are_32_32_and_24_bytes() {
    let (_, public) = pair(b"seal-4");
    // 88 bytes are enough, 87 are not: the order and the count are part of the format.
    assert!(seal(&public, CTX, b"m", &mut Seeded::failing_after(b"e", 88)).is_ok());
    assert_eq!(
        seal(&public, CTX, b"m", &mut Seeded::failing_after(b"e", 87)).err(),
        Some(DropError::Entropy)
    );
    assert_eq!(
        seal(&public, CTX, b"m", &mut Seeded::failing_after(b"e", 0)).err(),
        Some(DropError::Entropy)
    );
}

#[test]
fn another_key_another_context_or_another_list_refuses() {
    let (secret, public) = pair(b"seal-5");
    let (other, _) = pair(b"seal-6");
    let sealed = seal(&public, CTX, b"secret mail", &mut OsEntropy).unwrap();
    assert_eq!(
        open(&other, &ACCEPT, CTX, &sealed).err(),
        Some(DropError::WrongKey)
    );
    assert_eq!(
        open(&secret, &ACCEPT, b"drop:other", &sealed).err(),
        Some(DropError::Auth)
    );
    assert_eq!(
        open(&secret, &[], CTX, &sealed).err(),
        Some(DropError::Refused(SUITE_HYBRID_1024))
    );
    assert_eq!(
        open(&secret, &[1, 2, 3, 4], CTX, &sealed).err(),
        Some(DropError::Refused(SUITE_HYBRID_1024))
    );
}

#[test]
fn an_unknown_suite_is_named_and_never_guessed() {
    let (secret, public) = pair(b"seal-7");
    let mut sealed = seal(&public, CTX, b"m", &mut OsEntropy).unwrap();
    sealed[5] = 0;
    sealed[6] = 9;
    assert_eq!(
        open(&secret, &[9, 5], CTX, &sealed).err(),
        Some(DropError::UnknownSuite(9))
    );
    assert_eq!(DropError::UnknownSuite(9).code(), "drop-suite-unknown:9");
    // The old AZD1 magic is not an AZX file.
    let mut old = sealed.clone();
    old[..4].copy_from_slice(b"AZD1");
    assert_eq!(
        open(&secret, &ACCEPT, CTX, &old).err(),
        Some(DropError::BadMagic)
    );
}

#[test]
fn every_region_of_the_file_is_authenticated() {
    let (secret, public) = pair(b"seal-8");
    let sealed = seal(&public, CTX, b"do not change me", &mut OsEntropy).unwrap();
    let last = sealed.len() - 1;
    // The header's key id, the ephemeral key, the ML-KEM ciphertext, the nonce, the length, the
    // ciphertext and the tag.
    for at in [
        8,
        24,
        24 + 31,
        56,
        56 + 1567,
        56 + 1568,
        56 + 1568 + 23,
        56 + 1568 + 24 + 3,
        56 + 1568 + 28,
        last - 16,
        last,
    ] {
        let mut bad = sealed.clone();
        bad[at] ^= 1;
        assert!(open(&secret, &ACCEPT, CTX, &bad).is_err(), "byte {at}");
    }
    assert!(open(&secret, &ACCEPT, CTX, &sealed).is_ok());
}

#[test]
fn a_file_cut_at_any_length_is_an_error_and_never_a_panic() {
    let (secret, public) = pair(b"seal-9");
    let sealed = seal(&public, CTX, b"some text", &mut OsEntropy).unwrap();
    for len in (0..sealed.len()).step_by(37).chain([
        sealed.len() - 1,
        HEADER_LEN,
        HEADER_LEN + 1,
        HEADER_LEN + 32,
        HEADER_LEN + 32 + 1568,
    ]) {
        assert!(
            open(&secret, &ACCEPT, CTX, &sealed[..len]).is_err(),
            "length {len}"
        );
    }
    let mut longer = sealed.clone();
    longer.push(0);
    assert!(open(&secret, &ACCEPT, CTX, &longer).is_err());
}

#[test]
fn a_plaintext_over_the_cap_is_refused_before_a_random_byte_is_drawn() {
    let (_, public) = pair(b"seal-10");
    let big = vec![0u8; MAX_PLAINTEXT + 1];
    let mut ent = Seeded::failing_after(b"e", 0);
    assert_eq!(
        seal(&public, CTX, &big, &mut ent).err(),
        Some(DropError::TooLarge { max: MAX_PLAINTEXT })
    );
}

#[test]
fn a_public_key_of_low_order_is_refused() {
    // An all-zero X25519 half gives an all-zero shared secret.
    let (_, good) = pair(b"seal-11");
    let mut bundle = good.bundle().to_vec();
    bundle[..32].copy_from_slice(&[0u8; 32]);
    let weak = crate::keys::DropPublic::from_bundle(SUITE_HYBRID_1024, &bundle).unwrap();
    assert_eq!(
        seal(&weak, CTX, b"m", &mut OsEntropy).err(),
        Some(DropError::NonContributory)
    );
}

#[test]
fn a_file_over_the_sealed_cap_is_refused_before_it_is_read() {
    let (secret, _) = pair(b"seal-12");
    let big = vec![0u8; crate::seal::MAX_SEALED + 1];
    assert_eq!(
        open(&secret, &ACCEPT, CTX, &big).err(),
        Some(DropError::TooLarge {
            max: crate::seal::MAX_SEALED
        })
    );
}
