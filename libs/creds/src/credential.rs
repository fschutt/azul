//! Credential v3: the claims, the certificate of the key that signed them, and the signature
//! (planning/architecture.md section 5.11 "Credential (`azlin-credential-v3`, signed by the metadata
//! group's credential key)"; section 2.4 "Credentials are verifiable on every node").
//!
//! A [`Credential`] keeps the EXACT bytes its signature covers (the payload). A reader that does not know
//! a key of the claims ignores it, a reader that is told by `crit` to understand it refuses, and in both
//! cases the signature is checked over the received bytes (never over a re-encoding of the parsed
//! claims), so an issuer of a newer version can add a field without breaking an older verifier. The
//! verifier reads the claims it returns FROM those bytes, never from a copy.
//!
//! The wire form is a map: key 1 the payload (a byte string: the canonical claims), key 2 the
//! certificate (a map, see `cert.rs`), key 3 the signature set. A credential of a device has about 12.5
//! KB (at most [`crate::DOCUMENT_MAX`]), so it travels once per connection, in the body of `hello`.
//!
//! [`VerifiedCredential`] is a witness: the only way to get one is `verify_credential` (or its two
//! variants), which checked, in order, the clock, the shape, the certificate's window and chain, the
//! credential key's signature set, that the group that certified the key owns the account, and that
//! whoever shows it is its holder. It has no public constructor, no `Clone`, no `Default`, no
//! `From<&str>`.
//!
//! WHO HOLDS IT is a question of its own, because a credential can be copied. The claims name the key of
//! the device or app ([`Holder::Key`]), and `hello` carries that public key with a signature over the
//! connection (`azlin_regbase::HelloProof`). For example: somebody who copied a credential from a log
//! has no signature for his own connection, and a node that passes a client's `hello` on to another node
//! has one for the wrong connection. Both are refused here. [`Shown`] is a required parameter, so no
//! caller can get a [`VerifiedCredential`] and forget the question, and a node needs no row of the
//! registry to answer it.

use core::fmt;

use azlin_cbor::{decode, IntMap, IntMapBuilder};
use azlin_regbase::{
    document_verifier, verify_hello_proof, AccountId, AnchorSet, CredentialNonce, DeviceId,
    Exporter, HardwareKey, HelloFrom, HelloProof, KeyEpoch, LeaderTime, MemberId, MetaGroupId,
    Place, PolicyEpoch, ProofError, SignatureSet, SignerId,
};
use azlin_seams::SignatureVerifier;

use crate::canon::{
    build, bytes_of, finish_closed, preimage_of, read_set, write, Canonical, OUTER_LIMITS,
};
use crate::cert::{verify_cert, Certificate};
use crate::claims::{CredentialClaims, Holder, SsoClaim};
use crate::error::{CanonicalError, CredError, WireError};
use crate::groups::{check_placement, AccountGroups};
use crate::scopes::Scopes;
use crate::verify::{check_times, VerifierNow, VerifyRules};

/// The wire keys of a credential.
const K_CLAIMS: u64 = 1;
const K_CERT: u64 = 2;
const K_SIG: u64 = 3;

/// A credential as it travels: claims, the certificate of the credential key, the signature.
///
/// The claims it shows are UNVERIFIED: a `Credential` is what was received or issued, and only
/// [`verify_credential`] turns it into a [`VerifiedCredential`].
///
/// Implements planning/architecture.md section 5.11.
///
/// Caller: `CredentialIssuer::issue` (S9i's `finish_refresh` puts its bytes in the refresh answer),
/// `Credential::decode` (the nodes' connection handler, S6), S9h (opaque).
#[derive(Clone, PartialEq, Eq)]
pub struct Credential {
    claims: CredentialClaims,
    cert: Certificate,
    sig: SignatureSet,
    payload: Vec<u8>,
}

impl Credential {
    /// The credential of these claims, this certificate and this signature. The payload is the
    /// canonical bytes of `claims`; whether `sig` covers them is the verifier's question (the tests make
    /// credentials with a wrong signature through this).
    ///
    /// Caller: the tests; a holder that signs elsewhere (S9f) and hands back the signature.
    pub fn from_parts(
        claims: CredentialClaims,
        cert: Certificate,
        sig: SignatureSet,
    ) -> Result<Credential, CanonicalError> {
        let payload = claims.canonical_bytes()?;
        Ok(Credential {
            claims,
            cert,
            sig,
            payload,
        })
    }

