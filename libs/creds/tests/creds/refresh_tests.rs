//! The refresh frames (patch P-S9e-4; planning/architecture.md section 2.4, 5.3, DRIFT X-D-07): the request
//! (signatures over the connection, or the token of a device without a key) and the answer (a grant or a refusal),
//! their strict canonical CBOR, the secrets that never print, the vectors `refresh_request.json` and
//! `refresh_answer.json`.

use azlin_cbor::{encode, IntMapBuilder, Value};
use azlin_creds::{
    verify_credential_bytes, CanonicalError, Credential, FamilyToken, RefreshAnswerWire,
    RefreshFrom, RefreshRequest, WireError, CREDENTIAL_MAX, MAX_NOTICES,
};
use azlin_keys::Secret;
use azlin_regbase::{
    sign_key_proof, AccountId, ClientVersion, DayStart, DeviceId, FamilyId, HardwareSignature,
    KeyProof, MemberId, ProofPurpose, RefusalWord, SetError, SignatureSet, SmallText, Way,
};

use crate::support::*;
use crate::vectors::{app_credential, check_or_update, parse_json, vector_path, Row};

fn account() -> AccountId {
    AccountId::from_bytes([0x11; 16])
}

fn device() -> DeviceId {
    DeviceId::from_bytes([0x33; 16])
}

fn app() -> MemberId {
    MemberId::from_bytes([0x77; 16])
}

fn token() -> FamilyToken {
    FamilyToken::new(
        FamilyId::from_bytes([0x44; 16]),
        Secret::from_bytes([0x07; 32]),
    )
}

/// The proof of the fixture's device over the fixture's connection.
fn key_proof() -> KeyProof {
    sign_key_proof(
        ProofPurpose::Refresh,
        &account(),
        device().as_bytes(),
        &EXPORTER,
        device_key(),
        &mut ent(),
    )
    .expect("a proof")
}

/// The proof of the fixture's app principal.
fn app_proof() -> KeyProof {
    sign_key_proof(
        ProofPurpose::AppRefresh,
        &account(),
        app().as_bytes(),
        &EXPORTER,
        app_key(),
        &mut ent(),
    )
    .expect("a proof")
}

/// The signatures of somebody who has only the code on his paper. Key 34 is the key that comes out of it.
fn recovery_signatures() -> SignatureSet {
    sign_key_proof(
        ProofPurpose::Recovery,
        &account(),
        MEMBER.as_bytes(),
        &EXPORTER,
        &document_key(34),
        &mut ent(),
    )
    .expect("a proof")
    .signature
}

/// 64 bytes in the place of a chip's signature. These tests read and write frames; whether it is one
/// is asked where the row of the device is.
fn chip_signature() -> HardwareSignature {
    HardwareSignature::from_bytes([0x5b; 64])
}

fn request(from: RefreshFrom) -> RefreshRequest {
    RefreshRequest {
        account: account(),
        from,
        client: ClientVersion::new(3, 14, 159),
    }
}

fn of_the_device(proof: KeyProof) -> RefreshFrom {
    RefreshFrom::Device {
        device: device(),
        proof,
    }
}

fn without_key() -> RefreshFrom {
    RefreshFrom::WithoutKey {
        device: device(),
        token: token(),
    }
}

fn of_the_app(proof: KeyProof) -> RefreshFrom {
    RefreshFrom::App {
        member: app(),
        proof,
    }
}

fn recovering(way: Way) -> RefreshFrom {
    RefreshFrom::Recovering {
        member: MEMBER,
        way,
        signatures: recovery_signatures(),
    }
}

/// The four cases as numbers, so that two requests of different cases are never the same.
fn case(from: &RefreshFrom) -> u8 {
    match from {
        RefreshFrom::Device { .. } => 1,
        RefreshFrom::App { .. } => 2,
        RefreshFrom::WithoutKey { .. } => 3,
        RefreshFrom::Recovering { .. } => 4,
    }
}

