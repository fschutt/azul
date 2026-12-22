//! Devices: what each side of a pairing says about itself, the record a computer keeps of a paired
//! phone, and the key a phone approves with.
//!
//! The approval key belongs to the phone: ECDSA P-256, in its secure hardware, released by a biometric
//! for every signature. [`DeviceKey`] is all this crate asks of it, so the key of a real phone and
//! the `SoftwareKey` of the tests fit the same place.

use azul_crypto::compat::ES256_PUBLIC_LEN;
use serde::{Deserialize, Serialize};

use crate::{
    approval::{is_public_key, Approver, SCHEME},
    bytes::{hex, sha256},
    EndpointId, PairError,
};

/// The longest name of a device, in characters.
pub const NAME_MAX: usize = 64;
/// The most certificates in the proof of a key, and the bytes of all of them together.
pub const ATTESTATION_CERTS_MAX: usize = 10;
pub const ATTESTATION_BYTES_MAX: usize = 24 * 1024;

/// What a device runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Ios,
    Android,
    Macos,
    Windows,
    Linux,
    /// A device of the tests.
    Test,
}

impl Platform {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Platform::Ios => "ios",
            Platform::Android => "android",
            Platform::Macos => "macos",
            Platform::Windows => "windows",
            Platform::Linux => "linux",
            Platform::Test => "test",
        }
    }
}

/// How much the check of the owner is worth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// A biometric that the hardware of the key binds to it: Face ID, Touch ID, class 3 on Android.
    Strong,
    /// A weaker biometric.
    Convenience,
    /// Something the owner knows.
    Knowledge,
    /// The stand-in of a phone in a test. It checks nobody, and counts for images of a test key only.
    Test,
    /// No check: a computer that approves nothing.
    None,
}

impl Tier {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Strong => "strong",
            Tier::Convenience => "convenience",
            Tier::Knowledge => "knowledge",
            Tier::Test => "test",
            Tier::None => "none",
        }
    }
}

/// How the owner was checked: the `method=` of a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Face,
    Fingerprint,
    Passcode,
    None,
}

impl Method {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Face => "face",
            Method::Fingerprint => "fingerprint",
            Method::Passcode => "passcode",
            Method::None => "none",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Method> {
        [
            Method::Face,
            Method::Fingerprint,
            Method::Passcode,
            Method::None,
        ]
        .into_iter()
        .find(|m| m.as_str() == text)
    }

    /// Whether an approval made this way may put an image live: a biometric, never a passcode.
    #[must_use]
    pub fn is_biometric(self) -> bool {
        matches!(self, Method::Face | Method::Fingerprint)
    }
}

/// What one side of a pairing says about itself. Both descriptions are part of the transcript, so
/// neither can be changed on the way without the six digits changing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// The name its owner gave it. It ends the line of the device in a list of approvers, so it is
    /// one line of at most [`NAME_MAX`] characters.
    pub name: String,
    pub platform: Platform,
    /// [`SCHEME`]. Kept so that a later scheme is refused and not misread.
    pub scheme: String,
    /// The public half of the approval key. Empty for a device that approves nothing.
    #[serde(with = "crate::secret::b64_bytes")]
    pub approval_public: Vec<u8>,
    /// How the approval key checks its owner and what that is worth, as the device says itself.
    pub method: Method,
    pub tier: Tier,
    /// The certificates with which the maker of the phone vouches for the approval key: that it lives in
    /// secure hardware and wants a biometric. The first is the key's. Empty where the system has none.
    /// Reading them is the business of whoever trusts the device.
    #[serde(with = "crate::secret::b64_list", default)]
    pub attestation: Vec<Vec<u8>>,
}

impl DeviceInfo {
    /// A device that only asks: a computer.
    #[must_use]
    pub fn asker(name: &str, platform: Platform) -> DeviceInfo {
        DeviceInfo {
            name: name.to_string(),
            platform,
            scheme: SCHEME.to_string(),
            approval_public: Vec::new(),
            method: Method::None,
            tier: Tier::None,
            attestation: Vec::new(),
        }
    }

