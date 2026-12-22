//! Who signed a credits request.

use azlin_contract::credits::{
    signed_message, DEVICE_HEADER, MAX_SKEW_S, SIGNATURE_HEADER, SIGN_DOMAIN, TIME_HEADER,
};
use azul_crypto::{
    policy::Policy,
    sig::{self, SigSet, VerifyKeys},
    SuiteId,
};

use super::{id_of, unhex};

/// The largest public key bundle and the largest signature set that is read, in bytes.
pub const MAX_KEYS_BYTES: usize = 16 << 10;
pub const MAX_SIG_BYTES: usize = 32 << 10;

/// A request that is not answered: 401 with a code and the line for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denied {
    /// The headers of the signature are missing or do not read.
    Unsigned,
    /// The time is more than [`MAX_SKEW_S`] seconds off.
    Stale,
    /// The device is in no member list of this account, and is no service of Azlin.
    UnknownDevice,
    BadSignature,
}

impl Denied {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Denied::Unsigned => "unsigned",
            Denied::Stale => "stale",
            Denied::UnknownDevice => "unknown_device",
            Denied::BadSignature => "bad_signature",
        }
    }

    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Denied::Unsigned => "The request carries no device signature.",
            Denied::Stale => "The clock of this machine is more than five minutes off.",
            Denied::UnknownDevice => "This machine is in no network with credits here.",
            Denied::BadSignature => "The signature of the request does not verify.",
        }
    }
}

/// What the headers claim, before anything is checked but their form and the time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub device: String,
    pub time: u64,
    signature: Vec<u8>,
}

impl Claim {
    /// Reads the three headers.
    ///
    /// # Errors
    /// [`Denied::Unsigned`], [`Denied::Stale`].
    pub fn read(header: &dyn Fn(&str) -> Option<String>, now_s: u64) -> Result<Claim, Denied> {
        let device = header(DEVICE_HEADER).filter(|d| is_device_id(d)).ok_or(Denied::Unsigned)?;
        let time: u64 = header(TIME_HEADER).and_then(|t| t.parse().ok()).ok_or(Denied::Unsigned)?;
        let signature = header(SIGNATURE_HEADER)
            .and_then(|s| unhex(&s, MAX_SIG_BYTES))
            .filter(|s| !s.is_empty())
            .ok_or(Denied::Unsigned)?;
        if time.abs_diff(now_s) > MAX_SKEW_S {
            return Err(Denied::Stale);
        }
        Ok(Claim { device, time, signature })
    }

    /// Checks the signature against the device's public keys.
    ///
    /// # Errors
    /// [`Denied::BadSignature`].
    pub fn verify(&self, suite: u16, keys_hex: &str, method: &str, path: &str, body: &[u8], now_s: u64) -> Result<(), Denied> {
        let message = signed_message(method, path, self.time, body);
        if signed_by(suite, keys_hex, SIGN_DOMAIN, &message, &self.signature, now_s) {
            Ok(())
        } else {
            Err(Denied::BadSignature)
        }
    }

    /// The name of the request: the device and what it signed. The same request sent again has the
    /// same one, whatever its signature (a signature set is made with fresh randomness).
    #[must_use]
    pub fn request_id(&self, method: &str, path: &str, body: &[u8]) -> String {
        id_of(&[b"azlin-credits-request", self.device.as_bytes(), &signed_message(method, path, self.time, body)])
    }
}

/// 64 lower-case hex digits: the id of a machine on azci's network.
#[must_use]
pub fn is_device_id(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `signature` is one of `message` in `domain` by the owner of the keys, under one of the
/// strongest suites. A key of a weaker suite signs nothing here.
#[must_use]
pub fn signed_by(suite: u16, keys_hex: &str, domain: &str, message: &[u8], signature: &[u8], now_s: u64) -> bool {
    let policy = Policy::strongest().at(now_s);
    let keys = unhex(keys_hex, MAX_KEYS_BYTES).and_then(|k| VerifyKeys::from_bytes(SuiteId(suite), &k).ok());
    let (Some(keys), Ok(set)) = (keys, SigSet::from_bytes(signature, &policy.limits)) else {
        return false;
    };
    set.suite == keys.suite && sig::verify(&policy, &keys, domain, message, &set).is_verified()
}

/// Who a verified request comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Caller {
    /// A machine of the account's network.
    Machine { device: String, owner: bool },
    /// A service of Azlin.
    Service { id: String, role: super::Role },
}
