//! Pairing a phone with a computer in person, and asking the paired phone to approve an action.
//!
//! Both halves run over any [`transport`]: iroh between real devices (feature `iroh`), an
//! in-memory network in the tests. AzCtl, the azctl CLI and the phone app link this crate, so the
//! computer's half and the phone's half are the same code.
//!
//! **Pairing** ([`pair`], ALPN [`ALPN_PAIR`]). The computer shows a QR code ([`qr::QrPayload`]):
//! its endpoint id, a one-time 32-byte secret `s` and an expiry five minutes ahead. The phone
//! scans it and dials the computer. Both sides make a fresh X25519 key and swap it with a
//! description of themselves ([`device::DeviceInfo`]); the phone's holds the public half of its
//! approval key. Everything both sides saw is the transcript `T` ([`transcript`]). Then:
//!
//! ```text
//! H         = SHA-256(T)
//! proof     = HMAC-SHA256(s, "azlin-pair-confirm-phone" || H)    phone -> computer, checked first
//!             HMAC-SHA256(s, "azlin-pair-confirm-mac"   || H)    computer -> phone
//! check     = HMAC-SHA256(s, "azlin-pair-sas" || H), read as a 256-bit big-endian number,
//!             mod 1 000 000, written as 6 digits with leading zeros
//! accept    = ECDSA-P256(the phone's approval key, "azlin-pair-accept-v1\n" || H || check)
//! pair key  = HKDF-SHA256(salt = s, ikm = X25519(computer's key, phone's key),
//!                         info = "azlin-pair-key-v1" || H), 32 bytes
//! ```
//!
//! A device that never saw the QR code cannot produce the proof. A device that photographed it
//! and dialed first gets its own transcript, so the 6 digits on the computer differ from the ones
//! on the owner's phone, and the owner says no. The phone's signature over the check proves its
//! approval key works before the computer keeps the record.
//!
//! **Approvals** ([`approve`], ALPN [`ALPN_APPROVE`]). No push: the computer holds at most one
//! pending request, and the phone dials in when its app opens. Each connection derives its own
//! keys from the pair key and two fresh nonces, and every frame after the greeting is sealed
//! (ChaCha20-Poly1305), so a relay sees no action names. The phone shows the request in plain
//! words, signs the statement the nodes check (or a refusal) with its approval key, and the
//! computer checks the signature, the nonce, the expiry and that the device may answer.

// AzCtl, azctl and the phone link it: no panic paths (ENTERPRISE27 n12); a test may unwrap
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod approve;
pub mod device;
pub mod pair;
pub mod qr;
pub mod transcript;
pub mod transport;
mod wire;

#[cfg(feature = "iroh")]
pub mod iroh_transport;

#[cfg(any(test, feature = "software-key"))]
pub use device::SoftwareKey;
pub use device::{DeviceInfo, DeviceKey, DeviceRecord, Method, Platform, Tier};
pub use qr::QrPayload;
pub use transport::{Channel, Dialer, EndpointId, Listener, PeerAddr};

/// The protocol of a pairing: the phone dials the computer it scanned.
pub const ALPN_PAIR: &[u8] = b"azul-keyvault-pair/1";
/// The protocol of approvals: a paired phone fetches the computer's pending request.
pub const ALPN_APPROVE: &[u8] = b"azul-keyvault-approve/1";

/// How long a pairing code is good for.
pub const QR_TTL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);
/// How long a request waits for its answer (a Sensitive approval).
pub const APPROVAL_TTL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(120);
/// The clock difference between two devices that is tolerated.
pub const SKEW_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);
/// The largest frame either side reads; anything longer is a broken peer.
pub const MAX_FRAME: usize = 64 * 1024;
/// How many devices may show a wrong secret before the computer stops the pairing: the secret
/// is too long to guess, so a second failure already means someone else is trying.
pub const MAX_FAILED_PROOFS: u32 = 3;
/// How long dialing a device may take.
pub const CONNECT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(20);

