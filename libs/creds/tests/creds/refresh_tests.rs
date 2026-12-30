//! The refresh frames (planning/architecture.md section 2.4): the request (signatures over the connection) and
//! the answer (a grant or a refusal), their strict canonical CBOR, the vectors `refresh_request.json` and
//! `refresh_answer.json`.

use azlin_cbor::{encode, IntMapBuilder, Value};
use azlin_creds::{
    verify_credential_bytes, CanonicalError, Credential, OwnDevice, RefreshAnswerWire, RefreshFrom,
    RefreshRequest, WireError, CREDENTIAL_MAX, MAX_NOTICES, MAX_OWN,
};
use azlin_regbase::{
    sign_key_proof, AccountId, ClientVersion, CredentialNonce, DayStart, DeviceId,
    HardwareSignature, KeyProof, MemberId, ProofPurpose, RefusalWord, SetError, SignatureSet,
    SmallText, Way,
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
        last: Some(CredentialNonce::from_bytes([0x55; 16])),
    }
}

/// The question of a device that never had a credential.
fn of_a_new_device() -> RefreshFrom {
    RefreshFrom::Device {
        device: device(),
        proof: key_proof(),
        last: None,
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

/// The cases as numbers, so that two requests of different cases are never the same.
fn case(from: &RefreshFrom) -> u8 {
    match from {
        RefreshFrom::Device { .. } => 1,
        RefreshFrom::App { .. } => 2,
        RefreshFrom::Recovering { .. } => 3,
    }
}

fn same_from(a: &RefreshFrom, b: &RefreshFrom) -> bool {
    match (a, b) {
        (
            RefreshFrom::Device {
                device,
                proof,
                last,
            },
            RefreshFrom::Device {
                device: other,
                proof: other_proof,
                last: other_last,
            },
        ) => device == other && proof == other_proof && last == other_last,
        (
            RefreshFrom::App { member, proof },
            RefreshFrom::App {
                member: other,
                proof: other_proof,
            },
        ) => member == other && proof == other_proof,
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
        ("device", request(of_the_device(key_proof()))),
        ("new_device", request(of_a_new_device())),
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
        .put(5, client)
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

/// The number of each field and of each case, written here a second time: a client in another language is
/// made from them.
#[test]
fn s9e_refresh_the_fields_have_the_numbers_of_the_plan() {
    let set = |signatures: &SignatureSet| Value::Bytes(signatures.as_bytes().to_vec());
    for client in [
        ClientVersion::new(0, 0, 0),
        ClientVersion::new(23, 24, 255),
        ClientVersion::new(256, 1, 65_535),
    ] {
        let mut r = request(of_the_device(key_proof()));
        r.client = client;
        let map = by_hand_from(1, device().as_bytes(), version(client))
            .put(4, set(&key_proof().signature))
            .put(8, Value::Bytes(vec![0x55; 16]));
        assert_eq!(
            r.encode().expect("encodes").as_slice(),
            written(map).as_slice(),
            "{client}"
        );
    }
    let chip = Value::Bytes(vec![0x5b; 64]);
    for (from, map) in [
        (
            of_a_new_device(),
            by_hand(1, device().as_bytes()).put(4, set(&key_proof().signature)),
        ),
        (
            of_the_app(app_proof().with_hardware(chip_signature())),
            by_hand(2, app().as_bytes())
                .put(4, set(&app_proof().signature))
                .put(6, chip),
        ),
        (
            recovering(Way::Contacts),
            by_hand(3, MEMBER.as_bytes())
                .put(4, set(&recovery_signatures()))
                .put(7, Value::Uint(2)),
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
        (3, recovery_signatures()),
    ] {
        for left in 0..2 {
            let mut map = by_hand(kind, &[0x33; 16]).put(4, Value::Bytes(half_of(&whole, left)));
            if kind == 3 {
                map = map.put(7, Value::Uint(1));
            }
            assert_eq!(
                RefreshRequest::decode(&written(map)).err(),
                Some(WireError::Signature(SetError::Missing)),
                "case {kind}, only signature {left}"
            );
        }
    }
}

/// The signature of a chip stands beside the signature of a device's key. A recovery way has no chip, and a
/// signature of another length is none.
#[test]
fn s9e_refresh_a_chips_signature_stands_beside_a_key_proof_only() {
    let decode = |map: IntMapBuilder| RefreshRequest::decode(&written(map)).map(|r| r.from);
    let by_key = || {
        by_hand(1, device().as_bytes())
            .put(4, Value::Bytes(key_proof().signature.as_bytes().to_vec()))
    };
    let chip = |len: usize| Value::Bytes(vec![0x5b; len]);
    match decode(by_key().put(6, chip(64))) {
        Ok(RefreshFrom::Device { proof, .. }) => assert_eq!(proof.hardware, Some(chip_signature())),
        other => panic!("a device with a chip's signature: {other:?}"),
    }
    for len in [0, 63, 65] {
        assert!(
            decode(by_key().put(6, chip(len))).is_err(),
            "{len} bytes of a chip"
        );
    }
    let with_a_code = || {
        by_hand(3, MEMBER.as_bytes())
            .put(4, Value::Bytes(recovery_signatures().as_bytes().to_vec()))
            .put(7, Value::Uint(1))
    };
    assert!(decode(with_a_code()).is_ok(), "the control");
    assert!(decode(with_a_code().put(6, chip(64))).is_err());
}

/// Each case has exactly its own fields, and each of them signs. A device that names itself and shows
/// anything else gets no credential: somebody who read it on the way would get the credential of the device
/// with it.
#[test]
fn s9e_refresh_each_case_has_its_own_fields_and_no_others() {
    let last = |len: usize| (8u64, Value::Bytes(vec![0x55; len]));
    let set = Value::Bytes(key_proof().signature.as_bytes().to_vec());
    let signed = || (4u64, set.clone());
    let way = |number: u64| (7u64, Value::Uint(number));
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
        (1, vec![signed(), last(16)]),
        (2, vec![signed()]),
        (3, vec![signed(), way(1)]),
        (3, vec![signed(), way(2)]),
    ] {
        assert!(made(kind, fields).is_ok(), "the control of case {kind}");
    }
    for (what, kind, fields) in [
        ("a device without a signature", 1, vec![]),
        (
            "a device that only knows its last credential",
            1,
            vec![last(16)],
        ),
        ("a last credential of 15 bytes", 1, vec![signed(), last(15)]),
        ("a device with a way", 1, vec![signed(), way(1)]),
        ("an app without a signature", 2, vec![]),
        ("an app with a last credential", 2, vec![signed(), last(16)]),
        ("a recovery without its way", 3, vec![signed()]),
        ("a recovery without a signature", 3, vec![way(1)]),
        (
            "a recovery with a last credential",
            3,
            vec![signed(), way(1), last(16)],
        ),
        (
            "a recovery with a way nobody knows",
            3,
            vec![signed(), way(3)],
        ),
        ("a recovery with way 0", 3, vec![signed(), way(0)]),
        ("case 0", 0, vec![signed()]),
        ("case 4", 4, vec![signed()]),
        (
            "64 bytes where a signature set belongs",
            1,
            vec![(4, Value::Bytes(vec![0x5a; 64]))],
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
        by_hand_from(1, device().as_bytes(), client)
            .put(4, Value::Bytes(key_proof().signature.as_bytes().to_vec()))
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
fn s9e_refresh_no_whole_id_and_no_signature_prints() {
    let text = format!("{:?}", request(of_the_device(key_proof())));
    for whole in ["11".repeat(16), "33".repeat(16)] {
        assert!(!text.contains(&whole), "a whole id in {text}");
        assert!(text.contains(&whole[..8]), "the start of it in {text}");
    }
    let set = key_proof().signature;
    for start in [50, 138] {
        assert!(
            !text.contains(&to_hex(&set.as_bytes()[start..start + 16])),
            "a piece of a signature in {text}"
        );
    }
    // The answer says how long the credential is, and none of its bytes.
    let answer = RefreshAnswerWire::granted(vec![0xc7; 300], Vec::new(), Vec::new());
    let text = format!("{answer:?}");
    assert!(text.contains("300"), "{text}");
    assert!(
        !text.contains("199") && !text.contains("c7c7"),
        "bytes of the credential in {text}"
    );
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
    a.credential == b.credential
        && a.notices == b.notices
        && a.own == b.own
        && a.reason == b.reason
        && a.hold_until == b.hold_until
        && a.min_client == b.min_client
}

fn day(n: u64) -> DayStart {
    DayStart::from_start(at(n * 86_400)).expect("a day start")
}

/// The laptop that asks, and a phone whose key somebody has copied.
fn own() -> Vec<OwnDevice> {
    vec![
        OwnDevice {
            device: device(),
            last_seen: day(20_090),
            twice_on: None,
        },
        OwnDevice {
            device: DeviceId::from_bytes([0x34; 16]),
            last_seen: day(20_089),
            twice_on: Some(day(20_088)),
        },
    ]
}

fn valid_answers() -> Vec<(&'static str, RefreshAnswerWire)> {
    let (_, credential) = real_credential();
    let of_the_app = app_credential().encode().expect("encodes");
    vec![
        (
            "granted_device",
            RefreshAnswerWire::granted(credential, vec![word("sign_in_soon")], own()),
        ),
        (
            "granted_app",
            RefreshAnswerWire::granted(of_the_app, Vec::new(), Vec::new()),
        ),
        (
            "refused_unauthorized",
            RefreshAnswerWire::refused(RefusalWord::Unauthorized, None, None),
        ),
        (
            "refused_pending",
            RefreshAnswerWire::refused(RefusalWord::DevicePending, Some(at(1_900_000_000)), None),
        ),
        (
            "refused_too_old",
            RefreshAnswerWire::refused(
                RefusalWord::ClientTooOld,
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
        let answer = RefreshAnswerWire::refused(*reason, None, None);
        let bytes = answer.encode().expect("encodes");
        let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
        assert_eq!(decoded.reason, Some(*reason));
    }
}

#[test]
fn s9e_refresh_the_credential_in_an_answer_verifies() {
    let (f, credential_bytes) = real_credential();
    let answer = RefreshAnswerWire::granted(credential_bytes, Vec::new(), Vec::new());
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
        notices: Vec::new(),
        own: Vec::new(),
        reason,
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
    a.notices = vec![word("x")];
    assert!(refused(a), "notices on a refusal");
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
    let mut a = mk(None, Some(RefusalWord::Unauthorized));
    a.own = own();
    assert!(refused(a), "devices on a refusal");
    let many = |n: usize| own().into_iter().cycle().take(n).collect::<Vec<_>>();
    let mut a = mk(cred(), None);
    a.own = many(MAX_OWN + 1);
    assert!(refused(a), "too many devices");
}

/// The longest answer there can be fits into the 32 KiB that a client reads.
#[test]
fn s9e_refresh_the_longest_answer_fits() {
    let own = OwnDevice {
        device: device(),
        last_seen: day(49_710),
        twice_on: Some(day(49_710)),
    };
    let longest = format!("n{}", "o".repeat(63));
    let answer = RefreshAnswerWire::granted(
        vec![9; CREDENTIAL_MAX],
        vec![word(&longest); MAX_NOTICES],
        vec![own; MAX_OWN],
    );
    let bytes = answer.encode().expect("it fits");
    assert!(bytes.len() <= 32 * 1024, "{} bytes", bytes.len());
    let back = RefreshAnswerWire::decode(&bytes).expect("and can be read");
    assert!(same_answer(&answer, &back));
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
    let reason = |w: &str| (3u64, Value::Text(w.to_string()));
    let one = |last_seen: u64, twice_on: u64| {
        IntMapBuilder::new()
            .put(1, Value::Bytes(vec![0x33; 16]))
            .put(2, Value::Uint(last_seen))
            .put(3, Value::Uint(twice_on))
            .build()
            .expect("a device")
    };
    let devices = |devices: Vec<Value>| (6u64, Value::Array(devices));
    // The controls.
    assert!(RefreshAnswerWire::decode(&answer_map(vec![cred()])).is_ok());
    assert!(RefreshAnswerWire::decode(&answer_map(vec![reason("unauthorized")])).is_ok());
    let good = answer_map(vec![cred(), devices(vec![one(86_400, 0)])]);
    assert!(RefreshAnswerWire::decode(&good).is_ok());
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
            "five notices",
            answer_map(vec![
                cred(),
                (
                    2,
                    Value::Array((0..5).map(|i| Value::Text(format!("n{i}"))).collect()),
                ),
            ]),
            WireError::TooMany,
        ),
        (
            "an empty notices array",
            answer_map(vec![cred(), (2, Value::Array(Vec::new()))]),
            WireError::NotCanonical,
        ),
        (
            "a notice that is a number",
            answer_map(vec![cred(), (2, Value::Array(vec![Value::Uint(1)]))]),
            WireError::Malformed,
        ),
        (
            "a notice that is no machine word",
            answer_map(vec![
                cred(),
                (2, Value::Array(vec![Value::Text("Not A Word".to_string())])),
            ]),
            WireError::Malformed,
        ),
        (
            "the end of a hold on a grant",
            answer_map(vec![cred(), (4, Value::Uint(5))]),
            WireError::Malformed,
        ),
        (
            "a device seen in the middle of a day",
            answer_map(vec![cred(), devices(vec![one(86_401, 0)])]),
            WireError::OutOfRange(2),
        ),
        (
            "a line from the middle of a day",
            answer_map(vec![cred(), devices(vec![one(86_400, 7)])]),
            WireError::OutOfRange(3),
        ),
        (
            "an empty list of devices",
            answer_map(vec![cred(), devices(Vec::new())]),
            WireError::NotCanonical,
        ),
        (
            "51 devices",
            answer_map(vec![cred(), devices(vec![one(86_400, 0); MAX_OWN + 1])]),
            WireError::TooMany,
        ),
        (
            "devices on a refusal",
            answer_map(vec![reason("unauthorized"), devices(vec![one(86_400, 0)])]),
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
                "nonce 55 x16, exporter e7 x64, device key 31, app key 32, key of the recovery way 34, chip signature 5b x64, client 3.14.159",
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