fn same_from(a: &RefreshFrom, b: &RefreshFrom) -> bool {
    match (a, b) {
        (
            RefreshFrom::Device { device, proof },
            RefreshFrom::Device {
                device: other,
                proof: other_proof,
            },
        ) => device == other && proof == other_proof,
        (
            RefreshFrom::App { member, proof },
            RefreshFrom::App {
                member: other,
                proof: other_proof,
            },
        ) => member == other && proof == other_proof,
        (
            RefreshFrom::WithoutKey { device, token },
            RefreshFrom::WithoutKey {
                device: other,
                token: other_token,
            },
        ) => {
            device == other
                && token.family() == other_token.family()
                && token.secret().ct_eq(other_token.secret())
        }
        (
            RefreshFrom::Recovering {
                member,
                way,
                signatures,
            },
            RefreshFrom::Recovering {
                member: other,
                way: other_way,
                signatures: other_signatures,
            },
        ) => member == other && way == other_way && signatures == other_signatures,
        (a, b) => {
            assert_ne!(case(a), case(b), "one case that is not compared above");
            false
        }
    }
}

fn same_request(a: &RefreshRequest, b: &RefreshRequest) -> bool {
    a.account == b.account && a.client == b.client && same_from(&a.from, &b.from)
}

fn valid_requests() -> Vec<(&'static str, RefreshRequest)> {
    vec![
        ("without_key", request(without_key())),
        ("device", request(of_the_device(key_proof()))),
        (
            "device_and_chip",
            request(of_the_device(key_proof().with_hardware(chip_signature()))),
        ),
        ("app", request(of_the_app(app_proof()))),
        ("recovering_code", request(recovering(Way::Code))),
        ("recovering_contacts", request(recovering(Way::Contacts))),
    ]
}

#[test]
fn s9e_refresh_a_request_round_trips_byte_for_byte() {
    for (name, original) in valid_requests() {
        let bytes = original.encode().expect("encodes");
        let decoded = RefreshRequest::decode(&bytes).expect("decodes");
        assert!(same_request(&original, &decoded), "{name}");
        assert_eq!(
            decoded.encode().expect("again").as_slice(),
            bytes.as_slice(),
            "{name}"
        );
    }
}

/// The first fields of a request by hand: the account, the case, whose request it is, the version.
fn by_hand(kind: u64, subject: &[u8; 16]) -> IntMapBuilder {
    by_hand_from(kind, subject, version(ClientVersion::new(3, 14, 159)))
}

fn by_hand_from(kind: u64, subject: &[u8; 16], client: Value) -> IntMapBuilder {
    IntMapBuilder::new()
        .put(1, Value::Bytes(account().as_bytes().to_vec()))
        .put(2, Value::Uint(kind))
        .put(3, Value::Bytes(subject.to_vec()))
        .put(7, client)
}

fn version(v: ClientVersion) -> Value {
    Value::Array(vec![
        Value::Uint(u64::from(v.major())),
        Value::Uint(u64::from(v.minor())),
        Value::Uint(u64::from(v.patch())),
    ])
}

fn written(map: IntMapBuilder) -> Vec<u8> {
    encode(&map.build().expect("a map"), &BIG).expect("encodes")
}

/// The writer is made by hand, because the secret of a token never passes through a `Value`. It has to
/// write exactly what the codec writes for the same map: the keys rise, each number in its shortest form.
#[test]
fn s9e_refresh_the_writer_is_the_codecs_canonical_form() {
    let mut r = request(without_key());
    for client in [
        ClientVersion::new(0, 0, 0),
        ClientVersion::new(23, 24, 255),
        ClientVersion::new(256, 1, 65_535),
    ] {
        r.client = client;
        let map = by_hand_from(3, device().as_bytes(), version(client))
            .put(4, Value::Bytes(vec![0x44; 16]))
            .put(5, Value::Bytes(vec![0x07; 32]));
        assert_eq!(
            r.encode().expect("encodes").as_slice(),
            written(map).as_slice(),
            "{client}"
        );
    }
    let set = |signatures: &SignatureSet| Value::Bytes(signatures.as_bytes().to_vec());
    let chip = Value::Bytes(vec![0x5b; 64]);
    for (from, map) in [
        (
            of_the_device(key_proof()),
            by_hand(1, device().as_bytes()).put(6, set(&key_proof().signature)),
        ),
        (
            of_the_app(app_proof().with_hardware(chip_signature())),
            by_hand(2, app().as_bytes())
                .put(6, set(&app_proof().signature))
                .put(8, chip),
        ),
        (
            recovering(Way::Contacts),
            by_hand(4, MEMBER.as_bytes())
                .put(6, set(&recovery_signatures()))
                .put(9, Value::Uint(2)),
        ),
    ] {
        let kind = case(&from);
        assert_eq!(
            request(from).encode().expect("encodes").as_slice(),
            written(map).as_slice(),
            "case {kind}"
        );
    }
}

