//! A company's sign-in: the keys that it publishes, the tokens that it signs, and the ones that somebody would like
//! it to have signed.

use azlin_idtoken::{Expected, IdToken, IdTokenError, KeySet};
use azul_crypto::compat::{ed25519_from_seed, Ed25519Pair, Es256Key};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde_json::{json, Map, Value};

use azlin_escalate_e2::people::Dice;

use crate::Fault;

/// The time of every sign-in here, in seconds since 1970.
pub const NOW: u64 = 1_800_000_000;
/// The address that the admin has written into the settings.
pub const ISSUER: &str = "https://login.example.org";
/// The name under which the company knows our site.
pub const AUDIENCE: &str = "azlin";
/// The random word that this browser sent.
pub const NONCE: &str = "a-word-of-this-browser";

/// Text and bytes as a token has them.
#[must_use]
pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// One signing key of a company.
pub enum Key {
    /// `ES256`, for most of them.
    Curve(Es256Key),
    /// `EdDSA`.
    Edwards(Ed25519Pair),
}

impl Key {
    /// A new one for `ES256`.
    pub fn curve(dice: &mut Dice) -> Result<Key, Fault> {
        Es256Key::generate(dice)
            .map(Key::Curve)
            .map_err(Fault::at("a key for ES256"))
    }

    /// The one for `EdDSA` with this number.
    #[must_use]
    pub fn edwards(number: u8) -> Key {
        Key::Edwards(ed25519_from_seed(&[number; 32]))
    }

    /// The word for it in the head of a token.
    #[must_use]
    pub const fn algorithm(&self) -> &'static str {
        match self {
            Key::Curve(_) => "ES256",
            Key::Edwards(_) => "EdDSA",
        }
    }

    /// The key as the company publishes it under the name `kid`.
    pub fn published(&self, kid: &str) -> Result<Value, Fault> {
        match self {
            Key::Curve(key) => {
                let point = key.public_sec1();
                let (x, y) = point
                    .get(1..)
                    .and_then(|both| both.split_at_checked(32))
                    .ok_or_else(|| Fault::new("a point has 65 bytes"))?;
                Ok(json!({
                    "kty": "EC", "crv": "P-256", "kid": kid, "use": "sig", "x": b64(x), "y": b64(y),
                }))
            }
            Key::Edwards(key) => Ok(json!({
                "kty": "OKP", "crv": "Ed25519", "kid": kid, "x": b64(&key.public()),
            })),
        }
    }

    fn sign(&self, signed: &[u8]) -> Result<Vec<u8>, Fault> {
        match self {
            Key::Curve(key) => key
                .sign(signed)
                .map(|signature| signature.to_vec())
                .map_err(Fault::at("a signature of the company")),
            Key::Edwards(key) => Ok(key.sign(signed).to_vec()),
        }
    }

    /// A token with exactly this head and these claims, signed with this key.
    pub fn token(&self, head: &Value, claims: &Value) -> Result<String, Fault> {
        self.token_of_text(&head.to_string(), &claims.to_string())
    }

    /// The same from texts, for a head that no JSON library writes. *Example:* one with two `alg`.
    pub fn token_of_text(&self, head: &str, claims: &str) -> Result<String, Fault> {
        let signed = format!("{}.{}", b64(head.as_bytes()), b64(claims.as_bytes()));
        let signature = self.sign(signed.as_bytes())?;
        Ok(format!("{signed}.{}", b64(&signature)))
    }

    /// The ordinary token of this key: its algorithm and its name in the head.
    pub fn ordinary(&self, kid: &str, claims: &Value) -> Result<String, Fault> {
        self.token(&json!({"alg": self.algorithm(), "kid": kid}), claims)
    }
}

/// The key set of a company with these keys.
pub fn published(keys: &[Value]) -> Result<KeySet, Fault> {
    let text = json!({ "keys": keys }).to_string();
    KeySet::parse(text.as_bytes()).map_err(Fault::at("the keys of a company"))
}

/// What a good token of Anna says.
#[must_use]
pub fn claims() -> Map<String, Value> {
    let all = [
        ("iss", json!(ISSUER)),
        ("aud", json!(AUDIENCE)),
        ("sub", json!("anna")),
        ("exp", json!(NOW + 300)),
        ("iat", json!(NOW)),
        ("nonce", json!(NONCE)),
    ];
    all.into_iter()
        .map(|(name, value)| (String::from(name), value))
        .collect()
}

/// The good claims with this one in place of the old one.
#[must_use]
pub fn claims_with(name: &str, value: Value) -> Value {
    let mut all = claims();
    all.insert(String::from(name), value);
    Value::Object(all)
}

/// The good claims without this one.
#[must_use]
pub fn claims_without(name: &str) -> Value {
    let mut all = claims();
    all.remove(name);
    Value::Object(all)
}

/// The check for the browser of these stories.
pub fn checked(token: &str, keys: &KeySet) -> Result<IdToken, IdTokenError> {
    let expected = Expected {
        issuer: ISSUER,
        audience: AUDIENCE,
        nonce: NONCE,
        now: NOW,
    };
    azlin_idtoken::verify(token, keys, &expected)
}
