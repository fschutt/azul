//! What a voter does with the secret keys (planning/architecture.md section 2.4 "both sealed to each voter
//! through the Raft log", section 2.19 "Plaintext only in memory ... On disk only sealed"; build unit S9,
//! lane W1-S9f).
//!
//! This is the only file of the registry in which a secret key appears, and it appears as a
//! [`DocumentKey`], which prints nothing and is wiped when it drops. The bytes of a key are seen by the
//! [`KeyHolder`] alone: the program that holds the node's own key and nothing else (NODEKEYS). The registry
//! asks it to open this voter's copy and to seal a key to a voter.
//!
//! A sealed copy is bound to its [`SealLabel`]: which group, which kind of key, which number, which voter. A
//! copy of key 5 that is shown as key 6 does not open.
//!
//! Before a key is opened ([`open_live`]): this voter has pins, the registry's anchors are not older than the
//! newest map it has seen, it is a voter, the key is the active one and its number is not below the pin. After
//! it was opened, its public half is compared with the row. Each of these is its own [`KeyError`], and none of
//! them ends in "no key, then without".
//!
//! The rest of the file are the leader's acts, each of which gives a command to propose:
//! [`identity_command`], [`make_credential_key`], [`try_waiting_key`], [`reseal_command`].

use azlin_creds::{
    certify, sign_probe, CertError, Certificate, ProbeFailure, ProbedKey, SeedSigner, Signer,
};
use azlin_keys::Entropy;
use azlin_regbase::{
    AnchorSet, DocumentKey, KeyEpoch, KeyFault, LeaderTime, MetaGroupId, SealedBlob, VoterId,
};

use super::cmd::KeyCmd;
use super::custody::{stored_cert, KeyRows, Seals};
use super::pins::{EpochPin, KeyPins, PinFault, Pinned};
use super::probe::run_probe;
use super::rotation::StagePlan;
use crate::canon::{Canon, Writer};
use crate::error::StoreError;
use crate::rows::{KeyEpochRow, KeyFailure, KeyKind, VoterSet};
use crate::store::RegistryRead;

/// The first bytes of every seal label, so that a sealed copy of a group key opens as nothing else.
const SEAL_LABEL: &[u8] = b"azlin-group-key-seal-v1\0";

/// What a sealed copy is: the key it holds, and the voter it is for.
///
/// Caller: every call of a [`KeyHolder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealLabel {
    /// The metadata group.
    pub group: MetaGroupId,
    /// The kind of key.
    pub kind: KeyKind,
    /// The number of the key.
    pub epoch: KeyEpoch,
    /// The voter that can open the copy.
    pub voter: VoterId,
}

impl SealLabel {
    /// The bytes that go into the seal as its context: 24 bytes of name, then group, kind, number and voter.
    ///
    /// Caller: the implementations of [`KeyHolder`] (the `ctx` of azlin-crypto's `seal_to` and `open`).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(SEAL_LABEL);
        self.group.put(&mut w);
        self.kind.put(&mut w);
        self.epoch.put(&mut w);
        self.voter.put(&mut w);
        w.into_bytes()
    }
}

/// Why the holder did not open or seal.
///
/// Caller: [`KeyHolder`]; [`KeyError::Holder`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum HolderError {
    /// The copy is sealed to somebody else.
    #[error("the sealed copy is not for this voter")]
    NotForMe,
    /// The copy does not open: it is damaged, or its label is another one.
    #[error("the sealed copy does not open")]
    Broken,
    /// The newest signed map does not name this server as a member that may vote, so no key is sealed to it.
    #[error("the newest signed map does not name the server as one that may vote")]
    UnknownVoter,
    /// The holder does not answer.
    #[error("the holder of the node's key does not answer")]
    Unavailable,
    /// What was in the copy is no key, or no random bytes were to be had.
    #[error("{0}")]
    Key(#[from] KeyFault),
}

/// The seam of the program that holds this node's own key.
///
/// An implementation keeps three rules.
///
/// - It seals only to a server that `ClusterMap::eligible()` gives for the NEWEST signed map it has seen. Any
///   other is [`HolderError::UnknownVoter`]. It does not compare with the list `meta_eligible` itself: an empty
///   list means that every member may vote, and that is the usual case. The registry's list of voters does not
///   decide this either: it goes back with the database. An example: server 3 was removed, the database is
///   restored from last week's copy, and its list has server 3 again. The map still has a row of server 3 with
///   its key, so "the map has a key of it" is not enough.
/// - The key it seals to is the server's in that map. It never comes from the caller or from a database.
/// - [`SealLabel::to_bytes`] is bound into every seal.
///
/// Implements planning/architecture.md section 2.4 and section 2.19.
///
/// Seam: implemented by NODEKEYS over azlin-crypto's seal of suite 3; the tests use a double.
pub trait KeyHolder {
    /// This voter.
    fn me(&self) -> VoterId;