    /// A credential whose payload is already the signed bytes of `claims` (the issuer's).
    pub(crate) fn assemble(
        claims: CredentialClaims,
        cert: Certificate,
        sig: SignatureSet,
        payload: Vec<u8>,
    ) -> Credential {
        Credential {
            claims,
            cert,
            sig,
            payload,
        }
    }

    /// The claims, UNVERIFIED.
    pub fn claims(&self) -> &CredentialClaims {
        &self.claims
    }

    /// The certificate of the credential key.
    pub fn certificate(&self) -> &Certificate {
        &self.cert
    }

    /// The credential key's signature set.
    pub fn signature(&self) -> &SignatureSet {
        &self.sig
    }

    /// The bytes the signature covers (the canonical claims).
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// The canonical bytes of the whole credential: the payload as it was signed, the certificate, the
    /// signature. A credential read with `decode` encodes back to the bytes it was read from.
    ///
    /// Caller: S9i (`finish_refresh` puts them in `RefreshAnswerWire::credential`), the tests.
    pub fn encode(&self) -> Result<Vec<u8>, CanonicalError> {
        let value = build(
            IntMapBuilder::new()
                .put(K_CLAIMS, bytes_of(&self.payload))
                .put(K_CERT, self.cert.to_value()?)
                .put(K_SIG, bytes_of(self.sig.as_bytes())),
        )?;
        write(&value, &OUTER_LIMITS)
    }

    /// The credential of canonical bytes, STRICTLY: the codec's checks, a certificate of exactly its
    /// keys, a complete signature set, claims that parse (an unknown scope kind is `UnknownScope`). A
    /// key of the wrapper or of the claims that nobody knows is refused.
    ///
    /// Caller: the nodes' connection handler (S6), S9g's tests, `verify_credential_bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Credential, WireError> {
        let value = decode(bytes, &OUTER_LIMITS)?;
        let mut map = IntMap::new(&value)?;
        let payload = map.req_bytes(K_CLAIMS)?;
        let cert = Certificate::from_value(map.req_value(K_CERT)?)?;
        let sig = read_set(&mut map, K_SIG)?;
        finish_closed(map)?;
        let claims = CredentialClaims::decode_payload(payload)?;
        Ok(Credential {
            claims,
            cert,
            sig,
            payload: payload.to_vec(),
        })
    }
}

/// Prints the claims (ids as four bytes), the certificate (no signature) and the payload's length: never
/// a signature byte.
impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("claims", &self.claims)
            .field("cert", &self.cert)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}

/// A credential that `verify_credential` accepted: its claims, read from the signed bytes, and the
/// metadata group whose identity key certified the credential key.
///
/// A witness. It has no public constructor: the only way to hold one is a successful verification.
/// It has no `Clone`, `Default`, `Deserialize` or `From<&str>` either; pass it by reference.
///
/// ```compile_fail,E0599
/// // no `Clone`: a verified value is not copied around
/// fn copy(v: azlin_creds::VerifiedCredential) {
///     let _ = v.clone();
/// }
/// ```
///
/// ```compile_fail,E0599
/// // no `Default`: there is no verified credential of nothing
/// let _ = azlin_creds::VerifiedCredential::default();
/// ```
///
/// ```compile_fail,E0624
/// // no public constructor: the constructor is private to the crate
/// let _ = azlin_creds::VerifiedCredential::new(todo!(), todo!(), todo!());
/// ```
///
/// ```compile_fail,E0277
/// // no `From<&str>`: a verified credential is not made from text
/// let _: azlin_creds::VerifiedCredential = "a credential".into();
/// ```
///
/// The control compiles: a verified credential is read by reference.
///
/// ```
/// fn read(v: &azlin_creds::VerifiedCredential) -> azlin_regbase::AccountId {
///     v.account()
/// }
/// ```
///
/// Implements planning/architecture.md section 2.4 ("each node also checks each connection"), 5.11.
///
/// Caller: S9g (`check_connection` takes `&VerifiedCredential`), the nodes' verb handlers (S6).
pub struct VerifiedCredential {
    claims: CredentialClaims,
    group: MetaGroupId,
    signer: SignerId,
}

