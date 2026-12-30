//! A mail server signs in as an app. Its credential says "an app, and it may do what its grants say", and
//! names no space: when somebody gives it one more space, it can use it at once, without a new credential.

use azlin_cbor::Value;
use azlin_creds::{
    verify_credential, verify_credential_bytes, AppPerms, AppScope, Canonical, CredError,
    Credential, CredentialClaims, CredentialIssuer, Holder, IssueError, LinkRef, Scope, ScopedOp,
    Scopes, Shown, WireError,
};
use azlin_regbase::{HardwareChip, HelloFrom, ProofError, SpaceId};

use crate::recovery_tests::granted;
use crate::support::*;

fn read_one_space() -> Scope {
    Scope::App(AppScope {
        space: SpaceId::from_bytes([9; 16]),
        perms: AppPerms::READ,
    })
}

fn with_its_grants() -> CredentialClaims {
    let scopes = Scopes::new(vec![Scope::AppItself]).expect("one scope");
    as_app(claims_of(grant()), scopes)
}

/// The answer to the credential with these claims, shown by the app or by somebody who says he is `from`.
fn answer(claims: &CredentialClaims, from: &HelloFrom) -> Result<(), CredError> {
    let f = fixture();
    let credential = signed_credential(&f.cred, &f.cert, claims.clone());
    let proof = hello(from, &EXPORTER, app_key());
    let shown = Shown {
        exporter: &EXPORTER,
        proof: Some(&proof),
    };
    let now = now(ISSUED);
    verify_credential(&credential, &shown, &f.anchors, &placement(), now, &f.rules).map(drop)
}

#[test]
fn an_app_signs_in_with_its_own_key_and_names_no_space() {
    let claims = with_its_grants();
    assert_eq!(answer(&claims, &HelloFrom::App(MEMBER)), Ok(()));
    let bytes = claims.canonical_bytes().expect("the bytes");
    let read = CredentialClaims::decode_payload(&bytes).expect("the claims");
    let scopes = read.scopes.expect("a scope");
    assert_eq!(scopes.as_slice(), [Scope::AppItself]);
    for from in [HelloFrom::Device(DEVICE), HelloFrom::Recovery(MEMBER)] {
        assert_eq!(
            answer(&claims, &from),
            Err(CredError::Proof(ProofError::Bad)),
            "{from:?}"
        );
    }
}

/// Beside a device it would be a second meaning of the credential of a person, and beside a narrower scope
/// nobody could say which of the two counts.
#[test]
fn it_stands_alone_and_never_beside_a_device() {
    type Change = fn(&mut CredentialClaims);
    let changes: [(&str, Change); 6] = [
        ("a space beside it", |c| {
            let scopes = vec![Scope::AppItself, read_one_space()];
            c.scopes = Some(Scopes::new(scopes).expect("two scopes"));
        }),
        ("a link beside it", |c| {
            let link = LinkRef::from_bytes([1; 16]);
            let scopes = vec![Scope::AppItself, Scope::LinkRead { link }];
            c.scopes = Some(Scopes::new(scopes).expect("two scopes"));
        }),
        ("a recovery beside it", |c| {
            let scopes = vec![Scope::AppItself, Scope::Recovering];
            c.scopes = Some(Scopes::new(scopes).expect("two scopes"));
        }),
        ("a device", |c| c.device = Some(DEVICE)),
        ("whoever has it", |c| c.holder = Holder::WhoeverHasIt),
        ("a chip", |c| {
            c.hardware = Some(chip_key(HardwareChip::ALL[0]));
        }),
    ];
    let f = fixture();
    let issuer = CredentialIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the issuer");
    assert!(issuer.issue(granted(with_its_grants()), &mut ent()).is_ok());
    for (what, change) in changes {
        let mut claims = with_its_grants();
        change(&mut claims);
        assert_eq!(
            answer(&claims, &HelloFrom::App(MEMBER)),
            Err(CredError::Malformed),
            "{what}"
        );
        assert_eq!(
            issuer.issue(granted(claims), &mut ent()).err(),
            Some(IssueError::Claims(CredError::Malformed)),
            "{what}: and nobody signs it"
        );
    }
}

/// A server that asks only the credential, and forgets to look for the grant, opens nothing.
#[test]
fn it_opens_no_space_by_itself() {
    let itself = Scopes::new(vec![Scope::AppItself]).expect("one scope");
    assert!(itself.allows(&ScopedOp::AppItself));
    let link = LinkRef::from_bytes([1; 16]);
    for other in [
        ScopedOp::Unscoped,
        ScopedOp::Recovering,
        ScopedOp::LinkRead { link },
        ScopedOp::App {
            space: SpaceId::from_bytes([9; 16]),
            need: AppPerms::READ,
        },
    ] {
        assert!(!itself.allows(&other), "{other:?}");
    }
    // And a pass for one space is no pass for everything that the app was given.
    let narrow = Scopes::new(vec![read_one_space()]).expect("one scope");
    assert!(!narrow.allows(&ScopedOp::AppItself));
    assert!(!itself.is_subset_of(&narrow));
}

/// A number behind the word would be a limit that this program does not know, so it is no word at all.
#[test]
fn the_word_with_something_behind_it_is_refused() {
    let f = fixture();
    let longer = Value::Array(vec![Value::Uint(6), Value::Bytes(vec![9; 16])]);
    let payload = payload_map(&with_its_grants())
        .put(6, Value::Array(vec![longer]))
        .build()
        .expect("a payload");
    let bytes = craft_credential(&f.cred, &f.cert, &payload);
    assert_eq!(Credential::decode(&bytes).err(), Some(WireError::Malformed));
    let proof = hello(&HelloFrom::App(MEMBER), &EXPORTER, app_key());
    let shown = Shown {
        exporter: &EXPORTER,
        proof: Some(&proof),
    };
    let now = now(ISSUED);
    let said = verify_credential_bytes(&bytes, &shown, &f.anchors, &placement(), now, &f.rules);
    assert_eq!(said.err(), Some(CredError::Malformed));
}
