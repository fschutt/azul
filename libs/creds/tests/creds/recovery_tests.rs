//! Somebody who has lost his devices comes back with the code on his paper, or with the help of his
//! contacts. The key that comes out of it signs the connection, and the metadata group gives him a
//! credential that can do two things, read the team log and send one entry, for ten minutes.

use azlin_creds::{
    verify_credential, AppPerms, AppScope, CredError, CredentialClaims, CredentialIssuer,
    GrantClaims, Holder, IssueError, LinkRef, Scope, ScopedOp, Scopes, Shown, RECOVERY_LIFETIME,
};
use azlin_regbase::{DocumentKey, FamilyId, HardwareChip, HelloFrom, ProofError, SpaceId};

use crate::support::*;

/// The key that comes out of the code.
fn code_key() -> DocumentKey {
    document_key(34)
}

fn recovering() -> CredentialClaims {
    let mut claims = claims_of(grant());
    claims.device = None;
    claims.family = None;
    claims.scopes = Some(Scopes::new(vec![Scope::Recovering]).expect("one scope"));
    claims.holder = Holder::Key(code_key().public().id());
    claims.expires_at = at(ISSUED + RECOVERY_LIFETIME.as_secs());
    claims
}

/// The answer to the credential with these claims, shown by whoever holds `key` and says he is `from`.
fn answer(claims: &CredentialClaims, from: &HelloFrom, key: &DocumentKey) -> Result<(), CredError> {
    let f = fixture();
    let credential = signed_credential(&f.cred, &f.cert, claims.clone());
    let proof = hello(from, &EXPORTER, key);
    verify_credential(
        &credential,
        &Shown {
            exporter: &EXPORTER,
            proof: Some(&proof),
        },
        &f.anchors,
        &placement(),
        now(ISSUED),
        &f.rules,
    )
    .map(drop)
}

fn by_the_code(claims: &CredentialClaims) -> Result<(), CredError> {
    answer(claims, &HelloFrom::Recovery(MEMBER), &code_key())
}

/// The code gets in as what it is and as nothing else: its signature for a recovery is not one for an
/// app, and an app's key does not get in with it.
#[test]
fn the_key_of_the_code_shows_a_recovering_credential_and_no_other_does() {
    let claims = recovering();
    assert_eq!(by_the_code(&claims), Ok(()), "the control");
    for (what, from, key, expected) in [
        (
            "as an app",
            HelloFrom::App(MEMBER),
            code_key(),
            ProofError::Bad,
        ),
        (
            "as a device",
            HelloFrom::Device(DEVICE),
            code_key(),
            ProofError::Bad,
        ),
        (
            "with the key of an old device",
            HelloFrom::Recovery(MEMBER),
            document_key(31),
            ProofError::OtherKey,
        ),
    ] {
        assert_eq!(
            answer(&claims, &from, &key),
            Err(CredError::Proof(expected)),
            "{what}"
        );
    }
    // the credential of an app does not open for somebody who signs as a recovery way
    let app = as_app(
        claims_of(grant()),
        Scopes::new(vec![Scope::App(AppScope {
            space: SpaceId::from_bytes([9; 16]),
            perms: AppPerms::READ,
        })])
        .expect("one scope"),
    );
    assert_eq!(
        answer(&app, &HelloFrom::App(MEMBER), app_key()),
        Ok(()),
        "the control"
    );
    assert_eq!(
        answer(&app, &HelloFrom::Recovery(MEMBER), app_key()),
        Err(CredError::Proof(ProofError::Bad))
    );
}

/// Ten minutes is the end of it, whatever the policy of the account says about other credentials.
#[test]
fn a_recovering_credential_lives_for_ten_minutes_at_most() {
    assert_eq!(RECOVERY_LIFETIME.as_secs(), 600);
    let mut claims = recovering();
    claims.expires_at = at(ISSUED + 600);
    assert_eq!(by_the_code(&claims), Ok(()));
    claims.expires_at = at(ISSUED + 601);
    assert_eq!(by_the_code(&claims), Err(CredError::LifetimeTooLong));
}

/// Nothing else goes with it: a recovering credential that also reads a space would be a way around the
/// waiting time, and one that names a device would count as this device.
#[test]
fn a_recovering_credential_stands_alone() {
    type Change = fn(&mut CredentialClaims);
    let changes: [(&str, Change); 7] = [
        ("a space beside it", |c| {
            let scopes = vec![
                Scope::Recovering,
                Scope::App(AppScope {
                    space: SpaceId::from_bytes([9; 16]),
                    perms: AppPerms::READ,
                }),
            ];
            c.scopes = Some(Scopes::new(scopes).expect("two scopes"));
        }),
        ("a link beside it", |c| {
            let scopes = vec![
                Scope::Recovering,
                Scope::LinkRead {
                    link: LinkRef::from_bytes([1; 16]),
                },
            ];
            c.scopes = Some(Scopes::new(scopes).expect("two scopes"));
        }),
        ("a device", |c| c.device = Some(DEVICE)),
        ("a family", |c| {
            c.family = Some(FamilyId::from_bytes([0x44; 16]));
        }),
        ("a device and its family", |c| {
            c.device = Some(DEVICE);
            c.family = Some(FamilyId::from_bytes([0x44; 16]));
        }),
        ("whoever has it", |c| c.holder = Holder::WhoeverHasIt),
        ("a chip", |c| {
            c.hardware = Some(chip_key(HardwareChip::ALL[0]));
        }),
    ];
    let f = fixture();
    let issuer = CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the issuer");
    assert!(issuer.issue(granted(recovering()), &mut ent()).is_ok());
    for (what, change) in changes {
        let mut claims = recovering();
        change(&mut claims);
        assert_eq!(by_the_code(&claims), Err(CredError::Malformed), "{what}");
        assert_eq!(
            issuer.issue(granted(claims), &mut ent()).err(),
            Some(IssueError::Claims(CredError::Malformed)),
            "{what}: and nobody signs it"
        );
    }
}

/// The claims as the registry hands them to the issuer.
fn granted(c: CredentialClaims) -> GrantClaims {
    GrantClaims {
        account: c.account,
        member: c.member,
        device: c.device,
        family: c.family,
        policy_epoch: c.policy_epoch,
        scopes: c.scopes,
        issued_at: c.issued_at,
        expires_at: c.expires_at,
        nonce: c.nonce,
        sso: c.sso,
        holder: c.holder,
        hardware: c.hardware,
        place: c.place,
    }
}

/// It covers what a recovery needs, and none of the operations of the others.
#[test]
fn the_scope_covers_the_recovery_only() {
    let scopes = Scopes::new(vec![Scope::Recovering]).expect("one scope");
    assert!(scopes.allows(&ScopedOp::Recovering));
    for other in [
        ScopedOp::Unscoped,
        ScopedOp::LinkRead {
            link: LinkRef::from_bytes([1; 16]),
        },
        ScopedOp::App {
            space: SpaceId::from_bytes([9; 16]),
            need: AppPerms::READ,
        },
    ] {
        assert!(!scopes.allows(&other), "{other:?}");
    }
    let app = Scopes::new(vec![Scope::App(AppScope {
        space: SpaceId::from_bytes([9; 16]),
        perms: AppPerms::READ
            .union(AppPerms::WRITE)
            .union(AppPerms::MANAGE),
    })])
    .expect("one scope");
    assert!(!app.allows(&ScopedOp::Recovering));
}