/// Why pairing or an approval did not go through.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairError {
    #[error("not a pairing code: {0}")]
    BadQr(String),
    #[error("the pairing code or the request expired")]
    Expired,
    #[error("the other device does not know this pairing's secret")]
    WrongSecret,
    #[error("the connection reached {found}, not {expected}")]
    WrongPeer { expected: String, found: String },
    #[error("the other device does not speak {0}")]
    WrongAlpn(String),
    #[error("the other device cannot be reached: {0}")]
    Unreachable(String),
    #[error("the connection closed")]
    Closed,
    #[error("no answer in time")]
    Timeout,
    #[error("the other device broke the protocol: {0}")]
    Protocol(String),
    #[error("the phone said no")]
    RefusedOnPhone,
    #[error("the computer said no")]
    RefusedOnComputer,
    #[error("refused here")]
    RefusedHere,
    #[error("too many devices showed a wrong secret: start again")]
    TooManyAttempts,
    #[error("the device key: {0}")]
    Key(String),
    #[error("a signature does not verify")]
    BadSignature,
    #[error("this request was answered already")]
    Replayed,
    #[error("the answer is not for this request: {0}")]
    Mismatch(String),
    #[error("this device may not answer this request")]
    NotEligible,
    #[error("nothing to confirm")]
    NothingPending,
    #[error("{0}")]
    Invalid(String),
}

/// The current time in unix seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A deadline `secs` from now on tokio's clock (none in the past: zero waits nothing).
pub(crate) fn deadline_in(secs: i64) -> tokio::time::Instant {
    tokio::time::Instant::now() + std::time::Duration::from_secs(secs.max(0) as u64)
}

/// 32 secret bytes that are wiped when dropped: the QR code's one-time secret and the key a
/// pair derived. Never printed (`Debug` shows only the type).
#[derive(Clone, PartialEq, Eq)]
pub struct Secret32([u8; 32]);

impl Secret32 {
    /// Fresh random bytes.
    pub fn random() -> Secret32 {
        let mut b = [0u8; 32];
        azlin_proto::random_bytes(&mut b);
        Secret32(b)
    }

    pub fn from_bytes(b: [u8; 32]) -> Secret32 {
        Secret32(b)
    }

    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// URL-safe base64 without padding (what the QR code and a stored record hold).
    pub fn to_b64url(&self) -> String {
        azlin_proto::b64url(&self.0)
    }

    pub fn from_b64url(s: &str) -> Option<Secret32> {
        let v = azlin_proto::b64url_decode(s)?;
        let b: [u8; 32] = v.as_slice().try_into().ok()?;
        Some(Secret32(b))
    }
}

impl Drop for Secret32 {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}

impl std::fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret32(..)")
    }
}

impl serde::Serialize for Secret32 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_b64url())
    }
}

impl<'de> serde::Deserialize<'de> for Secret32 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Secret32, D::Error> {
        let s = <String as serde::Deserialize>::deserialize(d)?;
        Secret32::from_b64url(&s)
            .ok_or_else(|| serde::de::Error::custom("not 32 bytes of base64url"))
    }
}

/// Bytes as standard base64 in serde (keys and signatures in the frames and the stored records).
pub(crate) mod b64_bytes {
    pub fn serialize<S: serde::Serializer, T: AsRef<[u8]>>(v: &T, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&azlin_proto::b64(v.as_ref()))
    }

    pub fn deserialize<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = <String as serde::Deserialize>::deserialize(d)?;
        azlin_proto::b64_decode(&s).ok_or_else(|| serde::de::Error::custom("not base64"))
    }
}

#[cfg(test)]
#[path = "tests/approve_tests.rs"]
mod approve_tests;
#[cfg(test)]
#[path = "tests/fixtures.rs"]
mod fixtures;
#[cfg(test)]
#[path = "tests/pair_tests.rs"]
mod pair_tests;
#[cfg(test)]
#[path = "tests/props.rs"]
mod props;
