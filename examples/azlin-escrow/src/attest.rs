//! Attestation of the key agent: what an officer checks before a share leaves the officer's device.
//!
//! A report says: this image (its measurement, a SHA-384) runs on this platform, and this session
//! key was made inside it, for this nonce. The officer's client checks four things:
//!
//! 1. The nonce is the one the client asked with, so the report is fresh.
//! 2. The platform signed the report. On real hardware this is the vendor's chain (SEV-SNP or TDX).
//!    The software double signs with a suite 3 signature set ([`SoftPlatform`]).
//! 3. The list of accepted measurements is signed by the release lane's keys.
//! 4. The measurement of the report is on that list.
//!
//! The session key is a suite 4 KEM key. The officer seals the share to it ([`crate::release`]), so
//! only the attested agent can read the share: the channel is bound to the report.

use core::fmt;

use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kem::KemPublic;
use azul_crypto::sig::{sign, verify, SigSet, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::{ct, KeyId, Policy, Rng};

use crate::audit::hex;
use crate::error::{AttestationFault, EscrowError};
use crate::key::check_escrow_suite;

/// The signature domain of a report.
pub const REPORT_DOMAIN: &str = "azlin-escrow/v1/attestation";

/// The signature domain of the list of accepted measurements.
pub const MEASUREMENTS_DOMAIN: &str = "azlin-escrow/v1/measurements";

/// The shortest nonce an officer's client asks with, in bytes.
pub const MIN_NONCE: usize = 16;

/// The longest nonce, in bytes.
pub const MAX_NONCE: usize = 64;

/// The most measurements on one list.
pub const MAX_MEASUREMENTS: usize = 64;

/// The measurement of an agent image: its SHA-384.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measurement(Vec<u8>);

impl Measurement {
    /// The measurement of the bytes of an image.
    #[must_use]
    pub fn of_image(image: &[u8]) -> Measurement {
        Measurement(hash_role(HashRole::Content, image).bytes)
    }

    /// Reads a measurement. The length is the digest length of the content hash.
    ///
    /// # Errors
    ///
    /// `Malformed("escrow-measurement-length")` for another length.
    pub fn from_bytes(bytes: &[u8]) -> Result<Measurement, EscrowError> {
        if bytes.len() != HashRole::Content.alg().digest_len() {
            return Err(EscrowError::Malformed("escrow-measurement-length"));
        }
        Ok(Measurement(bytes.to_vec()))
    }

    /// The digest bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// The measurement as lowercase hex digits.
    #[must_use]
    pub fn hex(&self) -> String {
        hex(&self.0)
    }
}

/// The bytes the release lane signs for a list: the count and then each measurement with its
/// length.
fn list_message(measurements: &[Measurement]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(measurements.len()).unwrap_or(u32::MAX).to_be_bytes());
    for measurement in measurements {
        out.extend_from_slice(&u16::try_from(measurement.0.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(&measurement.0);
    }
    out
}

/// The signed list of the measurements that officers accept. The release lane signs it with its own
/// keys, whenever a new agent image is released.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasurementList {
    measurements: Vec<Measurement>,
    signature: SigSet,
}

impl MeasurementList {
    /// Signs a list.
    ///
    /// # Errors
    ///
    /// `Malformed("escrow-measurement-list")` for an empty list, `TooLarge` over
    /// [`MAX_MEASUREMENTS`], and the errors of `sign`.
    pub fn sign(policy: &Policy, keys: &SigningKeys, measurements: Vec<Measurement>, rng: &mut dyn Rng) -> Result<MeasurementList, EscrowError> {
        if measurements.is_empty() {
            return Err(EscrowError::Malformed("escrow-measurement-list"));
        }
        if measurements.len() > MAX_MEASUREMENTS {
            return Err(EscrowError::TooLarge { what: "escrow-measurements", len: measurements.len(), max: MAX_MEASUREMENTS });
        }
        let signature = sign(policy, keys, MEASUREMENTS_DOMAIN, &list_message(&measurements), rng)?;
        Ok(MeasurementList { measurements, signature })
    }

    /// Checks the signature of the list against the release lane's keys.
    ///
    /// # Errors
    ///
    /// `Attestation(ListNotAuthentic)`.
    pub fn verify(&self, policy: &Policy, release: &VerifyKeys) -> Result<(), EscrowError> {
        match verify(policy, release, MEASUREMENTS_DOMAIN, &list_message(&self.measurements), &self.signature) {
            Verdict::Verified(_) => Ok(()),
            Verdict::Unverified(_) => Err(EscrowError::Attestation(AttestationFault::ListNotAuthentic)),
        }
    }

    /// Whether the list holds the measurement. Every entry is compared, so the time does not say
    /// which one matched.
    #[must_use]
    pub fn contains(&self, measurement: &Measurement) -> bool {
        let mut found = false;
        for entry in &self.measurements {
            found |= ct::ct_eq(&entry.0, &measurement.0);
        }
        found
    }

    /// The measurements on the list.
    #[must_use]
    pub fn measurements(&self) -> &[Measurement] {
        &self.measurements
    }

    /// The signature of the release lane.
    #[must_use]
    pub fn signature(&self) -> &SigSet {
        &self.signature
    }
}

fn check_nonce(nonce: &[u8]) -> Result<(), EscrowError> {
    if (MIN_NONCE..=MAX_NONCE).contains(&nonce.len()) {
        Ok(())
    } else {
        Err(EscrowError::Attestation(AttestationFault::Nonce))
    }
}

/// An attestation report with the session key it speaks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attestation {
    /// The measurement of the image the agent runs.
    pub measurement: Measurement,
    /// The session key of this recovery (a suite 4 KEM key), made inside the agent.
    pub session_key: KemPublic,
    /// The nonce of the officer's client.
    pub nonce: Vec<u8>,
    /// The signature of the platform over [`Attestation::body`].
    pub platform: SigSet,
}

