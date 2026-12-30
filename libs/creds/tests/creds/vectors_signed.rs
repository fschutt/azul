//! The golden vectors of the member assertion and of the entitlement (the brief's S9E-14, the assertion
//! and entitlement half): `tests/vectors/member_assert_v2.json` and `tests/vectors/entitlement_v3.json`.
//! They pin the canonical bytes, the secrets and the signature sets; `member_assert_v2.json` has also what
//! the holder signs when he shows the paper, once for each kind of receiver. A second test reads the FILES alone
//! and verifies every row through the crate's decoders and azlin-regbase. INT-WIRE copies them to
//! azlin-contract's `fixtures/c4_*.json`. See `vectors.rs` for the format and `UPDATE_VECTORS`.

use azlin_cbor::{encode, IntMapBuilder, Value};
use azlin_creds::{
    sign_entitlement, verify_assertion_bytes, verify_entitlement, Assertion, AssertionClaims,
    Canonical, End, EntitlementClaims, EntitlementFor, ShownTo, SignedEntitlement, Signer,
    VerifyRules, ENTITLEMENT_V3, MEMBER_ASSERT_V2, SHOWN_V1,
};
use azlin_keys::{Secret, Span};
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, AnchorSet, Challenge, DayStart, DeviceId,
    EntitlementState, Features, KeyWindow, MemberId, RegionId, RegionSet, SmallText, UserGroupId,
};
use azlin_seams::{hash48, ByteCount, Hash48};

use crate::support::*;
use crate::vectors::{check_or_update, parse_json, row_holds, secret_text, vector_path, Row};

const PAYMENTS_KEY: u8 = 41;
/// The day the vector entitlement is issued, as a day number, and the leader's stamp it is verified at.
const ISSUED_DAY: u64 = 20_000;
const VERIFIED_AT: u64 = ISSUED_DAY * 86_400 + 10;

fn assertion_claims() -> AssertionClaims {
    AssertionClaims {
        account: AccountId::from_bytes([0x11; 16]),
        member: MemberId::from_bytes([0x22; 16]),
        device: DeviceId::from_bytes([0x33; 16]),
        role: AccountRole::GroupAdmin,
        groups: vec![
            UserGroupId::from_bytes([0x01; 16]),
            UserGroupId::from_bytes([0x05; 16]),
            UserGroupId::from_bytes([0x09; 16]),
        ],
        issued: at(ISSUED),
        expires: at(ISSUED + 300),
        holder: device_key().public().id(),
        place: place(),
    }
}

