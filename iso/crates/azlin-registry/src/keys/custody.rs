//! Who holds the group's keys, and how a new key comes in (planning/architecture.md section 2.4: "The
//! voters hold the identity key and the credential key, both sealed to each voter through the Raft log";
//! section 2.19 "Secrets on a storage node"; build unit S9, lane W1-S9f).
//!
//! The registry never sees a secret key. A row of `reg_key_epoch` holds the public key, the certificate
//! and one sealed copy of the secret key for each voter, which only that voter can open. This file has
//! what decides whether a new key is taken:
//!
//! - the sealed copies are exactly one for each voter of the registry's own list ([`check_seals`]): a
//!   voter without a copy could not sign when it becomes the leader, and a copy for somebody else is a key
//!   given away;
//! - an identity key is one the signed cluster map names for the group, and whoever brings it proves with
//!   a signature that it holds the secret half;
//! - a credential key has a certificate of an identity key that this group holds, that nobody revoked and
//!   that the map names now;
//! - the number is the next one, above everything the registry and the leader's pins know, and the public
//!   key was not used before.
//!
//! Every voter checks all of this again while it applies the entry; it takes nobody's word.

use azlin_creds::{verify_cert, verify_probe, CertError, Certificate, ProbedKey};
use azlin_regbase::{
    AnchorSet, KeyEpoch, LeaderTime, MetaGroupId, SealedBlob, SignatureSet, SignedBytes, SignerId,
    SignerPublic, VoterId,
};
use azlin_seams::ByteCount;

use super::pins::EpochPin;
use super::refusal::{refused, stale, KeyOutcome, KeyRefusal};
use crate::apply::{Applied, ApplyCtx};
use crate::error::{ApplyError, StoreError};
use crate::rows::{KeyEpochRow, KeyFailure, KeyKind, KeyState, VoterSet};
use crate::store::{Change, KeyEpochKey, RegistryRead};

/// The longest sealed copy of a key. A secret key has 66 bytes and an envelope of suite 3 adds 1,733, so
/// 4 KiB is room for both. Fifteen voters' copies are at most 60 KiB of one log entry.
pub const KEY_BLOB_MAX: ByteCount = ByteCount::new(4 * 1024);

/// How many rows of one kind of key a group keeps, the ones in use included. The rows of the oldest ended
/// keys go when a new key comes in: with one key each 30 days that is more than a year of history, and the
/// 32 rows of both kinds stay below the 64 a read allows.
pub const KEY_ROWS_KEPT: usize = 16;

/// How far the number of a new key may lie above the registry's highest one. After a restore the numbers
/// go on above what the voters remember; more than this is a mistake and not a restore (one key a day for
/// eleven years).
///
/// Whoever raises the numbers in the signed map (after the loss of all servers) stays well below this: when
/// they lie further apart than the step, no key can be made any more, because no number falls again.
pub const EPOCH_STEP_MAX: u32 = 4_096;

/// The end of an identity key's row when the map names none: 31 December 9999. The map decides how long an
/// identity key counts, not the row.
pub const NO_END: LeaderTime = LeaderTime::from_secs(253_402_300_799);

/// The sealed copies of one key: one for each voter.
pub type Seals = Vec<(VoterId, SealedBlob)>;

/// The keys of one metadata group, read once: at most one active key, one key before it and, for the
/// credential key, one waiting. A registry that holds two is damaged, and reading it is an error.
///
/// Caller: every function of this module; the voter that raises its pins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRows {
    group: MetaGroupId,
    rows: Vec<KeyEpochRow>,
}

/// Whether a key in this state is one that waits for its turn.
const fn waits(state: KeyState) -> bool {
    matches!(state, KeyState::Staged | KeyState::Probed)
}

/// Whether a key in this state has sealed copies: it signs, or will.
const fn is_sealed(state: KeyState) -> bool {
    matches!(
        state,
        KeyState::Staged | KeyState::Probed | KeyState::Active
    )
}

