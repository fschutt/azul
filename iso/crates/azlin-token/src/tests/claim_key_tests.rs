//! The key an order names: which forms are taken, what is refused, and that the app's code opens what
//! is sealed to it. The app's code is azul's `ClaimKey`, not a copy of it.

use azcloud_kit::ClaimKey as AppKey;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};

use azlin_proto::master::MasterKey;

use crate::claim_key::{self, ClaimKey};

/// The master the test servers mint with.
fn master() -> MasterKey {
    MasterKey::new(0, [7; 32])
}

/// The X25519 key `public` as this server keeps it in the row of the checkout `id`.
pub(crate) fn row(id: &str, public: &[u8; 32]) -> String {
    claim_key::kept(
        &master(),
        "checkouts.claim_key",
        id,
        &azlin_proto::b64(public),
    )
}

/// The sealed text a row of `signup_handoff` keeps, without its proof.
pub(crate) fn sealed(id: &str, row: &str) -> String {
    let text = claim_key::proven(&[master()], claim_key::SEALED, id, row);
    text.unwrap_or_else(|| panic!("{id}: not proven: {row}"))
        .to_string()
}

/// The seed of a suite 3 key and the secret of an X25519 key, as the app's keyring keeps them.
fn app_keys() -> [AppKey; 2] {
    let old = STANDARD.encode([7u8; 32]);
    [
        AppKey::generate().expect("a key"),
        AppKey::from_base64(&old).expect("an old key"),
    ]
}

fn order(key: &AppKey) -> Value {
    let field = if key.is_strong() {
        "claim_kem"
    } else {
        "claim_key"
    };
    json!({ field: key.public_base64() })
}

fn refused(body: &Value) -> String {
    let r = ClaimKey::of_order(body).expect_err("refused");
    let v: Value = serde_json::from_slice(&r.body).expect("JSON");
    assert_eq!(
        (r.status, v["error"].as_str()),
        (400, Some("claim_key_required"))
    );
    v["message"].as_str().expect("a sentence").to_string()
}

#[test]
fn the_app_opens_what_is_sealed_to_either_form_and_nobody_else_does() {
    for key in app_keys() {
        let named = ClaimKey::of_order(&order(&key)).expect("a key");
        // as the row keeps it until the payment, for this checkout and under this master alone
        let row = named.to_row(&master(), "ck_1");
        let kept = ClaimKey::of_row(&[master()], "ck_1", &row).expect("the row's text");
        assert_eq!(
            (kept.clone(), kept.text()),
            (named.clone(), key.public_base64())
        );
        assert_eq!(ClaimKey::of_row(&[master()], "ck_2", &row), None);
        assert_eq!(
            ClaimKey::of_row(&[MasterKey::new(0, [8; 32])], "ck_1", &row),
            None
        );
        assert_eq!(
            ClaimKey::of_row(&[master()], "ck_1", &key.public_base64()),
            None
        );
        let sealed = kept.seal("ck_1", b"{\"months\": 1}").expect("sealed");
        assert_eq!(key.open("ck_1", &sealed).as_deref(), Ok("{\"months\": 1}"));
        assert!(key.open("ck_2", &sealed).is_err(), "bound to its checkout");
        for other in app_keys()
            .iter()
            .filter(|o| o.public_base64() != key.public_base64())
        {
            assert!(other.open("ck_1", &sealed).is_err(), "another key");
        }
        assert_ne!(
            kept.seal("ck_1", b"x").ok(),
            kept.seal("ck_1", b"x").ok(),
            "fresh each time"
        );
    }
}

#[test]
fn a_strong_key_is_sealed_to_under_suite_3() {
    let [strong, _] = app_keys();
    let sealed = ClaimKey::of_order(&order(&strong))
        .unwrap()
        .seal("ck_1", b"x")
        .unwrap();
    let bytes = STANDARD.decode(sealed).expect("standard base64");
    let header = azul_crypto::seal::peek(&bytes).expect("an envelope");
    assert_eq!(header.suite, azul_crypto::registry::SUITE_STRONG_1024);
}

#[test]
fn an_order_names_exactly_one_key() {
    let [strong, old] = app_keys();
    let mut both = order(&strong);
    both["claim_key"] = order(&old)["claim_key"].clone();
    assert!(refused(&both).contains("not both"));
    assert!(refused(&json!({})).contains("claim_kem"));
    assert!(refused(&json!({"claim_kem": null, "claim_key": null})).contains("claim_kem"));
    // a field that is null names nothing
    let mut one = order(&strong);
    one["claim_key"] = Value::Null;
    assert!(ClaimKey::of_order(&one).is_ok());
}

/// Every key that could not be sealed to later is refused when the order comes in.
#[test]
fn a_key_that_is_none_is_refused_before_anybody_pays() {
    let [strong, old] = app_keys();
    let bytes = STANDARD.decode(strong.public_base64()).expect("base64");
    let kem = |b: &[u8]| json!({ "claim_kem": STANDARD.encode(b) });
    assert!(ClaimKey::of_order(&kem(&bytes)).is_ok(), "the key itself");
    refused(&kem(&bytes[..bytes.len() - 1]));
    refused(&kem(&[&bytes[..], &[0]].concat()));
    refused(&kem(&bytes[..2]));
    refused(&kem(&[]));
    refused(&json!({ "claim_kem": "no base64!" }));
    refused(&json!({ "claim_kem": 7 }));
    refused(&json!({ "claim_kem": "A".repeat(200_000) }));
    // an X25519 key under the strong name, and the other way round
    refused(&json!({ "claim_kem": old.public_base64() }));
    refused(&json!({ "claim_key": strong.public_base64() }));
    // every other suite number, the weaker ones first
    for suite in [0u16, 1, 2, 4, 5, u16::MAX] {
        let why = refused(&kem(&[&suite.to_be_bytes()[..], &bytes[2..]].concat()));
        assert!(why.contains("suite 3"), "{suite}: {why}");
    }
    // a point beside the curve, one out of range, and a lattice key with one number past the modulus
    let mut point = bytes.clone();
    point[98] ^= 1;
    refused(&kem(&point));
    let mut point = bytes.clone();
    point[3..99].fill(0xff);
    refused(&kem(&point));
    for (number, good) in [(3328u16, true), (3329, false), (4095, false)] {
        // the first two numbers of the lattice key share three bytes
        let mut lattice = bytes.clone();
        lattice[99] = number.to_le_bytes()[0];
        lattice[100] = (lattice[100] & 0xf0) | number.to_le_bytes()[1];
        let order = kem(&lattice);
        assert_eq!(ClaimKey::of_order(&order).is_ok(), good, "{number}");
    }
    // the same bytes in another alphabet, or with bits nobody reads
    let text = strong.public_base64();
    refused(&json!({ "claim_kem": text.replace('/', "_").replace('+', "-") }));
    let old_text = old.public_base64();
    let last = old_text.trim_end_matches('=').len() - 1;
    let mut spare = old_text.clone().into_bytes();
    spare[last] += 1;
    refused(&json!({ "claim_key": String::from_utf8(spare).expect("text") }));
    // an X25519 point of low order
    refused(&json!({ "claim_key": STANDARD.encode([0u8; 32]) }));
}
