//! The TLS groups of a peer: hybrid only by default, a classical group only through an active rule
//! of that peer, and a rule for another purpose changes nothing.

use super::*;
use crate::ids::SuiteId;
use crate::policy::RULE_SECONDS;
use crate::registry::SUITE_HYBRID_768;

const NOW: u64 = 1_800_000_000;

fn rule(peer: &str, suites: &[SuiteId], names: &[&str]) -> PeerRule {
    let names: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
    PeerRule::new(peer, suites, &names, "a server that has no hybrid group", "me", NOW).unwrap()
}

#[test]
fn the_default_is_the_two_hybrid_groups_the_strongest_first() {
    let policy = Policy::strongest().at(NOW);
    let groups = tls_groups(&policy, "api.example");
    assert_eq!(groups.groups, vec![SECP384R1_MLKEM1024, X25519_MLKEM768]);
    assert!(groups.post_quantum_only());
    assert!(groups.rule_use.is_none());
    assert!(!groups.allows(X25519));
}

#[test]
fn a_rule_with_names_adds_exactly_those_classical_groups_for_that_peer() {
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule("old.example", &[], &["x25519", "secp384r1"]));
    let groups = tls_groups(&policy, "old.example");
    assert_eq!(groups.groups, vec![SECP384R1_MLKEM1024, X25519_MLKEM768, X25519, SECP384R1]);
    assert!(!groups.post_quantum_only());
    assert!(!groups.allows(SECP256R1));
    let used = groups.rule_use.expect("the rule is to be logged");
    assert_eq!(used.code, "crypto-weaker-allowed");
    assert_eq!(used.peer, "old.example");
    // Another peer is not affected.
    let other = tls_groups(&policy, "new.example");
    assert_eq!(other.groups, vec![SECP384R1_MLKEM1024, X25519_MLKEM768]);
    assert!(other.rule_use.is_none());
}

#[test]
fn a_rule_without_names_and_suites_allows_every_classical_group_of_the_program() {
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule("old.example", &[], &[]));
    let groups = tls_groups(&policy, "old.example");
    for code in [X25519, SECP256R1, SECP384R1] {
        assert!(groups.allows(code), "{code:#06x}");
    }
}

#[test]
fn a_rule_for_a_sealing_suite_says_nothing_about_tls() {
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule("old.example", &[SUITE_HYBRID_768], &[]));
    assert!(tls_groups(&policy, "old.example").post_quantum_only());
}

#[test]
fn a_rule_that_names_no_tls_group_says_nothing_about_tls() {
    let policy = Policy::strongest().at(NOW).with_peer_rule(rule("old.example", &[], &["mlkem768x25519-sha256"]));
    assert!(tls_groups(&policy, "old.example").post_quantum_only());
}

#[test]
fn an_expired_rule_and_an_unknown_clock_give_no_classical_group() {
    let policy = Policy::strongest().at(NOW + RULE_SECONDS).with_peer_rule(rule("old.example", &[], &["x25519"]));
    assert!(tls_groups(&policy, "old.example").post_quantum_only());
    let policy = Policy::strongest().with_peer_rule(rule("old.example", &[], &["x25519"]));
    assert!(tls_groups(&policy, "old.example").post_quantum_only());
}

#[test]
fn a_policy_that_does_not_require_a_post_quantum_part_offers_all_five_groups() {
    let mut policy = Policy::strongest().at(NOW);
    policy.kx_required = false;
    let groups = tls_groups(&policy, "anyone.example");
    assert_eq!(groups.groups, vec![SECP384R1_MLKEM1024, X25519_MLKEM768, X25519, SECP256R1, SECP384R1]);
    assert!(groups.rule_use.is_none());
}

#[test]
fn the_marks_of_a_negotiated_group() {
    for code in [SECP384R1_MLKEM1024, X25519_MLKEM768, SECP256R1_MLKEM768] {
        assert!(is_post_quantum(code), "{code:#06x}");
    }
    for code in [X25519, SECP256R1, SECP384R1, 0] {
        assert!(!is_post_quantum(code), "{code:#06x}");
    }
}
