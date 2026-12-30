//! The refresh frames (planning/architecture.md section 2.4): the request (signatures over the connection) and
//! the answer (a grant or a refusal), their strict canonical CBOR, the vectors `refresh_request.json` and
//! `refresh_answer.json`.

use azlin_cbor::{encode, IntMapBuilder, ShapeError, Value};
use azlin_creds::{
    verify_credential_bytes, AccountNotice, CanonicalError, Credential, OwnDevice,
    RefreshAnswerWire, RefreshFrom, RefreshRequest, WireError, CREDENTIAL_MAX, MAX_OWN,
};
use azlin_regbase::{
    sign_key_proof, verify_key_proof, AccountId, AsksFrom, ClientVersion, CredentialNonce,
    DayStart, DeviceId, DocumentKey, HardwareSignature, KeyProof, MemberId, ProofKeys, RefusalWord,
    SetError, SignatureSet, Way,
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

/// The credential that the fixture's device got last.
const LAST: CredentialNonce = CredentialNonce::from_bytes([0x55; 16]);

/// The third question of the fixture's device since it got that credential.
const ASKS: AsksFrom = AsksFrom::Device {
    device: DeviceId::from_bytes([0x33; 16]),
    last: Some(LAST),
    attempt: 3,
};

/// The first question of a device that never had a credential.
const ASKS_FIRST: AsksFrom = AsksFrom::Device {
    device: DeviceId::from_bytes([0x33; 16]),
    last: None,
    attempt: 1,
};

/// The proof of `from` over the fixture's connection.
fn proof_of(from: &AsksFrom, key: &DocumentKey) -> KeyProof {
    sign_key_proof(from, &account(), &EXPORTER, key, &mut ent()).expect("a proof")
}

/// The proof of the fixture's device.
fn key_proof() -> KeyProof {
    proof_of(&ASKS, device_key())
}

/// The proof of the fixture's app principal.
fn app_proof() -> KeyProof {
    proof_of(&AsksFrom::App(app()), app_key())
}

/// The key that comes out of the code on somebody's paper.
fn paper_key() -> DocumentKey {
    document_key(34)
}

/// The signatures of somebody who has only that code.
fn recovery_signatures() -> SignatureSet {
    proof_of(&AsksFrom::Recovery(MEMBER), &paper_key()).signature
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
        last: Some(LAST),
        attempt: 3,
    }
}

/// The question of a device that never had a credential.
fn of_a_new_device() -> RefreshFrom {
    RefreshFrom::Device {
        device: device(),
        proof: proof_of(&ASKS_FIRST, device_key()),
        last: None,
        attempt: 1,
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
                attempt,
            },
            RefreshFrom::Device {
                device: other,
                proof: other_proof,
                last: other_last,
                attempt: other_attempt,
            },
        ) => {
            device == other
                && proof == other_proof
                && last == other_last
                && attempt == other_attempt
        }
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