/// A request with one signature of two is refused when it is read: with the Ed25519 one alone, and with
/// the ML-DSA one alone. No part of the node ever sees it.
#[test]
fn s9e_refresh_a_document_with_one_signature_of_two_is_refused() {
    for (kind, whole) in [
        (1, key_proof().signature),
        (2, app_proof().signature),
        (4, recovery_signatures()),
    ] {
        for left in 0..2 {
            let mut map = by_hand(kind, &[0x33; 16]).put(6, Value::Bytes(half_of(&whole, left)));
            if kind == 4 {
                map = map.put(9, Value::Uint(1));
            }
            assert_eq!(
                RefreshRequest::decode(&written(map)).err(),
                Some(WireError::Signature(SetError::Missing)),
                "case {kind}, only signature {left}"
            );
        }
    }
}

/// The signature of a chip stands beside the signature of a device's key. Beside a token there is nothing
/// it could belong to, and one of another length is none.
#[test]
fn s9e_refresh_a_chips_signature_stands_beside_a_key_proof_only() {
    let decode = |map: IntMapBuilder| RefreshRequest::decode(&written(map)).map(|r| r.from);
    let by_key = || {
        by_hand(1, device().as_bytes())
            .put(6, Value::Bytes(key_proof().signature.as_bytes().to_vec()))
    };
    let chip = |len: usize| Value::Bytes(vec![0x5b; len]);
    match decode(by_key().put(8, chip(64))) {
        Ok(RefreshFrom::Device { proof, .. }) => assert_eq!(proof.hardware, Some(chip_signature())),
        other => panic!("a device with a chip's signature: {other:?}"),
    }
    for len in [0, 63, 65] {
        assert!(
            decode(by_key().put(8, chip(len))).is_err(),
            "{len} bytes of a chip"
        );
    }
    let by_token = || {
        by_hand(3, device().as_bytes())
            .put(4, Value::Bytes(vec![0x44; 16]))
            .put(5, Value::Bytes(vec![0x07; 32]))
    };
    assert!(decode(by_token()).is_ok(), "the control");
    assert!(decode(by_token().put(8, chip(64))).is_err());
    let with_a_code = || {
        by_hand(4, MEMBER.as_bytes())
            .put(6, Value::Bytes(recovery_signatures().as_bytes().to_vec()))
            .put(9, Value::Uint(1))
    };
    assert!(decode(with_a_code()).is_ok(), "the control");
    assert!(decode(with_a_code().put(8, chip(64))).is_err());
}

/// Each case has exactly its own fields. A device that has a key and sends a token is not a case at all:
/// somebody who read the token on the way would get the credential of the device with it.
#[test]
fn s9e_refresh_each_case_has_its_own_fields_and_no_others() {
    let family = || (4u64, Value::Bytes(vec![0x44; 16]));
    let secret = || (5u64, Value::Bytes(vec![0x07; 32]));
    let set = Value::Bytes(key_proof().signature.as_bytes().to_vec());
    let signed = || (6u64, set.clone());
    let way = |number: u64| (9u64, Value::Uint(number));
    let made = |kind: u64, fields: Vec<(u64, Value)>| {
        let map = fields
            .into_iter()
            .fold(by_hand(kind, &[0x33; 16]), |map, (key, value)| {
                map.put(key, value)
            });
        RefreshRequest::decode(&written(map))
    };
    for (kind, fields) in [
        (1, vec![signed()]),
        (2, vec![signed()]),
        (3, vec![family(), secret()]),
        (4, vec![signed(), way(1)]),
        (4, vec![signed(), way(2)]),
    ] {
        assert!(made(kind, fields).is_ok(), "the control of case {kind}");
    }
    for (what, kind, fields) in [
        ("a device with a token", 1, vec![family(), secret()]),
        ("a device with both", 1, vec![family(), secret(), signed()]),
        ("a device with nothing", 1, vec![]),
        ("a device with a way", 1, vec![signed(), way(1)]),
        ("an app with a token", 2, vec![family(), secret()]),
        ("an app with both", 2, vec![family(), secret(), signed()]),
        ("a token without its secret", 3, vec![family()]),
        ("a token without its family", 3, vec![secret()]),
        (
            "a token beside a signature",
            3,
            vec![family(), secret(), signed()],
        ),
        ("a signature for a device without a key", 3, vec![signed()]),
        ("a recovery without its way", 4, vec![signed()]),
        ("a recovery without a signature", 4, vec![way(1)]),
        (
            "a recovery with a token",
            4,
            vec![family(), secret(), way(1)],
        ),
        (
            "a recovery with a way nobody knows",
            4,
            vec![signed(), way(3)],
        ),
        ("a recovery with way 0", 4, vec![signed(), way(0)]),
        ("case 0", 0, vec![signed()]),
        ("case 5", 5, vec![signed()]),
        (
            "a short secret",
            3,
            vec![family(), (5, Value::Bytes(vec![0x07; 31]))],
        ),
        (
            "64 bytes where a signature set belongs",
            1,
            vec![(6, Value::Bytes(vec![0x5a; 64]))],
        ),
    ] {
        assert!(made(kind, fields).is_err(), "{what} is accepted");
    }
}