/// Whether a key in this state has ended for good.
const fn has_ended(state: KeyState) -> bool {
    matches!(state, KeyState::Retired | KeyState::Revoked)
}

impl KeyRows {
    /// The keys of `group`.
    ///
    /// # Errors
    ///
    /// The store's failure, or [`StoreError::Corrupt`] when two keys of one kind claim one place.
    pub fn read(view: &impl RegistryRead, group: MetaGroupId) -> Result<KeyRows, StoreError> {
        let rows = view.key_epochs(group)?;
        for kind in KeyKind::VARIANTS.iter().copied() {
            let count = |place: fn(KeyState) -> bool| {
                rows.iter()
                    .filter(|row| row.kind == kind && place(row.state))
                    .count()
            };
            if count(|state| state == KeyState::Active) > 1 {
                return Err(StoreError::Corrupt("two active keys of one kind"));
            }
            if count(|state| state == KeyState::Previous) > 1 {
                return Err(StoreError::Corrupt("two keys before the active one"));
            }
            if count(waits) > 1 {
                return Err(StoreError::Corrupt("two waiting keys of one kind"));
            }
        }
        Ok(KeyRows { group, rows })
    }

    /// The metadata group.
    pub fn group(&self) -> MetaGroupId {
        self.group
    }

    /// The rows of one kind, lowest number first.
    pub fn of_kind(&self, kind: KeyKind) -> impl Iterator<Item = &KeyEpochRow> {
        self.rows.iter().filter(move |row| row.kind == kind)
    }

    /// The key with this number.
    pub fn find(&self, kind: KeyKind, epoch: KeyEpoch) -> Option<&KeyEpochRow> {
        self.of_kind(kind).find(|row| row.epoch == epoch)
    }

    /// The key with this id, of either kind.
    pub fn with_id(&self, key: &SignerId) -> Option<&KeyEpochRow> {
        self.rows.iter().find(|row| row.public.id() == *key)
    }

    /// The key that signs now.
    pub fn active(&self, kind: KeyKind) -> Option<&KeyEpochRow> {
        self.of_kind(kind).find(|row| row.state == KeyState::Active)
    }

    /// The key before the active one, whose signatures still count.
    pub fn previous(&self, kind: KeyKind) -> Option<&KeyEpochRow> {
        self.of_kind(kind)
            .find(|row| row.state == KeyState::Previous)
    }

    /// The credential key that waits for its turn, tried or not.
    pub fn waiting(&self) -> Option<&KeyEpochRow> {
        self.of_kind(KeyKind::Credential)
            .find(|row| waits(row.state))
    }

    /// The keys that have sealed copies: the active ones and the waiting one.
    pub fn sealed(&self) -> impl Iterator<Item = &KeyEpochRow> {
        self.rows.iter().filter(|row| is_sealed(row.state))
    }

    /// The highest number of a kind; zero when there is no row.
    pub fn latest(&self, kind: KeyKind) -> KeyEpoch {
        self.of_kind(kind)
            .map(|row| row.epoch)
            .max()
            .unwrap_or(KeyEpoch::ZERO)
    }

    /// What these rows say about the numbers of a kind: the highest one given out, and the lowest one that
    /// may still sign. That is the active key's number, or one above the last key that is over when none is
    /// active. A key that waits is above both: it was made last.
    pub fn pin_of(&self, kind: KeyKind) -> EpochPin {
        let signs_from = match self.active(kind) {
            Some(row) => row.epoch,
            None => {
                let last = self
                    .of_kind(kind)
                    .filter(|row| row.state == KeyState::Previous || has_ended(row.state))
                    .map(|row| row.epoch)
                    .max();
                match last {
                    Some(epoch) => epoch.next().unwrap_or(epoch),
                    None => KeyEpoch::ZERO,
                }
            }
        };
        EpochPin::new(self.latest(kind), signs_from)
    }