    /// Opens this voter's copy.
    ///
    /// # Errors
    ///
    /// [`HolderError`]. A copy that does not open is never an empty key.
    fn open_own(&self, label: &SealLabel, blob: &SealedBlob) -> Result<DocumentKey, HolderError>;

    /// Seals a key to the voter of the label.
    ///
    /// # Errors
    ///
    /// [`HolderError`].
    fn seal_to(
        &self,
        label: &SealLabel,
        key: &DocumentKey,
        ent: &mut dyn Entropy,
    ) -> Result<SealedBlob, HolderError>;
}

/// Why a voter has no key to work with.
///
/// Caller: the functions of this file; the leader's loop and the status line show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    /// The store failed.
    #[error("store: {0}")]
    Store(#[from] StoreError),
    /// This voter does not know which keys were given out.
    #[error("{0}")]
    Pin(#[from] PinFault),
    /// The registry's anchors are of an older map than the newest one this voter has. The leader writes the
    /// newest ones first, then the voters, then it goes on with the keys.
    #[error("the registry has the anchors of map {stored}, and this voter has seen map {seen}")]
    AnchorsBehind {
        /// The number of the map the registry's anchors are from.
        stored: u64,
        /// The number of the newest map this voter has.
        seen: u64,
    },
    /// This node is no voter of the group (any more).
    #[error("this node is no voter of the group")]
    NotAVoter,
    /// The registry has no list of voters.
    #[error("the registry has no list of voters")]
    NoVoters,
    /// The group has no such key: none is active, or none is waiting.
    #[error("the group has no {0} key in use or waiting")]
    NoKey(KeyKind),
    /// This voter has no sealed copy of the key yet.
    #[error("this voter has no sealed copy of {kind} key {epoch}")]
    NoCopy {
        /// The kind of key.
        kind: KeyKind,
        /// Its number.
        epoch: KeyEpoch,
    },
    /// The registry offers a key that ended long ago: its database was set back.
    #[error("{kind} key {offered} is older than what this voter has seen: only {signs_from} and later may sign")]
    OlderThanSeen {
        /// The kind of key.
        kind: KeyKind,
        /// The number the registry offers.
        offered: KeyEpoch,
        /// The lowest number that may sign.
        signs_from: KeyEpoch,
    },
    /// The holder did not open or seal.
    #[error("{0}")]
    Holder(#[from] HolderError),
    /// The sealed copy holds another key than the row names.
    #[error("the sealed copy of {kind} key {epoch} holds another key")]
    AnotherKey {
        /// The kind of key.
        kind: KeyKind,
        /// Its number.
        epoch: KeyEpoch,
    },
    /// No new key could be made.
    #[error("no new key: {0}")]
    Fault(#[from] KeyFault),
    /// The identity key did not certify the new key.
    #[error("no certificate: {0}")]
    Certificate(#[from] CertError),
    /// The new key could not sign its probe.
    #[error("no probe: {0}")]
    Probe(ProbeFailure),
}

/// The credential key of the group, opened: its number, its certificate and what signs with it.
///
/// It is good until the NEXT entry of this module and no longer. Whoever holds one drops it with every such
/// entry (and with an installed snapshot) and opens again: a `Revoke`, a new key that ended this one after a
/// restore, or an `Activate`. A key that stayed in memory would go on signing credentials that every node
/// refuses.
///
/// Caller: S9i (`CredentialIssuer::new` over `signer` and `certificate`).
#[derive(Debug)]
pub struct LiveKey {
    epoch: KeyEpoch,
    cert: Certificate,
    signer: SeedSigner,
}

impl LiveKey {
    /// The number of the key.
    pub fn epoch(&self) -> KeyEpoch {
        self.epoch
    }

    /// The certificate every credential of this key carries.
    pub fn certificate(&self) -> &Certificate {
        &self.cert
    }

    /// The key, as something that signs typed documents and nothing else.
    pub fn signer(&self) -> &dyn Signer {
        &self.signer
    }
}

/// What the registry says and this voter's pins, read once for one act of a voter.
struct Present {
    pins: KeyPins,
    rows: KeyRows,
    voters: VoterSet,
    anchors: AnchorSet,
}

impl Present {
    /// Reads them. Without pins, and with anchors of an older map, there is nothing to go on with.
    fn read(
        view: &impl RegistryRead,
        group: MetaGroupId,
        pins: &Pinned,
    ) -> Result<Present, KeyError> {
        let pins = pins.of_group(group)?;
        let anchors = view.anchors()?;
        if pins.anchors_behind(&anchors) {
            return Err(KeyError::AnchorsBehind {
                stored: anchors.map_epoch,
                seen: pins.map_epoch(),
            });
        }
        Ok(Present {
            pins,
            rows: KeyRows::read(view, group)?,
            voters: view.voters()?,
            anchors,
        })
    }
}

/// Opens this voter's copy of one key.
fn open_key(
    holder: &impl KeyHolder,
    present: &Present,
    row: &KeyEpochRow,
) -> Result<DocumentKey, KeyError> {
    let Present { pins, voters, .. } = present;
    let (kind, epoch, me) = (row.kind, row.epoch, holder.me());
    if voters.is_empty() {
        return Err(KeyError::NoVoters);
    }
    if !voters.contains(me) {
        return Err(KeyError::NotAVoter);
    }
    let pin = pins.pin(kind);
    if !pin.may_sign(epoch) {
        return Err(KeyError::OlderThanSeen {
            kind,
            offered: epoch,
            signs_from: pin.signs_from(),
        });
    }
    let Some((_, blob)) = row.sealed.iter().find(|(voter, _)| *voter == me) else {
        return Err(KeyError::NoCopy { kind, epoch });
    };
    let label = SealLabel {
        group: row.group,
        kind,
        epoch,
        voter: me,
    };
    let key = holder.open_own(&label, blob)?;
    if *key.public() != row.public {
        return Err(KeyError::AnotherKey { kind, epoch });
    }
    Ok(key)
}

/// Opens the active credential key with this voter's copy.
///
/// The pins are the ones raised by the registry's rows (`KeyPins::raised_by`) and STORED: that is what refuses
/// this key later, when it has ended and an old database brings it back. When they have to be on disk stands
/// in `pins`.
///
/// Implements planning/architecture.md section 2.4 and section 2.19.
///
/// # Errors
///
/// [`KeyError`], one variant for each reason; no key is returned with any of them.
///
/// Caller: a voter that becomes the leader, and the leader after an `Activate`.
pub fn open_live(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    group: MetaGroupId,
    pins: &Pinned,
) -> Result<LiveKey, KeyError> {
    let present = Present::read(view, group, pins)?;
    let Some(row) = present.rows.active(KeyKind::Credential) else {
        return Err(KeyError::NoKey(KeyKind::Credential));
    };
    let cert = stored_cert(row)?;
    let key = open_key(holder, &present, row)?;
    Ok(LiveKey {
        epoch: row.epoch,
        cert,
        signer: SeedSigner::new(key),
    })
}

/// Opens the identity key with this voter's copy: for one certificate, and then it is dropped again.
///
/// # Errors
///
/// [`KeyError`] as for [`open_live`].
///
/// Caller: the leader, right before [`make_credential_key`].
pub fn open_identity(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    group: MetaGroupId,
    pins: &Pinned,
) -> Result<SeedSigner, KeyError> {
    let present = Present::read(view, group, pins)?;
    let Some(row) = present.rows.active(KeyKind::Identity) else {
        return Err(KeyError::NoKey(KeyKind::Identity));
    };
    Ok(SeedSigner::new(open_key(holder, &present, row)?))
}

/// The key, sealed to each voter of the registry's list.
fn seal_to_all(
    holder: &impl KeyHolder,
    voters: &VoterSet,
    group: MetaGroupId,
    kind: KeyKind,
    epoch: KeyEpoch,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<Seals, KeyError> {
    if voters.is_empty() {
        return Err(KeyError::NoVoters);
    }
    let mut sealed = Seals::new();
    for voter in voters.as_slice() {
        let label = SealLabel {
            group,
            kind,
            epoch,
            voter: *voter,
        };
        sealed.push((*voter, holder.seal_to(&label, key, ent)?));
    }
    Ok(sealed)
}

/// The command that brings a new identity key in, once the signed map names it: the key's probe, and a
/// sealed copy for each voter. The caller's key drops afterwards; from then on it exists only in the copies.
///
/// # Errors
///
/// [`KeyError`]: a store that failed, no voters, a holder that did not seal, a key that did not sign.
///
/// Caller: the founding of a group, and a new identity key (S42b, S12): the voter that made the key.
pub fn identity_command(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    group: MetaGroupId,
    epoch: KeyEpoch,
    key: DocumentKey,
    seen: EpochPin,
    ent: &mut dyn Entropy,
) -> Result<KeyCmd, KeyError> {
    let voters = view.voters()?;
    let sealed = seal_to_all(holder, &voters, group, KeyKind::Identity, epoch, &key, ent)?;
    let public = key.public().clone();
    let signer = SeedSigner::new(key);
    let proof =
        sign_probe(&signer, ProbedKey::Identity, group, epoch, ent).map_err(KeyError::Probe)?;
    Ok(KeyCmd::InstallIdentity {
        epoch,
        public,
        proof,
        sealed,
        seen,
    })
}

/// Makes the next credential key as the plan says, lets the identity key certify it and seals it to each
/// voter. The new key does not stay in memory: whoever wants to use it opens a sealed copy, and so the
/// copies are what is tried.
///
/// # Errors
///
/// [`KeyError`]: a store that failed, no voters, no random bytes, a window no certificate can have, a
/// holder that did not seal.
///
/// Caller: the leader, for `RotationPlan::stage`.
pub fn make_credential_key(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    identity: &dyn Signer,
    group: MetaGroupId,
    plan: &StagePlan,
    ent: &mut dyn Entropy,
) -> Result<KeyCmd, KeyError> {
    let voters = view.voters()?;
    let key = DocumentKey::generate(ent)?;
    let cert = certify(
        identity,
        group,
        plan.epoch,
        key.public().clone(),
        plan.not_before,
        plan.not_after,
        ent,
    )?;
    let kind = KeyKind::Credential;
    let sealed = seal_to_all(holder, &voters, group, kind, plan.epoch, &key, ent)?;
    Ok(KeyCmd::StageCredential {
        cert,
        sealed,
        seen: plan.seen,
    })
}

/// Tries the waiting key and gives the command that says how it went. The key is opened from this voter's
/// own copy, issues a credential, and that credential is checked as any node would check it.
///
/// A copy that does not open, or holds another key, is a failure of the KEY (`ProbeFailed`). A voter that
/// has no copy yet, no pins, or a holder that does not answer says nothing about the key: these are errors,
/// and the leader tries again.
///
/// # Errors
///
/// [`KeyError`], when the key was not tried.
///
/// Caller: the leader, for `RotationPlan::probe`.
pub fn try_waiting_key(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    group: MetaGroupId,
    pins: &Pinned,
    now: LeaderTime,
    ent: &mut dyn Entropy,
) -> Result<KeyCmd, KeyError> {
    let present = Present::read(view, group, pins)?;
    let Some(row) = present.rows.waiting() else {
        return Err(KeyError::NoKey(KeyKind::Credential));
    };
    let epoch = row.epoch;
    let failed = |why: KeyFailure| Ok(KeyCmd::ProbeFailed { epoch, why });
    let cert = stored_cert(row)?;
    let signer = match open_key(holder, &present, row) {
        Ok(key) => SeedSigner::new(key),
        Err(
            KeyError::Holder(HolderError::NotForMe | HolderError::Broken | HolderError::Key(_))
            | KeyError::AnotherKey { .. },
        ) => return failed(KeyFailure::SealOpenFailed),
        Err(error) => return Err(error),
    };
    match run_probe(&signer, &cert, &present.anchors, now, ent) {
        Ok(proof) => Ok(KeyCmd::ProbeOk { epoch, proof }),
        Err(why) => failed(why),
    }
}

/// Seals a key this voter can open to a voter that has no copy yet.
///
/// # Errors
///
/// [`KeyError`]: the key has gone meanwhile, this voter cannot open it, or the holder did not seal.
///
/// Caller: the leader, for each entry of `RotationPlan::reseal`.
pub fn reseal_command(
    view: &impl RegistryRead,
    holder: &impl KeyHolder,
    group: MetaGroupId,
    (kind, epoch, voter): (KeyKind, KeyEpoch, VoterId),
    pins: &Pinned,
    ent: &mut dyn Entropy,
) -> Result<KeyCmd, KeyError> {
    let present = Present::read(view, group, pins)?;
    let Some(row) = present
        .rows
        .sealed()
        .find(|row| row.kind == kind && row.epoch == epoch)
    else {
        return Err(KeyError::NoKey(kind));
    };
    let key = open_key(holder, &present, row)?;
    let label = SealLabel {
        group,
        kind,
        epoch,
        voter,
    };
    Ok(KeyCmd::Reseal {
        kind,
        epoch,
        voter,
        blob: holder.seal_to(&label, &key, ent)?,
    })
}
