//! What both sides of a pairing compute from the transcript: the proofs that each knows the secret of
//! the QR code, the six digits, the message the phone signs to accept, and the key the pair shares.
//! The formulas are in the introduction of the crate.

use azul_crypto::{
    hash::sha384_parts,
    kdf::{kdf, mac, Context},
};

use crate::{device::DeviceInfo, EndpointId, PairError, Secret32};

/// The first field of a transcript. A later version has another one, so two versions never agree.
const LABEL: &[u8] = b"azlin-pair/2 transcript";
const PROOF_COMPUTER: &[u8] = b"azlin-pair/2 proof of the computer";
const PROOF_PHONE: &[u8] = b"azlin-pair/2 proof of the phone";
const DIGITS: &[u8] = b"azlin-pair/2 digits";
const ACCEPT: &[u8] = b"azlin-pair-accept/2\n";
const PAIR_KEY: Context = Context("azlin-pair/2 pair key");

/// One field of a transcript: its length in 4 bytes, big-endian, then its bytes. No two different lists
/// of fields give the same bytes.
pub(crate) fn field(out: &mut Vec<u8>, bytes: &[u8]) {
    // a frame is at most 64 KiB, and nothing longer reaches a transcript
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&length.to_be_bytes());
    out.extend_from_slice(bytes);
}

/// Everything both sides saw before the proofs, in one order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    bytes: Vec<u8>,
}

/// The parts of a transcript.
pub struct Parts<'a> {
    /// The expiry of the QR code.
    pub expires: i64,
    /// The endpoint id of the computer: the one in the QR code, proved by the connection.
    pub computer: &'a EndpointId,
    /// The endpoint id of the phone, as the connection proved it.
    pub phone: &'a EndpointId,
    /// The suite and the public key the phone made for this pairing.
    pub suite: u16,
    pub phone_kem: &'a [u8],
    /// What the computer sealed to that key.
    pub sealed: &'a [u8],
    pub computer_info: &'a DeviceInfo,
    pub phone_info: &'a DeviceInfo,
}

impl Transcript {
    #[must_use]
    pub fn new(p: &Parts<'_>) -> Transcript {
        let mut bytes = Vec::new();
        field(&mut bytes, LABEL);
        field(&mut bytes, &p.expires.to_be_bytes());
        field(&mut bytes, p.computer);
        field(&mut bytes, p.phone);
        field(&mut bytes, &p.suite.to_be_bytes());
        field(&mut bytes, p.phone_kem);
        field(&mut bytes, p.sealed);
        field(&mut bytes, &p.computer_info.canonical());
        field(&mut bytes, &p.phone_info.canonical());
        Transcript { bytes }
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The SHA-384 of the transcript: what everything below is bound to.
    #[must_use]
    pub fn hash(&self) -> [u8; 48] {
        sha384_parts(&[&self.bytes])
    }
}

/// Which side a proof comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Computer,
    Phone,
}

fn labelled(label: &[u8], t: &Transcript) -> Vec<u8> {
    [label, &t.hash()].concat()
}

fn failed(what: &str) -> PairError {
    PairError::Protocol(format!("{what} could not be computed"))
}

/// The proof that `role` knows the secret of the QR code, bound to this transcript.
///
/// # Errors
///
/// None that a valid secret can give: the error is there so that no call panics.
pub fn proof(secret: &Secret32, role: Role, t: &Transcript) -> Result<[u8; 64], PairError> {
    let label = match role {
        Role::Computer => PROOF_COMPUTER,
        Role::Phone => PROOF_PHONE,
    };
    mac(secret.as_bytes(), &labelled(label, t)).map_err(|_| failed("the proof"))
}

/// The six digits both screens show: the MAC as one big-endian number, mod a million, with leading zeros.
/// Reducing byte by byte gives exactly that remainder.
///
/// # Errors
///
/// As [`proof`].
pub fn digits(secret: &Secret32, t: &Transcript) -> Result<String, PairError> {
    let number = mac(secret.as_bytes(), &labelled(DIGITS, t)).map_err(|_| failed("the digits"))?;
    let rest = number.iter().fold(0u64, |rest, byte| {
        (rest * 256 + u64::from(*byte)) % 1_000_000
    });
    Ok(format!("{rest:06}"))
}

/// What the phone signs with its approval key to accept the pairing.
#[must_use]
pub fn accept_message(t: &Transcript, digits: &str) -> Vec<u8> {
    [ACCEPT, &t.hash(), digits.as_bytes()].concat()
}

/// The key both sides keep for this pair. It needs the secret of the QR code AND the bytes that were
/// sealed: a photograph of the code does not open what was recorded, and neither does a broken suite alone.
///
/// # Errors
///
/// As [`proof`].
pub fn pair_key(
    secret: &Secret32,
    shared: &Secret32,
    t: &Transcript,
) -> Result<Secret32, PairError> {
    let mut key = zeroize::Zeroizing::new([0u8; 32]);
    kdf(
        &PAIR_KEY,
        &[secret.as_bytes(), shared.as_bytes(), &t.hash()],
        &mut *key,
    )
    .map_err(|_| failed("the key"))?;
    Ok(Secret32::from_bytes(*key))
}

#[cfg(test)]
#[path = "props_test.rs"]
mod props_test;