impl VerifiedCredential {
    /// Made only by a verification.
    pub(crate) fn new(
        claims: CredentialClaims,
        group: MetaGroupId,
        signer: SignerId,
    ) -> VerifiedCredential {
        VerifiedCredential {
            claims,
            group,
            signer,
        }
    }

    /// The account.
    pub fn account(&self) -> AccountId {
        self.claims.account
    }

    /// The member.
    pub fn member(&self) -> MemberId {
        self.claims.member
    }

    /// The device; `None` for an app principal, a link or a request.
    pub fn device(&self) -> Option<DeviceId> {
        self.claims.device
    }

    /// The policy epoch the credential was issued under (S9g refuses an older one).
    pub fn policy_epoch(&self) -> PolicyEpoch {
        self.claims.policy_epoch
    }

    /// The scopes, untouched: `None` for a device credential (the registry and the grants decide).
    pub fn scopes(&self) -> Option<&Scopes> {
        self.claims.scopes.as_ref()
    }

    /// When the credential was issued.
    pub fn issued_at(&self) -> LeaderTime {
        self.claims.issued_at
    }

    /// The first second it is no longer valid.
    pub fn expires_at(&self) -> LeaderTime {
        self.claims.expires_at
    }

    /// The epoch of the credential key that signed it (S9g refuses a revoked epoch).
    pub fn key_epoch(&self) -> KeyEpoch {
        self.claims.key_epoch
    }

    /// The key that signed it. An identity key of the group vouches for this key, and that alone does not make
    /// it the key that the group uses: a server that was taken out remembers the identity key, and vouches with
    /// it for a key that nobody else knows. The registry has the group's own key for each number.
    ///
    /// Caller: the connection handler, for `azlin_registry::keys::credential_key_standing`.
    pub fn signer(&self) -> SignerId {
        self.signer
    }

    /// The number of this credential. The row of a device knows it when the answer with it was lost.
    pub fn nonce(&self) -> CredentialNonce {
        self.claims.nonce
    }

    /// The single sign-on fact.
    pub fn sso(&self) -> Option<&SsoClaim> {
        self.claims.sso.as_ref()
    }

    /// Who may use the credential; the signature of a named key over the connection was checked.
    pub fn holder(&self) -> Holder {
        self.claims.holder
    }

    /// The hardware key the credential names; its signature over the connection was checked.
    pub fn hardware(&self) -> Option<&HardwareKey> {
        self.claims.hardware.as_ref()
    }

    /// The newest entry of the team log when the credential was given out. A server whose copy of the log
    /// ends before it, or has another history, does not decide with that copy: it says that it is behind.
    ///
    /// Caller: the connection handler, before it asks the registry for the rights.
    pub fn place(&self) -> Place {
        self.claims.place
    }

    /// The metadata group whose identity key certified the credential key, and, because
    /// `verify_credential` checked it against the verifier's `AccountGroups`, the group the account
    /// lives on (drift row X-DELTA-W1S9E-3: a voter of another group is `GroupMismatch`).
    pub fn group(&self) -> MetaGroupId {
        self.group
    }

    /// All the claims.
    pub fn claims(&self) -> &CredentialClaims {
        &self.claims
    }
}

impl fmt::Debug for VerifiedCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedCredential")
            .field("claims", &self.claims)
            .field("group", &self.group)
            .field("signer", &self.signer)
            .finish()
    }
}

/// What came with a credential on this connection: the connection's exporter, and the proof in the body
/// of `hello`, if there was one.
///
/// Caller: the connection handler, for `verify_credential`.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    /// The exporter of the connection the credential came on.
    pub exporter: &'a Exporter,
    /// The holder's proof; `None` when `hello` carried none (a link).
    pub proof: Option<&'a HelloProof>,
}

/// The rule of the holder: a credential that names a key is refused without a good signature of that key
/// (and of the hardware key, when it names one) over THIS connection, and a proof for a credential that
/// names no key is refused too.
fn check_holder(claims: &CredentialClaims, shown: &Shown<'_>) -> Result<(), CredError> {
    if azlin_seams::mutant!("creds_holder_unchecked") {
        return Ok(());
    }
    let (named, proof) = match (claims.holder, shown.proof) {
        (Holder::WhoeverHasIt, None) => return Ok(()),
        (Holder::WhoeverHasIt, Some(_)) => return Err(CredError::Proof(ProofError::NotNamed)),
        (Holder::Key(_), None) => return Err(CredError::Proof(ProofError::Missing)),
        (Holder::Key(named), Some(proof)) => (named, proof),
    };
    let recovering = claims.scopes.as_ref().is_some_and(Scopes::names_recovery);
    let from = match claims.device {
        Some(device) => HelloFrom::Device(device),
        None if recovering => HelloFrom::Recovery(claims.member),
        None => HelloFrom::App(claims.member),
    };
    verify_hello_proof(
        &from,
        &claims.account,
        shown.exporter,
        &named,
        claims.hardware.as_ref(),
        proof,
    )
    .map_err(CredError::Proof)
}

