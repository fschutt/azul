//! The space-chain entry as it arrives, and the witness that its signatures hold (planning/architecture.md
//! section 5.9 "Space chains": every entry is signed by a device whose member may sign it; section 2.5
//! "Signed structures, each with its own domain string"; build unit S16, lane W1-S16b).
//!
//! [`EntryText`] is what the device signs, and [`SpaceEntry`] is that with everything that lies beside it: the
//! signatures, the passkeys and the hash. The bytes under a signature are not kept: [`verify_entry`] writes
//! them from the text. So an entry cannot say "Bob is a viewer" while its signature is over "Bob is a
//! manager".
//!
//! [`SpaceProposal`] is a witness: its fields are private, it has no `Clone`, `Default` or `From`, and
//! the only function that makes one is [`verify_entry`]. `admit` takes a `SpaceProposal`, never a
//! `SpaceEntry`, so an entry whose signatures were not checked cannot be admitted.
//!
//! ```compile_fail,E0451
//! // A proposal cannot be built by hand: its fields are private.
//! use azlin_spaces::SpaceProposal;
//! let _forged = SpaceProposal { entry: todo!(), cosigners: vec![] };
//! ```

use azlin_chain::ChainRefusal;
use azlin_keys::{DirectoryError, StrongKey};
use azlin_regbase::{PasskeyProof, Place};
use azlin_seams::{
    hash48, max_sig_len, mutant, signing_input, ChainSeq, DeviceDirectory, DeviceId, Domain,
    Hash48, RestoreEpoch, SignatureVerifier, SignerKey, SpaceId, Stamp, VerifyAt,
};

use crate::admit::SpaceRefusal;
use crate::codec::{read_entry, write_entry, EntryFault};
use crate::ops::SpaceOp;

/// The signature domain of an entry of a member list. The bytes under every signature of an entry are
/// `signing_input(SPACE_CHAIN_DOMAIN, the text of the entry)`.
///
/// Version 2: every entry says how far its author had read the log of the team. An entry of version 1 did
/// not, so no signature of the one counts for the other.
///
/// Implements planning/architecture.md section 2.5 (signed structures, each with its own domain string)
/// and COMMON-W1R R4 (one signing rule).
///
/// Caller: `EntryText::preimage`, the tests.
pub const SPACE_CHAIN_DOMAIN: Domain = Domain::new("azlin-space-chain-v2");

/// The hash domain of [`entry_hash`] (a domain string of a hash, never a signature domain; drift row
/// X-DELTA-W1S16B-13).
///
/// Implements planning/architecture.md section 5.9 (hash-chained entries).
///
/// Caller: `entry_hash`.
pub const ENTRY_HASH_DOMAIN: &str = "azlin-spaces-entry-v1";

/// The most cosignatures an entry may carry (est.): a quorum of at most `MAX_ADMIN_QUORUM` (8) people,
/// each possibly with a second device.
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `verify_entry`.
pub const COSIGS_MAX: usize = 16;

/// The most passkeys that can say yes to one entry: one for each signature that it can have.
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `verify_entry`.
pub const PASSKEYS_MAX: usize = 16;

/// The hash of an entry: SHA-384 under [`ENTRY_HASH_DOMAIN`] of its preimage. A copy whose `hash` is
/// not this is corrupt and is fetched again from another voter.
///
/// Implements planning/architecture.md section 5.9 ("an entry that fails its hash or signature check is
/// fetched again from another voter").
///
/// Caller: `EntryText::signed`, `SpaceEntry::read`, `verify_entry`; `azlin-space-kit`.
pub fn entry_hash(preimage: &[u8]) -> Hash48 {
    hash48(ENTRY_HASH_DOMAIN, &[preimage])
}

/// A cosignature: a further device's signature over the same preimage (the admin quorum of an override).
///
/// Implements planning/architecture.md section 5.9 (`cosigs`: "further admin signatures for a quorum").
///
/// Caller: `SpaceEntry::cosigs`, `verify_entry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cosig {
    /// The cosigning device.
    pub device: DeviceId,
    /// Its signature over the entry's preimage.
    pub sig: Vec<u8>,
}

/// What a device signs: one entry of a member list, without the signatures.
///
/// Implements planning/architecture.md section 5.9 (the chain fields) and section 6.10 V3 (every entry names
/// its restore epoch). The leader's stamp is not a field: it is stored beside the entry and passed to
/// `admit` (section 2.4).
///
/// Caller: `SpaceEntry::text`, `codec`; the device that makes an entry (CLIENT).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryText {
    /// The space the entry belongs to.
    pub space: SpaceId,
    /// The position the entry claims.
    pub seq: ChainSeq,
    /// The hash of the entry before it; zero for the `space_create`.
    pub prev: Hash48,
    /// The restore epoch the entry was written in.
    pub epoch: RestoreEpoch,
    /// The device that signs.
    pub signer: DeviceId,
    /// How far the author had read the log of the team of the space's account.
    ///
    /// Example: Bob leaves the company with entry 57 of the team log. A grant to Bob whose author had read
    /// up to 56 gives him nothing: the author reads on and sees that Bob is gone.
    pub team: Place,
    /// The op and its arguments.
    pub op: SpaceOp,
}