/// The request as it was before: a number for who, a number for how, and the challenge beside the
/// signature. Nobody reads it, whatever it carries.
#[test]
fn s9e_refresh_a_request_of_the_old_form_is_not_read() {
    let old = |how: u64| {
        IntMapBuilder::new()
            .put(1, Value::Bytes(account().as_bytes().to_vec()))
            .put(2, Value::Uint(1))
            .put(3, Value::Bytes(device().as_bytes().to_vec()))
            .put(4, Value::Uint(how))
            .put(9, version(ClientVersion::new(3, 14, 159)))
    };
    let token = old(1)
        .put(5, Value::Bytes(vec![0x44; 16]))
        .put(6, Value::Bytes(vec![0x07; 32]));
    let key = old(2)
        .put(7, Value::Bytes(vec![0x0c; 16]))
        .put(8, Value::Bytes(key_proof().signature.as_bytes().to_vec()));
    for (what, map) in [("a token", token), ("a key", key)] {
        assert!(RefreshRequest::decode(&written(map)).is_err(), "{what}");
    }
}

#[test]
fn s9e_refresh_a_hostile_request_is_refused() {
    let (_, original) = valid_requests().remove(0);
    let bytes = original.encode().expect("encodes");
    // Every truncation and every extension.
    for len in 0..bytes.len() {
        assert!(
            RefreshRequest::decode(&bytes[..len]).is_err(),
            "cut at {len}"
        );
    }
    let mut longer = bytes.to_vec();
    longer.push(0);
    assert!(RefreshRequest::decode(&longer).is_err());
    // Every single byte flip is refused or decodes to something that is not the original (a flipped
    // byte of the account decodes, to another account).
    for position in 0..bytes.len() {
        let mut flipped = bytes.to_vec();
        flipped[position] ^= 0x01;
        if let Ok(decoded) = RefreshRequest::decode(&flipped) {
            assert!(
                !same_request(&decoded, &original),
                "byte {position}: a changed request decodes to the original"
            );
        }
    }
    let from = |client: Value| {
        by_hand_from(3, device().as_bytes(), client)
            .put(4, Value::Bytes(vec![0x44; 16]))
            .put(5, Value::Bytes(vec![0x07; 32]))
    };
    let base = || from(version(ClientVersion::new(3, 14, 159)));
    // Client versions: two parts, a part above u16, a text.
    for (name, client) in [
        (
            "two parts",
            Value::Array(vec![Value::Uint(1), Value::Uint(2)]),
        ),
        (
            "a part above u16",
            Value::Array(vec![Value::Uint(1), Value::Uint(2), Value::Uint(65_536)]),
        ),
        ("a text", Value::Text("1.2.3".to_string())),
    ] {
        let bytes = written(from(client));
        assert!(RefreshRequest::decode(&bytes).is_err(), "{name}");
    }
    // An unknown key is ignored, a key `crit` lists and nobody knows is refused.
    let ignored = written(base().put(30, Value::Uint(1)));
    assert!(RefreshRequest::decode(&ignored).is_ok());
    let required = written(base().put(30, Value::Uint(1)).crit(&[30]));
    assert!(RefreshRequest::decode(&required).is_err());
}

