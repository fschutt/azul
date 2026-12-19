//! The suite registry: unique ids, the audit's table, the defaults, what this build can run.

use super::*;

#[test]
fn ids_and_names_are_unique() {
    for (i, a) in SUITES.iter().enumerate() {
        for b in &SUITES[i + 1..] {
            assert_ne!(a.id, b.id);
            assert_ne!(a.name, b.name);
        }
    }
}

#[test]
fn the_audits_rows_are_there() {
    let names: Vec<(u16, &str, u8)> = SUITES.iter().filter(|s| !s.compat).map(|s| (s.id.0, s.name, s.strength)).collect();
    assert_eq!(names, vec![(1, "classic-v2", 1), (2, "hybrid-768", 2), (3, "strong-1024", 3), (4, "root-1024", 4), (5, "drop-x25519-1024", 3)]);
    assert!(SUITES.iter().filter(|s| s.compat).all(|s| s.id.0 >= 0x8000));
    assert!(SUITES.iter().filter(|s| !s.compat).all(|s| s.id.0 < 0x8000));
}

#[test]
fn an_unknown_suite_is_a_clear_error() {
    assert_eq!(suite(SuiteId(77)), Err(CryptoError::UnknownSuite(77)));
    assert_eq!(suite(SuiteId(0)), Err(CryptoError::UnknownSuite(0)));
    assert_eq!(suite(SUITE_STRONG_1024).map(|s| s.name), Ok("strong-1024"));
}

#[test]
fn suite_one_is_deprecated_from_day_zero() {
    let one = suite(SUITE_CLASSIC).unwrap();
    assert_eq!(one.status, Status::Deprecated);
    assert_eq!(one.deprecate_after, Some(0));
    assert_eq!(one.successor, Some(SUITE_STRONG_1024));
    assert!(Status::Recommended > Status::Accepted && Status::Accepted > Status::Deprecated && Status::Deprecated > Status::Forbidden);
}

#[test]
fn the_default_is_the_strongest_that_runs() {
    assert_eq!(default_suite(false, true, false).map(|s| s.id), Some(SUITE_STRONG_1024));
    assert_eq!(default_suite(false, false, true).map(|s| s.id), Some(SUITE_STRONG_1024));
    assert_eq!(default_suite(true, false, true).map(|s| s.id), Some(SUITE_ROOT_1024));
    // Suite 5 has the strength of suite 3; the lower id wins, so a drop must name suite 5 on purpose.
    assert_eq!(suite(SUITE_DROP).unwrap().strength, suite(SUITE_STRONG_1024).unwrap().strength);
}

#[test]
fn what_this_build_can_run() {
    let can_seal: Vec<u16> = SUITES.iter().filter(|s| s.can_seal()).map(|s| s.id.0).collect();
    let can_sign: Vec<u16> = SUITES.iter().filter(|s| s.can_sign()).map(|s| s.id.0).collect();
    assert!(can_seal.contains(&1) && can_seal.contains(&2) && can_seal.contains(&3) && can_seal.contains(&5));
    assert_eq!(can_sign, vec![1, 2, 3, 4]);
    assert!(SUITES.iter().filter(|s| s.compat).all(|s| !s.can_seal() && !s.can_sign()));
}

#[test]
fn suite_five_keeps_the_drop_labels() {
    let five = suite(SUITE_DROP).unwrap();
    assert_eq!(five.labels.salt, b"azlin-drop/1 salt");
    assert_eq!(five.labels.info, b"azlin-drop/1 suite=5 aead-key");
    assert!(five.kem_post_quantum());
    assert!(!five.sig_post_quantum());
    assert!(suite(SUITE_ROOT_1024).unwrap().sig_post_quantum());
}

#[test]
fn every_suite_with_a_kem_names_the_aead_of_the_registry() {
    for s in SUITES.iter() {
        assert!(crate::aead::AeadAlg::from_id(s.aead).is_ok(), "{}", s.name);
    }
}

#[test]
fn the_suites_are_thirteen_and_the_readme_table_names_each_of_them() {
    assert_eq!(SUITES.len(), 13);
    let readme = include_str!("../README.md");
    for s in SUITES.iter().filter(|s| !s.compat) {
        assert!(readme.contains(&format!("| {} | {} |", s.id.0, s.name)), "{} is not in the table of the README", s.name);
    }
    let compat: Vec<u16> = SUITES.iter().filter(|s| s.compat).map(|s| s.id.0).collect();
    let (first, last) = (compat.iter().min().copied().unwrap_or(0), compat.iter().max().copied().unwrap_or(0));
    assert_eq!(usize::from(last - first) + 1, compat.len(), "the ids of the compat suites are one run");
    assert!(readme.contains(&format!("| 0x{first:04x} to 0x{last:04x} | compat-* |")), "the README row of the compat suites says another range than 0x{first:04x} to 0x{last:04x}");
    assert_eq!(suite(SUITE_COMPAT_ACME_ES256).map(|s| (s.name, s.compat, s.can_seal(), s.can_sign())), Ok(("compat-acme-es256", true, false, false)));
}
