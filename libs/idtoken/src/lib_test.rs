use azul_crypto::{
    compat::{ed25519_from_seed, Es256Key, RS256_MIN_BITS},
    rng::OsRng,
};
use serde_json::json;

use super::*;

const NOW: u64 = 1_800_000_000;

struct Provider {
    es: Es256Key,
    rs: Rs256Key,
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

impl Provider {
    fn new() -> Provider {
        Provider { es: Es256Key::generate(&mut OsRng).unwrap(), rs: Rs256Key::generate(RS256_MIN_BITS, &mut OsRng).unwrap() }
    }

    /// The numbers of the RSA key, read out of its SubjectPublicKeyInfo (a 2048-bit key has one form).
    fn numbers(&self) -> (Vec<u8>, Vec<u8>) {
        let spki = self.rs.public_spki_der().unwrap();
        (spki[33..33 + 256].to_vec(), spki[spki.len() - 3..].to_vec())
    }

    fn keys(&self) -> KeySet {
        let point = *self.es.public_sec1();
        let (n, e) = self.numbers();
        let ed = ed25519_from_seed(&[7; 32]).public();
        let set = json!({"keys": [
            {"kty": "EC", "crv": "P-256", "kid": "es", "use": "sig", "x": b64(&point[1..33]), "y": b64(&point[33..])},
            {"kty": "RSA", "kid": "rs", "alg": "RS256", "n": b64(&n), "e": b64(&e)},
            {"kty": "OKP", "crv": "Ed25519", "kid": "ed", "x": b64(&ed)},
            {"kty": "RSA", "kid": "enc", "use": "enc", "n": b64(&n), "e": b64(&e)},
            {"kty": "oct", "kid": "mac", "k": "c2VjcmV0"},
        ]});
        KeySet::parse(set.to_string().as_bytes()).unwrap()
    }

    fn token(&self, header: Value, claims: &Value) -> String {
        let signed = format!("{}.{}", b64(header.to_string().as_bytes()), b64(claims.to_string().as_bytes()));
        let signature = match header["alg"].as_str() {
            Some("RS256") => self.rs.sign(signed.as_bytes(), &mut OsRng).unwrap(),
            Some("EdDSA") => ed25519_from_seed(&[7; 32]).sign(signed.as_bytes()).to_vec(),
            Some("none") => Vec::new(),
            _ => self.es.sign(signed.as_bytes()).unwrap().to_vec(),
        };
        format!("{signed}.{}", b64(&signature))
    }

    fn es(&self, claims: &Value) -> String {
        self.token(json!({"alg": "ES256", "kid": "es"}), claims)
    }
}

fn claims() -> Value {
    json!({"iss": "https://id.example.org", "aud": "shop", "sub": "u-1", "exp": NOW + 300, "iat": NOW, "nonce": "n-1", "groups": ["a", "b"]})
}

fn with(name: &str, value: Value) -> Value {
    let mut all = claims();
    all[name] = value;
    all
}

fn without(name: &str) -> Value {
    let mut all = claims();
    all.as_object_mut().unwrap().remove(name);
    all
}

fn expected() -> Expected<'static> {
    Expected { issuer: "https://id.example.org", audience: "shop", nonce: "n-1", now: NOW }
}

#[test]
fn a_token_of_each_of_the_three_algorithms_is_taken() {
    let provider = Provider::new();
    for (alg, kid) in [("ES256", "es"), ("RS256", "rs"), ("EdDSA", "ed")] {
        for header in [json!({"alg": alg, "kid": kid}), json!({"alg": alg})] {
            let token = verify(&provider.token(header, &claims()), &provider.keys(), &expected()).unwrap_or_else(|why| panic!("{alg}: {why}"));
            assert_eq!(token.subject, "u-1", "{alg}");
            assert_eq!(token.claim("groups"), Some(&json!(["a", "b"])));
        }
    }
}

