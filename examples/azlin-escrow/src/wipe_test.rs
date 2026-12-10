//! The wipe report: in-place zeroing, what is counted, and that the secrets are zero afterwards.

use super::*;
use crate::custody::Custody;
use crate::shares::split_seed;
use crate::testkit::{seed_of, TestRng};
use azul_crypto::kem::kem_keygen;
use azul_crypto::registry::SUITE_STRONG_1024;

#[test]
fn bytes_are_zeroed_in_place_and_the_length_is_kept() {
    let mut buffer = vec![7u8; 33];
    let mut report = WipeReport::new();
    report.wipe_bytes("member-key", &mut buffer);
    assert_eq!(buffer.len(), 33);
    assert!(buffer.iter().all(|byte| *byte == 0));
    assert_eq!(report.buffers(), [WipedBuffer { what: "member-key", len: 33, zeroed: true }].as_slice());
}

#[test]
fn an_empty_report_is_all_zeroed_and_counts_nothing() {
    let report = WipeReport::new();
    assert!(report.all_zeroed());
    assert!(report.buffers().is_empty());
    assert_eq!(report.count("share"), 0);
}

#[test]
fn a_report_counts_each_kind_and_absorbs_another_report() {
    let mut one = WipeReport::new();
    one.wipe_bytes("share-plain", &mut [1u8; 4]);
    one.wipe_bytes("share-plain", &mut [2u8; 4]);
    let mut two = WipeReport::new();
    two.wipe_bytes("member-key", &mut [3u8; 4]);
    one.absorb(two);
    assert_eq!(one.buffers().len(), 3);
    assert_eq!(one.count("share-plain"), 2);
    assert_eq!(one.count("member-key"), 1);
    assert!(one.all_zeroed());
}

#[test]
fn a_seed_a_share_and_a_kem_secret_are_zero_afterwards_and_reported() {
    let mut report = WipeReport::new();

    let mut seed = seed_of(5);
    report.wipe_seed("seed", &mut seed);
    assert!(seed.expose().iter().all(|byte| *byte == 0));

    let mut shares = split_seed(&seed_of(6), &Custody::member(2, 3).unwrap(), &mut TestRng::new(1)).unwrap();
    assert!(shares[0].to_bytes()[1..].iter().any(|byte| *byte != 0));
    report.wipe_share(&mut shares[0]);
    assert_eq!(shares[0].index(), 1, "the index is not secret and stays");
    assert!(shares[0].to_bytes()[1..].iter().all(|byte| *byte == 0));

    let (_, mut secret) = kem_keygen(SUITE_STRONG_1024, &mut TestRng::new(2)).unwrap();
    let len = secret.to_bytes().len();
    report.wipe_secret("escrow-secret", &mut secret);
    assert!(secret.to_bytes().iter().all(|byte| *byte == 0));

    assert!(report.all_zeroed());
    let lens: Vec<(&str, usize)> = report.buffers().iter().map(|buffer| (buffer.what, buffer.len)).collect();
    assert_eq!(lens, [("seed", 64), ("share", 65), ("escrow-secret", len)]);
}
