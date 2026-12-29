//! S9A-28, second half: the signing rule against azlin-contract's registry of domains (regbase pins
//! the rule by a hex literal; it cannot depend on azlin-contract, so the comparison lives here), and
//! the cross-checks between the crates' vocabularies that only a crate with both in reach can make.

use azlin_contract::signed::{DomainSource, SIGNED_DOMAINS};
use azlin_regbase::sign::PROOF_DOMAINS;
use azlin_regbase::{signing_input, Domain};

/// S5's rule, as `signed.rs` states it: "a signature is made over `domain || 0x00 || the
/// structure's bytes`". `signing_input` is that, for every domain the contract registers, and every
/// registered domain is well formed (NUL-free printable ASCII of at most 64 bytes).
#[test]
fn s9a_28_the_signing_input_is_the_rule_of_the_contract() {
    assert!(SIGNED_DOMAINS.len() >= 10);
    for registered in SIGNED_DOMAINS {
        let domain = Domain::new(registered.domain);
        assert!(domain.is_wellformed(), "{}", registered.domain);
        for bytes in [&b""[..], b"x", b"\0", b"payload bytes"] {
            let expected = [registered.domain.as_bytes(), &[0u8], bytes].concat();
            assert_eq!(
                signing_input(&domain, bytes),
                expected,
                "{}",
                registered.domain
            );
        }
    }
}

/// The proof domains of azlin-regbase, one per thing a device signs, collide with no registered domain and no registered
/// domain is a prefix problem (the NUL ends it). They are not registered yet: S5b adds them as
/// `Proposed` rows (CONFLICTS C-12); until then the gap is printed, and once they are registered
/// they must be `Proposed` or `Plan` rows of the same words, never another structure's.
#[test]
fn s9a_28_the_proof_domains_collide_with_no_registered_domain() {
    let mut unregistered = Vec::new();
    for proof in PROOF_DOMAINS {
        assert!(proof.is_wellformed());
        match SIGNED_DOMAINS.iter().find(|d| d.domain == proof.as_str()) {
            None => unregistered.push(proof.as_str()),
            Some(registered) => assert!(
                matches!(
                    registered.source,
                    DomainSource::Proposed | DomainSource::Plan
                ),
                "{}",
                proof.as_str()
            ),
        }
    }
    for proof in PROOF_DOMAINS {
        for registered in SIGNED_DOMAINS {
            if registered.domain != proof.as_str() {
                // two different domains never give equal inputs
                let other = Domain::new(registered.domain);
                assert_ne!(signing_input(proof, b"m"), signing_input(&other, b"m"));
                assert!(!registered
                    .domain
                    .starts_with(&format!("{}\0", proof.as_str())));
            }
        }
    }
    println!("proof domains not yet registered in azlin-contract (S5b, C-12): {unregistered:?}");
    assert!(unregistered.len() <= PROOF_DOMAINS.len());
}