    /// A device that approves with `key`.
    #[must_use]
    pub fn approver(name: &str, platform: Platform, key: &dyn DeviceKey) -> DeviceInfo {
        let (method, tier) = key.gate();
        DeviceInfo {
            name: name.to_string(),
            platform,
            scheme: SCHEME.to_string(),
            approval_public: key.public_key(),
            method,
            tier,
            attestation: key.attestation(),
        }
    }

    /// Whether the other side may keep this description: a name of one line, the scheme of this version,
    /// a public key on the curve (which an approver has to have), a proof within its bounds.
    ///
    /// # Errors
    ///
    /// [`PairError::Invalid`] with what is wrong.
    pub fn check(&self, approver: bool) -> Result<(), PairError> {
        let wrong = |why: String| Err(PairError::Invalid(why));
        let length = self.name.chars().count();
        if length == 0
            || length > NAME_MAX
            || self.name.chars().any(crate::bytes::hides)
            || self.name.trim() != self.name
        {
            return wrong(format!(
                "a device name is one line of 1 to {NAME_MAX} visible characters without spaces at its ends"
            ));
        }
        if self.scheme != SCHEME {
            return wrong(format!("scheme {:?}, not {SCHEME}", self.scheme));
        }
        if !self.approval_public.is_empty() && !is_public_key(&self.approval_public) {
            return wrong("the approval key is not a P-256 public key".into());
        }
        if approver && self.approval_public.is_empty() {
            return wrong("an approver has an approval key".into());
        }
        if self.attestation.len() > ATTESTATION_CERTS_MAX
            || self.attestation.iter().map(Vec::len).sum::<usize>() > ATTESTATION_BYTES_MAX
        {
            return wrong("the proof of the approval key is too long".into());
        }
        Ok(())
    }

    /// The description as bytes of the transcript: each field behind its length, in a fixed order.
    pub(crate) fn canonical(&self) -> Vec<u8> {
        // 4 bytes on every platform: a phone and a computer count in words of different lengths
        let certificates = u32::try_from(self.attestation.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes();
        let mut out = Vec::new();
        for part in [
            self.name.as_bytes(),
            self.platform.as_str().as_bytes(),
            self.scheme.as_bytes(),
            &self.approval_public,
            self.method.as_str().as_bytes(),
            self.tier.as_str().as_bytes(),
            &certificates[..],
        ] {
            crate::transcript::field(&mut out, part);
        }
        for certificate in &self.attestation {
            crate::transcript::field(&mut out, certificate);
        }
        out
    }
}

/// The id of a device: the first 16 bytes of the SHA-256 of its identity key, in hexadecimal. The identity
/// key is the public half of its approval key, or its endpoint id when it approves nothing.
#[must_use]
pub fn device_id(identity: &[u8]) -> String {
    let mut id = hex(&sha256(identity));
    id.truncate(32);
    id
}

/// The id of the device that `info` describes and that connected from `endpoint`.
#[must_use]
pub fn device_id_of(info: &DeviceInfo, endpoint: &EndpointId) -> String {
    if info.approval_public.is_empty() {
        device_id(endpoint)
    } else {
        device_id(&info.approval_public)
    }
}

/// What a computer keeps about a phone, beside the key the two share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    /// The [`device_id`] of its approval key: the name of the phone in a list and in a statement.
    pub device_id: String,
    pub info: DeviceInfo,
    /// Its endpoint id in hexadecimal, as the connection proved it. No other peer may answer for it.
    pub endpoint_id: String,
    /// When it was paired, on the clock of the computer.
    pub paired_at: i64,
}

impl DeviceRecord {
    /// This phone as an approver of a list, added at `added`.
    #[must_use]
    pub fn approver(&self, added: i64) -> Approver {
        Approver {
            device_id: self.device_id.clone(),
            public_key: self.info.approval_public.clone(),
            added,
            name: self.info.name.clone(),
        }
    }

