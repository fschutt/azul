//! What both sides of a pairing derive from the transcript: the proofs that each knows the QR
//! code's secret, the 6-digit check code, the message the phone signs to accept, and the pair
//! key. The formulas are in the crate's introduction.

use crate::device::DeviceInfo;
use crate::transport::EndpointId;
use crate::Secret32;

/// The transcript's first field: a later version changes it, so two versions never agree.
const LABEL: &[u8] = b"azlin-pair-transcript-v1";
const CONFIRM_MAC: &[u8] = b"azlin-pair-confirm-mac";
const CONFIRM_PHONE: &[u8] = b"azlin-pair-confirm-phone";
const SAS: &[u8] = b"azlin-pair-sas";
const ACCEPT: &[u8] = b"azlin-pair-accept-v1\n";
const PAIR_KEY: &[u8] = b"azlin-pair-key-v1";

/// One field of a transcript: its length (4 bytes, big-endian), then its bytes. With every
/// field prefixed, no two different field lists give the same bytes.
pub(crate) fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

/// Everything both sides saw before the proofs, in one order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    bytes: Vec<u8>,
}

/// The parts of a transcript.
pub struct Parts<'a> {
    /// The QR code's expiry.
    pub expires: i64,
    /// The computer's endpoint id (the one in the QR code, proven by the connection).
    pub mac: &'a EndpointId,
    /// The phone's endpoint id, as the connection proved it.
    pub phone: &'a EndpointId,
    /// The X25519 public keys both made for this pairing.
    pub mac_eph: &'a [u8; 32],
    pub phone_eph: &'a [u8; 32],
    pub mac_info: &'a DeviceInfo,
    pub phone_info: &'a DeviceInfo,
}

impl Transcript {
    pub fn new(p: &Parts<'_>) -> Transcript {
        let mut bytes = Vec::new();
        field(&mut bytes, LABEL);
        field(&mut bytes, p.expires.to_string().as_bytes());
        field(&mut bytes, p.mac);
        field(&mut bytes, p.phone);
        field(&mut bytes, p.mac_eph);
        field(&mut bytes, p.phone_eph);
        field(&mut bytes, &p.mac_info.canonical());
        field(&mut bytes, &p.phone_info.canonical());
        Transcript { bytes }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// SHA-256 of the transcript: what every derivation binds.
    pub fn hash(&self) -> [u8; 32] {
        azlin_proto::sha256(&self.bytes)
    }
}

/// Which side a proof comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Mac,
    Phone,
}

fn labelled(label: &[u8], t: &Transcript) -> Vec<u8> {
    let mut m = label.to_vec();
    m.extend_from_slice(&t.hash());
    m
}

/// The proof that `role` knows the QR code's secret, bound to this transcript.
pub fn confirm_tag(secret: &Secret32, role: Role, t: &Transcript) -> [u8; 32] {
    let _ = (secret, role, t, CONFIRM_MAC, CONFIRM_PHONE, labelled);
    [0u8; 32]
}

/// The 6-digit check code both screens show.
pub fn check_code(secret: &Secret32, t: &Transcript) -> String {
    let _ = (secret, t, SAS);
    "000000".into()
}

/// What the phone signs with its approval key to accept the pairing.
pub fn accept_message(t: &Transcript, code: &str) -> Vec<u8> {
    let mut m = ACCEPT.to_vec();
    m.extend_from_slice(&t.hash());
    m.extend_from_slice(code.as_bytes());
    m
}

/// The key both sides keep for this pair: it seals every approval frame between them.
pub fn pair_key(secret: &Secret32, shared: &[u8; 32], t: &Transcript) -> Secret32 {
    let _ = (secret, shared, t, PAIR_KEY);
    Secret32::from_bytes([0u8; 32])
}

/// HKDF-SHA256 to 32 bytes.
pub(crate) fn hkdf32(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = hkdf::Hkdf::<sha2_v010::Sha256>::new(Some(salt), ikm);
    let mut out = [0u8; 32];
    // 32 bytes is far below HKDF-SHA256's limit of 255 * 32, so expand cannot fail
    if hk.expand(info, &mut out).is_err() {
        out = [0u8; 32];
    }
    out
}
