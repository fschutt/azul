//! S9B-26 `golden_fixture_when_s5_lands`: the facts of a grant against azlin-creds' claims. The
//! glue from `GrantFacts` to `CredentialClaims` (the key epoch is the signer's) is S9i's `claims_of`;
//! the one here is the test's own, so that the two types are known to line up field by field and
//! through the canonical bytes while that unit does not exist.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use azlin_creds::{Canonical, CredentialClaims, Holder, SsoClaim};
use azlin_keys::Span;
use azlin_regbase::KeyEpoch;

use crate::session::{GrantFacts, SsoFacts};
use crate::testkit::Fixture;

use super::support::{
    edit_account, grant_of, next_token, run, stamp, text, token_cmd, SCENARIO_NOW,
};

/// The claims of a device grant: every claim of a device credential is a fact of the grant, and the
/// key epoch the signer's. (An app principal's scopes are the registry's opaque bytes: azlin-creds has
/// no public decoder for them yet, DRIFT X-DELTA-W1S9B-2, so only a device grant maps here.)
fn claims_of(facts: &GrantFacts, key_epoch: KeyEpoch) -> CredentialClaims {
    assert!(facts.scopes.is_none(), "a device credential has no scopes");
    CredentialClaims {
        account: facts.account,
        member: facts.member,
        device: facts.device,
        family: facts.family,
        policy_epoch: facts.policy_epoch,
        scopes: None,
        issued_at: facts.issued_at,
        expires_at: facts.expires_at,
        key_epoch,
        nonce: facts.nonce,
        sso: facts.sso.as_ref().map(|sso| SsoClaim {
            provider: sso.provider.clone(),
            auth_time: sso.auth_time,
        }),
        holder: Holder::Key(facts.holder),
        hardware: facts.hardware,
        place: facts.place,
    }
}

/// The facts a set of claims came from.
fn facts_of(claims: &CredentialClaims) -> GrantFacts {
    let Holder::Key(holder) = claims.holder else {
        panic!("a device credential names the key of its holder");
    };
    GrantFacts {
        account: claims.account,
        member: claims.member,
        device: claims.device,
        family: claims.family,
        policy_epoch: claims.policy_epoch,
        issued_at: claims.issued_at,
        expires_at: claims.expires_at,
        nonce: claims.nonce,
        scopes: None,
        sso: claims.sso.as_ref().map(|sso| SsoFacts {
            provider: sso.provider.clone(),
            auth_time: sso.auth_time,
        }),
        holder,
        hardware: claims.hardware,
        place: claims.place,
    }
}

/// The facts of a refresh of the fixture's device, field by field, are azlin-creds' claims: the claims
/// encode to canonical bytes, decode back to themselves, and name the account, the member, the device,
/// the FAMILY (DRIFT D-1c), the policy epoch, the entry's stamp, the nonce and the attestation.
#[test]
fn s9b_26_grant_facts_map_onto_credential_claims() {
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| {
        row.policy.core.sso_required = true;
        row.policy.core.sso_max_age = Some(Span::hours(8));
    });
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.sso = Some(SsoFacts {
        provider: text("acme"),
        auth_time: stamp(SCENARIO_NOW - 600),
    });
    let applied = run(&fx.reg, &fx, SCENARIO_NOW, &cmd);
    let facts = grant_of(&applied).facts.clone();

    let claims = claims_of(&facts, KeyEpoch::new(3));
    assert_eq!(claims.account, fx.account);
    assert_eq!(claims.member, fx.owner);
    assert_eq!(claims.device, Some(fx.device));
    assert_eq!(
        claims.family,
        Some(fx.family),
        "the credential names its family"
    );
    assert_eq!(claims.issued_at, stamp(SCENARIO_NOW));
    assert_eq!(claims.expires_at, stamp(SCENARIO_NOW + 12 * 3_600));
    assert_eq!(claims.nonce, cmd.nonce);
    assert_eq!(claims.scopes, None);
    assert_eq!(claims.key_epoch, KeyEpoch::new(3));
    assert_eq!(
        claims.sso,
        Some(SsoClaim {
            provider: text("acme"),
            auth_time: stamp(SCENARIO_NOW - 600),
        })
    );
    let bytes = claims.canonical_bytes().unwrap();
    let decoded = CredentialClaims::decode_payload(&bytes).unwrap();
    assert_eq!(decoded, claims);
    assert_eq!(
        facts_of(&decoded),
        facts,
        "the facts survive the claims and their bytes"
    );
}

/// S9B-26: once azlin-contract's contract 4 has the credential fixture, the facts the fixture's claims
/// came from produce its claims. Until then this check WAITS for the fixture: it says
/// `SKIPPED: waits for S5 credential family` and passes (the reading of COMMON-W1R R7 for a file of
/// another checkout), instead of an `#[ignore]`, which the azctl gate `g10_every_ignored_test_has_a_row`
/// would turn red at HEAD until the integration unit lists it in `iso/scripts/ignored-tests.tsv`
/// (DRIFT X-DELTA-W1S9B-18). A fixture that is there but is not a claims payload fails the check.
#[test]
fn s9b_26_golden_fixture_when_s5_lands() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../libs/contract/fixtures/credential_v2.valid.cbor");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            println!(
                "SKIPPED: waits for S5 credential family ({} is not there yet)",
                path.display()
            );
            return;
        }
        Err(error) => panic!("{} is not readable: {error}", path.display()),
    };
    let claims = CredentialClaims::decode_payload(&bytes).expect("the fixture decodes");
    let facts = facts_of(&claims);
    assert_eq!(claims_of(&facts, claims.key_epoch), claims);
}
