//! Devices: what each side of a pairing says about itself, the record the computer keeps of a
//! paired phone, and the key a phone approves with.
//!
//! The approval key is the phone's: ECDSA P-256, in the Secure Enclave or the Android Keystore,
//! released only by a biometric. [`DeviceKey`] is all this crate needs of it, so the phone app's
//! hardware key and the tests' `SoftwareKey` fit the same place.

use serde::{Deserialize, Serialize};

use crate::PairError;

/// The one signature scheme an approver list names and the nodes verify.
pub const SCHEME: &str = "p256-ecdsa";
/// The longest device name, in characters.
pub const NAME_MAX: usize = 64;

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

/// How much a device's check of its owner is worth: a hardware-bound biometric (Face ID, Touch
/// ID, Android Class 3), a weaker biometric, or something the owner knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Strong,
    Convenience,
    Knowledge,
    /// A stand-in for a phone in a test (`examples/phone_standin.rs`): it checks nobody. It counts
    /// for images of a test key only, never for a release.
    Test,
    /// No check at all (a computer that approves nothing).
    None,
}

impl Tier {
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

/// How the owner was checked: what an activation statement's `method=` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Face,
    Fingerprint,
    Passcode,
    None,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Face => "face",
            Method::Fingerprint => "fingerprint",
            Method::Passcode => "passcode",
            Method::None => "none",
        }
    }

    pub fn parse(s: &str) -> Option<Method> {
        match s {
            "face" => Some(Method::Face),
            "fingerprint" => Some(Method::Fingerprint),
            "passcode" => Some(Method::Passcode),
            "none" => Some(Method::None),
            _ => None,
        }
    }

    /// Whether an approval made this way may put an image live: a biometric, never a passcode.
    pub fn is_biometric(self) -> bool {
        matches!(self, Method::Face | Method::Fingerprint)
    }
}

/// What one side of a pairing says about itself. Both sides' descriptions are part of the
/// transcript, so neither can be changed without the 6 digits changing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// The name the owner gave the device ("Anna's iPhone"). It ends an approver list's line,
    /// so it is one line of at most [`NAME_MAX`] characters.
    pub name: String,
    pub platform: Platform,
    /// [`SCHEME`]; kept so a later scheme is refused, not misread.
    pub scheme: String,
    /// The approval key's public half (SEC1, uncompressed P-256). Empty for a device that
    /// approves nothing, such as the computer that asks.
    #[serde(with = "crate::b64_bytes")]
    pub approval_public: Vec<u8>,
    /// What the approval key's gate checks: the phone's biometric and its tier, as the phone
    /// reports them (attested on Android, reported on iOS).
    pub method: Method,
    pub tier: Tier,
    /// Android's key attestation chain (proves the key lives in the TEE or StrongBox); empty
    /// elsewhere.
    #[serde(with = "crate::b64_bytes", default)]
    pub attestation: Vec<u8>,
}

impl DeviceInfo {
    /// A device that only asks (the computer): no approval key.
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
    pub fn approver(name: &str, platform: Platform, key: &dyn DeviceKey) -> DeviceInfo {
        let (method, tier) = key.gate();
        DeviceInfo {
            name: name.to_string(),
            platform,
            scheme: SCHEME.to_string(),
            approval_public: key.public_key(),
            method,
            tier,
            attestation: Vec::new(),
        }
    }

    /// Refuses a description the other side must not keep: a name that is empty, too long or
    /// spans lines, another scheme, an approval key that is not P-256 (required of an approver).
    pub fn check(&self, approver: bool) -> Result<(), PairError> {
        let n = self.name.chars().count();
        if n == 0
            || n > NAME_MAX
            || self.name.chars().any(char::is_control)
            || self.name.trim() != self.name
        {
            return Err(PairError::Invalid(format!(
                "a device name is one line of 1 to {NAME_MAX} characters without spaces at its ends"
            )));
        }
        if self.scheme != SCHEME {
            return Err(PairError::Invalid(format!(
                "scheme {}, not {SCHEME}",
                self.scheme
            )));
        }
        let has_key = !self.approval_public.is_empty();
        if has_key && p256::ecdsa::VerifyingKey::from_sec1_bytes(&self.approval_public).is_err() {
            return Err(PairError::Invalid(
                "the approval key is not a P-256 public key".into(),
            ));
        }
        if approver && !has_key {
            return Err(PairError::Invalid("an approver has an approval key".into()));
        }
        Ok(())
    }

    /// The description as transcript bytes: each field length-prefixed, in a fixed order.
    pub(crate) fn canonical(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for f in [
            self.name.as_bytes(),
            self.platform.as_str().as_bytes(),
            self.scheme.as_bytes(),
            &self.approval_public,
            self.method.as_str().as_bytes(),
            self.tier.as_str().as_bytes(),
            &self.attestation,
        ] {
            crate::transcript::field(&mut out, f);
        }
        out
    }
}