    /// What these rows say about the credentials that still count: the number of the key before the active one
    /// while there is one, else the lowest number that may still sign.
    pub fn counts_from(&self) -> KeyEpoch {
        let kind = KeyKind::Credential;
        match self.previous(kind) {
            Some(row) => row.epoch,
            None => self.pin_of(kind).signs_from(),
        }
    }

    /// The number the next key of a kind gets: one above everything these rows and `seen` (the leader's
    /// pin) know. `None` when the two lie more than [`EPOCH_STEP_MAX`] apart, or there is no number left.
    pub fn next_epoch(&self, kind: KeyKind, seen: EpochPin) -> Option<KeyEpoch> {
        let latest = self.latest(kind);
        let highest = latest.max(seen.given_out());
        let step = highest.get().checked_sub(latest.get())?;
        if step > EPOCH_STEP_MAX {
            return None;
        }
        highest.next()
    }

    /// Whether these rows are of an older day than what the leader has seen: it knows a higher number, or
    /// the key that is active here ended long ago. That is so after a restore and never else.
    pub(crate) fn older_than(&self, seen: EpochPin) -> bool {
        let kind = KeyKind::Credential;
        seen.given_out() > self.latest(kind)
            || self
                .active(kind)
                .is_some_and(|row| !seen.may_sign(row.epoch))
    }

    /// Whether this public key is in any row of the group.
    fn uses(&self, key: &SignerId) -> bool {
        self.rows.iter().any(|row| row.public.id() == *key)
    }

    /// The removals that make room for one more row of a kind: the ended keys with the lowest numbers.
    fn room_for_one(&self, kind: KeyKind) -> Vec<Change> {
        let held = self.of_kind(kind).count();
        let over = held.saturating_add(1).saturating_sub(KEY_ROWS_KEPT);
        self.of_kind(kind)
            .filter(|row| has_ended(row.state))
            .take(over)
            .map(|row| Change::DeleteKeyEpoch(KeyEpochKey::of(row)))
            .collect()
    }
}

/// The row of a key that ended, as it is stored: in its last state, and WITHOUT its sealed copies. No key
/// that does not sign any more lies around, not even sealed (section 2.19 "Deleted once used").
pub(crate) fn ended(row: &KeyEpochRow, state: KeyState) -> KeyEpochRow {
    KeyEpochRow {
        state,
        sealed: Vec::new(),
        ..row.clone()
    }
}

/// An applied command with these changes.
pub(crate) fn done(changes: Vec<Change>) -> Applied<KeyOutcome> {
    Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: KeyOutcome::Done,
    }
}

/// The copies in the order of the voters: the order in which a row stores them.
fn in_order(sealed: &[(VoterId, SealedBlob)]) -> Seals {
    let mut sorted = sealed.to_vec();
    sorted.sort_by_key(|(voter, _)| *voter);
    sorted
}

/// Whether the sealed copies are exactly one for each voter, and none is longer than a sealed key.
///
/// The voters are the registry's (`RegistryRead::voters`), never a list that came with the command.
///
/// Implements planning/architecture.md section 2.4 ("both sealed to each voter"); DRIFT D-5.
pub(crate) fn check_seals(
    sealed: &[(VoterId, SealedBlob)],
    voters: &VoterSet,
) -> Result<(), KeyRefusal> {
    if voters.is_empty() {
        return Err(KeyRefusal::NoVoters);
    }
    for (_, blob) in sealed {
        check_blob(blob)?;
    }
    let holders: Vec<VoterId> = in_order(sealed).iter().map(|(voter, _)| *voter).collect();
    if holders.as_slice() != voters.as_slice() {
        return Err(KeyRefusal::SealSet);
    }
    Ok(())
}

/// Whether one sealed copy has a length a sealed key can have.
pub(crate) fn check_blob(blob: &SealedBlob) -> Result<(), KeyRefusal> {
    if ByteCount::new(blob.len() as u64) > KEY_BLOB_MAX {
        return Err(KeyRefusal::BlobTooBig);
    }
    Ok(())
}

