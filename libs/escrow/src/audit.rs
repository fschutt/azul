//! The audit record of a recovery: a text and a signature set over it.
//!
//! The agent writes one record for every recovery, signs it, and hands it to the log
//! ([`LogSink`]) BEFORE the re-wrapped key leaves the agent. A log that refuses the record gets no
//! key out: the agent returns an error and wipes.
//!
//! The text is a list of `name: value` lines in a fixed order, so a person can read it and a program
//! can check it. The signature set covers the text bytes under the domain [`AUDIT_DOMAIN`]. For the
//! escrow of managed members the set is suite 3. For the owner's own root custody it is suite 4, a
//! root signature set.

use azul_crypto::limits::{cap, Limits};
use azul_crypto::sig::{sign, verify, SigSet, SigningKeys, Verdict, VerifyKeys};
use azul_crypto::{Policy, Rng, SuiteId};

use crate::error::EscrowError;

/// The signature domain of an audit record.
pub const AUDIT_DOMAIN: &str = "azlin-escrow/v1/audit";

/// The first line of every record text.
pub const AUDIT_HEADER_LINE: &str = "azlin-escrow audit v1";

/// The longest record text, in bytes.
pub const MAX_AUDIT_TEXT: usize = 64 * 1024;

/// Lowercase hexadecimal digits of `bytes`.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    out
}

/// The text of a record: the header line and one `name: value` line for each fact. The names are
/// fixed by the code, the values are hex digits, numbers or a checked ticket, so no value holds a
/// line break.
#[must_use]
pub fn record_text(lines: &[(&'static str, String)]) -> String {
    let mut out = String::from(AUDIT_HEADER_LINE);
    out.push('\n');
    for (name, value) in lines {
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push('\n');
    }
    out
}

/// A signed audit record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    /// The text that was signed.
    pub text: String,
    /// The signature set over the text bytes.
    pub signature: SigSet,
}

impl AuditRecord {
    /// Signs `text`.
    ///
    /// # Errors
    ///
    /// `TooLarge` over [`MAX_AUDIT_TEXT`], and the errors of `sign` (a suite the policy refuses).
    pub fn sign(policy: &Policy, keys: &SigningKeys, text: String, rng: &mut dyn Rng) -> Result<AuditRecord, EscrowError> {
        cap("escrow-audit-text", text.len(), MAX_AUDIT_TEXT)?;
        let signature = sign(policy, keys, AUDIT_DOMAIN, text.as_bytes(), rng)?;
        Ok(AuditRecord { text, signature })
    }

    /// Checks the signature set against the signer's keys. The set must be of `suite`, and every
    /// component of the suite must verify.
    ///
    /// # Errors
    ///
    /// `AuditSignature`.
    pub fn verify(&self, policy: &Policy, keys: &VerifyKeys, suite: SuiteId) -> Result<(), EscrowError> {
        if self.signature.suite != suite {
            return Err(EscrowError::AuditSignature);
        }
        match verify(policy, keys, AUDIT_DOMAIN, self.text.as_bytes(), &self.signature) {
            Verdict::Verified(_) => Ok(()),
            Verdict::Unverified(_) => Err(EscrowError::AuditSignature),
        }
    }

    /// The bytes of a log entry: the length of the text (4 bytes, big endian), the text, and the
    /// binary signature set (an AZX record of kind 2).
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let set = self.signature.to_bytes();
        let mut out = Vec::with_capacity(4 + self.text.len() + set.len());
        out.extend_from_slice(&u32::try_from(self.text.len()).unwrap_or(u32::MAX).to_be_bytes());
        out.extend_from_slice(self.text.as_bytes());
        out.extend_from_slice(&set);
        out
    }

    /// Reads a log entry.
    ///
    /// # Errors
    ///
    /// `Malformed` naming the field, `TooLarge` over the caps, and the errors of the signature set
    /// reader.
    pub fn from_bytes(bytes: &[u8], limits: &Limits) -> Result<AuditRecord, EscrowError> {
        let (len_bytes, rest) = bytes.split_at_checked(4).ok_or(EscrowError::Malformed("escrow-audit-short"))?;
        let len = usize::try_from(u32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]])).unwrap_or(usize::MAX);
        cap("escrow-audit-text", len, MAX_AUDIT_TEXT)?;
        let (text, set) = rest.split_at_checked(len).ok_or(EscrowError::Malformed("escrow-audit-short"))?;
        let text = String::from_utf8(text.to_vec()).map_err(|_| EscrowError::Malformed("escrow-audit-text"))?;
        let signature = SigSet::from_bytes(set, limits)?;
        Ok(AuditRecord { text, signature })
    }
}

/// Why the log refused a record. The code is stable and goes into the error of the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SinkError(pub &'static str);

/// The log the agent writes to. The real one is the transparency log (`azlin-tlog`); the agent has
/// no other way out than this and the officers' channel.
pub trait LogSink {
    /// Takes one record. An error means the record is not in the log.
    ///
    /// # Errors
    ///
    /// A [`SinkError`] with a stable code.
    fn append(&mut self, record: &AuditRecord) -> Result<(), SinkError>;
}

/// A log that keeps the records in memory: the double for tests and for a local run.
#[derive(Debug, Default)]
pub struct MemorySink {
    records: Vec<AuditRecord>,
}

impl MemorySink {
    /// An empty log.
    #[must_use]
    pub fn new() -> MemorySink {
        MemorySink::default()
    }

    /// The records in the order they came.
    #[must_use]
    pub fn records(&self) -> &[AuditRecord] {
        &self.records
    }
}

impl LogSink for MemorySink {
    fn append(&mut self, record: &AuditRecord) -> Result<(), SinkError> {
        self.records.push(record.clone());
        Ok(())
    }
}

#[cfg(test)]
#[path = "audit_test.rs"]
mod audit_test;
