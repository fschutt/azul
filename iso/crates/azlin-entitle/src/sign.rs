//! Signing an entitlement with the payments key (planning/architecture.md 1.2 rule 7 "entitlements: the payments key",
//! 2.4 "Entitlements come in signed", 2.5 "each with its own domain string: `azlin-entitlement-v2`", 5.11; COMMON-W1R
//! R4 "one signing rule"; build unit S13, lane W1-S13a).
//!
//! A signature covers `domain || 0x00 || bytes`; the SIGNER frames it ([`KeySigner::sign`] takes the domain and the
//! message, so the holder of the key can show the domain in its prompt and no caller passes a pre-framed input). The
//! `bytes` are the entitlement's canonical encoding: the [`Canon`] seam. Until lane S5 has the contract's
//! `azlin-entitlement-v2` type and S9e its `sign_entitlement` (check N24, pending), [`ProvisionalCanon`] writes a
//! fixed binary layout of this crate's own, clearly marked, that N24 replaces.
//!
//! WHO MAY SIGN is not decided here: only a key the map key vouches for in the role `Payments` verifies
//! ([`verify_signed`] asks the keycert [`Directory`], N11). The same [`sign`] serves the payments service and AzCtl's
//! `account invite` (the `invite` signup policy signs with the payments key from the Keychain, 2.4).

use azlin_keycert::{
    Directory, Domain, KeyRefusal, KeySigner, Role, SignatureSet, SignerId, Vouched,
};
use azlin_proto::units::{AnyClock, ByteSize, UnixSecs};

use crate::draft::{DraftError, EntitlementDraft};
use crate::ids::{AccountId, Day};

/// The domain of an entitlement's signature (planning/architecture.md 2.5), registered in azlin-contract's `signed.rs`.
///
/// Caller: [`sign`] and [`verify_signed`] in this crate.
pub const ENTITLEMENT_DOMAIN: Domain = Domain::new("azlin-entitlement-v2");

/// The most bytes of a signed entitlement's canonical bytes: the provisional layout is under 1.3 KiB at the bounds of
/// [`Features`](crate::Features) and [`Regions`](crate::Regions).
///
/// Caller: [`sign`] in this crate.
pub const MAX_SIGNED: ByteSize = ByteSize::kib(4);

/// The first byte of [`ProvisionalCanon`]'s layout: its version.
const PROVISIONAL_FORMAT: u8 = 1;

/// Why a draft has no canonical bytes.
///
/// Seam: the error of [`Canon::signing_bytes`]; first caller is S5's `contract4::access::EntitlementV2` at N24.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CanonError {
    /// A list or a name is longer than the form can write.
    #[error("a list or a name is longer than the canonical form can write")]
    TooLong,
}

