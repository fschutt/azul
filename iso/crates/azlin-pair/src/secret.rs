//! 32 secret bytes, and the random source.

use azul_crypto::rng::{OsRng, Rng};
use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroizing;

use crate::{
    bytes::{b64url, b64url_decode},
    PairError,
};

/// Random bytes of the operating system.
///
/// # Errors
///
/// [`PairError::Key`] when the system has none to give: nothing goes on with bytes made up instead.
pub(crate) fn random<const N: usize>() -> Result<[u8; N], PairError> {
    let mut out = [0u8; N];
    OsRng
        .fill(&mut out)
        .map_err(|_| PairError::Key("the system gives no random bytes".into()))?;
    Ok(out)
}

/// 32 secret bytes, wiped when they are dropped: the secret of a QR code, or the key a phone and a
/// computer share. `Debug` shows the type only.
#[derive(Clone)]
pub struct Secret32(Zeroizing<[u8; 32]>);

impl Secret32 {
    /// Fresh random bytes.
    ///
    /// # Errors
    ///
    /// When the system has no random bytes.
    pub fn random() -> Result<Secret32, PairError> {
        random().map(Secret32::from_bytes)
    }

    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Secret32 {
        Secret32(Zeroizing::new(bytes))
    }

    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The bytes in the base64 of URLs: what a QR code and a kept record hold.
    #[must_use]
    pub fn to_b64url(&self) -> String {
        b64url(self.0.as_slice())
    }

    #[must_use]
    pub fn from_b64url(text: &str) -> Option<Secret32> {
        let bytes = Zeroizing::new(b64url_decode(text)?);
        bytes.as_slice().try_into().ok().map(Secret32::from_bytes)
    }
}

impl PartialEq for Secret32 {
    fn eq(&self, other: &Secret32) -> bool {
        azul_crypto::ct::ct_eq(self.0.as_slice(), other.0.as_slice())
    }
}

impl Eq for Secret32 {}

impl std::fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret32(..)")
    }
}

impl Serialize for Secret32 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_b64url())
    }
}

impl<'de> Deserialize<'de> for Secret32 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Secret32, D::Error> {
        let text = Zeroizing::new(String::deserialize(deserializer)?);
        Secret32::from_b64url(&text).ok_or_else(|| D::Error::custom("not 32 bytes of base64url"))
    }
}

/// Bytes as base64 in the frames and the kept records.
pub(crate) mod b64_bytes {
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer, T: AsRef<[u8]>>(
        bytes: &T,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&crate::bytes::b64(bytes.as_ref()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        crate::bytes::b64_decode(&text).ok_or_else(|| D::Error::custom("not base64"))
    }
}

/// A list of byte strings as base64. A record from before the lists holds one text, empty for none.
pub(crate) mod b64_list {
    use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(list: &[Vec<u8>], serializer: S) -> Result<S::Ok, S::Error> {
        list.iter()
            .map(|b| crate::bytes::b64(b))
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Kept {
        One(String),
        Many(Vec<String>),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Vec<u8>>, D::Error> {
        let texts = match Kept::deserialize(deserializer)? {
            Kept::One(text) if text.is_empty() => Vec::new(),
            Kept::One(text) => vec![text],
            Kept::Many(texts) => texts,
        };
        texts
            .iter()
            .map(|text| {
                crate::bytes::b64_decode(text).ok_or_else(|| D::Error::custom("not base64"))
            })
            .collect()
    }
}