    /// Its line in a list of approvers, added at `added`.
    #[must_use]
    pub fn approver_line(&self, added: i64) -> String {
        self.approver(added).line()
    }
}

/// What the system shows beside the question for the finger or the face.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Prompt {
    /// One line: what is asked.
    pub title: String,
    /// What is signed, in plain words.
    pub text: String,
}

/// The key a device approves with. The app of the phone implements it over the key in its secure
/// hardware.
///
/// A build for people has no key in memory to sign with: `SoftwareKey` exists in tests and behind the
/// feature `software-key`, which no shipped program turns on.
#[cfg_attr(
    not(feature = "software-key"),
    doc = "```compile_fail\nlet _ = azlin_pair::device::SoftwareKey::generate(\n    azlin_pair::Method::Face,\n    azlin_pair::Tier::Strong,\n);\n```"
)]
#[async_trait::async_trait]
pub trait DeviceKey: Send + Sync {
    /// The public half: an uncompressed P-256 point, 65 bytes.
    fn public_key(&self) -> Vec<u8>;
    /// How the key checks its owner, and what that is worth.
    fn gate(&self) -> (Method, Tier);
    /// The certificates that vouch for the key ([`DeviceInfo::attestation`]).
    fn attestation(&self) -> Vec<Vec<u8>> {
        Vec::new()
    }
    /// The ECDSA P-256 signature over the SHA-256 of `message`, in DER. The hardware first asks for the
    /// biometric and shows `prompt`. When the check fails or the owner closes it, nothing is signed.
    async fn sign(&self, message: &[u8], prompt: &Prompt) -> Result<Vec<u8>, PairError>;
}

/// The length of [`DeviceKey::public_key`].
pub const PUBLIC_KEY_LEN: usize = ES256_PUBLIC_LEN;

/// An approval key in memory: the phone of the tests. It reports the gate it was made with, so a test
/// can also play a phone that has only a passcode.
#[cfg(any(test, feature = "software-key"))]
pub struct SoftwareKey {
    key: azul_crypto::compat::Es256Key,
    method: Method,
    tier: Tier,
}

#[cfg(any(test, feature = "software-key"))]
impl SoftwareKey {
    /// The key with these 32 bytes.
    ///
    /// # Errors
    ///
    /// Bytes that are no key of the curve.
    pub fn from_seed(seed: [u8; 32], method: Method, tier: Tier) -> Result<SoftwareKey, PairError> {
        let key = azul_crypto::compat::Es256Key::from_secret(&seed)
            .map_err(|e| PairError::Key(e.to_string()))?;
        Ok(SoftwareKey { key, method, tier })
    }

    /// A fresh random key.
    ///
    /// # Errors
    ///
    /// When the system has no random bytes.
    pub fn generate(method: Method, tier: Tier) -> Result<SoftwareKey, PairError> {
        let key = azul_crypto::compat::Es256Key::generate(&mut azul_crypto::rng::OsRng)
            .map_err(|e| PairError::Key(e.to_string()))?;
        Ok(SoftwareKey { key, method, tier })
    }

    /// The signature without a question: for a test that signs what no phone would.
    ///
    /// # Errors
    ///
    /// When the key does not sign.
    pub fn sign_now(&self, message: &[u8]) -> Result<Vec<u8>, PairError> {
        let raw = self
            .key
            .sign(message)
            .map_err(|e| PairError::Key(e.to_string()))?;
        azul_crypto::compat::es256_signature_to_der(&raw).ok_or(PairError::BadSignature)
    }
}

#[cfg(any(test, feature = "software-key"))]
#[async_trait::async_trait]
impl DeviceKey for SoftwareKey {
    fn public_key(&self) -> Vec<u8> {
        self.key.public_sec1().to_vec()
    }

    fn gate(&self) -> (Method, Tier) {
        (self.method, self.tier)
    }

    async fn sign(&self, message: &[u8], _prompt: &Prompt) -> Result<Vec<u8>, PairError> {
        self.sign_now(message)
    }
}