/// Why a draft was not signed.
///
/// Seam: first caller is S13-INT-3's `hand_over` and AzCtl's `account invite`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The draft may not be signed ([`EntitlementDraft::check`]).
    #[error("the draft cannot be signed: {0}")]
    Draft(#[from] DraftError),
    /// The canonical form failed.
    #[error("the canonical form failed: {0}")]
    Canon(#[from] CanonError),
    /// The canonical bytes are over [`MAX_SIGNED`].
    #[error("the canonical bytes are over the limit")]
    TooLarge,
    /// The key holder made no signature (a declined prompt, an unavailable key store).
    #[error("the key holder made no signature: {0}")]
    Signer(#[from] azlin_keycert::SignError),
}

/// The canonical encoding of an entitlement: the bytes the payments key signs and the registry stores verbatim.
///
/// Seam: implemented by S5's `contract4::access::EntitlementV2` (azlin-creds' canonical CBOR, S9e) at N24; until then
/// [`ProvisionalCanon`] is the implementation, and it is NOT the wire format.
pub trait Canon {
    /// The bytes to sign for `draft`: deterministic, one spelling per draft.
    ///
    /// # Errors
    ///
    /// [`CanonError`] when the draft does not fit the form.
    fn signing_bytes(&self, draft: &EntitlementDraft) -> Result<Vec<u8>, CanonError>;
}

/// A byte writer for [`ProvisionalCanon`]: big-endian numbers, length-prefixed names.
struct Msg(Vec<u8>);

impl Msg {
    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_be_bytes());
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    fn count(&mut self, len: usize) -> Result<(), CanonError> {
        let len = u16::try_from(len).map_err(|_| CanonError::TooLong)?;
        self.u16(len);
        Ok(())
    }

    fn name(&mut self, name: &str) -> Result<(), CanonError> {
        let len = u8::try_from(name.len()).map_err(|_| CanonError::TooLong)?;
        self.u8(len);
        self.raw(name.as_bytes());
        Ok(())
    }
}

/// PROVISIONAL canonical bytes: a fixed binary layout of this crate's own, standing in until S5 has the contract's
/// `azlin-entitlement-v2` and S9e's `sign_entitlement` (N24). It is deterministic and has one spelling per draft, so
/// signing and N10's every-field check hold on it; it is NOT the wire format and nothing outside this crate may parse
/// it (drift row X-DELTA-W1S13A-22).
///
/// Layout, in the order of [`EntitlementDraft::FIELDS`]: format byte `1`; account (16); kind (1); seats (u32);
/// quota (u64); retention (u32); features (u16 count, each u8 length and the name); period (`0`, or `1` and a u32 day);
/// state (1); regions (u16 count, each u16); issued_at (u32); version (u64). Numbers are big-endian. The domain is
/// NOT in the bytes: the signer frames `domain || 0x00 || bytes`.
///
/// Seam: first caller is S13-INT-3 until N24 replaces it with S9e's claim bytes.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProvisionalCanon;

impl Canon for ProvisionalCanon {
    fn signing_bytes(&self, draft: &EntitlementDraft) -> Result<Vec<u8>, CanonError> {
        let mut msg = Msg(Vec::with_capacity(96));
        msg.u8(PROVISIONAL_FORMAT);
        msg.raw(draft.account.as_bytes());
        msg.u8(draft.kind.code());
        msg.u32(draft.seats);
        msg.u64(draft.quota.get());
        msg.u32(draft.retention.get());
        msg.count(draft.features.len())?;
        for name in draft.features.iter() {
            msg.name(name)?;
        }
        match draft.period_until {
            Some(end) => {
                msg.u8(1);
                msg.u32(end.get());
            }
            None => msg.u8(0),
        }
        msg.u8(draft.state.code());
        msg.count(draft.regions_allowed.len())?;
        for region in draft.regions_allowed.iter() {
            msg.u16(region.0);
        }
        msg.u32(draft.issued_at.get());
        msg.u64(draft.version);
        Ok(msg.0)
    }
}

/// An entitlement signed with the payments key: the bytes the registry verifies and stores, who signed, and enough to
/// order and select without parsing them.
///
/// Seam: first caller is [`Outbox::enqueue`](crate::Outbox::enqueue) in this crate; the `accounts` database keeps the
/// latest one per account (S13-INT-3) for [`Outbox::resubmit_since`](crate::Outbox::resubmit_since).
#[derive(Clone, PartialEq, Eq)]
pub struct SignedEntitlement {
    /// The account.
    pub account: AccountId,
    /// The version (the higher wins).
    pub version: u64,
    /// The day it was issued.
    pub issued_at: Day,
    /// The canonical bytes that were signed (without the domain).
    pub bytes: Vec<u8>,
    /// The payments key that signed.
    pub key: SignerId,
    /// The signatures over `domain || 0x00 || bytes`, one of each algorithm of the key.
    pub sig: SignatureSet,
}

impl std::fmt::Debug for SignedEntitlement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the signature and the bytes are not printed: a log line names the entitlement, it does not carry it
        f.debug_struct("SignedEntitlement")
            .field("account", &self.account)
            .field("version", &self.version)
            .field("issued_at", &self.issued_at)
            .field("key", &self.key)
            .field("bytes", &format_args!("<{} bytes>", self.bytes.len()))
            .finish_non_exhaustive()
    }
}

/// Signs `draft` with the payments key: its canonical bytes ([`Canon`]) under the domain [`ENTITLEMENT_DOMAIN`]
/// (the signer frames it, COMMON-W1R R4). Signed twice, a draft has the same bytes and two different signatures
/// (the post-quantum one is randomised): what says that two entitlements are the same one is the bytes.
///
/// # Errors
///
/// [`SignError`]: a draft that may not be signed, bytes that do not fit, or a key holder that made no signature.
///
/// Seam: first caller is S13-INT-3's `hand_over` call and AzCtl's `account invite`.
pub fn sign(
    draft: &EntitlementDraft,
    canon: &dyn Canon,
    signer: &dyn KeySigner,
) -> Result<SignedEntitlement, SignError> {
    draft.check()?;
    let bytes = canon.signing_bytes(draft)?;
    if ByteSize::of_len(bytes.len()) > MAX_SIGNED {
        return Err(SignError::TooLarge);
    }
    let sig = signer.sign(&ENTITLEMENT_DOMAIN, &bytes)?;
    Ok(SignedEntitlement {
        account: draft.account,
        version: draft.version,
        issued_at: draft.issued_at,
        bytes,
        key: signer.key_id(),
        sig,
    })
}

/// Whether `entitlement`'s signature is a payments key's the map key vouches for at `at`: the keycert directory's
/// answer for the role `Payments` and the domain [`ENTITLEMENT_DOMAIN`] (N11). `at` is the VERIFIER's time (the leader's
/// stamp); which time a registry judges the key window at (the leader's stamp or the entitlement's `issued_at`) is
/// S9e's and the coordinator's decision (drift rows X-DELTA-W1S13A-8 and -23).
///
/// # Errors
///
/// [`KeyRefusal`]: no such key in the role, a forked, revoked, expired or not yet valid key, or a bad signature.
///
/// Seam: first caller is the registry's entitlement verifier (S9e/S9i at N24) and the registry double of this
/// crate's tests.
pub fn verify_signed(
    entitlement: &SignedEntitlement,
    directory: &Directory,
    at: UnixSecs<AnyClock>,
) -> Result<Vouched, KeyRefusal> {
    directory.verify(
        Role::Payments,
        &entitlement.key,
        at,
        &ENTITLEMENT_DOMAIN,
        &entitlement.bytes,
        &entitlement.sig,
    )
}