#[test]
fn s9e_refresh_a_token_never_prints() {
    let r = request(without_key());
    let text = format!("{r:?} {:?} {:?}", r.from, token());
    assert!(text.contains("***"), "{text}");
    assert!(!text.contains("0707"), "the secret's bytes in {text}");
    assert!(!text.contains("07, 07"), "the secret's bytes in {text}");
    let whole_family = "44".repeat(16);
    assert!(!text.contains(&whole_family), "a whole family id in {text}");
    let key = request(of_the_device(key_proof()));
    let text = format!("{key:?}");
    let set = key_proof().signature;
    for start in [50, 138] {
        assert!(
            !text.contains(&to_hex(&set.as_bytes()[start..start + 16])),
            "a piece of a signature in {text}"
        );
    }
    // The answer too.
    let answer = RefreshAnswerWire::granted(vec![1, 2, 3], Some(token()), None, Vec::new());
    let text = format!("{answer:?}");
    assert!(!text.contains("0707") && text.contains("***"), "{text}");
}

fn real_credential() -> (Fixture, Vec<u8>) {
    let (f, credential) = issue_fixture();
    let bytes = credential.encode().expect("encodes");
    (f, bytes)
}

fn word(w: &str) -> SmallText {
    SmallText::new(w).expect("a word")
}

fn same_answer(a: &RefreshAnswerWire, b: &RefreshAnswerWire) -> bool {
    let tokens = match (&a.token, &b.token) {
        (None, None) => true,
        (Some(x), Some(y)) => x.family() == y.family() && x.secret().ct_eq(y.secret()),
        _ => false,
    };
    tokens
        && a.credential == b.credential
        && a.family_expires_at == b.family_expires_at
        && a.notices == b.notices
        && a.reason == b.reason
        && a.spent_nothing == b.spent_nothing
        && a.hold_until == b.hold_until
        && a.min_client == b.min_client
}

fn day(n: u64) -> DayStart {
    DayStart::from_start(at(n * 86_400)).expect("a day start")
}

fn valid_answers() -> Vec<(&'static str, RefreshAnswerWire)> {
    let (_, credential) = real_credential();
    let of_the_app = app_credential().encode().expect("encodes");
    vec![
        (
            "granted_device",
            RefreshAnswerWire::granted(
                credential,
                Some(token()),
                Some(day(20_090)),
                vec![word("sign_in_soon")],
            ),
        ),
        (
            "granted_app",
            RefreshAnswerWire::granted(of_the_app, None, None, Vec::new()),
        ),
        (
            "refused_token_reuse",
            RefreshAnswerWire::refused(RefusalWord::TokenReuse, false, None, None),
        ),
        (
            "refused_pending",
            RefreshAnswerWire::refused(
                RefusalWord::DevicePending,
                true,
                Some(at(1_900_000_000)),
                None,
            ),
        ),
        (
            "refused_too_old",
            RefreshAnswerWire::refused(
                RefusalWord::ClientTooOld,
                true,
                None,
                Some(ClientVersion::new(2, 0, 70_u16)),
            ),
        ),
    ]
}

#[test]
fn s9e_refresh_an_answer_round_trips_byte_for_byte() {
    for (name, original) in valid_answers() {
        let bytes = original.encode().expect("encodes");
        let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
        assert!(same_answer(&original, &decoded), "{name}");
        assert_eq!(
            decoded.encode().expect("again").as_slice(),
            bytes.as_slice(),
            "{name}"
        );
    }
    for reason in RefusalWord::ALL {
        let answer = RefreshAnswerWire::refused(*reason, false, None, None);
        let bytes = answer.encode().expect("encodes");
        let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
        assert_eq!(decoded.reason, Some(*reason));
    }
}

#[test]
fn s9e_refresh_the_credential_in_an_answer_verifies() {
    let (f, credential_bytes) = real_credential();
    let answer = RefreshAnswerWire::granted(credential_bytes, Some(token()), None, Vec::new());
    let bytes = answer.encode().expect("encodes");
    let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
    let inner = decoded.credential.expect("a credential");
    assert!(Credential::decode(&inner).is_ok());
    assert!(verify_credential_bytes(
        &inner,
        &shown(),
        &f.anchors,
        &placement(),
        now(ISSUED),
        &f.rules
    )
    .is_ok());
}