/// Whether somebody who is no voter (any more) has a sealed copy of this key.
pub(crate) fn held_by_a_stranger(row: &KeyEpochRow, voters: &VoterSet) -> bool {
    row.sealed.iter().any(|(voter, _)| !voters.contains(*voter))
}

/// Why the certificate of a credential key does not count now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChainBreak {
    /// The group holds no identity key with this id, or it was revoked.
    IdentityNotHeld,
    /// The map does not name the identity key now.
    IdentityNotNamed,
    /// The certificate itself.
    Certificate(CertError),
}

/// Whether a certificate counts at `now`: an identity key that this group holds (active, or the one before
/// it) and that nobody revoked signed it, the map names that key at this moment, and both signatures
/// verify.
///
/// Implements planning/architecture.md section 2.4 ("The map names the group's long-lived identity key,
/// which certifies each credential key").
pub(crate) fn chain_holds(
    rows: &KeyRows,
    anchors: &AnchorSet,
    cert: &Certificate,
    now: LeaderTime,
) -> Result<(), ChainBreak> {
    let held = rows.of_kind(KeyKind::Identity).any(|row| {
        row.public.id() == cert.identity
            && matches!(row.state, KeyState::Active | KeyState::Previous)
    });
    if !held {
        return Err(ChainBreak::IdentityNotHeld);
    }
    if !named_by_the_map(anchors, rows.group, &cert.identity, now) {
        return Err(ChainBreak::IdentityNotNamed);
    }
    verify_cert(cert, anchors).map_err(ChainBreak::Certificate)
}

/// Whether the map names this identity key for the group at `now`.
pub(crate) fn named_by_the_map(
    anchors: &AnchorSet,
    group: MetaGroupId,
    key: &SignerId,
    now: LeaderTime,
) -> bool {
    anchors
        .identity_at(group, now)
        .iter()
        .any(|window| window.id() == *key)
}

/// The certificate a credential key's row holds. A row without one, or with bytes that are none, is damage:
/// an apply writes only certificates it has read.
pub(crate) fn stored_cert(row: &KeyEpochRow) -> Result<Certificate, StoreError> {
    let Some(bytes) = &row.cert else {
        return Err(StoreError::Corrupt("a credential key without certificate"));
    };
    Certificate::decode(bytes.as_bytes())
        .map_err(|_| StoreError::Corrupt("the certificate of a credential key"))
}

/// What a waiting key is worth. The scheduler and the apply ask the same function, so the leader never
/// proposes a key that the voters then refuse because "a good one is waiting".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaitingIs {
    /// Good: it is tried, and it takes over when it is due.
    Good,
    /// It was tried and did not work.
    Failed(KeyFailure),
    /// Its number lies below what the leader has seen: the database is older than the leader.
    OlderThanSeen,
    /// Somebody who is no voter any more holds a copy.
    HeldByAStranger,
    /// The time of its certificate is over.
    WindowOver,
    /// Its certificate does not count any more.
    ChainBroken,
}

/// What the waiting key `row` is worth at `now`.
pub(crate) fn weigh_waiting(
    row: &KeyEpochRow,
    rows: &KeyRows,
    voters: &VoterSet,
    anchors: &AnchorSet,
    seen: EpochPin,
    now: LeaderTime,
) -> Result<WaitingIs, StoreError> {
    if let Some(why) = row.failure {
        return Ok(WaitingIs::Failed(why));
    }
    if !seen.may_sign(row.epoch) || rows.older_than(seen) {
        return Ok(WaitingIs::OlderThanSeen);
    }
    if held_by_a_stranger(row, voters) {
        return Ok(WaitingIs::HeldByAStranger);
    }
    if now >= row.not_after {
        return Ok(WaitingIs::WindowOver);
    }
    let cert = stored_cert(row)?;
    Ok(match chain_holds(rows, anchors, &cert, now) {
        Ok(()) => WaitingIs::Good,
        Err(_) => WaitingIs::ChainBroken,
    })
}

