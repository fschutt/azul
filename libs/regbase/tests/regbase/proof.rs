//! S9A-27 `key_proofs` and S9A-28 `the_signing_input_is_pinned`: what a device signs when it refreshes
//! with its key and when it says `hello`. All of it is over the connection.

use std::collections::BTreeSet;

use azlin_keys::sign::{ENVELOPE_V2, LOG_RECORD_V1, POINTER_V2};
use azlin_regbase::sign::{
    APP_HELLO_V1, APP_REFRESH_V2, HELLO_V1, PROOF_DOMAINS, RECOVERY_V1, REFRESH_V2,
};
use azlin_regbase::{
    hello_message, proof_message, sign_hello_proof, sign_key_proof, signing_input,
    verify_hello_proof, verify_key_proof, AccountId, AsksFrom, Challenge, CredentialNonce,
    DeviceId, DocumentKey, Domain, Exporter, HelloFrom, HelloProof, KeyFault, KeyProof, MemberId,
    ProofError, ProofKeys, SignatureSet, SignerPublic,
};

use crate::common::{filler_signer, hex, records, signing_key, Counting, Failing};

fn account(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

/// The question of the device with this id: the second one since it got the credential 6.
fn device(n: u8) -> AsksFrom {
    AsksFrom::Device {
        device: DeviceId::from_bytes([n; 16]),
        last: Some(CredentialNonce::from_bytes([6; 16])),
        attempt: 2,
    }
}

/// Everybody who can ask, all with the id of this byte.
fn everybody(n: u8) -> [AsksFrom; 3] {
    let member = MemberId::from_bytes([n; 16]);
    [device(n), AsksFrom::App(member), AsksFrom::Recovery(member)]
}

fn exporter(n: u8) -> Exporter {
    Exporter::from_bytes([n; Exporter::LEN])
}

/// The proof of `from` for account 1 on connection 3.
fn proof_for(from: &AsksFrom, key: &DocumentKey) -> KeyProof {
    sign_key_proof(from, &account(1), &exporter(3), key, &mut Counting(70)).unwrap()
}

fn verify_on(
    connection: u8,
    from: &AsksFrom,
    account: &AccountId,
    public: &SignerPublic,
    proof: &KeyProof,
) -> Result<(), ProofError> {
    let keys = ProofKeys {
        public,
        hardware: None,
    };
    verify_key_proof(from, account, &exporter(connection), &keys, proof)
}

fn verify(from: &AsksFrom, public: &SignerPublic, proof: &KeyProof) -> Result<(), ProofError> {
    verify_on(3, from, &account(1), public, proof)
}

#[test]
fn s9a_27_a_proof_holds_for_exactly_its_purpose_account_subject_and_connection() {
    let key = signing_key(7);
    let public = key.public();
    for (at, from) in everybody(2).iter().enumerate() {
        let proof = proof_for(from, &key);
        for other in &everybody(2) {
            let want = if other == from {
                Ok(())
            } else {
                Err(ProofError::Bad)
            };
            assert_eq!(verify(other, public, &proof), want, "{from:?} as {other:?}");
        }
        assert_eq!(
            verify_on(3, from, &account(9), public, &proof),
            Err(ProofError::Bad),
            "account"
        );
        assert_eq!(
            verify(&everybody(9)[at], public, &proof),
            Err(ProofError::Bad),
            "subject"
        );
        assert_eq!(
            verify_on(9, from, &account(1), public, &proof),
            Err(ProofError::Bad),
            "the proof of one connection on another"
        );
        // the account and the subject are not interchangeable (same 16 bytes, other slot)
        assert_eq!(
            verify_on(3, &everybody(1)[at], &account(2), public, &proof),
            Err(ProofError::Bad),
            "swapped"
        );
        // another key, and bytes that are no key
        for foreign in [signing_key(8).public(), &filler_signer(0)] {
            assert_eq!(verify(from, foreign, &proof), Err(ProofError::Bad));
        }
    }
}

/// A server has got one question of Anna's laptop. It cannot send it again as a later one, or as one after
/// another credential.
#[test]
fn a_question_cannot_be_sent_again_with_other_numbers() {
    let key = signing_key(7);
    let id = DeviceId::from_bytes([2; 16]);
    let asks = |last: Option<u8>, attempt| AsksFrom::Device {
        device: id,
        last: last.map(|byte| CredentialNonce::from_bytes([byte; 16])),
        attempt,
    };
    let all = [
        asks(None, 1),
        asks(None, 2),
        asks(Some(0), 1),
        asks(Some(6), 1),
        asks(Some(6), 2),
        asks(Some(6), 512),
        asks(Some(7), 1),
    ];
    for from in &all {
        let proof = proof_for(from, &key);
        for other in &all {
            let good = verify(other, key.public(), &proof).is_ok();
            assert_eq!(good, other == from, "{from:?} as {other:?}");
        }
    }
}

/// One changed bit anywhere in either signature refuses the proof. Every eighth byte of the first one and
/// a few of the second one are enough to see that both are read to the end.
#[test]
fn s9a_27_a_changed_signature_is_refused() {
    let key = signing_key(7);
    let proof = proof_for(&device(2), &key);
    let places =
        (0..64)
            .step_by(8)
            .map(|byte| (0, byte))
            .chain([(0, 63), (1, 0), (1, 2000), (1, 4626)]);
    for (signature, byte) in places {
        let mut set = records(proof.signature.as_bytes());
        set.records[signature].bytes[byte] ^= 0x10;
        let changed = KeyProof {
            signature: SignatureSet::from_bytes(&set.to_bytes()).unwrap(),
            ..proof.clone()
        };
        assert_eq!(
            verify(&device(2), key.public(), &changed),
            Err(ProofError::Bad),
            "signature {signature} byte {byte}"
        );
    }
    assert_eq!(verify(&device(2), key.public(), &proof), Ok(()));
}

#[test]
fn s9a_27_the_domains_are_distinct_and_listed_literally() {
    let domains = everybody(2).map(|from| from.domain());
    assert_eq!(domains, [REFRESH_V2, APP_REFRESH_V2, RECOVERY_V1]);
    let listed: Vec<&str> = PROOF_DOMAINS.iter().map(Domain::as_str).collect();
    assert_eq!(
        listed,
        [
            "azlin-refresh-v2",
            "azlin-app-refresh-v2",
            "azlin-recovery-v1",
            "azlin-hello-v1",
            "azlin-app-hello-v1",
            "azlin-peer-v1",
            "azlin-drop-v1",
        ]
    );
    let domains: BTreeSet<&str> = listed.iter().copied().collect();
    assert_eq!(domains.len(), PROOF_DOMAINS.len());
    for domain in PROOF_DOMAINS {
        assert!(domain.is_wellformed(), "{domain:?}");
    }
    // and none is one of the domains azlin-keys defines
    for other in [ENVELOPE_V2, POINTER_V2, LOG_RECORD_V1] {
        assert!(!domains.contains(other.as_str()));
    }
}

/// The message, byte for byte: `domain || 0x00 || account || device || has one || last || attempt || exporter`
/// for a device, and `domain || 0x00 || account || member || exporter` for an app.
#[test]
fn s9a_27_the_message_is_the_domain_and_then_each_part() {
    let name = "617a6c696e2d726566726573682d763200";
    let (account_and_device, connection) = ("01".repeat(16) + &"02".repeat(16), "03".repeat(64));
    let message = proof_message(&device(2), &account(1), &exporter(3));
    let last = "06".repeat(16);
    assert_eq!(
        hex(&message),
        format!("{name}{account_and_device}01{last}00000002{connection}")
    );
    let first = AsksFrom::Device {
        device: DeviceId::from_bytes([2; 16]),
        last: None,
        attempt: 0x0102_0304,
    };
    let message = proof_message(&first, &account(1), &exporter(3));
    let last = "00".repeat(16);
    assert_eq!(
        hex(&message),
        format!("{name}{account_and_device}00{last}01020304{connection}")
    );
    let app = AsksFrom::App(MemberId::from_bytes([2; 16]));
    let message = proof_message(&app, &account(1), &exporter(3));
    let name = hex(b"azlin-app-refresh-v2\0");
    assert_eq!(
        hex(&message),
        format!("{name}{account_and_device}{connection}")
    );
}

/// Somebody with his recovery code signs in and then says `hello`, on one connection. Both messages have the
/// one name for this key, and it is a name that no device and no app signs under.
#[test]
fn a_recovery_way_has_a_name_of_its_own() {
    let member = MemberId::from_bytes([2; 16]);
    let message = proof_message(&AsksFrom::Recovery(member), &account(1), &exporter(3));
    let mut expected = b"azlin-recovery-v1\0".to_vec();
    expected.extend([1u8; 16]);
    expected.extend([2u8; 16]);
    expected.extend([3u8; 64]);
    assert_eq!(message, expected);
    assert_eq!(
        hello_message(&HelloFrom::Recovery(member), &account(1), &exporter(3)),
        expected
    );
}

#[test]
fn s9a_27_a_challenge_comes_from_the_entropy_seam_and_fails_with_it() {
    let mut entropy = Counting(0);
    let first = Challenge::generate(&mut entropy).expect("entropy");
    let second = Challenge::generate(&mut entropy).expect("entropy");
    assert_ne!(first, second);
    assert_eq!(first.as_bytes()[0], 1);
    assert!(Challenge::generate(&mut Failing).is_err());
    // no random bytes, no proof
    let proof = sign_key_proof(
        &device(2),
        &account(1),
        &exporter(3),
        &signing_key(7),
        &mut Failing,
    );
    assert!(matches!(proof, Err(KeyFault::Entropy(_))));
}

// ---- hello --------------------------------------------------------------------------------------

const DEVICE: HelloFrom = HelloFrom::Device(DeviceId::from_bytes([2; 16]));

fn hello(from: &HelloFrom, n: u8, key: &DocumentKey) -> HelloProof {
    sign_hello_proof(from, &account(1), &exporter(n), key, &mut Counting(71)).unwrap()
}

/// `domain || 0x00 || account || device || exporter`.
#[test]
fn the_hello_message_has_the_connection_in_it() {
    let message = hello_message(&DEVICE, &account(1), &exporter(4));
    let mut expected = b"azlin-hello-v1\0".to_vec();
    expected.extend([1u8; 16]);
    expected.extend([2u8; 16]);
    expected.extend([4u8; 64]);
    assert_eq!(message, expected);
    // an app principal with the same 16 bytes as id signs under a domain of its own
    let app = HelloFrom::App(MemberId::from_bytes([2; 16]));
    assert!(hello_message(&app, &account(1), &exporter(4)).starts_with(b"azlin-app-hello-v1\0"));
}

/// Whoever records a `hello` and sends it on a connection of his own is refused: his connection has
/// another exporter.
#[test]
fn a_proof_from_another_connection_is_refused() {
    let key = signing_key(7);
    let named = key.public().id();
    let proof = hello(&DEVICE, 4, &key);
    let on = |n: u8| verify_hello_proof(&DEVICE, &account(1), &exporter(n), &named, None, &proof);
    assert_eq!(on(4), Ok(()));
    assert_eq!(on(5), Err(ProofError::Bad));
}

#[test]
fn a_hello_of_another_device_account_or_kind_is_refused() {
    let key = signing_key(7);
    let named = key.public().id();
    let proof = hello(&DEVICE, 4, &key);
    let other_device = HelloFrom::Device(DeviceId::from_bytes([9; 16]));
    let app = HelloFrom::App(MemberId::from_bytes([2; 16]));
    for (what, from, who) in [
        ("device", other_device, account(1)),
        ("account", DEVICE, account(9)),
        ("kind", app, account(1)),
    ] {
        assert_eq!(
            verify_hello_proof(&from, &who, &exporter(4), &named, None, &proof),
            Err(ProofError::Bad),
            "{what}"
        );
    }
}

/// The key a `hello` brings counts only when it is the one named: a thief who signs with a key of his own
/// and brings that key is refused, and so is one who brings the right key and signs with his.
#[test]
fn a_hello_with_another_key_than_the_named_one_is_refused() {
    let (key, thief) = (signing_key(7), signing_key(8));
    let named = key.public().id();
    let check = |proof: &HelloProof| {
        verify_hello_proof(&DEVICE, &account(1), &exporter(4), &named, None, proof)
    };
    let own = hello(&DEVICE, 4, &thief);
    assert_eq!(check(&own), Err(ProofError::OtherKey));
    let dressed = HelloProof {
        public: key.public().clone(),
        ..own
    };
    assert_eq!(check(&dressed), Err(ProofError::Bad));
}

/// A proof made for a refresh is no `hello`, although the same key made it.
#[test]
fn a_refresh_proof_is_no_hello() {
    let key = signing_key(7);
    let refresh = proof_for(&device(2), &key);
    let as_hello = HelloProof {
        public: key.public().clone(),
        signature: refresh.signature,
        hardware: None,
    };
    assert_eq!(
        verify_hello_proof(
            &DEVICE,
            &account(1),
            &exporter(3),
            &key.public().id(),
            None,
            &as_hello
        ),
        Err(ProofError::Bad)
    );
}

/// S9A-28: the preimage of every signature is `domain || 0x00 || bytes`, built once by
/// azlin-keys and re-exported here; the value is pinned as a hex literal.
#[test]
fn s9a_28_the_signing_input_is_pinned() {
    let input = signing_input(&REFRESH_V2, &[0, 1, 2, 3]);
    assert_eq!(hex(&input), "617a6c696e2d726566726573682d76320000010203");
    // a second pin: another domain, another message
    let input = signing_input(&APP_REFRESH_V2, b"abc");
    assert_eq!(
        hex(&input),
        "617a6c696e2d6170702d726566726573682d763200616263",
    );
    // and the shape in words: domain, one NUL, bytes
    assert_eq!(
        signing_input(&APP_REFRESH_V2, b"x"),
        b"azlin-app-refresh-v2\0x".to_vec()
    );
    // the empty message is the domain and its NUL
    assert_eq!(
        signing_input(&REFRESH_V2, &[]),
        b"azlin-refresh-v2\0".to_vec()
    );
}

/// A domain over 64 bytes, with a NUL, a space, a control byte or a byte above ASCII is not
/// well-formed (azlin-keys' `Domain::is_wellformed`, the check every domain constant of the engine
/// passes).
#[test]
fn s9a_28_a_bad_domain_is_refused() {
    // a domain is a 'static str: leak the built ones (a test)
    let long: &'static str = Box::leak("a".repeat(65).into_boxed_str());
    let exactly_64: &'static str = Box::leak("a".repeat(64).into_boxed_str());
    assert_eq!((long.len(), exactly_64.len()), (65, 64));
    assert!(!Domain::new(long).is_wellformed());
    assert!(Domain::new(exactly_64).is_wellformed());
    for bad in [
        "",
        "azlin\0v1",
        "azlin v1",
        "azlin\tv1",
        "azlin-caf\u{e9}-v1",
        "azlin\u{7f}v1",
    ] {
        assert!(!Domain::new(bad).is_wellformed(), "{bad:?}");
    }
    for good in ["azlin-refresh-v1", "a", "azlin-x-v2"] {
        assert!(Domain::new(good).is_wellformed(), "{good:?}");
    }
}

/// Two different domains never give the same input for the same bytes, whatever the bytes (the 0x00
/// ends the domain).
#[test]
fn s9a_28_two_domains_never_give_the_same_input() {
    let domains = [
        REFRESH_V2,
        APP_REFRESH_V2,
        HELLO_V1,
        APP_HELLO_V1,
        ENVELOPE_V2,
        POINTER_V2,
        LOG_RECORD_V1,
        Domain::new("azlin-refresh-v20"),
        Domain::new("azlin-refresh"),
    ];
    let messages: [&[u8]; 6] = [b"", b"x", b"\0", b"-v2\0", b"\0-v2", b"refresh-v2\0xyz"];
    let mut inputs = BTreeSet::new();
    let mut count = 0;
    for domain in &domains {
        for message in messages {
            inputs.insert(signing_input(domain, message));
            count += 1;
        }
    }
    assert_eq!(
        inputs.len(),
        count,
        "a collision between two (domain, bytes) pairs"
    );
    // a prefix domain shifts bytes into the message but the NUL keeps the inputs apart
    assert_ne!(
        signing_input(&Domain::new("azlin-refresh"), b"-v2\0x"),
        signing_input(&REFRESH_V2, b"x")
    );
}