impl EntryText {
    /// The bytes under every signature of the entry.
    ///
    /// # Errors
    ///
    /// [`EntryFault::TooLong`].
    pub fn preimage(&self) -> Result<Vec<u8>, EntryFault> {
        Ok(signing_input(&SPACE_CHAIN_DOMAIN, &write_entry(self)?))
    }

    /// The entry with this text, the signature `sig` of its device over [`EntryText::preimage`], and what
    /// else belongs to it. Nobody has checked any of it yet.
    ///
    /// # Errors
    ///
    /// [`EntryFault::TooLong`].
    pub fn signed(
        self,
        sig: Vec<u8>,
        cosigs: Vec<Cosig>,
        passkeys: Vec<PasskeyProof>,
    ) -> Result<SpaceEntry, EntryFault> {
        Ok(SpaceEntry {
            hash: entry_hash(&self.preimage()?),
            text: self,
            sig,
            cosigs,
            passkeys,
        })
    }
}

/// One entry of a space chain as it arrives. Every field is plain data: nothing in it has been checked.
///
/// Implements planning/architecture.md section 5.9 (the chain fields `seq`, `prev`, `signer`, `op`,
/// `cosigs`, `sig`).
///
/// Caller: the glue that decodes a wire entry (CHAIN-GLUE), `verify_entry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpaceEntry {
    /// What was signed.
    pub text: EntryText,
    /// The hash of the entry: `entry_hash` of the bytes under the signatures.
    pub hash: Hash48,
    /// The signer's signature.
    pub sig: Vec<u8>,
    /// Further signatures over the same text (the admin quorum).
    pub cosigs: Vec<Cosig>,
    /// The passkeys of those who signed it that say yes to it. Each signs `hash`.
    pub passkeys: Vec<PasskeyProof>,
}

impl SpaceEntry {
    /// The entry whose text has these bytes, with what came beside it.
    ///
    /// # Errors
    ///
    /// [`EntryFault`]: the bytes are no text of an entry.
    pub fn read(
        text: &[u8],
        sig: Vec<u8>,
        cosigs: Vec<Cosig>,
        passkeys: Vec<PasskeyProof>,
    ) -> Result<SpaceEntry, EntryFault> {
        read_entry(text)?.signed(sig, cosigs, passkeys)
    }

    /// Whether this copy is intact: its hash is the hash of its text.
    pub fn is_intact(&self) -> bool {
        self.text
            .preimage()
            .is_ok_and(|preimage| entry_hash(&preimage) == self.hash)
    }
}

/// An entry whose signatures hold: the witness `admit` takes. Only [`verify_entry`] makes one.
///
/// It keeps the entry and which cosignatures verified (a cosignature that does not verify, or that is by
/// a device the directory does not know, is left out and counts for nothing toward a quorum).
///
/// Implements planning/architecture.md section 5.9 ("every entry is signed by a device whose member may
/// sign it") and the brief's `SpaceProposal`.
///
/// Caller: `verify_entry` (makes it), `admit` (takes it by reference), `replay`.
#[derive(Debug)]
pub struct SpaceProposal {
    entry: SpaceEntry,
    cosigners: Vec<DeviceId>,
}

impl SpaceProposal {
    /// The entry.
    pub fn entry(&self) -> &SpaceEntry {
        &self.entry
    }

    /// The devices whose cosignature verified over this entry's preimage, in the order of the entry,
    /// each once.
    pub(crate) fn cosigners(&self) -> &[DeviceId] {
        &self.cosigners
    }
}

/// The refusal of a part that is too big.
fn too_big(what: &'static str) -> SpaceRefusal {
    SpaceRefusal::TooBig(what)
}

/// The size of everything beside the text against its limit.
fn check_shape(e: &SpaceEntry) -> Result<(), SpaceRefusal> {
    // The cap of a signature is the length of the longest signature set of a suite, from the
    // registry: a signature of the strongest suite (4,765 bytes) must fit.
    let sig_cap = max_sig_len();
    if e.sig.len() > sig_cap {
        return Err(too_big("the signature of an entry"));
    }
    if e.cosigs.len() > COSIGS_MAX || e.cosigs.iter().any(|cosig| cosig.sig.len() > sig_cap) {
        return Err(too_big("the cosignatures of an entry"));
    }
    if e.passkeys.len() > PASSKEYS_MAX {
        return Err(too_big("the list of passkeys of an entry"));
    }
    Ok(())
}