/// What a question says is what its signature is about, after it was sent and read too.
#[test]
fn a_question_says_what_was_signed() {
    let paper = paper_key();
    for (name, original) in valid_requests() {
        let bytes = original.encode().expect("encodes");
        let read = RefreshRequest::decode(&bytes).expect("decodes");
        let (key, proof) = match &read.from {
            RefreshFrom::Device { proof, .. } => (device_key(), proof.clone()),
            RefreshFrom::App { proof, .. } => (app_key(), proof.clone()),
            RefreshFrom::Recovering { signatures, .. } => {
                let signature = signatures.clone();
                let hardware = None;
                let proof = KeyProof {
                    signature,
                    hardware,
                };
                (&paper, proof)
            }
        };
        let keys = ProofKeys {
            public: key.public(),
            hardware: None,
        };
        // The signature of the chip in one of them is made up, and has its own test.
        let proof = KeyProof {
            hardware: None,
            ..proof
        };
        let checked = verify_key_proof(&read.from.says(), &account(), &EXPORTER, &keys, &proof);
        assert_eq!(checked, Ok(()), "{name}");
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
            .put(8, Value::Bytes(vec![0x55; 16]))
            .put(9, Value::Uint(3));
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
            by_hand(1, device().as_bytes())
                .put(4, set(&proof_of(&ASKS_FIRST, device_key()).signature))
                .put(9, Value::Uint(1)),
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
            if kind == 1 {
                map = map.put(9, Value::Uint(1));
            }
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
            .put(9, Value::Uint(1))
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
    let attempt = |number: u64| (9u64, Value::Uint(number));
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
        (1, vec![signed(), attempt(1)]),
        (1, vec![signed(), last(16), attempt(1)]),
        (1, vec![signed(), last(16), attempt(4_294_967_295)]),
        (2, vec![signed()]),
        (3, vec![signed(), way(1)]),
        (3, vec![signed(), way(2)]),
    ] {
        assert!(made(kind, fields).is_ok(), "the control of case {kind}");
    }
    for (what, kind, fields) in [
        ("a device without a signature", 1, vec![attempt(1)]),
        (
            "a device that only knows its last credential",
            1,
            vec![last(16), attempt(1)],
        ),
        (
            "a last credential of 15 bytes",
            1,
            vec![signed(), last(15), attempt(1)],
        ),
        (
            "a device that does not count its questions",
            1,
            vec![signed(), last(16)],
        ),
        (
            "a number above 32 bits",
            1,
            vec![signed(), last(16), attempt(4_294_967_296)],
        ),
        ("a device with a way", 1, vec![signed(), way(1), attempt(1)]),
        ("an app without a signature", 2, vec![]),
        ("an app with a last credential", 2, vec![signed(), last(16)]),
        ("an app that counts", 2, vec![signed(), attempt(1)]),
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
        (
            "a recovery that counts",
            3,
            vec![signed(), way(1), attempt(1)],
        ),
        ("case 0", 0, vec![signed()]),
        ("case 4", 4, vec![signed()]),
        (
            "64 bytes where a signature set belongs",
            1,
            vec![(4, Value::Bytes(vec![0x5a; 64])), attempt(1)],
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
            .put(9, Value::Uint(1))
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
    let answer = RefreshAnswerWire::granted(vec![0xc7; 300], None, Vec::new());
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

/// Each thing that the servers may say about an account.
fn notices() -> [AccountNotice; 5] {
    [
        AccountNotice::EndsSoon {
            ends_on: day(20_097),
        },
        AccountNotice::Ended {
            ended_on: day(20_085),
            read_only_from: day(20_099),
        },
        AccountNotice::ReadOnly {
            ended_on: day(20_000),
        },
        AccountNotice::Banned {
            closes_on: day(20_110),
        },
        AccountNotice::Archived,
    ]
}

fn valid_answers() -> Vec<(&'static str, RefreshAnswerWire)> {
    let (_, credential) = real_credential();
    let of_the_app = app_credential().encode().expect("encodes");
    vec![
        (
            "granted_device",
            RefreshAnswerWire::granted(credential, Some(notices()[1]), own()),
        ),
        (
            "granted_app",
            RefreshAnswerWire::granted(of_the_app, None, Vec::new()),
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
        (
            "not_the_newest",
            RefreshAnswerWire::NotTheNewest { attempt: 4 },
        ),
    ]
}

#[test]
fn s9e_refresh_an_answer_round_trips_byte_for_byte() {
    for (name, original) in valid_answers() {
        let bytes = original.encode().expect("encodes");
        let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
        assert_eq!(original, decoded, "{name}");
        assert_eq!(
            decoded.encode().expect("again").as_slice(),
            bytes.as_slice(),
            "{name}"
        );
    }
    for notice in notices() {
        let answer = RefreshAnswerWire::granted(vec![9; 40], Some(notice), Vec::new());
        let bytes = answer.encode().expect("encodes");
        assert_eq!(RefreshAnswerWire::decode(&bytes), Ok(answer));
    }
    for reason in RefusalWord::ALL {
        let answer = RefreshAnswerWire::refused(*reason, None, None);
        let bytes = answer.encode().expect("encodes");
        assert_eq!(RefreshAnswerWire::decode(&bytes), Ok(answer));
    }
}

#[test]
fn s9e_refresh_the_credential_in_an_answer_verifies() {
    let (f, credential_bytes) = real_credential();
    let answer = RefreshAnswerWire::granted(credential_bytes, None, Vec::new());
    let bytes = answer.encode().expect("encodes");
    let decoded = RefreshAnswerWire::decode(&bytes).expect("decodes");
    let RefreshAnswerWire::Granted {
        credential: inner, ..
    } = decoded
    else {
        panic!("a credential: {decoded:?}");
    };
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

/// Nobody writes a grant that a reader refuses.
#[test]
fn s9e_refresh_a_grant_keeps_to_its_limits() {
    let written = |credential: usize, devices: usize| {
        let own = own().into_iter().cycle().take(devices).collect();
        RefreshAnswerWire::granted(vec![9; credential], None, own).encode()
    };
    assert!(written(1, 0).is_ok());
    assert!(written(CREDENTIAL_MAX, MAX_OWN).is_ok());
    for (what, answer) in [
        ("an empty credential", written(0, 0)),
        (
            "a credential above the limit",
            written(CREDENTIAL_MAX + 1, 0),
        ),
        ("too many devices", written(40, MAX_OWN + 1)),
    ] {
        assert_eq!(answer, Err(CanonicalError::NotCanonical), "{what}");
    }
}

/// The longest answer there can be fits into the 32 KiB that a client reads.
#[test]
fn s9e_refresh_the_longest_answer_fits() {
    let own = OwnDevice {
        device: device(),
        last_seen: day(49_710),
        twice_on: Some(day(49_710)),
    };
    let notice = AccountNotice::Ended {
        ended_on: day(49_710),
        read_only_from: day(49_724),
    };
    let answer =
        RefreshAnswerWire::granted(vec![9; CREDENTIAL_MAX], Some(notice), vec![own; MAX_OWN]);
    let bytes = answer.encode().expect("it fits");
    assert!(bytes.len() <= 32 * 1024, "{} bytes", bytes.len());
    assert_eq!(RefreshAnswerWire::decode(&bytes), Ok(answer));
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
    let attempt = |number: u64| (7u64, Value::Uint(number));
    let notice = |parts: &[(u64, u64)]| {
        let parts = parts
            .iter()
            .map(|(key, number)| (*key, Value::Uint(*number)));
        let map = parts.fold(IntMapBuilder::new(), |map, (key, value)| {
            map.put(key, value)
        });
        (2u64, map.build().expect("a notice"))
    };
    // The controls.
    assert!(RefreshAnswerWire::decode(&answer_map(vec![cred()])).is_ok());
    assert!(RefreshAnswerWire::decode(&answer_map(vec![reason("unauthorized")])).is_ok());
    assert!(RefreshAnswerWire::decode(&answer_map(vec![attempt(4_294_967_295)])).is_ok());
    let good = answer_map(vec![cred(), devices(vec![one(86_400, 0)])]);
    assert!(RefreshAnswerWire::decode(&good).is_ok());
    let good = answer_map(vec![cred(), notice(&[(1, 2), (2, 0), (3, 86_400)])]);
    assert!(RefreshAnswerWire::decode(&good).is_ok());
    for (name, bytes, expected) in [
        (
            "both",
            answer_map(vec![cred(), reason("unauthorized")]),
            WireError::Malformed,
        ),
        (
            "none of them",
            answer_map(vec![(4, Value::Uint(0))]),
            WireError::Malformed,
        ),
        (
            "a credential, and that it is not the newest question",
            answer_map(vec![cred(), attempt(1)]),
            WireError::Malformed,
        ),
        (
            "a refusal, and that it is not the newest question",
            answer_map(vec![reason("unauthorized"), attempt(1)]),
            WireError::Malformed,
        ),
        (
            "the end of a hold on a question that is not the newest",
            answer_map(vec![(4, Value::Uint(5)), attempt(1)]),
            WireError::Malformed,
        ),
        (
            "a number above 32 bits",
            answer_map(vec![attempt(4_294_967_296)]),
            WireError::OutOfRange(7),
        ),
        (
            "an empty credential",
            answer_map(vec![(1, Value::Bytes(Vec::new()))]),
            WireError::Malformed,
        ),
        (
            "an unknown reason word",
            answer_map(vec![reason("past_due")]),
            WireError::UnknownWord,
        ),
        (
            "a notice that is a number",
            answer_map(vec![cred(), (2, Value::Uint(1))]),
            WireError::Shape(ShapeError::NotAnIntMap),
        ),
        (
            "a notice that does not say which one it is",
            answer_map(vec![cred(), notice(&[(2, 86_400)])]),
            WireError::Shape(ShapeError::Missing(1)),
        ),
        (
            "a notice without its day",
            answer_map(vec![cred(), notice(&[(1, 1)])]),
            WireError::Shape(ShapeError::Missing(2)),
        ),
        (
            "a paid time that has ended, and no day on which something changes",
            answer_map(vec![cred(), notice(&[(1, 2), (2, 86_400)])]),
            WireError::Shape(ShapeError::Missing(3)),
        ),
        (
            "a paid time that ends in the middle of a day",
            answer_map(vec![cred(), notice(&[(1, 1), (2, 86_401)])]),
            WireError::OutOfRange(2),
        ),
        (
            "an account that is read only from the middle of a day on",
            answer_map(vec![cred(), notice(&[(1, 2), (2, 0), (3, 86_401)])]),
            WireError::OutOfRange(3),
        ),
        (
            "a notice on a refusal",
            answer_map(vec![reason("unauthorized"), notice(&[(1, 1), (2, 0)])]),
            WireError::Malformed,
        ),
        (
            "a notice that nobody knows on a refusal",
            answer_map(vec![reason("unauthorized"), notice(&[(1, 99)])]),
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

/// The servers are newer than the program and say something that it has no text for. It gets its credential all the
/// same: without one nobody could open the account until he has installed the update.
#[test]
fn a_notice_of_a_newer_server_costs_nobody_his_credential() {
    let unknown = IntMapBuilder::new()
        .put(1, Value::Uint(5))
        .put(9, Value::Text("something new".to_string()));
    let notice = unknown.build().expect("a notice");
    let bytes = answer_map(vec![(1, Value::Bytes(vec![9; 40])), (2, notice)]);
    let without = RefreshAnswerWire::granted(vec![9; 40], None, Vec::new());
    assert_eq!(RefreshAnswerWire::decode(&bytes), Ok(without));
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
                "last 55 x16 and attempt 3 (a new device: none and 1), exporter e7 x64, device key 31, app key 32, key of the recovery way 34, chip signature 5b x64, client 3.14.159",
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
                    if let RefreshAnswerWire::Granted { credential, .. } = &a {
                        let whole = Credential::decode(credential).expect("whole");
                        let device = whole.claims().device;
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
