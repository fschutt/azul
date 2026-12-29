//! The proof that somebody holds a key of the metadata group, and that the key can sign (planning/
//! architecture.md section 1.4 rule 9: "New credentials are tested before they are used"; section 2.4
//! "The voters hold the identity key and the credential key").
//!
//! Before a new key is put to use, its holder signs a [`KeyProbe`]: the group, the number of the key and
//! the id of the key itself. The signature set goes into the command that says "the probe succeeded", and
//! every voter checks it while applying the command. So the group does not take the leader's word that a
//! key works. Two examples of what fails here:
//!
//! - the sealed copy the leader opened holds another key than the certificate names: the signature does
//!   not verify under the certified key;
//! - somebody proposes a new identity key that the map names, without holding its private half: there is
//!   no signature to give.
//!
//! The probe is never sent alone: both sides build the bytes from what they know, and only the signature
//! set travels.

use azlin_cbor::IntMapBuilder;
use azlin_keys::Entropy;
use azlin_regbase::{
    document_verifier, Domain, KeyEpoch, MetaGroupId, SignatureSet, SignerId, SignerPublic,
};

use crate::canon::{
    build, bytes_of, preimage_of, uint_of, write, Canonical, KEY_PROBE_V1, PAYLOAD_LIMITS,
};
use crate::error::{CanonicalError, ProbeFailure};
use crate::order::{SignFor, SignOrder};
use crate::signer::{sign_checked, SignFailure, Signer};

/// The wire keys of a probe.
const K_KEY_OF: u64 = 1;
const K_GROUP: u64 = 2;
const K_EPOCH: u64 = 3;
const K_KEY: u64 = 4;

/// Which key of the group a probe is about.
///
/// Caller: `KeyProbe`; `SignFor::Probe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbedKey {
    /// The identity key, which certifies the credential keys.
    Identity,
    /// The credential key, which signs credentials and assertions.
    Credential,
}

impl ProbedKey {
    /// The number of the kind in the signed bytes.
    const fn number(self) -> u64 {
        match self {
            ProbedKey::Identity => 0,
            ProbedKey::Credential => 1,
        }
    }
}

/// What the holder of a new key signs with it: which key of which group it is, its number, and its id.
///
/// Implements planning/architecture.md section 1.4 rule 9.
///
/// Caller: `sign_probe`, `verify_probe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyProbe {
    /// Which key of the group.
    pub of: ProbedKey,
    /// The metadata group.
    pub group: MetaGroupId,
    /// The number of the key.
    pub epoch: KeyEpoch,
    /// The id of the key that is probed, which is the key that signs.
    pub key: SignerId,
}

impl Canonical for KeyProbe {
    const DOMAIN: Domain = KEY_PROBE_V1;

    fn canonical_bytes(&self) -> Result<Vec<u8>, CanonicalError> {
        let body = IntMapBuilder::new()
            .put(K_KEY_OF, uint_of(self.of.number()))
            .put(K_GROUP, uint_of(u64::from(self.group.get())))
            .put(K_EPOCH, uint_of(u64::from(self.epoch.get())))
            .put(K_KEY, bytes_of(self.key.as_bytes()));
        write(&build(body)?, &PAYLOAD_LIMITS)
    }

    fn signs(&self) -> SignFor {
        SignFor::Probe {
            of: self.of,
            group: self.group,
            epoch: self.epoch,
        }
    }
}

/// The signature set of `signer` over the probe of its own key. It is checked against the signer's public
/// key before it is returned.
///
/// # Errors
///
/// [`ProbeFailure::Sign`] when the holder gave no signature, [`ProbeFailure::SignerFault`] when what it
/// gave does not verify, [`ProbeFailure::Encode`] when the probe has no canonical bytes.
///
/// Caller: azlin-registry's `keys` (the leader, before it says that a probe succeeded).
pub fn sign_probe(
    signer: &dyn Signer,
    of: ProbedKey,
    group: MetaGroupId,
    epoch: KeyEpoch,
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, ProbeFailure> {
    let probe = KeyProbe {
        of,
        group,
        epoch,
        key: signer.public().id(),
    };
    let order = SignOrder::of(&probe).map_err(ProbeFailure::Encode)?;
    sign_checked(signer, &order, ent).map_err(|failure| match failure {
        SignFailure::Sign(error) => ProbeFailure::Sign(error),
        SignFailure::Fault => ProbeFailure::SignerFault,
    })
}

/// Whether `sig` is the probe of `public` for this kind, this group and this number, with every signature
/// the suite asks for.
///
/// # Errors
///
/// [`ProbeFailure::SignerFault`] when it is not: a signature of another key, a probe of another kind,
/// group or number, one signature of two that does not verify.
///
/// Caller: azlin-registry's `keys` (every voter, while it applies the command).
pub fn verify_probe(
    public: &SignerPublic,
    of: ProbedKey,
    group: MetaGroupId,
    epoch: KeyEpoch,
    sig: &SignatureSet,
) -> Result<(), ProbeFailure> {
    let probe = KeyProbe {
        of,
        group,
        epoch,
        key: public.id(),
    };
    let body = probe.canonical_bytes().map_err(ProbeFailure::Encode)?;
    public
        .check(&document_verifier(), &preimage_of::<KeyProbe>(&body), sig)
        .map_err(|_| ProbeFailure::SignerFault)
}
