//! The key pair: made from the random source, rebuilt from its bytes, named by its key id.

use crate::{
    entropy::Seeded,
    error::DropError,
    keys::{DropPublic, DropSecret},
    suite::{BUNDLE_LEN, SECRET_LEN, SUITE_HYBRID_1024},
};

#[test]
fn a_new_pair_has_the_sizes_of_suite_5() {
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"keys-1")).unwrap();
    assert_eq!(secret.expose().len(), SECRET_LEN);
    assert_eq!(SECRET_LEN, 96);
    assert_eq!(public.bundle().len(), BUNDLE_LEN);
    assert_eq!(BUNDLE_LEN, 1600);
    assert_eq!(public.suite(), SUITE_HYBRID_1024);
    assert_eq!(public.key_id_hex().len(), 32);
}

#[test]
fn the_secret_gives_back_its_public_half_and_the_same_seed_the_same_pair() {
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"keys-2")).unwrap();
    assert_eq!(secret.public().unwrap(), public);
    let (_, again) = DropSecret::generate(&mut Seeded::new(b"keys-2")).unwrap();
    assert_eq!(again, public);
    let (_, other) = DropSecret::generate(&mut Seeded::new(b"keys-3")).unwrap();
    assert_ne!(other.key_id(), public.key_id());
    let rebuilt = DropSecret::from_bytes(SUITE_HYBRID_1024, secret.expose()).unwrap();
    assert_eq!(rebuilt.public().unwrap(), public);
}

#[test]
fn a_public_key_of_the_wrong_size_or_suite_is_refused() {
    let (_, public) = DropSecret::generate(&mut Seeded::new(b"keys-4")).unwrap();
    assert_eq!(
        DropPublic::from_bundle(SUITE_HYBRID_1024, &public.bundle()[1..]),
        Err(DropError::BadPublicKey)
    );
    assert_eq!(
        DropPublic::from_bundle(SUITE_HYBRID_1024, &[]),
        Err(DropError::BadPublicKey)
    );
    assert_eq!(
        DropPublic::from_bundle(3, public.bundle()),
        Err(DropError::UnknownSuite(3))
    );
    assert_eq!(
        DropPublic::from_bundle(1, public.bundle()),
        Err(DropError::UnknownSuite(1))
    );
}

#[test]
fn a_non_canonical_ml_kem_key_is_refused() {
    let mut bundle = vec![0xffu8; BUNDLE_LEN];
    bundle[..32].copy_from_slice(&[9u8; 32]);
    assert_eq!(
        DropPublic::from_bundle(SUITE_HYBRID_1024, &bundle),
        Err(DropError::BadPublicKey)
    );
}

#[test]
fn a_secret_of_the_wrong_size_is_refused_and_never_printed() {
    assert_eq!(
        DropSecret::from_bytes(SUITE_HYBRID_1024, &[0u8; 95]).err(),
        Some(DropError::BadSecretKey)
    );
    assert_eq!(
        DropSecret::from_bytes(9, &[0u8; 96]).err(),
        Some(DropError::UnknownSuite(9))
    );
    let (secret, _) = DropSecret::generate(&mut Seeded::new(b"keys-5")).unwrap();
    assert_eq!(format!("{secret:?}"), "DropSecret(***)");
}

#[test]
fn a_failing_random_source_makes_no_key() {
    let mut ent = Seeded::failing_after(b"keys-6", 10);
    assert_eq!(
        DropSecret::generate(&mut ent).err(),
        Some(DropError::Entropy)
    );
}

#[test]
fn the_key_id_depends_on_the_suite_and_the_bundle() {
    let (_, public) = DropSecret::generate(&mut Seeded::new(b"keys-7")).unwrap();
    let id = crate::suite::key_id(SUITE_HYBRID_1024, public.bundle());
    assert_eq!(id, public.key_id());
    assert_ne!(crate::suite::key_id(6, public.bundle()), id);
}