/// Does NOT consult revocations: this verifies a signature chain, a lifetime and the placement of the
/// account, nothing about the registry's revocation rows. A credential whose nonce, device,
/// member or key epoch is revoked still verifies here; S9g's `check_connection` refuses it against the
/// registry.
///
/// What it checks, in this order, and the first failure is the answer: the node's clock is trusted
/// (`ClockUntrusted`); the signed bytes parse and the claims are well shaped, `expires_at` after
/// `issued_at`, at most `max_credential_lifetime`, a credential of no device carries scopes,
/// a device and an app name their key and nobody else does (`Malformed`,
/// `LifetimeTooLong`, `UnknownScope`); the certificate's window
/// is sane (`CertMalformed`); the credential's `key_epoch` is the certificate's (`CertMismatch`); the certificate's signer is an identity
/// key of its group in the anchors (`UnknownIdentity`); the identity key's signature set over the
/// certificate (`BadCert`) and the credential key's over the claims (`BadSignature`) verify (two sets in
/// all); then the times: not before `issued_at - skew` (`NotYetValid`) and before `expires_at` (`Expired`); the certificate's
/// window covers `issued_at` and the node's now (`CertWindow`); the window of the identity key covers the certificate's
/// `not_before` and the node's now (`IdentityWindow`); then the placement: `groups` knows the credential's account
/// (`UnknownAccount`) and names the group whose identity key certified the credential key
/// (`GroupMismatch`, an ALARM: a voter of another group is vouching for an account that is not its own);
/// and last the holder: when the claims name a key, `shown` has a proof made with it over this
/// connection, and with the hardware key too when they name one (`Proof`).
///
/// **The signatures come before the times.** "Expired" sends an app to ask for a new credential and to try again. For a made-up
/// credential that is the wrong word: nobody ever gave it out, and the log of the server should say so.
///
/// `groups` is REQUIRED (drift row X-DELTA-W1S9E-3, decision D-W1S9E3): there is no verification
/// without a placement, and no implementation of [`AccountGroups`] answers for every account. The
/// placement runs after the signatures so that a forgery cannot raise the alarm.
///
/// An empty anchor set refuses everything (`UnknownIdentity`): never "no check".
///
/// Implements planning/architecture.md section 2.4 ("Credentials are verifiable on every node";
/// "Accounts map to a metadata group") and section 5.11.
///
/// Caller: the nodes' connection handler (S6) through S9g's `check_connection`, with the registry's
/// placement as `groups`; S9i; the tests.
pub fn verify_credential(
    c: &Credential,
    shown: &Shown<'_>,
    anchors: &AnchorSet,
    groups: &dyn AccountGroups,
    now: VerifierNow,
    rules: &VerifyRules,
) -> Result<VerifiedCredential, CredError> {
    verify_credential_with(&document_verifier(), c, shown, anchors, groups, now, rules)
}

/// `verify_credential` over a signature verifier of the caller's: the seam of the cost test (a counting
/// verifier shows that one credential costs two verifications) and of a different strict scheme. Never
/// pass `FakeScheme` in production: anybody can forge it.
///
/// Seam: the test S9E-22; production uses [`verify_credential`].
pub fn verify_credential_with(
    verifier: &dyn SignatureVerifier,
    c: &Credential,
    shown: &Shown<'_>,
    anchors: &AnchorSet,
    groups: &dyn AccountGroups,
    now: VerifierNow,
    rules: &VerifyRules,
) -> Result<VerifiedCredential, CredError> {
    let (claims, certified) = verify_chain_with(verifier, c, anchors, now, rules)?;
    check_placement(groups, &claims.account, certified)?;
    check_holder(&claims, shown)?;
    let signer = c.cert.cred_pub.id();
    Ok(VerifiedCredential::new(claims, certified, signer))
}

