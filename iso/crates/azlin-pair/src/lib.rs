//! Pairing a phone with a computer in person, and asking the paired phone to approve an action.
//!
//! Both halves run over any [`transport`]: iroh between real devices (feature `iroh`), a network in
//! memory in the tests. The computer's program and the app on the phone link this crate, so the
//! two halves cannot drift apart.
//!
//! **Pairing** ([`pair`], ALPN [`ALPN_PAIR`]). The computer shows a QR code ([`qr::QrPayload`]): its
//! endpoint id, a secret `s` of 32 bytes that is used once, and an expiry five minutes ahead. The
//! phone scans it and dials the computer. The phone sends a public key made for this pairing and a
//! description of itself ([`device::DeviceInfo`], with the public half of its approval key); the computer
//! answers with its own description and 32 random bytes sealed to that key. The sealing is a hybrid
//! suite of `azlin-crypto` (an elliptic curve and ML-KEM-1024 together), so a recording of the
//! pairing opens neither to a broken curve nor to a quantum computer. Everything both sides saw is the
//! transcript ([`transcript`]), `H` its SHA-384. Then:
//!
//! ```text
//! proof     = HMAC-SHA-512(s, "azlin-pair/2 proof of the phone" || H)       phone -> computer, checked first
//!             HMAC-SHA-512(s, "azlin-pair/2 proof of the computer" || H)    computer -> phone
//! digits    = HMAC-SHA-512(s, "azlin-pair/2 digits" || H), read as one big-endian number,
//!             mod 1 000 000, written as 6 digits with leading zeros
//! accept    = ECDSA-P256(the phone's approval key, "azlin-pair-accept/2\n" || H || digits)
//! pair key  = KDF("azlin-pair/2 pair key"; s, the sealed bytes, H), 32 bytes
//! ```
//!
//! A device that never saw the QR code cannot make the proof. A device that photographed it and
//! dialed first gets a transcript of its own: the digits on the computer are not the ones on the
//! owner's phone, and the owner says no. The phone's signature over the digits proves that its
//! approval key works before the computer keeps the record.
//!
//! **Approvals** ([`approve`], ALPN [`ALPN_APPROVE`]). There is no push message: the computer holds at
//! most one request, and the phone dials in when its app opens. Each connection derives keys of its
//! own from the pair key and two fresh nonces, and every frame after the greeting is sealed, so a
//! relay sees no names of actions. The phone shows the request in plain words, signs the statement
//! that the servers check ([`approval`]) or a refusal with its approval key, and the computer checks the
//! signature, the nonce, the expiry and that this phone may answer.
//!
//! **The signature** is ECDSA over P-256: the secure hardware of phones offers no other. It is the
//! compatibility suite `compat-acme-es256` of `azlin-crypto` in kind, named [`SCHEME`] in every record and
//! list, so that a later scheme is told apart and never misread.

#![forbid(unsafe_code)]
// Servers and apps link it: no input makes it panic. A test may unwrap.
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

pub mod approval;
pub mod bytes;

#[cfg(feature = "protocol")]
pub mod approve;
#[cfg(feature = "protocol")]
pub mod device;
#[cfg(feature = "iroh")]
pub mod iroh_transport;
#[cfg(feature = "protocol")]
pub mod pair;
#[cfg(feature = "protocol")]
pub mod qr;
#[cfg(feature = "protocol")]
mod secret;
#[cfg(feature = "protocol")]
pub mod transcript;
#[cfg(feature = "protocol")]
pub mod transport;
#[cfg(feature = "protocol")]
mod wire;

#[cfg(all(test, feature = "protocol"))]
mod testkit;

pub use approval::SCHEME;
#[cfg(any(test, feature = "software-key"))]
#[cfg(feature = "protocol")]
pub use device::SoftwareKey;
#[cfg(feature = "protocol")]
pub use device::{DeviceInfo, DeviceKey, DeviceRecord, Method, Platform, Prompt, Tier};
#[cfg(feature = "protocol")]
pub use qr::QrPayload;
#[cfg(feature = "protocol")]
pub use secret::Secret32;
#[cfg(feature = "protocol")]
pub use transport::{Channel, Dialer, EndpointId, Listener, PeerAddr};

