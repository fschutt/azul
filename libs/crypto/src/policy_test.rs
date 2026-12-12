//! The policy: what may be written, what may be read, the per-peer rule, negotiation.

use super::*;
use crate::registry::{SUITE_CLASSIC, SUITE_HYBRID_768};

const NOW: u64 = 1_800_000_000;

fn rule(peer: &str, suite: SuiteId) -> PeerRule {
    PeerRule::new(peer, &[suite], &[], "the server offers nothing larger", "owner", NOW).unwrap()
}

fn suite_of(id: SuiteId) -> &'static Suite {
    registry::suite(id).unwrap()
}

#[test]
fn the_default_writes_the_strong_suites_and_nothing_below() {
    let p = Policy::strongest().at(NOW);
    for ok in [SUITE_STRONG_1024, SUITE_ROOT_1024, SUITE_DROP] {
        assert_eq!(p.admit_produce(suite_of(ok), None), Ok(None));
    }
    let refused = |id| match p.admit_produce(suite_of(id), None) {
        Err(CryptoError::Refused(d)) => d.code,
        other => panic!("expected a refusal, got {other:?}"),
    };
    assert_eq!(refused(SUITE_HYBRID_768), "suite-below-minimum");
    assert_eq!(refused(SUITE_CLASSIC), "suite-deprecated");
}

#[test]
fn the_diagnostic_names_both_sides_and_the_setting() {
    let p = Policy::strongest();
    let Err(CryptoError::Refused(d)) = p.admit_produce(suite_of(SUITE_HYBRID_768), Some("mail.example")) else { panic!("refused") };
    assert_eq!(d.peer.as_deref(), Some("mail.example"));
    assert_eq!(d.offered, vec![SUITE_HYBRID_768]);
    assert_eq!(d.min_strength, 3);
    assert_eq!(d.accept, p.accept);
    assert_eq!(d.setting, "peers.mail.example.allow_weaker");
}

#[test]
fn a_peer_rule_allows_one_weaker_suite_for_one_peer_until_it_expires() {
    let p = Policy::strongest().at(NOW).with_peer_rule(rule("edge.example", SUITE_HYBRID_768));
    let allowed = p.admit_produce(suite_of(SUITE_HYBRID_768), Some("edge.example")).unwrap();
    let used = allowed.unwrap().used(Some(SUITE_HYBRID_768), None);
    assert_eq!((used.code, used.peer.as_str(), used.set_by.as_str()), ("crypto-weaker-allowed", "edge.example", "owner"));
    assert!(p.admit_produce(suite_of(SUITE_HYBRID_768), Some("other.example")).is_err());
    assert!(p.admit_produce(suite_of(SUITE_HYBRID_768), None).is_err());
    let later = p.clone().at(NOW + RULE_SECONDS);
    assert!(later.admit_produce(suite_of(SUITE_HYBRID_768), Some("edge.example")).is_err());
    let unknown_time = p.clone().at(0);
    assert!(unknown_time.admit_produce(suite_of(SUITE_HYBRID_768), Some("edge.example")).is_err());
}

#[test]
fn a_rule_cannot_revive_a_deprecated_suite() {
    let p = Policy::strongest().at(NOW).with_peer_rule(rule("edge.example", SUITE_CLASSIC));
    let Err(CryptoError::Refused(d)) = p.admit_produce(suite_of(SUITE_CLASSIC), Some("edge.example")) else { panic!("refused") };
    assert_eq!(d.code, "suite-deprecated");
}

#[test]
fn one_rule_per_peer() {
    let p = Policy::strongest().with_peer_rule(rule("a", SUITE_HYBRID_768)).with_peer_rule(rule("a", SUITE_CLASSIC));
    assert_eq!(p.per_peer.len(), 1);
    assert_eq!(p.per_peer[0].suites, vec![SUITE_CLASSIC]);
}

#[test]
fn reading_follows_the_accept_list_not_the_minimum() {
    let strict = Policy::strongest();
    assert!(strict.admit_consume(suite_of(SUITE_CLASSIC), None).is_err());
    assert!(strict.admit_consume(suite_of(SUITE_HYBRID_768), None).is_err());
    let old = Policy::strongest().reading_old();
    assert_eq!(old.admit_consume(suite_of(SUITE_CLASSIC), None), Ok(None));
    assert_eq!(old.admit_consume(suite_of(SUITE_HYBRID_768), None), Ok(None));
    assert!(old.admit_produce(suite_of(SUITE_CLASSIC), None).is_err(), "reading old objects never lets us write them");
    assert!(old.admit_produce(suite_of(SUITE_HYBRID_768), None).is_err());
}

#[test]
fn negotiation_picks_the_strongest_by_strength_not_by_id_or_offer_order() {
    let p = Policy::strongest();
    assert_eq!(negotiate(&p, "peer", &[SUITE_DROP, SUITE_STRONG_1024]), Ok(SUITE_STRONG_1024));
    assert_eq!(negotiate(&p, "peer", &[SUITE_STRONG_1024, SUITE_ROOT_1024]), Ok(SUITE_ROOT_1024));
    assert_eq!(negotiate(&p, "peer", &[SuiteId(77), SUITE_DROP, SuiteId(0x7fff)]), Ok(SUITE_DROP), "an unknown suite is skipped, never guessed");
}

#[test]
fn an_empty_intersection_is_a_refusal_with_both_lists() {
    let p = Policy::strongest();
    let Err(d) = negotiate(&p, "old.example", &[SUITE_HYBRID_768, SuiteId(77)]) else { panic!("refused") };
    assert_eq!(d.code, "no-common-suite");
    assert_eq!(d.offered, vec![SUITE_HYBRID_768, SuiteId(77)]);
    assert_eq!(d.accept, p.accept);
    assert_eq!(d.setting, "peers.old.example.allow_weaker");
    assert!(negotiate(&p, "p", &[]).is_err());
}

#[test]
fn a_rule_lets_the_negotiation_pick_the_weaker_suite_for_that_peer_only() {
    let p = Policy::strongest().at(NOW).with_peer_rule(rule("old.example", SUITE_HYBRID_768));
    assert_eq!(negotiate(&p, "old.example", &[SUITE_HYBRID_768]), Ok(SUITE_HYBRID_768));
    assert!(negotiate(&p, "new.example", &[SUITE_HYBRID_768]).is_err());
    assert_eq!(negotiate(&p, "old.example", &[SUITE_HYBRID_768, SUITE_STRONG_1024]), Ok(SUITE_STRONG_1024));
}

#[test]
fn rules_are_validated() {
    let new = |peer: &str, names: &[&str], reason: &str| {
        let names: Vec<String> = names.iter().map(|s| (*s).to_string()).collect();
        PeerRule::new(peer, &[], &names, reason, "me", NOW)
    };
    assert_eq!(new("p", &[], "  ").unwrap_err(), CryptoError::Malformed("rule-reason"));
    assert_eq!(new(" ", &[], "why").unwrap_err(), CryptoError::Malformed("rule-peer"));
    assert_eq!(new("p", &["Bad Name"], "why").unwrap_err(), CryptoError::Malformed("rule-name"));
    assert!(matches!(new("p", &[], &"x".repeat(MAX_REASON_BYTES + 1)), Err(CryptoError::TooLarge { .. })));
    let ok = new("p", &["mlkem768x25519-sha256"], "why").unwrap();
    assert_eq!(ok.expires_at - ok.set_at, 90 * 24 * 3600);
    assert!(ok.active(NOW) && !ok.active(NOW + RULE_SECONDS));
}