#[test]
fn an_algorithm_that_is_not_on_the_list_or_not_of_the_key_is_refused() {
    let provider = Provider::new();
    let keys = provider.keys();
    for alg in ["none", "None", "HS256", "PS256", "RS512", ""] {
        assert_eq!(verify(&provider.token(json!({"alg": alg, "kid": "rs"}), &claims()), &keys, &expected()), Err(IdTokenError::Algorithm), "{alg}");
    }
    assert_eq!(verify(&provider.token(json!({"kid": "es"}), &claims()), &keys, &expected()), Err(IdTokenError::Algorithm));
    // The key id of the RSA key with the algorithm of the elliptic curve.
    assert_eq!(verify(&provider.token(json!({"alg": "ES256", "kid": "rs"}), &claims()), &keys, &expected()), Err(IdTokenError::UnknownKey));
    assert_eq!(verify(&provider.token(json!({"alg": "RS256", "kid": "enc"}), &claims()), &keys, &expected()), Err(IdTokenError::UnknownKey));
}

#[test]
fn a_token_of_another_key_or_with_changed_claims_is_refused() {
    let (provider, other) = (Provider::new(), Provider::new());
    assert_eq!(verify(&other.es(&claims()), &provider.keys(), &expected()), Err(IdTokenError::Signature));
    let token = provider.es(&claims());
    let parts: Vec<&str> = token.split('.').collect();
    let changed = format!("{}.{}.{}", parts[0], b64(with("sub", json!("admin")).to_string().as_bytes()), parts[2]);
    assert_eq!(verify(&changed, &provider.keys(), &expected()), Err(IdTokenError::Signature));
}

#[test]
fn each_claim_is_checked() {
    let provider = Provider::new();
    let keys = provider.keys();
    let refused = |claims: Value, why: IdTokenError| assert_eq!(verify(&provider.es(&claims), &keys, &expected()), Err(why), "{claims}");
    refused(with("iss", json!("https://id.example.org/")), IdTokenError::Issuer);
    refused(without("iss"), IdTokenError::Issuer);
    refused(with("aud", json!("other")), IdTokenError::Audience);
    refused(without("aud"), IdTokenError::Audience);
    refused(with("aud", json!(["shop", "other"])), IdTokenError::Audience);
    refused(with("azp", json!("other")), IdTokenError::Audience);
    refused(with("exp", json!(NOW - LEEWAY_SECONDS)), IdTokenError::Expired);
    refused(without("exp"), IdTokenError::Expired);
    refused(with("iat", json!(NOW + LEEWAY_SECONDS + 1)), IdTokenError::Future);
    refused(with("nbf", json!(NOW + LEEWAY_SECONDS + 1)), IdTokenError::Future);
    refused(with("nonce", json!("n-2")), IdTokenError::Nonce);
    refused(without("nonce"), IdTokenError::Nonce);
    refused(with("sub", json!("")), IdTokenError::Subject);
    let mut two = with("aud", json!(["shop", "other"]));
    two["azp"] = json!("shop");
    assert!(verify(&provider.es(&two), &keys, &expected()).is_ok());
}

#[test]
fn an_empty_nonce_never_matches() {
    let provider = Provider::new();
    let token = provider.es(&with("nonce", json!("")));
    assert_eq!(verify(&token, &provider.keys(), &Expected { nonce: "", ..expected() }), Err(IdTokenError::Nonce));
}

#[test]
fn text_that_is_no_token_or_no_key_set_is_an_error() {
    let provider = Provider::new();
    for text in ["", ".", "..", "a.b", "a.b.c", "a.b.c.d", "e30.e30."] {
        assert!(verify(text, &provider.keys(), &expected()).is_err(), "{text:?}");
    }
    assert_eq!(verify(&"a".repeat(MAX_TOKEN_BYTES + 1), &provider.keys(), &expected()), Err(IdTokenError::Form));
    for text in ["", "[]", "{}", "{\"keys\":[]}", "{\"keys\":[{\"kty\":\"oct\",\"k\":\"AA\"}]}", "{\"keys\":[{\"kty\":\"RSA\",\"n\":\"AQ\",\"e\":\"AQAB\"}]}"] {
        assert!(matches!(KeySet::parse(text.as_bytes()), Err(IdTokenError::Keys)), "{text}");
    }
}

#[test]
fn the_two_numbers_of_an_rsa_key_give_its_public_key_back() {
    let provider = Provider::new();
    let (n, e) = provider.numbers();
    assert_eq!(rsa_spki(&n, &e), Some(provider.rs.public_spki_der().unwrap()));
}
