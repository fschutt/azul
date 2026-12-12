//! Custody: the owner's root is 2 of 3 and stays so, a managed member's custody takes any `k` of
//! `n` within the limits, and the suites are checked.

use super::*;
use azul_crypto::registry::{SUITE_CLASSIC, SUITE_DROP, SUITE_HYBRID_768, SUITE_COMPAT_SSH_MLKEM768X25519};
use azul_crypto::CryptoError;

#[test]
fn the_owners_root_is_two_of_three_with_suite_4() {
    let custody = owner_root_custody();
    assert_eq!((custody.k(), custody.n()), (2, 3));
    assert_eq!(custody.share_suite(), SUITE_ROOT_1024);
    assert_eq!(custody.sig_suite(), SUITE_ROOT_1024);
    assert_eq!((OWNER_ROOT_K, OWNER_ROOT_N), (2, 3));
}

#[test]
fn a_member_custody_takes_any_k_of_n_within_the_limits() {
    for (k, n) in [(2, 2), (2, 3), (3, 5), (2, 255), (254, 255), (255, 255)] {
        let custody = Custody::member(k, n).unwrap();
        assert_eq!((usize::from(custody.k()), usize::from(custody.n())), (k, n));
        assert_eq!(custody.share_suite(), SUITE_STRONG_1024);
        assert_eq!(custody.sig_suite(), SUITE_STRONG_1024);
    }
}

#[test]
fn n_is_at_most_255_and_at_least_2() {
    assert_eq!(Custody::member(2, 256).err(), Some(EscrowError::Custody { field: "n", value: 256, min: 2, max: 255 }));
    assert_eq!(Custody::member(2, 1).err(), Some(EscrowError::Custody { field: "n", value: 1, min: 2, max: 255 }));
    assert_eq!(Custody::member(0, 0).err(), Some(EscrowError::Custody { field: "n", value: 0, min: 2, max: 255 }));
    assert_eq!(Custody::member(1000, 100_000).err(), Some(EscrowError::Custody { field: "n", value: 100_000, min: 2, max: 255 }));
}

#[test]
fn k_is_at_least_2_and_at_most_n() {
    assert_eq!(Custody::member(1, 3).err(), Some(EscrowError::Custody { field: "k", value: 1, min: 2, max: 3 }));
    assert_eq!(Custody::member(0, 3).err(), Some(EscrowError::Custody { field: "k", value: 0, min: 2, max: 3 }));
    assert_eq!(Custody::member(4, 3).err(), Some(EscrowError::Custody { field: "k", value: 4, min: 2, max: 3 }));
}

#[test]
fn a_suite_below_3_is_refused_whatever_the_role() {
    for weak in [SUITE_CLASSIC, SUITE_HYBRID_768, SUITE_COMPAT_SSH_MLKEM768X25519] {
        let needed = SUITE_STRONG_1024.0;
        assert_eq!(Custody::new(2, 3, weak, SUITE_STRONG_1024).err(), Some(EscrowError::SuiteTooWeak { suite: weak.0, needed }), "share suite {weak}");
        assert_eq!(Custody::new(2, 3, SUITE_STRONG_1024, weak).err(), Some(EscrowError::SuiteTooWeak { suite: weak.0, needed }), "sig suite {weak}");
    }
}

#[test]
fn an_unknown_suite_is_an_error_not_a_default() {
    assert_eq!(Custody::new(2, 3, SuiteId(999), SUITE_STRONG_1024).err(), Some(EscrowError::from(CryptoError::UnknownSuite(999))));
    assert_eq!(Custody::new(2, 3, SUITE_STRONG_1024, SuiteId(999)).err(), Some(EscrowError::from(CryptoError::UnknownSuite(999))));
}

#[test]
fn a_suite_that_cannot_do_the_job_is_refused() {
    // Suite 5 seals but has no signature; it cannot be the signature suite.
    assert_eq!(
        Custody::new(2, 3, SUITE_STRONG_1024, SUITE_DROP).err(),
        Some(EscrowError::from(CryptoError::Unsupported { suite: SUITE_DROP, what: "signature" }))
    );
    assert!(Custody::new(2, 3, SUITE_DROP, SUITE_STRONG_1024).is_ok());
    assert!(Custody::new(2, 3, SUITE_ROOT_1024, SUITE_ROOT_1024).is_ok());
}

#[test]
fn the_counts_are_checked_before_the_suites() {
    assert_eq!(Custody::new(2, 256, SuiteId(999), SuiteId(999)).err(), Some(EscrowError::Custody { field: "n", value: 256, min: 2, max: 255 }));
}