/// Everything `verify_credential` checks but the placement of the account and the holder: the clock, the
/// shape, the chain and both signature sets. The claims it returns are read from the signed bytes, with
/// the group whose identity key certified the credential key. Crate-internal: a value that has not passed the placement
/// is no [`VerifiedCredential`]; the issuers' probe tests a key, not an account, and uses this.
pub(crate) fn verify_chain_with(
    verifier: &dyn SignatureVerifier,
    c: &Credential,
    anchors: &AnchorSet,
    now: VerifierNow,
    rules: &VerifyRules,
) -> Result<(CredentialClaims, MetaGroupId), CredError> {
    let now = now.decide()?;
    // The verified claims are the signed bytes' own, never the copy the value carries.
    let claims = CredentialClaims::decode_payload(&c.payload)?;
    claims.check_shape(rules)?;
    let cert = &c.cert;
    if !cert.shape_ok() {
        return Err(CredError::CertMalformed);
    }
    if claims.key_epoch != cert.epoch && !azlin_seams::mutant!("creds_epoch_binding_skipped") {
        return Err(CredError::CertMismatch);
    }
    let identity = cert.identity_key(anchors)?;
    cert.check_signature(verifier, identity)?;
    check_claims_signature(verifier, c)?;
    // Only now the times count: before the signatures were right, anybody could have written them.
    check_times(claims.issued_at, claims.expires_at, now, rules.skew)?;
    if !cert.window_covers(claims.issued_at, now) {
        return Err(CredError::CertWindow);
    }
    cert.check_identity_window(anchors, Some(now))?;
    Ok((claims, cert.group))
}

/// Whether the key in the certificate has signed the claims, as they came.
fn check_claims_signature(
    verifier: &dyn SignatureVerifier,
    c: &Credential,
) -> Result<(), CredError> {
    let preimage = preimage_of::<CredentialClaims>(&c.payload);
    let signed = c.cert.cred_pub.check(verifier, &preimage, &c.sig);
    signed.map_err(|_| CredError::BadSignature)
}

/// Whether a metadata group has given out this credential: the question of a DEVICE that has asked for one and
/// wants to keep it. For example, a server that somebody has taken over makes up a credential from the year
/// 2100. The device would take every good one for an older one from then on.
///
/// The device has no clock that it can trust, so nothing here asks for the time. An identity key of the
/// anchors vouches for the certificate ([`verify_cert`]), the certificate is the one of the key that the claims
/// name (`CertMismatch`), they were issued in its time (`CertWindow`), and that key has signed them
/// (`BadSignature`).
///
/// It says nothing about whoever shows the credential, and whether it is good now: that is
/// [`verify_credential`], and only that makes a [`VerifiedCredential`]. It does not know either whether the map
/// still lets the key sign, because the anchors do not say it.
///
/// Implements planning/architecture.md section 2.4 ("refresh").
///
/// Caller: the client (`Issuers` of azlin-session), before a device writes down the answer to its question.
pub fn verify_given_out(c: &Credential, anchors: &AnchorSet) -> Result<(), CredError> {
    let claims = CredentialClaims::decode_payload(&c.payload)?;
    verify_cert(&c.cert, anchors)?;
    if claims.key_epoch != c.cert.epoch {
        return Err(CredError::CertMismatch);
    }
    if !c.cert.covers_issue(claims.issued_at) {
        return Err(CredError::CertWindow);
    }
    check_claims_signature(&document_verifier(), c)
}

/// Reads a credential from its bytes and verifies it: `ClockUntrusted` first (an untrusted clock refuses
/// even bytes that do not parse), then the refusals of `Credential::decode` as `Malformed` (an unknown
/// scope kind as `UnknownScope`), then `verify_credential` (with its placement check).
///
/// Caller: the nodes' connection handler (S6): the bytes of a request's credential in one call.
pub fn verify_credential_bytes(
    bytes: &[u8],
    shown: &Shown<'_>,
    anchors: &AnchorSet,
    groups: &dyn AccountGroups,
    now: VerifierNow,
    rules: &VerifyRules,
) -> Result<VerifiedCredential, CredError> {
    now.decide()?;
    let credential = Credential::decode(bytes)?;
    verify_credential(&credential, shown, anchors, groups, now, rules)
}