/// The protocol of a pairing: the phone dials the computer it scanned.
pub const ALPN_PAIR: &[u8] = b"azlin-pair/2";
/// The protocol of approvals: a paired phone fetches the computer's request.
pub const ALPN_APPROVE: &[u8] = b"azlin-approve/2";

/// How many seconds a pairing code is good for.
pub const QR_TTL_SECS: i64 = 300;
/// How many seconds a request waits for its answer.
pub const APPROVAL_TTL_SECS: i64 = 120;
/// How many seconds the clocks of two devices may differ.
pub const SKEW_SECS: i64 = 300;
/// The longest frame either side reads. Anything longer is a broken peer.
pub const MAX_FRAME: usize = 64 * 1024;
/// How many devices may show a wrong secret before the computer stops the pairing. The secret is too
/// long to guess, so a second failure already means that somebody else is trying.
pub const MAX_FAILED_PROOFS: u32 = 3;
/// How many seconds dialing a device may take.
pub const CONNECT_SECS: u64 = 20;

/// Why a pairing or an approval did not go through.
#[cfg(feature = "protocol")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairError {
    /// Not a pairing code, and what is wrong with it.
    BadQr(String),
    /// The pairing code or the request expired.
    Expired,
    /// The other device does not know the secret of this pairing.
    WrongSecret,
    /// The connection reached another endpoint than it was made for.
    WrongPeer { expected: String, found: String },
    /// The other device does not speak this protocol.
    WrongAlpn(String),
    /// The other device cannot be reached, and why.
    Unreachable(String),
    /// The connection closed.
    Closed,
    /// No answer in time.
    Timeout,
    /// The other device broke the protocol, and how.
    Protocol(String),
    /// The phone said no.
    RefusedOnPhone,
    /// The computer said no.
    RefusedOnComputer,
    /// The owner said no on this device.
    RefusedHere,
    /// Too many devices showed a wrong secret.
    TooManyAttempts,
    /// The approval key did not sign, and why.
    Key(String),
    /// A signature does not verify.
    BadSignature,
    /// The request was answered already.
    Replayed,
    /// The answer is not for this request, and why.
    Mismatch(String),
    /// This device may not answer this request.
    NotEligible,
    /// Nothing waits for an answer.
    NothingPending,
    /// What was given cannot be used, and why.
    Invalid(String),
}

#[cfg(feature = "protocol")]
impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairError::BadQr(why) => write!(f, "not a pairing code: {why}"),
            PairError::Expired => f.write_str("the pairing code or the request expired"),
            PairError::WrongSecret => {
                f.write_str("the other device does not know the secret of this pairing")
            }
            PairError::WrongPeer { expected, found } => {
                write!(f, "the connection reached {found}, not {expected}")
            }
            PairError::WrongAlpn(alpn) => write!(f, "the other device does not speak {alpn}"),
            PairError::Unreachable(why) => write!(f, "the other device cannot be reached: {why}"),
            PairError::Closed => f.write_str("the connection closed"),
            PairError::Timeout => f.write_str("no answer in time"),
            PairError::Protocol(why) => write!(f, "the other device broke the protocol: {why}"),
            PairError::RefusedOnPhone => f.write_str("the phone said no"),
            PairError::RefusedOnComputer => f.write_str("the computer said no"),
            PairError::RefusedHere => f.write_str("refused here"),
            PairError::TooManyAttempts => {
                f.write_str("too many devices showed a wrong secret: start again")
            }
            PairError::Key(why) => write!(f, "the approval key: {why}"),
            PairError::BadSignature => f.write_str("a signature does not verify"),
            PairError::Replayed => f.write_str("this request was answered already"),
            PairError::Mismatch(why) => write!(f, "the answer is not for this request: {why}"),
            PairError::NotEligible => f.write_str("this device may not answer this request"),
            PairError::NothingPending => f.write_str("nothing waits for an answer"),
            PairError::Invalid(why) => f.write_str(why),
        }
    }
}

#[cfg(feature = "protocol")]
impl std::error::Error for PairError {}

/// Now, in seconds since 1970.
#[cfg(feature = "protocol")]
#[must_use]
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

/// `secs` from now on tokio's clock (a time in the past waits for nothing).
#[cfg(feature = "protocol")]
pub(crate) fn deadline_in(secs: i64) -> tokio::time::Instant {
    let secs = u64::try_from(secs).unwrap_or(0);
    tokio::time::Instant::now() + std::time::Duration::from_secs(secs)
}
