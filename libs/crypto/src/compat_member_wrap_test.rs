//! The member wrap of file version 1. The two known answers were made on 2026-12-09 by the
//! program that wrote the format (`MemberWrap::seal` of `azlin-storage` before it moved to suite 3),
//! from secrets and drive keys that count up from a fixed byte. They are test keys, thrown away
//! and used nowhere. The opener has to read them for as long as a bucket holds a version 1 file.

use super::*;
use crate::rng::testing::SeqRng;

/// 32 bytes counting up from `from`.
fn counting(from: u8) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = from.wrapping_add(i as u8);
    }
    out
}

fn unhex<const N: usize>(text: &str) -> [u8; N] {
    assert_eq!(text.len(), N * 2, "{text}");
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap();
    }
    out
}

/// One file of the old program.
struct Golden {
    drive: &'static str,
    member: &'static str,
    secret_from: u8,
    key_from: u8,
    public: &'static str,
    drive_key_id: &'static str,
    ephemeral: &'static str,
    nonce: &'static str,
    sealed: &'static str,
}

const ONE: Golden = Golden {
    drive: "drive-golden-1",
    member: "8767fb297986819be5e0246d1e429b07",
    secret_from: 0x20,
    key_from: 0x40,
    public: "358072d6365880d1aeea329adf9121383851ed21a28e3b75e965d0d2cd166254",
    drive_key_id: "7e61dc619afae7573a8f5950ba1e6842",
    ephemeral: "c05e88c6943baf8e7409b032eb7e5eb23c37bc3a5364f1c0f598dd877c151564",
    nonce: "fed3d29af4ccb6357b34d913daa1d1dcaed6b9246d4f7bce",
    sealed: "cc284c6b7bf2791f9d776246b5c69b0edc24573c413cba9e36b41e15a10c8ba023e1e45e030d1e1d706898f19557c634",
};

const TWO: Golden = Golden {
    drive: "drive-golden-2",
    member: "laptop-1",
    secret_from: 0x60,
    key_from: 0x80,
    public: "675dd574ed7789310b3d2e7681f3790b466c773b1521fecf36577958371ea52f",
    drive_key_id: "10367fa54cde94bacdcc7221a860b842",
    ephemeral: "df54140b5e6f4e7885419b69611ec250c324a3c1d27fa598600bc1f77c8e256e",
    nonce: "6457c31563add1442fe62f6e212d8e086624430b8c9d36a5",
    sealed: "29fa19cb8c0f60533ec240aebd58f9bd576eddd1f40f2dbcd6a1cd65141e2990b8cc12d4d57b397f0e2b95722a030a38",
};

impl Golden {
    fn secret(&self) -> [u8; 32] {
        counting(self.secret_from)
    }

    fn id(&self) -> [u8; 16] {
        unhex(self.drive_key_id)
    }

    fn wrap(&self) -> AzlinMemberWrapV1 {
        AzlinMemberWrapV1 { ephemeral: unhex(self.ephemeral), nonce: unhex(self.nonce), sealed: unhex(self.sealed) }
    }
}

fn binding<'a>(drive: &'a str, member: &'a str, id: &'a [u8; 16]) -> AzlinMemberWrapV1Binding<'a> {
    AzlinMemberWrapV1Binding { drive, member, drive_key_id: id }
}

#[test]
fn the_old_programs_files_open_to_the_drive_keys_they_were_made_from() {
    for golden in [&ONE, &TWO] {
        let id = golden.id();
        let key = open_azlin_member_wrap_v1(&golden.secret(), &binding(golden.drive, golden.member, &id), &golden.wrap()).unwrap();
        assert_eq!(*key, counting(golden.key_from), "{}", golden.drive);
    }
}

#[test]
fn the_old_programs_member_public_is_the_x25519_public_of_its_secret() {
    for golden in [&ONE, &TWO] {
        assert_eq!(x25519_public_of(&golden.secret()), unhex::<32>(golden.public), "{}", golden.drive);
    }
}

