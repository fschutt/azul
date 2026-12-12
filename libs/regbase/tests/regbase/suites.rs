//! CRYPTO-37 and CRYPTO-40, the limits that follow the suites: a bounded blob holds what the largest
//! suite makes, and the number is tied to the sizes `azlin-crypto` gives. A suite that grows breaks
//! a test here and not a stored row.

use azlin_regbase::{SealedBlob, SignedBytes, SEALED_BLOB_MAX, SIGNED_BYTES_MAX};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::{SUITE_ROOT_1024, SUITE_STRONG_1024};
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::seal::{seal_to, sealed_len, sealed_overhead_max};
use azul_crypto::sig::{sigset_len, sigset_len_max};
use azul_crypto::Policy;

/// What a sealed blob holds besides the envelope: the signature set of a wrap, a few KiB of data and the
/// framing of the wrap (signer, context).
const DATA_ROOM: usize = 4096;
const FRAMING_ROOM: usize = 1024;

#[test]
fn crypto_37_the_sealed_blob_holds_the_wrap_of_the_largest_suite() {
    let largest =
        sealed_overhead_max() + DATA_ROOM + sigset_len(SUITE_ROOT_1024).unwrap() + FRAMING_ROOM;
    assert!(
        SEALED_BLOB_MAX.get() >= largest as u64,
        "{} < {largest}",
        SEALED_BLOB_MAX.get()
    );
    // and the limit is not looser than twice what is needed: a limit is a limit
    assert!(SEALED_BLOB_MAX.get() <= 2 * largest as u64);
    // the old limit of 512 bytes was below the envelope of suite 3 with no data at all
    assert_eq!(sealed_len(SUITE_STRONG_1024, 0).unwrap(), 1733);
    assert!(sealed_len(SUITE_STRONG_1024, 0).unwrap() > 512);
}

#[test]
fn crypto_37_the_signed_bytes_hold_a_root_signature_set_and_the_key_bundles() {
    let largest = sigset_len(SUITE_ROOT_1024).unwrap() + 4291 + DATA_ROOM;
    assert!(
        SIGNED_BYTES_MAX.get() >= largest as u64,
        "{} < {largest}",
        SIGNED_BYTES_MAX.get()
    );
    assert!(SIGNED_BYTES_MAX.get() <= 2 * largest as u64);
    // an ordinary set of suite 3 fits the old limit of 8 KiB and a root one never did
    assert_eq!(sigset_len(SUITE_ROOT_1024).unwrap(), 34_581);
    assert!(sigset_len_max() < 8 * 1024);
    assert!(sigset_len(SUITE_ROOT_1024).unwrap() > 8 * 1024);
}

#[test]
fn crypto_37_a_real_envelope_of_suite_3_is_a_sealed_blob() {
    let policy = Policy::strongest().at(1_800_000_000);
    let (public, _) = kem_keygen(SUITE_STRONG_1024, &mut SeqRng::counting(1, 1 << 16)).unwrap();
    let data = [7u8; 300];
    let envelope = seal_to(
        &policy,
        &public,
        b"ctx",
        &data,
        &mut SeqRng::counting(2, 1 << 16),
    )
    .unwrap();
    assert_eq!(
        envelope.len(),
        sealed_len(SUITE_STRONG_1024, data.len()).unwrap()
    );
    let blob = SealedBlob::new(envelope.clone()).unwrap();
    assert_eq!(blob.as_bytes(), envelope.as_slice());
    // a root signature set, as long as the suite makes it, is a signed structure
    let set = vec![9u8; sigset_len(SUITE_ROOT_1024).unwrap()];
    assert_eq!(SignedBytes::new(set.clone()).unwrap().len(), set.len());
}
