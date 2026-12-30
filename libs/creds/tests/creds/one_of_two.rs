//! Every document is signed twice, with Ed25519 and with ML-DSA-87, and both signatures must be there
//! and must hold. Somebody who breaks one of the two algorithms can forge that half and gains nothing.
//! The refresh request has its own test of this in `refresh_tests`.

use azlin_cbor::Value;
use azlin_creds::{
    sign_entitlement, verify_assertion, verify_cert, verify_credential, verify_credential_bytes,
    verify_entitlement, AppPerms, AppScope, AssertError, Assertion, AssertionClaims,
    AssertionIssuer, CertError, Certificate, CredError, Credential, EntitlementClaims,
    EntitlementError, EntitlementFor, HolderProof, Scope, Scopes, SignedEntitlement, Signer,
    SsoClaim, WireError, DOCUMENT_MAX, MAX_GROUPS, MAX_SCOPES,
};
use azlin_regbase::{
    AccountKind, AccountRole, AnchorSet, DayStart, EntitlementState, Features, HardwareChip,
    KeyWindow, ProofError, RegionId, RegionSet, SetError, SignatureSet, SmallText, SpaceId,
    UserGroupId,
};
use azlin_seams::ByteCount;

use crate::support::*;

fn assertion_claims() -> AssertionClaims {
    AssertionClaims {
        account: ACCOUNT,
        member: MEMBER,
        device: DEVICE,
        role: AccountRole::Member,
        groups: Vec::new(),
        issued: at(ISSUED),
        expires: at(ISSUED + 300),
        holder: device_key().public().id(),
        place: place(),
    }
}

fn assertion(f: &Fixture) -> Assertion {
    AssertionIssuer::new(&f.cred, f.cert.clone(), &f.anchors, at(ISSUED), &mut ent())
        .expect("the probe verifies")
        .issue(assertion_claims(), &mut ent())
        .expect("an assertion")
}

fn entitlement() -> SignedEntitlement {
    let claims = EntitlementClaims {
        whom: EntitlementFor::Account(ACCOUNT),
        kind: AccountKind::Team,
        seats: 25,
        quota: ByteCount::gib(500),
        retention: azlin_keys::Span::days(90),
        features: Features::new(vec![SmallText::new("team").expect("a word")]).expect("features"),
        period_until: None,
        state: EntitlementState::Active,
        regions_allowed: RegionSet::new(vec![RegionId::new(1)]).expect("regions"),
        issued_at: DayStart::from_start(at(86_400)).expect("a day start"),
        version: 7,
    };
    sign_entitlement(&signer(41), claims, &mut ent()).expect("signs")
}

fn payments() -> AnchorSet {
    let mut anchors = AnchorSet::empty();
    anchors.payments.push(KeyWindow {
        public: signer(41).public(),
        not_before: at(0),
        not_after: None,
        revoked_from: None,
    });
    anchors
}

const MISSING: WireError = WireError::Signature(SetError::Missing);

#[test]
fn a_document_with_one_signature_of_two_is_refused() {
    let (f, credential) = issue_fixture();
    let cert_value = f.cert.to_value().expect("the certificate");
    let assertion = assertion(&f);
    let entitlement = entitlement();
    let payments_id = Value::Bytes(entitlement.key().as_bytes().to_vec());
    for left in 0..2 {
        let half = |set: &SignatureSet| half_of(set, left);
        // the certificate alone, as a voter stores it, and inside the two documents that carry it
        let half_cert = with_key(&cert_value, 7, Value::Bytes(half(&f.cert.identity_sig)));
        let cert_bytes = azlin_cbor::encode(&half_cert, &BIG).expect("encodes");
        assert_eq!(Certificate::decode(&cert_bytes).err(), Some(MISSING));

        let whole = credential.signature().as_bytes();
        for (what, bytes) in [
            (
                "the credential",
                wrapped(
                    credential.payload(),
                    cert_value.clone(),
                    &half(credential.signature()),
                ),
            ),
            (
                "its certificate",
                wrapped(credential.payload(), half_cert.clone(), whole),
            ),
        ] {
            assert_eq!(
                Credential::decode(&bytes).err(),
                Some(MISSING),
                "{what}, only signature {left}"
            );
            let verdict = verify_credential_bytes(
                &bytes,
                &shown(),
                &f.anchors,
                &placement(),
                now(ISSUED),
                &f.rules,
            );
            assert_eq!(verdict.err(), Some(CredError::Malformed), "{what}");
        }

        let whole = assertion.signature().as_bytes();
        for (what, bytes) in [
            (
                "the assertion",
                wrapped(
                    assertion.payload(),
                    cert_value.clone(),
                    &half(assertion.signature()),
                ),
            ),
            (
                "its certificate",
                wrapped(assertion.payload(), half_cert.clone(), whole),
            ),
        ] {
            assert_eq!(
                Assertion::decode(&bytes).err(),
                Some(MISSING),
                "{what}, only signature {left}"
            );
        }

        let bytes = wrapped(
            entitlement.payload(),
            payments_id.clone(),
            &half(entitlement.signature()),
        );
        assert_eq!(
            SignedEntitlement::decode(&bytes).err(),
            Some(MISSING),
            "the entitlement, only signature {left}"
        );
    }
}