#[test]
fn s9e_refresh_an_answer_is_a_grant_or_a_refusal_and_nothing_else() {
    let cred = || Some(vec![9u8; 40]);
    let mk = |credential: Option<Vec<u8>>, reason: Option<RefusalWord>| RefreshAnswerWire {
        credential,
        token: None,
        family_expires_at: None,
        notices: Vec::new(),
        reason,
        spent_nothing: false,
        hold_until: None,
        min_client: None,
    };
    let refused = |a: RefreshAnswerWire| a.encode().err() == Some(CanonicalError::NotCanonical);
    assert!(mk(cred(), None).encode().is_ok());
    assert!(mk(None, Some(RefusalWord::Unauthorized)).encode().is_ok());
    assert!(refused(mk(cred(), Some(RefusalWord::Unauthorized))), "both");
    assert!(refused(mk(None, None)), "neither");
    assert!(refused(mk(Some(Vec::new()), None)), "an empty credential");
    assert!(
        refused(mk(Some(vec![0; CREDENTIAL_MAX + 1]), None)),
        "a credential above the limit"
    );
    assert!(mk(Some(vec![0; CREDENTIAL_MAX]), None).encode().is_ok());
    let mut a = mk(None, Some(RefusalWord::Unauthorized));
    a.token = Some(token());
    assert!(refused(a), "a token on a refusal");
    let mut a = mk(None, Some(RefusalWord::Unauthorized));
    a.family_expires_at = Some(day(1));
    assert!(refused(a), "a family expiry on a refusal");
    let mut a = mk(None, Some(RefusalWord::Unauthorized));
    a.notices = vec![word("x")];
    assert!(refused(a), "notices on a refusal");
    let mut a = mk(cred(), None);
    a.spent_nothing = true;
    assert!(refused(a), "spent_nothing on a grant");
    let mut a = mk(cred(), None);
    a.hold_until = Some(at(5));
    assert!(refused(a), "a hold on a grant");
    let mut a = mk(cred(), None);
    a.min_client = Some(ClientVersion::new(1, 0, 0));
    assert!(refused(a), "a minimum version on a grant");
    let mut a = mk(cred(), None);
    a.notices = (0..=MAX_NOTICES).map(|i| word(&format!("n{i}"))).collect();
    assert!(refused(a), "too many notices");
    let mut a = mk(cred(), None);
    a.notices = vec![SmallText::new("Not A Word").expect("printable")];
    assert!(refused(a), "a notice that is no machine word");
    let mut a = mk(cred(), None);
    a.notices = (0..MAX_NOTICES).map(|i| word(&format!("n{i}"))).collect();
    assert!(a.encode().is_ok(), "the most notices");
}

fn answer_map(entries: Vec<(u64, Value)>) -> Vec<u8> {
    let mut b = IntMapBuilder::new();
    for (key, value) in entries {
        b = b.put(key, value);
    }
    encode(&b.build().expect("a map"), &BIG).expect("encodes")
}