/// A device's id: the first 16 bytes of the SHA-256 of its identity key, in hex. The identity
/// key is the approval key's public half, or the endpoint id for a device without one.
pub fn device_id(identity: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::sha256(identity)[..16])
}

/// The id of a device described by `info` that connected from `endpoint`.
pub fn device_id_of(info: &DeviceInfo, endpoint: &crate::EndpointId) -> String {
    if info.approval_public.is_empty() {
        device_id(endpoint)
    } else {
        device_id(&info.approval_public)
    }
}

/// What a computer keeps about a phone it paired with (beside the pair key, which is secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRecord {
    /// [`device_id`] of its approval key: what an approver list and a statement name it by.
    pub device_id: String,
    pub info: DeviceInfo,
    /// Its iroh endpoint id in hex, as the connection proved it: the only peer the approval
    /// endpoint lets in for this device.
    pub endpoint_id: String,
    /// When it was paired, on the computer's clock.
    pub paired_at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
}

impl DeviceRecord {
    /// This device's line in an `azlin-approvers-v1` document, added at `added`.
    pub fn approver_line(&self, added: i64) -> String {
        self.approver(added).line()
    }

    /// This device as an approver of a list, added at `added`.
    pub fn approver(&self, added: i64) -> azlin_proto::approval::Approver {
        azlin_proto::approval::Approver {
            device_id: self.device_id.clone(),
            public_key: self.info.approval_public.clone(),
            added,
            name: self.info.name.clone(),
        }
    }
}

/// The key a device approves with. The phone app implements it over its hardware key; the
/// tests use `SoftwareKey`.
///
/// A build for people has no key in memory to sign with (the RUSTSEC-2026-0387 ignore in
/// deny.toml rests on it): `SoftwareKey` exists only in the tests (`cfg(test)`, or the
/// `software-key` feature a crate's dev-dependencies turn on).
#[cfg_attr(
    not(feature = "software-key"),
    doc = "```compile_fail\nlet _ = azlin_pair::device::SoftwareKey::generate(\n    azlin_pair::device::Method::Face,\n    azlin_pair::device::Tier::Strong,\n);\n```"
)]
#[async_trait::async_trait]
pub trait DeviceKey: Send + Sync {
    /// The public half: SEC1, uncompressed P-256 (65 bytes).
    fn public_key(&self) -> Vec<u8>;
    /// How the key's gate checks the owner, and at which tier: what an approval made with it
    /// reports. A Face ID key answers `(Face, Strong)`.
    fn gate(&self) -> (Method, Tier);
    /// ECDSA P-256 over SHA-256 of `message`, DER. A hardware key first shows its biometric
    /// prompt with `reason`; a cancelled or failed check is an error and signs nothing.
    async fn sign(&self, message: &[u8], reason: &str) -> Result<Vec<u8>, PairError>;
}

/// A P-256 key in memory: the tests' phone. It reports whatever gate it was made with, so a test
/// can also play a phone that only has a passcode. Only in the tests (M21): a build for people
/// signs approvals with the phone's hardware key alone.
#[cfg(any(test, feature = "software-key"))]
pub struct SoftwareKey {
    key: p256::ecdsa::SigningKey,
    method: Method,
    tier: Tier,
}

#[cfg(any(test, feature = "software-key"))]
impl SoftwareKey {
    /// The key of these 32 bytes (refused when they are not a valid P-256 scalar).
    pub fn from_seed(seed: [u8; 32], method: Method, tier: Tier) -> Result<SoftwareKey, PairError> {
        let key = azlin_proto::approval::approval_key_from_seed(seed).map_err(PairError::Key)?;
        Ok(SoftwareKey { key, method, tier })
    }

    /// A fresh random key.
    pub fn generate(method: Method, tier: Tier) -> SoftwareKey {
        loop {
            let mut seed = [0u8; 32];
            azlin_proto::random_bytes(&mut seed);
            if let Ok(k) = SoftwareKey::from_seed(seed, method, tier) {
                return k;
            }
        }
    }
}

#[cfg(any(test, feature = "software-key"))]
#[async_trait::async_trait]
impl DeviceKey for SoftwareKey {
    fn public_key(&self) -> Vec<u8> {
        self.key
            .verifying_key()
            .to_encoded_point(false)
            .as_bytes()
            .to_vec()
    }

    fn gate(&self) -> (Method, Tier) {
        (self.method, self.tier)
    }

    async fn sign(&self, message: &[u8], _reason: &str) -> Result<Vec<u8>, PairError> {
        use p256::ecdsa::signature::Signer;
        let sig: p256::ecdsa::Signature = self.key.sign(message);
        Ok(sig.to_der().as_bytes().to_vec())
    }
}
