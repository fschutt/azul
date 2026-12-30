//! S9B-26: the facts of a grant against azlin-creds' claims. The
//! glue from `GrantFacts` to `CredentialClaims` (the key epoch is the signer's) is S9i's `claims_of`;
//! the one here is the test's own, so that the two types are known to line up field by field and
//! through the canonical bytes while that unit does not exist.

use std::fs;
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

/// S9B-26: the claims of the credential that azlin-creds publishes as an example, for readers in other
/// languages too, come back out of the facts of the registry.
#[test]
fn s9b_26_the_published_credential_comes_back_out_of_the_facts() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../libs/creds/tests/vectors/credential_v3.json");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} is not readable: {error}", path.display()));
    // One example per line; its bytes are hexadecimal.
    let line = text
        .lines()
        .find(|line| line.contains("\"credential_device_payload\""))
        .expect("the example of a device's credential");
    let (_, rest) = line.split_once("\"hex\": \"").expect("its bytes");
    let (hex, _) = rest.split_once('"').expect("their end");
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadecimal digits"))
        .collect();
    let claims = CredentialClaims::decode_payload(&bytes).expect("the example decodes");
    let facts = facts_of(&claims);
    assert_eq!(claims_of(&facts, claims.key_epoch), claims);
}