/// Why a device's key cannot be used for a signature.
fn key_refusal(why: DirectoryError) -> SpaceRefusal {
    match why {
        DirectoryError::Unknown => SpaceRefusal::SignerUnknown,
        DirectoryError::NotYetActive | DirectoryError::Revoked => SpaceRefusal::SignerNotActive,
        DirectoryError::Unavailable => SpaceRefusal::KeyUnavailable,
    }
}

/// The key a device signs with at `at`: its signing bundle of suite 3. An entry holds only with both
/// signatures of that suite, so a device that has an Ed25519 key alone signs none.
///
/// Example: somebody has the Ed25519 key of a laptop and not its ML-DSA-87 key. The set that he makes
/// lacks one signature, and the bare signature of 64 bytes is no set.
///
/// Implements planning/architecture.md section 5.9 (every entry is signed by a device, with the
/// strongest suite its key has).
///
/// Caller: `verify_entry`.
fn signer_key(
    keys: &dyn DeviceDirectory,
    device: &DeviceId,
    at: Stamp,
) -> Result<SignerKey, SpaceRefusal> {
    let answer = keys.strong_key(device, VerifyAt::Time(at));
    match answer.map_err(key_refusal)? {
        StrongKey::Bundle(bundle) => Ok(SignerKey::strong(bundle)),
        StrongKey::OnlyClassic if mutant!("spaces_classic_key_taken") => {
            let key = keys.verify_key(device, VerifyAt::Time(at));
            key.map(|key| SignerKey::ed25519(*key.as_bytes()))
                .map_err(key_refusal)
        }
        StrongKey::OnlyClassic => Err(SpaceRefusal::OnlyClassicKey),
    }
}

/// Checks the signatures of an entry and makes the `SpaceProposal` that `admit` takes. `keys` is the
/// device directory (the key valid for a device at the stamp `at`), `v` the signature seam
/// (`azlin_seams::MixedVerifier` in production; the tests have one of their own that signs with a hash).
///
/// The order of the checks: the size of every part, the integrity of the copy (a copy that is not intact
/// is `Chain(Corrupt)`: fetch it again), the signer's key (unknown, not active, unreadable, or one of the
/// old kind are four different refusals), the signer's signature (`BadSignature`), then each cosignature (the
/// ones that hold are kept, the others dropped).
///
/// Implements planning/architecture.md section 5.9 (`sig`, `cosigs`; "an entry that fails its hash or
/// signature check is fetched again from another voter") and section 2.5 (the domain).
///
/// Caller: the node's apply path and the device's chain check (through SPACES-APPLY and CHAIN-GLUE),
/// `replay`'s callers, the tests.
pub fn verify_entry(
    e: &SpaceEntry,
    keys: &dyn DeviceDirectory,
    v: &dyn SignatureVerifier,
    at: Stamp,
) -> Result<SpaceProposal, SpaceRefusal> {
    let preimage = e.text.preimage();
    let preimage = preimage.map_err(|_too_long| too_big("the text of an entry"))?;
    verify_entry_in_another_form(e, &preimage, keys, v, at)
}

/// Like [`verify_entry`], for a list that does not write its entries in the codec of this crate. The caller
/// has read `e` from the text in `preimage` himself, and answers for that.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `verify_entry`; `azlin-space-kit`, whose lists lie in a storage without servers of ours and have a
/// text of their own.
pub fn verify_entry_in_another_form(
    e: &SpaceEntry,
    preimage: &[u8],
    keys: &dyn DeviceDirectory,
    v: &dyn SignatureVerifier,
    at: Stamp,
) -> Result<SpaceProposal, SpaceRefusal> {
    check_shape(e)?;
    if entry_hash(preimage) != e.hash && !mutant!("spaces_hash_unchecked") {
        return Err(SpaceRefusal::Chain(ChainRefusal::Corrupt));
    }
    let key = signer_key(keys, &e.text.signer, at)?;
    let signed = key.verify(v, preimage, &e.sig).is_ok();
    if !signed && !mutant!("spaces_signature_unchecked") {
        return Err(SpaceRefusal::BadSignature);
    }
    let mut cosigners: Vec<DeviceId> = Vec::new();
    for cosig in &e.cosigs {
        if cosigners.contains(&cosig.device) {
            continue;
        }
        let Ok(cosigner_key) = signer_key(keys, &cosig.device, at) else {
            continue;
        };
        let holds = mutant!("spaces_cosig_unchecked")
            || cosigner_key.verify(v, preimage, &cosig.sig).is_ok();
        if holds {
            cosigners.push(cosig.device);
        }
    }
    Ok(SpaceProposal {
        entry: e.clone(),
        cosigners,
    })
}