fn entitlement_claims(whom: EntitlementFor) -> EntitlementClaims {
    let day = |n: u64| DayStart::from_start(at(n * 86_400)).expect("a day start");
    EntitlementClaims {
        whom,
        kind: AccountKind::Team,
        seats: 25,
        quota: ByteCount::gib(500),
        retention: Span::days(90),
        features: Features::new(
            ["audit", "sso", "team"]
                .iter()
                .map(|w| SmallText::new(w).expect("a word"))
                .collect(),
        )
        .expect("features"),
        period_until: Some(day(ISSUED_DAY + 30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::new(vec![RegionId::new(1), RegionId::new(3)]).expect("regions"),
        issued_at: day(ISSUED_DAY),
        version: 7,
    }
}

fn payments_anchors() -> AnchorSet {
    AnchorSet {
        payments: vec![KeyWindow {
            public: signer(PAYMENTS_KEY).public(),
            not_before: at(0),
            not_after: None,
            revoked_from: None,
        }],
        operator: Vec::new(),
        identity: Vec::new(),
        from: from_map(1),
    }
}

/// The three kinds of receivers, with the rest of the name of their rows.
fn receivers() -> [(&'static str, ShownTo); 3] {
    [
        ("connection", to_us()),
        (
            "room",
            ShownTo::Room {
                room: SmallText::new("monday").expect("a room"),
                key: Hash48::from_bytes([0xC3; 48]),
            },
        ),
        (
            "service",
            ShownTo::Service {
                name: SmallText::new("mail.azlin.io").expect("a service"),
                challenge: Challenge::from_bytes([0x0C; 16]),
            },
        ),
    ]
}

/// What the holder signs, written from the documentation of `azlin_creds::shown`: the crate does not give
/// these bytes out.
fn text_of_the_holder(paper: &Assertion, to: &ShownTo) -> Vec<u8> {
    let bytes = |bytes: &[u8]| Value::Bytes(bytes.to_vec());
    let text = |text: &SmallText| Value::Text(text.as_str().to_string());
    let to = Value::Array(match to {
        ShownTo::Connection { exporter, by } => vec![
            Value::Uint(1),
            bytes(exporter.as_bytes()),
            Value::Uint(match by {
                End::Caller => 1,
                End::Answerer => 2,
            }),
        ],
        ShownTo::Room { room, key } => vec![Value::Uint(2), text(room), bytes(key.as_bytes())],
        ShownTo::Service { name, challenge } => {
            vec![Value::Uint(3), text(name), bytes(challenge.as_bytes())]
        }
    });
    let hash = hash48("azlin-paper-v1", &[paper.payload()]);
    let map = IntMapBuilder::new()
        .put(1, bytes(hash.as_bytes()))
        .put(2, to)
        .build()
        .expect("a map");
    encode(&map, &BIG).expect("the text")
}

fn assertion_rows() -> Vec<Row> {
    let f = fixture();
    let claims = assertion_claims();
    let payload = claims.canonical_bytes().expect("payload");
    let sig = f.cred.over(&MEMBER_ASSERT_V2, &payload);
    let assertion =
        Assertion::from_parts(claims.clone(), f.cert.clone(), sig.clone()).expect("an assertion");
    let shown = receivers().map(|(name, to)| {
        let proof = held_by(&assertion, to.clone(), device_key()).proof;
        Row::new(
            &format!("assertion_shown_to_a_{name}"),
            "assertion_shown",
            "azlin-shown-v1",
            &to_hex(&text_of_the_holder(&assertion, &to)),
            &secret_text(31),
            &to_hex(proof.signatures.as_bytes()),
        )
    });
    let mut rows = vec![
        Row::new(
            "assertion_admin_payload",
            "assertion_payload",
            "azlin-member-assert-v2",
            &to_hex(&payload),
            &secret_text(2),
            &to_hex(sig.as_bytes()),
        ),
        Row::new(
            "assertion_admin_wire",
            "assertion_wire",
            "",
            &to_hex(&assertion.encode().expect("wire")),
            &format!(
                "{} group=1 now={ISSUED} account={}",
                secret_text(1),
                claims.account
            ),
            "ok",
        ),
    ];
    rows.extend(shown);
    rows
}

fn entitlement_rows() -> Vec<Row> {
    let payments = signer(PAYMENTS_KEY);
    let sign =
        |whom| sign_entitlement(&payments, entitlement_claims(whom), &mut ent()).expect("signs");
    let signed = sign(EntitlementFor::Account(ACCOUNT));
    let for_a_secret = sign(EntitlementFor::who_shows(&Secret::from_bytes([0x5E; 32])));
    vec![
        Row::new(
            "entitlement_team_payload",
            "entitlement_payload",
            "azlin-entitlement-v3",
            &to_hex(signed.payload()),
            &secret_text(PAYMENTS_KEY),
            &to_hex(signed.signature().as_bytes()),
        ),
        Row::new(
            "entitlement_team_wire",
            "entitlement_wire",
            "",
            &to_hex(&signed.encode().expect("wire")),
            &format!("{} now={VERIFIED_AT}", secret_text(PAYMENTS_KEY)),
            "ok",
        ),
        Row::new(
            "entitlement_for_a_secret_payload",
            "entitlement_payload",
            "azlin-entitlement-v3",
            &to_hex(for_a_secret.payload()),
            &secret_text(PAYMENTS_KEY),
            &to_hex(for_a_secret.signature().as_bytes()),
        ),
    ]
}

#[test]
fn s9e_14_the_assertion_vectors_are_what_the_crate_computes() {
    check_or_update("member_assert_v2.json", &assertion_rows());
}

#[test]
fn s9e_14_the_entitlement_vectors_are_what_the_crate_computes() {
    check_or_update("entitlement_v3.json", &entitlement_rows());
}

fn field_of<'a>(extra: &'a str, name: &str) -> &'a str {
    extra
        .split_whitespace()
        .find_map(|part| part.strip_prefix(name))
        .unwrap_or_else(|| panic!("{name} in the row"))
}

#[test]
fn s9e_14_the_assertion_and_entitlement_vector_files_verify_without_the_code_that_wrote_them() {
    for file in ["member_assert_v2.json", "entitlement_v3.json"] {
        let text = std::fs::read_to_string(vector_path(file)).unwrap_or_else(|e| {
            panic!("{file} is missing ({e}): UPDATE_VECTORS=1 writes it, never in CI")
        });
        let rows = parse_json(&text);
        assert!(!rows.is_empty());
        for row in rows {
            let bytes = from_hex(&row.hex);
            match row.kind.as_str() {
                "assertion_shown" => assert!(
                    row_holds(&row, &SHOWN_V1),
                    "{}: the signature set over domain || 0x00 || bytes",
                    row.name
                ),
                "assertion_payload" | "entitlement_payload" => {
                    let domain = match row.context.as_str() {
                        "azlin-member-assert-v2" => MEMBER_ASSERT_V2,
                        "azlin-entitlement-v3" => ENTITLEMENT_V3,
                        other => panic!("{}: an unknown domain {other}", row.name),
                    };
                    assert!(
                        row_holds(&row, &domain),
                        "{}: the signature set over domain || 0x00 || bytes",
                        row.name
                    );
                    if row.kind == "assertion_payload" {
                        let claims = AssertionClaims::decode_payload(&bytes).expect("claims");
                        assert_eq!(claims.canonical_bytes().expect("again"), bytes);
                    } else {
                        let claims = EntitlementClaims::decode_payload(&bytes).expect("claims");
                        assert_eq!(claims.canonical_bytes().expect("again"), bytes);
                    }
                }
                "assertion_wire" => {
                    let assertion = Assertion::decode(&bytes).expect("an assertion");
                    assert_eq!(assertion.encode().expect("again"), bytes, "{}", row.name);
                    let account = field_of(&row.extra, "account=")
                        .parse::<AccountId>()
                        .expect("an account id");
                    let anchors = fixture_anchors(GROUP, 1, &[(0, None)]);
                    verify_assertion_bytes(
                        &bytes,
                        &held_bytes(&bytes).paper(),
                        &anchors,
                        &placement(),
                        now(ISSUED),
                        &VerifyRules::default(),
                        &account,
                    )
                    .unwrap_or_else(|e| panic!("{}: {e}", row.name));
                }
                "entitlement_wire" => {
                    let signed = SignedEntitlement::decode(&bytes).expect("an entitlement");
                    assert_eq!(signed.encode().expect("again"), bytes, "{}", row.name);
                    let stamp: u64 = field_of(&row.extra, "now=").parse().expect("a stamp");
                    verify_entitlement(&signed, &payments_anchors(), at(stamp))
                        .unwrap_or_else(|e| panic!("{}: {e}", row.name));
                }
                other => panic!("{}: an unknown kind {other}", row.name),
            }
        }
    }
}