/// Takes a new identity key: the map names it for this group now, whoever brings it holds its secret half
/// (`proof` is a signature of the key itself), its number is the next one and each voter has a sealed copy.
/// It is active at once, because the map has decided already. The key before it signs nothing any more, so
/// its sealed copies are wiped; its row stays until the map drops it, because the certificates it made are
/// checked with its public half.
pub(crate) fn install_identity(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    epoch: KeyEpoch,
    public: &SignerPublic,
    proof: &SignatureSet,
    sealed: &[(VoterId, SealedBlob)],
    seen: EpochPin,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let voters = view.voters()?;
    let anchors = view.anchors()?;
    if let Some(held) = rows.find(KeyKind::Identity, epoch) {
        let again = held.state == KeyState::Active
            && held.public == *public
            && held.sealed == in_order(sealed);
        return Ok(if again {
            stale()
        } else {
            refused(KeyRefusal::EpochOrder)
        });
    }
    let key = public.id();
    let named = anchors
        .identity_at(ctx.group, ctx.now)
        .into_iter()
        .find(|window| window.id() == key);
    let Some(window) = named else {
        return Ok(refused(KeyRefusal::IdentityNotInMap));
    };
    if rows.next_epoch(KeyKind::Identity, seen) != Some(epoch) {
        return Ok(refused(KeyRefusal::EpochOrder));
    }
    if rows.uses(&key) {
        return Ok(refused(KeyRefusal::KeyReused));
    }
    if let Err(refusal) = check_seals(sealed, &voters) {
        return Ok(refused(refusal));
    }
    if verify_probe(public, ProbedKey::Identity, ctx.group, epoch, proof).is_err() {
        return Ok(refused(KeyRefusal::BadProbe));
    }

    let mut changes = rows.room_for_one(KeyKind::Identity);
    if let Some(older) = rows.previous(KeyKind::Identity) {
        changes.push(Change::PutKeyEpoch(ended(older, KeyState::Retired)));
    }
    if let Some(former) = rows.active(KeyKind::Identity) {
        changes.push(Change::PutKeyEpoch(ended(former, KeyState::Previous)));
    }
    changes.push(Change::PutKeyEpoch(KeyEpochRow {
        group: ctx.group,
        kind: KeyKind::Identity,
        epoch,
        public: public.clone(),
        cert: None,
        not_before: window.not_before,
        not_after: window.not_after.unwrap_or(NO_END),
        state: KeyState::Active,
        failure: None,
        sealed: in_order(sealed),
    }));
    Ok(done(changes))
}