#[test]
fn a_golden_file_opens_for_nothing_but_the_secret_drive_member_and_key_id_it_was_made_for() {
    let id = ONE.id();
    let good = binding(ONE.drive, ONE.member, &id);
    let wrap = ONE.wrap();
    assert!(open_azlin_member_wrap_v1(&ONE.secret(), &good, &wrap).is_ok());
    assert_eq!(open_azlin_member_wrap_v1(&TWO.secret(), &good, &wrap).unwrap_err(), CryptoError::AuthFailed);
    assert_eq!(
        open_azlin_member_wrap_v1(&ONE.secret(), &binding("another-drive", ONE.member, &id), &wrap).unwrap_err(),
        CryptoError::AuthFailed
    );
    assert_eq!(
        open_azlin_member_wrap_v1(&ONE.secret(), &binding(ONE.drive, "laptop-1", &id), &wrap).unwrap_err(),
        CryptoError::AuthFailed
    );
    let other_id = TWO.id();
    assert_eq!(
        open_azlin_member_wrap_v1(&ONE.secret(), &binding(ONE.drive, ONE.member, &other_id), &wrap).unwrap_err(),
        CryptoError::AuthFailed
    );
}

#[test]
fn an_altered_golden_file_is_refused_in_every_field() {
    let id = ONE.id();
    let good = binding(ONE.drive, ONE.member, &id);
    let mut flipped = ONE.wrap();
    flipped.sealed[0] ^= 1;
    assert_eq!(open_azlin_member_wrap_v1(&ONE.secret(), &good, &flipped).unwrap_err(), CryptoError::AuthFailed);
    let mut flipped = ONE.wrap();
    flipped.nonce[0] ^= 1;
    assert_eq!(open_azlin_member_wrap_v1(&ONE.secret(), &good, &flipped).unwrap_err(), CryptoError::AuthFailed);
    let mut flipped = ONE.wrap();
    flipped.ephemeral[0] ^= 1;
    assert_eq!(open_azlin_member_wrap_v1(&ONE.secret(), &good, &flipped).unwrap_err(), CryptoError::AuthFailed);
}

#[test]
fn an_ephemeral_key_of_low_order_is_refused_before_anything_is_derived() {
    let id = ONE.id();
    let mut wrap = ONE.wrap();
    wrap.ephemeral = [0u8; 32];
    assert_eq!(
        open_azlin_member_wrap_v1(&ONE.secret(), &binding(ONE.drive, ONE.member, &id), &wrap).unwrap_err(),
        CryptoError::BadKey("x25519-non-contributory")
    );
}

#[test]
fn the_legacy_sealer_makes_what_the_opener_reads_and_a_fixed_stream_makes_a_fixed_file() {
    let secret = counting(0x10);
    let public = x25519_public_of(&secret);
    let key = counting(0x30);
    let id = [7u8; 16];
    let bound = binding("drive-x", "member-x", &id);
    let a = legacy_seal_azlin_member_wrap_v1(&public, &bound, &key, &mut SeqRng::counting(9, 56)).unwrap();
    let b = legacy_seal_azlin_member_wrap_v1(&public, &bound, &key, &mut SeqRng::counting(9, 56)).unwrap();
    assert_eq!(a, b, "the same stream, the same file");
    let c = legacy_seal_azlin_member_wrap_v1(&public, &bound, &key, &mut SeqRng::counting(10, 56)).unwrap();
    assert_ne!(a.ephemeral, c.ephemeral);
    assert_ne!(a.sealed, c.sealed);
    assert_eq!(*open_azlin_member_wrap_v1(&secret, &bound, &a).unwrap(), key);
    // The ephemeral secret is the first 32 bytes of the stream, the nonce the next 24.
    assert_eq!(a.ephemeral, x25519_public_of(&counting(9)));
    assert_eq!(a.nonce.to_vec(), (41u8..65).collect::<Vec<u8>>());
}

#[test]
fn the_legacy_sealer_refuses_a_low_order_key_and_a_stream_that_runs_dry() {
    let id = [7u8; 16];
    let bound = binding("drive-x", "member-x", &id);
    let key = counting(0x30);
    assert_eq!(
        legacy_seal_azlin_member_wrap_v1(&[0u8; 32], &bound, &key, &mut SeqRng::counting(9, 56)).unwrap_err(),
        CryptoError::BadKey("x25519-non-contributory")
    );
    let public = x25519_public_of(&counting(0x10));
    assert_eq!(legacy_seal_azlin_member_wrap_v1(&public, &bound, &key, &mut SeqRng::counting(9, 55)).unwrap_err(), CryptoError::Rng);
}