#[test]
fn s9e_refresh_a_hostile_answer_is_refused() {
    let cred = || (1u64, Value::Bytes(vec![9; 40]));
    let reason = |w: &str| (6u64, Value::Text(w.to_string()));
    // The controls.
    assert!(RefreshAnswerWire::decode(&answer_map(vec![cred()])).is_ok());
    assert!(RefreshAnswerWire::decode(&answer_map(vec![reason("unauthorized")])).is_ok());
    for (name, bytes, expected) in [
        (
            "both",
            answer_map(vec![cred(), reason("unauthorized")]),
            WireError::Malformed,
        ),
        (
            "neither",
            answer_map(vec![(4, Value::Uint(0))]),
            WireError::Malformed,
        ),
        (
            "an unknown reason word",
            answer_map(vec![reason("past_due")]),
            WireError::UnknownWord,
        ),
        (
            "spent_nothing written as false",
            answer_map(vec![reason("unauthorized"), (7, Value::Bool(false))]),
            WireError::NotCanonical,
        ),
        (
            "a family without a secret",
            answer_map(vec![cred(), (2, Value::Bytes(vec![1; 16]))]),
            WireError::Malformed,
        ),
        (
            "a secret without a family",
            answer_map(vec![cred(), (3, Value::Bytes(vec![1; 32]))]),
            WireError::Malformed,
        ),
        (
            "a family expiry that is not a day start",
            answer_map(vec![cred(), (4, Value::Uint(86_400 * 5 + 1))]),
            WireError::OutOfRange(4),
        ),
        (
            "five notices",
            answer_map(vec![
                cred(),
                (
                    5,
                    Value::Array((0..5).map(|i| Value::Text(format!("n{i}"))).collect()),
                ),
            ]),
            WireError::TooMany,
        ),
        (
            "an empty notices array",
            answer_map(vec![cred(), (5, Value::Array(Vec::new()))]),
            WireError::NotCanonical,
        ),
        (
            "a notice that is a number",
            answer_map(vec![cred(), (5, Value::Array(vec![Value::Uint(1)]))]),
            WireError::Malformed,
        ),
        (
            "a notice that is no machine word",
            answer_map(vec![
                cred(),
                (5, Value::Array(vec![Value::Text("Not A Word".to_string())])),
            ]),
            WireError::Malformed,
        ),
        (
            "a spent flag on a grant",
            answer_map(vec![cred(), (7, Value::Bool(true))]),
            WireError::Malformed,
        ),
    ] {
        assert_eq!(
            RefreshAnswerWire::decode(&bytes).err(),
            Some(expected),
            "{name}"
        );
    }
    // Every truncation of a real answer is refused.
    let (_, original) = valid_answers().remove(0);
    let bytes = original.encode().expect("encodes");
    for len in 0..bytes.len() {
        assert!(
            RefreshAnswerWire::decode(&bytes[..len]).is_err(),
            "cut at {len}"
        );
    }
}

fn request_rows() -> Vec<Row> {
    valid_requests()
        .into_iter()
        .map(|(name, r)| {
            let bytes = r.encode().expect("encodes");
            Row::new(
                &format!("refresh_request_{name}"),
                "refresh_request",
                "",
                &to_hex(&bytes),
                "token secret 07 x32, family 44 x16, exporter e7 x64, device key 31, app key 32, key of the recovery way 34, chip signature 5b x64, client 3.14.159",
                "ok",
            )
        })
        .collect()
}

fn answer_rows() -> Vec<Row> {
    valid_answers()
        .into_iter()
        .map(|(name, a)| {
            let bytes = a.encode().expect("encodes");
            Row::new(
                &format!("refresh_answer_{name}"),
                "refresh_answer",
                "",
                &to_hex(&bytes),
                "credential: credential_device_wire for the device, credential_app_wire for the app",
                "ok",
            )
        })
        .collect()
}

#[test]
fn s9e_14_the_refresh_request_vectors_are_what_the_crate_computes() {
    check_or_update("refresh_request.json", &request_rows());
}

#[test]
fn s9e_14_the_refresh_answer_vectors_are_what_the_crate_computes() {
    check_or_update("refresh_answer.json", &answer_rows());
}

#[test]
fn s9e_14_the_refresh_vector_files_decode_without_the_code_that_wrote_them() {
    for file in ["refresh_request.json", "refresh_answer.json"] {
        let text = std::fs::read_to_string(vector_path(file)).unwrap_or_else(|e| {
            panic!("{file} is missing ({e}): UPDATE_VECTORS=1 writes it, never in CI")
        });
        let rows = parse_json(&text);
        assert!(!rows.is_empty());
        for row in rows {
            let bytes = from_hex(&row.hex);
            match row.kind.as_str() {
                "refresh_request" => {
                    let r = RefreshRequest::decode(&bytes).expect("a request");
                    assert_eq!(
                        r.encode().expect("again").as_slice(),
                        bytes.as_slice(),
                        "{}",
                        row.name
                    );
                }
                "refresh_answer" => {
                    let a = RefreshAnswerWire::decode(&bytes).expect("an answer");
                    // Who reads these files to write a client sees whose credential an answer carries.
                    if let Some(inner) = &a.credential {
                        let device = Credential::decode(inner).expect("whole").claims().device;
                        let for_a_device = row.name == "refresh_answer_granted_device";
                        assert_eq!(device.is_some(), for_a_device, "{}", row.name);
                    }
                    assert_eq!(
                        a.encode().expect("again").as_slice(),
                        bytes.as_slice(),
                        "{}",
                        row.name
                    );
                }
                other => panic!("{}: an unknown kind {other}", row.name),
            }
        }
    }
}