/// Takes a new credential key, which then waits: its certificate counts now, its number is the next one,
/// the public key is new, each voter has a sealed copy, and no good key is waiting already. A waiting key
/// that is worth nothing any more ([`WaitingIs`]) ends here, without its sealed copies.
///
/// After a restore the registry's active key can be one that ended long ago; the leader knows it from its
/// pin (`seen`). Such a key ends here too, and with it the key before it: what was revoked between the copy
/// and the restore is not in the registry any more, so nothing older than the pin counts.
pub(crate) fn stage_credential(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cert: &Certificate,
    sealed: &[(VoterId, SealedBlob)],
    seen: EpochPin,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let voters = view.voters()?;
    let anchors = view.anchors()?;
    if cert.group != ctx.group {
        return Ok(refused(KeyRefusal::WrongGroup));
    }
    let Some(bytes) = encoded(cert) else {
        return Ok(refused(KeyRefusal::BadCertificate));
    };
    if let Some(held) = rows.find(KeyKind::Credential, cert.epoch) {
        let again = is_sealed(held.state)
            && held.cert.as_ref() == Some(&bytes)
            && held.sealed == in_order(sealed);
        return Ok(if again {
            stale()
        } else {
            refused(KeyRefusal::EpochOrder)
        });
    }
    if ctx.now < cert.not_before || ctx.now >= cert.not_after {
        return Ok(refused(KeyRefusal::OutsideWindow));
    }
    if rows.next_epoch(KeyKind::Credential, seen) != Some(cert.epoch) {
        return Ok(refused(KeyRefusal::EpochOrder));
    }
    if rows.uses(&cert.cred_pub.id()) {
        return Ok(refused(KeyRefusal::KeyReused));
    }
    if let Err(refusal) = check_seals(sealed, &voters) {
        return Ok(refused(refusal));
    }
    if chain_holds(&rows, &anchors, cert, ctx.now).is_err() {
        return Ok(refused(KeyRefusal::BadCertificate));
    }

    let mut changes = rows.room_for_one(KeyKind::Credential);
    if let Some(waiting) = rows.waiting() {
        let worth = weigh_waiting(waiting, &rows, &voters, &anchors, seen, ctx.now)?;
        if worth == WaitingIs::Good {
            return Ok(refused(KeyRefusal::AlreadyStaged));
        }
        changes.push(Change::PutKeyEpoch(ended(waiting, KeyState::Retired)));
    }
    if rows.older_than(seen) {
        let kind = KeyKind::Credential;
        let over = rows.active(kind).filter(|row| !seen.may_sign(row.epoch));
        for row in over.into_iter().chain(rows.previous(kind)) {
            changes.push(Change::PutKeyEpoch(ended(row, KeyState::Retired)));
        }
    }
    changes.push(Change::PutKeyEpoch(KeyEpochRow {
        group: ctx.group,
        kind: KeyKind::Credential,
        epoch: cert.epoch,
        public: cert.cred_pub.clone(),
        cert: Some(bytes),
        not_before: cert.not_before,
        not_after: cert.not_after,
        state: KeyState::Staged,
        failure: None,
        sealed: in_order(sealed),
    }));
    Ok(done(changes))
}

/// The bytes of a certificate as a row stores them; `None` when it has none or they are too long.
fn encoded(cert: &Certificate) -> Option<SignedBytes> {
    match cert.encode().map(SignedBytes::new) {
        Ok(Ok(bytes)) => Some(bytes),
        Ok(Err(_)) | Err(_) => None,
    }
}

/// Gives one more voter its sealed copy of a key: one that joined after the key was made. The voter is one
/// of the registry's list, the key is in use or waiting, and a voter gets one copy only.
pub(crate) fn reseal(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    kind: KeyKind,
    epoch: KeyEpoch,
    voter: VoterId,
    blob: &SealedBlob,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    let rows = KeyRows::read(view, ctx.group)?;
    let voters = view.voters()?;
    let Some(row) = rows.find(kind, epoch) else {
        return Ok(refused(KeyRefusal::NoSuchEpoch));
    };
    if !is_sealed(row.state) {
        return Ok(refused(KeyRefusal::NotInThatState));
    }
    if voters.is_empty() {
        return Ok(refused(KeyRefusal::NoVoters));
    }
    if !voters.contains(voter) {
        return Ok(refused(KeyRefusal::SealSet));
    }
    if let Err(refusal) = check_blob(blob) {
        return Ok(refused(refusal));
    }
    if let Some((_, held)) = row.sealed.iter().find(|(holder, _)| *holder == voter) {
        return Ok(if held == blob {
            stale()
        } else {
            refused(KeyRefusal::SealSet)
        });
    }
    if row.sealed.len() >= crate::rows::KEY_SEALED_MAX {
        // Copies of removed voters take the places. The key is being replaced already, and its successor
        // is sealed to the voters of today.
        return Ok(refused(KeyRefusal::SealSet));
    }
    let mut sealed = row.sealed.clone();
    sealed.push((voter, blob.clone()));
    Ok(done(vec![Change::PutKeyEpoch(KeyEpochRow {
        sealed: in_order(&sealed),
        ..row.clone()
    })]))
}
