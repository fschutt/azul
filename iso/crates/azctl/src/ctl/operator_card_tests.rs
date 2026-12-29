use azul_crypto::limits::Limits;
use azul_crypto::sig::{SigSet, VerifyKeys};

use azlin_proto::placement::fixture;

use super::*;

fn words() -> Words {
    Words {
        name: "Nordlicht Storage".into(),
        token_server: "https://token.nordlicht.example/".into(),
        hosts: vec![".s3.nordlicht.example".into()],
        contact: "support@nordlicht.example".into(),
    }
}

fn keys() -> SigningKeys {
    sig::sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

fn prices() -> Vec<(u32, String)> {
    vec![(1, fixture::map_key(1).public().to_string())]
}

/// The card read as the apps read it (azul's `operators.rs`): the body is what was signed, in the card's own domain, by the
/// keys whose hash is the id in the link.
#[test]
fn a_card_is_signed_over_its_body_by_the_operator_of_its_link() {
    let keys = keys();
    let doc = card(&keys, &words(), 1_800_000_000, &prices(), &mut OsRng).unwrap();
    let outer: Value = serde_json::from_str(&doc.text).unwrap();
    let field = |name: &str| STANDARD.decode(outer[name].as_str().unwrap()).unwrap();
    assert_eq!(outer["format"], json!("azlin.operator-card"));
    let (body, public) = (field("body"), field("keys"));
    let set = SigSet::from_bytes(&field("signature"), &Limits::default()).unwrap();
    let verify = VerifyKeys::from_bytes(SUITE_STRONG_1024, &public).unwrap();
    assert!(sig::verify(
        &Policy::strongest(),
        &verify,
        "azlin-operator-card-v1",
        &body,
        &set
    )
    .is_verified());
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body,
        json!({"name": "Nordlicht Storage", "token_server": "https://token.nordlicht.example",
            "hosts": [".s3.nordlicht.example"], "contact": "support@nordlicht.example", "serial": 1_800_000_000,
            "price_keys": [{"generation": 1, "suite": 3, "key": prices()[0].1}]})
    );
    assert_eq!(
        doc.link,
        format!("azlin-operator:token.nordlicht.example#{}", id_of(&public))
    );
    assert_eq!(
        doc.fingerprint.replace('-', "").to_lowercase(),
        id_of(&public)[..20]
    );
    // The key's entry in the keychain is the key.
    let kept = keys_from(&STANDARD.encode(keys.to_bytes())).unwrap();
    assert_eq!(kept.verify_keys().to_bytes(), public);
    assert!(keys_from("x").is_err() && keys_from("").is_err());
}

#[test]
fn a_card_of_the_dev_environment_is_a_test_card_and_one_in_the_clear_is_none() {
    let mut at_home = words();
    at_home.token_server = "http://127.0.0.1:8081".into();
    let doc = card(&keys(), &at_home, 1, &prices(), &mut OsRng).unwrap();
    let outer: Value = serde_json::from_str(&doc.text).unwrap();
    let body = STANDARD.decode(outer["body"].as_str().unwrap()).unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((&body["test"], body.get("hosts")), (&json!(true), None));
    let bad: [fn(&mut Words); 5] = [
        |w| w.token_server = "http://token.nordlicht.example".into(),
        |w| w.token_server = String::new(),
        |w| w.name = "x".into(),
        |w| w.name = "Azlin Nord".into(),
        |w| w.hosts = vec!["a.example.com".into(); 17],
    ];
    for (at, change) in bad.into_iter().enumerate() {
        let mut words = words();
        change(&mut words);
        assert!(
            card(&keys(), &words, 1, &prices(), &mut OsRng).is_err(),
            "case {at}"
        );
    }
}

/// The database hands back a card; only one this operator signed says anything about its keys or its number.
#[test]
fn only_a_card_of_ones_own_carries_price_keys_over() {
    let keys = keys();
    let (old, new) = (fixture::map_key(1), fixture::map_key(2));
    let public = |key: &MapKey| key.public().to_string();
    let first = card(&keys, &words(), 5, &price_keys(&old, None), &mut OsRng).unwrap();
    let before = own_body(&keys, &first.text).expect("signed by this operator");
    assert_eq!(before["serial"], json!(5));
    assert_eq!(
        price_keys(&new, Some(&before)),
        [(2, public(&new)), (1, public(&old))]
    );
    // The same generation again: this keychain's key, not the card's.
    let other = MapKey::generate(1, fixture::root().id()).unwrap();
    assert_eq!(price_keys(&other, Some(&before)), [(1, public(&other))]);

    let stranger = card(&super::tests::keys(), &words(), 9, &prices(), &mut OsRng).unwrap();
    assert!(own_body(&keys, &stranger.text).is_none());
    let mut changed: Value = serde_json::from_str(&first.text).unwrap();
    changed["body"] = json!(STANDARD.encode(br#"{"serial": 99}"#));
    assert!(own_body(&keys, &changed.to_string()).is_none() && own_body(&keys, "x").is_none());
}

/// A card with as many keys and hosts as it may name is one that an app reads; the oldest keys go when there are more.
#[test]
fn the_longest_card_is_one_that_an_app_reads() {
    let keys = keys();
    let mut words = words();
    words.name = "N".repeat(40);
    words.contact = "c".repeat(200);
    words.hosts = (0..16)
        .map(|at| format!(".{}.nordlicht{at}.example", "s".repeat(63)))
        .collect();
    let mut before = None;
    for generation in 1..=5 {
        let named = price_keys(&fixture::map_key(generation), before.as_ref());
        assert_eq!(
            named.len(),
            usize::try_from(generation).unwrap().min(MAX_PRICE_KEYS)
        );
        assert_eq!(named[0].0, generation, "the newest first");
        let doc = card(&keys, &words, i64::from(generation), &named, &mut OsRng).unwrap();
        before = own_body(&keys, &doc.text);
        assert!(before.is_some());
    }
}