impl Attestation {
    /// The bytes the platform signs: a label, the measurement, the id of the session key and the
    /// nonce, each with its length.
    #[must_use]
    pub fn report(measurement: &Measurement, session_key: &KeyId, nonce: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + measurement.0.len() + nonce.len());
        out.extend_from_slice(b"azlin-escrow/v1/report");
        out.push(0);
        out.extend_from_slice(&u16::try_from(measurement.0.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(&measurement.0);
        out.extend_from_slice(&session_key.0);
        out.extend_from_slice(&u16::try_from(nonce.len()).unwrap_or(u16::MAX).to_be_bytes());
        out.extend_from_slice(nonce);
        out
    }

    /// The signed bytes of this report.
    #[must_use]
    pub fn body(&self) -> Vec<u8> {
        Attestation::report(&self.measurement, &self.session_key.key_id(), &self.nonce)
    }

    /// The digest (SHA-384) of the signed bytes. A release names the report it was made for by it.
    #[must_use]
    pub fn digest(&self) -> Vec<u8> {
        hash_role(HashRole::Transcript, &self.body()).bytes
    }
}

/// The software double of the platform: it signs a report with a suite 3 signature set, where
/// real hardware signs with the vendor's chain. The agent image never holds these keys in real
/// life. Only the double does.
pub struct SoftPlatform {
    keys: SigningKeys,
}

impl fmt::Debug for SoftPlatform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SoftPlatform(..)")
    }
}

impl SoftPlatform {
    /// A platform that signs with `keys`.
    #[must_use]
    pub fn new(keys: SigningKeys) -> SoftPlatform {
        SoftPlatform { keys }
    }

    /// The public keys an officer's client trusts as the platform root.
    #[must_use]
    pub fn verify_keys(&self) -> VerifyKeys {
        self.keys.verify_keys()
    }

    /// A report for `measurement`, `session_key` and `nonce`.
    ///
    /// # Errors
    ///
    /// `Attestation(Nonce)` for a nonce outside 16 to 64 bytes, and the errors of `sign`.
    pub fn attest(&self, policy: &Policy, measurement: &Measurement, session_key: &KemPublic, nonce: &[u8], rng: &mut dyn Rng) -> Result<Attestation, EscrowError> {
        check_nonce(nonce)?;
        let body = Attestation::report(measurement, &session_key.key_id(), nonce);
        let platform = sign(policy, &self.keys, REPORT_DOMAIN, &body, rng)?;
        Ok(Attestation { measurement: measurement.clone(), session_key: session_key.clone(), nonce: nonce.to_vec(), platform })
    }
}

/// What an officer's client (and the agent, for its own image) accepts: the platform root, the
/// keys of the release lane and the signed list of measurements.
#[derive(Debug, Clone)]
pub struct AttestationPolicy {
    platform: VerifyKeys,
    release: VerifyKeys,
    list: MeasurementList,
}

impl AttestationPolicy {
    /// A policy.
    #[must_use]
    pub fn new(platform: VerifyKeys, release: VerifyKeys, list: MeasurementList) -> AttestationPolicy {
        AttestationPolicy { platform, release, list }
    }

    /// The signed list.
    #[must_use]
    pub fn list(&self) -> &MeasurementList {
        &self.list
    }

    /// Checks that the list is authentic and holds `measurement`: the agent checks its own image
    /// before it starts a recovery.
    ///
    /// # Errors
    ///
    /// `Attestation(ListNotAuthentic)`, `Attestation(MeasurementNotListed)`.
    pub fn check_image(&self, policy: &Policy, measurement: &Measurement) -> Result<(), EscrowError> {
        self.list.verify(policy, &self.release)?;
        if self.list.contains(measurement) {
            Ok(())
        } else {
            Err(EscrowError::Attestation(AttestationFault::MeasurementNotListed))
        }
    }

    /// Checks a report against the nonce the officer's client asked with. Gives the digest of the
    /// report, which the release is bound to.
    ///
    /// # Errors
    ///
    /// `Attestation` with the reason: `Nonce`, `SessionKey`, `PlatformSignature`,
    /// `ListNotAuthentic` or `MeasurementNotListed`.
    pub fn check(&self, policy: &Policy, attestation: &Attestation, nonce: &[u8]) -> Result<Vec<u8>, EscrowError> {
        check_nonce(nonce)?;
        if !ct::ct_eq(&attestation.nonce, nonce) {
            return Err(EscrowError::Attestation(AttestationFault::Nonce));
        }
        let session_ok = check_escrow_suite(attestation.session_key.suite).is_ok() && attestation.session_key.validate().is_ok();
        if !session_ok {
            return Err(EscrowError::Attestation(AttestationFault::SessionKey));
        }
        if attestation.measurement.0.len() != HashRole::Content.alg().digest_len() {
            return Err(EscrowError::Attestation(AttestationFault::Malformed));
        }
        match verify(policy, &self.platform, REPORT_DOMAIN, &attestation.body(), &attestation.platform) {
            Verdict::Verified(_) => {}
            Verdict::Unverified(_) => return Err(EscrowError::Attestation(AttestationFault::PlatformSignature)),
        }
        self.check_image(policy, &attestation.measurement)?;
        Ok(attestation.digest())
    }
}

#[cfg(test)]
#[path = "attest_test.rs"]
mod attest_test;