/// One changed bit in the classical signature, or one in the post-quantum signature: each is enough.
#[test]
fn both_signatures_of_a_document_must_hold() {
    let (f, credential) = issue_fixture();
    let assertion = assertion(&f);
    let entitlement = entitlement();
    let verdict = |c: &Credential| {
        verify_credential(c, &shown(), &f.anchors, &placement(), now(ISSUED), &f.rules).map(drop)
    };
    let vouched = |a: &Assertion| {
        let shown = held(a);
        verify_assertion(
            a,
            &shown.paper(),
            &f.anchors,
            &placement(),
            now(ISSUED),
            &f.rules,
            &ACCOUNT,
        )
        .map(drop)
    };
    let paid = |e: &SignedEntitlement| verify_entitlement(e, &payments(), at(90_000)).map(drop);
    assert_eq!(verdict(&credential), Ok(()), "the control");
    assert_eq!(vouched(&assertion), Ok(()), "the control");
    assert_eq!(paid(&entitlement), Ok(()), "the control");

    for at_byte in [60, 200] {
        let broken = |set: &SignatureSet| with_flipped(set, at_byte);
        let mut cert = f.cert.clone();
        cert.identity_sig = broken(&cert.identity_sig);
        assert_eq!(verify_cert(&cert, &f.anchors), Err(CertError::BadSignature));
        let forged = |cert: &Certificate, sig: SignatureSet| {
            Credential::from_parts(credential.claims().clone(), cert.clone(), sig)
                .expect("a credential")
        };
        assert_eq!(
            verdict(&forged(&cert, credential.signature().clone())),
            Err(CredError::BadCert)
        );
        assert_eq!(
            verdict(&forged(&f.cert, broken(credential.signature()))),
            Err(CredError::BadSignature)
        );
        let forged = Assertion::from_parts(
            assertion.claims().clone(),
            f.cert.clone(),
            broken(assertion.signature()),
        )
        .expect("an assertion");
        assert_eq!(vouched(&forged), Err(AssertError::BadSignature));
        // the paper is whole, and its holder has signed with one of his two keys only
        let mut shown = held(&assertion);
        shown.proof = HolderProof {
            signatures: broken(&shown.proof.signatures),
            ..shown.proof
        };
        let answer = verify_assertion(
            &assertion,
            &shown.paper(),
            &f.anchors,
            &placement(),
            now(ISSUED),
            &f.rules,
            &ACCOUNT,
        );
        assert_eq!(answer.map(drop), Err(AssertError::Proof(ProofError::Bad)));
        let forged = SignedEntitlement::from_parts(
            entitlement.claims().clone(),
            *entitlement.key(),
            broken(entitlement.signature()),
        )
        .expect("an entitlement");
        assert_eq!(paid(&forged), Err(EntitlementError::BadSignature));
    }
}

/// The largest credential and the largest assertion the claims allow, with the keys and signatures of
/// the suite of new keys, are written and read under `DOCUMENT_MAX`. A stronger suite with longer
/// signatures turns this red before it turns a sign-in red.
#[test]
fn the_largest_documents_fit_the_limit() {
    let f = fixture();
    let scopes: Vec<Scope> = (0..MAX_SCOPES)
        .map(|i| {
            Scope::App(AppScope {
                space: SpaceId::from_bytes([u8::try_from(i).expect("64 scopes"); 16]),
                perms: AppPerms::READ,
            })
        })
        .collect();
    let mut claims = claims_of(grant());
    claims.scopes = Some(Scopes::new(scopes).expect("the most scopes"));
    claims.hardware = Some(chip_key(HardwareChip::ALL[0]));
    claims.sso = Some(SsoClaim {
        provider: SmallText::new(&"p".repeat(64)).expect("the longest provider"),
        auth_time: at(u64::MAX),
    });
    let bytes = signed_credential(&f.cred, &f.cert, claims)
        .encode()
        .expect("the largest credential is written");
    assert!(bytes.len() <= DOCUMENT_MAX as usize);
    assert!(Credential::decode(&bytes).is_ok());

    let mut claims = assertion_claims();
    claims.groups = (0..MAX_GROUPS)
        .map(|i| {
            let mut id = [0xFF; 16];
            id[..8].copy_from_slice(&(i as u64).to_be_bytes());
            UserGroupId::from_bytes(id)
        })
        .collect();
    let payload = azlin_creds::Canonical::canonical_bytes(&claims).expect("the claims");
    let sig = f.cred.over(&azlin_creds::MEMBER_ASSERT_V2, &payload);
    let bytes = Assertion::from_parts(claims, f.cert.clone(), sig)
        .expect("an assertion")
        .encode()
        .expect("the largest assertion is written");
    assert!(bytes.len() <= DOCUMENT_MAX as usize);
    assert!(Assertion::decode(&bytes).is_ok());
}

/// What stands around the signed part is signed by nobody. If a reader skipped a key there, whoever passes a
/// paper on could give it a second form, and somebody who compares bytes would take it for another paper.
#[test]
fn a_paper_has_one_form_only() {
    let (f, credential) = issue_fixture();
    let entitlement = entitlement();
    for (what, bytes) in [
        ("credential", credential.encode().expect("bytes")),
        ("assertion", assertion(&f).encode().expect("bytes")),
        ("entitlement", entitlement.encode().expect("bytes")),
    ] {
        let read = |bytes: &[u8]| match what {
            "credential" => Credential::decode(bytes).map(drop),
            "assertion" => Assertion::decode(bytes).map(drop),
            _ => SignedEntitlement::decode(bytes).map(drop),
        };
        assert_eq!(read(&bytes), Ok(()), "{what}: the control");
        let whole = azlin_cbor::decode(&bytes, &BIG).expect("one item");
        let list = Value::Array(vec![Value::Uint(1)]);
        for (key, value) in [(4, Value::Uint(1)), (0, list)] {
            let second =
                azlin_cbor::encode(&with_key(&whole, key, value), &BIG).expect("the second form");
            assert_eq!(
                read(&second),
                Err(WireError::UnknownField(key)),
                "{what} with the key {key} around it"
            );
        }
    }
}
